//! What the connection form asks for, per driver.

/// One TLS mode a driver accepts, as stored in the profile.
pub struct TlsMode {
    pub value: &'static str,
    pub title: &'static str,
    pub description: &'static str,
}

/// A driver-specific setting, stored under `key` in the profile's options.
pub struct OptionField {
    pub key: &'static str,
    pub label: &'static str,
    pub placeholder: &'static str,
}

pub struct ConnectionForm {
    /// Host, port and the SSH tunnel; off for file databases.
    pub network: bool,
    /// Username and password.
    pub credentials: bool,
    pub database_label: &'static str,
    pub database_placeholder: &'static str,
    pub username_placeholder: &'static str,
    /// Ordered from least to most strict; the field is hidden when empty.
    pub tls_modes: &'static [TlsMode],
    /// The mode a new profile starts with.
    pub default_tls: &'static str,
    /// A sample URL for the form's URL field; `None` hides it and `Driver::parse_url` goes unused.
    pub url_example: Option<&'static str>,
    pub options: &'static [OptionField],
}

impl ConnectionForm {
    /// The mode a stored value selects: blank or "false" is the least strict, anything unknown the most.
    pub fn stored_tls(&self, value: &str) -> Option<&'static TlsMode> {
        let modes = self.tls_modes;
        modes
            .iter()
            .find(|mode| mode.value == value)
            .or_else(|| match value {
                "" | "false" => modes.first(),
                _ => modes.last(),
            })
    }
}

/// Profile fields read from a connection URL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionUrl {
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub database: String,
    pub tls: String,
}
