mod connect;
mod connection_route;
#[cfg(feature = "structure")]
pub mod extension_action;
mod metadata_session;
pub mod notifications;
#[cfg(feature = "structure")]
pub mod object_action;
mod query_session;
mod status;
mod write_session;

pub use connect::ConnectionTestOutcome;
pub use query_session::{run_guarded_query, run_user_query};
pub use rsql_driver::{ProjectTicket, executions::QueryExecutions, write::WriteOutcome};
pub use status::ProjectConnectionStatus;

use crate::{
    Error,
    migration::ProfileLease,
    query::{VirtualCache, evict_idle},
    ssh::{SshTunnel, host_keys},
    storage::LocalDatabase,
};
use rsql_driver::driver::{Connection, Driver, PoolUsage};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, watch},
    task::JoinHandle,
};

pub struct ApplicationServices {
    pub local_db: LocalDatabase,
    pub executions: Arc<QueryExecutions>,
    connections: Mutex<BTreeMap<String, Arc<dyn Connection>>>,
    drivers: std::sync::Mutex<BTreeMap<String, &'static dyn Driver>>,
    pub virtual_cache: Arc<Mutex<VirtualCache>>,
    notify_handles: notifications::Listeners,
    ssh_tunnels: Mutex<BTreeMap<String, SshTunnel>>,
    ssh_host_keys: host_keys::HostKeyApprovals,
    route_activity: Mutex<BTreeMap<String, watch::Sender<()>>>,
    lifecycle: Mutex<()>,
    tickets: std::sync::Mutex<BTreeMap<String, watch::Sender<()>>>,
    stopped: watch::Sender<bool>,
    maintenance: JoinHandle<()>,
}

fn closed() -> Error {
    Error::ConnectionFailed("Connection closed".into())
}

impl ApplicationServices {
    /// Initialize a caller-managed database, including in-memory stores and isolated fixtures.
    pub async fn new(local_db: libsql::Database) -> Result<Self, Error> {
        Self::initialize(LocalDatabase::from_database(local_db)).await
    }

    pub async fn open_profile(lease: Arc<ProfileLease>) -> Result<Self, Error> {
        lease
            .require_resolved_import()
            .map_err(|e| Error::DatabaseError(e.to_string()))?;
        let db = LocalDatabase::open(lease)
            .await
            .map_err(|e| Error::DatabaseError(e.to_string()))?;
        Self::initialize(db).await
    }

    async fn initialize(local_db: LocalDatabase) -> Result<Self, Error> {
        let db_error = |e: libsql::Error| Error::DatabaseError(e.to_string());
        let conn = local_db.connect().map_err(db_error)?;
        host_keys::initialize(&conn.connection)
            .await
            .map_err(db_error)?;
        let virtual_cache = Arc::new(Mutex::new(VirtualCache::new()));
        let cache = Arc::downgrade(&virtual_cache);
        let (stopped, mut stop) = watch::channel(false);
        let maintenance = tokio::spawn(async move {
            let mut timer = tokio::time::interval(Duration::from_secs(60));
            loop {
                tokio::select! {
                    biased;
                    _ = stop.changed() => break,
                    _ = timer.tick() => {
                        let Some(cache) = cache.upgrade() else { break };
                        evict_idle(&cache).await;
                    }
                }
            }
        });
        Ok(Self {
            local_db,
            virtual_cache,
            stopped,
            maintenance,
            executions: Default::default(),
            connections: Default::default(),
            drivers: Default::default(),
            notify_handles: Default::default(),
            ssh_tunnels: Default::default(),
            ssh_host_keys: Default::default(),
            route_activity: Default::default(),
            lifecycle: Default::default(),
            tickets: Default::default(),
        })
    }

    fn stop_signal(&self) -> watch::Receiver<bool> {
        self.stopped.subscribe()
    }

    // Removing the sender invalidates every outstanding attempt for this project.
    pub async fn project_ticket(&self, project: &str) -> Result<ProjectTicket, Error> {
        let _guard = self.lifecycle.lock().await;
        self.capture_project_ticket(project)
    }

    /// Capture a dispatch-time identity without waiting for pool or tunnel cleanup.
    pub fn capture_project_ticket(&self, project: &str) -> Result<ProjectTicket, Error> {
        let mut projects = self.tickets.lock().unwrap();
        if *self.stopped.borrow() {
            return Err(closed());
        }
        Ok(ProjectTicket::new(
            projects
                .entry(project.to_owned())
                .or_insert_with(|| watch::channel(()).0)
                .subscribe(),
            project.to_owned(),
        ))
    }

    fn owns_ticket(&self, ticket: &ProjectTicket) -> bool {
        self.tickets
            .lock()
            .unwrap()
            .get(ticket.project())
            .is_some_and(|sender| sender.subscribe().same_channel(ticket.generation()))
    }

    /// The open connection for `project`, or `ClientNotConnected`.
    async fn connection(&self, project: &str) -> Result<Arc<dyn Connection>, Error> {
        self.connections
            .lock()
            .await
            .get(project)
            .cloned()
            .ok_or_else(|| Error::ClientNotConnected(project.to_owned()))
    }

    /// The driver of `project`'s open connection.
    pub fn driver(&self, project: &str) -> Option<&'static dyn Driver> {
        self.drivers.lock().unwrap().get(project).copied()
    }

    pub(crate) async fn pool_usage(&self) -> PoolUsage {
        self.connections
            .lock()
            .await
            .values()
            .map(|connection| connection.usage())
            .fold(PoolUsage::default(), std::ops::Add::add)
    }

    pub async fn trust_host_key(&self, id: &str) -> Result<(), Error> {
        if *self.stopped.borrow() {
            return Err(closed());
        }
        let conn = self
            .local_db
            .connect()
            .map_err(|e| Error::DatabaseError(e.to_string()))?;
        self.ssh_host_keys.approve(id, &conn.connection).await
    }

    pub(super) async fn register_activity(&self, project: &str) -> watch::Receiver<()> {
        self.route_activity
            .lock()
            .await
            .entry(project.into())
            .or_insert_with(|| watch::channel(()).0)
            .subscribe()
    }

    pub(super) async fn drain_activity(&self, project: Option<&str>) {
        let mut active = self.route_activity.lock().await;
        if let Some(project) = project {
            if let Some(route) = active.get(project) {
                route.send_replace(());
                route.closed().await;
            }
            active.remove(project);
        } else {
            for route in active.values() {
                route.send_replace(());
            }
            for route in active.values() {
                route.closed().await;
            }
            active.clear();
        }
    }

    pub async fn disconnect(&self, project: &str) {
        let _guard = self.lifecycle.lock().await;
        self.tickets.lock().unwrap().remove(project);
        self.executions.cancel_project(project);
        self.drain_activity(Some(project)).await;
        if let Some(connection) = self.connections.lock().await.remove(project) {
            connection.close();
        }
        self.drivers.lock().unwrap().remove(project);
        self.notify_handles.stop_project(project).await;
        if let Some(tunnel) = self.ssh_tunnels.lock().await.remove(project) {
            tunnel.close().await;
        }
        // Dispatch can capture a ticket while this lock is draining the old route.
        // Invalidate those queued requests before admitting the next connection.
        self.tickets.lock().unwrap().remove(project);
    }

    pub async fn shutdown(&self) {
        let _guard = self.lifecycle.lock().await;
        self.stopped.send_replace(true);
        self.tickets.lock().unwrap().clear();
        self.maintenance.abort();
        self.executions.shutdown();
        self.virtual_cache.lock().await.shutdown();
        self.drain_activity(None).await;
        for connection in std::mem::take(&mut *self.connections.lock().await).into_values() {
            connection.close();
        }
        self.drivers.lock().unwrap().clear();
        self.notify_handles.stop_all().await;
        for tunnel in std::mem::take(&mut *self.ssh_tunnels.lock().await).into_values() {
            tunnel.close().await;
        }
    }
}

impl Drop for ApplicationServices {
    fn drop(&mut self) {
        self.maintenance.abort();
        self.executions.shutdown();
    }
}
