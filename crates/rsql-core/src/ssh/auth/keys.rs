use std::path::{Path, PathBuf};
use std::sync::Arc;

use russh::keys::{self, PrivateKey};

const DEFAULT_IDENTITY_NAMES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// A private key read from disk.
#[derive(Clone)]
pub(super) struct KeyFile {
    pub source: String,
    pub key: Arc<PrivateKey>,
    /// The typed SSH password turned out to be this key's passphrase.
    pub unlocked_by_password: bool,
}

pub(crate) fn default_identity_paths() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let ssh_dir = home.join(".ssh");
    DEFAULT_IDENTITY_NAMES
        .into_iter()
        .map(|name| ssh_dir.join(name))
        .filter(|path| path.is_file())
        .collect()
}

pub(super) fn expand_key_path(path: &str) -> PathBuf {
    expand_key_path_with_home(path, dirs::home_dir().as_deref())
}

/// Resolves `~` and `~/` against `home`. Other paths are returned as typed,
/// with surrounding whitespace removed.
pub(super) fn expand_key_path_with_home(path: &str, home: Option<&Path>) -> PathBuf {
    let path = path.trim();
    if let Some(home) = home {
        if path == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = path.strip_prefix("~/") {
            return home.join(rest);
        }
        #[cfg(windows)]
        if let Some(rest) = path.strip_prefix(r"~\") {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

/// Reads a key without `password` first, so a key that needs it is recognised.
pub(super) fn load_key_file(path: &Path, password: Option<&str>) -> Result<KeyFile, String> {
    let (key, unlocked_by_password) = match (keys::load_secret_key(path, None), password) {
        (Ok(key), _) => (key, false),
        (Err(keys::Error::KeyIsEncrypted), None) => {
            return Err("key is encrypted and no passphrase was provided".into());
        }
        (Err(err), None) => return Err(err.to_string()),
        (Err(_), Some(password)) => {
            let key = keys::load_secret_key(path, Some(password))
                .map_err(|err| format!("could not read or decrypt key: {err}"))?;
            (key, true)
        }
    };
    Ok(KeyFile {
        source: path.to_string_lossy().into_owned(),
        key: Arc::new(key),
        unlocked_by_password,
    })
}
