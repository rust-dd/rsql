use crate::connection::{ConnectionProfile, Connections, sort_profiles};
use percent_encoding::{CONTROLS, NON_ALPHANUMERIC, utf8_percent_encode};

/// The characters a URL password keeps readable: only controls and spaces are
/// escaped, so a space appears as `%20`.
const URL_ESCAPED: &percent_encoding::AsciiSet = &CONTROLS.add(b' ');
use rsql_core::{ApplicationServices, storage::project};
use serde::Deserialize;
use std::num::NonZeroU16;
use url::form_urlencoded::byte_serialize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteReply {
    pub result: Result<String, String>,
    pub ssh_log: Option<String>,
}

impl RouteReply {
    pub fn plain(result: Result<String, String>) -> Self {
        Self {
            result,
            ssh_log: None,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Challenge {
    pub id: String,
    pub host: String,
    pub port: NonZeroU16,
    pub fingerprint: String,
    pub previous_fingerprint: Option<String>,
}

impl Challenge {
    pub fn parse(message: &str) -> Option<Self> {
        let (_, json) = message.split_once("SSH_HOST_KEY:")?;
        let value: serde_json::Value = serde_json::from_str(json).ok()?;
        value.get("previousFingerprint")?;
        serde_json::from_value(value).ok()
    }
}

impl ConnectionProfile {
    pub fn built(mut self) -> Self {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() {
            self.name = if self.database.is_empty() {
                self.host.clone()
            } else {
                self.database.clone()
            };
        }
        if self.ssh_port.trim().is_empty() {
            self.ssh_port = "22".into();
        }
        self
    }

    pub fn validated(self) -> Result<Self, String> {
        self.check_form()?;
        Ok(self.built())
    }

    pub fn check_form(&self) -> Result<(), String> {
        let form = self.form();
        for (field, value, required) in [
            ("connection name", &self.name, true),
            ("port", &self.port, form.is_none_or(|f| f.network)),
            (
                "database user",
                &self.username,
                form.is_none_or(|f| f.credentials),
            ),
        ] {
            if required && value.trim().is_empty() {
                return Err(format!("Enter a {field}."));
            }
        }
        self.check_route()
    }

    pub fn check_route(&self) -> Result<(), String> {
        let driver = rsql_core::drivers::find(&self.driver).ok();
        let network = driver.is_none_or(|d| d.form().network);
        if network && self.host.trim().is_empty() {
            let name = driver.map_or("database", |d| d.name());
            return Err(format!("Enter a {name} host."));
        }
        if self.database.trim().is_empty() {
            return Err(match driver.map(|d| d.form()) {
                Some(form) if !form.network => {
                    format!("Enter a {}.", form.database_label.to_lowercase())
                }
                _ => "Enter a database name.".into(),
            });
        }
        if network && self.ssh_enabled == "true" && self.ssh_host.trim().is_empty() {
            return Err("Enter an SSH host.".into());
        }
        Ok(())
    }

    /// Replaces both passwords, including the spellings a URL or form encoder
    /// writes them in, so a connection string in an error cannot leak them.
    pub fn safe_error(&self, message: String) -> String {
        [&self.password, &self.ssh_password]
            .into_iter()
            .filter(|secret| !secret.is_empty())
            .flat_map(|secret| {
                [
                    secret.to_owned(),
                    utf8_percent_encode(secret, URL_ESCAPED).to_string(),
                    utf8_percent_encode(secret, NON_ALPHANUMERIC).to_string(),
                    byte_serialize(secret.as_bytes()).collect(),
                ]
            })
            .fold(message, |text, form| text.replace(&form, "••••"))
    }

    pub fn clone_database(&self, database: &str) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            database: database.into(),
            name: database.into(),
            ..self.clone()
        }
    }

    fn ssh(&self) -> Option<Vec<String>> {
        (self.ssh_enabled == "true").then(|| {
            vec![
                self.ssh_host.clone(),
                self.ssh_port.clone(),
                self.ssh_user.clone(),
                self.ssh_password.clone(),
                self.ssh_key_path.clone(),
            ]
        })
    }

    fn database_key(&self) -> [&str; 7] {
        [
            &self.username,
            &self.password,
            &self.database,
            &self.host,
            &self.port,
            &self.ssl,
            &self.options,
        ]
    }

    pub async fn test(&self, services: &ApplicationServices, debug_ssh: bool) -> RouteReply {
        if let Err(error) = self.check_route() {
            return RouteReply::plain(Err(error));
        }
        let outcome = services
            .test_connection(&self.driver, self.database_key(), self.ssh(), debug_ssh)
            .await;
        RouteReply {
            result: outcome.result.map_err(|e| e.to_string()),
            ssh_log: outcome.ssh_log,
        }
    }

    pub async fn save(&self, services: &ApplicationServices) -> Result<(), String> {
        let db = services.local_db.connect().map_err(|e| e.to_string())?;
        project::upsert_project(&db, &self.id, &self.details())
            .await
            .map_err(|e| e.to_string())
    }

    /// Validate the route captured by the pane against the saved row. Use the
    /// same snapshot for connection preparation so a later save cannot change
    /// the credentials between the comparison and socket creation.
    pub(crate) async fn connect_for_query(
        &self,
        services: &ApplicationServices,
        ticket: &rsql_core::services::ProjectTicket,
    ) -> Result<(), rsql_core::Error> {
        use rsql_core::Error;
        self.check_route().map_err(Error::ConnectionFailed)?;
        let db = services
            .local_db
            .connect()
            .map_err(|e| Error::DatabaseError(e.to_string()))?;
        let saved = project::select_project(&db, &self.id)
            .await
            .map_err(|e| Error::DatabaseError(e.to_string()))?
            .ok_or_else(|| Error::ProjectNotFound(self.id.clone()))?;
        let saved = Self::from_row(self.id.clone(), &saved);
        if !self.same_route(&saved) {
            return Err(Error::ConnectionFailed(
                "The saved connection has changed. Run the query again.".into(),
            ));
        }
        services
            .connect_with_ticket(
                ticket,
                Some((&saved.driver, saved.database_key())),
                saved.ssh(),
            )
            .await
            .map(|_| ())
    }

    pub async fn connect_saved(&self, services: &ApplicationServices) -> Result<(), String> {
        self.check_route()?;
        services
            .connect(&self.id, None, self.ssh())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub async fn profiles(services: &ApplicationServices) -> Result<Connections, String> {
    let db = services.local_db.connect().map_err(|e| e.to_string())?;
    project::select_projects(&db)
        .await
        .map(Connections::from_rows)
        .map_err(|e| e.to_string())
}

#[derive(PartialEq, Eq)]
struct Endpoint<'a>(&'a str, &'a str, &'a str, Option<(&'a str, &'a str)>);

fn endpoint(p: &ConnectionProfile) -> Endpoint<'_> {
    Endpoint(
        &p.host,
        &p.port,
        &p.username,
        (p.ssh_enabled == "true").then_some((&p.ssh_host, &p.ssh_port)),
    )
}

impl Connections {
    pub fn groups(&self) -> Vec<Vec<&ConnectionProfile>> {
        let mut groups: Vec<Vec<&ConnectionProfile>> = Vec::new();
        for profile in &self.profiles {
            if let Some(group) = groups
                .iter_mut()
                .find(|group| endpoint(group[0]) == endpoint(profile))
            {
                group.push(profile);
            } else {
                groups.push(vec![profile]);
            }
        }
        groups
    }

    pub fn put(&mut self, profile: ConnectionProfile) {
        self.profiles.retain(|p| p.id != profile.id);
        self.profiles.push(profile);
        sort_profiles(&mut self.profiles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_error_redacts_encoded_secrets() {
        let profile = ConnectionProfile {
            ssh_password: "Pass Word/1".into(),
            ..Default::default()
        };
        for encoded in ["Pass%20Word%2F1", "Pass+Word%2F1", "Pass%20Word/1"] {
            let message = format!("connect postgresql://ubuntu:{encoded}@db.internal/app failed");
            let sanitized = profile.safe_error(message);
            assert!(
                !sanitized.contains(encoded),
                "encoded secret {encoded} survived: {sanitized}"
            );
            assert!(sanitized.contains("••••"));
        }
    }

    #[test]
    fn safe_error_redacts_database_and_ssh_secrets_from_diagnostics() {
        let profile = ConnectionProfile {
            password: "db-secret-pass-987".into(),
            ssh_password: "ssh-secret-pass-654".into(),
            ..Default::default()
        };

        let log = "\
[+0ms] SSH connect to bastion.example.com:22 as ubuntu\n\
[+15ms] Host key accepted: SHA256:ExampleFingerprintForUnitTestOnly1234567890\n\
[+20ms] Key /home/ubuntu/.ssh/id_ed25519 rejected (ssh-secret-pass-654)\n\
[+40ms] Database auth failed for db-secret-pass-987\n\
[+41ms] Authentication failed";

        let sanitized = profile.safe_error(log.to_string());
        assert!(!sanitized.contains(&profile.password));
        assert!(!sanitized.contains(&profile.ssh_password));
        assert!(sanitized.contains("bastion.example.com:22"));
        assert!(sanitized.contains("ubuntu"));
        assert!(sanitized.contains("/home/ubuntu/.ssh/id_ed25519"));
        assert!(sanitized.contains("SHA256:ExampleFingerprintForUnitTestOnly1234567890"));
        assert!(sanitized.contains("Authentication failed"));
    }
}
