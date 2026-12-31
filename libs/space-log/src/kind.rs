//! What an entry of the files is, and what it takes away.
//!
//! An example. The disk with the folder is unplugged. A program with a fault sees an empty folder and signs a state without files. The entry
//! is real, Anna's device signed it, and every other device would delete. So an entry says openly how many files it takes away and out of
//! how many ([`Losses`]), and its sealed list has a row for each file that it touches ([`Row`]). A device computes the difference of the two
//! states itself. When the rows do not name it, the entry is not taken, and when it is more than a person does without thinking, somebody is
//! asked.

use azlin_regbase::PasskeyProof;
use azlin_seams::{hash48, Hash48};

use crate::body::Sealed;
use crate::names::EntryRef;
use crate::versions::VersionId;

/// The hash domain of a path.
const PATH_DOMAIN: &str = "azlin-space-path-v1";

/// What an entry is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Files were changed, added, taken away or given another name.
    Change {
        /// The sealed list with a row for each of them ([`crate::RowList`]). It is always there: an empty list is an entry that changes no
        /// file.
        rows: Sealed,
        /// What it takes away.
        losses: Losses,
    },
    /// The same files in fewer packs.
    Compaction {
        /// The sealed table that says which entry brought each version of a file ([`crate::Origins::write_table`]).
        origins: Sealed,
    },
    /// A resting place for devices that were away. It names all entries since `start`, so such a device reads one checkpoint instead of
    /// each of them.
    Checkpoint {
        /// The checkpoint before this one. For the first checkpoint of a space it is the entry at which its list begins.
        ///
        /// That is the first entry of the space when the checkpoint is made in time, with at most [`crate::body::MOST_LISTED`] entries
        /// before it. When it comes later, the entries before `start` stand in no list, and a prune keeps them
        /// ([`crate::Origins::in_use`]).
        start: EntryRef,
        /// The hashes of all entries after `start` and before this one.
        listed: Vec<Hash48>,
        /// The sealed table that says which entry brought each version of a file.
        origins: Sealed,
    },
    /// The files are again what they were at an earlier entry.
    SetBack {
        /// That entry. The root of this entry is its root.
        to: EntryRef,
        /// What it takes away.
        losses: Losses,
    },
    /// Somebody says yes to an entry that takes away so much that every device asked first. The files stay what they are.
    Yes {
        /// The entry that may take them away.
        to: EntryRef,
        /// The proof that a person was there. It may be missing when another device says yes than the one that made the change.
        passkey: Option<PasskeyProof>,
    },
}

/// How many files an entry takes away. It stands in the open part of the entry, so a device that cannot open the list yet knows it too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Losses {
    /// How many files are not there any more. One with a new name is not among them.
    pub taken: u64,
    /// How many there were before.
    pub of: u64,
    /// The yes of the person who made the change, over the number of the entry, the state before it and `taken`. The device asks for it
    /// before it makes an entry above the limit.
    pub confirmed: Option<PasskeyProof>,
}

impl Losses {
    /// None of so many files.
    #[must_use]
    pub const fn none(of: u64) -> Losses {
        Losses {
            taken: 0,
            of,
            confirmed: None,
        }
    }
}

/// One file that a change touched. Its versions are named by their hashes. The row does not say the path: whoever reads it has the state
/// before the entry and the state after it, and finds the row in the difference of the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Row {
    /// There was no file with this path.
    New {
        /// The version that is there now.
        now: VersionId,
    },
    /// Another version took the place of the one that was there.
    Changed {
        /// The version before. A device that has another one here keeps both.
        was: VersionId,
        /// The version that is there now.
        now: VersionId,
    },
    /// The file was taken away.
    Gone {
        /// The version that was there.
        was: VersionId,
    },
    /// The same version has another path.
    Moved {
        /// The path before.
        from: PathHash,
        /// The version.
        version: VersionId,
    },
}

/// The hash of the path of a file in the space: the names from the top down. A device looks it up in the state before the entry, where the
/// names are. So the row has one length for every path, and a name that no disk may have does not come in through it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PathHash(Hash48);

impl PathHash {
    /// The hash of a path. `names` are the names of its folders from the top down, and the name of the file last.
    #[must_use]
    pub fn of(names: &[&str]) -> PathHash {
        let names: Vec<&[u8]> = names.iter().map(|name| name.as_bytes()).collect();
        PathHash(hash48(PATH_DOMAIN, &names))
    }

    /// The path with this hash.
    #[must_use]
    pub const fn from_hash(hash: Hash48) -> PathHash {
        PathHash(hash)
    }

    /// The hash.
    #[must_use]
    pub const fn hash(&self) -> &Hash48 {
        &self.0
    }
}

impl Row {
    /// The version that the entry brought to a path where another one was, or none. A file with another name brings none.
    #[must_use]
    pub const fn brought(&self) -> Option<&VersionId> {
        match self {
            Row::New { now } | Row::Changed { now, .. } => Some(now),
            Row::Gone { .. } | Row::Moved { .. } => None,
        }
    }
}
