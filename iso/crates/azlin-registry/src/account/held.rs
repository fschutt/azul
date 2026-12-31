//! What an account held when it stopped taking files.
//!
//! An account stops taking files when nobody pays for it, when the operator holds it, or when its owner goes to a plan
//! that is smaller than what he has stored. His files stay in all three cases, and he can still delete some. On an
//! encrypted drive a delete is an entry in the log and a new head, and both are bytes that have to fit somewhere. So
//! the account keeps in mind what it held, and its entries and heads may go 64 MiB above that:
//!
//! ```text
//!  a plan of 1 TB, 400 GB stored
//!  the entitlement for 100 GB comes     held = 400 GB, and no file is taken from this step on
//!  he deletes 250 GB                    held = 150 GB
//!  he deletes 60 GB more                90 GB fit into the plan: nothing is held, files are taken again
//! ```
//!
//! The number is written in the step in which the files stop, so there is no moment in which he can neither store nor
//! delete. Whoever has deleted 250 GB cannot fill them again with something else, so it goes down with each delete. Only the
//! files that come back bring their bytes with them ([`moved`]).
//!
//! An account that stops without a single byte holds 0, and 0 is written down like every other number. Without it the
//! number would be "what is stored now", which grows with every entry: 1 MiB is written, then 65 MiB are allowed, then
//! 129 MiB, and there is no end.

use azlin_seams::ByteCount;

use crate::error::StoreError;
use crate::rows::{AccountRow, AccountState};
use crate::store::RegistryRead;

/// Whether an account takes files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    /// It does, and this many bytes fit.
    Fit(ByteCount),
    /// Not even an empty one. Its entries and heads may go a little above this.
    Stopped {
        /// What it held.
        held: ByteCount,
    },
}

/// Whether the account of `row` takes files while it has `stored` this much.
///
/// A row that says nothing about what it held never says "what is stored now", because that grows. An account that is
/// over its plan held the plan when the last file fitted, and only its entries and heads have come on top since. For
/// every other state the number is written down with the state, so a row without it holds nothing.
///
/// Caller: the storage node, before a body comes and again in the step that writes the object.
pub fn files(row: &AccountRow, stored: ByteCount) -> Files {
    let left = row.quota.get().checked_sub(stored.get());
    match (row.state, left) {
        (AccountState::Writable, Some(left)) => Files::Fit(ByteCount::new(left)),
        (AccountState::Writable, None) => Files::Stopped {
            held: row.held.unwrap_or(row.quota).min(stored),
        },
        (
            AccountState::ReadOnly
            | AccountState::Locked
            | AccountState::Deleting
            | AccountState::Archived,
            _,
        ) => Files::Stopped {
            held: row.held.unwrap_or(ByteCount::ZERO).min(stored),
        },
    }
}

/// `row` with what it holds written down, or with nothing when it takes files. The number that is there already stays,
/// or goes down to what is `stored`.
///
/// Caller: whatever changes the state or the plan of an account: an entitlement, the operator, the tick. When its objects
/// move, [`moved`] calls it.
pub fn note(row: AccountRow, stored: ByteCount) -> AccountRow {
    let held = match files(&row, stored) {
        Files::Fit(_) => None,
        Files::Stopped { .. } => Some(row.held.unwrap_or(stored).min(stored)),
    };
    AccountRow { held, ..row }
}

/// The files of an account that one step has deleted or brought back, in bytes.
///
/// Only what came in under the plan is in it. The parts of the index and the packs with old messages came in with the little more
/// that an account has for its entries. If they counted here, an account would hold less after each tidying up, until its owner
/// cannot delete any more. And whoever deletes such packs and brings them back would hold more each time, without an end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilesMoved {
    /// What was deleted.
    pub gone: ByteCount,
    /// What came back.
    pub came: ByteCount,
}

/// `row` after a step in which objects of the account went or came back. It had `before` bytes stored, and has `after` now.
///
/// ```text
///  nobody pays, 400 GB stored        held = 400 GB
///  the owner deletes 250 GB          held = 150 GB
///  that was wrong, they come back    held = 400 GB
/// ```
///
/// Without the second line he could fill the 250 GB again with entries. Without the third he could not delete a second
/// time: his next entry would have to fit above 150 GB, and he has 400. The same happens to somebody who pays and gets
/// more back than fits into his plan.
///
/// So an account that takes no files never holds less than the files that it has, and deleting them and bringing them back
/// again gives it no room.
///
/// Caller: the store, in each commit that hides or shows an object.
pub fn moved(
    row: AccountRow,
    files_moved: FilesMoved,
    before: ByteCount,
    after: ByteCount,
) -> AccountRow {
    let held = match files(&row, before) {
        Files::Fit(_) => None,
        Files::Stopped { held } => Some(
            held.saturating_sub(files_moved.gone)
                .saturating_add(files_moved.came),
        ),
    };
    note(AccountRow { held, ..row }, after)
}

/// [`note`], with what the objects of the account say at this step.
///
/// # Errors
/// They could not be read. Then the change does not happen: with a guess the owner could be left without his deletes.
pub(crate) fn noted(view: &impl RegistryRead, row: AccountRow) -> Result<AccountRow, StoreError> {
    let stored = view.stored(&row.account)?;
    Ok(note(row, stored))
}
