//! Orders (RF18, classes K16 and K21): a signed row that makes one party act once (a restore
//! request, the archive's release knob, a bucket move, a desired release). Three facts hold for
//! every order, and each was false somewhere: the order says how long it is valid; only the
//! executor judges that, on its own clock, and a stamp from the future is never fresh; and the
//! executor's memory of what it already did outlives the order's validity, or a replay after the
//! memory is gone does it again (REVIEW28 B3-1: a restore request put back to `queued` after the
//! answers kept under its request ids were forgotten rolled a bucket back a second time).
//!
//! This module is the one place that compares them. [`ledger_covers`] is `const`, so each kind of
//! order in [`ORDERS`] is asserted against its executor's memory when the crate compiles.

use crate::units::{Clock, Secs, UnixSecs};

/// How long an order is valid, on one clock: the executor's own. The signer never compares two
/// clocks; an order's stamp that comes from another clock is named into the executor's with
/// [`UnixSecs::on`] at one visible place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Validity<C: Clock> {
    pub issued_at: UnixSecs<C>,
    pub valid_until: UnixSecs<C>,
}

impl<C: Clock> Validity<C> {
    /// An order issued at `issued_at` that is valid for `max_age`.
    #[must_use]
    pub const fn new(issued_at: UnixSecs<C>, max_age: Secs) -> Validity<C> {
        Validity {
            issued_at,
            valid_until: issued_at.plus(max_age),
        }
    }
}

/// Why an order is not valid now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expired {
    /// It was issued after `now`: a clock that is wrong somewhere. Never fresh, never executed.
    FromTheFuture,
    /// Its validity ended this long ago.
    Past { by: Secs },
}

/// Whether the executor may act on the order at `now` (its own clock): from the moment it was
/// issued through its `valid_until`, both included.
///
/// # Errors
///
/// [`Expired::FromTheFuture`] or [`Expired::Past`].
pub fn check<C: Clock>(v: &Validity<C>, now: UnixSecs<C>) -> Result<(), Expired> {
    if now < v.issued_at {
        return Err(Expired::FromTheFuture);
    }
    if now > v.valid_until {
        return Err(Expired::Past {
            by: now.distance(v.valid_until),
        });
    }
    Ok(())
}

/// Whether the executor's `memory` of what it did outlives an order's `validity`: strictly, so no
/// moment exists at which the order is still valid and its answer is already forgotten.
#[must_use]
pub const fn ledger_covers(validity: Secs, memory: Secs) -> bool {
    validity.get() < memory.get()
}

/// One kind of order: how long it is valid, and how long its executor remembers.
#[derive(Debug, Clone, Copy)]
pub struct OrderKind {
    pub name: &'static str,
    /// How long after it was issued the executor may still act on it.
    pub validity: Secs,
    /// How long the executor keeps the answer to what it did.
    pub memory: Secs,
    /// Where else the same number is written down, if anywhere (a copy needs a test that both
    /// agree, or goes: the `order_tests` do that).
    pub twin: Option<&'static str>,
}

/// How long the meta database keeps the answer under a request id (`RaftRequest::Proposed`): the
/// leader's memory of a restore request's pages.
pub const REQUEST_MEMORY: Secs = crate::raft::REQUEST_TTL_SECS;

/// A restore request older than this is not proposed (REVIEW28 B3-1): a day short of the memory
/// above, for the clocks of the token server and the leader.
pub const RESTORE_MAX_AGE: Secs = REQUEST_MEMORY.saturating_sub(Secs::hours(24));

/// Every kind of order the system executes, with the validity its executor enforces and the
/// memory that must outlive it. A new kind of order is a new row, or it has no validity.
pub const ORDERS: &[OrderKind] = &[OrderKind {
    name: "restore",
    validity: RESTORE_MAX_AGE,
    memory: REQUEST_MEMORY,
    twin: Some("iso/crates/azinit/src/s3d/repair.rs: RESTORE_MAX_AGE"),
}];

// each kind's memory outlives its validity: a compile error otherwise
const _: () = {
    let mut i = 0;
    while i < ORDERS.len() {
        assert!(ledger_covers(ORDERS[i].validity, ORDERS[i].memory));
        i += 1;
    }
};

#[cfg(test)]
#[path = "tests/order_tests.rs"]
mod tests;
