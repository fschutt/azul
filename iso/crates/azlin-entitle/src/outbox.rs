//! The outbox: signed entitlements submitted to the account's metadata group with retry, coalesced to the latest
//! version per account, never lost across a crash, submitted again after a restore (planning/architecture.md 4.1 "the
//! entitlement's version (the higher wins)", "pages are never dropped", 2.17 "The payments service submits again every
//! entitlement it issued after the snapshot's time", 2.4 "payments down: new payments wait to be confirmed"; build
//! unit S13, lane W1-S13a).
//!
//! The registry applies the HIGHER version and answers the rest `Stale`, so an older version queued behind a newer one
//! is noise: the outbox keeps ONE item per account, the highest version (N12). The item is durable (the
//! [`OutboxStore`]) and is removed only when the registry has answered for exactly that version (N14); a failed or
//! lost submission is tried again with bounded, jittered exponential backoff (N13) and the same bytes (no re-signing,
//! no version bump: the signature is what the registry stores). The queue is bounded ([`OutboxConfig::max_items`]) and
//! a store failure is an error, never a silent drop (N19).
//!
//! The protocol is the caller's loop, written once in [`Outbox::drain_once`]: `due` -> [`Sink::put`] -> `report`. The
//! answers: `Applied` or `Stale { current == version }` complete the item; `Stale { current > version }` means the
//! registry holds a newer version than the ledger issued (the `accounts` database was restored): the outbox says
//! [`Next::FastForward`] and the ledger moves its version past it (N15); the same holds for a registry that holds this
//! version with OTHER bytes (the refusal [`ENTITLEMENT_CONFLICT`]: a restored `accounts` database issued a version
//! number the registry already has, drift row X-DELTA-W1S13A-24); every other refusal and an answer that contradicts
//! itself page at once; a transport failure retries and pages after [`OutboxConfig::max_attempts_before_page`] tries,
//! the item staying queued.

use std::collections::BTreeMap;

use azlin_proto::retry::Backoff;
use azlin_proto::units::{Secs, UnixSecs, WorkerClock};

use crate::draft::{state_at, EntitlementDraft};
use crate::ids::{AccountId, Day};
use crate::plan::PlanFacts;
use crate::sign::{Issued, Issuer};
use crate::store::{StoreError, Violation};

/// The clock of the payments service: its own, the Worker's marker kept for the type (a rename to `ServiceClock` in
/// azlin-proto is drift row X-DELTA-W1S13A-5; this alias is the one place that follows it).
///
/// Caller: every call of [`Outbox`] in this crate; S13-INT-3 passes the service's clock.
pub type ServiceTime = UnixSecs<WorkerClock>;

/// The most percent a [`Jitter`] may take off a delay.
///
/// Caller: [`backoff`] in this crate.
pub const MAX_JITTER_PERCENT: u8 = 40;

/// The most entitlements one [`Outbox::due`] call returns: a drain works in batches.
///
/// Caller: [`Outbox::due`] in this crate.
pub const MAX_DUE_BATCH: usize = 1_000;

/// The most entitlements [`Outbox::resubmit_since`] reads from its iterator: a stream that does not end is an error.
///
/// Caller: [`Outbox::resubmit_since`] in this crate.
pub const RESUBMIT_SCAN_MAX: usize = 10_000_000;

/// The time a re-submitted entitlement is due: the epoch, so it is due at once whatever the clock says.
const DUE_NOW: ServiceTime = UnixSecs::new(0);

/// The most bytes of a [`RefusalCode`].
///
/// Caller: [`RefusalCode::new`] in this crate.
pub const MAX_REFUSAL_CODE: usize = 48;

/// The registry's refusal word for "I hold this version with other bytes" (S9d, S9D-03:
/// `Conflict("entitlement_conflict")`). It is the one refusal that is not a page: the ledger issues the next version
/// ([`Next::FastForward`]). S13-INT-3 pins the word: a change of it breaks the recovery.
///
/// Caller: [`RefusalCode::is_entitlement_conflict`] in this crate.
pub const ENTITLEMENT_CONFLICT: &str = "entitlement_conflict";

/// Why a text is no [`RefusalCode`].
///
/// Seam: the error of [`RefusalCode::new`]; first caller is S13-INT-3's `Sink` over the `azlin/1` client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a refusal word is 1 to 48 bytes of lower-case letters, digits and '_'")]
pub struct RefusalCodeError;

/// The registry's word for why it refused an entitlement (S9d: `bad_entitlement`, `wrong_account`,
/// `issued_in_the_future`, `entitlement_conflict`). The word is kept for the page; only [`ENTITLEMENT_CONFLICT`] decides
/// anything here (the contract's status table is `azlin_contract::native`, which this crate's manifest does not reach:
/// drift row X-DELTA-W1S13A-18).
///
/// Seam: first caller is S13-INT-3's `Sink` over the `azlin/1` client (S6/S9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalCode(String);

/// Seam: first caller is S13-INT-3's `Sink`.
impl RefusalCode {
    /// The refusal word `word`.
    ///
    /// # Errors
    ///
    /// [`RefusalCodeError`] for an empty word, one over [`MAX_REFUSAL_CODE`] bytes or one with a byte outside lower-case
    /// letters, digits and `_`.
    pub fn new(word: &str) -> Result<RefusalCode, RefusalCodeError> {
        let plain = word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if word.is_empty() || word.len() > MAX_REFUSAL_CODE || !plain {
            return Err(RefusalCodeError);
        }
        Ok(RefusalCode(word.to_owned()))
    }

    /// The word.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the registry says it holds this version with other bytes ([`ENTITLEMENT_CONFLICT`]).
    #[must_use]
    pub fn is_entitlement_conflict(&self) -> bool {
        self.0 == ENTITLEMENT_CONFLICT
    }
}

/// What the registry answered to a submission (S9d `apply_entitlement`: applied, stale, refused).
///
/// Seam: first caller is S13-INT-3's `Sink` over the `azlin/1` client's `entitlement_put` (S6/S9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SinkAnswer {
    /// The registry applied it (or already held exactly these bytes).
    Applied,
    /// The registry holds version `current`, which is not lower than the submitted one.
    Stale {
        /// The version the registry holds.
        current: u64,
    },
    /// The registry refused it, with its reason.
    Refused(RefusalCode),
}

/// Why a submission has no answer. All of them are tried again with the same bytes.
///
/// Seam: first caller is S13-INT-3's `Sink`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SinkError {
    /// The answer was lost: the entitlement may or may not have been applied (N14).
    #[error("the answer was lost")]
    Lost,
    /// The registry could not be reached.
    #[error("the registry could not be reached")]
    Unavailable,
    /// The registry did not answer in time.
    #[error("the registry did not answer in time")]
    TimedOut,
}

/// Where a signed entitlement goes: the account's metadata group, through `entitlement_put` of the `azlin/1` protocol.
///
/// Seam: implemented over the protocol client by S13-INT-3 (S6/S9); the registry double of this crate's tests
/// implements it too. [`Outbox::drain_once`] is its caller.
pub trait Sink {
    /// Submits `entitlement`.
    ///
    /// # Errors
    ///
    /// [`SinkError`]: no answer.
    fn put(&mut self, entitlement: &Issued) -> Result<SinkAnswer, SinkError>;
}

/// A source of jitter for the backoff: the service's randomness, a seeded generator in a test. Nothing here draws
/// randomness itself.
///
/// Seam: first caller is S13-INT-3 (the service's entropy); tests pass a seeded one.
pub trait Jitter {
    /// How many percent to take off the next delay: 0 to [`MAX_JITTER_PERCENT`] (a larger answer is clamped).
    fn percent(&mut self) -> u8;
}

/// The outbox's limits and backoff (N13, N19).
///
/// Seam: first caller is [`Outbox::new`] in this crate; S13-INT-3 may set its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutboxConfig {
    /// The delay after the first failure (5 s).
    pub base: Secs,
    /// The longest delay (1 h): the delay doubles from `base` up to it.
    pub max: Secs,
    /// How many accounts the queue holds (100,000); the next is [`OutboxError::Full`].
    pub max_items: usize,
    /// After this many failed tries of one entitlement the answer is a page (12); the item stays queued.
    pub max_attempts_before_page: u32,
}

impl Default for OutboxConfig {
    fn default() -> OutboxConfig {
        OutboxConfig {
            base: Secs::new(5),
            max: Secs::hours(1),
            max_items: 100_000,
            max_attempts_before_page: 12,
        }
    }
}

/// Caller: [`Outbox::new`] in this crate.
impl OutboxConfig {
    /// Whether the limits make sense: a base of at least 1 s, a maximum not below it, room for one item, a threshold of
    /// at least 1.
    ///
    /// # Errors
    ///
    /// [`OutboxError::BadConfig`].
    pub fn validate(&self) -> Result<(), OutboxError> {
        if self.base.get() == 0
            || self.max < self.base
            || self.max_items == 0
            || self.max_attempts_before_page == 0
        {
            return Err(OutboxError::BadConfig);
        }
        Ok(())
    }
}

/// The delay before try number `attempts` (1: after the first failure): `base` doubling to `max` (the shared schedule
/// of `azlin_proto::retry`, one derivation for the node, `ctl` and the services), less up to [`MAX_JITTER_PERCENT`]
/// percent (`jitter_percent` is clamped): the cap is a hard bound, a delay is never over `max` (N13; drift row
/// X-DELTA-W1S13A-17: the jitter only SUBTRACTS).
///
/// Caller: [`Outbox::report`] in this crate.
#[must_use]
pub fn backoff(config: &OutboxConfig, attempts: u32, jitter_percent: u8) -> Secs {
    let schedule = Backoff::doubling(
        config.base.to_duration(),
        config.max.to_duration(),
        u32::MAX,
    );
    let delay = Secs::from_duration(schedule.after_failures(attempts.saturating_sub(1)));
    let percent = u64::from(jitter_percent.min(MAX_JITTER_PERCENT));
    let cut = delay.get().saturating_mul(percent) / 100;
    Secs::new(delay.get().saturating_sub(cut))
}

/// An entitlement in the queue and where its retries stand.
///
/// Seam: persisted by S13-INT-3's SQL [`OutboxStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queued {
    /// The entitlement.
    pub entitlement: Issued,
    /// How many times its submission failed since it was queued.
    pub attempts: u32,
    /// When it is due next.
    pub next_at: ServiceTime,
}

/// The durable queue behind the outbox: ONE item per account.
///
/// The contract, which [`outbox_conformance`] checks: `put` inserts or replaces the account's item; `remove` removes it
/// only when its version equals the one given; `due` lists the items with `next_at <= now`, soonest first (ties by
/// account id), at most `limit`; a failed call is an error, never an empty answer.
///
/// Seam: implemented over the `accounts` (or a sibling) database by S13-INT-3; [`MemOutbox`] is the in-memory one.
pub trait OutboxStore {
    /// The item of `account`.
    ///
    /// # Errors
    ///
    /// [`StoreError`]: the read failed.
    fn get(&self, account: &AccountId) -> Result<Option<Queued>, StoreError>;

    /// Stores `queued` as the account's item, replacing any.
    ///
    /// # Errors
    ///
    /// [`StoreError`]: the write failed.
    fn put(&mut self, queued: Queued) -> Result<(), StoreError>;

    /// Removes the account's item when its version is `version`; false when there was none of that version.
    ///
    /// # Errors
    ///
    /// [`StoreError`]: the write failed.
    fn remove(&mut self, account: &AccountId, version: u64) -> Result<bool, StoreError>;

    /// The items due at `now`, soonest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`StoreError`]: the read failed.
    fn due(&self, now: ServiceTime, limit: usize) -> Result<Vec<Queued>, StoreError>;

    /// How many items are queued.
    ///
    /// # Errors
    ///
    /// [`StoreError`]: the read failed.
    fn len(&self) -> Result<usize, StoreError>;

    /// Whether nothing is queued.
    ///
    /// # Errors
    ///
    /// [`StoreError`]: the read failed.
    fn is_empty(&self) -> Result<bool, StoreError> {
        Ok(self.len()? == 0)
    }
}

/// The in-memory [`OutboxStore`].
///
/// Seam: first caller is the tests of this crate and S13-INT-3's development stack.
#[derive(Debug, Clone, Default)]
pub struct MemOutbox {
    items: BTreeMap<AccountId, Queued>,
}

/// Seam: first caller is the tests of this crate and S13-INT-3's development stack.
impl MemOutbox {
    /// An empty queue.
    #[must_use]
    pub fn new() -> MemOutbox {
        MemOutbox::default()
    }
}

impl OutboxStore for MemOutbox {
    fn get(&self, account: &AccountId) -> Result<Option<Queued>, StoreError> {
        Ok(self.items.get(account).cloned())
    }

    fn put(&mut self, queued: Queued) -> Result<(), StoreError> {
        self.items.insert(queued.entitlement.account(), queued);
        Ok(())
    }

    fn remove(&mut self, account: &AccountId, version: u64) -> Result<bool, StoreError> {
        match self.items.get(account) {
            Some(have) if have.entitlement.version() == version => {
                self.items.remove(account);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn due(&self, now: ServiceTime, limit: usize) -> Result<Vec<Queued>, StoreError> {
        let mut due: Vec<&Queued> = self.items.values().filter(|q| q.next_at <= now).collect();
        due.sort_by_key(|q| (q.next_at, q.entitlement.account()));
        Ok(due.into_iter().take(limit).cloned().collect())
    }

    fn len(&self) -> Result<usize, StoreError> {
        Ok(self.items.len())
    }
}

/// What a call of [`Outbox::report`] says to do next.
///
/// Seam: first caller is [`Outbox::drain_once`] in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// The registry has the entitlement (or the item is gone or was replaced): nothing more for this submission.
    Done,
    /// The submission failed: it is due again at this time, with the same bytes.
    RetryAt(ServiceTime),
    /// The registry holds this version, higher than the one submitted (N15), or this very version with other bytes
    /// ([`ENTITLEMENT_CONFLICT`]; the number is then the submitted version): the ledger moves past it
    /// ([`Ledger::fast_forward`](crate::Ledger::fast_forward)) and the new entitlement replaces this one.
    FastForward(u64),
    /// A person has to look: too many failed tries, a refusal, or an answer that contradicts itself ("pages are never
    /// dropped", 4.1). The item stays queued and is tried again.
    Page(AccountId),
}

/// What [`Outbox::enqueue`] did.
///
/// Seam: first caller is [`hand_over`](crate::hand_over) in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enqueued {
    /// The account had no item: this one is queued.
    Queued,
    /// The account's item was a lower version: replaced (its retries start over).
    Replaced,
    /// The account's item is this very entitlement: kept as it is (its retries go on).
    AlreadyQueued,
    /// The account's item is a higher version: this one was dropped, and counted ([`Outbox::older_dropped`]).
    OlderDropped,
}

/// Why an outbox call failed. A store failure is `Store`, never a silent drop (N19).
///
/// Seam: first caller is S13-INT-3's service loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OutboxError {
    /// The store failed.
    #[error("the outbox store failed: {0}")]
    Store(#[from] StoreError),
    /// The queue holds `max_items` accounts: this one is not queued and the queue is unchanged.
    #[error("the outbox is full ({max_items} accounts)")]
    Full {
        /// The limit that was reached.
        max_items: usize,
    },
    /// The limits do not make sense ([`OutboxConfig::validate`]).
    #[error("the outbox limits do not make sense")]
    BadConfig,
    /// Two different entitlements with one version for one account: the queued one is kept and this is an alarm (the
    /// registry would answer the second with a conflict).
    #[error("two different entitlements with one version for one account")]
    SameVersionOtherBytes,
    /// A snapshot time before 1970 or past the last day that fits.
    #[error("the snapshot's time is no day")]
    BadSnapshot,
    /// The stream of entitlements to submit again did not end within [`RESUBMIT_SCAN_MAX`].
    #[error("the stream of entitlements to submit again did not end")]
    ScanTooLong,
}

/// One fast-forward the drain asks the ledger for.
///
/// Seam: first caller is [`settle_fast_forwards`](crate::settle_fast_forwards) in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastForward {
    /// The account.
    pub account: AccountId,
    /// The version the registry holds.
    pub current: u64,
}

/// What one [`Outbox::drain_once`] did.
///
/// Seam: first caller is S13-INT-3's service loop, which hands the fast-forwards to
/// [`settle_fast_forwards`](crate::settle_fast_forwards) and pages for `pages`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainReport {
    /// How many submissions were made.
    pub sent: usize,
    /// How many completed (the registry has them).
    pub done: usize,
    /// How many failed and wait for their retry.
    pub retry: usize,
    /// The registries that are ahead of the ledger.
    pub fast_forward: Vec<FastForward>,
    /// The accounts a person has to look at.
    pub pages: Vec<AccountId>,
}

/// The outbox: the protocol of submitting, over a durable store.
///
/// Seam: first caller is S13-INT-3's service loop (and AzCtl's `account invite`, which enqueues and drains once).
pub struct Outbox<O: OutboxStore> {
    store: O,
    config: OutboxConfig,
    older_dropped: u64,
}

impl<O: OutboxStore> std::fmt::Debug for Outbox<O> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Outbox")
            .field("config", &self.config)
            .field("older_dropped", &self.older_dropped)
            .finish_non_exhaustive()
    }
}

/// Seam: first caller of `new`, `enqueue`, `due`, `report`, `resubmit_since` and `drain_once` is S13-INT-3's service
/// loop (`enqueue` through [`hand_over`](crate::hand_over) in this crate, `due` and `report` through
/// [`Outbox::drain_once`], `resubmit_since` from the restore hook of S43); `store`, `store_mut`, `into_store`, `len`,
/// `is_empty` and `older_dropped` are read by AzCtl's capacity page and the service's logs.
impl<O: OutboxStore> Outbox<O> {
    /// An outbox over `store` with `config`.
    ///
    /// # Errors
    ///
    /// [`OutboxError::BadConfig`].
    pub fn new(store: O, config: OutboxConfig) -> Result<Outbox<O>, OutboxError> {
        config.validate()?;
        Ok(Outbox {
            store,
            config,
            older_dropped: 0,
        })
    }

    /// The store.
    pub fn store(&self) -> &O {
        &self.store
    }

    /// The store, to change: the tests' way to look at a queue the crash left.
    pub fn store_mut(&mut self) -> &mut O {
        &mut self.store
    }

    /// The store, given back.
    pub fn into_store(self) -> O {
        self.store
    }

    /// How many entitlements arrived after a newer one of their account and were dropped, since this outbox was made.
    #[must_use]
    pub fn older_dropped(&self) -> u64 {
        self.older_dropped
    }

    /// How many accounts are queued.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Store`].
    pub fn len(&self) -> Result<usize, OutboxError> {
        Ok(self.store.len()?)
    }

    /// Whether nothing is queued.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Store`].
    pub fn is_empty(&self) -> Result<bool, OutboxError> {
        Ok(self.store.is_empty()?)
    }

    /// Queues `entitlement`, due at `now`. Keeps only the highest version per account: a lower version arriving after a
    /// higher one is dropped and counted, not an error (N12); the same version is kept as it is.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Full`] when the account is new and the queue holds [`OutboxConfig::max_items`] accounts (the queue
    /// is unchanged), [`OutboxError::SameVersionOtherBytes`], [`OutboxError::Store`].
    pub fn enqueue(
        &mut self,
        now: ServiceTime,
        entitlement: Issued,
    ) -> Result<Enqueued, OutboxError> {
        let account = entitlement.account();
        match self.store.get(&account)? {
            Some(have) if have.entitlement.version() > entitlement.version() => {
                self.older_dropped = self.older_dropped.saturating_add(1);
                Ok(Enqueued::OlderDropped)
            }
            Some(have) if have.entitlement.version() == entitlement.version() => {
                if have.entitlement.says_the_same(&entitlement) {
                    Ok(Enqueued::AlreadyQueued)
                } else {
                    Err(OutboxError::SameVersionOtherBytes)
                }
            }
            Some(_) => {
                self.store.put(Queued {
                    entitlement,
                    attempts: 0,
                    next_at: now,
                })?;
                Ok(Enqueued::Replaced)
            }
            None => {
                if self.store.len()? >= self.config.max_items {
                    return Err(OutboxError::Full {
                        max_items: self.config.max_items,
                    });
                }
                self.store.put(Queued {
                    entitlement,
                    attempts: 0,
                    next_at: now,
                })?;
                Ok(Enqueued::Queued)
            }
        }
    }

    /// The entitlements due at `now`, soonest first, at most `limit` (and at most [`MAX_DUE_BATCH`]).
    ///
    /// # Errors
    ///
    /// [`OutboxError::Store`].
    pub fn due(&mut self, now: ServiceTime, limit: usize) -> Result<Vec<Issued>, OutboxError> {
        let limit = limit.min(MAX_DUE_BATCH);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let due = self.store.due(now, limit)?;
        Ok(due.into_iter().map(|q| q.entitlement).collect())
    }

    /// Puts the item back with one more failed try and its next time.
    fn reschedule(
        &mut self,
        now: ServiceTime,
        mut queued: Queued,
        jitter: &mut dyn Jitter,
    ) -> Result<(u32, ServiceTime), OutboxError> {
        let attempts = queued.attempts.saturating_add(1);
        let delay = backoff(&self.config, attempts, jitter.percent());
        let at = now.plus(delay);
        queued.attempts = attempts;
        queued.next_at = at;
        self.store.put(queued)?;
        Ok((attempts, at))
    }

    /// What the registry answered to the submission of `version` for `account` (or that it did not answer), and what to
    /// do next. The item is removed only when the registry has the version; every other answer keeps it, with its next
    /// time, and the same bytes (N14). An answer about a version that is no longer the queued one (it was replaced
    /// meanwhile) is [`Next::Done`]: the newer one has its own turn.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Store`].
    pub fn report(
        &mut self,
        now: ServiceTime,
        account: &AccountId,
        version: u64,
        answer: Result<SinkAnswer, SinkError>,
        jitter: &mut dyn Jitter,
    ) -> Result<Next, OutboxError> {
        let Some(queued) = self.store.get(account)? else {
            return Ok(Next::Done);
        };
        if queued.entitlement.version() != version {
            return Ok(Next::Done);
        }
        match answer {
            Ok(SinkAnswer::Applied) => {
                self.store.remove(account, version)?;
                Ok(Next::Done)
            }
            Ok(SinkAnswer::Stale { current }) if current == version => {
                self.store.remove(account, version)?;
                Ok(Next::Done)
            }
            Ok(SinkAnswer::Stale { current }) if current > version => {
                self.reschedule(now, queued, jitter)?;
                Ok(Next::FastForward(current))
            }
            Ok(SinkAnswer::Refused(code)) if code.is_entitlement_conflict() => {
                // the registry holds this version with other bytes: the next version carries the ledger's state
                self.reschedule(now, queued, jitter)?;
                Ok(Next::FastForward(version))
            }
            Ok(SinkAnswer::Stale { .. } | SinkAnswer::Refused(_)) => {
                // a registry that calls a version stale while holding a lower one contradicts itself; a refusal does not
                // pass by itself: a person looks, and the item stays
                self.reschedule(now, queued, jitter)?;
                Ok(Next::Page(*account))
            }
            Err(_) => {
                let (attempts, at) = self.reschedule(now, queued, jitter)?;
                if attempts >= self.config.max_attempts_before_page {
                    Ok(Next::Page(*account))
                } else {
                    Ok(Next::RetryAt(at))
                }
            }
        }
    }

    /// 2.17: "The payments service submits again every entitlement it issued after the snapshot's time." Queues, due at
    /// once, every entitlement of `all_latest` (the LATEST signed one of each account) issued on or after the snapshot's
    /// day: an entitlement has a day, not a moment, so the snapshot's own day is included (drift row X-DELTA-W1S13A-16).
    /// Idempotent: an entitlement already queued is kept. Returns how many were queued or replaced.
    ///
    /// # Errors
    ///
    /// [`OutboxError::BadSnapshot`], [`OutboxError::Full`] (what was queued stays; call again after draining),
    /// [`OutboxError::ScanTooLong`], [`OutboxError::Store`].
    pub fn resubmit_since(
        &mut self,
        snapshot: ServiceTime,
        all_latest: &mut dyn Iterator<Item = Issued>,
    ) -> Result<u64, OutboxError> {
        let Some(from) = Day::of(snapshot) else {
            return Err(OutboxError::BadSnapshot);
        };
        let mut queued = 0u64;
        let mut scanned = 0usize;
        for entitlement in all_latest {
            scanned += 1;
            if scanned > RESUBMIT_SCAN_MAX {
                return Err(OutboxError::ScanTooLong);
            }
            if entitlement.issued_at() < from {
                continue;
            }
            match self.enqueue(DUE_NOW, entitlement)? {
                Enqueued::Queued | Enqueued::Replaced => queued += 1,
                Enqueued::AlreadyQueued | Enqueued::OlderDropped => {}
            }
        }
        Ok(queued)
    }

    /// One round of the protocol: the entitlements due at `now` (at most `limit`) are submitted to `sink` and each answer
    /// is reported. The caller hands `fast_forward` to [`settle_fast_forwards`](crate::settle_fast_forwards) and pages for
    /// `pages`.
    ///
    /// # Errors
    ///
    /// [`OutboxError::Store`]; what was reported before it stays reported.
    pub fn drain_once(
        &mut self,
        now: ServiceTime,
        limit: usize,
        sink: &mut dyn Sink,
        jitter: &mut dyn Jitter,
    ) -> Result<DrainReport, OutboxError> {
        let mut report = DrainReport::default();
        for entitlement in self.due(now, limit)? {
            report.sent += 1;
            let answer = sink.put(&entitlement);
            let next = self.report(
                now,
                &entitlement.account(),
                entitlement.version(),
                answer,
                jitter,
            )?;
            match next {
                Next::Done => report.done += 1,
                Next::RetryAt(_) => report.retry += 1,
                Next::FastForward(current) => report.fast_forward.push(FastForward {
                    account: entitlement.account(),
                    current,
                }),
                Next::Page(account) => report.pages.push(account),
            }
        }
        Ok(report)
    }
}

fn violation(rule: &'static str) -> Violation {
    Violation { rule }
}

/// The suite an [`OutboxStore`] must pass: one item per account, `remove` by version, `due` by time and id.
/// `fresh` makes a new empty store each time it is called; a failure is the rule that was broken. `issuer` signs the
/// entitlements the suite stores; `plan` is any plan.
///
/// Caller: the tests of every store ([`MemOutbox`] passes it in this crate's).
///
/// # Errors
///
/// [`Violation`] naming the first rule the store broke.
pub fn outbox_conformance<O: OutboxStore>(
    issuer: &mut dyn Issuer,
    plan: &PlanFacts,
    fresh: &mut dyn FnMut() -> O,
) -> Result<(), Violation> {
    let mut issue = |n: u8, version: u64| {
        let today = Day::new(1);
        issuer
            .issue(&EntitlementDraft::of_plan(
                AccountId::from_bytes([n; 16]),
                plan.clone(),
                None,
                state_at(None, today),
                today,
                version,
            ))
            .map_err(|_| violation("the issuer signs the entitlements of the suite"))
    };
    let item = |entitlement: &Issued, next_at: i64| Queued {
        entitlement: entitlement.clone(),
        attempts: 0,
        next_at: UnixSecs::new(next_at),
    };

    let mut store = fresh();
    let a = AccountId::from_bytes([1; 16]);
    let (third, fifth) = (issue(1, 3)?, issue(1, 5)?);
    if store.get(&a) != Ok(None) || store.len() != Ok(0) {
        return Err(violation(
            "a new store is empty and an absent account reads as Ok(None)",
        ));
    }
    if store.put(item(&third, 100)) != Ok(()) || store.get(&a) != Ok(Some(item(&third, 100))) {
        return Err(violation("a put reads back as written"));
    }
    if store.put(item(&fifth, 200)) != Ok(()) || store.len() != Ok(1) {
        return Err(violation(
            "a put replaces the account's item: one item per account",
        ));
    }
    if store.remove(&a, 3) != Ok(false) || store.get(&a) != Ok(Some(item(&fifth, 200))) {
        return Err(violation("remove of another version removes nothing"));
    }
    if store.remove(&a, 5) != Ok(true) || store.get(&a) != Ok(None) || store.len() != Ok(0) {
        return Err(violation("remove of the item's version removes it"));
    }
    // due: next_at <= now, soonest first, ties by account id, at most the limit
    let mut store = fresh();
    for (n, at) in [(3u8, 50i64), (2, 50), (4, 10), (5, 500)] {
        if store.put(item(&issue(n, 1)?, at)) != Ok(()) {
            return Err(violation("a put reads back as written"));
        }
    }
    let ids = |list: Result<Vec<Queued>, StoreError>| {
        list.map(|l| {
            l.iter()
                .map(|q| q.entitlement.account())
                .collect::<Vec<_>>()
        })
    };
    let want = [4u8, 2, 3].map(|n| AccountId::from_bytes([n; 16])).to_vec();
    if ids(store.due(UnixSecs::new(100), 10)) != Ok(want.clone()) {
        return Err(violation(
            "due lists next_at <= now, soonest first, ties by account id",
        ));
    }
    if ids(store.due(UnixSecs::new(100), 2)) != Ok(want.iter().take(2).copied().collect::<Vec<_>>())
    {
        return Err(violation("due lists at most the limit"));
    }
    if ids(store.due(UnixSecs::new(50), 10)).map(|l| l.len()) != Ok(3) {
        return Err(violation("an item is due at exactly its next_at"));
    }
    if ids(store.due(UnixSecs::new(9), 10)) != Ok(Vec::new()) {
        return Err(violation("an item is not due before its next_at"));
    }
    Ok(())
}
