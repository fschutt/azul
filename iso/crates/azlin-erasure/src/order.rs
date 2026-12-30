//! The signed order without which no account is erased (planning/architecture.md section 5.17 step 1).
//!
//! The owner signs `account_delete` in the team log, or the admins together, each with a passkey. The order waits 14 days. In that time one
//! owner, one admin or the paper code can stop it. After that the team log says that the account may be erased, and [`due_order`] makes a
//! [`DueOrder`] of it. An account goes only with this value, and no other code can make one. (An account that came back with a restored copy
//! goes a second time by its line in the journal, see [`crate::begin_again`].)
//!
//! ```compile_fail,E0451
//! use azlin_erasure::DueOrder;
//! use azlin_regbase::{AccountId, LeaderTime, Place};
//!
//! fn unpaid(account: AccountId, order: Place, since: LeaderTime) -> DueOrder {
//!     DueOrder { account, order, since }
//! }
//! ```
//!
//! The same names compile where the value is only used:
//!
//! ```
//! use azlin_erasure::DueOrder;
//! use azlin_regbase::{AccountId, LeaderTime, Place};
//!
//! fn shown(due: &DueOrder) -> (AccountId, Place, LeaderTime) {
//!     (due.account(), due.order(), due.since())
//! }
//! # let _ = shown;
//! ```
//!
//! Example: a payment does not arrive for a year. The account is read-only, and it stays that way: there is no order in its team log, so
//! no [`DueOrder`], so no server can erase it.

use azlin_regbase::{AccountId, LeaderTime, Place};
use azlin_teamlog::{MayBeErased, Op, TeamState, Waiting};

/// An order to delete one account, and its 14 days are over. Only [`due_order`] makes it.
#[derive(Debug, PartialEq, Eq)]
pub struct DueOrder {
    account: AccountId,
    order: Place,
    since: LeaderTime,
}

azlin_proto::witness!(DueOrder);

impl DueOrder {
    /// The account.
    #[must_use]
    pub const fn account(&self) -> AccountId {
        self.account
    }

    /// The entry of the team log.
    #[must_use]
    pub const fn order(&self) -> Place {
        self.order
    }

    /// When the 14 days were over.
    #[must_use]
    pub const fn since(&self) -> LeaderTime {
        self.since
    }
}

/// Why an account is not erased.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotDue {
    /// Nobody asked for it, or somebody stopped it.
    #[error("no order to delete this account")]
    NoOrder,
    /// Somebody asked for it, and it can still be stopped.
    #[error("the order counts from second {} on", .until.as_secs())]
    Waits {
        /// When it counts.
        until: LeaderTime,
    },
    /// The 14 days are over, and the team log does not count the order yet. The next tick of the group does that, or finds out that the order
    /// does not count any more.
    #[error("the team log does not count the order yet")]
    NotCountedYet,
}

/// The order that is due at `now`. `team` is the checked team log of the account, `now` the time in the entry of the metadata log.
///
/// # Errors
///
/// [`NotDue`]. The account stays as it is.
pub fn due_order(team: &TeamState, now: LeaderTime) -> Result<DueOrder, NotDue> {
    let counts = team
        .may_be_erased()
        .map(|proof: MayBeErased| (proof.by(), proof.at()));
    due_in(team.account(), counts, team.waiting(), now)
}

/// The same for what a team log says: the order that counts, and the list of those that wait.
pub(crate) fn due_in<'a>(
    account: AccountId,
    counts: Option<(Place, LeaderTime)>,
    mut waiting: impl Iterator<Item = &'a Waiting>,
    now: LeaderTime,
) -> Result<DueOrder, NotDue> {
    match counts {
        // The state that says so was made with a later time than this entry has.
        Some((_, since)) if since > now => Err(NotDue::Waits { until: since }),
        Some((order, since)) => Ok(DueOrder {
            account,
            order,
            since,
        }),
        None => Err(
            match waiting.find(|order| order.order == Op::AccountDelete) {
                None => NotDue::NoOrder,
                Some(order) if order.counts_from > now => NotDue::Waits {
                    until: order.counts_from,
                },
                Some(_) => NotDue::NotCountedYet,
            },
        ),
    }
}

#[cfg(test)]
#[path = "order_test.rs"]
mod tests;
