//! owned by lane W1-S13a
//!
//! The payments service's entitlements: the ledger of each account's paid period and plan, the entitlement drafts it
//! issues, signing with the payments key, the outbox that submits them with retry, the daily pass that lapses unpaid
//! accounts, and the re-submission after a restore (planning/architecture.md 1.2 rule 7 "entitlements: the payments
//! key", 2.4 "Entitlements come in signed", 2.17 "What a restore re-anchors", 4.1 "Flows across databases", 5.11
//! "Entitlement v2"; build unit S13, lane W1-S13a).
//!
//! Today a paid period lives in the token server's `drives` row, MAC'd by a token master. In the target the account's
//! period lives in the payments service's own `accounts` database and the ONLY thing the storage cluster learns is a
//! signed entitlement. Everything the money flows must do to keep the registry right is therefore one small, strict,
//! crash-safe component, which this crate is, as pure logic: no database, no HTTP, no clock and no randomness (each is
//! a parameter or a trait).
//!
//! - [`ledger`](Ledger): events in ([`Event`]: a period granted, a period reduced by a refund or a chargeback, a tier
//!   change, an invite), [`EntitlementDraft`]s out, once-only by [`Source`], the version exactly the previous one + 1.
//! - [`daily_pass`]: "a period ends unpaid, a downgrade": one bounded page of accounts at a time.
//! - [`sign`] and [`verify_signed`]: the draft's canonical bytes ([`Canon`]) under the domain
//!   `azlin-entitlement-v2`, with the payments key ([`azlin_keycert::KeySigner`]); only a payments key the map key
//!   vouches for verifies ([`azlin_keycert::Directory`]).
//! - [`Outbox`]: submit over the protocol ([`Sink`]), retry with bounded, jittered backoff, coalesce to the latest
//!   version per account, never lose an entitlement across a crash, submit again after a restore
//!   ([`Outbox::resubmit_since`]).
//! - [`hand_over`] and [`settle_fast_forwards`]: the order of the steps, written once.
//! - the seams of the integration unit S13-INT-3: [`AccountStore`] and [`OutboxStore`] (SQL over the `accounts`
//!   database; [`conformance`] and [`outbox_conformance`] are the suites they must pass), [`PlanBook`] (over the signed
//!   price ladder), [`Sink`] (the `azlin/1` client's `entitlement_put`), [`Jitter`] (the service's entropy), [`Canon`]
//!   (S9e's canonical claim bytes at N24).
//!
//! It never touches a payer (D37): no type here has an email, a name, an address, a payment reference or a provider id;
//! an [`EventId`] is a hash of a once-only key, never of a person.
//!
//! Where the brief and the plan are unclear the code takes the provisional answer and the drift register says so
//! (`notes/audits/closeout-2026-11/delta/W1S13A.tsv`, rows `X-DELTA-W1S13A-n`, cited at the code they change).

#![forbid(unsafe_code)]
// no panic in production code (the payments service and AzCtl run it); tests may unwrap
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]

mod daily;
mod draft;
mod ids;
mod ledger;
mod outbox;
mod plan;
mod service;
mod sign;
#[cfg(test)]
mod sim;
mod store;
#[cfg(test)]
mod tests;

pub use daily::{daily_pass, DailyPage, Skipped};
pub use draft::{state_at, DraftError, EntState, EntitlementDraft};
pub use ids::{AccountId, Day, EventId, IdError, TierId, MAX_TIER_ID};
pub use ledger::{Applied, Effect, Event, Ledger, LedgerError, Source, SourceKind, CAS_TRIES};
pub use outbox::{
    backoff, outbox_conformance, DrainReport, Enqueued, FastForward, Jitter, MemOutbox, Next,
    Outbox, OutboxConfig, OutboxError, OutboxStore, Queued, RefusalCode, RefusalCodeError,
    ServiceTime, Sink, SinkAnswer, SinkError, ENTITLEMENT_CONFLICT, MAX_DUE_BATCH,
    MAX_JITTER_PERCENT, MAX_REFUSAL_CODE, RESUBMIT_SCAN_MAX,
};
pub use plan::{
    Features, Kind, PlanBook, PlanError, PlanFacts, PlanTable, RegionId, Regions, KNOWN_FEATURES,
    MAX_FEATURES, MAX_FEATURE_NAME, MAX_PLANS, MAX_REGIONS,
};
pub use service::{
    hand_over, settle_fast_forwards, HandOverError, HandedOver, SettleError, SettleFailure, Settled,
};
pub use sign::{
    sign, verify_signed, Canon, CanonError, ProvisionalCanon, SignError, SignedEntitlement,
    ENTITLEMENT_DOMAIN, MAX_SIGNED,
};
pub use store::{
    conformance, AccountState, AccountStore, DuePage, MemStore, PageToken, PendingReversals,
    SeenIds, StateError, StoreError, Violation, MAX_PAGE, MAX_PENDING, MAX_SEEN,
};
