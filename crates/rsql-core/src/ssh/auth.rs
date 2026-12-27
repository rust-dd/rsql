use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{self, HashAlg, PrivateKeyWithHashAlg};
use russh::{AgentAuthError, MethodKind, MethodSet};

use super::diagnostics::{SshDiagnostics, format_fingerprint, format_methods};

pub(crate) const MAX_PUBLIC_KEY_IDENTITIES: usize = 16;
pub(crate) const MAX_KEYBOARD_INTERACTIVE_ROUNDS: usize = 8;
const DEFAULT_IDENTITY_NAMES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

pub(crate) struct AuthRequest<'a> {
    pub user: &'a str,
    pub password: Option<&'a str>,
    pub key_path: Option<&'a str>,
    pub default_identity_paths: &'a [PathBuf],
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct AuthError {
    pub message: String,
    pub attempts: Vec<AuthAttempt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum AuthAttempt {
    KeyLoaded {
        source: String,
        fingerprint: String,
    },
    KeyUnusable {
        source: String,
        reason: String,
    },
    KeySkipped {
        source: String,
        reason: String,
    },
    KeyRejected {
        source: String,
        fingerprint: String,
        direct: bool,
        partial_success: bool,
        remaining_methods: MethodSet,
    },
    AgentUnavailable {
        reason: String,
    },
    AgentSignFailed {
        fingerprint: String,
        reason: String,
    },
    PasswordRejected {
        partial_success: bool,
        remaining_methods: MethodSet,
    },
    KeyboardInteractiveSkipped {
        reason: String,
    },
    KeyboardInteractiveRejected {
        partial_success: bool,
        remaining_methods: MethodSet,
    },
    KeyboardInteractiveRoundLimit {
        max_rounds: usize,
    },
    TransportError {
        stage: String,
        reason: String,
    },
}

pub(crate) enum AgentKeySource {
    Unavailable(String),
    Identities(Vec<AgentIdentity>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentAuthOutcome {
    Auth(AuthResult),
    SignError(String),
}

pub(crate) trait AuthSession {
    async fn best_supported_rsa_hash(&mut self) -> Result<Option<Option<HashAlg>>, russh::Error>;

    async fn authenticate_publickey(
        &mut self,
        user: &str,
        key: PrivateKeyWithHashAlg,
    ) -> Result<AuthResult, russh::Error>;

    async fn authenticate_publickey_direct(
        &mut self,
        user: &str,
        key: PrivateKeyWithHashAlg,
    ) -> Result<AuthResult, russh::Error>;

    async fn agent_identities(&mut self) -> AgentKeySource;

    async fn authenticate_agent_identity(
        &mut self,
        user: &str,
        identity: &AgentIdentity,
        hash_alg: Option<HashAlg>,
    ) -> Result<AgentAuthOutcome, russh::Error>;

    async fn authenticate_password(
        &mut self,
        user: &str,
        password: &str,
    ) -> Result<AuthResult, russh::Error>;

    async fn authenticate_keyboard_interactive_start(
        &mut self,
        user: &str,
    ) -> Result<KeyboardInteractiveAuthResponse, russh::Error>;

    async fn authenticate_keyboard_interactive_respond(
        &mut self,
        responses: Vec<String>,
    ) -> Result<KeyboardInteractiveAuthResponse, russh::Error>;
}

type DynAgentClient = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

pub(crate) struct RusshAuthSession<'a> {
    handle: &'a mut client::Handle<super::Client>,
    agent: Option<DynAgentClient>,
    diagnostics: &'a SshDiagnostics,
}

impl<'a> RusshAuthSession<'a> {
    pub(super) fn new(
        handle: &'a mut client::Handle<super::Client>,
        diagnostics: &'a SshDiagnostics,
    ) -> Self {
        Self {
            handle,
            agent: None,
            diagnostics,
        }
    }
}

#[cfg(unix)]
async fn connect_agent() -> Result<DynAgentClient, String> {
    AgentClient::connect_env()
        .await
        .map(AgentClient::dynamic)
        .map_err(|err| err.to_string())
}

#[cfg(windows)]
async fn connect_agent() -> Result<DynAgentClient, String> {
    match AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
        Ok(client) => Ok(client.dynamic()),
        Err(pipe_err) => AgentClient::connect_pageant()
            .await
            .map(AgentClient::dynamic)
            .map_err(|pageant_err| format!("named pipe: {pipe_err}; pageant: {pageant_err}")),
    }
}

#[cfg(not(any(unix, windows)))]
async fn connect_agent() -> Result<DynAgentClient, String> {
    Err("SSH agent is not supported on this platform".to_string())
}

impl AuthSession for RusshAuthSession<'_> {
    async fn best_supported_rsa_hash(&mut self) -> Result<Option<Option<HashAlg>>, russh::Error> {
        self.handle.best_supported_rsa_hash().await
    }

    async fn authenticate_publickey(
        &mut self,
        user: &str,
        key: PrivateKeyWithHashAlg,
    ) -> Result<AuthResult, russh::Error> {
        self.handle.authenticate_publickey(user, key).await
    }

    async fn authenticate_publickey_direct(
        &mut self,
        user: &str,
        key: PrivateKeyWithHashAlg,
    ) -> Result<AuthResult, russh::Error> {
        self.handle.authenticate_publickey_direct(user, key).await
    }

    async fn agent_identities(&mut self) -> AgentKeySource {
        let mut agent = match connect_agent().await {
            Ok(agent) => agent,
            Err(reason) => return AgentKeySource::Unavailable(reason),
        };
        if let Some(binding) = self.handle.agent_session_binding()
            && let Err(err) = agent.bind_session(binding, false).await
        {
            self.diagnostics
                .record(format!("SSH agent session binding skipped: {err}"));
        }
        match agent.request_identities().await {
            Ok(identities) => {
                self.agent = Some(agent);
                AgentKeySource::Identities(identities)
            }
            Err(err) => AgentKeySource::Unavailable(format!("failed to list identities: {err}")),
        }
    }

    async fn authenticate_agent_identity(
        &mut self,
        user: &str,
        identity: &AgentIdentity,
        hash_alg: Option<HashAlg>,
    ) -> Result<AgentAuthOutcome, russh::Error> {
        let Some(agent) = self.agent.as_mut() else {
            return Ok(AgentAuthOutcome::SignError("SSH agent disconnected".into()));
        };
        match self
            .handle
            .authenticate_publickey_with(user, identity.public_key().into_owned(), hash_alg, agent)
            .await
        {
            Ok(result) => Ok(AgentAuthOutcome::Auth(result)),
            Err(AgentAuthError::Send(_)) => Err(russh::Error::SendError),
            Err(AgentAuthError::Key(err)) => Ok(AgentAuthOutcome::SignError(err.to_string())),
        }
    }

    async fn authenticate_password(
        &mut self,
        user: &str,
        password: &str,
    ) -> Result<AuthResult, russh::Error> {
        self.handle.authenticate_password(user, password).await
    }

    async fn authenticate_keyboard_interactive_start(
        &mut self,
        user: &str,
    ) -> Result<KeyboardInteractiveAuthResponse, russh::Error> {
        self.handle
            .authenticate_keyboard_interactive_start(user, None::<String>)
            .await
    }

    async fn authenticate_keyboard_interactive_respond(
        &mut self,
        responses: Vec<String>,
    ) -> Result<KeyboardInteractiveAuthResponse, russh::Error> {
        self.handle
            .authenticate_keyboard_interactive_respond(responses)
            .await
    }
}

pub(crate) fn default_identity_paths() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let ssh_dir = home.join(".ssh");
    DEFAULT_IDENTITY_NAMES
        .into_iter()
        .map(|name| ssh_dir.join(name))
        .filter(|path| path.is_file())
        .collect()
}

pub(crate) fn expand_key_path(path: &str) -> PathBuf {
    expand_key_path_with_home(path, dirs::home_dir().as_deref())
}

/// Resolves `~` and `~/` against `home`. Other paths are returned as typed,
/// with surrounding whitespace removed.
fn expand_key_path_with_home(path: &str, home: Option<&std::path::Path>) -> PathBuf {
    let path = path.trim();
    if let Some(home) = home {
        if path == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return home.join(rest);
        }
        #[cfg(windows)]
        if let Some(rest) = path.strip_prefix(r"~\") {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

fn key_load_reason(err: &keys::Error, passphrase_given: bool) -> String {
    match err {
        keys::Error::KeyIsEncrypted => "key is encrypted and no passphrase was provided".into(),
        _ if passphrase_given => format!("could not read or decrypt key: {err}"),
        _ => err.to_string(),
    }
}

struct KeyTracker {
    seen_fingerprints: HashSet<String>,
    tried: usize,
    skipped_cap: usize,
    cached_rsa_hash: Option<Option<Option<HashAlg>>>,
}

impl KeyTracker {
    fn new() -> Self {
        Self {
            seen_fingerprints: HashSet::new(),
            tried: 0,
            skipped_cap: 0,
            cached_rsa_hash: None,
        }
    }

    async fn rsa_hash_for<S: AuthSession>(
        &mut self,
        session: &mut S,
        is_rsa: bool,
        diagnostics: &SshDiagnostics,
        attempts: &mut Vec<AuthAttempt>,
    ) -> Result<Option<HashAlg>, AuthError> {
        if !is_rsa {
            return Ok(None);
        }
        let advertised = match self.cached_rsa_hash {
            Some(cached) => cached,
            None => match session.best_supported_rsa_hash().await {
                Ok(value) => {
                    self.cached_rsa_hash = Some(value);
                    value
                }
                Err(err) => {
                    attempts.push(AuthAttempt::TransportError {
                        stage: "RSA signature negotiation".into(),
                        reason: err.to_string(),
                    });
                    diagnostics.record(format!("RSA signature negotiation failed: {err}"));
                    return Err(build_auth_error(attempts, false));
                }
            },
        };
        let (hash, label) = match advertised {
            Some(Some(HashAlg::Sha512)) => (Some(HashAlg::Sha512), "rsa-sha2-512"),
            Some(Some(HashAlg::Sha256)) => (Some(HashAlg::Sha256), "rsa-sha2-256"),
            Some(Some(other)) => (Some(other), "rsa"),
            Some(None) => (None, "ssh-rsa"),
            None => (None, "rsa (server extension unavailable)"),
        };
        diagnostics.record(format!("RSA signature algorithm: {label}"));
        Ok(hash)
    }
}

fn record_rejection_details(partial_success: bool, remaining_methods: &MethodSet) -> String {
    let mut parts = Vec::new();
    if partial_success {
        parts.push("partial success; additional method required".to_string());
    }
    if !remaining_methods.is_empty() {
        parts.push(format!(
            "server allows: {}",
            format_methods(remaining_methods)
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("; {}", parts.join("; "))
    }
}

/// A server may omit the list of methods it still accepts, which `russh`
/// reports as an empty set. Only a non-empty list rules a method out.
fn remaining_allows(remaining: Option<&MethodSet>, method: MethodKind) -> bool {
    match remaining {
        Some(set) if !set.is_empty() => set.contains(&method),
        _ => true,
    }
}

/// Only a password prompt may receive the account password. Other prompts ask
/// for tokens or one-time codes, and answering them would reveal the password.
fn is_password_prompt(text: &str) -> bool {
    text.to_ascii_lowercase().contains("password")
}

struct AuthRunner<'a, S> {
    session: &'a mut S,
    user: &'a str,
    diagnostics: &'a SshDiagnostics,
    attempts: Vec<AuthAttempt>,
    tracker: KeyTracker,
    last_remaining: Option<MethodSet>,
}

impl<'a, S: AuthSession> AuthRunner<'a, S> {
    fn new(session: &'a mut S, user: &'a str, diagnostics: &'a SshDiagnostics) -> Self {
        Self {
            session,
            user,
            diagnostics,
            attempts: Vec::new(),
            tracker: KeyTracker::new(),
            last_remaining: None,
        }
    }

    async fn try_file_key(
        &mut self,
        path: &str,
        passphrase: Option<&str>,
    ) -> Result<bool, AuthError> {
        let resolved = expand_key_path(path);
        let source = resolved.to_string_lossy().into_owned();
        let passphrase_given = passphrase.is_some_and(|p| !p.is_empty());
        let key = match keys::load_secret_key(&source, passphrase.filter(|p| !p.is_empty())) {
            Ok(key) => key,
            Err(err) => {
                let reason = key_load_reason(&err, passphrase_given);
                self.diagnostics
                    .record(format!("Key {source} could not be used: {reason}"));
                self.attempts
                    .push(AuthAttempt::KeyUnusable { source, reason });
                return Ok(false);
            }
        };

        let fingerprint = format_fingerprint(key.public_key());
        if !self.tracker.seen_fingerprints.insert(fingerprint.clone()) {
            self.diagnostics
                .record(format!("Key {source} skipped (duplicate {fingerprint})"));
            self.attempts.push(AuthAttempt::KeySkipped {
                source,
                reason: format!("duplicate fingerprint {fingerprint}"),
            });
            return Ok(false);
        }

        if self.tracker.tried >= MAX_PUBLIC_KEY_IDENTITIES {
            self.tracker.skipped_cap += 1;
            return Ok(false);
        }

        let hash_alg = self
            .tracker
            .rsa_hash_for(
                self.session,
                key.algorithm().is_rsa(),
                self.diagnostics,
                &mut self.attempts,
            )
            .await?;
        self.tracker.tried += 1;
        let key_with_hash = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
        self.attempts.push(AuthAttempt::KeyLoaded {
            source: source.clone(),
            fingerprint: fingerprint.clone(),
        });
        self.diagnostics
            .record(format!("Public key attempt: {source} ({fingerprint})"));

        match self
            .session
            .authenticate_publickey(self.user, key_with_hash.clone())
            .await
        {
            Ok(AuthResult::Success) => {
                self.diagnostics
                    .record(format!("Public key accepted: {source} ({fingerprint})"));
                return Ok(true);
            }
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success,
            }) => {
                let details = record_rejection_details(partial_success, &remaining_methods);
                self.diagnostics
                    .record(format!("Public key rejected: {source}{details}"));
                let try_direct =
                    !partial_success && remaining_methods.contains(&MethodKind::PublicKey);
                self.last_remaining = Some(remaining_methods.clone());
                self.attempts.push(AuthAttempt::KeyRejected {
                    source: source.clone(),
                    fingerprint: fingerprint.clone(),
                    direct: false,
                    partial_success,
                    remaining_methods,
                });
                if try_direct {
                    self.diagnostics.record(format!(
                        "Public key direct-signed attempt: {source} ({fingerprint})"
                    ));
                    match self
                        .session
                        .authenticate_publickey_direct(self.user, key_with_hash)
                        .await
                    {
                        Ok(AuthResult::Success) => {
                            self.diagnostics.record(format!(
                                "Public key direct-signed accepted: {source} ({fingerprint})"
                            ));
                            return Ok(true);
                        }
                        Ok(AuthResult::Failure {
                            remaining_methods,
                            partial_success,
                        }) => {
                            let details =
                                record_rejection_details(partial_success, &remaining_methods);
                            self.diagnostics.record(format!(
                                "Public key direct-signed rejected: {source}{details}"
                            ));
                            self.last_remaining = Some(remaining_methods.clone());
                            self.attempts.push(AuthAttempt::KeyRejected {
                                source,
                                fingerprint,
                                direct: true,
                                partial_success,
                                remaining_methods,
                            });
                        }
                        Err(err) => {
                            self.attempts.push(AuthAttempt::TransportError {
                                stage: format!("public key direct ({source})"),
                                reason: err.to_string(),
                            });
                            self.diagnostics.record(format!(
                                "Public key direct-signed session error for {source}: {err}"
                            ));
                            return Err(build_auth_error(&self.attempts, false));
                        }
                    }
                }
            }
            Err(err) => {
                self.attempts.push(AuthAttempt::TransportError {
                    stage: format!("public key ({source})"),
                    reason: err.to_string(),
                });
                self.diagnostics
                    .record(format!("Public key session error for {source}: {err}"));
                return Err(build_auth_error(&self.attempts, false));
            }
        }
        Ok(false)
    }

    async fn try_agent_keys(&mut self) -> Result<bool, AuthError> {
        let identities = match self.session.agent_identities().await {
            AgentKeySource::Unavailable(reason) => {
                self.diagnostics
                    .record(format!("SSH agent unavailable: {reason}"));
                self.attempts.push(AuthAttempt::AgentUnavailable { reason });
                return Ok(false);
            }
            AgentKeySource::Identities(identities) => identities,
        };
        self.diagnostics.record(format!(
            "SSH agent reported {} identity(ies)",
            identities.len()
        ));

        for identity in identities {
            if matches!(identity, AgentIdentity::Certificate { .. }) {
                self.diagnostics
                    .record("SSH agent certificate identity skipped (not supported)");
                continue;
            }
            let fingerprint = format_fingerprint(&identity.public_key());
            if !self.tracker.seen_fingerprints.insert(fingerprint.clone()) {
                self.diagnostics
                    .record(format!("SSH agent key skipped (duplicate {fingerprint})"));
                continue;
            }
            if self.tracker.tried >= MAX_PUBLIC_KEY_IDENTITIES {
                self.tracker.skipped_cap += 1;
                continue;
            }
            let is_rsa = identity.public_key().algorithm().is_rsa();
            let hash_alg = self
                .tracker
                .rsa_hash_for(self.session, is_rsa, self.diagnostics, &mut self.attempts)
                .await?;
            self.tracker.tried += 1;
            self.diagnostics
                .record(format!("SSH agent key attempt: {fingerprint}"));
            match self
                .session
                .authenticate_agent_identity(self.user, &identity, hash_alg)
                .await
            {
                Ok(AgentAuthOutcome::Auth(AuthResult::Success)) => {
                    self.diagnostics
                        .record(format!("SSH agent key accepted: {fingerprint}"));
                    return Ok(true);
                }
                Ok(AgentAuthOutcome::Auth(AuthResult::Failure {
                    remaining_methods,
                    partial_success,
                })) => {
                    let details = record_rejection_details(partial_success, &remaining_methods);
                    self.diagnostics
                        .record(format!("SSH agent key rejected: {fingerprint}{details}"));
                    self.last_remaining = Some(remaining_methods.clone());
                    self.attempts.push(AuthAttempt::KeyRejected {
                        source: format!("agent key {fingerprint}"),
                        fingerprint,
                        direct: false,
                        partial_success,
                        remaining_methods,
                    });
                }
                Ok(AgentAuthOutcome::SignError(reason)) => {
                    self.diagnostics.record(format!(
                        "SSH agent key signing failed: {fingerprint} ({reason})"
                    ));
                    self.attempts.push(AuthAttempt::AgentSignFailed {
                        fingerprint,
                        reason,
                    });
                }
                Err(err) => {
                    self.attempts.push(AuthAttempt::TransportError {
                        stage: format!("agent key ({fingerprint})"),
                        reason: err.to_string(),
                    });
                    self.diagnostics.record(format!(
                        "SSH agent key session error: {fingerprint} ({err})"
                    ));
                    return Err(build_auth_error(&self.attempts, false));
                }
            }
        }
        Ok(false)
    }

    async fn try_password(&mut self, password: &str) -> Result<bool, AuthError> {
        self.diagnostics.record("Password authentication attempted");
        match self
            .session
            .authenticate_password(self.user, password)
            .await
        {
            Ok(AuthResult::Success) => {
                self.diagnostics.record("Password authentication accepted");
                Ok(true)
            }
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success,
            }) => {
                let details = record_rejection_details(partial_success, &remaining_methods);
                self.diagnostics
                    .record(format!("Password rejected{details}"));
                self.last_remaining = Some(remaining_methods.clone());
                self.attempts.push(AuthAttempt::PasswordRejected {
                    partial_success,
                    remaining_methods,
                });
                Ok(false)
            }
            Err(err) => {
                self.attempts.push(AuthAttempt::TransportError {
                    stage: "password".into(),
                    reason: err.to_string(),
                });
                self.diagnostics
                    .record(format!("Password session error: {err}"));
                Err(build_auth_error(&self.attempts, false))
            }
        }
    }

    async fn try_keyboard_interactive(&mut self, password: &str) -> Result<bool, AuthError> {
        self.diagnostics
            .record("Keyboard-interactive authentication attempted");
        let mut response = match self
            .session
            .authenticate_keyboard_interactive_start(self.user)
            .await
        {
            Ok(response) => response,
            Err(err) => {
                self.attempts.push(AuthAttempt::TransportError {
                    stage: "keyboard-interactive".into(),
                    reason: err.to_string(),
                });
                self.diagnostics
                    .record(format!("Keyboard-interactive session error: {err}"));
                return Err(build_auth_error(&self.attempts, false));
            }
        };

        let mut rounds = 0usize;
        loop {
            match response {
                KeyboardInteractiveAuthResponse::Success => {
                    self.diagnostics
                        .record("Keyboard-interactive authentication accepted");
                    return Ok(true);
                }
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    let details = record_rejection_details(partial_success, &remaining_methods);
                    self.diagnostics
                        .record(format!("Keyboard-interactive rejected{details}"));
                    self.attempts
                        .push(AuthAttempt::KeyboardInteractiveRejected {
                            partial_success,
                            remaining_methods,
                        });
                    return Ok(false);
                }
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    let reason = if prompts.iter().any(|prompt| prompt.echo) {
                        "server requested echoed interactive input".to_string()
                    } else if prompts
                        .iter()
                        .any(|prompt| !is_password_prompt(&prompt.prompt))
                    {
                        "server requested interactive input other than a password".to_string()
                    } else {
                        String::new()
                    };
                    if !reason.is_empty() {
                        self.diagnostics
                            .record(format!("Keyboard-interactive skipped: {reason}"));
                        self.attempts
                            .push(AuthAttempt::KeyboardInteractiveSkipped { reason });
                        return Ok(false);
                    }
                    if rounds >= MAX_KEYBOARD_INTERACTIVE_ROUNDS {
                        self.diagnostics.record(format!(
                            "Keyboard-interactive stopped after {MAX_KEYBOARD_INTERACTIVE_ROUNDS} rounds"
                        ));
                        self.attempts
                            .push(AuthAttempt::KeyboardInteractiveRoundLimit {
                                max_rounds: MAX_KEYBOARD_INTERACTIVE_ROUNDS,
                            });
                        return Ok(false);
                    }
                    rounds += 1;
                    let responses = vec![password.to_owned(); prompts.len()];
                    self.diagnostics.record(format!(
                        "Keyboard-interactive responded to {} password prompt(s) (round {rounds})",
                        prompts.len()
                    ));
                    response = match self
                        .session
                        .authenticate_keyboard_interactive_respond(responses)
                        .await
                    {
                        Ok(next) => next,
                        Err(err) => {
                            self.attempts.push(AuthAttempt::TransportError {
                                stage: "keyboard-interactive".into(),
                                reason: err.to_string(),
                            });
                            self.diagnostics
                                .record(format!("Keyboard-interactive session error: {err}"));
                            return Err(build_auth_error(&self.attempts, false));
                        }
                    };
                }
            }
        }
    }
}

pub(crate) async fn authenticate<S: AuthSession>(
    session: &mut S,
    request: &AuthRequest<'_>,
    diagnostics: &SshDiagnostics,
) -> Result<(), AuthError> {
    let mut runner = AuthRunner::new(session, request.user, diagnostics);
    let password = request.password.filter(|p| !p.is_empty());
    let explicit_key = request.key_path.filter(|p| !p.is_empty());
    let mut credential_tried = false;

    if let Some(key_path) = explicit_key {
        credential_tried = true;
        if runner.try_file_key(key_path, password).await? {
            return Ok(());
        }
    }

    // The key path and the password are the only credentials the user typed,
    // so they go out before any key RSQL found on its own. A server that limits
    // failed attempts then sees them first.
    if let Some(password) = password {
        credential_tried = true;
        if remaining_allows(runner.last_remaining.as_ref(), MethodKind::Password)
            && runner.try_password(password).await?
        {
            return Ok(());
        }
        if remaining_allows(
            runner.last_remaining.as_ref(),
            MethodKind::KeyboardInteractive,
        ) && runner.try_keyboard_interactive(password).await?
        {
            return Ok(());
        }
    }

    if runner.try_agent_keys().await? {
        return Ok(());
    }

    if explicit_key.is_none() {
        for path in request.default_identity_paths {
            let path_str = path.to_string_lossy();
            if runner.try_file_key(&path_str, password).await? {
                return Ok(());
            }
        }
    }

    if runner.tracker.skipped_cap > 0 {
        runner.diagnostics.record(format!(
            "Skipped {} untried public-key identity(ies) (limit {MAX_PUBLIC_KEY_IDENTITIES})",
            runner.tracker.skipped_cap
        ));
    }

    // A key that RSQL offered counts as a credential even though the user did
    // not type it.
    credential_tried |= runner.tracker.tried > 0;
    runner.diagnostics.record("Authentication failed");
    Err(build_auth_error(&runner.attempts, !credential_tried))
}

fn summarize_attempt(attempt: &AuthAttempt) -> Option<String> {
    match attempt {
        AuthAttempt::KeyLoaded { .. } => None,
        AuthAttempt::KeyUnusable { source, reason } => {
            Some(format!("key {source}: unusable ({reason})"))
        }
        AuthAttempt::KeySkipped { source, reason } => {
            Some(format!("key {source}: skipped ({reason})"))
        }
        AuthAttempt::KeyRejected {
            source,
            direct,
            partial_success,
            remaining_methods,
            ..
        } => {
            let mode = if *direct { " (direct-signed)" } else { "" };
            let details = record_rejection_details(*partial_success, remaining_methods);
            Some(format!("key {source}{mode}: rejected{details}"))
        }
        AuthAttempt::AgentUnavailable { reason } => Some(format!("agent: unavailable ({reason})")),
        AuthAttempt::AgentSignFailed {
            fingerprint,
            reason,
        } => Some(format!(
            "agent key {fingerprint}: signing failed ({reason})"
        )),
        AuthAttempt::PasswordRejected {
            partial_success,
            remaining_methods,
        } => {
            let details = record_rejection_details(*partial_success, remaining_methods);
            Some(format!("password: rejected{details}"))
        }
        AuthAttempt::KeyboardInteractiveSkipped { reason } => {
            Some(format!("keyboard-interactive: skipped ({reason})"))
        }
        AuthAttempt::KeyboardInteractiveRejected {
            partial_success,
            remaining_methods,
        } => {
            let details = record_rejection_details(*partial_success, remaining_methods);
            Some(format!("keyboard-interactive: rejected{details}"))
        }
        AuthAttempt::KeyboardInteractiveRoundLimit { max_rounds } => Some(format!(
            "keyboard-interactive: stopped after {max_rounds} rounds"
        )),
        AuthAttempt::TransportError { stage, reason } => {
            Some(format!("{stage}: session error ({reason})"))
        }
    }
}

fn build_auth_error(attempts: &[AuthAttempt], no_credentials: bool) -> AuthError {
    let message = if no_credentials {
        "SSH authentication failed: no authentication method succeeded (no key file, agent identity, default identity, or password available). Enable Debug SSH session and run Test Connection for details.".to_string()
    } else {
        let details = attempts
            .iter()
            .filter_map(summarize_attempt)
            .collect::<Vec<_>>()
            .join("; ");
        if details.is_empty() {
            "SSH authentication failed: all methods exhausted. Enable Debug SSH session and run Test Connection for details.".to_string()
        } else {
            format!("SSH authentication failed: {details}")
        }
    };
    AuthError {
        message,
        attempts: attempts.to_vec(),
    }
}

#[allow(dead_code)]
fn method_set(methods: &[MethodKind]) -> MethodSet {
    MethodSet::from(methods)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::path::Path;

    use russh::client::Prompt;
    use russh::keys::pkcs8::encode_pkcs8_encrypted;
    use russh::keys::ssh_key::LineEnding;
    use russh::keys::{Algorithm, PrivateKey, PublicKey};
    use tempfile::TempDir;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum RecordedCall {
        BestRsaHash,
        PublicKey {
            fingerprint: String,
            hash_alg: Option<HashAlg>,
            direct: bool,
        },
        AgentList,
        AgentKey {
            fingerprint: String,
            hash_alg: Option<HashAlg>,
        },
        Password,
        KeyboardInteractiveStart,
        KeyboardInteractiveRespond {
            count: usize,
        },
    }

    struct FakeAuthSession {
        rsa_hash: Result<Option<Option<HashAlg>>, russh::Error>,
        pubkey_results: VecDeque<Result<AuthResult, russh::Error>>,
        pubkey_direct_results: VecDeque<Result<AuthResult, russh::Error>>,
        agent_source: AgentKeySource,
        agent_results: VecDeque<Result<AgentAuthOutcome, russh::Error>>,
        password_results: VecDeque<Result<AuthResult, russh::Error>>,
        ki_start_result: Option<Result<KeyboardInteractiveAuthResponse, russh::Error>>,
        ki_respond_results: VecDeque<Result<KeyboardInteractiveAuthResponse, russh::Error>>,
        calls: Vec<RecordedCall>,
    }

    impl Default for FakeAuthSession {
        fn default() -> Self {
            Self {
                rsa_hash: Ok(None),
                pubkey_results: VecDeque::new(),
                pubkey_direct_results: VecDeque::new(),
                agent_source: AgentKeySource::Unavailable("no SSH agent configured".into()),
                agent_results: VecDeque::new(),
                password_results: VecDeque::new(),
                ki_start_result: None,
                ki_respond_results: VecDeque::new(),
                calls: Vec::new(),
            }
        }
    }

    impl FakeAuthSession {
        fn failure(methods: &[MethodKind], partial_success: bool) -> AuthResult {
            AuthResult::Failure {
                remaining_methods: method_set(methods),
                partial_success,
            }
        }

        fn ki_failure(
            methods: &[MethodKind],
            partial_success: bool,
        ) -> KeyboardInteractiveAuthResponse {
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods: method_set(methods),
                partial_success,
            }
        }

        fn fingerprint_of(public_key: &PublicKey) -> String {
            public_key.fingerprint(HashAlg::Sha256).to_string()
        }
    }

    impl AuthSession for FakeAuthSession {
        async fn best_supported_rsa_hash(
            &mut self,
        ) -> Result<Option<Option<HashAlg>>, russh::Error> {
            self.calls.push(RecordedCall::BestRsaHash);
            match &self.rsa_hash {
                Ok(value) => Ok(*value),
                Err(_) => Err(russh::Error::Disconnect),
            }
        }

        async fn authenticate_publickey(
            &mut self,
            _user: &str,
            key: PrivateKeyWithHashAlg,
        ) -> Result<AuthResult, russh::Error> {
            self.calls.push(RecordedCall::PublicKey {
                fingerprint: Self::fingerprint_of(key.public_key()),
                hash_alg: key.hash_alg(),
                direct: false,
            });
            self.pubkey_results
                .pop_front()
                .unwrap_or_else(|| Ok(Self::failure(&[], false)))
        }

        async fn authenticate_publickey_direct(
            &mut self,
            _user: &str,
            key: PrivateKeyWithHashAlg,
        ) -> Result<AuthResult, russh::Error> {
            self.calls.push(RecordedCall::PublicKey {
                fingerprint: Self::fingerprint_of(key.public_key()),
                hash_alg: key.hash_alg(),
                direct: true,
            });
            self.pubkey_direct_results
                .pop_front()
                .unwrap_or_else(|| Ok(Self::failure(&[], false)))
        }

        async fn agent_identities(&mut self) -> AgentKeySource {
            self.calls.push(RecordedCall::AgentList);
            match &self.agent_source {
                AgentKeySource::Unavailable(reason) => AgentKeySource::Unavailable(reason.clone()),
                AgentKeySource::Identities(ids) => AgentKeySource::Identities(ids.clone()),
            }
        }

        async fn authenticate_agent_identity(
            &mut self,
            _user: &str,
            identity: &AgentIdentity,
            hash_alg: Option<HashAlg>,
        ) -> Result<AgentAuthOutcome, russh::Error> {
            self.calls.push(RecordedCall::AgentKey {
                fingerprint: Self::fingerprint_of(&identity.public_key()),
                hash_alg,
            });
            self.agent_results
                .pop_front()
                .unwrap_or_else(|| Ok(AgentAuthOutcome::Auth(Self::failure(&[], false))))
        }

        async fn authenticate_password(
            &mut self,
            _user: &str,
            _password: &str,
        ) -> Result<AuthResult, russh::Error> {
            self.calls.push(RecordedCall::Password);
            self.password_results
                .pop_front()
                .unwrap_or_else(|| Ok(Self::failure(&[], false)))
        }

        async fn authenticate_keyboard_interactive_start(
            &mut self,
            _user: &str,
        ) -> Result<KeyboardInteractiveAuthResponse, russh::Error> {
            self.calls.push(RecordedCall::KeyboardInteractiveStart);
            self.ki_start_result
                .take()
                .unwrap_or_else(|| Ok(Self::ki_failure(&[], false)))
        }

        async fn authenticate_keyboard_interactive_respond(
            &mut self,
            responses: Vec<String>,
        ) -> Result<KeyboardInteractiveAuthResponse, russh::Error> {
            self.calls.push(RecordedCall::KeyboardInteractiveRespond {
                count: responses.len(),
            });
            self.ki_respond_results
                .pop_front()
                .unwrap_or_else(|| Ok(Self::ki_failure(&[], false)))
        }
    }

    fn write_ed25519_key(dir: &TempDir, name: &str) -> (PathBuf, PrivateKey) {
        let key =
            PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("generate ed25519 key");
        let path = dir.path().join(name);
        let encoded = key
            .to_openssh(LineEnding::LF)
            .expect("encode openssh ed25519 key");
        fs::write(&path, encoded.as_bytes()).expect("write ed25519 key");
        (path, key)
    }

    fn write_encrypted_ed25519_key(
        dir: &TempDir,
        name: &str,
        passphrase: &str,
    ) -> (PathBuf, PrivateKey) {
        let key =
            PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("generate ed25519 key");
        let encrypted =
            encode_pkcs8_encrypted(passphrase.as_bytes(), 10, &key).expect("encrypt pkcs8 key");
        let path = dir.path().join(name);
        fs::write(&path, encrypted).expect("write encrypted key");
        (path, key)
    }

    fn write_rsa_key(dir: &TempDir, name: &str) -> (PathBuf, PrivateKey) {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Rsa { hash: None })
            .expect("generate rsa key");
        let path = dir.path().join(name);
        let encoded = key
            .to_openssh(LineEnding::LF)
            .expect("encode openssh rsa key");
        fs::write(&path, encoded.as_bytes()).expect("write rsa key");
        (path, key)
    }

    fn make_agent_key() -> AgentIdentity {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .expect("generate agent ed25519 key");
        AgentIdentity::PublicKey {
            key: key.public_key().clone(),
            comment: "test-agent-key".into(),
        }
    }

    fn key_path_str(path: &Path) -> &str {
        path.to_str().expect("utf8 temp path")
    }

    #[test]
    fn unencrypted_key_loads_without_password() {
        let dir = TempDir::new().unwrap();
        let (path, expected) = write_ed25519_key(&dir, "id_ed25519");

        let loaded = keys::load_secret_key(expand_key_path(&format!("{} ", path.display())), None)
            .expect("load unencrypted key from a path with trailing whitespace");
        assert_eq!(
            loaded.public_key().fingerprint(HashAlg::Sha256),
            expected.public_key().fingerprint(HashAlg::Sha256)
        );
    }

    #[test]
    fn expand_key_path_expands_tilde_prefix() {
        let home = Path::new("/Users/tester");
        assert_eq!(
            expand_key_path_with_home("~/.ssh/id_rsa", Some(home)),
            PathBuf::from("/Users/tester/.ssh/id_rsa")
        );
        assert_eq!(
            expand_key_path_with_home("~", Some(home)),
            PathBuf::from("/Users/tester")
        );
        assert_eq!(
            expand_key_path_with_home("/abs/path/id_rsa", Some(home)),
            PathBuf::from("/abs/path/id_rsa")
        );
        assert_eq!(
            expand_key_path_with_home("~other/.ssh/id_rsa", Some(home)),
            PathBuf::from("~other/.ssh/id_rsa")
        );
        assert_eq!(
            expand_key_path_with_home("~/.ssh/id_rsa", None),
            PathBuf::from("~/.ssh/id_rsa")
        );
        assert_eq!(
            expand_key_path_with_home(" ~/.ssh/id_rsa \n", Some(home)),
            PathBuf::from("/Users/tester/.ssh/id_rsa"),
            "pasted paths keep their surrounding whitespace"
        );
    }

    #[tokio::test]
    async fn key_file_only_success_skips_password_methods() {
        let dir = TempDir::new().unwrap();
        let (path, key) = write_ed25519_key(&dir, "id_ed25519");
        let expected_fp = FakeAuthSession::fingerprint_of(key.public_key());

        let mut session = FakeAuthSession::default();
        session.pubkey_results.push_back(Ok(AuthResult::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("key-only auth should succeed");

        assert_eq!(
            session.calls,
            vec![RecordedCall::PublicKey {
                fingerprint: expected_fp,
                hash_alg: None,
                direct: false,
            }]
        );
        let log = diag.render().unwrap();
        assert!(!log.contains("Password"));
        assert!(!log.contains("Keyboard-interactive"));
    }

    #[tokio::test]
    async fn encrypted_key_without_passphrase_reports_specific_failure() {
        let dir = TempDir::new().unwrap();
        let passphrase = "secret-key-passphrase-xyz";
        let (path, _) = write_encrypted_ed25519_key(&dir, "id_encrypted", passphrase);
        let agent_key = make_agent_key();

        let mut session = FakeAuthSession {
            agent_source: AgentKeySource::Identities(vec![agent_key]),
            ..Default::default()
        };
        session
            .agent_results
            .push_back(Ok(AgentAuthOutcome::Auth(AuthResult::Success)));

        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("should fall back to agent after encrypted key fails");

        assert!(
            !session
                .calls
                .iter()
                .any(|call| matches!(call, RecordedCall::PublicKey { .. })),
            "unusable encrypted key must not be offered"
        );
        let log = diag.render().unwrap();
        assert!(!log.contains(passphrase));
        assert!(
            log.to_lowercase().contains("encrypted") || log.to_lowercase().contains("passphrase"),
            "expected specific encrypted/passphrase reason in log: {log}"
        );
    }

    #[tokio::test]
    async fn wrong_key_falls_back_to_password() {
        let dir = TempDir::new().unwrap();
        let (path, key) = write_ed25519_key(&dir, "id_wrong");
        let fp = FakeAuthSession::fingerprint_of(key.public_key());

        let mut session = FakeAuthSession::default();
        session
            .pubkey_results
            .push_back(Ok(FakeAuthSession::failure(&[MethodKind::Password], false)));
        session.password_results.push_back(Ok(AuthResult::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: Some("ssh-pass-secret"),
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("password fallback should succeed");

        assert_eq!(
            session.calls,
            vec![
                RecordedCall::PublicKey {
                    fingerprint: fp,
                    hash_alg: None,
                    direct: false,
                },
                RecordedCall::Password,
            ]
        );
        assert!(!diag.render().unwrap().contains("ssh-pass-secret"));
    }

    #[tokio::test]
    async fn rsa_key_uses_best_server_hash() {
        let dir = TempDir::new().unwrap();
        let (path, key) = write_rsa_key(&dir, "id_rsa");
        let fp = FakeAuthSession::fingerprint_of(key.public_key());

        let cases = [
            (
                Some(Some(HashAlg::Sha512)),
                Some(HashAlg::Sha512),
                "rsa-sha2-512",
            ),
            (
                Some(Some(HashAlg::Sha256)),
                Some(HashAlg::Sha256),
                "rsa-sha2-256",
            ),
            (Some(None), None, "ssh-rsa"),
            (None, None, "rsa"),
        ];

        for (advertised, expected_hash, expected_label) in cases {
            let mut session = FakeAuthSession {
                rsa_hash: Ok(advertised),
                ..Default::default()
            };
            session.pubkey_results.push_back(Ok(AuthResult::Success));

            let request = AuthRequest {
                user: "ubuntu",
                password: None,
                key_path: Some(key_path_str(&path)),
                default_identity_paths: &[],
            };
            let diag = SshDiagnostics::enabled();

            authenticate(&mut session, &request, &diag)
                .await
                .expect("rsa key auth should succeed");

            assert_eq!(
                session.calls,
                vec![
                    RecordedCall::BestRsaHash,
                    RecordedCall::PublicKey {
                        fingerprint: fp.clone(),
                        hash_alg: expected_hash,
                        direct: false,
                    },
                ],
                "unexpected calls for advertised={advertised:?}"
            );
            let log = diag.render().unwrap().to_lowercase();
            assert!(
                log.contains(expected_label),
                "expected '{expected_label}' in log: {log}"
            );
        }
    }

    #[tokio::test]
    async fn direct_signed_publickey_fallback_is_recorded() {
        let dir = TempDir::new().unwrap();
        let (path, key) = write_ed25519_key(&dir, "id_ed25519");
        let fp = FakeAuthSession::fingerprint_of(key.public_key());

        let mut session = FakeAuthSession::default();
        session
            .pubkey_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::PublicKey],
                false,
            )));
        session
            .pubkey_direct_results
            .push_back(Ok(AuthResult::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("direct signed publickey fallback should succeed");

        assert_eq!(
            session.calls,
            vec![
                RecordedCall::PublicKey {
                    fingerprint: fp.clone(),
                    hash_alg: None,
                    direct: false,
                },
                RecordedCall::PublicKey {
                    fingerprint: fp,
                    hash_alg: None,
                    direct: true,
                },
            ]
        );
        let log = diag.render().unwrap().to_lowercase();
        assert!(
            log.contains("direct"),
            "expected direct attempt in log: {log}"
        );
    }

    #[tokio::test]
    async fn agent_identities_are_tried_after_explicit_key() {
        let dir = TempDir::new().unwrap();
        let (explicit_path, explicit_key) = write_ed25519_key(&dir, "explicit");
        let (default_path, _default_key) = write_ed25519_key(&dir, "id_ed25519");
        let agent_key = make_agent_key();
        let explicit_fp = FakeAuthSession::fingerprint_of(explicit_key.public_key());
        let agent_fp = FakeAuthSession::fingerprint_of(&agent_key.public_key());

        let mut session = FakeAuthSession {
            agent_source: AgentKeySource::Identities(vec![agent_key]),
            ..Default::default()
        };
        session
            .pubkey_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::PublicKey],
                false,
            )));
        session
            .pubkey_direct_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::PublicKey],
                false,
            )));
        session
            .agent_results
            .push_back(Ok(AgentAuthOutcome::Auth(AuthResult::Success)));

        let defaults = [default_path];
        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: Some(key_path_str(&explicit_path)),
            default_identity_paths: &defaults,
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("agent fallback should succeed");

        assert_eq!(
            session.calls,
            vec![
                RecordedCall::PublicKey {
                    fingerprint: explicit_fp,
                    hash_alg: None,
                    direct: false,
                },
                RecordedCall::PublicKey {
                    fingerprint: FakeAuthSession::fingerprint_of(explicit_key.public_key()),
                    hash_alg: None,
                    direct: true,
                },
                RecordedCall::AgentList,
                RecordedCall::AgentKey {
                    fingerprint: agent_fp,
                    hash_alg: None,
                },
            ]
        );
    }

    #[tokio::test]
    async fn unavailable_agent_falls_back_to_default_identity() {
        let dir = TempDir::new().unwrap();
        let (id_ed25519_path, id_ed25519_key) = write_ed25519_key(&dir, "id_ed25519");
        let (id_ecdsa_path, _) = write_ed25519_key(&dir, "id_ecdsa");
        let fp = FakeAuthSession::fingerprint_of(id_ed25519_key.public_key());

        let mut session = FakeAuthSession::default();
        session.pubkey_results.push_back(Ok(AuthResult::Success));

        let defaults = [id_ed25519_path, id_ecdsa_path];
        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: None,
            default_identity_paths: &defaults,
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("default identity fallback should succeed");

        assert_eq!(
            session.calls,
            vec![
                RecordedCall::AgentList,
                RecordedCall::PublicKey {
                    fingerprint: fp,
                    hash_alg: None,
                    direct: false,
                },
            ]
        );
    }

    #[tokio::test]
    async fn password_is_tried_before_default_identities() {
        let dir = TempDir::new().unwrap();
        let (default_path, default_key) = write_ed25519_key(&dir, "id_ed25519");
        let fp = FakeAuthSession::fingerprint_of(default_key.public_key());
        let defaults = [default_path];

        // The password is what the user typed, so it goes out before any key
        // that RSQL found on its own.
        let mut session = FakeAuthSession::default();
        session
            .pubkey_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::PublicKey],
                false,
            )));
        session.password_results.push_back(Ok(AuthResult::Success));
        let request = AuthRequest {
            user: "ubuntu",
            password: Some("typed-password"),
            key_path: None,
            default_identity_paths: &defaults,
        };
        authenticate(&mut session, &request, &SshDiagnostics::disabled())
            .await
            .expect("password should succeed");
        assert_eq!(session.calls, vec![RecordedCall::Password]);

        // A rejected password hands over to the keys RSQL found.
        let mut session = FakeAuthSession::default();
        session
            .password_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::PublicKey],
                false,
            )));
        session.pubkey_results.push_back(Ok(AuthResult::Success));
        let request = AuthRequest {
            user: "ubuntu",
            password: Some("typed-password"),
            key_path: None,
            default_identity_paths: &defaults,
        };
        authenticate(&mut session, &request, &SshDiagnostics::disabled())
            .await
            .expect("default key should succeed after a rejected password");
        assert_eq!(
            session.calls,
            vec![
                RecordedCall::Password,
                RecordedCall::AgentList,
                RecordedCall::PublicKey {
                    fingerprint: fp,
                    hash_alg: None,
                    direct: false,
                },
            ]
        );
    }

    #[tokio::test]
    async fn duplicate_agent_and_default_keys_are_attempted_once() {
        let dir = TempDir::new().unwrap();
        let (default_path, key) = write_ed25519_key(&dir, "id_ed25519");
        let fp = FakeAuthSession::fingerprint_of(key.public_key());
        let same_agent_key = AgentIdentity::PublicKey {
            key: key.public_key().clone(),
            comment: "duplicate".into(),
        };

        let mut session = FakeAuthSession {
            agent_source: AgentKeySource::Identities(vec![same_agent_key]),
            ..Default::default()
        };
        session
            .agent_results
            .push_back(Ok(AgentAuthOutcome::Auth(FakeAuthSession::failure(
                &[MethodKind::PublicKey],
                false,
            ))));

        let defaults = [default_path];
        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: None,
            default_identity_paths: &defaults,
        };
        let diag = SshDiagnostics::enabled();

        let err = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("should fail after single attempt");
        let key_attempts = session
            .calls
            .iter()
            .filter(|call| {
                matches!(
                    call,
                    RecordedCall::AgentKey { fingerprint, .. }
                        | RecordedCall::PublicKey { fingerprint, .. }
                        if fingerprint == &fp
                )
            })
            .count();
        assert_eq!(key_attempts, 1, "duplicate key must only be attempted once");
        assert!(!err.message.is_empty());
    }

    #[tokio::test]
    async fn public_key_identity_cap_is_enforced() {
        let identities: Vec<AgentIdentity> = (0..(MAX_PUBLIC_KEY_IDENTITIES + 5))
            .map(|_| make_agent_key())
            .collect();

        let mut session = FakeAuthSession {
            agent_source: AgentKeySource::Identities(identities),
            ..Default::default()
        };
        for _ in 0..(MAX_PUBLIC_KEY_IDENTITIES + 5) {
            session
                .agent_results
                .push_back(Ok(AgentAuthOutcome::Auth(FakeAuthSession::failure(
                    &[MethodKind::PublicKey],
                    false,
                ))));
        }

        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: None,
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        let _ = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("all capped identities rejected");

        let agent_attempts = session
            .calls
            .iter()
            .filter(|call| matches!(call, RecordedCall::AgentKey { .. }))
            .count();
        assert_eq!(agent_attempts, MAX_PUBLIC_KEY_IDENTITIES);
        let log = diag.render().unwrap().to_lowercase();
        assert!(
            log.contains("5") && (log.contains("skipped") || log.contains("untried")),
            "expected remaining count diagnostic in log: {log}"
        );
    }

    #[tokio::test]
    async fn password_rejection_falls_back_to_keyboard_interactive() {
        let secret_password = "keyboard-interactive-secret-value";
        let mut session = FakeAuthSession::default();
        session
            .password_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::KeyboardInteractive],
                false,
            )));
        session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
            name: "Auth".into(),
            instructions: "Enter password".into(),
            prompts: vec![Prompt {
                prompt: "Password:".into(),
                echo: false,
            }],
        }));
        session
            .ki_respond_results
            .push_back(Ok(KeyboardInteractiveAuthResponse::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: Some(secret_password),
            key_path: None,
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("keyboard-interactive fallback should succeed");

        assert_eq!(
            session.calls,
            vec![
                RecordedCall::Password,
                RecordedCall::KeyboardInteractiveStart,
                RecordedCall::KeyboardInteractiveRespond { count: 1 },
            ]
        );
        assert!(!diag.render().unwrap().contains(secret_password));
    }

    #[tokio::test]
    async fn keyboard_interactive_rejects_unsupported_echo_prompts() {
        let secret_password = "must-not-be-sent-on-echo";
        let mut session = FakeAuthSession::default();
        session
            .password_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::KeyboardInteractive],
                false,
            )));
        session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
            name: "OTP".into(),
            instructions: "Enter verification code".into(),
            prompts: vec![Prompt {
                prompt: "Code:".into(),
                echo: true,
            }],
        }));

        let request = AuthRequest {
            user: "ubuntu",
            password: Some(secret_password),
            key_path: None,
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        let err = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("echoed prompt must not be answered automatically");

        assert!(
            !session
                .calls
                .iter()
                .any(|call| matches!(call, RecordedCall::KeyboardInteractiveRespond { .. }))
        );
        assert!(!err.message.contains(secret_password));
        assert!(!diag.render().unwrap().contains(secret_password));
        assert!(
            err.attempts
                .iter()
                .any(|attempt| matches!(attempt, AuthAttempt::KeyboardInteractiveSkipped { .. }))
        );
    }

    #[tokio::test]
    async fn keyboard_interactive_sends_password_only_to_password_prompts() {
        let secret_password = "must-not-be-sent-as-token";
        let mut session = FakeAuthSession::default();
        session
            .password_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::KeyboardInteractive],
                false,
            )));
        session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
            name: "MFA".into(),
            instructions: "Enter your token".into(),
            prompts: vec![Prompt {
                prompt: "Token:".into(),
                echo: false,
            }],
        }));
        session
            .ki_respond_results
            .push_back(Ok(KeyboardInteractiveAuthResponse::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: Some(secret_password),
            key_path: None,
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        let err = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("a token prompt must not be answered with the password");

        assert!(
            !session
                .calls
                .iter()
                .any(|call| matches!(call, RecordedCall::KeyboardInteractiveRespond { .. }))
        );
        assert!(
            err.attempts
                .iter()
                .any(|attempt| matches!(attempt, AuthAttempt::KeyboardInteractiveSkipped { .. }))
        );
        assert!(!err.message.contains(secret_password));
        assert!(!diag.render().unwrap().contains(secret_password));
    }

    #[tokio::test]
    async fn keyboard_interactive_round_limit_is_enforced() {
        let mut session = FakeAuthSession::default();
        session
            .password_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::KeyboardInteractive],
                false,
            )));
        session.ki_start_result = Some(Ok(KeyboardInteractiveAuthResponse::InfoRequest {
            name: "Challenge".into(),
            instructions: "".into(),
            prompts: vec![Prompt {
                prompt: "Password:".into(),
                echo: false,
            }],
        }));
        for _ in 0..(MAX_KEYBOARD_INTERACTIVE_ROUNDS + 3) {
            session.ki_respond_results.push_back(Ok(
                KeyboardInteractiveAuthResponse::InfoRequest {
                    name: "Challenge".into(),
                    instructions: "".into(),
                    prompts: vec![Prompt {
                        prompt: "Password:".into(),
                        echo: false,
                    }],
                },
            ));
        }

        let request = AuthRequest {
            user: "ubuntu",
            password: Some("pw-secret"),
            key_path: None,
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        let err = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("round limit should stop keyboard-interactive");

        let rounds = session
            .calls
            .iter()
            .filter(|call| matches!(call, RecordedCall::KeyboardInteractiveRespond { .. }))
            .count();
        assert_eq!(rounds, MAX_KEYBOARD_INTERACTIVE_ROUNDS);
        assert!(err.attempts.iter().any(|attempt| matches!(
            attempt,
            AuthAttempt::KeyboardInteractiveRoundLimit { max_rounds }
                if *max_rounds == MAX_KEYBOARD_INTERACTIVE_ROUNDS
        )));
        assert!(!diag.render().unwrap().contains("pw-secret"));
    }

    #[tokio::test]
    async fn partial_success_requires_another_method() {
        let dir = TempDir::new().unwrap();
        let (path, _) = write_ed25519_key(&dir, "id_partial");

        let mut session = FakeAuthSession::default();
        session
            .pubkey_results
            .push_back(Ok(FakeAuthSession::failure(&[MethodKind::Password], true)));
        session.password_results.push_back(Ok(AuthResult::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: Some("second-factor-pass"),
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        authenticate(&mut session, &request, &diag)
            .await
            .expect("second method after partial success should succeed");

        assert!(session.calls.contains(&RecordedCall::Password));
        assert!(diag.render().unwrap().to_lowercase().contains("partial"));
    }

    #[tokio::test]
    async fn transport_error_stops_attempts_and_preserves_history() {
        let dir = TempDir::new().unwrap();
        let (path, _) = write_ed25519_key(&dir, "id_first");

        let mut session = FakeAuthSession::default();
        session
            .pubkey_results
            .push_back(Err(russh::Error::Disconnect));
        session.password_results.push_back(Ok(AuthResult::Success));

        let request = AuthRequest {
            user: "ubuntu",
            password: Some("should-not-be-tried"),
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        let err = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("transport error must abort immediately");

        assert!(!session.calls.contains(&RecordedCall::Password));
        assert!(
            err.attempts
                .iter()
                .any(|attempt| matches!(attempt, AuthAttempt::TransportError { .. }))
        );
        assert!(
            !err.message.is_empty() && !err.message.contains("should-not-be-tried"),
            "error should retain history without leaking secret: {}",
            err.message
        );
    }

    #[tokio::test]
    async fn all_methods_exhausted_error_names_each_attempt() {
        let dir = TempDir::new().unwrap();
        let (path, _) = write_ed25519_key(&dir, "id_exhausted");
        let agent_key = make_agent_key();
        let secret_password = "exhausted-secret-password";

        let mut session = FakeAuthSession {
            agent_source: AgentKeySource::Identities(vec![agent_key]),
            ..Default::default()
        };
        session
            .pubkey_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::PublicKey, MethodKind::Password],
                false,
            )));
        session
            .pubkey_direct_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::PublicKey, MethodKind::Password],
                false,
            )));
        session
            .agent_results
            .push_back(Ok(AgentAuthOutcome::Auth(FakeAuthSession::failure(
                &[MethodKind::Password, MethodKind::KeyboardInteractive],
                false,
            ))));
        session
            .password_results
            .push_back(Ok(FakeAuthSession::failure(
                &[MethodKind::KeyboardInteractive],
                false,
            )));
        session.ki_start_result = Some(Ok(FakeAuthSession::ki_failure(&[], false)));

        let request = AuthRequest {
            user: "ubuntu",
            password: Some(secret_password),
            key_path: Some(key_path_str(&path)),
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::enabled();

        let err = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("all methods exhausted");
        let msg = err.message.to_lowercase();
        assert!(msg.contains("id_exhausted"), "missing explicit key: {msg}");
        assert!(msg.contains("agent"), "missing agent outcome: {msg}");
        assert!(msg.contains("password"), "missing password outcome: {msg}");
        assert!(
            msg.contains("keyboard-interactive"),
            "missing keyboard-interactive outcome: {msg}"
        );
        assert!(!err.message.contains(secret_password));
    }

    #[tokio::test]
    async fn no_available_credentials_returns_actionable_error() {
        let mut session = FakeAuthSession::default();
        let request = AuthRequest {
            user: "ubuntu",
            password: None,
            key_path: None,
            default_identity_paths: &[],
        };
        let diag = SshDiagnostics::disabled();

        let err = authenticate(&mut session, &request, &diag)
            .await
            .expect_err("no credentials should fail");
        let msg = err.message.to_lowercase();
        assert!(
            msg.contains("debug"),
            "expected error to direct user to debug logging: {msg}"
        );
        assert_eq!(diag.render(), None);
    }
}
