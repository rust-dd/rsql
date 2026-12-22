use std::any::Any;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use futures_util::future::BoxFuture;
use rsql_driver::capabilities::{Capabilities, Hierarchy};
use rsql_driver::connection::{ConnectionForm, ConnectionUrl};
use rsql_driver::dialect::Dialect;
use rsql_driver::driver::{Connection, Driver, Lane, PoolUsage, Session, Target};
use rsql_driver::notify::Notification;
use tokio::sync::{mpsc, watch};
use tokio_postgres::Config;

use super::cleanup::{reset_session, settle_cancelled};
use super::pool::{META_POOL_SIZE, QUERY_POOL_SIZE, checked_out, create_pg_pool, full_error_chain};
use super::pooled::{Client, Pool};
use super::tls::PgSslMode;
use crate::error::{Error, query_failed};

pub struct PgDriver;

fn config(target: &Target) -> Config {
    let mut cfg = Config::new();
    cfg.user(&target.user)
        .password(&target.password)
        .dbname(&target.database)
        .host(&target.host);
    match target.tunnel_port {
        // The socket goes to the tunnel, while TLS still verifies the database's own host name.
        Some(port) => cfg.hostaddr(IpAddr::V4(Ipv4Addr::LOCALHOST)).port(port),
        None => cfg.port(target.port),
    };
    cfg
}

async fn server_version(cfg: &Config, ssl: PgSslMode) -> Result<String, Error> {
    let pool = create_pg_pool(cfg, ssl, 1)?;
    let client = pool
        .get()
        .await
        .map_err(|error| Error::ConnectionFailed(full_error_chain(&error)))?;
    let row = client
        .query_one("SELECT version()", &[])
        .await
        .map_err(|error| Error::ConnectionFailed(error.to_string()))?;
    Ok(row.get(0))
}

async fn connect(target: Target) -> Result<Arc<dyn Connection>, Error> {
    let ssl = PgSslMode::from_stored(&target.tls)?;
    let mut cfg = config(&target);
    let query_pool = match create_pg_pool(&cfg, ssl, QUERY_POOL_SIZE) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("Query pool creation failed: {:?}", e);
            return Err(Error::ConnectionFailed(full_error_chain(&e)));
        }
    };
    let meta_pool = match create_pg_pool(&cfg, ssl, META_POOL_SIZE) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("Meta pool creation failed: {:?}", e);
            return Err(Error::ConnectionFailed(full_error_chain(&e)));
        }
    };

    // Validate connectivity eagerly so connector keeps previous fail/connected behavior.
    drop(checked_out(&query_pool).await?);
    drop(checked_out(&meta_pool).await?);

    ssl.apply(&mut cfg);
    Ok(Arc::new(PgConnection {
        query: query_pool,
        metadata: meta_pool,
        config: cfg,
        ssl,
    }))
}

impl Driver for PgDriver {
    fn id(&self) -> &'static str {
        "PGSQL"
    }

    fn name(&self) -> &'static str {
        "PostgreSQL"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::ALL
    }

    fn hierarchy(&self) -> Hierarchy {
        Hierarchy {
            databases: true,
            schemas: true,
            default_schema: Some("public"),
        }
    }

    fn dialect(&self) -> &'static dyn Dialect {
        &crate::dialect::DIALECT
    }

    fn default_port(&self) -> u16 {
        5432
    }

    fn form(&self) -> &'static ConnectionForm {
        &crate::form::FORM
    }

    fn parse_url(&self, url: &str) -> Result<ConnectionUrl, String> {
        crate::form::parse_url(url)
    }

    fn validate(&self, target: &Target) -> Result<(), Error> {
        PgSslMode::from_stored(&target.tls).map(|_| ())
    }

    fn test(&self, target: Target) -> BoxFuture<'static, Result<String, Error>> {
        Box::pin(async move {
            let ssl = PgSslMode::from_stored(&target.tls)?;
            server_version(&config(&target), ssl).await
        })
    }

    fn connect(&self, target: Target) -> BoxFuture<'static, Result<Arc<dyn Connection>, Error>> {
        Box::pin(connect(target))
    }

    #[cfg(feature = "structure")]
    fn extension_statement(
        &self,
        action: rsql_driver::maintenance::ExtensionAction,
        name: &str,
    ) -> Option<String> {
        Some(crate::actions::extension::statement(action, name))
    }
}

pub struct PgConnection {
    query: Pool,
    metadata: Pool,
    config: Config,
    ssl: PgSslMode,
}

impl PgConnection {
    pub fn of(connection: &dyn Connection) -> Result<&Self, Error> {
        (connection as &dyn Any)
            .downcast_ref()
            .ok_or_else(|| Error::QueryFailed("Not a PostgreSQL connection".into()))
    }

    /// The route with TLS settings applied, for connections outside the pools.
    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn ssl(&self) -> PgSslMode {
        self.ssl
    }
}

impl Connection for PgConnection {
    fn checkout(&self, lane: Lane) -> BoxFuture<'_, Result<Box<dyn Session>, Error>> {
        Box::pin(async move {
            let pool = match lane {
                Lane::Query => &self.query,
                Lane::Metadata => &self.metadata,
            };
            let client = checked_out(pool).await?;
            Ok(Box::new(PgSession {
                client,
                ssl: self.ssl,
            }) as Box<dyn Session>)
        })
    }

    fn usage(&self) -> PoolUsage {
        [&self.query, &self.metadata]
            .into_iter()
            .map(|pool| {
                let status = pool.status();
                PoolUsage {
                    open: status.size,
                    available: status.available,
                    max: status.max_size,
                    waiting: status.waiting,
                }
            })
            .fold(PoolUsage::default(), std::ops::Add::add)
    }

    fn close(&self) {
        self.query.close();
        self.metadata.close();
    }

    fn listen(
        &self,
        channel: String,
        exact: bool,
        events: mpsc::Sender<Notification>,
        ready: watch::Sender<Option<Result<(), Error>>>,
    ) -> BoxFuture<'static, ()> {
        Box::pin(super::listen::listen(
            self.config.clone(),
            self.ssl,
            channel,
            exact,
            events,
            ready,
        ))
    }
}

pub struct PgSession {
    client: Client,
    ssl: PgSslMode,
}

impl PgSession {
    pub fn of(session: &dyn Session) -> Result<&Self, Error> {
        (session as &dyn Any)
            .downcast_ref()
            .ok_or_else(|| Error::QueryFailed("Not a PostgreSQL session".into()))
    }

    pub fn of_mut(session: &mut dyn Session) -> Result<&mut Self, Error> {
        (session as &mut dyn Any)
            .downcast_mut()
            .ok_or_else(|| Error::QueryFailed("Not a PostgreSQL session".into()))
    }

    pub fn client(&self) -> &tokio_postgres::Client {
        &self.client
    }

    pub fn client_mut(&mut self) -> &mut tokio_postgres::Client {
        &mut self.client
    }

    #[cfg(feature = "structure")]
    pub fn notices(&self) -> &super::notices::NoticeSlot {
        &self.client.notices
    }
}

impl Session for PgSession {
    fn prepare(&self, timeout_ms: u32) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            self.client
                .batch_execute(&format!("SET statement_timeout = {timeout_ms}"))
                .await
                .map_err(query_failed)
        })
    }

    fn settle(&self) -> BoxFuture<'_, ()> {
        Box::pin(settle_cancelled(&self.client, self.ssl))
    }

    fn reset(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move { reset_session(&self.client).await.map_err(query_failed) })
    }

    fn discard(self: Box<Self>) {
        drop(Client::take(self.client));
    }
}
