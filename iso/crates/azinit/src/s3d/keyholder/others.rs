//! The box keys of the other voters: what a copy of a key of the group is sealed to.
//!
//! The signed map names only the hash of the key ([`Server::seal`]), because the key itself has some 1,700 bytes. The leader asks each voter
//! for the whole key and compares. An example: somebody writes a key of his own into the way between two servers, or into the control
//! database. Its hash is not the one that the operator signed, so it is refused, and whatever is sealed later stays closed to him.
//!
//! A key that fitted once is compared again before each use, with the newest map of then. The keys also lie in a file, so that a server
//! that has just started can seal for a voter that is away at that moment.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use azlin_proto::keys::{strong_public_of, KeyError};
use azlin_proto::placement::map::{ClusterMap, NoSeal, Server};
use azlin_proto::placement::ServerId;

use crate::util::durable::DurableFile;

/// The name of the file in the home of the node's state.
pub const FILE: &str = "voter-box-keys";

/// More characters than the text of a key ever has: `s3:` and base64 of 1,703 bytes.
pub const TEXT_MAX: usize = 4096;
/// So many servers may vote at the same time and still have their keys in the file.
const KEPT_MAX: usize = 64;

/// The keys of the other voters, each under the number of its server.
pub struct Others {
    place: PathBuf,
    keys: Mutex<BTreeMap<ServerId, String>>,
}

/// Why a key that a server showed is not used.
#[derive(Debug, thiserror::Error)]
pub enum NotItsKey {
    /// The newest map has no such server, or it may not vote.
    #[error("the newest signed map does not name the server as one that may vote")]
    NoVoter,
    #[error("it is no box key: {0}")]
    Form(KeyError),
    #[error("{0}")]
    Map(NoSeal),
    /// The work of comparing it broke off.
    #[error("the key could not be compared")]
    NotKept,
}

/// Whether the map that names `server` says that `text` is its key.
fn is_of(server: &Server, text: &str) -> Result<(), NotItsKey> {
    if text.len() > TEXT_MAX {
        return Err(NotItsKey::Form(KeyError::Form));
    }
    let key = strong_public_of(text).map_err(NotItsKey::Form)?;
    server.takes_secrets_by(&key).map_err(NotItsKey::Map)
}

impl Others {
    /// Reads the file in `home`. A file that cannot be read counts as empty: the leader asks the servers again.
    pub fn open(home: &Path) -> Others {
        let place = home.join(FILE);
        let keys = match read(&place) {
            Ok(keys) => keys,
            Err(why) => {
                log::warn!(target: "azlin::group_keys", "{}: {why}; the servers are asked again", place.display());
                BTreeMap::new()
            }
        };
        Others {
            place,
            keys: Mutex::new(keys),
        }
    }

    /// The key of `server`, if a key is there that fits to what the map says about it.
    pub fn of(&self, server: &Server) -> Option<String> {
        let keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        let text = keys.get(&server.id)?;
        is_of(server, text).ok()?;
        Some(text.clone())
    }

    /// Keeps the key that `server` showed. The keys of servers that `map` has removed go at the same time.
    ///
    /// # Errors
    /// It is not the key that the map names. The key from before stays.
    pub fn keep(&self, map: &ClusterMap, server: &Server, text: &str) -> Result<(), NotItsKey> {
        let text = text.trim();
        is_of(server, text)?;
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        if keys.get(&server.id).is_some_and(|had| had == text) {
            return Ok(());
        }
        keys.insert(server.id, text.to_string());
        keys.retain(|id, _| map.eligible().any(|server| server.id == *id));
        let lines = keys.iter().take(KEPT_MAX);
        let lines: String = lines.map(|(id, text)| format!("{id} {text}\n")).collect();
        // they are in the memory in any case, and after a restart the servers are asked again
        if let Err(why) = DurableFile::secret(&self.place).replace(lines.as_bytes()) {
            log::warn!(target: "azlin::group_keys", "{}: {why}", self.place.display());
        }
        Ok(())
    }
}

fn read(place: &Path) -> Result<BTreeMap<ServerId, String>, String> {
    let most = (TEXT_MAX * KEPT_MAX) as u64;
    let text = match std::fs::metadata(place) {
        Ok(meta) if meta.len() > most => return Err("it is too long".into()),
        Ok(_) => std::fs::read_to_string(place).map_err(|why| why.to_string())?,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(why) => return Err(why.to_string()),
    };
    let line = |line: &str| {
        let (id, text) = line.split_once(' ')?;
        Some((id.parse().ok()?, text.to_string()))
    };
    let keys: Option<BTreeMap<ServerId, String>> = text.lines().map(line).collect();
    keys.ok_or_else(|| "a line of it has no number and key".into())
}

#[cfg(test)]
#[path = "others_test.rs"]
mod tests;
