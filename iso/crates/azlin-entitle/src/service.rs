//! The order of the steps, written once: sign, queue, mark handed over (planning/architecture.md 4.1 "in steps that are
//! harmless to repeat ... a flow that stops halfway resumes from its source"; build unit S13, lane W1-S13a).
//!
//! An event moves through five steps: the ledger applies it (the version is allocated by the store's compare-and-set),
//! the draft is signed, the signed entitlement is queued, the ledger marks the version handed over, the outbox
//! submits it and the registry answers. A crash may stop between any two of them (N17). What makes every cut harmless:
//!
//! - the version is allocated BEFORE anything is signed, by the only writer that may (the store's compare-and-set), so
//!   two drafts never share a version;
//! - until the mark, the draft is OWED: a repeat of the event, [`daily_pass`](crate::daily_pass) and
//!   [`Ledger::fast_forward`](crate::Ledger::fast_forward) return it again, byte for byte the same (the stored issue
//!   day), and [`Outbox::enqueue`] collapses the repeat;
//! - the queue is durable and an item leaves it only when the registry has answered for exactly that version.
//!
//! [`hand_over`] is steps two to four in the one order that holds; an integration that signs and queues by itself can
//! get the order wrong (mark before queue loses a draft). [`settle_fast_forwards`] does the same for the answers of
//! [`Outbox::drain_once`] that ask the ledger to move its version.

use azlin_keycert::KeySigner;

use crate::draft::EntitlementDraft;
use crate::ids::{AccountId, Day};
use crate::ledger::{Ledger, LedgerError};
use crate::outbox::{Enqueued, FastForward, Outbox, OutboxError, OutboxStore, ServiceTime};
use crate::plan::PlanBook;
use crate::sign::{sign, Canon, SignError};
use crate::store::AccountStore;

/// Why a draft was not handed over.
///
/// Seam: first caller is S13-INT-3's service loop, which leaves the draft owed and tries again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HandOverError {
    /// The draft was not signed: nothing was queued, the draft stays owed.
    #[error("the draft was not signed: {0}")]
    Sign(#[from] SignError),
    /// The signed entitlement was not queued: the draft stays owed.
    #[error("the entitlement was not queued: {0}")]
    Outbox(#[from] OutboxError),
}

/// What [`hand_over`] did: how the outbox took the entitlement, and whether the ledger's mark was written. A mark that
/// failed leaves the draft owed (harmless: it is issued again and collapsed), so it is reported and not an error.
///
/// Seam: first caller is S13-INT-3's service loop, which logs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandedOver {
    /// How the outbox took the entitlement.
    pub enqueued: Enqueued,
    /// Whether the version is marked handed over.
    pub marked: Result<(), LedgerError>,
}

/// Signs `draft`, queues it and marks its version handed over, in that order.
///
/// # Errors
///
/// [`HandOverError`]: the draft was not signed or not queued; in both cases nothing was marked and the draft is still
/// owed.
///
/// Seam: first caller is S13-INT-3's service loop (for the drafts of [`Ledger::apply`], the daily pass and
/// [`settle_fast_forwards`]) and AzCtl's `account invite`.
pub fn hand_over<S: AccountStore, P: PlanBook + ?Sized, O: OutboxStore>(
    ledger: &mut Ledger<'_, S, P>,
    outbox: &mut Outbox<O>,
    canon: &dyn Canon,
    signer: &dyn KeySigner,
    now: ServiceTime,
    draft: &EntitlementDraft,
) -> Result<HandedOver, HandOverError> {
    let signed = sign(draft, canon, signer)?;
    let enqueued = outbox.enqueue(now, signed)?;
    let marked = ledger.handed_over(&draft.account, draft.version);
    Ok(HandedOver { enqueued, marked })
}

/// Why a fast-forward could not be settled.
///
/// Seam: first caller is S13-INT-3's service loop (through [`Settled::failed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SettleError {
    /// The ledger could not move its version.
    #[error("the ledger could not move its version: {0}")]
    Ledger(#[from] LedgerError),
    /// The new entitlement was not handed over.
    #[error("the new entitlement was not handed over: {0}")]
    HandOver(#[from] HandOverError),
}

/// One fast-forward that could not be settled, and why.
///
/// Seam: first caller is S13-INT-3's service loop, which pages on a non-empty list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettleFailure {
    /// The account.
    pub account: AccountId,
    /// Why its fast-forward was not settled.
    pub why: SettleError,
}

/// What [`settle_fast_forwards`] did.
///
/// Seam: first caller is S13-INT-3's service loop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settled {
    /// How many new entitlements were handed over.
    pub handed: usize,
    /// The requests that could not be settled.
    pub failed: Vec<SettleFailure>,
}

/// Settles what [`Outbox::drain_once`] reported as `fast_forward`: for each request the ledger moves its version past
/// what the registry holds (N15) and the new entitlement is handed over, which replaces the stale one in the queue.
/// EVERY request is tried: one that fails (an account whose tier the book lost) is listed in [`Settled::failed`] and the
/// others go on, so no request holds up the rest; the stale item of a failed one stays queued and asks again.
///
/// Seam: first caller is S13-INT-3's service loop, after each [`Outbox::drain_once`].
pub fn settle_fast_forwards<S: AccountStore, P: PlanBook + ?Sized, O: OutboxStore>(
    ledger: &mut Ledger<'_, S, P>,
    outbox: &mut Outbox<O>,
    canon: &dyn Canon,
    signer: &dyn KeySigner,
    now: ServiceTime,
    today: Day,
    requests: &[FastForward],
) -> Settled {
    let mut settled = Settled::default();
    for request in requests {
        let one = settle_one(ledger, outbox, canon, signer, now, today, request);
        match one {
            Ok(true) => settled.handed += 1,
            Ok(false) => {}
            Err(why) => settled.failed.push(SettleFailure {
                account: request.account,
                why,
            }),
        }
    }
    settled
}

/// One request of [`settle_fast_forwards`]: whether a new entitlement was handed over.
fn settle_one<S: AccountStore, P: PlanBook + ?Sized, O: OutboxStore>(
    ledger: &mut Ledger<'_, S, P>,
    outbox: &mut Outbox<O>,
    canon: &dyn Canon,
    signer: &dyn KeySigner,
    now: ServiceTime,
    today: Day,
    request: &FastForward,
) -> Result<bool, SettleError> {
    match ledger.fast_forward(&request.account, request.current, today)? {
        Some(draft) => {
            hand_over(ledger, outbox, canon, signer, now, &draft)?;
            Ok(true)
        }
        None => Ok(false),
    }
}
