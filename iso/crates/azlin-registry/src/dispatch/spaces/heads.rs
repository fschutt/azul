//! Who moved the head of a space, and what that means for a new key.
//!
//! The files of a space have a log of their own, and its head names the newest entry. The group cannot read an entry. It remembers for each move
//! of the head who made it, and that answers one question: which entries stop counting when a new key comes?
//!
//! Example: Carol writes entry 101 and is taken out of the space a minute later. The laptop of the manager was still working on the new key,
//! which names entry 100 as the newest one. With that key every device would refuse entry 101 and everything that was built on it. So the group
//! answers "name entry 101 or a later one", and the laptop makes its key once more.

use azlin_known::Read;
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::Epoch;
use azlin_space_log::{may_name, EntryNumber, HeadMove, Moves, UpTo, WithTheKey};
use azlin_spaces::{EntryText, SpaceOp, SpaceState, Writers};
use azlin_teamlog::TeamState;

use super::Refused;
use crate::dispatch::sync::restore::of_a_team;
use crate::error::StoreError;
use crate::space_rows::{
    each_space_row, Droppable, Further, Moved, SpaceFact, SpacePart, SpaceRowKey, SpaceRowOf,
};
use crate::store::{Change, RegistryRead};

/// The moves of a head are remembered that lead to one of its 1,000 newest entries. A new key names an entry that its author has just read, so it
/// is one of them.
pub const MOVES_KEPT: u64 = 1_000;

/// The oldest entry whose move is remembered while the head stands at `newest`.
fn oldest_kept(newest: EntryNumber) -> EntryNumber {
    let before = newest.get().saturating_sub(MOVES_KEPT);
    EntryNumber::new(before.saturating_add(1)).unwrap_or(EntryNumber::FIRST)
}

/// Why the entry of a new key does not come into the list.
pub(super) enum NotEnough {
    Refused(Refused),
    Failed(StoreError),
}

/// Whether a new key names an entry of the space's log after which no honest work is lost.
///
/// Only a new key is asked this. A removal is not, so it works at once, also while nobody can write in the space or the newest key is long out of
/// date.
///
/// It is asked in the same step that takes the key. A look a second earlier would say "Carol may write", and be wrong when the key counts.
pub(super) fn names_enough(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    team: &TeamState,
    entry: &EntryText,
    now: LeaderTime,
) -> Result<(), NotEnough> {
    let after: &UpTo = match &entry.op {
        SpaceOp::Rekey { after, .. } => after,
        SpaceOp::Create { .. }
        | SpaceOp::Grant { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => return Ok(()),
    };
    let teams = [team];
    // Example: Carol wrote before the storage came back from a copy. Her entry names a place in the team log of that time, and the record of
    // the restore says whether that place is still there.
    let restores = of_a_team(rows, &team.account()).map_err(NotEnough::Failed)?;
    let writers = Writers::new(list, &teams, &restores, now);
    let remembered = remembered(rows, &list.account(), &list.id()).map_err(NotEnough::Failed)?;
    let moves = remembered.list.iter().map(|moved| {
        let with_the_key = match writers.with_a_new_key(&moved.author, &entry.team) {
            Read::Known(with) => with,
            // Every device looks for him in the same lists and refuses his entry.
            Read::NotThere => WithTheKey::Falls,
            Read::NotKnown(_) => return Err(NotEnough::Refused(Refused::WriterNotKnown)),
        };
        Ok(HeadMove {
            entry: moved.entry,
            with_the_key,
        })
    });
    let moves = moves.collect::<Result<Vec<HeadMove>, NotEnough>>()?;
    let moves = Moves {
        all_from: remembered.all_from,
        list: &moves,
    };
    may_name(after, list.key_changes(), &moves)
        .map_err(|_| NotEnough::Refused(Refused::NamesOldFiles))
}

/// The moves of the head of a space that have a row.
struct Remembered {
    all_from: EntryNumber,
    list: Vec<Moved>,
}

fn remembered(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<Remembered, StoreError> {
    let mut list: Vec<Moved> = Vec::new();
    each_move(rows, account, space, EntryNumber::FIRST, |moved| {
        list.push(moved);
        Further::Yes
    })?;
    // The rows alone do not say it. A head can go from entry 3 to entry 7 in one move, and then nothing is missing between the two.
    let all_from = list.last().map_or(EntryNumber::FIRST, |newest| {
        oldest_kept(newest.entry.number)
    });
    list.retain(|moved| moved.entry.number >= all_from);
    Ok(Remembered { all_from, list })
}

/// Gives the remembered moves from this entry on to `each`, the oldest first, until it has enough.
fn each_move(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    from: EntryNumber,
    mut each: impl FnMut(Moved) -> Further,
) -> Result<(), StoreError> {
    let from = SpaceRowKey::Of(*space, SpacePart::Moved(from));
    each_space_row(rows, account, from, |row| match row.fact {
        SpaceFact::Moved(of, moved) if of == *space => Ok(each(moved)),
        SpaceFact::Root(_)
        | SpaceFact::Now(_)
        | SpaceFact::Grant(..)
        | SpaceFact::Key(..)
        | SpaceFact::Took(..)
        | SpaceFact::Moved(..) => Ok::<Further, StoreError>(Further::Enough),
    })
}

/// The changes that remember a move of the head. The moves to entries that are older than [`MOVES_KEPT`] go, and so do those to newer entries:
/// a head never goes back, so they are from a time that a restore has undone.
///
/// # Errors
///
/// A row cannot be read.
///
/// Caller: `head_set`, in the step that moves the head.
pub fn moved(
    rows: &(impl RegistryRead + ?Sized),
    account: AccountId,
    space: SpaceId,
    moved: Moved,
) -> Result<Vec<Change>, StoreError> {
    let number = moved.entry.number;
    let mut changes = set_back(rows, account, space, &UpTo::Entry(moved.entry))?;
    let oldest = oldest_kept(number);
    each_move(rows, &account, &space, EntryNumber::FIRST, |old| {
        if old.entry.number < oldest {
            changes.push(forget(account, space, old.entry.number));
            Further::Yes
        } else {
            Further::Enough
        }
    })?;
    changes.push(Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Moved(space, moved),
    }));
    Ok(changes)
}

/// The changes that forget every move to an entry after `end`.
///
/// Example: the servers are set back to a copy from the morning, and the files of a space end with entry 5 again. Carol wrote entry 9 at noon and
/// is out. As long as her move is remembered, every new key would have to name entry 9, and nobody has that one any more.
///
/// # Errors
///
/// A row cannot be read.
///
/// Caller: the step that takes a restore, for each space whose files it sets back.
pub fn set_back(
    rows: &(impl RegistryRead + ?Sized),
    account: AccountId,
    space: SpaceId,
    end: &UpTo,
) -> Result<Vec<Change>, StoreError> {
    let first = match end {
        UpTo::Nothing => Some(EntryNumber::FIRST),
        UpTo::Entry(end) => end.number.next(),
    };
    let mut changes = Vec::new();
    if let Some(first) = first {
        each_move(rows, &account, &space, first, |undone| {
            changes.push(forget(account, space, undone.entry.number));
            Further::Yes
        })?;
    }
    Ok(changes)
}

const fn forget(account: AccountId, space: SpaceId, number: EntryNumber) -> Change {
    Change::DropSpaceRow {
        account,
        space,
        which: Droppable::Moved(number),
    }
}

/// Whether a new head of a space may be written with this key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOfHead {
    Newest,
    /// Another key counts. The device reads the member list, seals its entry with this key and tries again.
    Other {
        newest: Epoch,
    },
    NoSpace,
}

/// The step that moves a head asks this in the same transaction, after it has compared the head itself. A device whose head is old needs the newer
/// one in any case, and learns of the key when it reads it.
///
/// # Errors
///
/// The row of the space cannot be read.
///
/// Caller: `head_set`.
pub fn key_of_head(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    named: Epoch,
) -> Result<KeyOfHead, StoreError> {
    let key = SpaceRowKey::Of(*space, SpacePart::Now);
    match rows.space_row(account, &key)?.map(|row| row.fact) {
        Some(SpaceFact::Now(row)) if row.key_epoch == named => Ok(KeyOfHead::Newest),
        Some(SpaceFact::Now(row)) => Ok(KeyOfHead::Other {
            newest: row.key_epoch,
        }),
        None => Ok(KeyOfHead::NoSpace),
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..),
        ) => Err(StoreError::Corrupt("the row of a space")),
    }
}

#[cfg(test)]
#[path = "heads_test.rs"]
mod tests;
