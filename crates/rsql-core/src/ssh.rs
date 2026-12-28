use std::sync::{Arc, Mutex};

pub(crate) mod auth;
pub(crate) mod diagnostics;
pub(crate) mod host_keys;
use tokio::net::TcpListener;
use tokio::sync::watch;

use russh::client;
use russh::keys;

pub struct SshTunnel {
    pub local_port: u16,
    shutdown_tx: watch::Sender<bool>,
    accept_loop: Option<tokio::task::JoinHandle<()>>,
    last_proxy_error: Arc<Mutex<Option<String>>>,
}

impl SshTunnel {
    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// The most recent forwarding failure, or `None` when none was recorded.
    /// A poisoned lock still holds that value, so read it rather than panic.
    pub(crate) fn last_proxy_error(&self) -> Option<String> {
        self.last_proxy_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Returns once the local listener is closed.
    pub async fn close(mut self) {
        self.stop();
        if let Some(accept_loop) = self.accept_loop.take() {
            let _ = accept_loop.await;
        }
    }
}

impl Drop for SshTunnel {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// Why the SSH session ended, set by [`Client`] once it has.
type DisconnectSlot = Arc<Mutex<Option<String>>>;

pub(super) struct Client {
    expected_fingerprint: Option<String>,
    rejected_key: Arc<Mutex<Option<String>>>,
    disconnect: DisconnectSlot,
    diagnostics: diagnostics::SshDiagnostics,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TunnelError {
    #[error("Untrusted SSH host key: {0}")]
    HostKey(String),
    #[error("{0}")]
    Connection(String),
}

impl From<String> for TunnelError {
    fn from(message: String) -> Self {
        Self::Connection(message)
    }
}

pub(crate) struct SshConnection<'a> {
    pub host: &'a str,
    pub port: u16,
    pub user: &'a str,
    pub password: Option<&'a str>,
    pub key_path: Option<&'a str>,
    pub expected_fingerprint: Option<String>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fingerprint = server_public_key
            .public_key()
            .fingerprint(keys::HashAlg::Sha256)
            .to_string();
        if self.expected_fingerprint.as_deref() == Some(&fingerprint) {
            self.diagnostics
                .record(format!("Host key accepted: {fingerprint}"));
            Ok(true)
        } else {
            let expected = self.expected_fingerprint.as_deref().unwrap_or("none");
            self.diagnostics.record(format!(
                "Host key not trusted: {fingerprint} (expected {expected})"
            ));
            *self.rejected_key.lock().expect("host key lock poisoned") = Some(fingerprint);
            Ok(false)
        }
    }

    async fn disconnected(
        &mut self,
        reason: client::DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        let (text, result) = match reason {
            client::DisconnectReason::ReceivedDisconnect(info) => (
                format!("server closed the connection: {}", info.message),
                Ok(()),
            ),
            client::DisconnectReason::Error(err) => (format!("connection closed: {err}"), Err(err)),
        };
        *self
            .disconnect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(text);
        result
    }
}

async fn connect_ssh(
    connection: &SshConnection<'_>,
    diagnostics: &diagnostics::SshDiagnostics,
) -> Result<client::Handle<Client>, TunnelError> {
    diagnostics.record(format!(
        "SSH connect to {}:{} as {}",
        connection.host, connection.port, connection.user
    ));
    let config = Arc::new(client::Config::default());
    let rejected_key = Arc::new(Mutex::new(None));
    let disconnect = DisconnectSlot::default();
    let handler = Client {
        expected_fingerprint: connection.expected_fingerprint.clone(),
        rejected_key: Arc::clone(&rejected_key),
        disconnect: Arc::clone(&disconnect),
        diagnostics: diagnostics.clone(),
    };
    let mut handle = client::connect(config, (connection.host, connection.port), handler)
        .await
        .map_err(|error| {
            diagnostics.record(format!("TCP SSH connection failed: {error}"));
            if let Some(fingerprint) = rejected_key.lock().expect("host key lock poisoned").take() {
                TunnelError::HostKey(fingerprint)
            } else {
                TunnelError::Connection(format!(
                    "SSH connection to {}:{} failed: {}",
                    connection.host, connection.port, error
                ))
            }
        })?;
    diagnostics.record("SSH session established; authenticating");
    let ssh_user = connection.user;
    let ssh_password = connection.password;
    let ssh_key_path = connection.key_path;
    let default_identity_paths = if ssh_key_path.is_none_or(|path| path.trim().is_empty()) {
        auth::default_identity_paths()
    } else {
        Vec::new()
    };
    let request = auth::AuthRequest {
        user: ssh_user,
        password: ssh_password,
        key_path: ssh_key_path,
        default_identity_paths: &default_identity_paths,
    };
    let mut session = auth::RusshAuthSession::new(&mut handle, &disconnect, diagnostics);
    auth::authenticate(&mut session, &request, diagnostics)
        .await
        .map_err(TunnelError::Connection)?;
    Ok(handle)
}

pub(crate) async fn start_tunnel(
    connection: &SshConnection<'_>,
    remote_host: &str,
    remote_port: u16,
    diagnostics: &diagnostics::SshDiagnostics,
) -> Result<SshTunnel, TunnelError> {
    let handle = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        connect_ssh(connection, diagnostics),
    )
    .await
    .map_err(|_| {
        diagnostics.record("SSH connection timed out after 30s");
        TunnelError::Connection("SSH connection timed out".into())
    })??;
    let handle = Arc::new(handle);

    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| {
        diagnostics.record(format!("Failed to bind local tunnel port: {e}"));
        format!("Failed to bind local port: {e}")
    })?;
    let local_port = listener
        .local_addr()
        .map_err(|e| format!("Failed to get local addr: {}", e))?
        .port();
    diagnostics.record(format!("Local tunnel bound on 127.0.0.1:{local_port}"));

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let remote_host = remote_host.to_string();
    let proxy_diagnostics = diagnostics.clone();
    let last_proxy_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let proxy_error_slot = Arc::clone(&last_proxy_error);

    let accept_loop = tokio::spawn(async move {
        let mut proxies = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => break,
                _ = proxies.join_next(), if !proxies.is_empty() => {},
                result = listener.accept() => {
                    match result {
                        Ok((local_stream, _)) => {
                            let handle = handle.clone();
                            let rh = remote_host.clone();
                            let diag = proxy_diagnostics.clone();
                            let err_slot = Arc::clone(&proxy_error_slot);
                            proxies.spawn(async move {
                                if let Err(e) = proxy(local_stream, &handle, &rh, remote_port, &diag, &err_slot).await {
                                    tracing::error!("SSH proxy error: {}", e);
                                }
                            });
                        }
                        Err(e) => {
                            proxy_diagnostics.record(format!("SSH tunnel accept error: {e}"));
                            tracing::error!("SSH tunnel accept error: {}", e);
                            break;
                        }
                    }
                }
            }
        }
        proxies.shutdown().await;
    });

    Ok(SshTunnel {
        local_port,
        shutdown_tx,
        accept_loop: Some(accept_loop),
        last_proxy_error,
    })
}

async fn proxy(
    mut local: tokio::net::TcpStream,
    handle: &client::Handle<Client>,
    remote_host: &str,
    remote_port: u16,
    diagnostics: &diagnostics::SshDiagnostics,
    last_proxy_error: &Mutex<Option<String>>,
) -> Result<(), String> {
    let channel = handle
        .channel_open_direct_tcpip(remote_host, remote_port as u32, "127.0.0.1", 0)
        .await
        .map_err(|e| {
            let message = format!(
                "SSH direct-tcpip to {}:{} failed: {}",
                remote_host, remote_port, e
            );
            diagnostics.record(&message);
            *last_proxy_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message.clone());
            message
        })?;

    let mut stream = channel.into_stream();
    tokio::io::copy_bidirectional(&mut local, &mut stream)
        .await
        .map_err(|e| format!("SSH proxy IO error: {}", e))?;

    Ok(())
}
