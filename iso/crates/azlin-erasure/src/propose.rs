//! What the leader of the metadata group does before it writes a step into the log.
//!
//! What is due depends on the time: the 14 days of an order, the end of a lock. With a wrong clock ten years of a lock are over in a second.
//! So the leader asks the time servers and the other voters first (`azlin_timeguard::mass_deletion_gate`), and [`propose`] takes the permit
//! that it gets from them. There is no other way to a [`Proposal`]:
//!
//! ```compile_fail,E0451
//! use azlin_erasure::{Command, Proposal};
//!
//! fn without_a_permit(command: Command) -> Proposal {
//!     Proposal { command }
//! }
//! ```
//!
//! The same names compile where a proposal is only sent:
//!
//! ```
//! use azlin_erasure::{Command, Proposal};
//!
//! fn sent(proposal: Proposal) -> Command {
//!     proposal.command()
//! }
//! # let _ = sent;
//! ```
//!
//! The other servers check the order again when they apply the entry ([`crate::begin`] takes a [`DueOrder`] too). A leader that somebody has
//! hacked can therefore write such an entry, and no server erases an account whose owner did not ask for it.

use azlin_regbase::{AccountId, Place};
use azlin_timeguard::mass::PermitSays;
use azlin_timeguard::{MassKind, MassPermit, SteadyTime};

use crate::order::DueOrder;
use crate::steps::Erasing;

/// What stands in the entry of the metadata log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The deletion of an account begins.
    Begin {
        /// The account.
        account: AccountId,
        /// The order in its team log.
        order: Place,
    },
    /// The next step.
    GoOn {
        /// The account.
        account: AccountId,
    },
}

impl Command {
    /// Whose account goes.
    #[must_use]
    pub const fn account(&self) -> AccountId {
        match self {
            Command::Begin { account, .. } | Command::GoOn { account } => *account,
        }
    }
}

/// What the leader wants to do.
#[derive(Clone, Copy, Debug)]
pub enum Ask<'a> {
    /// Begin with this order.
    Begin(&'a DueOrder),
    /// Go on with this deletion.
    GoOn(&'a Erasing),
}

/// A command for which the clocks were asked. Only [`propose`] makes it.
#[derive(Debug, PartialEq, Eq)]
pub struct Proposal {
    command: Command,
}

azlin_proto::witness!(Proposal);

impl Proposal {
    /// The command, for the entry.
    #[must_use]
    pub const fn command(&self) -> Command {
        self.command
    }
}

/// Why the leader waits. It asks the clocks again at its next tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotProposed {
    /// The permit is for the deletion of something else.
    #[error("the permit is for another deletion")]
    OtherPermit(MassKind),
    /// The permit is some minutes old.
    #[error("the permit is too old")]
    PermitTooOld,
}

/// The command for `ask`, when the clocks were asked for the deletion of an account just now.
///
/// # Errors
///
/// [`NotProposed`].
pub fn propose(
    ask: Ask<'_>,
    permit: &MassPermit,
    now: SteadyTime,
) -> Result<Proposal, NotProposed> {
    match permit.kind() {
        MassKind::AccountErase => {}
        other @ (MassKind::Purge | MassKind::LiveSetSweep | MassKind::LongDeleteQueue) => {
            return Err(NotProposed::OtherPermit(other));
        }
    }
    match permit.at(now) {
        PermitSays::Good => {}
        PermitSays::TooOld => return Err(NotProposed::PermitTooOld),
    }
    let command = match ask {
        Ask::Begin(due) => Command::Begin {
            account: due.account(),
            order: due.order(),
        },
        Ask::GoOn(erasing) => Command::GoOn {
            account: erasing.account,
        },
    };
    Ok(Proposal { command })
}

#[cfg(test)]
#[path = "propose_test.rs"]
mod tests;
