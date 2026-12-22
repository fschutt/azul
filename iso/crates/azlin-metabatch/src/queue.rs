//! The leader's fair queue (planning/architecture.md section 2.4, "Batching": "The leader fills each batch round
//! robin over accounts, so one account's 20,000-file commit does not delay another's refresh.").
//!
//! This file holds the value types the batcher is made of ([`MonoTime`], [`AccountKey`], [`RequestId`], [`Cost`],
//! [`Request`]) and `AccountQueues`, the per-account FIFO lines with their ring cursor. `crate::batcher` owns the
//! limits and the rule for when a batch leaves.
//!
//! The ring is by account key (a `BTreeMap`: no hash order, so the same pushes give the same batches), one request
//! per account and visit. Round robin lives here and nowhere else in wave 1 (W1/CONFLICTS.md C-20): S37-INT-4 replaces
//! the internals of `AccountQueues` by `azlin-drr` (quantum 1, cost 1, equal weights) or proves them equivalent with a
//! property test over the public `Batcher`.
//!
//! What a request costs in bytes bounds a batch ("one Raft entry"): a request that does not fit what is left of a batch
//! is skipped for this batch, the others go on, and its account leads the next batch, where the request meets an empty
//! batch and fits. So a big request is neither starved nor does it block the small ones behind it.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;

use azlin_proto::units::{ByteSize, Millis};

/// A point on the leader's monotonic clock: the span since an origin the caller chose (the leader loop's start).
///
/// It is a parameter of every call and is never read from a clock here (planning/architecture.md 1.4 rule 1). There is
/// no conversion from a wall time: a point is built from a span since the origin, and from nothing else. Two points
/// meet in one comparison because they are one clock, whichever batcher they came from.
///
/// ```
/// use azlin_metabatch::queue::MonoTime;
/// use azlin_proto::units::Millis;
///
/// let t = MonoTime::from_millis(Millis::new(5));
/// assert_eq!(t.since_origin(), Millis::new(5));
/// ```
///
/// A wall time does not convert. The example above imports the same names and compiles, so this one fails because
/// of the missing conversion and not because a name moved:
///
/// ```compile_fail,E0277
/// use azlin_metabatch::queue::MonoTime;
/// use azlin_proto::units::{DbClock, UnixSecs};
///
/// let wall = UnixSecs::<DbClock>::new(1_000);
/// let _ = MonoTime::from(wall);
/// ```
///
/// Caller: S34-int (the leader loop of `azinit/s3d/raft` builds one per tick from its steady clock).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MonoTime(Millis);

impl MonoTime {
    /// The origin itself.
    pub const ORIGIN: MonoTime = MonoTime(Millis::ZERO);

    /// The point `since_origin` after the origin.
    #[must_use]
    pub const fn from_millis(since_origin: Millis) -> MonoTime {
        MonoTime(since_origin)
    }

    /// How long after the origin this point is.
    #[must_use]
    pub const fn since_origin(self) -> Millis {
        self.0
    }

    /// `span` later; saturating.
    #[must_use]
    pub const fn plus(self, span: Millis) -> MonoTime {
        MonoTime(self.0.saturating_add(span))
    }

    /// How long after `earlier` this point is; zero when `earlier` is not earlier. A monotonic clock never goes back,
    /// so a later `earlier` is a caller's stale reading, never a negative wait.
    #[must_use]
    pub const fn since(self, earlier: MonoTime) -> Millis {
        self.0.saturating_sub(earlier.0)
    }
}

/// The account a request writes inside ("Every request writes inside one account", planning/architecture.md 2.4). The
/// batcher only orders by it: the ring of the round robin is by this key.
///
/// Drift X-DELTA-W1S34A-1: W1-R's rule R3(a) names `azlin_keys::ids::AccountId` (16 bytes) the one account id; this
/// crate's manifest has no `azlin-keys`, so the batcher keeps its own 16-byte key and the glue of S34-int converts.
///
/// Caller: S34-int (built from the account of the request that arrived).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountKey([u8; 16]);

impl AccountKey {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 16]) -> AccountKey {
        AccountKey(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// The id of a request: the 16 bytes of `azlin_proto::raft::new_request_id`. A request id is unique inside its
/// account; two accounts may use the same id.
///
/// Caller: S34-int (the request id the leader logs the request under).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId([u8; 16]);

impl RequestId {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 16]) -> RequestId {
        RequestId(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// What a request adds to its batch: the bytes of its entry. Today's `entry_fits` bounds one request by its chunk
/// refs (`MAX_CHUNKS_PER_ENTRY` = 2,048, about 1 MB encoded); the leader's handler turns that into these bytes.
///
/// Caller: S34-int (computed from the encoded request).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cost {
    pub bytes: ByteSize,
}

impl Cost {
    #[must_use]
    pub const fn of(bytes: ByteSize) -> Cost {
        Cost { bytes }
    }
}

/// One request waiting for its batch. `P` is the entry's request (S9-int defines it).
///
/// Caller: S34-int (`Batcher::push`), S9i and S40a (they read the requests of a `Batch`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request<P> {
    pub account: AccountKey,
    pub id: RequestId,
    pub cost: Cost,
    pub payload: P,
}

/// A queued request and the time it arrived.
#[derive(Debug)]
pub(crate) struct Queued<P> {
    pub(crate) request: Request<P>,
    pub(crate) arrived: MonoTime,
}

/// The arrival number of a queued request: the order the requests were pushed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Seq(u64);

/// One account's line: its queued requests in arrival order.
#[derive(Debug)]
struct Line<P> {
    requests: BTreeMap<Seq, Queued<P>>,
    /// The account is in `AccountQueues::deferred`: its front request did not fit the last batch.
    deferred: bool,
}

impl<P> Line<P> {
    fn new() -> Line<P> {
        Line {
            requests: BTreeMap::new(),
            deferred: false,
        }
    }
}

/// What came of asking an account for its front request.
enum Take<P> {
    Taken(Queued<P>),
    /// The front request is bigger than what is left of the batch.
    NoFit,
    /// The account has nothing queued.
    Gone,
}

/// A count of queued things as the `u32` the limits are in. Saturating: a queue never holds 2^32 requests (the limits
/// are `u32`), so the saturated value is never reached.
pub(crate) fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The queues of every account with a request waiting, and the ring they are served in.
///
/// Every structure but `lines` is derived from it and is changed only where a request enters or leaves, so they agree
/// by construction (`check` asserts it for the tests).
#[derive(Debug)]
pub(crate) struct AccountQueues<P> {
    /// The next arrival number.
    next: u64,
    /// The accounts that have a request queued, by key: the ring order.
    lines: BTreeMap<AccountKey, Line<P>>,
    /// Every queued request's arrival time by arrival number: the first is the oldest request of all accounts.
    arrivals: BTreeMap<Seq, MonoTime>,
    /// Every queued request by `(account, id)`: duplicates and `cancel`.
    ids: BTreeMap<(AccountKey, RequestId), Seq>,
    /// The account served last in the ring: the next round starts after it.
    cursor: Option<AccountKey>,
    /// The accounts whose front request did not fit a batch, in the order they were left behind: they lead the next
    /// batch. At most one entry per account (the flag of its `Line`).
    deferred: VecDeque<AccountKey>,
    /// The bytes of every queued request.
    bytes: ByteSize,
}

impl<P> AccountQueues<P> {
    pub(crate) fn new() -> AccountQueues<P> {
        AccountQueues {
            next: 0,
            lines: BTreeMap::new(),
            arrivals: BTreeMap::new(),
            ids: BTreeMap::new(),
            cursor: None,
            deferred: VecDeque::new(),
            bytes: ByteSize::ZERO,
        }
    }

    /// The requests queued, of all accounts.
    pub(crate) fn len(&self) -> u32 {
        count(self.arrivals.len())
    }

    /// The bytes of the requests queued.
    pub(crate) fn bytes(&self) -> ByteSize {
        self.bytes
    }

    /// The requests queued for one account.
    pub(crate) fn account_len(&self, account: &AccountKey) -> u32 {
        match self.lines.get(account) {
            Some(line) => count(line.requests.len()),
            None => 0,
        }
    }

    /// Whether `(account, id)` is queued.
    pub(crate) fn contains(&self, account: &AccountKey, id: &RequestId) -> bool {
        self.ids.contains_key(&(*account, *id))
    }

    /// When the oldest queued request arrived.
    pub(crate) fn oldest(&self) -> Option<MonoTime> {
        self.arrivals.first_key_value().map(|(_, arrived)| *arrived)
    }

    /// Queues `request`, which arrived at `arrived`. False, with nothing changed, when its `(account, id)` is queued
    /// already or no arrival number is left (2^64 pushes: refused, never wrapped).
    pub(crate) fn insert(&mut self, request: Request<P>, arrived: MonoTime) -> bool {
        let key = (request.account, request.id);
        if self.ids.contains_key(&key) {
            return false;
        }
        let Some(after) = self.next.checked_add(1) else {
            return false;
        };
        let seq = Seq(self.next);
        self.next = after;
        self.bytes = self.bytes.saturating_add(request.cost.bytes);
        self.ids.insert(key, seq);
        self.arrivals.insert(seq, arrived);
        self.lines
            .entry(request.account)
            .or_insert_with(Line::new)
            .requests
            .insert(seq, Queued { request, arrived });
        true
    }

    /// Drops a queued request (its client went away); whether it was queued.
    pub(crate) fn cancel(&mut self, account: &AccountKey, id: &RequestId) -> bool {
        let Some(seq) = self.ids.remove(&(*account, *id)) else {
            return false;
        };
        self.arrivals.remove(&seq);
        let Some(line) = self.lines.get_mut(account) else {
            return false;
        };
        let Some(queued) = line.requests.remove(&seq) else {
            return false;
        };
        if line.requests.is_empty() {
            self.lines.remove(account);
        }
        self.bytes = self.bytes.saturating_sub(queued.request.cost.bytes);
        true
    }

    /// Takes the requests of one batch: at most `max_requests` of them and `max_bytes` bytes in all, an account's
    /// requests in the order they arrived, the accounts round robin from the one after the account served last.
    ///
    /// 1. The accounts whose front request did not fit an earlier batch lead, in the order they were left behind: the
    ///    request meets an empty batch, which holds any request that `push` accepted.
    /// 2. Then the ring: one request per account and visit. A front request that does not fit what is left is skipped
    ///    for this batch (its account is deferred); the ring goes on. The round ends when the batch is full or when
    ///    every account left was visited without taking anything.
    pub(crate) fn fill(&mut self, max_requests: u32, max_bytes: ByteSize) -> Vec<Queued<P>> {
        let mut out: Vec<Queued<P>> = Vec::new();
        let mut room = max_bytes;

        for key in std::mem::take(&mut self.deferred) {
            if let Some(line) = self.lines.get_mut(&key) {
                line.deferred = false;
            }
            if count(out.len()) >= max_requests {
                self.defer(key);
                continue;
            }
            match self.take_front(&key, room) {
                Take::Taken(queued) => {
                    room = room.saturating_sub(queued.request.cost.bytes);
                    out.push(queued);
                }
                Take::NoFit => self.defer(key),
                Take::Gone => {}
            }
        }

        let mut at = self.cursor;
        let mut stalled: usize = 0;
        while count(out.len()) < max_requests {
            let Some(key) = self.next_after(at) else {
                break;
            };
            at = Some(key);
            match self.take_front(&key, room) {
                Take::Taken(queued) => {
                    stalled = 0;
                    self.cursor = Some(key);
                    room = room.saturating_sub(queued.request.cost.bytes);
                    out.push(queued);
                }
                Take::NoFit => {
                    self.defer(key);
                    stalled = stalled.saturating_add(1);
                    if stalled >= self.lines.len() {
                        break;
                    }
                }
                Take::Gone => {}
            }
        }
        out
    }

    /// The account after `after` in the ring, wrapping round to the first; the first when `after` is none.
    fn next_after(&self, after: Option<AccountKey>) -> Option<AccountKey> {
        let ahead = after.and_then(|key| {
            self.lines
                .range((Bound::Excluded(key), Bound::Unbounded))
                .next()
        });
        let (key, _) = ahead.or_else(|| self.lines.iter().next())?;
        Some(*key)
    }

    /// Marks `key` to lead the next batch, once.
    fn defer(&mut self, key: AccountKey) {
        if let Some(line) = self.lines.get_mut(&key) {
            if !line.deferred {
                line.deferred = true;
                self.deferred.push_back(key);
            }
        }
    }

    /// Takes the front request of `key` when it fits `room`.
    fn take_front(&mut self, key: &AccountKey, room: ByteSize) -> Take<P> {
        let Some(line) = self.lines.get_mut(key) else {
            return Take::Gone;
        };
        let Some(front) = line.requests.first_entry() else {
            self.lines.remove(key);
            return Take::Gone;
        };
        if front.get().request.cost.bytes > room {
            return Take::NoFit;
        }
        let (seq, queued) = front.remove_entry();
        if line.requests.is_empty() {
            self.lines.remove(key);
        }
        self.arrivals.remove(&seq);
        self.ids
            .remove(&(queued.request.account, queued.request.id));
        self.bytes = self.bytes.saturating_sub(queued.request.cost.bytes);
        Take::Taken(queued)
    }

    /// The structures agree: every line is non-empty and holds only its own requests, `arrivals`, `ids` and `bytes`
    /// are exactly what the lines hold, and every flagged line is in the deferred list.
    #[cfg(test)]
    pub(crate) fn check(&self) -> Result<(), String> {
        let mut seen = 0usize;
        let mut bytes = ByteSize::ZERO;
        for (account, line) in &self.lines {
            if line.requests.is_empty() {
                return Err(format!("the line of {account:?} is empty"));
            }
            if line.deferred && !self.deferred.contains(account) {
                return Err(format!("{account:?} is flagged deferred and not listed"));
            }
            for (seq, queued) in &line.requests {
                seen += 1;
                bytes = bytes.saturating_add(queued.request.cost.bytes);
                if queued.request.account != *account {
                    return Err(format!("{seq:?} is in the line of {account:?}"));
                }
                if self.arrivals.get(seq) != Some(&queued.arrived) {
                    return Err(format!("{seq:?} has no matching arrival"));
                }
                let key = (queued.request.account, queued.request.id);
                if self.ids.get(&key) != Some(seq) {
                    return Err(format!("{seq:?} has no matching id entry"));
                }
            }
        }
        if seen != self.arrivals.len() || seen != self.ids.len() {
            return Err(format!(
                "{seen} queued, {} arrivals, {} ids",
                self.arrivals.len(),
                self.ids.len()
            ));
        }
        if bytes != self.bytes {
            return Err(format!("{bytes:?} queued, {:?} counted", self.bytes));
        }
        Ok(())
    }
}
