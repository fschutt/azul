//! Keeps the result of the last test of each lock on this machine, in the folder `lock-tries` of azci. Each lock has a file of its own, for
//! example `box.json`, so two tests that end at the same time both keep their result.
//!
//! A good result counts for one version of azci, one start of the machine, one version of the system and one set of limits ([`Key`]). After an
//! update, for example, the lock counts as untested. A bad result counts on, whatever changes, until a new test replaces it.

use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize};

use crate::lock_cases::{Act, Tried, Up, Wall};

const FOLDER: &str = "lock-tries";
const VERSION: u32 = 1;
const MOST_BYTES: u64 = 64 << 10;

/// What a good result counts for. If one of the fields changes, the lock is untested again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// The sha256 of the program azci.
    pub azci: String,
    /// The number that Linux gives to each start of the machine.
    pub boot: String,
    /// The name of the system and the version of its kernel.
    pub system: String,
    /// The sha256 of the limits and settings of the lock.
    pub settings: String,
    /// For the lock "virtual machine" only: the sha256 of its parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineParts>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineParts {
    pub firecracker: String,
    pub guest_kernel: String,
}

/// The result of one test of a lock.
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

    /// The state of the lock by this result. `now` is the key of the machine today, and `wanted` are the tests that have to be refused.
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

/// Writes a result. `root` is the folder of azci.
pub fn write(root: &Path, wall: Wall, result: &Trial) -> Result<(), String> {
    let file = file(root, wall);
    fs::create_dir_all(root.join(FOLDER)).map_err(|e| crate::fsio::io_error(&file, &e))?;
    let text = serde_json::to_string_pretty(result).map_err(|e| format!("{}: {e}", file.display()))?;
    crate::private::write(&file, text).map_err(|e| crate::fsio::io_error(&file, &e))
}

/// Reads the last result of a lock. `Ok(None)`: it was never tested here. `Err`: the file is damaged, and the text says how.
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

/// The state of a lock on this machine. Without a result that can be read it is untested.
pub fn up(root: &Path, wall: Wall, now: &Key, wanted: &[Act]) -> Up {
    match read(root, wall) {
        Ok(Some(result)) => result.up(now, wanted),
        Ok(None) | Err(_) => Up::Untried,
    }
}

#[cfg(test)]
#[path = "lock_tries_test.rs"]
mod tests;
