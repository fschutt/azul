//! Objects of the repository that are not in use any more: old entries of the log and their lists.
//!
//! The packs of files are not the only thing in the storage. Each entry of the space's log is an object,
//! with a list of the versions that it brought, and now and then a table that sums the lists up. They can
//! go when nobody has to read them any more.
//!
//! An entry has to stay as long as one of its versions is kept. Example: Bob brings `contract.pdf` with
//! entry 91, and Anna's computer later cleans up. If entry 91 went, a new laptop would find the file and no
//! signature of Bob for it. It could not tell the file from one that the server has made up.
//!
//! Which objects are in use is worked out by the part of the program that reads the log. This one compares
//! that with what the storage has.

use core::fmt;
use std::collections::BTreeSet;

use azlin_keys::UnixTime;

use super::clean::GRACE;
use crate::ids::PackName;

/// Where the objects of the log lie: its entries with their lists, and the tables.
pub const LOG: [&str; 2] = ["log/", "origins/"];

/// The names of the objects that are in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InUse {
    folders: Vec<String>,
    names: BTreeSet<String>,
    read_at: UnixTime,
}

/// Why it is not known what is in use. No object goes then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotJudged {
    /// The newest object is not among the names, so the list of them is not the right one.
    WithoutTheNewest,
    /// A name lies in none of the folders.
    OtherFolder,
}

impl fmt::Display for NotJudged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotJudged::WithoutTheNewest => {
                f.write_str("the list of what is in use does not have the newest object")
            }
            NotJudged::OtherFolder => {
                f.write_str("the list of what is in use names an object of another folder")
            }
        }
    }
}

impl std::error::Error for NotJudged {}

impl InUse {
    /// `names` are the objects in these `folders` that have to stay, as of the newest entry. Objects in other
    /// folders are never judged. For the log the folders are [`LOG`].
    ///
    /// `newest` is one that is in use for certain, for the log the newest entry. `read_at` is the time when
    /// the head of the space was read, by the clock of the storage.
    ///
    /// # Errors
    ///
    /// [`NotJudged`]. An empty list is one of these cases: it does not have the newest object.
    pub fn new(
        folders: &[&str],
        names: BTreeSet<String>,
        newest: &str,
        read_at: UnixTime,
    ) -> Result<InUse, NotJudged> {
        if !names.contains(newest) {
            return Err(NotJudged::WithoutTheNewest);
        }
        let folders: Vec<String> = folders.iter().map(|folder| (*folder).to_owned()).collect();
        let lies_there = |name: &String| folders.iter().any(|folder| name.starts_with(folder));
        if !names.iter().all(lies_there) {
            return Err(NotJudged::OtherFolder);
        }
        Ok(InUse {
            folders,
            names,
            read_at,
        })
    }
}

/// An object of the repository, as the storage lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Object {
    /// Its name in the repository.
    pub name: String,
    /// The hash of its bytes. An order to delete names it, because the same name can have other bytes later.
    pub hash: PackName,
    /// Since when it is there, by the clock of the storage.
    pub since: UnixTime,
    /// What the storage says about it.
    pub stands: Stands,
}

/// What the storage says about an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// The head needs it. It can go after an entry has freed it.
    Needed,
    /// An entry has freed it.
    Free,
    /// No entry has said anything about it. Its upload may be under way, or its entry has lost a race. A
    /// bucket and a folder cannot say more than this about any object.
    Unnamed,
}

/// The objects that are not in use any more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OldObjects {
    /// The next entry frees them. After that they are in `delete`.
    pub free: Vec<Object>,
    /// They may be deleted.
    pub delete: Vec<Object>,
}

/// Which of the listed objects are not in use any more.
///
/// What came later than the reading of the head stays: it can belong to an entry that the names do not know.
#[must_use]
pub fn old_objects(listed: impl IntoIterator<Item = Object>, in_use: &InUse) -> OldObjects {
    let mut old = OldObjects::default();
    for object in listed {
        let ours = in_use
            .folders
            .iter()
            .any(|folder| object.name.starts_with(folder));
        // `None`: it is younger than the reading.
        let age = in_use.read_at.elapsed_since(object.since);
        if !ours || in_use.names.contains(&object.name) {
            continue;
        }
        match (object.stands, age) {
            (Stands::Needed, Some(age)) if age.as_secs() > 0 => old.free.push(object),
            (Stands::Free, Some(age)) if age.as_secs() > 0 => old.delete.push(object),
            (Stands::Unnamed, Some(age)) if age >= GRACE => old.delete.push(object),
            (Stands::Needed | Stands::Free | Stands::Unnamed, Some(_) | None) => {}
        }
    }
    old
}
