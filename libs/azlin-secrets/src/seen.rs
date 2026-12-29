//! What this machine remembers of the secrets on a server: the newest version of each that it has seen, in `<root>/seen.json`. No values.
//!
//! A value is bound to its name, its scope and its version, so a server cannot make one up. But it can leave one out: a password leaked and was
//! changed, and without the row of the new version a job gets the leaked one again; or the value for one repository is missing, and the job gets the
//! one of the whole organization. So a version that was seen here once is the least that this machine takes from then on. A version counts as seen after
//! its value was opened with the root key, or was sealed here: a number alone is only a word of the server.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Map, Value as Json};

use crate::{
    stores::{private_folder, read_text, write_private},
    Result, Scope, SecretsError,
};

const FILE: &str = "seen.json";
const LARGEST_FILE: u64 = 16 << 20;
/// The most that a server's own word counts for a secret that is deleted: a larger one would leave no number for the versions after it.
const MOST_SAID: u64 = u32::MAX as u64;

/// What is known of one secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Known {
    Nothing,
    /// It was there, and this was its newest version.
    There(u64),
    /// It was deleted from here, and this was its newest version.
    Deleted(u64),
}

impl Known {
    /// The newest version, 0 when there was none.
    pub fn version(self) -> u64 {
        match self {
            Known::Nothing => 0,
            Known::There(version) | Known::Deleted(version) => version,
        }
    }

    fn to_json(self) -> Option<Json> {
        match self {
            Known::Nothing => None,
            Known::There(version) => Some(json!({ "there": version })),
            Known::Deleted(version) => Some(json!({ "deleted": version })),
        }
    }

    fn from_json(json: &Json) -> Option<Known> {
        let (word, version) = json.as_object().filter(|facts| facts.len() == 1)?.iter().next()?;
        match word.as_str() {
            "there" => version.as_u64().map(Known::There),
            "deleted" => version.as_u64().map(Known::Deleted),
            _ => None,
        }
    }
}

/// The secrets of each server, by scope and name.
type Table = BTreeMap<String, BTreeMap<String, Known>>;

/// The memory for one server.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    root: PathBuf,
    server: String,
}

fn row(scope: &Scope, name: &str) -> String {
    format!("{}/{}/{name}", scope.kind(), scope.target())
}

impl Seen {
    pub fn new(root: &Path, server: &str) -> Seen {
        Seen { root: root.to_path_buf(), server: server.to_string() }
    }

    fn load(&self) -> Result<Table> {
        let Some(text) = read_text(&self.root.join(FILE), LARGEST_FILE)? else { return Ok(Table::new()) };
        let json: Json = serde_json::from_str(&text).map_err(|_| SecretsError::Damaged)?;
        let servers = json["servers"].as_object().filter(|_| json["version"] == 1).ok_or(SecretsError::Damaged)?;
        let secrets = |rows: &Json| -> Option<BTreeMap<String, Known>> { rows.as_object()?.iter().map(|(row, known)| Some((row.clone(), Known::from_json(known)?))).collect() };
        servers.iter().map(|(server, rows)| Ok((server.clone(), secrets(rows).ok_or(SecretsError::Damaged)?))).collect()
    }

    pub fn known(&self, scope: &Scope, name: &str) -> Result<Known> {
        Ok(self.load()?.get(&self.server).and_then(|rows| rows.get(&row(scope, name))).copied().unwrap_or(Known::Nothing))
    }

    /// Remembers what `change` makes of what is known. Other programs of the person wait: azci and AzWorkspace share the file.
    fn remember(&self, scope: &Scope, name: &str, change: impl FnOnce(Known) -> Known) -> Result<()> {
        let failed = |e: std::io::Error| SecretsError::Other(format!("{}: {e}", self.root.join(FILE).display()));
        private_folder(&self.root).map_err(failed)?;
        let held = fs::OpenOptions::new().write(true).create(true).truncate(false).open(self.root.join("seen.lock")).map_err(failed)?;
        held.lock().map_err(failed)?;
        let mut table = self.load()?;
        let rows = table.entry(self.server.clone()).or_default();
        let before = rows.get(&row(scope, name)).copied().unwrap_or(Known::Nothing);
        let after = change(before);
        if after == before {
            return Ok(());
        }
        rows.insert(row(scope, name), after);
        let shown = |rows: &BTreeMap<String, Known>| Json::Object(rows.iter().filter_map(|(row, known)| Some((row.clone(), known.to_json()?))).collect::<Map<_, _>>());
        let servers: Map<String, Json> = table.iter().map(|(server, rows)| (server.clone(), shown(rows))).collect();
        write_private(&self.root.join(FILE), &json!({ "version": 1, "servers": servers }).to_string())
    }

    /// The value of this version was opened or sealed here.
    pub fn saw(&self, scope: &Scope, name: &str, version: u64) -> Result<()> {
        self.remember(scope, name, |known| if version > known.version() { Known::There(version) } else { known })
    }

    /// The secret was deleted from here. `said` is the newest version that the server named before.
    pub fn deleted(&self, scope: &Scope, name: &str, said: u64) -> Result<()> {
        self.remember(scope, name, |known| match known.version().max(said.min(MOST_SAID)) {
            0 => Known::Nothing,
            version => Known::Deleted(version),
        })
    }

    /// Whether the newest version that the server shows, or that it shows none, fits what is known here.
    pub fn judge(&self, scope: &Scope, name: &str, shown: Option<u64>) -> Result<()> {
        match (self.known(scope, name)?, shown) {
            (Known::There(known), None) => Err(SecretsError::Gone { known }),
            (Known::There(known), Some(shown)) if shown < known => Err(SecretsError::Older { known, shown }),
            (Known::Deleted(known), Some(shown)) if shown <= known => Err(SecretsError::Older { known, shown }),
            (Known::Nothing | Known::Deleted(_), None) => Ok(()),
            (_, Some(shown)) => self.saw(scope, name, shown),
        }
    }
}

#[cfg(test)]
#[path = "seen_test.rs"]
mod tests;
