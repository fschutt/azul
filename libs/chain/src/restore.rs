//! What a device does after the storage was set back to a copy (planning/architecture.md section 2.17
//! "What a restore re-anchors", section 5.13 "A head never goes backwards ... The only way back is a
//! restore", section 6.10 S15 and V3, and section 12 E4).
//!
//! An example. The server burnt down on Friday, and the newest copy is of Thursday. The team log stood
//! at 10 and stands at 6 now. A device that has seen 10 refuses everything below it, and rightly so:
//! a server that shows an old state usually hides something. So the restore is announced, with a
//! signature that no server can make.
//!
//! **Who signs it.** The metadata group writes the record, and the operator signs it with the map key.
//! A signature of the group alone is worth nothing here: whoever holds the servers has that key too,
//! and could then take back whatever he likes. [`StrictTrust`] is the only trust of this crate.
//!
//! **What is signed.** The number of the restore, the time, what was set back ([`RestoreOf`]), how many rows there
//! are, and the root of a Merkle tree over the rows ([`RestoreRecord::signed_bytes`]). There are two kinds of rows
//! ([`RestoreRow`]):
//! - the head of a chain: how far the team log of an account, or the member list of a space, goes;
//! - the last entry of the log of a space: which state its files have.
//!
//! **What a device gets.** The record, and only the rows that it may see, each with the proof that it
//! stands in the tree ([`ShownRow`]). So a guest of one space does not learn which other spaces there
//! are. How many rows there are in all is to be seen.
//!
//! **A row that is missing** means: this restore does not cover that chain or that log. The device goes
//! on refusing what is older than its own. A server that keeps a row back gains nothing by it. The row
//! can come later, and [`VerifiedRestore::apply`] takes it then.
//!
//! What happens to the pins of the device is [`reanchor`]:
//!
//! - the pins of the shown chains are SET to the positions of the rows (the only way a pin goes back);
//! - the FLOOR of the pin rises to the number of the restore, so heads and entries that were signed
//!   before the restore cannot move a chain forward again. A position does not say to which of the two
//!   histories it belongs, the number of the restore does;
//! - a chain whose pinned signed head is of this restore or a later one is KEPT
//!   ([`Reanchored::kept`]): the device follows the new history there already, and a record that comes
//!   late must not take it back. The number of the restore decides, never the time: times are whole
//!   seconds, and the group can sign a head in the very second of the record;
//! - the device learns what it holds beyond the survivors and has to send again
//!   ([`Reanchored::resend`]);
//! - a chain without a row is never touched.
//!
//! **One space alone.** The operator can set back the files of one space and nothing else. The signed record
//! says so ([`RestoreOf::Space`]), it has one row, the log of that space, and no chain went back. For every other
//! list it is as if there were no such restore. Example: the space of another customer is set back, with the number
//! 300. Somebody who has the key of the metadata group writes 300 into a head of Anna's team log and shows her laptop
//! the true record. If the laptop believed the number, it would refuse every honest head after it, because they come
//! from an earlier restore.
//!
//! Such a record leaves the pins and
//! their floor as they are ([`VerifiedRestore::apply`]). Example: restore 1 set the whole server back,
//! and restore 2 one space. If restore 2 raised the floor, the device would refuse every head of a chain
//! that the group signed between the two, though all of them are still true. The log of the space has its
//! own check (`azlin-space-log`), with [`VerifiedRestore::log`].
//!
//! **More than one restore.** Each row names the restore in whose history its entry stands
//! ([`RestoreRow::before`]). With these numbers a device that was away for a while finds out what is left
//! of its own state: that is [`crate::Restores`].
//!
//! [`VerifiedRestore`] is the witness of all this. It has private fields and no `Clone`, `Default` or
//! `From`, so [`verify_record`] is the only way to one (and [`reanchor`], which calls it).
//!
//! ```compile_fail,E0451
//! // A verified restore cannot be built by hand.
//! use azlin_chain::{RestoreRecord, VerifiedRestore};
//! fn forge(record: RestoreRecord) -> VerifiedRestore {
//!     VerifiedRestore { record, rows: std::collections::BTreeMap::new() }
//! }
//! ```
//!
//! ```compile_fail,E0277
//! // And it cannot be copied: one verification, one witness.
//! fn needs_clone<T: Clone>() {}
//! needs_clone::<azlin_chain::VerifiedRestore>();
//! ```

use core::cmp::Ordering;
use core::fmt;
use core::num::NonZeroU64;
use std::collections::BTreeMap;

use azlin_merkle::{
    verify_inclusion, Hash, InclusionProof, LeafIndex, MemStore, Tree, TreeAlg, TreeError, TreeSize,
};
use azlin_regbase::Place;
use azlin_seams::{mutant, ChainSeq, Domain, Hash48, RestoreEpoch, SpaceId, Stamp, VerifyError};

use crate::entry::{Alarm, ChainId, ChainKind, Head};
use crate::link::RefusalClass;
use crate::pin::{HeadPin, MAX_PINNED_CHAINS};
use crate::restores::{Common, Restores};

/// What is signed in front of [`RestoreRecord::signed_bytes`], so that no other signature of the map
/// key can be taken for one under a restore.
///
/// Implements planning/architecture.md section 2.5 (each signed structure has its own domain string)
/// and section 2.17.
///
/// Caller: whoever signs a restore or checks one, through `RestoreSigVerifier`.
pub const RESTORE_RECORD_V2: Domain = Domain::new("azlin-restore-record-v2");

/// The most rows that a device is shown for one restore: for every chain that it follows, the chain
/// and the log of its space.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `verify_record`.
pub const MAX_SHOWN_ROWS: usize = 2 * MAX_PINNED_CHAINS;

/// How far the log of a space goes after a restore.
///
/// Implements planning/architecture.md section 2.17 (the space heads that survived).
///
/// Caller: `RestoreRow`, `VerifiedRestore::log`; the check of a head in libs/space-log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogEnd {
    /// The space was there and had no entry yet.
    Empty,
    /// This is its last entry.
    Entry {
        /// The number that stands in the entry.
        number: NonZeroU64,
        /// The hash of the opened entry.
        hash: Hash48,
    },
}

impl LogEnd {
    /// The number of the last entry; 0 when there is none.
    pub fn number(self) -> u64 {
        match self {
            LogEnd::Empty => 0,
            LogEnd::Entry { number, .. } => number.get(),
        }
    }
}

/// What a row is about.
///
/// Implements planning/architecture.md section 2.17 (what a restore re-anchors).
///
/// Caller: `RestoreRows::show`, `RestoreRefusal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowName {
    /// The team log of an account, or the member list of a space.
    Chain(ChainId),
    /// The log of a space.
    Log(SpaceId),
}

impl fmt::Display for RowName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RowName::Chain(chain) => write!(f, "the chain {chain}"),
            RowName::Log(space) => write!(f, "the log of the space {space}"),
        }
    }
}

/// One row of a restore: what survived of a chain, or of the log of a space.
///
/// `before` is the number of the restore in whose history the last entry stands, 0 when there was none. It
/// is the number that the head had in the copy, and so not always the last restore. An example: restore 1
/// goes back to entry 90. Then somebody finds a better copy, which was made before restore 1 and ends with
/// entry 95. Restore 2 brings that one, and its row says 0 and not 1.
///
/// Implements planning/architecture.md section 2.17 (what a restore re-anchors).
///
/// Caller: `ShownRow`, `RestoreRows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RestoreRow {
    /// The head of a chain.
    Chain {
        /// The head.
        head: Head,
        /// The restore in whose history it stands.
        before: RestoreEpoch,
    },
    /// The last entry of the log of a space.
    Log {
        /// The space.
        space: SpaceId,
        /// Its last entry.
        end: LogEnd,
        /// The restore in whose history that entry stands.
        before: RestoreEpoch,
    },
}

impl RestoreRow {
    /// How long a row is in the tree: what it is, its id, a number, a hash and the number of a restore.
    pub const LEN: usize = 1 + 16 + 8 + 48 + 8;

    /// What the row is about. No two rows of a restore have the same name.
    pub fn name(&self) -> RowName {
        match *self {
            RestoreRow::Chain { head, .. } => RowName::Chain(head.chain),
            RestoreRow::Log { space, .. } => RowName::Log(space),
        }
    }

    /// The restore in whose history that entry stands; 0 when there was none.
    pub fn before(&self) -> RestoreEpoch {
        match *self {
            RestoreRow::Chain { before, .. } | RestoreRow::Log { before, .. } => before,
        }
    }

    /// The row as it stands in the tree: 1 for a team log, 2 for a member list, 3 for the log of a
    /// space; the id of the account or the space; the number, big-endian; the hash; the restore in
    /// whose history the entry stands, 8 bytes big-endian. The log of a space without an entry has the
    /// number 0 and a hash of zeros.
    pub fn to_bytes(&self) -> [u8; Self::LEN] {
        let (kind, id, number, hash) = match self {
            RestoreRow::Chain { head, .. } => {
                let kind = match head.chain.kind {
                    ChainKind::TeamLog => 1,
                    ChainKind::Space => 2,
                };
                (kind, &head.chain.id, head.seq.get(), head.hash)
            }
            RestoreRow::Log { space, end, .. } => match end {
                LogEnd::Empty => (3, space.as_bytes(), 0, Hash48::ZERO),
                LogEnd::Entry { number, hash } => (3, space.as_bytes(), number.get(), *hash),
            },
        };
        let mut out = [0; Self::LEN];
        let number = number.to_be_bytes();
        let before = self.before().get().to_be_bytes();
        let parts: [&[u8]; 5] = [&[kind], id, &number, hash.as_bytes(), &before];
        for (to, from) in out.iter_mut().zip(parts.into_iter().flatten()) {
            *to = *from;
        }
        out
    }
}

/// A row as a device gets it: with its place in the tree and the hashes beside its way to the root.
///
/// Implements planning/architecture.md section 2.17 and section 12 E4.
///
/// Caller: `RestoreNotice`; made by `RestoreRows::show`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownRow {
    /// The row.
    pub row: RestoreRow,
    /// The place of the row in the tree.
    pub index: LeafIndex,
    /// The hashes beside the way from the row to the root, beginning at the row.
    pub path: Vec<Hash>,
}

/// Which key signed a restore.
///
/// Implements planning/architecture.md section 12 E4 (only the map key counts) and section 2.17.
///
/// Caller: `RestoreSig`, `StrictTrust`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RestoreSigner {
    /// The key of the metadata group. Every restore that only this key signed is refused.
    Group,
    /// The map key: the operator's Touch ID, as for `azctl meta recover` (planning/architecture.md
    /// section 2.4).
    MapKey,
}

/// One signature of a restore record.
///
/// Implements planning/architecture.md section 2.17 and section 12 E4.
///
/// Caller: `RestoreRecord`, `RestoreSigVerifier`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreSig {
    /// Which key claims to have signed.
    pub by: RestoreSigner,
    /// The name of that key: SHA-384 over the public key. For the map key it is the name that the map
    /// itself has for it.
    pub key: Hash48,
    /// The signature: the set of the two signatures of suite 3 as bytes, as `SigSet::to_bytes` of
    /// libs/crypto writes them. The suite stands in these bytes, so it is said in no other place.
    pub sig: Vec<u8>,
}

/// What a restore set back.
///
/// Implements planning/architecture.md section 2.17 (what a restore re-anchors).
///
/// Caller: `RestoreRecord`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RestoreOf {
    /// The whole storage, to a copy. A list without a row is younger than the copy.
    Storage,
    /// The files of this space, to an earlier entry of their log. Nothing else.
    Space {
        /// The space.
        space: SpaceId,
    },
}

impl RestoreOf {
    /// Whether such a restore can have set back this chain or this log.
    pub fn is_about(&self, list: &RowName) -> bool {
        match self {
            RestoreOf::Storage => true,
            RestoreOf::Space { space } => *list == RowName::Log(*space),
        }
    }

    /// 1 for the storage; 2 and the 16 bytes of its id for a space.
    fn to_bytes(self) -> Vec<u8> {
        match self {
            RestoreOf::Storage => vec![1],
            RestoreOf::Space { space } => [&[2u8][..], &space.as_bytes()[..]].concat(),
        }
    }
}

/// The signed record of a restore. The rows themselves are not in it, only the root of the tree over
/// them.
///
/// `epoch` is the number of the restore: the time in seconds since 1970, and at least one above the highest
/// number that the storage or the copy knows. A copy may not know the last restores, and whoever brings the
/// same copy back twice must not give one number to two records. So there are gaps between the numbers, and
/// the row of a chain says which restore came before ([`RestoreRow::before`]). A head belongs to the history
/// after the restore by this number, not by its time.
///
/// Implements planning/architecture.md section 2.17 (the positions that survived) and section 6.10 V3
/// (a restore is announced).
///
/// Caller: `RestoreNotice`, `RestoreTrust`, `RestoreSigVerifier`; made by `RestoreRows::record`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreRecord {
    /// The number of the restore.
    pub epoch: RestoreEpoch,
    /// The leader's time of the record.
    pub at: Stamp,
    /// What was set back.
    pub of: RestoreOf,
    /// How many rows there are in all.
    pub rows: TreeSize,
    /// The root of the tree over all rows.
    pub root: Hash,
    /// The signatures.
    pub signatures: Vec<RestoreSig>,
}

impl RestoreRecord {
    /// What is signed, after [`RESTORE_RECORD_V2`]: the number of the restore and the time in seconds, each as 8
    /// bytes big-endian; what was set back, 1 for the storage or 2 and the 16 bytes of the space; the number of rows
    /// as 8 bytes big-endian; the id of the tree's algorithm and the root.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.epoch.get().to_be_bytes());
        out.extend_from_slice(&self.at.as_secs().to_be_bytes());
        out.extend_from_slice(&self.of.to_bytes());
        out.extend_from_slice(&self.rows.0.to_be_bytes());
        out.push(self.root.alg().id());
        out.extend_from_slice(self.root.as_bytes());
        out
    }

    /// Whether two records say the same, whoever signed them.
    fn says_the_same(&self, other: &RestoreRecord) -> bool {
        self.signed_bytes() == other.signed_bytes()
    }
}

/// What a device gets of a restore: the signed record, and the rows that it may see. Nothing in it is
/// checked yet, that is [`verify_record`].
///
/// Implements planning/architecture.md section 2.17 and section 5.13.
///
/// Caller: `verify_record`, `reanchor`, `rollback_alarm`; the answer to `object_get` for a restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreNotice {
    /// The record.
    pub record: RestoreRecord,
    /// The rows, in the order of the tree.
    pub rows: Vec<ShownRow>,
}

impl RestoreNotice {
    /// The number of the restore, as the sender says it.
    pub fn epoch(&self) -> RestoreEpoch {
        self.record.epoch
    }

    /// The chain heads among the rows, as the sender says them. Only those of a [`VerifiedRestore`]
    /// are proved.
    pub fn heads(&self) -> impl Iterator<Item = &Head> {
        self.rows.iter().filter_map(|shown| match &shown.row {
            RestoreRow::Chain { head, .. } => Some(head),
            RestoreRow::Log { .. } => None,
        })
    }
}

/// Why no tree can be made over some rows.
///
/// Implements planning/architecture.md section 2.17.
///
/// Caller: `RestoreRows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RowsError {
    /// Two rows for one chain, or for one log. Nobody could say which of them counts.
    #[error("there are two rows for {0}")]
    Twice(RowName),
    /// A row says that its entry stands in the history of this restore or of a later one.
    #[error("the row for {0} stands in the history of a restore that is not before this one")]
    NotBefore(RowName),
    /// The tree cannot be made, for example because there are too many rows.
    #[error("no tree over the rows: {0}")]
    Tree(TreeError),
}

impl From<TreeError> for RowsError {
    fn from(why: TreeError) -> RowsError {
        RowsError::Tree(why)
    }
}

/// All rows of a restore and the tree over them. The metadata group makes it, has the
/// [`RestoreRecord`] of it signed, and shows every device its rows. Tests make their restores with it
/// too.
///
/// Implements planning/architecture.md section 2.17 (what a restore re-anchors).
///
/// Caller: the restore from the off-site copy; the tests of this crate, of libs/sync-node, libs/sim
/// and libs/space-log.
pub struct RestoreRows {
    of: RestoreOf,
    rows: Vec<RestoreRow>,
    tree: Tree<MemStore>,
}

impl RestoreRows {
    /// The rows of a restore of the whole storage, in whatever order they come.
    ///
    /// # Errors
    ///
    /// Two rows have the same name, or there are more rows than a tree can have.
    pub fn new(rows: impl IntoIterator<Item = RestoreRow>) -> Result<RestoreRows, RowsError> {
        RestoreRows::of(RestoreOf::Storage, rows)
    }

    /// The one row of a restore of the files of `space`: the log ends with `end` now, an entry from the history that
    /// began with the restore `before`.
    ///
    /// # Errors
    ///
    /// The tree cannot be made.
    pub fn of_space(
        space: SpaceId,
        end: LogEnd,
        before: RestoreEpoch,
    ) -> Result<RestoreRows, RowsError> {
        RestoreRows::of(
            RestoreOf::Space { space },
            [RestoreRow::Log { space, end, before }],
        )
    }

    fn of(
        of: RestoreOf,
        rows: impl IntoIterator<Item = RestoreRow>,
    ) -> Result<RestoreRows, RowsError> {
        let mut rows: Vec<RestoreRow> = rows.into_iter().collect();
        rows.sort_unstable_by_key(RestoreRow::name);
        let mut tree = Tree::with_alg(TreeAlg::NEW_LOGS, MemStore::new())?;
        let mut before = None;
        for row in &rows {
            if before == Some(row.name()) {
                return Err(RowsError::Twice(row.name()));
            }
            before = Some(row.name());
            tree.append(&row.to_bytes())?;
        }
        Ok(RestoreRows { of, rows, tree })
    }

    /// The record of a restore with these rows, without a signature yet.
    ///
    /// # Errors
    ///
    /// A row does not stand in the history of an earlier restore, or the tree cannot be read.
    pub fn record(&self, epoch: RestoreEpoch, at: Stamp) -> Result<RestoreRecord, RowsError> {
        if let Some(row) = self.rows.iter().find(|row| row.before() >= epoch) {
            return Err(RowsError::NotBefore(row.name()));
        }
        Ok(RestoreRecord {
            epoch,
            at,
            of: self.of,
            rows: self.tree.size(),
            root: self.tree.root()?,
            signatures: Vec::new(),
        })
    }

    /// The rows that somebody may see, each with its proof, in the order of the tree.
    ///
    /// # Errors
    ///
    /// The tree cannot be read.
    pub fn show(&self, may_see: impl Fn(&RowName) -> bool) -> Result<Vec<ShownRow>, RowsError> {
        let mut shown = Vec::new();
        for (index, row) in (0..).map(LeafIndex).zip(&self.rows) {
            if may_see(&row.name()) {
                shown.push(ShownRow {
                    row: *row,
                    index,
                    path: self.tree.inclusion_proof(index, self.tree.size())?.path,
                });
            }
        }
        Ok(shown)
    }
}

/// Why a restore is not followed.
///
/// Implements planning/architecture.md section 12 E4 (an announcement signed by the group alone, a
/// replayed old one, one older than a device's newest head are refused) and section 6.10 S15.
///
/// Caller: `verify_record`, `reanchor`, the `RestoreTrust` implementations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum RestoreRefusal {
    /// The record carries no signature at all.
    #[error("the restore record carries no signature")]
    Unsigned,
    /// The record has signatures, but none by the map key.
    #[error("the restore record is not signed by the map key")]
    MapKeySignatureMissing,
    /// The signature of the map key does not verify (or cannot be checked).
    #[error("a signature of the restore record does not verify: {0}")]
    BadSignature(VerifyError),
    /// The number of the restore is not above the one the device has accepted: an old record, or one
    /// that the device has followed already.
    #[error("the restore epoch {record} is not above the accepted epoch {pinned}")]
    Replayed {
        /// The number of the record.
        record: RestoreEpoch,
        /// The number the device has accepted.
        pinned: RestoreEpoch,
    },
    /// The device follows a restore with this number already, and that one had other rows or another
    /// time. The map key has signed two different ones.
    #[error("there are two different signed restores with the number {0}")]
    AnotherOne(RestoreEpoch),
    /// The tree is made with a hash that is too weak.
    #[error("the rows of the restore are not protected by a strong hash")]
    WeakTree,
    /// This row does not stand in the signed tree: it was changed, is of another restore, or its proof
    /// is wrong.
    #[error("the signed restore record does not hold the row shown for {0}")]
    NotInTheRecord(RowName),
    /// This row does not come after the one before it. In particular no name is there twice.
    #[error("the rows of the restore are not in order at {0}")]
    NotInOrder(RowName),
    /// This row says that its entry stands in the history of this restore or of a later one. Whoever
    /// followed such numbers from record to record would go round in a circle.
    #[error("the row for {0} stands in the history of a restore that is not before this one")]
    NotBefore(RowName),
    /// This row is about a list that the restore did not touch: the operator has set back one space, and the row is
    /// about something else.
    #[error("the restore set back one space, and has a row for {0}")]
    NotAbout(RowName),
    /// The signed tree has two rows with this name, and they say two things. The operator's program made a wrong
    /// tree. Nobody can say which of the two rows holds.
    #[error("the restore has two different rows for {0}")]
    TwoRows(RowName),
    /// Two signed restores do not fit together: a copy that was made in the history of `earlier` ends
    /// before the entry with which that history began.
    #[error("{list} ends earlier in the restore {later} than in the restore {earlier}, from whose history its copy is")]
    EndsBelow {
        /// The chain or the log.
        list: RowName,
        /// The restore whose row names the other one.
        later: RestoreEpoch,
        /// The restore that is named.
        earlier: RestoreEpoch,
    },
    /// More rows than a device is shown, or more chains than it follows.
    #[error("the restore record lists more chains than a device follows")]
    TooManyRows,
}

impl RestoreRefusal {
    /// What to do about the refusal. A record without the right signature, an older one, a second one
    /// with the same number and a row that the record does not hold are attempts to move the device
    /// back: an `Alarm`. The same record again, one without a proper form, and one whose rows the operator
    /// got wrong are `Refuse`.
    pub fn class(&self) -> RefusalClass {
        match *self {
            RestoreRefusal::Unsigned
            | RestoreRefusal::MapKeySignatureMissing
            | RestoreRefusal::BadSignature(_)
            | RestoreRefusal::AnotherOne(_)
            | RestoreRefusal::NotInTheRecord(_) => RefusalClass::Alarm,
            RestoreRefusal::Replayed { record, pinned } if record < pinned => RefusalClass::Alarm,
            RestoreRefusal::Replayed { .. }
            | RestoreRefusal::WeakTree
            | RestoreRefusal::NotInOrder(_)
            | RestoreRefusal::NotBefore(_)
            | RestoreRefusal::NotAbout(_)
            | RestoreRefusal::TwoRows(_)
            | RestoreRefusal::EndsBelow { .. }
            | RestoreRefusal::TooManyRows => RefusalClass::Refuse,
        }
    }
}

/// The first shown chain whose position is older than what `pin` holds: the way back that a refused
/// notice would have taken, as an alarm. `None` when it moves no pinned chain back.
///
/// Implements planning/architecture.md section 5.13 (a head never goes backwards) and section 6.10
/// S15.
///
/// Caller: the device's restore handler, when `reanchor` refuses with the class `Alarm`.
pub fn rollback_alarm(pin: &HeadPin, notice: &RestoreNotice) -> Option<Alarm> {
    notice.heads().find_map(|head| {
        let pinned = pin.seq(&head.chain)?;
        (head.seq < pinned).then_some(Alarm::Rollback {
            chain: head.chain,
            pinned,
            offered: head.seq,
        })
    })
}

/// Checks one signature of a restore record: it knows the keys, puts [`RESTORE_RECORD_V2`] in front of
/// [`RestoreRecord::signed_bytes`], and verifies `sig`.
///
/// Implements planning/architecture.md section 2.17 and section 12 E4.
///
/// Seam: the client's restore handler, with the map keys that it knows; the tests use a verifier over
/// `FakeScheme`.
pub trait RestoreSigVerifier {
    /// `Ok(())` when `sig` is a valid signature of `rec` by the key it names, in the role it
    /// claims.
    fn verify_signature(&self, rec: &RestoreRecord, sig: &RestoreSig) -> Result<(), VerifyError>;
}

/// Which signatures make a restore record one a device follows.
///
/// Implements planning/architecture.md section 12 E4 and section 2.17.
///
/// Caller: `verify_record`, `reanchor`; implemented by `StrictTrust`. libs/sim has a second one with a
/// fault in it, to see that its tests notice.
pub trait RestoreTrust {
    /// `Ok(())` when the record's signatures are enough; otherwise why not.
    fn check(&self, rec: &RestoreRecord) -> Result<(), RestoreRefusal>;
}

/// A record is followed only when a signature by the MAP KEY verifies (planning/architecture.md section
/// 12 E4: "devices accept going back only through a restore signed by the map key"). A signature by the
/// group alone is `MapKeySignatureMissing`.
///
/// Implements planning/architecture.md section 12 E4.
///
/// Caller: the client's restore handler.
#[derive(Clone, Copy)]
pub struct StrictTrust<'a> {
    verifier: &'a dyn RestoreSigVerifier,
}

impl<'a> StrictTrust<'a> {
    /// The strict trust over a signature verifier.
    pub fn new(verifier: &'a dyn RestoreSigVerifier) -> StrictTrust<'a> {
        StrictTrust { verifier }
    }
}

impl RestoreTrust for StrictTrust<'_> {
    fn check(&self, rec: &RestoreRecord) -> Result<(), RestoreRefusal> {
        if rec.signatures.is_empty() {
            return Err(RestoreRefusal::Unsigned);
        }
        let mut failure = None;
        for sig in &rec.signatures {
            if sig.by != RestoreSigner::MapKey && !mutant!("chain_restore_group_alone_accepted") {
                continue;
            }
            match self.verifier.verify_signature(rec, sig) {
                Ok(()) => return Ok(()),
                Err(error) => failure = Some(error),
            }
        }
        match failure {
            Some(error) => Err(RestoreRefusal::BadSignature(error)),
            None => Err(RestoreRefusal::MapKeySignatureMissing),
        }
    }
}

/// A restore that counts: a `RestoreTrust` accepted the signatures of its record, and every row was
/// proved to stand in the tree of that record. The only maker is `verify_record`.
///
/// Implements planning/architecture.md section 2.17 and section 6.10 V3 (an older head that nobody
/// announced is still refused).
///
/// Caller: the head guard of libs/sync-node (`judge`, `baseline`), the check of a head in
/// libs/space-log, `TeamState::raise_floor`, `reanchor`.
#[derive(Debug)]
pub struct VerifiedRestore {
    record: RestoreRecord,
    rows: BTreeMap<RowName, RestoreRow>,
}

impl VerifiedRestore {
    /// The number of the restore.
    pub fn epoch(&self) -> RestoreEpoch {
        self.record.epoch
    }

    /// The leader's time of the record.
    pub fn at(&self) -> Stamp {
        self.record.at
    }

    /// What was set back.
    pub fn of(&self) -> RestoreOf {
        self.record.of
    }

    /// The row of a chain or of a log; `None` when it was not shown.
    pub fn row(&self, list: &RowName) -> Option<&RestoreRow> {
        self.rows.get(list)
    }

    /// All rows that were shown, in the order of their names.
    pub fn rows(&self) -> impl Iterator<Item = &RestoreRow> {
        self.rows.values()
    }

    /// The chain heads that survived, as far as they were shown, in the order of the chains.
    pub fn positions(&self) -> impl Iterator<Item = &Head> {
        self.rows.values().filter_map(|row| match row {
            RestoreRow::Chain { head, .. } => Some(head),
            RestoreRow::Log { .. } => None,
        })
    }

    /// The surviving position of `chain`; `None` when no row was shown for it.
    pub fn position(&self, chain: &ChainId) -> Option<&Head> {
        match self.row(&RowName::Chain(*chain)) {
            Some(RestoreRow::Chain { head, .. }) => Some(head),
            Some(RestoreRow::Log { .. }) | None => None,
        }
    }

    /// Whether the restore covers `chain`, as far as this device was shown.
    pub fn covers(&self, chain: &ChainId) -> bool {
        self.position(chain).is_some()
    }

    /// Where the log of `space` ended after the restore; `None` when no row was shown for it. Then
    /// the restore does not cover the files of this space, and a head that says so is refused.
    pub fn log(&self, space: &SpaceId) -> Option<LogEnd> {
        match self.row(&RowName::Log(*space)) {
            Some(RestoreRow::Log { end, .. }) => Some(*end),
            Some(RestoreRow::Chain { .. }) | None => None,
        }
    }

    /// Whether two of them are the same restore, whoever signed them.
    pub(crate) fn says_the_same(&self, other: &VerifiedRestore) -> bool {
        self.record.says_the_same(&other.record)
    }

    /// Takes the rows of another answer about the same restore.
    pub(crate) fn take_rows(&mut self, other: VerifiedRestore) {
        self.rows.extend(other.rows);
    }

    /// Re-anchors `pin` to this restore: every shown chain is SET to its surviving position (the only
    /// way a pin goes back) unless its pinned signed head is of this restore or a later one (then it is
    /// kept, see [`Reanchored::kept`]); the pin's floor becomes the number of the restore; and the
    /// returned [`Reanchored`] says which positions the device holds beyond the survivors.
    ///
    /// The rows can come one after the other: the same record with other rows moves the chains of
    /// those rows, once each.
    ///
    /// A restore that shows no row of a chain leaves the pin as it is, floor included, and that is no
    /// refusal: the operator has set back the files of a space, or the rows of the chains come later.
    /// A server that keeps them back gains nothing by it. It could keep back the whole record as well.
    ///
    /// Only the newest restore is applied. The older ones, which a device reads to learn how it came there,
    /// go into its [`Restores`] and nowhere else.
    ///
    /// # Errors
    ///
    /// `Replayed` for an older restore, and for one that brings nothing new. `AnotherOne` when the pin
    /// follows a different one with the same number. A refusal leaves the pin as it was.
    pub fn apply(&self, pin: &mut HeadPin) -> Result<Reanchored, RestoreRefusal> {
        let epoch = self.epoch();
        let accepted = pin.restore_epoch();
        let positions: Vec<Head> = self.positions().copied().collect();
        if positions.is_empty() {
            return match pin.followed() {
                Some(followed)
                    if epoch == accepted && !followed.record().says_the_same(&self.record) =>
                {
                    Err(RestoreRefusal::AnotherOne(epoch))
                }
                Some(_) | None => Ok(Reanchored {
                    epoch: accepted,
                    moved: Vec::new(),
                    kept: Vec::new(),
                }),
            };
        }
        let replayed = RestoreRefusal::Replayed {
            record: epoch,
            pinned: accepted,
        };
        // The restore that raised the floor to where it is, when it is this one.
        let followed = match epoch.cmp(&accepted) {
            Ordering::Greater => None,
            Ordering::Equal => match pin.followed() {
                Some(followed) if followed.record().says_the_same(&self.record) => Some(followed),
                Some(_) => return Err(RestoreRefusal::AnotherOne(epoch)),
                None if mutant!("chain_restore_replay_check_off") => None,
                None => return Err(replayed),
            },
            Ordering::Less if mutant!("chain_restore_replay_check_off") => None,
            Ordering::Less => return Err(replayed),
        };
        let news: Vec<Head> = positions
            .into_iter()
            .filter(|head| followed.is_none_or(|followed| !followed.has(&head.chain)))
            .collect();
        if followed.is_some() && news.is_empty() {
            return Err(replayed);
        }
        let fresh = news
            .iter()
            .filter(|head| pin.head(&head.chain).is_none())
            .count();
        if pin.len().saturating_add(fresh) > pin.limit() {
            return Err(RestoreRefusal::TooManyRows);
        }
        let mut moved = Vec::with_capacity(news.len());
        let mut kept = Vec::new();
        for head in &news {
            // A pin whose signed head is of this restore epoch (or a later one) already follows the
            // restored timeline: a record that arrives late does not take it back behind that
            // progress. A head of an older epoch is of the lost timeline, whatever its stamp says.
            if let Some((pinned, knows)) = pin.signed_position(&head.chain) {
                if knows >= epoch && !mutant!("chain_restore_late_record_check_off") {
                    kept.push(Kept {
                        chain: head.chain,
                        pinned,
                        listed: *head,
                    });
                    continue;
                }
            }
            moved.push(Moved {
                chain: head.chain,
                before: pin.place(&head.chain),
                after: *head,
                restore: epoch,
            });
            pin.anchor(*head, epoch);
        }
        pin.follow(&self.record, news.iter().map(|head| head.chain));
        Ok(Reanchored { epoch, moved, kept })
    }
}

/// Checks a restore: the order of its rows, then the signatures of the record through `trust`, then
/// that every row stands in the signed tree. Nothing is changed; the witness it returns is what
/// `VerifiedRestore::apply` and the guards of a head take.
///
/// Implements planning/architecture.md section 12 E4 and section 2.17.
///
/// Caller: `reanchor`; the client, when the storage says that it was restored.
pub fn verify_record(
    notice: &RestoreNotice,
    trust: &dyn RestoreTrust,
) -> Result<VerifiedRestore, RestoreRefusal> {
    let RestoreNotice { record, rows } = notice;
    if rows.len() > MAX_SHOWN_ROWS {
        return Err(RestoreRefusal::TooManyRows);
    }
    let mut before: Option<(LeafIndex, RowName)> = None;
    for shown in rows {
        let here = (shown.index, shown.row.name());
        if before.is_some_and(|(index, name)| index >= here.0 || name >= here.1) {
            return Err(RestoreRefusal::NotInOrder(here.1));
        }
        before = Some(here);
    }
    match record.root.alg() {
        TreeAlg::Sha256 => return Err(RestoreRefusal::WeakTree),
        TreeAlg::Sha384 => {}
    }
    if !mutant!("chain_restore_trust_skipped") {
        trust.check(record)?;
    }
    let mut proved = BTreeMap::new();
    for shown in rows {
        let leaf = record.root.alg().leaf_hash(&shown.row.to_bytes());
        // How many rows there are is the signed number and not the word of whoever sent the proof.
        let proof = InclusionProof {
            index: shown.index,
            size: record.rows,
            path: shown.path.clone(),
        };
        if verify_inclusion(&leaf, &proof, &record.root).is_err()
            && !mutant!("chain_restore_row_unproved")
        {
            return Err(RestoreRefusal::NotInTheRecord(shown.row.name()));
        }
        let list = shown.row.name();
        if !record.of.is_about(&list) && !mutant!("chain_restore_of_a_space_has_other_rows") {
            return Err(RestoreRefusal::NotAbout(list));
        }
        if shown.row.before() >= record.epoch && !mutant!("chain_restore_row_names_itself") {
            return Err(RestoreRefusal::NotBefore(list));
        }
        proved.insert(list, shown.row);
    }
    Ok(VerifiedRestore {
        record: record.clone(),
        rows: proved,
    })
}

/// One chain that a restore record moved.
///
/// Implements planning/architecture.md section 2.17 (devices re-anchor every position and send
/// again whatever they hold beyond them).
///
/// Caller: `Reanchored`, the device's restore handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Moved {
    /// The chain.
    pub chain: ChainId,
    /// The place the device had pinned before; `None` if it pinned nothing of the chain.
    pub before: Option<Place>,
    /// The surviving position the pin was set to.
    pub after: Head,
    /// The restore that did it.
    pub restore: RestoreEpoch,
}

/// One chain that has a row and that was NOT re-anchored: its pinned signed head is of
/// the record's restore epoch or a later one, so the device already follows the restored timeline
/// there.
///
/// Implements planning/architecture.md section 5.13 (a head never goes backwards) and section 6.10
/// V3 (a restore is announced).
///
/// Caller: `Reanchored::kept`, the device's restore handler. The pin stays. The copy of the chain
/// stays when it holds entries of the restored timeline. A copy that still ends on the lost
/// timeline is cut back to `listed`, because the entries of the restored timeline follow that
/// position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Kept {
    /// The chain.
    pub chain: ChainId,
    /// The head the device has pinned, which is of the restored timeline.
    pub pinned: Head,
    /// The surviving position the record lists for the chain.
    pub listed: Head,
}

/// The positions of a chain a device holds beyond the survivors and must send again (V3: chat never
/// reuses a sequence number and no fork appears).
///
/// Implements planning/architecture.md section 2.17 and section 6.10 V3.
///
/// Caller: `Moved::resend`, `Reanchored::resend`; the device's resend queue (CHAIN-GLUE).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResendRange {
    /// The chain.
    pub chain: ChainId,
    /// The first position to send again: the one after the survivor.
    pub from: ChainSeq,
    /// The last position the device had pinned. What it actually holds of this range is the
    /// caller's to look up.
    pub through: ChainSeq,
}

/// What a device has to send again of one chain.
///
/// Implements planning/architecture.md section 2.17 and section 6.10 V3.
///
/// Caller: the device's restore handler, from `Moved::resend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Resend {
    /// Nothing: the storage has all that the device had.
    Nothing,
    /// This range.
    Range(ResendRange),
    /// Where the range begins cannot be said without the row of this chain in the restore `missing`. The
    /// device asks for it, adds it to its [`Restores`] and asks here again. Until then it can send `sure`:
    /// what lies behind the survivor is gone in any case.
    NotRead {
        /// The restore whose row is missing.
        missing: RestoreEpoch,
        /// What is surely gone.
        sure: Option<ResendRange>,
    },
}

impl Moved {
    /// The range the device must send again, up to what it had pinned.
    ///
    /// It begins after the last entry that the device's history and the storage's have in common, and with
    /// more than one restore that is not always the survivor. An example: a laptop was off and stands at
    /// entry 97. Restore 1 went back to entry 90, others wrote up to 99, and restore 2 brought that state
    /// back. The survivor is 99, but the laptop's own 91 to 97 are gone since restore 1.
    ///
    /// `known` holds the restore that moved this chain, and each earlier one that the device has read.
    pub fn resend(&self, known: &Restores) -> Resend {
        if mutant!("chain_restore_resend_off") {
            return Resend::Nothing;
        }
        let Some(before) = self.before else {
            return Resend::Nothing;
        };
        let behind = |end: ChainSeq| match end.next() {
            Some(from) if from <= before.seq => Some(ResendRange {
                chain: self.chain,
                from,
                through: before.seq,
            }),
            Some(_) | None => None,
        };
        let range = |end: ChainSeq| match behind(end) {
            Some(range) => Resend::Range(range),
            None => Resend::Nothing,
        };
        if mutant!("chain_restore_resend_from_the_newest_end") {
            return range(self.after.seq);
        }
        match known.common_chain(&self.chain, self.restore, before.restores) {
            Common::Whole => Resend::Nothing,
            Common::UpTo(end) => range(end.seq),
            Common::NotRead(missing) | Common::NotShown(missing) => Resend::NotRead {
                missing,
                sure: behind(self.after.seq),
            },
        }
    }
}

/// What a re-anchoring did.
///
/// Implements planning/architecture.md section 2.17 (devices re-anchor every position and send
/// again whatever they hold beyond them) and section 6.10 V3.
///
/// Caller: `VerifiedRestore::apply`, `reanchor`; the device's restore handler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reanchored {
    /// The restore epoch the pin's floor now stands at.
    pub epoch: RestoreEpoch,
    /// The chains that were set, in the order of the record.
    pub moved: Vec<Moved>,
    /// The chains with a row that were not set because their pinned signed head is newer than the
    /// record, in the order of the record.
    pub kept: Vec<Kept>,
}

impl Reanchored {
    /// What to send again, one for each chain of which something is gone or may be gone.
    pub fn resend(&self, known: &Restores) -> Vec<Resend> {
        self.moved
            .iter()
            .map(|moved| moved.resend(known))
            .filter(|resend| *resend != Resend::Nothing)
            .collect()
    }
}

/// Follows a restore: verifies it (`verify_record`), then re-anchors `pin` (`apply`): the pins of the
/// shown chains are set to the survivors, the floor (the pin's restore epoch) is raised to the
/// record's epoch, a chain whose pinned head is newer than the record is kept. A record that shows no
/// row of a chain changes nothing of the pin. The witness and the account of what moved; on any refusal
/// the pin is unchanged.
///
/// After it the device raises the floor of every chain object it keeps to [`Reanchored::epoch`]
/// (`Tip::raise_floor`, `Chain::raise_floor`) and rebuilds the ones it moved at the survivor (`Chain::resume`), so that
/// the entries of the lost timeline are refused there too.
///
/// Implements planning/architecture.md section 2.17, section 5.13, section 6.10 V3 and section 12
/// E4.
///
/// Caller: the device's restore handler (CHAIN-GLUE, S43), S47c's E4 story.
pub fn reanchor(
    pin: &mut HeadPin,
    notice: &RestoreNotice,
    trust: &dyn RestoreTrust,
) -> Result<(VerifiedRestore, Reanchored), RestoreRefusal> {
    let verified = verify_record(notice, trust)?;
    let reanchored = verified.apply(pin)?;
    Ok((verified, reanchored))
}
