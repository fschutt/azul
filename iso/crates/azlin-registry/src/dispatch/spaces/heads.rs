//! Who moved the head of a space, and what that means for a new key.
//!
//! The files of a space have a log of their own, and its head names the newest entry. The group cannot read an entry. It remembers for each move
//! of the head who made it, and that answers one question: which entries stop counting when a new key comes?
//!
//! Example: Carol writes entry 101 and is taken out of the space a minute later. The laptop of the manager was still working on the new key,
//! which names entry 100 as the newest one. With that key every device would refuse entry 101 and everything that was built on it. So the group
//! answers "name entry 101 or a later one", and the laptop makes its key once more.

use azlin_chain::Restores;
use azlin_known::Read;
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::Epoch;
use azlin_space_log::{may_name, EntryNumber, HeadMove, Moves, UpTo, WithTheKey};
use azlin_spaces::{EntryText, SpaceOp, SpaceState, Writers};
use azlin_teamlog::TeamState;

use super::Refused;
use crate::error::StoreError;
use crate::space_rows::{
    each_space_row, Droppable, Further, Moved, SpaceFact, SpacePart, SpaceRowKey, SpaceRowOf,
};
use crate::store::{Change, RegistryRead};

/// How many moves of a head are remembered. A new key names an entry that its author has just read, so it is one of the newest.
pub const MOVES_KEPT: u64 = 1_000;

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
    // No row says yet where a restore set a list back. Until then a list that was set back gives "not known" here, and the key is not taken.
    let writers = Writers::new(list, &teams, &Restores::new(), now);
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
    let from = SpaceRowKey::Of(*space, SpacePart::Moved(EntryNumber::FIRST));
    each_space_row(rows, account, from, |row| match row.fact {
        SpaceFact::Moved(of, moved) if of == *space => {
            list.push(moved);
            Ok(Further::Yes)
        }
        SpaceFact::Root(_)
        | SpaceFact::Now(_)
        | SpaceFact::Grant(..)
        | SpaceFact::Key(..)
        | SpaceFact::Took(..)
        | SpaceFact::Moved(..) => Ok::<Further, StoreError>(Further::Enough),
    })?;
    Ok(Remembered {
        // The oldest rows go first, so whatever is there from the oldest one on is all of it.
        all_from: list.first().map_or(EntryNumber::FIRST, |moved| moved.entry.number),
        list,
    })
}

/// The changes that remember a move of the head, and forget the one that is [`MOVES_KEPT`] before it.
///
/// Caller: `head_set`, in the step that moves the head.
#[must_use]
pub fn moved(account: AccountId, space: SpaceId, moved: Moved) -> Vec<Change> {
    let old = moved.entry.number.get().checked_sub(MOVES_KEPT);
    let old = old.and_then(EntryNumber::new);
    let forget = old.map(|number| Change::DropSpaceRow {
        account,
        space,
        which: Droppable::Moved(number),
    });
    let put = Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Moved(space, moved),
    });
    [put].into_iter().chain(forget).collect()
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
