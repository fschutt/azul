//! What a device hears while it `watch`es, and how one that slept hears what it missed.
//!
//! ```text
//!  the log of the group ──► meta.db ──► Feed::round, ten times a second ──► a mark for each connection
//!                              │                                                      │
//!                              └──────── rows::page: what happened there ◄──── native/watch.rs ──► the device
//! ```
//!
//! No change is kept in memory. A round only marks "something is new in this space" for the connections that
//! want to hear of it, and each of them then reads from meta.db what that is, by the place up to which it was
//! told. So a server that starts again has lost no change, a device that slept reads on from its place in the
//! same way, and a connection that takes its news slowly costs one mark for each space, however much
//! happens there.
//!
//! Two kinds of changes are read:
//!
//! - *Objects.* The version of an object is the number of its entry in the log. A pack, and a file that came in
//!   through a file request, are found in the table of the objects itself, and whoever writes one has to tell
//!   nobody.
//! - *What the registry says*: a space has a new head or a new key, a device was taken out. Such an event is one
//!   row of the table `feed`, written in the transaction of its entry ([`rows::write`]). Most of them follow from
//!   the rows that an order writes (`azlin_registry::events::from_changes`), so no order can forget them.
//!
//! # The place
//!
//! Every piece of news names a [`Position`](azlin_wire::verbs::Position): everything up to there was told. It is the
//! only thing that a device keeps, so it never runs ahead. As long as one change has not gone out, it stays
//! before that change ([`hub`]). When the server cannot say what happened since a place, it says "read
//! everything again" and never "no changes" ([`Begins`]).
//!
//! | file | what |
//! |---|---|
//! | [`hub`] | the connections, their marks, the limits |
//! | [`rows`] | the table, and the questions to meta.db |
//! | [`source`] | where the hub reads: the copy of this server |
//! | [`compare`] | which parts of two lists of spaces are not the same |

use azlin_regbase::{AccountId, SpaceId};

pub mod compare;
pub mod hub;
pub mod rows;
pub mod source;

#[cfg(test)]
#[path = "test_source.rs"]
pub(crate) mod test_source;

pub use hub::{Begins, Due, Ear, Feed, LetGo, NoEar, Room, Taken, Woken};

/// Where something happened. An account comes before a space, so what an account hears goes out first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// It is about people, devices, keys or rules.
    Account(AccountId),
    Space(SpaceId),
}

/// What kind of change happened in a scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The space has a new head.
    Head,
    /// The table `feed` has another new row about it.
    Rows,
    /// A file came in through a file request.
    Drops,
    /// Somebody waits for a sealed key.
    Awaited,
}

impl Part {
    const fn bit(self) -> u8 {
        match self {
            Part::Head => 1,
            Part::Rows => 2,
            Part::Drops => 4,
            Part::Awaited => 8,
        }
    }
}

/// A set of [`Part`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts(u8);

impl Parts {
    pub const NONE: Parts = Parts(0);
    pub const ALL: Parts = Parts(1 | 2 | 4 | 8);

    #[must_use]
    pub const fn of(part: Part) -> Parts {
        Parts(part.bit())
    }

    #[must_use]
    pub const fn has(self, part: Part) -> bool {
        self.0 & part.bit() != 0
    }

    #[must_use]
    pub const fn with(self, other: Parts) -> Parts {
        Parts(self.0 | other.0)
    }

    #[must_use]
    pub const fn and(self, other: Parts) -> Parts {
        Parts(self.0 & other.0)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether `other` has a part that this one does not have.
    #[must_use]
    pub const fn lacks_of(self, other: Parts) -> bool {
        other.0 & !self.0 != 0
    }
}
