use rsql_driver::driver::{Driver, Target};

use super::ProjectConnectionStatus;
use super::connection_route::{SshTarget, open_route, test_connection};
use crate::ApplicationServices;
use crate::Error;

fn database_error(error: libsql::Error) -> Error {
    Error::DatabaseError(error.to_string())
}

async fn saved_key(
    conn: &libsql::Connection,
    project_id: &str,
) -> std::result::Result<(String, [String; 7]), Error> {
    let mut rows = conn
        .query(
            "SELECT driver, username, password, database, host, port, ssl, options FROM projects WHERE id = ?1",
            libsql::params![project_id],
        )
        .await
        .map_err(database_error)?;
    let row = rows
        .next()
        .await
        .map_err(database_error)?
        .ok_or_else(|| Error::ProjectNotFound(project_id.to_string()))?;
    let driver = row.get::<String>(0).unwrap_or_default();
    Ok((
        driver,
        std::array::from_fn(|index| row.get::<String>(index as i32 + 1).unwrap_or_default()),
    ))
}

fn target(driver: &dyn Driver, key: &[String; 7]) -> Target {
    Target {
        user: key[0].clone(),
        password: key[1].clone(),
        database: key[2].clone(),
        host: key[3].clone(),
        port: key[4].parse().unwrap_or(driver.default_port()),
        tls: key[5].clone(),
        options: serde_json::from_str(&key[6]).unwrap_or_default(),
        tunnel_port: None,
    }
}

impl ApplicationServices {
    /// `key` is username, password, database, host, port, TLS mode and the options JSON for `driver`.
    pub async fn test_connection(
        &self,
        driver: &str,
        key: [&str; 7],
        ssh: Option<Vec<String>>,
    ) -> Result<String, Error> {
        let mut stopped = self.stop_signal();
        if *stopped.borrow() {
            return Err(super::closed());
        }
        let driver = crate::drivers::find(driver)?;
        let target = target(driver, &key.map(str::to_string));
        driver.validate(&target)?;
        let ssh = ssh.as_deref().and_then(SshTarget::from_params);
        let local_db = self.local_db.connect().map_err(database_error)?;
        let approvals = &self.ssh_host_keys;
        tokio::select! {
            biased;
            _ = stopped.changed() => Err(super::closed()),
            result = test_connection(&local_db.connection, approvals, driver, target, ssh.as_ref()) => result,
        }
    }

    pub async fn connect(
        &self,
        project_id: &str,
        key: Option<(&str, [&str; 7])>,
        ssh: Option<Vec<String>>,
    ) -> Result<ProjectConnectionStatus, Error> {
        let ticket = self.project_ticket(project_id).await?;
        self.connect_with_ticket(&ticket, key, ssh).await
    }

    pub async fn connect_with_ticket(
        &self,
        owner: &super::ProjectTicket,
        key: Option<(&str, [&str; 7])>,
        ssh: Option<Vec<String>>,
    ) -> Result<ProjectConnectionStatus, Error> {
        let project_id = owner.project();
        let mut ticket = owner.generation().clone();
        let _guard = self.lifecycle.lock().await;
        if !self.owns_ticket(owner) {
            return Err(super::closed());
        }
        if self.connections.lock().await.contains_key(project_id) {
            return Ok(ProjectConnectionStatus::Connected);
        }
        drop(_guard);
        let prepare = async {
            let local_db = self.local_db.connect().map_err(database_error)?;
            let (driver, key) = match key {
                Some((driver, key)) => (driver.to_owned(), key.map(str::to_string)),
                None => saved_key(&local_db.connection, project_id).await?,
            };
            let driver = crate::drivers::find(&driver)?;
            let target = target(driver, &key);
            driver.validate(&target)?;
            let ssh = ssh.as_deref().and_then(SshTarget::from_params);
            let (target, tunnel) = open_route(
                &local_db.connection,
                &self.ssh_host_keys,
                target,
                ssh.as_ref(),
            )
            .await?;
            let connection = driver.connect(target).await?;
            Ok::<_, Error>((driver, connection, tunnel))
        };
        let (driver, connection, tunnel) = tokio::select! {
            biased;
            _ = ticket.changed() => return Err(super::closed()),
            result = prepare => result?,
        };
        let _guard = self.lifecycle.lock().await;
        if !self.owns_ticket(owner) {
            return Err(super::closed());
        }
        let mut connections = self.connections.lock().await;
        if connections.contains_key(project_id) {
            return Ok(ProjectConnectionStatus::Connected);
        }
        let mut tunnels = self.ssh_tunnels.lock().await;
        connections.insert(project_id.to_owned(), connection);
        self.drivers
            .lock()
            .unwrap()
            .insert(project_id.to_owned(), driver);
        if let Some(tunnel) = tunnel {
            tunnels.insert(project_id.to_owned(), tunnel);
        }
        Ok(ProjectConnectionStatus::Connected)
    }
}
