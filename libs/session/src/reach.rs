//! Whether a server has read far enough for this device.
//!
//! Example: Bob was taken out of the team at 9:00. One server has had no connection to the others
//! since 8:55, so it still thinks that Bob belongs to the team. Anna's laptop has read the entry of
//! 9:00 already. It does not ask that server: its answers are from a time before the ones that Anna
//! has seen.

use azlin_regbase::{Beside, Place};

use crate::answer::Said;

/// What a server is good for, as far as the team log goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Reach {
    /// It has read at least as far as this device.
    FarEnough,
    /// It is behind. Another server may know more; this one is good again when it has caught up.
    Behind,
    /// It has another entry in the place that this device knows. Then the log has two histories, and
    /// one of them is false. The person has to hear that, and nothing is asked there.
    OtherHistory,
}

/// Whether a server that stands at `server` is good for a device that knows `known`.
///
/// `server` is what the server says in its answer to `hello`. When it says nothing there, it does not know
/// the account, and it is taken for one that is behind.
///
/// `known` is the [`further`] one of two places: the last entry that the device has read, and the one
/// that its credential names ([`Session::place`](crate::Session::place)).
pub fn reach(server: &Said<Place>, known: &Place) -> Reach {
    let Said::This(server) = server else {
        return Reach::Behind;
    };
    match server.beside(known) {
        Beside::Same | Beside::After | Beside::LaterRestore => Reach::FarEnough,
        Beside::Before | Beside::EarlierRestore => Reach::Behind,
        Beside::OtherHash => Reach::OtherHistory,
    }
}

/// The later one of two places of the same log. Of two that contradict each other it is `one`.
#[must_use]
pub fn further(one: Place, other: Place) -> Place {
    match one.beside(&other) {
        Beside::Same | Beside::After | Beside::LaterRestore | Beside::OtherHash => one,
        Beside::Before | Beside::EarlierRestore => other,
    }
}

#[cfg(test)]
#[path = "reach_test.rs"]
mod tests;
