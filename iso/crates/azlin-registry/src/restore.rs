//! The whole storage comes back from a copy: what the operator signs, and what changes in the rows.
//!
//! Example: the servers burnt down on Friday, and the newest copy is of Thursday. A laptop has seen head 12 of a space, and the copy ends with
//! head 9. A storage that simply went on from 9 would look like one that hides three heads, and the laptop refuses it, rightly. So the restore is
//! announced:
//!
//! ```text
//!  the registry in the copy
//!    each team log, each member list, the files of each space: how far do they go?   -> one table, [`Plan`]
//!    a number for the restore, higher than every one before                          -> [`numbers::next`]
//!  the operator signs the root of the table with the key that signs the map
//!  the new storage works the same table out of the same copy, and writes the rows     -> [`Plan::write`]
//!    each space: head 10 = the value of head 9, made by the operator, with the number of the restore
//!                the records of its logs go on far above the last one of the copy
//!                the signed record, with the three rows about this space
//! ```
//!
//! A device that reads the new number in a head asks for the record, checks the signature and the rows, and only then takes the older state.
//!
//! | file | what |
//! |---|---|
//! | [`numbers`] | the number of a restore, the number of a head after it, the clocks |
//! | [`plan`] | the table: read out of the copy, the same on every computer |
//! | [`write`] | the rows of the new storage |
//!
//! `restore_as_of`, which sets back the files of one space while everything else goes on, is
//! [`crate::dispatch::sync::restore`]. Both kinds count together, and the list of all records is the same.

pub mod numbers;
pub mod plan;
pub mod write;

use azlin_regbase::{AccountId, SpaceId};
use azlin_seams::RestoreEpoch;
use azlin_wire::head::Header;
use azlin_wire::values::List;
use azlin_wire::verbs::{SignedRestore, Survived};

use crate::dispatch::sync::restore::document;
use crate::error::StoreError;
use crate::store::RegistryRead;
use crate::sync_rows::{each_sync_row, GoOn, SignedRow, SyncFact, SyncRowKey, CLUSTER};

pub use plan::{Files, LeftOut, NotReadable, Plan, Planned, WhyLeftOut};
pub use write::NotWritten;

/// Whether a record is about the whole storage. The other kind has exactly one row, the log of the space that it sets back.
///
/// Every question about the kind of a record goes through this function. The next form of the record says it in its signed text, and then this is
/// the only place that changes.
#[must_use]
pub fn is_of_the_storage(record: &SignedRestore) -> bool {
    record.rows.get() != 1
}

/// The record without the rows of any space, as it stands for the whole cluster.
pub(crate) fn alone(
    rows: &(impl RegistryRead + ?Sized),
    number: RestoreEpoch,
) -> Result<Option<SignedRestore>, StoreError> {
    let row = rows.sync_row(&CLUSTER, &SyncRowKey::Signed(number))?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(SyncFact::Signed(row)) => read(&row).map(Some),
        Some(_) => Err(StoreError::Corrupt("another row in the place of a restore")),
    }
}

fn read(row: &SignedRow) -> Result<SignedRestore, StoreError> {
    SignedRestore::decode(&row.document).map_err(|_| StoreError::Corrupt("the record of a restore"))
}

/// The newest restore of the whole storage; [`RestoreEpoch::ZERO`] for a storage that never was set back.
///
/// The signed head of a team log and of a member list carries this number. `restore_as_of` sets back the files of one space and no list of
/// people, so its number is not in there.
///
/// # Errors
///
/// The rows cannot be read. That is never "there was none".
///
/// Caller: whoever signs the head of a team log or of a member list.
pub fn newest_of_storage(rows: &(impl RegistryRead + ?Sized)) -> Result<RestoreEpoch, StoreError> {
    let mut newest = RestoreEpoch::ZERO;
    let from = SyncRowKey::Signed(RestoreEpoch::ZERO);
    each_sync_row(rows, &CLUSTER, from, |row| {
        let SyncFact::Signed(row) = row.fact else {
            return Ok(GoOn::Enough);
        };
        if is_of_the_storage(&read(&row)?) {
            newest = newest.max(row.number);
        }
        Ok::<GoOn, StoreError>(GoOn::Yes)
    })?;
    Ok(newest)
}

/// Who asks for the record of a restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadBy {
    /// Somebody of the account that has the space.
    Team,
    /// A guest. How far the team log of the account goes is not his business, so he does not get its row.
    Guest,
}

/// The record of a restore as a device of this space gets it.
///
/// A space that was made after the copy has no row in the record of the whole storage. Its device still has to read the record, because the head
/// of its member list carries the number: it gets the record without a row, and that means "this space is younger than the copy". For the record
/// of another space there is no answer, so nobody learns of a space in which he is not.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: `object_get` for a restore.
pub fn paper(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    number: RestoreEpoch,
    by: ReadBy,
) -> Result<Option<SignedRestore>, StoreError> {
    let paper = match document(rows, account, space, number)? {
        Some(document) => Some(document),
        None => alone(rows, number)?.filter(is_of_the_storage),
    };
    match (paper, by) {
        (None, ReadBy::Team | ReadBy::Guest) => Ok(None),
        (Some(paper), ReadBy::Team) => Ok(Some(paper)),
        (Some(paper), ReadBy::Guest) => without_the_team(paper).map(Some),
    }
}

fn without_the_team(paper: SignedRestore) -> Result<SignedRestore, StoreError> {
    let shown = paper.shown.as_slice().iter();
    let shown = shown.filter(|shown| match shown.row {
        Survived::TeamLog { .. } => false,
        Survived::SpaceChain { .. } | Survived::SpaceLog { .. } | Survived::EmptyLog { .. } => true,
    });
    let shown = List::new(shown.cloned().collect());
    Ok(SignedRestore {
        shown: shown.ok_or(StoreError::Corrupt("a restore with too many rows"))?,
        ..paper
    })
}

#[cfg(test)]
#[path = "restore/bed_test.rs"]
pub(crate) mod bed;
