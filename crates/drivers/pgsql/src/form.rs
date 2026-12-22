//! The PostgreSQL connection form and `postgresql://` URLs.

use percent_encoding::percent_decode_str;
use rsql_driver::connection::{ConnectionForm, ConnectionUrl, TlsMode};
use url::Url;

const MODES: [TlsMode; 5] = [
    TlsMode {
        value: "disable",
        title: "Disable — no TLS",
        description: "Unencrypted connection",
    },
    TlsMode {
        value: "prefer",
        title: "Prefer — TLS if available, unverified",
        description: "Prefer encryption without verifying the server",
    },
    TlsMode {
        value: "require",
        title: "Require — TLS, unverified",
        description: "Require encryption without verifying the server",
    },
    TlsMode {
        value: "verify-ca",
        title: "Verify CA — trusted certificate",
        description: "Verify certificate authority",
    },
    TlsMode {
        value: "verify-full",
        title: "Verify full — trusted certificate and host name",
        description: "Verify certificate authority and host name",
    },
];

pub static FORM: ConnectionForm = ConnectionForm {
    network: true,
    credentials: true,
    database_label: "Database",
    database_placeholder: "mydb",
    username_placeholder: "postgres",
    tls_modes: &MODES,
    default_tls: "prefer",
    url_example: Some("postgresql://user:password@host:5432/database"),
    options: &[],
};

fn decode(raw: &str, label: &str) -> Result<String, String> {
    let error = || format!("The {label} contains invalid percent-encoding.");
    for (index, _) in raw.match_indices('%') {
        if !raw
            .as_bytes()
            .get(index + 1..index + 3)
            .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        {
            return Err(error());
        }
    }
    percent_decode_str(raw)
        .decode_utf8()
        .map(|s| s.into_owned())
        .map_err(|_| error())
}

pub fn parse_url(input: &str) -> Result<ConnectionUrl, String> {
    let raw = input.trim();
    if !raw.split_once("://").is_some_and(|(s, _)| {
        s.eq_ignore_ascii_case("postgres") || s.eq_ignore_ascii_case("postgresql")
    }) {
        return Err("A connection URL starts with postgresql:// or postgres://.".into());
    }
    let url =
        Url::parse(raw).map_err(|_| "The connection URL is malformed. Check the host and port.")?;
    let host = decode(
        url.host_str()
            .unwrap_or("localhost")
            .trim_start_matches('[')
            .trim_end_matches(']'),
        "host",
    )?;
    if host.contains(',') {
        return Err("Multiple hosts are not supported.".into());
    }
    let port = url.port().unwrap_or(5432);
    if port == 0 {
        return Err("Port 0 is out of range.".into());
    }
    let mut ssl = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "ssl" => {
                return Err(
                    "Use sslmode=require or sslmode=verify-full instead of \"ssl\".".into(),
                );
            }
            "sslmode" => {
                if ssl.is_some() {
                    return Err("Specify sslmode only once in the connection URL.".into());
                }
                ssl = Some(value);
            }
            _ => return Err(format!("Unsupported connection option \"{key}\".")),
        }
    }
    let ssl = ssl.as_deref().unwrap_or("prefer");
    if ssl == "allow" {
        return Err("sslmode=allow is not supported.".into());
    }
    if !MODES.iter().any(|mode| mode.value == ssl) {
        return Err(format!("Unknown sslmode \"{ssl}\"."));
    }
    Ok(ConnectionUrl {
        host,
        port: port.to_string(),
        database: decode(
            url.path().strip_prefix('/').unwrap_or(url.path()),
            "database name",
        )?,
        username: decode(url.username(), "user name")?,
        password: decode(url.password().unwrap_or(""), "password")?,
        tls: ssl.into(),
    })
}
