use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use russh::client::{AuthResult, KeyboardInteractiveAuthResponse, Prompt};
use russh::keys::agent::AgentIdentity;
use russh::keys::ssh_key::LineEnding;
use russh::keys::{self, Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey};
use russh::{MethodKind, MethodSet};
use tempfile::TempDir;

use super::keys::{expand_key_path, expand_key_path_with_home};
use super::session::{AgentAuthOutcome, AgentKeySource};
use super::*;

mod key_files;
mod methods;

fn method_set(methods: &[MethodKind]) -> MethodSet {
    MethodSet::from(methods)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecordedCall {
    BestRsaHash,
    PublicKey {
        fingerprint: String,
        hash_alg: Option<HashAlg>,
    },
    AgentList,
    AgentKey {
        fingerprint: String,
        hash_alg: Option<HashAlg>,
    },
    Password,
    KeyboardInteractiveStart,
    KeyboardInteractiveRespond {
        answers: Vec<String>,
    },
}

struct FakeAuthSession {
    rsa_hash: Result<Option<Option<HashAlg>>, russh::Error>,
    pubkey_results: VecDeque<Result<AuthResult, russh::Error>>,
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
    async fn best_supported_rsa_hash(&mut self) -> Result<Option<Option<HashAlg>>, russh::Error> {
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
        });
        self.pubkey_results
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
        self.calls
            .push(RecordedCall::KeyboardInteractiveRespond { answers: responses });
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
    let encrypted = key
        .encrypt(&mut rand::rng(), passphrase)
        .expect("encrypt openssh key")
        .to_openssh(LineEnding::LF)
        .expect("encode openssh key");
    let path = dir.path().join(name);
    fs::write(&path, encrypted.as_bytes()).expect("write encrypted key");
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
