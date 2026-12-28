use std::time::Duration;

use libsql::Connection;
use rsql_driver::driver::{Driver, Target};

use crate::error::Error;
use crate::ssh::diagnostics::SshDiagnostics;
use crate::ssh::host_keys::{self, HostKeyApprovals};
use crate::ssh::{self, SshConnection, SshTunnel, TunnelError};

use super::ConnectionTestOutcome;

const TEST_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) struct SshTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: Option<String>,
    pub key_path: Option<String>,
}

impl SshTarget {
    /// `params` is `[host, port, user, password, key_path]`; without a host there is no tunnel.
    pub fn from_params(params: &[String]) -> Option<Self> {
        let host = params.first().filter(|host| !host.is_empty())?;
        let user = params.get(2)?;
        let optional = |index: usize| params.get(index).filter(|value| !value.is_empty()).cloned();
        Some(Self {
            host: host.clone(),
            port: params
                .get(1)
                .and_then(|port| port.parse().ok())
                .unwrap_or(22),
            user: user.clone(),
            password: optional(3),
            key_path: optional(4),
        })
    }
}

/// `target` as Connect would reach it, through a new SSH tunnel when `ssh` is set.
pub(crate) async fn open_route(
    local_db: &Connection,
    approvals: &HostKeyApprovals,
    mut target: Target,
    ssh: Option<&SshTarget>,
    diagnostics: &SshDiagnostics,
) -> Result<(Target, Option<SshTunnel>), Error> {
    let Some(ssh) = ssh else {
        return Ok((target, None));
    };

    let expected = host_keys::known_fingerprint(local_db, &ssh.host, ssh.port).await?;
    let connection = SshConnection {
        host: &ssh.host,
        port: ssh.port,
        user: &ssh.user,
        password: ssh.password.as_deref(),
        key_path: ssh.key_path.as_deref(),
        expected_fingerprint: expected.clone(),
    };
    let tunnel = match ssh::start_tunnel(&connection, &target.host, target.port, diagnostics).await
    {
        Ok(tunnel) => tunnel,
        Err(TunnelError::HostKey(fingerprint)) => {
            let challenge = approvals
                .challenge(&ssh.host, ssh.port, fingerprint, expected)
                .await;
            let json = serde_json::to_string(&challenge)
                .map_err(|error| Error::SerializationError(error.to_string()))?;
            return Err(Error::ConnectionFailed(format!("SSH_HOST_KEY:{json}")));
        }
        Err(error) => return Err(Error::ConnectionFailed(error.to_string())),
    };
    target.tunnel_port = Some(tunnel.local_port);
    Ok((target, Some(tunnel)))
}

/// Connects over the route Connect would use, then closes the connection and the tunnel.
pub(crate) async fn test_connection(
    local_db: &Connection,
    approvals: &HostKeyApprovals,
    driver: &dyn Driver,
    target: Target,
    ssh: Option<&SshTarget>,
    diagnostics: &SshDiagnostics,
) -> Result<String, Error> {
    let (target, tunnel) = open_route(local_db, approvals, target, ssh, diagnostics).await?;
    let version = tokio::time::timeout(TEST_TIMEOUT, driver.test(target))
        .await
        .unwrap_or_else(|_| Err(Error::ConnectionFailed("Connection test timed out".into())));
    let proxy_error = if let Some(tunnel) = tunnel {
        let error = tunnel.last_proxy_error();
        tunnel.close().await;
        error
    } else {
        None
    };
    merge_proxy_error(version, proxy_error)
}

fn merge_proxy_error(
    result: Result<String, Error>,
    proxy_error: Option<String>,
) -> Result<String, Error> {
    match (result, proxy_error) {
        (Err(error), Some(proxy_error)) => {
            let detail = match error {
                Error::ConnectionFailed(inner) => inner,
                other => other.to_string(),
            };
            Err(Error::ConnectionFailed(format!("{proxy_error} ({detail})")))
        }
        (result, _) => result,
    }
}

pub(crate) fn finish_outcome(
    result: Result<String, Error>,
    diagnostics: &SshDiagnostics,
) -> ConnectionTestOutcome {
    ConnectionTestOutcome {
        result,
        ssh_log: diagnostics.render(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_includes_tunnel_proxy_error_when_present() {
        let proxy_err =
            "SSH direct-tcpip to localhost:5432 failed: Failed to open channel (ConnectFailed)";
        let err = merge_proxy_error(
            Err(Error::ConnectionFailed("Connection closed".into())),
            Some(proxy_err.into()),
        )
        .expect_err("should remain an error");
        let text = err.to_string();
        assert!(text.contains(proxy_err), "missing proxy error: {text}");
        assert!(
            text.contains("Connection closed"),
            "missing driver error: {text}"
        );

        let plain_err = merge_proxy_error(
            Err(Error::ConnectionFailed("Authentication failed".into())),
            None,
        )
        .expect_err("should remain an error");
        assert_eq!(
            plain_err.to_string(),
            "Connection failed: Authentication failed"
        );

        let ok = merge_proxy_error(Ok("PostgreSQL 17".into()), Some(proxy_err.into()))
            .expect("success must stay success");
        assert_eq!(ok, "PostgreSQL 17");
    }
}
