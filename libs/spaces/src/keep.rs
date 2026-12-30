//! How long a space keeps what was replaced or deleted, and which lock a new object gets: the order
//! `keep_set` of the member list (planning/architecture.md section 5.8 "Durability: retention, locks,
//! residency, integrity").
//!
//! It stands in the member list because it is true for everybody in the space. A lock on one object, or a
//! hold that a lawyer asked for, stands in the log of orders and not here.
//!
//! Not to be confused with [`crate::HistoryMode`], which says how much a newcomer may read.

use core::num::NonZeroU16;

/// The most days of a lock and of a history: ten years. Without an end a thief who manages a space for a
/// minute could lock its files for a hundred years, and the company would pay for them.
const DAYS_MOST: u16 = 3_650;

/// The fewest days for which a space keeps what was deleted.
const HISTORY_LEAST: u16 = 14;

/// For how many days a space keeps what was replaced or deleted: 14 to 3,650.
///
/// Implements planning/architecture.md section 5.8 (retention).
///
/// Caller: `Keep::History`, `AccountView::keeps`; the purge of the node (SYNC-APPLY).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HistoryDays(u16);

impl HistoryDays {
    /// The fewest days.
    pub const LEAST: HistoryDays = HistoryDays(HISTORY_LEAST);
    /// The most days.
    pub const MOST: HistoryDays = HistoryDays(DAYS_MOST);

    /// So many days; `None` outside of 14 to 3,650.
    pub const fn new(days: u16) -> Option<HistoryDays> {
        if days < HISTORY_LEAST || days > DAYS_MOST {
            None
        } else {
            Some(HistoryDays(days))
        }
    }

    /// The number of days.
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// The days of a lock: 1 to 3,650.
///
/// Implements planning/architecture.md section 5.8 (locks).
///
/// Caller: `LockRule`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LockDays(NonZeroU16);

impl LockDays {
    /// So many days; `None` for 0 and for more than 3,650.
    pub const fn new(days: u16) -> Option<LockDays> {
        match NonZeroU16::new(days) {
            Some(some) if days <= DAYS_MOST => Some(LockDays(some)),
            Some(_) | None => None,
        }
    }

    /// The number of days.
    pub const fn get(self) -> u16 {
        self.0.get()
    }
}

/// The lock that every new object of a space gets. The order of the values is the order of their strength.
///
/// Implements planning/architecture.md section 5.8 (locks: governance and compliance).
///
/// Caller: `Keep::NewObjects`; the node when it writes an object (SYNC-APPLY).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LockRule {
    /// No lock.
    #[default]
    None,
    /// Nobody deletes the object for so many days, except somebody whom the policy allows to.
    Governance {
        /// The days.
        days: LockDays,
    },
    /// Nobody at all deletes it for so many days, the operator included.
    Compliance {
        /// The days.
        days: LockDays,
    },
}

/// What the order `keep_set` sets: one of two things that hold for the whole space.
///
/// Implements planning/architecture.md section 5.8 (retention, locks).
///
/// Caller: `SpaceOp::Keep`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Keep {
    /// How long old versions and deleted files stay.
    History {
        /// The days.
        days: HistoryDays,
    },
    /// The lock of every object that is written from now on.
    NewObjects {
        /// The lock.
        rule: LockRule,
    },
}
