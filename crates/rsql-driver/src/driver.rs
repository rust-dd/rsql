use std::{any::Any, collections::BTreeMap, sync::Arc, time::Duration};

use futures_util::future::BoxFuture;
use tokio::sync::{mpsc, watch};

use crate::{
    Error,
    admin::Admin,
    capabilities::{Capabilities, Hierarchy},
    catalog::Catalog,
    connection::{ConnectionForm, ConnectionUrl},
    dialect::Dialect,
    edit::Edit,
    erd::Erd,
    executions::wait_for_cancel,
    import::Import,
    maintenance::{ExtensionAction, Maintenance},
    monitor::Monitor,
    notify::{Notification, Notify},
    properties::Properties,
    query::Query,
    schema_diff::SchemaDiff,
};

/// The default body of a write method this driver does not implement.
pub fn unsupported_write<T: Send + 'static>(
    feature: &str,
) -> BoxFuture<'static, crate::write::WriteOutcome<T>> {
    let message = format!("{feature} is not supported by this database driver.");
    Box::pin(async move { crate::write::WriteOutcome::Failed(Error::QueryFailed(message)) })
}

/// How long a session reset may take before the connection is discarded.
pub const RESET_TIMEOUT: Duration = Duration::from_secs(10);

pub fn cancelled() -> Error {
    Error::QueryFailed("Query cancelled".into())
}

/// Resets `session` for reuse, or settles it if `cancellation` fires first.
pub async fn cleanup(
    session: &dyn Session,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<(), Error> {
    tokio::select! {
        biased;
        _ = wait_for_cancel(cancellation) => {
            session.settle().await;
            Err(cancelled())
        },
        reset = tokio::time::timeout(RESET_TIMEOUT, session.reset()) => match reset {
            Ok(result) => result,
            Err(_) => Err(Error::QueryFailed("Session reset timed out".into())),
        },
    }
}

/// The default body of a feature-trait method this driver does not implement.
pub fn unsupported<T: Send + 'static>(feature: &str) -> BoxFuture<'static, Result<T, Error>> {
    let message = format!("{feature} is not supported by this database driver.");
    Box::pin(async move { Err(Error::QueryFailed(message)) })
}

/// Where to reach the database once any SSH tunnel is open.
#[derive(Clone, Debug)]
pub struct Target {
    pub user: String,
    pub password: String,
    pub database: String,
    pub host: String,
    pub port: u16,
    pub tls: String,
    /// Values of the driver's `ConnectionForm::options`, by key.
    pub options: BTreeMap<String, String>,
    /// The loopback port of an SSH tunnel that replaces `host:port` for the socket.
    pub tunnel_port: Option<u16>,
}

pub trait Driver: Send + Sync {
    /// The value stored in a profile's `driver` column.
    fn id(&self) -> &'static str;
    /// The name shown to users, e.g. in the connection form.
    fn name(&self) -> &'static str;
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    fn hierarchy(&self) -> Hierarchy;
    /// The SQL the desktop writes for this driver's connections.
    fn dialect(&self) -> &'static dyn Dialect;
    fn default_port(&self) -> u16;
    fn form(&self) -> &'static ConnectionForm;
    /// Reads a connection URL when the form offers one.
    fn parse_url(&self, _url: &str) -> Result<ConnectionUrl, String> {
        Err(format!("{} does not read connection URLs.", self.name()))
    }
    /// Rejects settings this driver cannot use before any tunnel opens.
    fn validate(&self, target: &Target) -> Result<(), Error>;
    /// Reports the server version over a throwaway connection.
    fn test(&self, target: Target) -> BoxFuture<'static, Result<String, Error>>;
    fn connect(&self, target: Target) -> BoxFuture<'static, Result<Arc<dyn Connection>, Error>>;
    /// The statement applying `action` to the named extension; reviews show it before any session exists.
    fn extension_statement(&self, _action: ExtensionAction, _name: &str) -> Option<String> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Query,
    Metadata,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PoolUsage {
    pub open: usize,
    pub available: usize,
    pub max: usize,
    pub waiting: usize,
}

impl std::ops::Add for PoolUsage {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            open: self.open.saturating_add(other.open),
            available: self.available.saturating_add(other.available),
            max: self.max.saturating_add(other.max),
            waiting: self.waiting.saturating_add(other.waiting),
        }
    }
}

/// One project's open connection, shared by every session checked out of it.
pub trait Connection: Any + Send + Sync {
    fn checkout(&self, lane: Lane) -> BoxFuture<'_, Result<Box<dyn Session>, Error>>;
    fn usage(&self) -> PoolUsage;
    fn close(&self);

    /// The worker for one LISTEN registration on its own connection: it reports through
    /// `ready` and forwards to `events` until `events` closes or the worker is dropped.
    fn listen(
        &self,
        channel: String,
        _exact: bool,
        _events: mpsc::Sender<Notification>,
        ready: watch::Sender<Option<Result<(), Error>>>,
    ) -> BoxFuture<'static, ()> {
        let message = format!("Listening on {channel} is not supported by this database driver.");
        Box::pin(async move {
            ready.send_replace(Some(Err(Error::QueryFailed(message))));
        })
    }
}

/// A checked-out connection; dropping it returns the connection to its pool.
pub trait Session:
    Admin
    + Catalog
    + Edit
    + Erd
    + Import
    + Maintenance
    + Monitor
    + Notify
    + Properties
    + Query
    + SchemaDiff
    + Any
    + Send
    + Sync
{
    /// Applies the statement timeout before user SQL; zero disables it.
    fn prepare(&self, timeout_ms: u32) -> BoxFuture<'_, Result<(), Error>>;
    /// Stops any running statement and waits until the server is done with it.
    fn settle(&self) -> BoxFuture<'_, ()>;
    /// Clears session state before the connection goes back to its pool.
    fn reset(&self) -> BoxFuture<'_, Result<(), Error>>;
    /// Closes the connection instead of returning it to its pool.
    fn discard(self: Box<Self>);
}

/// A checked-out session handed to callers; a concrete type keeps async closures `Send`.
pub struct Checkout(Box<dyn Session>);

impl Checkout {
    pub fn new(session: Box<dyn Session>) -> Self {
        Self(session)
    }

    pub fn into_inner(self) -> Box<dyn Session> {
        self.0
    }
}

impl std::ops::Deref for Checkout {
    type Target = dyn Session;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}
