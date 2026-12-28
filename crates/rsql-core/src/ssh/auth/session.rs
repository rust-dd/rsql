use std::time::Duration;

use russh::AgentAuthError;
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg};

use crate::ssh::diagnostics::SshDiagnostics;
use crate::ssh::{Client, DisconnectSlot};

const AGENT_TIMEOUT: Duration = Duration::from_secs(10);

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

    /// Why the connection ended, or `None` while it is open.
    fn disconnect_reason(&self) -> Option<String> {
        None
    }
}

type DynAgentClient = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

pub(crate) struct RusshAuthSession<'a> {
    handle: &'a mut client::Handle<Client>,
    agent: Option<DynAgentClient>,
    disconnect: &'a DisconnectSlot,
    diagnostics: &'a SshDiagnostics,
}

impl<'a> RusshAuthSession<'a> {
    pub(in crate::ssh) fn new(
        handle: &'a mut client::Handle<Client>,
        disconnect: &'a DisconnectSlot,
        diagnostics: &'a SshDiagnostics,
    ) -> Self {
        Self {
            handle,
            agent: None,
            disconnect,
            diagnostics,
        }
    }

    async fn list_agent_identities(&mut self) -> AgentKeySource {
        let mut agent = match connect_agent().await {
            Ok(agent) => agent,
            Err(reason) => return AgentKeySource::Unavailable(reason),
        };
        // Agents without `session-bind@openssh.com` still sign with regular keys;
        // a key that needs the binding fails when it signs.
        if let Some(binding) = self.handle.agent_session_binding()
            && let Err(err) = agent.bind_session(binding, false).await
        {
            self.diagnostics.record(format!(
                "SSH agent session binding unavailable ({err}); continuing"
            ));
        }
        match agent.request_identities().await {
            Ok(identities) => {
                self.agent = Some(agent);
                AgentKeySource::Identities(identities)
            }
            Err(err) => AgentKeySource::Unavailable(format!("failed to list identities: {err}")),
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

    async fn agent_identities(&mut self) -> AgentKeySource {
        match tokio::time::timeout(AGENT_TIMEOUT, self.list_agent_identities()).await {
            Ok(source) => source,
            Err(_) => AgentKeySource::Unavailable(format!(
                "no answer within {}s",
                AGENT_TIMEOUT.as_secs()
            )),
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

    fn disconnect_reason(&self) -> Option<String> {
        self.disconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}
