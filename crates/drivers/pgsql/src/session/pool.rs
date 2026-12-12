use std::time::Duration;

use deadpool_postgres::{Manager as PgManager, ManagerConfig, RecyclingMethod, Runtime, Timeouts};

use super::cleanup::reset_session;
use super::pooled::{Client, Pool};
use super::tls::PgSslMode;
use crate::Error;
#[cfg(feature = "structure")]
use deadpool::managed::HookError;
#[cfg(feature = "structure")]
type Hook = deadpool::managed::Hook<super::pooled::Manager>;
#[cfg(not(feature = "structure"))]
use deadpool_postgres::{Hook, HookError};

use tokio_postgres::{Config, NoTls};

pub fn full_error_chain(e: &dyn std::error::Error) -> String {
    let mut msg = e.to_string();
    let mut src = e.source();
    while let Some(cause) = src {
        msg.push_str(": ");
        msg.push_str(&cause.to_string());
        src = cause.source();
    }
    msg
}

/// Connections held per project for user queries and for metadata lookups.
/// Several projects can be open at once, so these are kept modest rather than
/// letting one window monopolize a shared server's connection budget.
pub const QUERY_POOL_SIZE: usize = 8;
pub const META_POOL_SIZE: usize = 4;

/// Bounds a full connection checkout before user SQL starts.
/// Query duration itself stays governed by `statement_timeout`.
pub const CONNECTION_TIMEOUT: Duration = Duration::from_secs(10);

pub fn create_pg_pool(
    cfg: &Config,
    ssl: PgSslMode,
    max_size: usize,
) -> std::result::Result<Pool, Error> {
    let manager_config = ManagerConfig {
        recycling_method: RecyclingMethod::Fast,
    };
    let timeouts = Timeouts {
        wait: Some(CONNECTION_TIMEOUT),
        create: Some(CONNECTION_TIMEOUT),
        recycle: Some(CONNECTION_TIMEOUT),
    };

    let mut cfg = cfg.clone();
    ssl.apply(&mut cfg);
    #[cfg(not(feature = "structure"))]
    let manager = match ssl.connector()? {
        Some(tls) => PgManager::from_config(cfg, tls, manager_config),
        None => PgManager::from_config(cfg, NoTls, manager_config),
    };

    #[cfg(feature = "structure")]
    let manager = {
        use super::notices::ObservedConnect;
        let original = match ssl.connector()? {
            Some(tls) => PgManager::from_connect(cfg, ObservedConnect(tls), manager_config),
            None => PgManager::from_connect(cfg, ObservedConnect(NoTls), manager_config),
        };
        super::pooled::Manager(original)
    };

    // deadpool needs to know which runtime drives its timers; without this the
    // builder rejects any pool that sets a timeout.
    Pool::builder(manager)
        .max_size(max_size)
        .timeouts(timeouts)
        .runtime(Runtime::Tokio1)
        .post_recycle(Hook::async_fn(|client, _| {
            Box::pin(async move {
                // deadpool's recycle timeout does not cover hooks. A stalled idle
                // connection must be discarded before the user's SQL is sent.
                tokio::time::timeout(CONNECTION_TIMEOUT, reset_session(client))
                    .await
                    .map_err(|_| HookError::message("Session reset timed out"))?
                    .map_err(HookError::Backend)
            })
        }))
        .build()
        .map_err(|e| Error::ConnectionFailed(e.to_string()))
}

pub async fn checked_out(pool: &Pool) -> Result<Client, Error> {
    tokio::time::timeout(CONNECTION_TIMEOUT, pool.get())
        .await
        .map_err(|_| {
            Error::ConnectionFailed(
                "Could not acquire a database connection: checkout timed out".into(),
            )
        })?
        .map_err(|e| {
            Error::ConnectionFailed(format!(
                "Could not acquire a database connection: {}",
                full_error_chain(&e)
            ))
        })
}
