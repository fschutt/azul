//! The mails of the previews that went nowhere: of each version how many, when the last one came and who would have got it. No text is kept,
//! and the log of the mails has no address, so this is one private file of its own, for the owner who asks ([`super::command`]).

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::{json, Value};

use crate::store::Store;

/// The versions that are kept, the ones with the newest mails, and for how long after the last one.
const MOST_VERSIONS: usize = 16;
const KEPT: u64 = 30 * 86_400;
const MOST_BYTES: u64 = 64 * 1024;

/// The mails of one version that went nowhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Held {
    pub(super) version: u64,
    pub(super) mails: u64,
    /// When the last one came.
    pub(super) at: u64,
    /// The last recipient of the last one.
    pub(super) to: String,
}

impl Held {
    pub(super) fn to_json(&self) -> Value {
        json!({ "version": self.version, "mails": self.mails, "at": self.at, "to": self.to })
    }

    fn of_json(value: &Value) -> Option<Held> {
        Some(Held { version: value["version"].as_u64()?, mails: value["mails"].as_u64()?, at: value["at"].as_u64()?, to: value["to"].as_str()?.to_string() })
    }
}

/// What is kept at `now`, the newest first.
///
/// # Errors
///
/// The failure of the disk, and one for a file that this program did not write.
pub(super) fn read(store: &Store, now: u64) -> Result<Vec<Held>, Failure> {
    let file = store.mail_held_file();
    if !file.is_file() {
        return Ok(Vec::new());
    }
    let list = serde_json::from_slice::<Value>(&perm::read_capped(&file, MOST_BYTES)?).ok();
    let list: Option<Vec<Held>> = list.as_ref().and_then(Value::as_array).and_then(|list| list.iter().map(Held::of_json).collect());
    let mut list = list.ok_or_else(|| Failure::new(exit::FAILED, "mail-held", format!("{} is no list of mails", file.display())))?;
    list.retain(|one| now.saturating_sub(one.at) < KEPT);
    list.sort_by(|a, b| b.at.cmp(&a.at));
    Ok(list)
}

/// Counts one more mail of a version. A file that cannot be read is begun anew, and that is said in the log. One call at a time.
///
/// # Errors
///
/// The failure of the disk.
pub(super) fn add(store: &Store, version: u64, to: &str, now: u64) -> Result<(), Failure> {
    let mut list = read(store, now).unwrap_or_else(|why| {
        eprintln!("azproxy: the mails of the previews are counted anew: {}", why.message);
        Vec::new()
    });
    let before = list.iter().position(|one| one.version == version).map_or(0, |at| list.remove(at).mails);
    list.insert(0, Held { version, mails: before.saturating_add(1), at: now, to: to.to_string() });
    list.truncate(MOST_VERSIONS);
    let file = store.mail_held_file();
    if let Some(folder) = file.parent() {
        perm::make_private_dir(folder)?;
    }
    perm::write_file(&file, Value::Array(list.iter().map(Held::to_json).collect()).to_string().as_bytes(), 0o600, true)
}

#[cfg(test)]
#[path = "held_test.rs"]
mod tests;
