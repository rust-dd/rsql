use icu_collator::{
    Collator,
    options::{CollatorOptions, Strength},
};
use icu_locale_core::Locale;
use rsql_core::{
    capabilities::{Capabilities, Hierarchy},
    connection::ConnectionForm,
    dialect::{Dialect, GENERIC},
};
use std::collections::BTreeMap;
use uuid::Uuid;

/// The driver of a profile that names none, and of new profiles.
const DEFAULT_DRIVER: &str = "PGSQL";

#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionProfile {
    pub id: String,
    pub driver: String,
    pub username: String,
    pub password: String,
    pub database: String,
    pub host: String,
    pub port: String,
    pub ssl: String,
    pub ssh_enabled: String,
    pub ssh_host: String,
    pub ssh_port: String,
    pub ssh_user: String,
    pub ssh_password: String,
    pub ssh_key_path: String,
    /// The driver's own settings as a JSON object; empty when it has none.
    pub options: String,
    pub name: String,
    pub server_alias: String,
}

impl Default for ConnectionProfile {
    fn default() -> Self {
        let mut form = Self::from_row(Uuid::new_v4().to_string(), &[]);
        form.host = "localhost".into();
        form.apply_driver_defaults();
        form
    }
}

impl ConnectionProfile {
    pub fn from_row(id: String, row: &[String]) -> Self {
        let at = |i: usize, fallback: &str| row.get(i).cloned().unwrap_or_else(|| fallback.into());
        Self {
            id,
            driver: at(0, DEFAULT_DRIVER),
            username: at(1, ""),
            password: at(2, ""),
            database: at(3, ""),
            host: at(4, ""),
            port: at(5, ""),
            ssl: at(6, "false"),
            ssh_enabled: at(7, "false"),
            ssh_host: at(8, ""),
            ssh_port: at(9, "22"),
            ssh_user: at(10, ""),
            ssh_password: at(11, ""),
            ssh_key_path: at(12, ""),
            options: at(13, ""),
            name: at(14, ""),
            server_alias: at(15, ""),
        }
    }

    /// Resets the port and TLS mode to what the profile's driver starts new profiles with.
    pub fn apply_driver_defaults(&mut self) {
        if let Ok(driver) = rsql_core::drivers::find(&self.driver) {
            self.port = driver.default_port().to_string();
            self.ssl = driver.form().default_tls.into();
        }
    }

    pub fn form(&self) -> Option<&'static ConnectionForm> {
        rsql_core::drivers::find(&self.driver)
            .ok()
            .map(|driver| driver.form())
    }

    pub fn options(&self) -> BTreeMap<String, String> {
        serde_json::from_str(&self.options).unwrap_or_default()
    }

    fn route_fields(&self) -> [&String; 14] {
        [
            &self.driver,
            &self.username,
            &self.password,
            &self.database,
            &self.host,
            &self.port,
            &self.ssl,
            &self.ssh_enabled,
            &self.ssh_host,
            &self.ssh_port,
            &self.ssh_user,
            &self.ssh_password,
            &self.ssh_key_path,
            &self.options,
        ]
    }

    pub fn details(&self) -> Vec<String> {
        self.route_fields()
            .into_iter()
            .chain([&self.name, &self.server_alias])
            .cloned()
            .collect()
    }

    pub fn same_route(&self, other: &Self) -> bool {
        self.id == other.id && self.route_fields() == other.route_fields()
    }

    pub fn display_name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    pub fn capabilities(&self) -> Capabilities {
        rsql_core::drivers::find(&self.driver)
            .map(|driver| driver.capabilities())
            .unwrap_or_default()
    }

    pub fn dialect(&self) -> &'static dyn Dialect {
        dialect_of(&self.driver)
    }

    pub fn hierarchy(&self) -> Hierarchy {
        rsql_core::drivers::find(&self.driver)
            .map(|driver| driver.hierarchy())
            .unwrap_or(UNKNOWN_HIERARCHY)
    }
}

/// The hierarchy of a profile whose driver this build does not know.
const UNKNOWN_HIERARCHY: Hierarchy = Hierarchy {
    databases: false,
    schemas: true,
    default_schema: None,
};

fn dialect_of(driver: &str) -> &'static dyn Dialect {
    rsql_core::drivers::find(driver)
        .map(|driver| driver.dialect())
        .unwrap_or(&GENERIC)
}

/// The dialect of an editor without a project: the one a new profile gets.
pub fn default_dialect() -> &'static dyn Dialect {
    dialect_of(DEFAULT_DRIVER)
}

#[derive(Default)]
pub struct Connections {
    pub profiles: Vec<ConnectionProfile>,
    pub legacy_ids: BTreeMap<String, String>,
}
impl Connections {
    pub fn resolve_id(&self, id: &str) -> Option<&ConnectionProfile> {
        let find = |id: &str| self.profiles.iter().find(|profile| profile.id == id);
        find(id).or_else(|| find(self.legacy_ids.get(id)?))
    }

    /// A project without a profile supports nothing.
    pub fn capabilities(&self, id: &str) -> Capabilities {
        self.resolve_id(id)
            .map(ConnectionProfile::capabilities)
            .unwrap_or_default()
    }

    pub fn dialect(&self, id: &str) -> &'static dyn Dialect {
        self.resolve_id(id)
            .map(ConnectionProfile::dialect)
            .unwrap_or(&GENERIC)
    }

    pub fn hierarchy(&self, id: &str) -> Hierarchy {
        self.resolve_id(id)
            .map(ConnectionProfile::hierarchy)
            .unwrap_or(UNKNOWN_HIERARCHY)
    }

    /// What the editor's catalog needs to know about the project's driver.
    pub fn language(&self, id: &str) -> (&'static dyn Dialect, Hierarchy) {
        (self.dialect(id), self.hierarchy(id))
    }

    pub fn from_rows(rows: BTreeMap<String, Vec<String>>) -> Self {
        let mut result = Self::default();
        for (id, row) in &rows {
            if let Some(old) = row
                .get(16)
                .filter(|old| !old.is_empty() && !rows.contains_key(*old))
            {
                result.legacy_ids.insert(old.clone(), id.clone());
            }
            result
                .profiles
                .push(ConnectionProfile::from_row(id.clone(), row));
        }
        sort_profiles(&mut result.profiles);
        result
    }
}

/// Base-sensitivity host-locale order, matching the original `localeCompare`; ties fall back to id.
pub fn sort_profiles(profiles: &mut [ConnectionProfile]) {
    sort_profiles_in(profiles, sys_locale::get_locale().as_deref());
}

fn sort_profiles_in(profiles: &mut [ConnectionProfile], locale: Option<&str>) {
    let locale = locale
        .and_then(|tag| tag.parse::<Locale>().ok())
        .unwrap_or(Locale::UNKNOWN);
    let mut options = CollatorOptions::default();
    options.strength = Some(Strength::Primary);
    let collator = Collator::try_new(locale.into(), options)
        .or_else(|_| Collator::try_new(Default::default(), options))
        .expect("compiled ICU root collation");
    profiles.sort_by_cached_key(|profile| {
        let mut key = Vec::new();
        let Ok(()) = collator.write_sort_key_to(profile.display_name(), &mut key);
        (key, profile.id.clone())
    });
}
