//! The key that a request had when this server first sent a mail there. No other one is ever taken for the same request.
//!
//! A mail is sealed to the public key of its request. Whoever could put a key of his own into its place would read every mail from then on,
//! and nothing would look wrong: the storage takes the mails, its servers sign that they hold them, and the mails are deleted here. The
//! owner alone would find that he cannot open them.
//!
//! A request keeps its key for life, and the storage refuses an order that says something else
//! (`azlin_spaces::SpaceRefusal::AnotherRequestKey`). So another key for a request that is known here is never a change that somebody
//! wanted. The program seals nothing and deletes nothing then, and says so.
//!
//! *Example.* Anna wants a new key for her mails. AzMail ends the request and makes another one, with another id. That one is new here,
//! and its key is written down with the first mail.

use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Read},
    path::Path,
};

use azlin_drop::handover::sha256_hex;
use serde::{Deserialize, Serialize};

use crate::{disk, dropfile::Dropped};

/// The file with the keys, in the state folder.
pub static KEYS_FILE: &str = "request-keys.json";
/// The most bytes of it that are read. One request takes 110.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// The file: the hash of the key of each request.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    keys: BTreeMap<String, String>,
}

/// Why the key does not count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoKey {
    /// The request had another key before.
    Another,
    /// The file with the first keys cannot be read, so nobody knows whether this is the first one.
    Unreadable,
    /// The first key could not be written down. The next start would take another one.
    NotWritten,
}

impl NoKey {
    /// The stable code, as the status shows it.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            NoKey::Another => "request-key-changed",
            NoKey::Unreadable => "request-key-file-unreadable",
            NoKey::NotWritten => "request-key-file-write",
        }
    }
}

/// Says whether the key in `dropped` is the one that its request always had. The first key of a request is written down here, before
/// anything is sealed to it.
///
/// # Errors
///
/// Nothing may be sealed, and no mail deleted.
pub fn is_the_first(state: &Path, dropped: &Dropped) -> Result<(), NoKey> {
    let path = state.join(KEYS_FILE);
    let mut kept = read(&path)?;
    let (request, key) = (dropped.place.request.to_string(), sha256_hex(&dropped.key.to_bytes()));
    match kept.keys.get(&request) {
        Some(first) if *first == key => Ok(()),
        Some(_) => Err(NoKey::Another),
        None => {
            kept.keys.insert(request, key);
            let text = serde_json::to_vec_pretty(&kept).map_err(|_| NoKey::NotWritten)?;
            disk::replace(&path, &text).map_err(|_| NoKey::NotWritten)
        }
    }
}

fn read(path: &Path) -> Result<Kept, NoKey> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Kept::default()),
        Err(_) => return Err(NoKey::Unreadable),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES).read_to_end(&mut bytes).map_err(|_| NoKey::Unreadable)?;
    serde_json::from_slice(&bytes).map_err(|_| NoKey::Unreadable)
}

#[cfg(test)]
#[path = "first_key_test.rs"]
mod tests;
