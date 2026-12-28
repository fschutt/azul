//! What came of the last try of each lock on this machine: one file for each lock in the folder `lock-tries` of azci, so that two tries that end
//! together do not write over each other.
//!
//! A result counts for the azci that tried, the start of the machine, the version of the system and the settings of the lock ([`Key`]). With another
//! key the lock is untried, and so it is when the file is missing or cannot be read. An act that got through stays a fault under every key, until a
//! new try is written.

use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize};

use crate::lock_cases::{Act, Tried, Up, Wall};

const FOLDER: &str = "lock-tries";
const VERSION: u32 = 1;
const MOST_BYTES: u64 = 64 << 10;

/// What a result holds for. Compared as a whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// The sha256 of the program.
    pub azci: String,
    /// This start of the machine.
    pub boot: String,
    /// The kernel and the version of the system.
    pub system: String,
    /// The sha256 of the settings of the lock.
    pub settings: String,
    /// What a virtual machine is made of, each by its sha256; absent for the other locks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineParts>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineParts {
    pub firecracker: String,
    pub guest_kernel: String,
}

/// One try of a lock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    version: u32,
    pub key: Key,
    pub tried_ms: u64,
    pub acts: BTreeMap<Act, Tried>,
}

impl Trial {
    pub fn new(key: Key, tried_ms: u64, acts: BTreeMap<Act, Tried>) -> Trial {
        Trial { version: VERSION, key, tried_ms, acts }
    }

    /// How the lock stands by this try, for a machine whose key is `now`. `wanted`: the acts that have to be refused.
    pub fn up(&self, now: &Key, wanted: &[Act]) -> Up {
        if self.acts.values().any(|tried| *tried == Tried::GotOut) {
            return Up::Fault;
        }
        let all = !wanted.is_empty() && wanted.iter().all(|act| self.acts.get(act) == Some(&Tried::Refused));
        if all && self.key == *now { Up::Stands } else { Up::Untried }
    }
}

fn file(root: &Path, wall: Wall) -> PathBuf {
    let name = match wall {
        Wall::Engine => "engine.json",
        Wall::Box => "box.json",
        Wall::Account => "account.json",
        Wall::VirtualMachine => "virtual-machine.json",
    };
    root.join(FOLDER).join(name)
}

/// Keeps a result in the folder `root` of azci.
pub fn write(root: &Path, wall: Wall, result: &Trial) -> Result<(), String> {
    let file = file(root, wall);
    fs::create_dir_all(root.join(FOLDER)).map_err(|e| crate::fsio::io_error(&file, &e))?;
    let text = serde_json::to_string_pretty(result).map_err(|e| format!("{}: {e}", file.display()))?;
    crate::private::write(&file, text).map_err(|e| crate::fsio::io_error(&file, &e))
}

/// The last result of a lock. `Err` says why it cannot be read; the lock is untried then as well.
pub fn read(root: &Path, wall: Wall) -> Result<Option<Trial>, String> {
    let file = file(root, wall);
    if !file.exists() {
        return Ok(None);
    }
    let result: Trial = serde_json::from_str(&crate::fsio::read_text_capped(&file, MOST_BYTES)?).map_err(|e| format!("{}: {e}", file.display()))?;
    if result.version != VERSION {
        return Err(format!("{}: it has version {}, and this azci reads {VERSION}", file.display(), result.version));
    }
    Ok(Some(result))
}

/// How a lock stands on this machine by its last try.
pub fn up(root: &Path, wall: Wall, now: &Key, wanted: &[Act]) -> Up {
    match read(root, wall) {
        Ok(Some(result)) => result.up(now, wanted),
        Ok(None) | Err(_) => Up::Untried,
    }
}

#[cfg(test)]
#[path = "lock_tries_test.rs"]
mod tests;
