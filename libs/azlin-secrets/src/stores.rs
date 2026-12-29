//! The list of stores, `<root>/stores.json`, which azci and AzWorkspace share. It holds
//! names, kinds, addresses and the names of keyring items: nothing secret.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde_json::{json, Value as Json};

use crate::{name::is_word, Result, SecretsError};

/// The keyring item of the root key, unless a store names another.
pub const DEFAULT_KEY_ID: &str = "io.azlin.ci.secret-dek";
/// The name of the built-in local store.
pub const LOCAL_STORE: &str = "local";
const LOCAL_FILE: &str = "secrets.sqlite.db";
const LIST_FILE: &str = "stores.json";
/// A larger list file is not read.
const LARGEST_FILE: u64 = 256 * 1024;

/// The caps. An app may change them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub stores: usize,
    /// Secrets in one store.
    pub secrets: usize,
    /// Characters of a secret's name.
    pub name_chars: usize,
    pub value_bytes: usize,
    /// Characters of a repository, environment, runner or store name.
    pub target_chars: usize,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps {
            stores: 32,
            secrets: 4096,
            name_chars: 80,
            value_bytes: 64 * 1024,
            target_chars: 100,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreKind {
    /// A libsql database (Turso).
    Libsql,
    /// A Vault server, KV version 2 at `secret/`.
    Vault,
    /// A SQLite file on this machine.
    Azlin,
}

impl StoreKind {
    pub fn name(self) -> &'static str {
        match self {
            StoreKind::Libsql => "libsql",
            StoreKind::Vault => "vault",
            StoreKind::Azlin => "azlin",
        }
    }

    pub fn parse(name: &str) -> Option<StoreKind> {
        [StoreKind::Libsql, StoreKind::Vault, StoreKind::Azlin]
            .into_iter()
            .find(|k| k.name() == name)
    }
}

/// One store of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreEntry {
    pub name: String,
    pub kind: StoreKind,
    /// The file of an `azlin` store, the URL of the others.
    pub address: String,
    /// The keyring item with the root key. A Vault server does not use one.
    pub keyring_id: String,
}

/// `libsql://` becomes `https://`. Plain `http://` only to this machine. Nothing secret may
/// be in the address, so no user, password or query.
fn clean_url(url: &str) -> Result<String> {
    let url = url.trim().trim_end_matches('/');
    let url = match url.strip_prefix("libsql://") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_string(),
    };
    let (scheme, rest) = url.split_once("://").ok_or(SecretsError::BadAddress)?;
    let strange = |c: char| c.is_whitespace() || c.is_control() || "@?#\"'\\".contains(c);
    let host = rest.split('/').next().unwrap_or("");
    if host.is_empty() || url.len() > 2048 || rest.contains(strange) {
        return Err(SecretsError::BadAddress);
    }
    let this_machine = ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|local| host == *local || host.strip_prefix(local).is_some_and(|p| p.starts_with(':')));
    match scheme {
        "https" => Ok(url),
        "http" if this_machine => Ok(url),
        _ => Err(SecretsError::BadAddress),
    }
}

impl StoreEntry {
    /// A checked entry: the address in its clean form.
    pub(crate) fn new(
        name: &str,
        kind: StoreKind,
        address: &str,
        keyring_id: &str,
        caps: &Caps,
    ) -> Result<StoreEntry> {
        if !is_word(name, caps.target_chars) || !is_word(keyring_id, caps.target_chars) {
            return Err(SecretsError::BadName);
        }
        let address = match kind {
            StoreKind::Azlin if Path::new(address).is_absolute() => address.to_string(),
            StoreKind::Azlin => return Err(SecretsError::BadAddress),
            StoreKind::Libsql | StoreKind::Vault => clean_url(address)?,
        };
        Ok(StoreEntry {
            name: name.to_string(),
            kind,
            address,
            keyring_id: keyring_id.to_string(),
        })
    }

    fn to_json(&self) -> Json {
        json!({
            "name": self.name,
            "kind": self.kind.name(),
            "address": self.address,
            "keyring_id": self.keyring_id,
        })
    }

    fn from_json(json: &Json) -> Option<StoreEntry> {
        let text = |key: &str| json[key].as_str();
        StoreEntry::new(
            text("name")?,
            StoreKind::parse(text("kind")?)?,
            text("address")?,
            text("keyring_id")?,
            &Caps::default(),
        )
        .ok()
    }
}

/// The default file of a local store.
pub(crate) fn local_file(root: &Path) -> PathBuf {
    root.join(LOCAL_FILE)
}

/// The stores and which one is active. The local store is always there, so nothing leaves
/// the machine unless another one was added and chosen.
#[derive(Clone, Debug)]
pub(crate) struct StoreList {
    path: PathBuf,
    pub stores: Vec<StoreEntry>,
    pub active: String,
    /// Whether the file exists: some store was chosen once.
    pub saved: bool,
}

impl StoreList {
    /// Without a file there is the local store only. A file that cannot be read is an
    /// error, never the default.
    pub fn load(root: &Path) -> Result<StoreList> {
        let path = root.join(LIST_FILE);
        let local = StoreEntry::new(
            LOCAL_STORE,
            StoreKind::Azlin,
            local_file(root).to_str().ok_or(SecretsError::BadAddress)?,
            DEFAULT_KEY_ID,
            &Caps::default(),
        )?;
        let Some(text) = read_text(&path, LARGEST_FILE)? else {
            return Ok(StoreList {
                path,
                stores: vec![local],
                active: LOCAL_STORE.to_string(),
                saved: false,
            });
        };
        let json: Json = serde_json::from_str(&text).map_err(|_| SecretsError::Damaged)?;
        if json["version"] != 1 {
            return Err(SecretsError::Damaged);
        }
        let mut stores = json["stores"]
            .as_array()
            .ok_or(SecretsError::Damaged)?
            .iter()
            .map(|s| StoreEntry::from_json(s).ok_or(SecretsError::Damaged))
            .collect::<Result<Vec<_>>>()?;
        if !stores.iter().any(|s| s.name == LOCAL_STORE) {
            stores.insert(0, local);
        }
        let active = json["active"].as_str().ok_or(SecretsError::Damaged)?.to_string();
        if !stores.iter().any(|s| s.name == active) {
            return Err(SecretsError::Damaged);
        }
        Ok(StoreList { path, stores, active, saved: true })
    }

    pub fn find(&self, name: &str) -> Result<&StoreEntry> {
        self.stores
            .iter()
            .find(|s| s.name == name)
            .ok_or(SecretsError::NotFound)
    }

    pub fn save(&mut self) -> Result<()> {
        let text = serde_json::to_string_pretty(&json!({
            "version": 1,
            "active": self.active,
            "stores": self.stores.iter().map(StoreEntry::to_json).collect::<Vec<_>>(),
        }))
        .map_err(|e| SecretsError::Other(e.to_string()))?;
        write_private(&self.path, &text)?;
        self.saved = true;
        Ok(())
    }
}

/// The text of a file of at most `most` bytes; `None` when there is none. A file that cannot be read is an error.
pub(crate) fn read_text(path: &Path, most: u64) -> Result<Option<String>> {
    let unreadable = |e: io::Error| SecretsError::Other(format!("{}: {e}", path.display()));
    match fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(unreadable(e)),
        Ok(file) if file.len() > most => Err(SecretsError::Damaged),
        Ok(_) => fs::read_to_string(path).map(Some).map_err(unreadable),
    }
}

/// Replaces a file that only this user can read. A reader finds the old text or the new one, never a part.
pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    let failed = |e: io::Error| SecretsError::Other(format!("{}: {e}", path.display()));
    private_folder(path.parent().ok_or(SecretsError::BadAddress)?).map_err(failed)?;
    let new = path.with_extension("json.new");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new).map_err(failed)?;
    file.write_all(text.as_bytes()).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    fs::rename(&new, path).map_err(failed)
}

/// A folder only this user can enter.
pub(crate) fn private_folder(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

#[cfg(test)]
#[path = "stores_test.rs"]
mod tests;
