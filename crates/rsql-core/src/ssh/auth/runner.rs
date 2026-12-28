use std::collections::HashSet;

use russh::client::{AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg};
use russh::{MethodKind, MethodSet};

use super::keys::{KeyFile, expand_key_path, load_key_file};
use super::prompts;
use super::report::{AuthAttempt, AuthError, build_auth_error, rejection_details};
use super::session::{AgentAuthOutcome, AgentKeySource, AuthSession};
use super::{AuthRequest, MAX_KEYBOARD_INTERACTIVE_ROUNDS, MAX_PUBLIC_KEY_IDENTITIES};
use crate::ssh::diagnostics::{SshDiagnostics, format_fingerprint};

const KEYBOARD_INTERACTIVE: &str = "keyboard-interactive";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    LoggedIn,
    /// The credential was accepted, but the server wants another one.
    Partial,
    Rejected,
}

pub(super) struct AuthRunner<'a, S> {
    session: &'a mut S,
    request: &'a AuthRequest<'a>,
    password: Option<&'a str>,
    explicit_key: Option<&'a str>,
    diagnostics: &'a SshDiagnostics,
    attempts: Vec<AuthAttempt>,
    key_files: Option<Vec<KeyFile>>,
    /// Methods the server listed in its last answer.
    remaining: Option<MethodSet>,
    offered_keys: HashSet<String>,
    accepted_keys: HashSet<String>,
    password_accepted: bool,
    keyboard_interactive_accepted: bool,
    tried: usize,
    skipped_cap: usize,
    rsa_hash: Option<Option<HashAlg>>,
}

impl<'a, S: AuthSession> AuthRunner<'a, S> {
    pub(super) fn new(
        session: &'a mut S,
        request: &'a AuthRequest<'a>,
        diagnostics: &'a SshDiagnostics,
    ) -> Self {
        Self {
            session,
            request,
            password: request.password.filter(|password| !password.is_empty()),
            explicit_key: request.key_path.filter(|path| !path.trim().is_empty()),
            diagnostics,
            attempts: Vec::new(),
            key_files: None,
            remaining: None,
            offered_keys: HashSet::new(),
            accepted_keys: HashSet::new(),
            password_accepted: false,
            keyboard_interactive_accepted: false,
            tried: 0,
            skipped_cap: 0,
            rsa_hash: None,
        }
    }

    /// Makes every credential available again except those already accepted.
    pub(super) fn restart(&mut self) {
        self.offered_keys.clone_from(&self.accepted_keys);
    }

    pub(super) fn into_error(self) -> AuthError {
        if self.skipped_cap > 0 {
            self.diagnostics.record(format!(
                "Skipped {} untried public-key identity(ies) (limit {MAX_PUBLIC_KEY_IDENTITIES})",
                self.skipped_cap
            ));
        }
        self.diagnostics.record("Authentication failed");
        build_auth_error(&self.attempts)
    }

    /// Offers what the user typed before any key RSQL found on its own, because
    /// servers limit the number of failed attempts.
    pub(super) async fn run_methods(&mut self) -> Result<Step, AuthError> {
        if self.explicit_key.is_some() || self.password.is_some() {
            let typed = self.key_files(|file, explicit| explicit || file.unlocked_by_password);
            let step = self.try_key_files(typed).await?;
            if step != Step::Rejected {
                return Ok(step);
            }
        }
        if let Some(password) = self.password {
            let step = self.try_typed_password(password).await?;
            if step != Step::Rejected {
                return Ok(step);
            }
        }
        if !self.allows(MethodKind::PublicKey) {
            self.diagnostics
                .record("Remaining keys skipped: server does not allow publickey");
            return Ok(Step::Rejected);
        }
        let step = self.try_agent_keys().await?;
        if step != Step::Rejected {
            return Ok(step);
        }
        let found = self.key_files(|file, explicit| !explicit && !file.unlocked_by_password);
        self.try_key_files(found).await
    }

    /// The key files `select` picks; its second argument is true for a typed path.
    fn key_files(&mut self, select: impl Fn(&KeyFile, bool) -> bool) -> Vec<KeyFile> {
        let explicit = self.explicit_key.is_some();
        if self.key_files.is_none() {
            let paths = match self.explicit_key {
                Some(path) => vec![expand_key_path(path)],
                None => self.request.default_identity_paths.to_vec(),
            };
            let mut files = Vec::<KeyFile>::new();
            for path in paths {
                match load_key_file(&path, self.password) {
                    Ok(file) => files.push(file),
                    Err(reason) => {
                        let source = path.to_string_lossy().into_owned();
                        self.diagnostics
                            .record(format!("Key {source} could not be used: {reason}"));
                        self.attempts
                            .push(AuthAttempt::KeyUnusable { source, reason });
                    }
                }
            }
            self.key_files = Some(files);
        }
        self.key_files
            .iter()
            .flatten()
            .filter(|file| select(file, explicit))
            .cloned()
            .collect()
    }

    /// A server may omit the methods it still accepts, which `russh` reports as
    /// an empty set. Only a non-empty list rules a method out.
    fn allows(&self, method: MethodKind) -> bool {
        self.remaining
            .as_ref()
            .is_none_or(|methods| methods.is_empty() || methods.contains(&method))
    }

    fn transport_error(&mut self, stage: impl Into<String>, reason: impl ToString) -> AuthError {
        let stage = stage.into();
        let reason = self
            .session
            .disconnect_reason()
            .unwrap_or_else(|| reason.to_string());
        self.diagnostics
            .record(format!("Session error during {stage}: {reason}"));
        self.attempts
            .push(AuthAttempt::TransportError { stage, reason });
        build_auth_error(&self.attempts)
    }

    fn reject(
        &mut self,
        method: String,
        remaining_methods: MethodSet,
        partial_success: bool,
    ) -> Result<Step, AuthError> {
        // `russh` reports a closed connection as a rejection without methods.
        if remaining_methods.is_empty()
            && let Some(reason) = self.session.disconnect_reason()
        {
            return Err(self.transport_error(method, reason));
        }
        let details = rejection_details(partial_success, &remaining_methods);
        self.diagnostics
            .record(format!("Rejected {method}{details}"));
        self.remaining = Some(remaining_methods.clone());
        self.attempts.push(AuthAttempt::Rejected {
            method,
            partial_success,
            remaining_methods,
        });
        Ok(if partial_success {
            Step::Partial
        } else {
            Step::Rejected
        })
    }

    async fn rsa_hash_for(&mut self, is_rsa: bool) -> Result<Option<HashAlg>, AuthError> {
        if !is_rsa {
            return Ok(None);
        }
        if let Some(hash) = self.rsa_hash {
            return Ok(hash);
        }
        let advertised = match self.session.best_supported_rsa_hash().await {
            Ok(advertised) => advertised,
            Err(err) => return Err(self.transport_error("RSA signature negotiation", err)),
        };
        let label = match advertised {
            Some(Some(HashAlg::Sha512)) => "rsa-sha2-512",
            Some(Some(HashAlg::Sha256)) => "rsa-sha2-256",
            Some(Some(_)) => "rsa",
            Some(None) => "ssh-rsa",
            None => "rsa (server extension unavailable)",
        };
        self.diagnostics
            .record(format!("RSA signature algorithm: {label}"));
        let hash = advertised.flatten();
        self.rsa_hash = Some(hash);
        Ok(hash)
    }

    async fn try_key_files(&mut self, files: Vec<KeyFile>) -> Result<Step, AuthError> {
        for file in files {
            if !self.allows(MethodKind::PublicKey) {
                break;
            }
            let step = self.try_key_file(file).await?;
            if step != Step::Rejected {
                return Ok(step);
            }
        }
        Ok(Step::Rejected)
    }

    async fn try_key_file(&mut self, file: KeyFile) -> Result<Step, AuthError> {
        let KeyFile { source, key, .. } = file;
        let fingerprint = format_fingerprint(key.public_key());
        if !self.offered_keys.insert(fingerprint.clone()) {
            self.diagnostics
                .record(format!("Key {source} skipped (duplicate {fingerprint})"));
            if !self.accepted_keys.contains(&fingerprint) {
                self.attempts.push(AuthAttempt::KeySkipped {
                    source,
                    reason: format!("duplicate fingerprint {fingerprint}"),
                });
            }
            return Ok(Step::Rejected);
        }
        if self.tried >= MAX_PUBLIC_KEY_IDENTITIES {
            self.skipped_cap += 1;
            return Ok(Step::Rejected);
        }
        let hash = self.rsa_hash_for(key.algorithm().is_rsa()).await?;
        self.tried += 1;
        self.diagnostics
            .record(format!("Public key attempt: {source} ({fingerprint})"));
        let result = self
            .session
            .authenticate_publickey(self.request.user, PrivateKeyWithHashAlg::new(key, hash))
            .await;
        self.finish_key(format!("key {source}"), fingerprint, result)
    }

    fn finish_key(
        &mut self,
        method: String,
        fingerprint: String,
        result: Result<AuthResult, russh::Error>,
    ) -> Result<Step, AuthError> {
        match result {
            Ok(AuthResult::Success) => {
                self.diagnostics
                    .record(format!("Accepted {method} ({fingerprint})"));
                Ok(Step::LoggedIn)
            }
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success,
            }) => {
                if partial_success {
                    self.accepted_keys.insert(fingerprint);
                }
                self.reject(method, remaining_methods, partial_success)
            }
            Err(err) => Err(self.transport_error(method, err)),
        }
    }

    async fn try_agent_keys(&mut self) -> Result<Step, AuthError> {
        self.diagnostics.record("Contacting SSH agent");
        let identities = match self.session.agent_identities().await {
            AgentKeySource::Unavailable(reason) => {
                self.diagnostics
                    .record(format!("SSH agent unavailable: {reason}"));
                self.attempts.push(AuthAttempt::AgentUnavailable { reason });
                return Ok(Step::Rejected);
            }
            AgentKeySource::Identities(identities) => identities,
        };
        self.diagnostics.record(format!(
            "SSH agent reported {} identity(ies)",
            identities.len()
        ));
        for identity in identities {
            if !self.allows(MethodKind::PublicKey) {
                break;
            }
            let step = self.try_agent_key(&identity).await?;
            if step != Step::Rejected {
                return Ok(step);
            }
        }
        Ok(Step::Rejected)
    }

    async fn try_agent_key(&mut self, identity: &AgentIdentity) -> Result<Step, AuthError> {
        if matches!(identity, AgentIdentity::Certificate { .. }) {
            self.diagnostics
                .record("SSH agent certificate identity skipped (not supported)");
            return Ok(Step::Rejected);
        }
        let fingerprint = format_fingerprint(&identity.public_key());
        if !self.offered_keys.insert(fingerprint.clone()) {
            self.diagnostics
                .record(format!("SSH agent key skipped (duplicate {fingerprint})"));
            return Ok(Step::Rejected);
        }
        if self.tried >= MAX_PUBLIC_KEY_IDENTITIES {
            self.skipped_cap += 1;
            return Ok(Step::Rejected);
        }
        let hash = self
            .rsa_hash_for(identity.public_key().algorithm().is_rsa())
            .await?;
        self.tried += 1;
        self.diagnostics
            .record(format!("SSH agent key attempt: {fingerprint}"));
        let result = self
            .session
            .authenticate_agent_identity(self.request.user, identity, hash)
            .await;
        let result = match result {
            Ok(AgentAuthOutcome::SignError(reason)) => {
                self.diagnostics.record(format!(
                    "SSH agent key signing failed: {fingerprint} ({reason})"
                ));
                // The server never judged this key, so a file holding it may still try.
                self.offered_keys.remove(&fingerprint);
                self.attempts.push(AuthAttempt::AgentSignFailed {
                    fingerprint,
                    reason,
                });
                return Ok(Step::Rejected);
            }
            Ok(AgentAuthOutcome::Auth(result)) => Ok(result),
            Err(err) => Err(err),
        };
        self.finish_key(format!("agent key {fingerprint}"), fingerprint, result)
    }

    async fn try_typed_password(&mut self, password: &str) -> Result<Step, AuthError> {
        let unlocked = self
            .key_files
            .iter()
            .flatten()
            .find(|file| file.unlocked_by_password);
        if let Some(file) = unlocked {
            let reason = format!("it is the passphrase of {}", file.source);
            self.diagnostics
                .record(format!("Password not sent: {reason}"));
            self.attempts.push(AuthAttempt::MethodSkipped {
                method: "password",
                reason,
            });
            return Ok(Step::Rejected);
        }
        if !self.password_accepted && self.allows(MethodKind::Password) {
            let step = self.try_password(password).await?;
            if step != Step::Rejected {
                return Ok(step);
            }
        }
        if !self.keyboard_interactive_accepted && self.allows(MethodKind::KeyboardInteractive) {
            return self.try_keyboard_interactive(password).await;
        }
        Ok(Step::Rejected)
    }

    async fn try_password(&mut self, password: &str) -> Result<Step, AuthError> {
        self.diagnostics.record("Password authentication attempted");
        match self
            .session
            .authenticate_password(self.request.user, password)
            .await
        {
            Ok(AuthResult::Success) => {
                self.diagnostics.record("Password authentication accepted");
                Ok(Step::LoggedIn)
            }
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success,
            }) => {
                self.password_accepted = partial_success;
                self.reject("password".into(), remaining_methods, partial_success)
            }
            Err(err) => Err(self.transport_error("password", err)),
        }
    }

    async fn try_keyboard_interactive(&mut self, password: &str) -> Result<Step, AuthError> {
        self.diagnostics
            .record("Keyboard-interactive authentication attempted");
        let mut response = self
            .session
            .authenticate_keyboard_interactive_start(self.request.user)
            .await;
        let mut answered = false;
        let mut declined = false;
        let mut rounds = 0usize;
        loop {
            let prompts = match response {
                Ok(KeyboardInteractiveAuthResponse::Success) => {
                    self.diagnostics
                        .record("Keyboard-interactive authentication accepted");
                    return Ok(Step::LoggedIn);
                }
                Ok(KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods,
                    partial_success,
                }) => {
                    self.keyboard_interactive_accepted = partial_success;
                    return self.reject(
                        KEYBOARD_INTERACTIVE.into(),
                        remaining_methods,
                        partial_success,
                    );
                }
                Ok(KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. }) => prompts,
                Err(err) => return Err(self.transport_error(KEYBOARD_INTERACTIVE, err)),
            };
            if rounds >= MAX_KEYBOARD_INTERACTIVE_ROUNDS {
                self.diagnostics.record(format!(
                    "Keyboard-interactive stopped after {MAX_KEYBOARD_INTERACTIVE_ROUNDS} rounds"
                ));
                self.attempts
                    .push(AuthAttempt::KeyboardInteractiveRoundLimit {
                        max_rounds: MAX_KEYBOARD_INTERACTIVE_ROUNDS,
                    });
                return Err(build_auth_error(&self.attempts));
            }
            rounds += 1;
            if !declined
                && !prompts.is_empty()
                && let Some(reason) = prompts::refusal(&prompts, answered)
            {
                declined = true;
                self.diagnostics
                    .record(format!("Keyboard-interactive skipped: {reason}"));
                self.attempts.push(AuthAttempt::MethodSkipped {
                    method: KEYBOARD_INTERACTIVE,
                    reason: reason.into(),
                });
            }
            // `russh` drops every later request until the prompts are answered, so
            // empty answers end an exchange that must not get the password.
            let answer = if declined { "" } else { password };
            if !declined && !prompts.is_empty() {
                answered = true;
                self.diagnostics.record(format!(
                    "Keyboard-interactive responded to {} password prompt(s) (round {rounds})",
                    prompts.len()
                ));
            }
            response = self
                .session
                .authenticate_keyboard_interactive_respond(vec![answer.to_owned(); prompts.len()])
                .await;
        }
    }
}
