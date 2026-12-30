//! The restores of the whole storage, read back out of the rows, where the lists of people are judged.
//!
//! Every signed thing names a place in a team log: the number of an entry, its hash, and the number of the newest restore that its author knew.
//! Without the records nobody can say what became of a place from before a restore.
//!
//! ```text
//!  Monday      Anna signs at entry 40, restore 0
//!  Wednesday   the storage comes back from a copy in which the log ends with entry 45: restore 1767052800
//!  Thursday    a new key of a space. Who may still write there? The rows say: up to 45 it is the same log, so Anna's place counts
//! ```
//!
//! Two questions, two answers:
//!
//! - [`Floors`]: which number the next entry of a team log carries. It is the newest restore of the storage, for every account, also for one
//!   that opened later.
//! - [`kept_since`]: how much of a log is the same before and after a restore. The records with the rows about it come from
//!   [`crate::dispatch::sync::restore::of_a_team`].
//!
//! Nobody checks the signature of a record here. The server that brought the storage back has checked it before it wrote the row, and the key
//! that signed can be gone since.

use azlin_chain::{ChainId, Common, VerifiedRestore};
use azlin_regbase::Kept;
use azlin_seams::RestoreEpoch;
use azlin_teamlog::TeamState;

use super::{is_of_the_storage, read};
use crate::dispatch::sync::restore::{in_its_tree, of_a_team};
use crate::error::StoreError;
use crate::store::RegistryRead;
use crate::sync_rows::{each_sync_row, GoOn, SyncFact, SyncRowKey, CLUSTER};

/// The restores of the whole storage, the oldest first.
pub(crate) struct Floors(Vec<VerifiedRestore>);

impl Floors {
    /// # Errors
    ///
    /// The rows cannot be read. That is never "there was none".
    pub(crate) fn read(rows: &(impl RegistryRead + ?Sized)) -> Result<Floors, StoreError> {
        let mut floors = Vec::new();
        let from = SyncRowKey::Signed(RestoreEpoch::ZERO);
        each_sync_row(rows, &CLUSTER, from, |row| {
            let SyncFact::Signed(row) = row.fact else {
                return Ok(GoOn::Enough);
            };
            let record = read(&row)?;
            if is_of_the_storage(&record) {
                let checked = in_its_tree(&record);
                floors.push(checked.map_err(|_| StoreError::Corrupt("the record of a restore"))?);
            }
            Ok::<GoOn, StoreError>(GoOn::Yes)
        })?;
        Ok(Floors(floors))
    }

    /// The newest of them; [`RestoreEpoch::ZERO`] for a storage that never was set back.
    pub(crate) fn newest(&self) -> RestoreEpoch {
        self.0
            .last()
            .map_or(RestoreEpoch::ZERO, VerifiedRestore::epoch)
    }

    /// Takes a team log to the history after the restore `number`. An entry says itself after which one it was written.
    ///
    /// # Errors
    ///
    /// There is no such restore.
    pub(crate) fn raise(
        &self,
        state: &mut TeamState,
        number: RestoreEpoch,
    ) -> Result<(), StoreError> {
        const NO_RECORD: StoreError =
            StoreError::Corrupt("an entry of a team log after a restore without a record");
        if number <= state.tip().epoch() {
            return Ok(());
        }
        let restore = self.0.iter().find(|restore| restore.epoch() == number);
        let restore = restore.ok_or(NO_RECORD)?;
        state.raise_floor(restore).map_err(|_| NO_RECORD)
    }

    /// Takes a team log to where the storage stands now.
    ///
    /// # Errors
    ///
    /// As [`Floors::raise`].
    pub(crate) fn raise_to_the_newest(&self, state: &mut TeamState) -> Result<(), StoreError> {
        self.raise(state, self.newest())
    }
}

/// How much of a team log as it stood after the restore `since` is still there. `team` is the log as it is now.
///
/// # Errors
///
/// A row cannot be read, or two records do not fit to each other.
pub(crate) fn kept_since(
    rows: &(impl RegistryRead + ?Sized),
    team: &TeamState,
    since: RestoreEpoch,
) -> Result<Kept, StoreError> {
    let account = team.account();
    let restores = of_a_team(rows, &account)?;
    let log = ChainId::team_log(account);
    Ok(
        match restores.common_chain(&log, since, team.tip().epoch()) {
            Common::UpTo(last) => Kept::UpTo(last.seq),
            // Nothing was set back in between, so all of it is there.
            Common::Whole => match team.head() {
                Some(newest) => Kept::UpTo(newest.seq),
                None => Kept::Nothing,
            },
            // Nobody signed a restore with this number, or not one of this log.
            Common::NotRead(_) | Common::NotShown(_) => Kept::NotKnown,
        },
    )
}

#[cfg(test)]
#[path = "history_test.rs"]
mod tests;
