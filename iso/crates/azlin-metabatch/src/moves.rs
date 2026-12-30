//! How an account gets from one group into another, one step at a time.
//!
//! AzCtl looks at three places: what the signed map says, what the old group says and what the new group says. From these
//! alone [`next_step`] gives the one thing to do now. AzCtl does it, looks again, and asks again. It keeps no notes of its
//! own, so it can stop at any point: whoever goes on, next week or on another computer, sees the same and does the same.
//!
//! The way of a move:
//! 1. the map says that the account moves,
//! 2. the old group holds its writes back,
//! 3. the new group gets a copy,
//! 4. when both have exactly the same rows, the map says that the account is in the new group,
//! 5. the new group takes its writes,
//! 6. a week later the old group deletes its copy.
//!
//! Until step 4 the account is in the old group, and the move can be called off. After it, no way leads back but another
//! move: the new group has writes that the old one does not know.

use std::collections::BTreeMap;

use azlin_keys::Span;
use azlin_regbase::{AccountId, DayStart, MetaGroupId};
use azlin_registry::AccountState;
use azlin_seams::Hash48;
use thiserror::Error;

/// How long the old group keeps its copy. It is what is left when the new group turns out to be broken.
pub const COPY_KEPT: Span = Span::days(7);

/// How many accounts move at the same time.
pub const MAX_OPEN_MOVES: usize = 3;

/// What the operator wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Move,
    /// Call it off.
    Cancel,
}

/// One move, as the operator ordered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveOrder {
    pub account: AccountId,
    pub from: MetaGroupId,
    pub to: MetaGroupId,
    pub wish: Wish,
}

/// What the newest map says about the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapSays {
    In(MetaGroupId),
    /// It belongs to `from` and moves to `to`.
    Moving {
        from: MetaGroupId,
        to: MetaGroupId,
    },
}

/// What the old group says about its rows of the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldSide {
    /// It has them and takes writes.
    Open,
    /// It holds the writes back. The hash is that of its rows now ([`crate::export::MoveManifest::total`]).
    Held(Hash48),
    /// It has none any more.
    Gone,
}

/// What the new group says about its rows of the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewSide {
    Nothing,
    /// A copy was begun, and some parts are missing.
    Part,
    /// A copy that takes no writes, with the hash of its rows now.
    Copy(Hash48),
    /// It takes writes, since this day.
    Open(DayStart),
}

/// What AzCtl saw a moment ago.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub map: MapSays,
    pub old: OldSide,
    pub new: NewSide,
    pub today: DayStart,
}

/// The one thing to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Sign a map that says that the account moves.
    SignMoving,
    /// Have the old group hold the writes back.
    Hold,
    /// Export from the old group and import into the new one.
    Copy,
    /// Have the new group delete its copy: it is not what the old group has.
    DiscardCopy,
    /// Sign a map that says that the account is in the new group.
    SignArrived,
    /// Have the new group take the writes. It also writes its own number into the account.
    OpenNew,
    /// Nothing to do before this day.
    WaitUntil(DayStart),
    /// Have the old group delete its copy.
    DeleteOld,
    /// Sign a map that says that the account stays.
    SignStaying,
    /// Have the old group take writes again.
    Release,
    Done,
    /// The account is where it was, and no trace of the move is left.
    Cancelled,
}

/// Why there is no next step. A person has to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MoveError {
    #[error("the account is in the new group already, so the move cannot be called off")]
    TooLateToCancel,
    /// The map names a group that is neither the old one nor the new one.
    #[error("the map says something else about this account: {0:?}")]
    OtherMap(MapSays),
    /// The map says that the new group has the account, and it does not. The old copy must stay.
    #[error("the map names the new group, and the new group does not have the account")]
    NewGroupIsEmpty,
    /// Both take writes, or the new one does before its turn. One of the two has writes that will be lost.
    #[error("both groups take writes of this account")]
    BothOpen,
    /// The account was to be moved, and the old group does not have it.
    #[error("the old group does not have the account")]
    OldGroupIsEmpty,
    #[error("the day the copy may go is past the end of the calendar")]
    NoSuchDay,
}

/// What to do now for `order`, from what was `seen`. The same view always gives the same step.
pub fn next_step(order: &MoveOrder, seen: &Seen) -> Result<Step, MoveError> {
    let moving = MapSays::Moving {
        from: order.from,
        to: order.to,
    };
    if seen.map == MapSays::In(order.to) {
        return match order.wish {
            Wish::Move => arrived(seen),
            Wish::Cancel => Err(MoveError::TooLateToCancel),
        };
    }
    if seen.map != moving && seen.map != MapSays::In(order.from) {
        return Err(MoveError::OtherMap(seen.map));
    }
    if let NewSide::Open(_) = seen.new {
        return Err(MoveError::BothOpen);
    }
    if seen.old == OldSide::Gone {
        return Err(MoveError::OldGroupIsEmpty);
    }
    Ok(match order.wish {
        Wish::Move if seen.map == moving => on_the_way(seen),
        Wish::Move => Step::SignMoving,
        // first the map: from then on nobody can sign that the account has arrived
        Wish::Cancel if seen.map == moving => Step::SignStaying,
        Wish::Cancel => called_off(seen),
    })
}

/// The map says that the account moves, and the old group has it.
fn on_the_way(seen: &Seen) -> Step {
    match (seen.old, seen.new) {
        // a copy from before the hold can be old, and the next one is a new one
        (OldSide::Open, _) => Step::Hold,
        (OldSide::Held(_) | OldSide::Gone, NewSide::Nothing) => Step::Copy,
        (OldSide::Held(old), NewSide::Copy(new)) if old == new => Step::SignArrived,
        // half a copy can be from an earlier hold too: it is made again as a whole
        (OldSide::Held(_) | OldSide::Gone, NewSide::Part | NewSide::Copy(_) | NewSide::Open(_)) => {
            Step::DiscardCopy
        }
    }
}

/// The map says that the account stays, and the operator called the move off.
fn called_off(seen: &Seen) -> Step {
    match (seen.old, seen.new) {
        // people wait for this one
        (OldSide::Held(_), _) => Step::Release,
        (OldSide::Open | OldSide::Gone, NewSide::Nothing) => Step::Cancelled,
        (OldSide::Open | OldSide::Gone, NewSide::Part | NewSide::Copy(_) | NewSide::Open(_)) => {
            Step::DiscardCopy
        }
    }
}

/// The map says that the account is in the new group.
fn arrived(seen: &Seen) -> Result<Step, MoveError> {
    if seen.old == OldSide::Open {
        return Err(MoveError::BothOpen);
    }
    let since = match seen.new {
        NewSide::Nothing | NewSide::Part => return Err(MoveError::NewGroupIsEmpty),
        NewSide::Copy(_) => return Ok(Step::OpenNew),
        NewSide::Open(since) => since,
    };
    if seen.old == OldSide::Gone {
        return Ok(Step::Done);
    }
    let until = since.plus_days(COPY_KEPT).ok_or(MoveError::NoSuchDay)?;
    Ok(if seen.today < until {
        Step::WaitUntil(until)
    } else {
        Step::DeleteOld
    })
}

/// Why a move does not begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum NotStarted {
    #[error("this account is moving already")]
    AlreadyMoving,
    #[error("the account is in this group already")]
    SameGroup,
    #[error("the map has no group {0}")]
    UnknownGroup(MetaGroupId),
    /// It is about to be deleted, or lies in the archive.
    #[error("an account that is {0:?} does not move")]
    NotNow(AccountState),
    #[error("{most} accounts are moving already", most = MAX_OPEN_MOVES)]
    TooMany,
}

/// Why a move is not called off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum NotCancelled {
    #[error("this account is not moving")]
    NotMoving,
    /// The new group may have writes that the old one does not know. Only another move leads back.
    #[error("the account is in the new group already")]
    TooLate,
}

/// The moves that have begun and are not over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveBook {
    open: BTreeMap<AccountId, MoveOrder>,
}

impl MoveBook {
    #[must_use]
    pub fn new() -> MoveBook {
        MoveBook::default()
    }

    /// Notes a new move of an account that is in `state`, in a cluster with these groups.
    pub fn start(
        &mut self,
        order: MoveOrder,
        state: AccountState,
        groups: &[MetaGroupId],
    ) -> Result<(), NotStarted> {
        if self.open.contains_key(&order.account) {
            return Err(NotStarted::AlreadyMoving);
        }
        if order.from == order.to {
            return Err(NotStarted::SameGroup);
        }
        for group in [order.from, order.to] {
            if !groups.contains(&group) {
                return Err(NotStarted::UnknownGroup(group));
            }
        }
        match state {
            AccountState::Writable | AccountState::ReadOnly | AccountState::Locked => {}
            AccountState::Deleting | AccountState::Archived => {
                return Err(NotStarted::NotNow(state));
            }
        }
        if self.open.len() >= MAX_OPEN_MOVES {
            return Err(NotStarted::TooMany);
        }
        self.open.insert(order.account, order);
        Ok(())
    }

    /// Notes that a move is to be called off. `map` is what the newest map says about the account.
    pub fn cancel(&mut self, account: &AccountId, map: MapSays) -> Result<MoveOrder, NotCancelled> {
        let order = self.open.get_mut(account).ok_or(NotCancelled::NotMoving)?;
        if map == MapSays::In(order.to) {
            return Err(NotCancelled::TooLate);
        }
        order.wish = Wish::Cancel;
        Ok(*order)
    }

    /// Takes a move out of the book once `step` says that it is over.
    pub fn after(&mut self, account: &AccountId, step: &Step) {
        match step {
            Step::Done | Step::Cancelled => {
                self.open.remove(account);
            }
            Step::SignMoving
            | Step::Hold
            | Step::Copy
            | Step::DiscardCopy
            | Step::SignArrived
            | Step::OpenNew
            | Step::WaitUntil(_)
            | Step::DeleteOld
            | Step::SignStaying
            | Step::Release => {}
        }
    }

    /// The moves in the book. While there is one, no filter for the weekly sweep is made ([`crate::bloom::union`]).
    pub fn open(&self) -> impl Iterator<Item = &MoveOrder> {
        self.open.values()
    }
}
