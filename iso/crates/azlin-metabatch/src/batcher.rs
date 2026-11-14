//! The leader's batcher (planning/architecture.md section 2.4, "Batching"): "the leader gathers requests for up to 2 ms
//! or 1,000 requests **est.**, appends them as one Raft entry with one log `fsync`, and every voter applies the batch
//! in one SQLite transaction. The leader fills each batch round robin over accounts, so one account's 20,000-file
//! commit does not delay another's refresh." (1.4 rule 8: "Every expensive step is batched.")
//!
//! A pure state machine over a monotonic clock that the caller passes in (1.4 rule 1: no clock, no I/O, no randomness
//! here). The leader loop calls [`Batcher::push`] when a request arrives, [`Batcher::poll`] when
//! [`Batcher::next_deadline`] has come (or at once after a push, which may have filled a batch), and sleeps exactly
//! until the next deadline (1.4 rule 7: work runs at its own pace).
//!
//! What a batch is, in one place:
//! - the leader's own entries ([`Batcher::push_internal`], the tick) come first and never wait behind accounts; they
//!   ride outside `max_requests` and `max_bytes`, which bound the account requests (a few small entries, at most
//!   [`INTERNAL_MAX`] of at most [`INTERNAL_COST_MAX`] bytes each);
//! - then up to `max_requests` account requests, round robin over accounts, an account's requests in arrival order
//!   (`crate::queue`), at most `max_bytes` bytes of them;
//! - it leaves when the queue holds a full batch (the requests or the bytes reach the limit), or when the oldest
//!   request or entry has waited `max_wait`, counted from ITS arrival and not from the last batch.
//!
//! Refusals are bounded queues (1.4 rule 4): one account's queue, the group's queue, the internal queue; a refusal
//! changes nothing, so one account's flood never changes another's queue.
//!
//! Drift D-16b (the brief): a batch entry's apply returns one answer per request; the batcher only hands the requests
//! over, each with its own id (`Request::id`), to S9i's `apply_batch`.

use std::collections::VecDeque;

use azlin_proto::units::{ByteSize, Millis};
use thiserror::Error;

use crate::queue::{count, AccountKey, AccountQueues, Cost, MonoTime, Request, RequestId};
use crate::stats::BatchStats;

/// planning/architecture.md 2.4 "up to 2 ms" **est.**: how long the oldest request waits for company.
pub const DEFAULT_MAX_WAIT: Millis = Millis::new(2);

/// planning/architecture.md 2.4 "or 1,000 requests" **est.**: the account requests of one batch.
pub const DEFAULT_MAX_REQUESTS: u32 = 1_000;

/// The bytes of the account requests of one batch **est.** (drift X-DELTA-W1S34A-6: the plan bounds a batch by time and
/// count only). One entry of today's log holds at most `MAX_CHUNKS_PER_ENTRY` = 2,048 chunk refs, about 1 MB encoded
/// (`entry_fits`, azinit `s3d/raft/mod.rs`); four of them make a batch, so every request that passes `entry_fits`
/// fits an empty batch and a few average requests share one. The stage-0 measurement replaces the estimate (2.4).
pub const DEFAULT_MAX_BYTES: ByteSize = ByteSize::mib(4);

/// One account's queue **est.**: one batch's worth. An account can fill a batch alone and no more, so one account's
/// burst is refused (`overloaded`, retry later) after 1,000 waiting requests while the others are served round robin
/// (planning/architecture.md 2.4 "so one account's 20,000-file commit does not delay another's refresh": a commit
/// reaches the leader as a few `pack_commit` requests, not as one request per file).
pub const DEFAULT_MAX_QUEUED_PER_ACCOUNT: u32 = 1_000;

/// The group's queue **est.**: one second of the estimated capacity (planning/architecture.md 2.4 "should carry over
/// 10,000 a second"). A request that would wait longer than that is refused and retries (1.4 rule 4).
pub const DEFAULT_MAX_QUEUED_TOTAL: u32 = 10_000;

/// The leader's own entries that may wait at once (the tick, the due jobs' effects of `leader_jobs.rs`): a handful a
/// second at most, so eight pending is far above any real load and still bounds the entry.
pub const INTERNAL_MAX: u32 = 8;

/// The bytes of one leader entry: a stamp or a job's effect is a few hundred bytes; the cap bounds the entry.
pub const INTERNAL_COST_MAX: ByteSize = ByteSize::kib(64);

/// Which limit of a [`BatchLimits`] is zero.
///
/// Caller: S34-int (the check of the node's configuration names the limit it refuses).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Wait,
    Requests,
    Bytes,
    PerAccount,
    Total,
}

impl Limit {
    /// The limit's name as the node's configuration spells it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Limit::Wait => "max_wait",
            Limit::Requests => "max_requests",
            Limit::Bytes => "max_bytes",
            Limit::PerAccount => "max_queued_per_account",
            Limit::Total => "max_queued_total",
        }
    }
}

/// A limit a [`BatchLimits`] cannot be built with.
///
/// Caller: S34-int (the node refuses to start with a zero batch limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LimitsError {
    /// A zero limit: a zero count could never carry a request (`poll` would return empty batches for ever), a zero
    /// wait is no batching at all, zero bytes fit nothing.
    #[error("the batch limit {} is zero", .0.name())]
    Zero(Limit),
}

/// The limits of one batcher, stated up front and read once at start (planning/architecture.md 1.4 rule 4: "Limits
/// come from the signed `node_config`"). No limit is zero: [`BatchLimits::new`] refuses it, so no value of this type
/// makes a spin or a division by zero (drift X-DELTA-W1S34A-10: the brief's sketch has public fields, which would let a
/// zero in; the fields are private and read through accessors).
///
/// Caller: S34-int (built once from the node's configuration, handed to [`Batcher::new`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchLimits {
    max_wait: Millis,
    max_requests: u32,
    max_bytes: ByteSize,
    max_queued_per_account: u32,
    max_queued_total: u32,
}

impl BatchLimits {
    /// Limits with no zero among them.
    pub fn new(
        max_wait: Millis,
        max_requests: u32,
        max_bytes: ByteSize,
        max_queued_per_account: u32,
        max_queued_total: u32,
    ) -> Result<BatchLimits, LimitsError> {
        if max_wait == Millis::ZERO {
            return Err(LimitsError::Zero(Limit::Wait));
        }
        if max_requests == 0 {
            return Err(LimitsError::Zero(Limit::Requests));
        }
        if max_bytes.is_zero() {
            return Err(LimitsError::Zero(Limit::Bytes));
        }
        if max_queued_per_account == 0 {
            return Err(LimitsError::Zero(Limit::PerAccount));
        }
        if max_queued_total == 0 {
            return Err(LimitsError::Zero(Limit::Total));
        }
        Ok(BatchLimits {
            max_wait,
            max_requests,
            max_bytes,
            max_queued_per_account,
            max_queued_total,
        })
    }

    /// How long the oldest request waits for company before the batch leaves.
    #[must_use]
    pub const fn max_wait(&self) -> Millis {
        self.max_wait
    }

    /// The account requests of one batch.
    #[must_use]
    pub const fn max_requests(&self) -> u32 {
        self.max_requests
    }

    /// The bytes of the account requests of one batch; a request above it is refused.
    #[must_use]
    pub const fn max_bytes(&self) -> ByteSize {
        self.max_bytes
    }

    /// The requests one account may have waiting.
    #[must_use]
    pub const fn max_queued_per_account(&self) -> u32 {
        self.max_queued_per_account
    }

    /// The requests of all accounts that may be waiting.
    #[must_use]
    pub const fn max_queued_total(&self) -> u32 {
        self.max_queued_total
    }
}

impl Default for BatchLimits {
    /// 2 ms, 1,000 requests, 4 MiB, 1,000 requests per account, 10,000 in all: each value is a constant of this file
    /// with its section.
    fn default() -> BatchLimits {
        BatchLimits {
            max_wait: DEFAULT_MAX_WAIT,
            max_requests: DEFAULT_MAX_REQUESTS,
            max_bytes: DEFAULT_MAX_BYTES,
            max_queued_per_account: DEFAULT_MAX_QUEUED_PER_ACCOUNT,
            max_queued_total: DEFAULT_MAX_QUEUED_TOTAL,
        }
    }
}

/// Why a push was refused. A refusal changes nothing: the queues, the clock and the statistics stay as they were.
///
/// The leader's handler answers: [`Refused::Overloaded`] with `retry_after` (planning/architecture.md 2.5: the queue
/// drains in milliseconds, and a write may not go elsewhere), [`Refused::TooBig`] with `bad_request` (a request that
/// can never fit), [`Refused::Duplicate`] with the answer of the request that is already queued.
///
/// Caller: S34-int (the leader's request handler).
// DRIFT X-DELTA-W1S34A-11: which status a full leader queue answers (overloaded or retry_after) is the handler's; see above.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refused {
    /// A queue is full: `account_queue_full` says whether it is the account's own or the group's (or the leader's
    /// internal queue, which has no account).
    #[error("overloaded (the account's own queue is full: {account_queue_full})")]
    Overloaded { account_queue_full: bool },
    /// The same `(account, id)` is already queued: the first copy will be answered.
    #[error("a request with this id is already queued for this account")]
    Duplicate,
    /// The request is bigger than a batch can carry.
    #[error("the request is bigger than a batch can carry")]
    TooBig,
}

/// Why a batch left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlushReason {
    /// The queue held `max_requests` requests.
    Full,
    /// The oldest request or entry had waited `max_wait`.
    Deadline,
    /// The queue held `max_bytes` bytes (and fewer than `max_requests` requests).
    Bytes,
}

/// What one Raft entry carries: appended with one `fsync`, applied by every voter in one SQLite transaction
/// (planning/architecture.md 2.4). The leader's own entries come first, then the account requests in the order the
/// round robin took them.
///
/// Caller: S34-int (one Raft entry per batch), S9i (`apply_batch`) and S40a (`dry_run`) read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch<P> {
    pub internal: Vec<P>,
    pub requests: Vec<Request<P>>,
    pub reason: FlushReason,
}

impl<P> Batch<P> {
    /// The entries of the batch: the leader's own and the account requests.
    #[must_use]
    pub fn len(&self) -> usize {
        self.internal.len().saturating_add(self.requests.len())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.internal.is_empty() && self.requests.is_empty()
    }

    /// The bytes of the account requests (at most `max_bytes`).
    #[must_use]
    pub fn request_bytes(&self) -> ByteSize {
        self.requests
            .iter()
            .fold(ByteSize::ZERO, |sum, r| sum.saturating_add(r.cost.bytes))
    }
}

/// One of the leader's own entries, waiting for its batch.
#[derive(Debug)]
struct Internal<P> {
    payload: P,
    arrived: MonoTime,
}

/// The queue between "requests arrive" and "one Raft entry".
///
/// Caller: S34-int, the leader loop in `azinit/s3d/raft` (batch entry variant, the 2 ms timer, one `fsync`), with S9i's
/// `apply_batch` and S40a's `dry_run` on the batches it returns.
#[derive(Debug)]
pub struct Batcher<P> {
    limits: BatchLimits,
    queues: AccountQueues<P>,
    internal: VecDeque<Internal<P>>,
    /// The latest arrival: arrivals never go back, whatever `now` a caller passes (a push takes the later of `now` and
    /// this). Only an accepted push moves it, so a refused push changes nothing.
    last_arrival: MonoTime,
    stats: BatchStats,
}

impl<P> Batcher<P> {
    #[must_use]
    pub fn new(limits: BatchLimits) -> Batcher<P> {
        Batcher {
            limits,
            queues: AccountQueues::new(),
            internal: VecDeque::new(),
            last_arrival: MonoTime::ORIGIN,
            stats: BatchStats::default(),
        }
    }

    #[must_use]
    pub fn limits(&self) -> &BatchLimits {
        &self.limits
    }

    /// Queues a request that arrived at `now`. The refusals, in the order they are checked: [`Refused::TooBig`] (the
    /// request alone is above `max_bytes`), [`Refused::Duplicate`] (the same `(account, id)` is queued: a retry of a
    /// request in flight is no overload), then [`Refused::Overloaded`] for the account's own queue and for the group's.
    pub fn push(&mut self, request: Request<P>, now: MonoTime) -> Result<(), Refused> {
        if request.cost.bytes > self.limits.max_bytes {
            return Err(Refused::TooBig);
        }
        if self.queues.contains(&request.account, &request.id) {
            return Err(Refused::Duplicate);
        }
        if self.queues.account_len(&request.account) >= self.limits.max_queued_per_account {
            return Err(Refused::Overloaded {
                account_queue_full: true,
            });
        }
        if self.queues.len() >= self.limits.max_queued_total {
            return Err(Refused::Overloaded {
                account_queue_full: false,
            });
        }
        let arrived = now.max(self.last_arrival);
        if !self.queues.insert(request, arrived) {
            return Err(Refused::Overloaded {
                account_queue_full: false,
            });
        }
        self.last_arrival = arrived;
        self.stats.queued(self.queues.len());
        Ok(())
    }

    /// Queues one of the leader's own entries (the tick): it is in the very next batch, first, whatever the accounts
    /// have queued, and it is never refused for an account's cap. It is bounded on its own: [`INTERNAL_MAX`] waiting at
    /// once ([`Refused::Overloaded`]) and [`INTERNAL_COST_MAX`] bytes each ([`Refused::TooBig`]). It counts in no
    /// account's share and in neither limit of the batch.
    // DRIFT X-DELTA-W1S34A-8: the brief does not say whether internal entries count toward max_requests and max_bytes;
    // they ride outside both, on their own bounds INTERNAL_MAX and INTERNAL_COST_MAX.
    pub fn push_internal(&mut self, payload: P, cost: Cost, now: MonoTime) -> Result<(), Refused> {
        if cost.bytes > INTERNAL_COST_MAX {
            return Err(Refused::TooBig);
        }
        if count(self.internal.len()) >= INTERNAL_MAX {
            return Err(Refused::Overloaded {
                account_queue_full: false,
            });
        }
        let arrived = now.max(self.last_arrival);
        self.internal.push_back(Internal { payload, arrived });
        self.last_arrival = arrived;
        Ok(())
    }

    /// Drops a queued request (its client went away); whether it was queued. A request that already left in a batch is
    /// not queued: the apply side's request id answers a repeat (`RaftRequest::Proposed`).
    pub fn cancel(&mut self, account: &AccountKey, id: &RequestId) -> bool {
        self.queues.cancel(account, id)
    }

    /// The batch that is due at `now`, if any: when the queue holds a full batch, or when the oldest request or entry has
    /// waited `max_wait`. The batch takes everything the limits allow, so after a batch the queue is empty unless
    /// `max_requests` or `max_bytes` stopped it; call again until it answers `None`.
    pub fn poll(&mut self, now: MonoTime) -> Option<Batch<P>> {
        let reason = self.trigger(now)?;
        let taken = self
            .queues
            .fill(self.limits.max_requests, self.limits.max_bytes);
        let mut requests = Vec::with_capacity(taken.len());
        for queued in taken {
            self.stats.waited(now.since(queued.arrived));
            requests.push(queued.request);
        }
        let internal: Vec<P> = self.internal.drain(..).map(|e| e.payload).collect();
        self.stats.flushed(now, count(requests.len()));
        Some(Batch {
            internal,
            requests,
            reason,
        })
    }

    /// When [`Batcher::poll`] will next return a batch: `oldest arrival + max_wait` exactly, or, when the queue already
    /// holds a full batch, the time of the last arrival (a poll at any time from then on returns it). None when nothing
    /// is queued. A poll at `now` returns a batch exactly when `now` has reached this (for a `now` that does not go
    /// back), so the leader sleeps exactly that long (planning/architecture.md 1.4 rule 7).
    #[must_use]
    pub fn next_deadline(&self) -> Option<MonoTime> {
        let oldest = self.oldest()?;
        if self.due_by_size().is_some() {
            return Some(self.last_arrival);
        }
        Some(oldest.plus(self.limits.max_wait))
    }

    /// What the batcher counted: for the capacity page.
    #[must_use]
    pub fn stats(&self) -> &BatchStats {
        &self.stats
    }

    /// The account requests waiting, of all accounts.
    #[must_use]
    pub fn queued(&self) -> u32 {
        self.queues.len()
    }

    /// The requests one account has waiting.
    #[must_use]
    pub fn queued_for(&self, account: &AccountKey) -> u32 {
        self.queues.account_len(account)
    }

    /// The leader's own entries waiting.
    #[must_use]
    pub fn pending_internal(&self) -> u32 {
        count(self.internal.len())
    }

    /// When the oldest waiting request or entry arrived.
    fn oldest(&self) -> Option<MonoTime> {
        let internal = self.internal.front().map(|e| e.arrived);
        match (self.queues.oldest(), internal) {
            (Some(request), Some(entry)) => Some(request.min(entry)),
            (request, entry) => request.or(entry),
        }
    }

    /// Whether the queue alone makes a batch due: its requests or its bytes reach what a batch holds.
    fn due_by_size(&self) -> Option<FlushReason> {
        if self.queues.len() >= self.limits.max_requests {
            Some(FlushReason::Full)
        } else if self.queues.bytes() >= self.limits.max_bytes {
            Some(FlushReason::Bytes)
        } else {
            None
        }
    }

    /// Why a batch is due at `now`; none when none is. Full before Bytes before Deadline.
    fn trigger(&self, now: MonoTime) -> Option<FlushReason> {
        let oldest = self.oldest()?;
        if let Some(reason) = self.due_by_size() {
            return Some(reason);
        }
        if now >= oldest.plus(self.limits.max_wait) {
            Some(FlushReason::Deadline)
        } else {
            None
        }
    }

    /// The batcher's structures agree and its bounds hold.
    #[cfg(test)]
    pub(crate) fn check(&self) -> Result<(), String> {
        self.queues.check()?;
        if self.queues.len() > self.limits.max_queued_total {
            return Err(format!("{} queued, over the total cap", self.queues.len()));
        }
        if self.pending_internal() > INTERNAL_MAX {
            return Err(format!(
                "{} internal entries waiting",
                self.pending_internal()
            ));
        }
        Ok(())
    }
}
