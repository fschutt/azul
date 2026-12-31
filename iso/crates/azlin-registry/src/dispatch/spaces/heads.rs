//! Who moved the head of a space, and what that means for a new key.
//!
//! The files of a space have a log of their own, and its head names the newest entry. The group cannot read an entry. It remembers for each move
//! of the head who made it, and that answers one question: which entries stop counting when a new key comes?
//!
//! Example: Carol writes entry 101 and is taken out of the space a minute later. The laptop of the manager was still working on the new key,
//! which names entry 100 as the newest one. With that key every device would refuse entry 101 and everything that was built on it. So the group
//! answers "name entry 101 or a later one", and the laptop makes its key once more.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azlin_known::Read;
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::Epoch;
use azlin_space_log::{may_name, EntryNumber, HeadMove, Home, Moves, UpTo, WithTheKey};
use azlin_spaces::{EntryText, SpaceOp, SpaceState, Writers};
use azlin_teamlog::TeamState;
use azlin_wire::verbs::HeadNow;

use super::Refused;
use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::sync::read::head_now;
use crate::dispatch::sync::refused::HeadIs;
use crate::dispatch::sync::restore::restores;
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
    others: &OtherAccounts<'_, impl RegistryRead + ?Sized>,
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
    let (account, space) = (list.account(), list.id());
    let remembered = remembered(rows, &account, &space).map_err(NotEnough::Failed)?;
    let theirs = of_the_guests(&remembered.list, others).map_err(NotEnough::Failed)?;
    let teams: Vec<&TeamState> = std::iter::once(team)
        .chain(theirs.values().map(Arc::as_ref))
        .collect();
    let accounts: Vec<AccountId> = teams.iter().map(|team| team.account()).collect();
    // Example: Carol wrote before the servers were set back to a copy. Without the record of that restore nobody can say how much of the lists of that
    // time still counts, and the key would never be taken.
    let set_back = restores(rows, &account, &space, &accounts).map_err(NotEnough::Failed)?;
    let writers = Writers::new(list, &teams, &set_back, now);
    let moves = remembered.list.iter().map(|moved| {
        let with_the_key = match moved.author.home {
            // This account was erased, or another metadata group keeps it by now. Nobody here can say whether he may still write, and that will not
            // change. So the key names his entry or a later one, which every device can do.
            Home::Elsewhere { account, .. } if !theirs.contains_key(&account) => WithTheKey::Falls,
            Home::Here | Home::Elsewhere { .. } => {
                match writers.with_a_new_key(&moved.author, &entry.team) {
                    Read::Known(with) => with,
                    // Every device looks for him in the same lists and refuses his entry.
                    Read::NotThere => WithTheKey::Falls,
                    Read::NotKnown(_) => {
                        return Err(NotEnough::Refused(Refused::WriterNotKnown));
                    }
                }
            }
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
    if may_name(after, list.key_changes(), &moves).is_ok() {
        return Ok(());
    }
    let head = head_is(rows, &account, &space).map_err(NotEnough::Failed)?;
    Err(NotEnough::Refused(Refused::NamesOldFiles(head)))
}

/// The teams of the guests who made one of these moves. An account whose log is not here is not among them.
///
/// The list of the space alone does not say which of them may still write: a guest who has left his company has his grant for a while longer.
fn of_the_guests(
    moves: &[Moved],
    others: &OtherAccounts<'_, impl RegistryRead + ?Sized>,
) -> Result<BTreeMap<AccountId, Arc<TeamState>>, StoreError> {
    let accounts: BTreeSet<AccountId> = moves
        .iter()
        .filter_map(|moved| match moved.author.home {
            Home::Here => None,
            Home::Elsewhere { account, .. } => Some(account),
        })
        .collect();
    let mut teams = BTreeMap::new();
    for account in accounts {
        match others.team(account) {
            Read::Known(team) => {
                teams.insert(account, team);
            }
            Read::NotThere | Read::NotKnown(_) => {
                if let Some(why) = others.failure() {
                    return Err(why);
                }
            }
        }
    }
    Ok(teams)
}

/// The head as it is now. The device reads the files up to there and makes its key once more.
fn head_is(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<HeadIs, StoreError> {
    let (now, value) = head_now(rows, account, space)?;
    let (restores, at) = match now {
        HeadNow::Never { restores } => (restores, None),
        HeadNow::At {
            number,
            hash,
            restores,
        } => (restores, Some((number, hash))),
    };
    Ok(HeadIs {
        restores,
        at,
        value,
    })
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
