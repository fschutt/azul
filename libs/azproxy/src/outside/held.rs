//! The mails of the previews that went nowhere: of each version how many, when the last one came and who would have got it. No text is kept,
//! and the log of the mails has no address, so this is one private file of its own, for the owner who asks ([`super::command`]).

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::{json, Value};

use crate::{
    lock::{self, Thing},
    store::Store,
};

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

/// What the file has.
enum Kept {
    List(Vec<Held>),
    /// This program did not write it.
    Damaged,
}

/// Reads the file. One that is not there has no mails; one that cannot be looked at is a failure.
fn kept(store: &Store, now: u64) -> Result<Kept, Failure> {
    let file = store.mail_held_file();
    match std::fs::symlink_metadata(&file) {
        Ok(_) => {}
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(Kept::List(Vec::new())),
        Err(why) => return Err(Failure::new(exit::FAILED, "mail-held", format!("{}: {why}", file.display()))),
    }
    let list = serde_json::from_slice::<Value>(&perm::read_capped(&file, MOST_BYTES)?).ok();
    let list: Option<Vec<Held>> = list.as_ref().and_then(Value::as_array).and_then(|list| list.iter().map(Held::of_json).collect());
    let Some(mut list) = list else { return Ok(Kept::Damaged) };
    list.retain(|one| now.saturating_sub(one.at) < KEPT);
    list.sort_by(|a, b| b.at.cmp(&a.at));
    Ok(Kept::List(list))
}

/// What is kept at `now`, the newest first.
///
/// # Errors
///
/// The failure of the disk, and one for a file that this program did not write.
pub(super) fn read(store: &Store, now: u64) -> Result<Vec<Held>, Failure> {
    match kept(store, now)? {
        Kept::List(list) => Ok(list),
        Kept::Damaged => Err(Failure::new(exit::FAILED, "mail-held", format!("{} is no list of mails", store.mail_held_file().display()))),
    }
}

/// Counts one more mail of a version. A damaged file is begun anew, and that is said in the log. During an update two servers count for a moment, the
/// one that ends and the new one: each waits for the other.
///
/// # Errors
///
/// The failure of the disk; what was counted before stays.
pub(super) fn add(store: &Store, version: u64, to: &str, now: u64) -> Result<(), Failure> {
    let _turn = lock::turn(store.root(), Thing::HeldMails, lock::OWN_NAME, lock::WAIT)?;
    let mut list = match kept(store, now)? {
        Kept::List(list) => list,
        Kept::Damaged => {
            eprintln!("azproxy: the mails of the previews are counted anew: {} is no list of mails", store.mail_held_file().display());
            Vec::new()
        }
    };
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
