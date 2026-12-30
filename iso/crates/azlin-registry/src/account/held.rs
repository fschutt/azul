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
//! delete. It only ever goes down: whoever has deleted 250 GB cannot fill them again with something else.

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
/// Caller: the storage node, before a body comes and again in the step that writes the object.
pub fn files(row: &AccountRow, stored: ByteCount) -> Files {
    let left = row.quota.get().checked_sub(stored.get());
    match (row.state, left) {
        (AccountState::Writable, Some(left)) => Files::Fit(ByteCount::new(left)),
        (AccountState::Writable, None)
        | (
            AccountState::ReadOnly
            | AccountState::Locked
            | AccountState::Deleting
            | AccountState::Archived,
            _,
        ) => Files::Stopped {
            held: row.held.map_or(stored, |held| held.min(stored)),
        },
    }
}

/// `row` with what it holds written down, or with nothing when it takes files. An account without a single byte has
/// nothing to delete, so nothing is written down for it either.
///
/// Caller: whatever changes the state, the plan or the bytes of an account: an entitlement, the operator, the tick, and
/// the step that deletes objects.
pub fn note(row: AccountRow, stored: ByteCount) -> AccountRow {
    let held = match files(&row, stored) {
        Files::Fit(_) => None,
        Files::Stopped { held } => (!held.is_zero()).then_some(held),
    };
    AccountRow { held, ..row }
}

/// [`note`], with what the objects of the account say at this step.
///
/// # Errors
/// They could not be read. Then the change does not happen: with a guess the owner could be left without his deletes.
pub(crate) fn noted(
    view: &impl RegistryRead,
    row: AccountRow,
) -> Result<AccountRow, StoreError> {
    let stored = view.stored(&row.account)?;
    Ok(note(row, stored))
}
