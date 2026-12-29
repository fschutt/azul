//! What an entry says. Everything here is signed by the device that made it.

use core::fmt;
use std::collections::BTreeSet;

use azlin_regbase::SignerId;
use azlin_seams::{
    hash48, AccountId, ChainSeq, DeviceId, Epoch, Hash48, MemberId, RestoreEpoch, SpaceId, UnixTime,
};

use crate::names::{EntryNumber, EntryRef};

/// The most packs that one entry adds and replaces together. A compaction of more packs makes several entries.
pub const MOST_PACKS: usize = 1_024;

/// The most entries that one checkpoint lists. A checkpoint is due before so many have come since the last one.
pub const MOST_LISTED: usize = 1_024;

/// The hash domain of the sum of a sealed object.
const SEALED_DOMAIN: &str = "azlin-space-log-sealed-v1";

/// One entry of the log of a space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    /// The space whose head it moves.
    pub space: SpaceId,
    /// The number of the head that it makes.
    pub number: EntryNumber,
    /// What was the head before.
    pub before: Before,
    /// The files of the space from now on.
    pub root: FilesRoot,
    /// The packs of the repository that are new with this entry.
    pub added: Vec<Pack>,
    /// The packs that nobody needs any more after it, because a compaction wrote their objects again.
    pub replaced: Vec<Pack>,
    /// Who made it.
    pub author: Author,
    /// Where its author's right to write is looked up.
    pub position: Position,
    /// The key of the space with which it is sealed.
    pub key_epoch: Epoch,
    /// How often the storage had been set back to a copy when it was made; 0 is never.
    pub restore_epoch: RestoreEpoch,
    /// When it was made, by the clock of its author. Nothing is decided by it.
    pub made_at: UnixTime,
    /// What it is.
    pub kind: Kind,
}

/// The entry, or the two entries, that an entry follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Before {
    /// The space had no head.
    First,
    /// The head pointed to this entry.
    After(EntryRef),
    /// Two entries that were made at the same time, brought together. This happens only in a place where nobody decides who was first, for
    /// example in a folder that is kept the same on several computers. A server decides it, so there the device that was second makes its
    /// entry again on top of the other. The one with the lower number, or at equal numbers the lower hash, stands first.
    Merged(EntryRef, EntryRef),
}

impl Before {
    /// The entries before, none to two.
    pub fn entries(&self) -> impl Iterator<Item = &EntryRef> {
        let (a, b) = match self {
            Before::First => (None, None),
            Before::After(entry) => (Some(entry), None),
            Before::Merged(a, b) => (Some(a), Some(b)),
        };
        a.into_iter().chain(b)
    }

    /// The highest number before; 0 when there is none.
    pub(crate) fn highest(&self) -> u64 {
        self.entries()
            .map(|entry| entry.number().get())
            .max()
            .unwrap_or(0)
    }

    /// The two entries of a merge in the one order that they have in an entry.
    #[must_use]
    pub fn merged(a: EntryRef, b: EntryRef) -> Before {
        if a <= b {
            Before::Merged(a, b)
        } else {
            Before::Merged(b, a)
        }
    }
}

/// The files of a space at one moment: the id of the commit in the space's repository, 32 bytes of SHA-256 as git has it. The objects below
/// it lie in packs, and an entry names each pack with a SHA-384 sum, so no object is taken on its SHA-256 id alone.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FilesRoot([u8; 32]);

impl FilesRoot {
    /// The root with this commit id.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> FilesRoot {
        FilesRoot(bytes)
    }

    /// The bytes of the commit id.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for FilesRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for FilesRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FilesRoot({self})")
    }
}

/// The length and the sum of a sealed object, over the bytes as they lie in the storage. A server that gives other bytes is noticed before
/// anybody opens them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sealed {
    /// The number of bytes.
    pub len: u64,
    /// Their SHA-384 sum, [`Sealed::of`].
    pub sum: Hash48,
}

impl Sealed {
    /// The length and the sum of these sealed bytes.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Sealed {
        Sealed {
            len: bytes.len() as u64,
            sum: hash48(SEALED_DOMAIN, &[bytes]),
        }
    }
}

/// One pack of the repository: its name, 32 bytes of a keyed hash, and what its two objects are, `wal/<name>.pack` and `wal/<name>.idx`.
///
/// The index is named too. It says which object lies where, so a false one could hide a file as well as a false pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pack {
    /// The name.
    pub name: [u8; 32],
    /// The objects.
    pub data: Sealed,
    /// The index of the objects.
    pub index: Sealed,
}

/// Who made an entry: a person or an app, and the device with whose key it is signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Author {
    /// In which account the member is.
    pub home: Home,
    /// The member.
    pub member: MemberId,
    /// The device. A version of a file names the same id as its `author_device`.
    pub device: DeviceId,
    /// The name of the key that signs.
    pub signer: SignerId,
}

/// The account of an author. The ids of two accounts are independent, so a guest with the member id of somebody in the team is somebody
/// else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Home {
    /// The account that the space belongs to.
    Here,
    /// Another account: the author is a guest.
    Elsewhere {
        /// The guest's account.
        account: AccountId,
        /// The place in the team log of that account at which the guest's device is looked up.
        log: ChainSeq,
    },
}

/// How far an author had read the two signed lists that say who may write: the member list of the space and the log of the team. Along the
/// log of a space neither number ever falls. A guest who cannot read the log of the team takes its number from the entry before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Position {
    /// The place in the member list of the space ("space chain").
    pub space_chain: ChainSeq,
    /// The place in the team log of the account that the space belongs to.
    pub team_log: ChainSeq,
}

impl Position {
    /// Whether this one has read at least as far as `other` in both lists.
    #[must_use]
    pub fn reaches(&self, other: &Position) -> bool {
        self.space_chain >= other.space_chain && self.team_log >= other.team_log
    }

    /// The later place in each of the two lists.
    #[must_use]
    pub fn later_of(self, other: Position) -> Position {
        Position {
            space_chain: self.space_chain.max(other.space_chain),
            team_log: self.team_log.max(other.team_log),
        }
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} of the member list and {} of the team log",
            self.space_chain, self.team_log
        )
    }
}

/// What an entry is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Files were changed, added or taken away.
    Change(Versions),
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
        /// That is the first entry of the space when the checkpoint is made in time, with at most [`MOST_LISTED`] entries before it. When
        /// it comes later, the entries before `start` stand in no list, and a prune keeps them ([`crate::Origins::in_use`]).
        start: EntryRef,
        /// The hashes of all entries after `start` and before this one.
        listed: Vec<Hash48>,
        /// The sealed table that says which entry brought each version of a file.
        origins: Sealed,
    },
}

/// The versions of files that a change brought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Versions {
    /// None: files were only taken away or given another name, or an owner set the space back to an earlier state.
    None,
    /// The sealed list of them ([`crate::VersionList`]).
    Listed(Sealed),
}

/// Why a body is no entry. The maker of an entry gets it before anything is signed. A reader treats such an entry as one that it cannot
/// read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Flaw {
    /// The number is not above that of the entry before it.
    #[error("its number is not above the number of the entry before it")]
    NotAbove,
    /// The two entries of a merge are one and the same, or stand in the other order.
    #[error("the two entries that it brings together are the same or in the wrong order")]
    MergeOrder,
    /// It adds and replaces more than [`MOST_PACKS`].
    #[error("it names more than {} packs", MOST_PACKS)]
    Packs,
    /// It names a pack twice.
    #[error("it names a pack twice")]
    PackTwice,
    /// Its list is longer than [`MOST_LISTED`].
    #[error("it lists more than {} entries", MOST_LISTED)]
    Listed,
    /// The list of a checkpoint names an entry twice, or its own start.
    #[error("it lists an entry twice")]
    ListedTwice,
    /// The entry before a checkpoint is neither its start nor in its list, or the start does not lie before it.
    #[error("its list does not reach the entry before it")]
    ListedNotBefore,
    /// A compaction or a checkpoint without an entry before it.
    #[error("there is nothing before it that it could sum up")]
    NothingBefore,
}

impl Body {
    /// Whether it holds together by itself. Who made it and whether its numbers fit the log is asked in [`crate::check()`] and
    /// [`crate::walk`].
    ///
    /// # Errors
    ///
    /// The first [`Flaw`].
    pub fn sound(&self) -> Result<(), Flaw> {
        if self.number.get() <= self.before.highest() {
            return Err(Flaw::NotAbove);
        }
        if let Before::Merged(a, b) = &self.before {
            if a >= b || a.hash() == b.hash() {
                return Err(Flaw::MergeOrder);
            }
        }
        self.sound_packs()?;
        match &self.kind {
            Kind::Change(_) => Ok(()),
            Kind::Compaction { .. } => match self.before {
                Before::First => Err(Flaw::NothingBefore),
                Before::After(_) | Before::Merged(..) => Ok(()),
            },
            Kind::Checkpoint { start, listed, .. } => self.sound_list(start, listed),
        }
    }

    fn sound_packs(&self) -> Result<(), Flaw> {
        if self.added.len().saturating_add(self.replaced.len()) > MOST_PACKS {
            return Err(Flaw::Packs);
        }
        let mut names = BTreeSet::new();
        let all = self.added.iter().chain(&self.replaced);
        if !all.into_iter().all(|pack| names.insert(pack.name)) {
            return Err(Flaw::PackTwice);
        }
        Ok(())
    }

    fn sound_list(&self, start: &EntryRef, listed: &[Hash48]) -> Result<(), Flaw> {
        if listed.len() > MOST_LISTED {
            return Err(Flaw::Listed);
        }
        let mut hashes = BTreeSet::from([start.hash()]);
        if !listed.iter().all(|hash| hashes.insert(*hash)) {
            return Err(Flaw::ListedTwice);
        }
        if let Before::First = self.before {
            return Err(Flaw::NothingBefore);
        }
        let reached = self
            .before
            .entries()
            .all(|entry| hashes.contains(&entry.hash()));
        if start.number() >= self.number || !reached {
            return Err(Flaw::ListedNotBefore);
        }
        Ok(())
    }

    /// The entry says that it follows, and leaves out numbers in between. That happens once after each restore: the numbers go on above
    /// the highest one that the storage ever gave out.
    pub(crate) fn leaves_a_gap(&self) -> bool {
        self.before.highest().checked_add(1) != Some(self.number.get())
    }
}
