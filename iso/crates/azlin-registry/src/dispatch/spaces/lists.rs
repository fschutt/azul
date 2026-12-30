//! The state of a member list: who may do what in a space, and which keys count.
//!
//! It is worked out from the entries of the list, like the state of a team ([`crate::dispatch::team_log::state`]), and for the same reason:
//! two servers with the same entries have the same state. A few rows beside the entries answer the questions that come with every file
//! ([`crate::space_rows`]). The state answers the rest: may this entry come next, which older keys does somebody get.
//!
//! Reading a long list takes time, so a server keeps the states that it used last ([`SpaceStates`]). One that is not there is read again.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::ChainSeq;
use azlin_spaces::{apply_stored, settle_stored, SpaceEntry, SpaceState};
use azlin_wire::head::Header;
use azlin_wire::verbs::SpaceEntry as SentEntry;

use super::sent;
use crate::entries::{each_entry, EntryKey, EntryRow, LogMark, LogOf};
use crate::error::StoreError;
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey, Took};
use crate::store::RegistryRead;

/// The states of member lists that this server has in its memory.
///
/// A state is found by the whole mark of its list, the hash over all entries with their times. So a state that was worked out for a change
/// which nobody committed is never found by mistake.
///
/// The part that applies the log of the group and the parts that answer questions share one memory.
pub trait SpaceStates: Send + Sync {
    /// The state of the list with this mark, if it is here.
    fn at(&self, mark: &LogMark) -> Option<Arc<SpaceState>>;

    /// Keeps a state. It may be forgotten at any time.
    fn keep(&self, mark: &LogMark, state: Arc<SpaceState>);
}

/// A server without a memory: every list is read from its first entry on. For tests, and for a tool that asks once.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoMemory;

impl SpaceStates for NoMemory {
    fn at(&self, _: &LogMark) -> Option<Arc<SpaceState>> {
        None
    }

    fn keep(&self, _: &LogMark, _: Arc<SpaceState>) {}
}

/// The states that were used last, up to a limit.
///
/// The limit counts entries, because a state grows with them: each one has about 300 bytes in it. The state that was used last always stays,
/// also when it is larger than the limit alone. Otherwise the largest space would be read from the beginning with every question.
#[derive(Debug)]
pub struct RecentSpaces {
    most: usize,
    /// The one that was used last is the last one.
    held: Mutex<Vec<Held>>,
}

#[derive(Debug)]
struct Held {
    mark: LogMark,
    size: usize,
    state: Arc<SpaceState>,
}

impl RecentSpaces {
    /// A memory for lists with `most` entries together. 200,000 of them take about 60 MB.
    #[must_use]
    pub const fn new(most: usize) -> RecentSpaces {
        RecentSpaces {
            most,
            held: Mutex::new(Vec::new()),
        }
    }

    /// Whoever panicked while he held the lock left a list whose states are still right: each is found by its whole mark.
    fn held(&self) -> MutexGuard<'_, Vec<Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SpaceStates for RecentSpaces {
    fn at(&self, mark: &LogMark) -> Option<Arc<SpaceState>> {
        let mut held = self.held();
        let place = held.iter().position(|one| one.mark == *mark)?;
        let one = held.remove(place);
        let state = Arc::clone(&one.state);
        held.push(one);
        Some(state)
    }

    fn keep(&self, mark: &LogMark, state: Arc<SpaceState>) {
        // The state itself counts as one, so there is no way to keep any number of small ones.
        let size = state.chain().entries().len().saturating_add(1);
        let mut held = self.held();
        held.retain(|one| one.mark != *mark);
        held.push(Held {
            mark: mark.clone(),
            size,
            state,
        });
        let sizes = held.iter().map(|one| one.size);
        let mut all = sizes.fold(0usize, usize::saturating_add);
        while all > self.most && held.len() > 1 {
            all = all.saturating_sub(held.remove(0).size);
        }
    }
}

/// The member list of a space after its newest entry; `None` when the account has no such space. An order that waited counts here as soon as the
/// regular work of the group has seen to it ([`super::waits`]). It gives somebody a right, so for these few seconds nobody has too much.
///
/// # Errors
///
/// The store did not answer, or its rows do not fit each other. That is never "nobody is in the space".
///
/// Caller: every order about a space, `space_key_get`, `space_chain_get`, the check of a right.
pub fn list_now(
    rows: &(impl RegistryRead + ?Sized),
    spaces: &dyn SpaceStates,
    account: &AccountId,
    space: &SpaceId,
) -> Result<Option<Arc<SpaceState>>, StoreError> {
    match rows.log_mark(account, &LogOf::Space(*space))? {
        Some(mark) => list_at(rows, spaces, space, &mark).map(Some),
        None => Ok(None),
    }
}

/// The member list at its mark, from the memory or from the entries.
pub(super) fn list_at(
    rows: &(impl RegistryRead + ?Sized),
    spaces: &dyn SpaceStates,
    space: &SpaceId,
    mark: &LogMark,
) -> Result<Arc<SpaceState>, StoreError> {
    if let Some(state) = spaces.at(mark) {
        return Ok(state);
    }
    let state = Arc::new(read_again(rows, space, mark)?);
    spaces.keep(mark, Arc::clone(&state));
    Ok(state)
}

/// Works the state out from the first entry on. Nobody judges an entry a second time. Example: Dave let Carol in when he was an administrator,
/// and is gone since June. His entry still counts, so its row says who he was and by which right he signed.
fn read_again(
    rows: &(impl RegistryRead + ?Sized),
    space: &SpaceId,
    mark: &LogMark,
) -> Result<SpaceState, StoreError> {
    let mut state = SpaceState::new(*space, mark.account);
    let mut read: Option<LogMark> = None;
    each_entry(
        rows,
        &mark.account,
        EntryKey::first_of(LogOf::Space(*space)),
        |row| -> Result<(), StoreError> {
            let entry = stored(&row)?;
            let took = took(rows, &mark.account, space, row.key.seq)?;
            apply_stored(&mut state, &entry, &took.judged, row.time).map_err(|_| {
                StoreError::Corrupt("an entry of a member list that its list refuses")
            })?;
            read = Some(LogMark::after(read.as_ref(), &row, None));
            Ok(())
        },
    )?;
    if read.is_none_or(|read| read.run != mark.run) {
        return Err(StoreError::Corrupt("a member list beside its mark"));
    }
    // Whoever archives a space puts a later time into the mark, so an older state is not found in the memory any more. No wait ends after that.
    if let Some(archived) = archived_at(rows, &mark.account, space)? {
        state.archive(archived);
    }
    // The regular work ended some of the waits after the newest entry had come.
    settle_stored(&mut state, mark.settled)
        .map_err(|_| StoreError::Corrupt("a wait that is over without the row that says how"))?;
    Ok(state)
}

fn archived_at(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<Option<LeaderTime>, StoreError> {
    let key = SpaceRowKey::Of(*space, SpacePart::Now);
    match rows.space_row(account, &key)?.map(|row| row.fact) {
        Some(SpaceFact::Now(row)) => Ok(row.archived_at),
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..),
        )
        | None => Err(StoreError::Corrupt(
            "a member list without the row of its space",
        )),
    }
}

/// The entry in a row.
fn stored(row: &EntryRow) -> Result<SpaceEntry, StoreError> {
    const DAMAGED: StoreError = StoreError::Corrupt("an entry of a member list");
    let entry = SentEntry::decode(&row.entry).map_err(|_| DAMAGED)?;
    let entry = sent::read(&entry).map_err(|_| DAMAGED)?;
    let its_log = LogOf::Space(entry.text.space);
    if entry.hash != row.hash || entry.text.seq != row.key.seq || its_log != row.key.log {
        return Err(DAMAGED);
    }
    Ok(entry)
}

/// How the entry in a row was judged when it came.
pub(super) fn took(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    entry: ChainSeq,
) -> Result<Took, StoreError> {
    let key = SpaceRowKey::Of(*space, SpacePart::Took(entry));
    match rows.space_row(account, &key)?.map(|row| row.fact) {
        Some(SpaceFact::Took(_, took)) => Ok(took),
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Key(..)
            | SpaceFact::Moved(..),
        )
        | None => Err(StoreError::Corrupt(
            "an entry of a member list without the row that says who signed it",
        )),
    }
}

#[cfg(test)]
#[path = "lists_test.rs"]
mod tests;
