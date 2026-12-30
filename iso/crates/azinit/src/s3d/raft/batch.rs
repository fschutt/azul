//! Many requests in one entry of the log.
//!
//! An entry costs one write to the disk of every voter and one way there and back, whether it holds one request or a
//! thousand. So the leader waits for up to 2 ms, puts together what came in, and logs it as one entry.
//!
//! One example: a laptop commits a folder of 20,000 files while forty phones save one picture each. The laptop has a few
//! hundred requests waiting. The next entry takes one request of each drive in turn, so the pictures are in it, and the
//! laptop's requests fill what is left.
//!
//! Every request gets its own answer. One that is refused (its drive is full) says nothing about the one beside it.
//!
//! [`azlin_metabatch`] decides what goes into which entry; it knows no clock and no log. This file has both.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use azlin_metabatch::{
    AccountKey, Batch, BatchLimits, BatchStats, Batcher, Cost, LimitsError, MonoTime, Refused,
    Request, RequestId, DEFAULT_MAX_QUEUED_PER_ACCOUNT, DEFAULT_MAX_QUEUED_TOTAL,
    DEFAULT_MAX_REQUESTS, DEFAULT_MAX_WAIT,
};
use azlin_proto::raft::{OrderFrom, RaftRequest, RaftResponse};
use azlin_proto::units::{ByteSize, Millis};
use tokio::sync::{oneshot, Notify};
use tokio::time::Instant;

use super::ProposeError;
use crate::s3d::meta::registry::order;
use crate::s3d::native::names::Bucket;

/// What became of one request.
pub(super) type Answer = Result<RaftResponse, ProposeError>;

/// The most bytes of requests in one entry: as much as the biggest single request has (2,048 chunks of a file), so the
/// messages between the voters get no bigger than they were. A request above it is logged alone.
const ENTRY_MAX: ByteSize = ByteSize::mib(1);

/// Where the entries go. The node's own Raft, or a test's list.
pub(super) trait Log: Send + Sync + 'static {
    /// Logs `entries`, one behind the other, and waits until they are applied. The answers stand as the requests do: one list
    /// for each entry, and in it one answer for each request.
    fn append(
        &self,
        entries: Vec<Vec<RaftRequest>>,
    ) -> impl Future<Output = Vec<Vec<Answer>>> + Send;
}

/// The object that a request writes.
///
/// The version of an object is the number of its log entry. So one entry holds at most one write of an object: two of them
/// would have the same version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Target {
    bucket: String,
    key: String,
}

/// How a request gets into the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Way {
    /// With others.
    Together(Place),
    /// In an entry of its own.
    Alone,
}

/// What the queue has to know of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    /// The requests of one line wait behind each other. The lines are served in turn.
    line: AccountKey,
    /// None for one that writes no object, such as one part of an upload.
    target: Option<Target>,
    cost: Cost,
}

/// The line of the servers' own requests: what a disk reports, a piece that was moved. All servers together count as one
/// customer.
const SERVERS: AccountKey = AccountKey::from_bytes([0; 16]);

/// The line of everything that is written into `bucket`, which is one drive.
fn line_of(bucket: &str) -> AccountKey {
    let mut hash = blake3::Hasher::new();
    hash.update(b"azlin line of a drive\0");
    hash.update(bucket.as_bytes());
    let mut line = [0; 16];
    hash.finalize_xof().fill(&mut line);
    AccountKey::from_bytes(line)
}

/// How `request` gets into the log. An error when it cannot be written down at all.
pub(super) fn way_of(request: &RaftRequest) -> Result<Way, ProposeError> {
    let Some((line, target)) = shape(request) else {
        return Ok(Way::Alone);
    };
    let bytes = postcard::to_allocvec(request)
        .map_err(|e| ProposeError::NotProposed(format!("the request does not encode: {e}")))?;
    let cost = Cost::of(ByteSize::of_len(bytes.len()));
    if cost.bytes > ENTRY_MAX {
        return Ok(Way::Alone);
    }
    Ok(Way::Together(Place { line, target, cost }))
}

/// The line of a request and the object it writes. None for one that changes many objects, or as many rows as it finds
/// (a purge, a restore, the end of the kept versions): it would hold up everybody who shares the entry with it.
fn shape(request: &RaftRequest) -> Option<(AccountKey, Option<Target>)> {
    match request {
        RaftRequest::Put { bucket, key, .. }
        | RaftRequest::Delete { bucket, key, .. }
        | RaftRequest::DeleteMoved { bucket, key, .. }
        | RaftRequest::MultipartComplete { bucket, key, .. }
        | RaftRequest::Commit { bucket, key, .. } => {
            let target = Target {
                bucket: bucket.clone(),
                key: key.clone(),
            };
            Some((line_of(bucket), Some(target)))
        }
        RaftRequest::MultipartCreate { bucket, .. }
        | RaftRequest::PartPut { bucket, .. }
        | RaftRequest::MultipartAbort { bucket, .. }
        | RaftRequest::SessionOpen { bucket, .. }
        | RaftRequest::PartCommit { bucket, .. } => Some((line_of(bucket), None)),
        RaftRequest::PieceRelocated { .. }
        | RaftRequest::PieceMissing { .. }
        | RaftRequest::ColdMoved { .. }
        | RaftRequest::Liveness { .. }
        | RaftRequest::DrainAdvice { .. }
        // it names its session and no drive
        | RaftRequest::SessionAbort { .. } => Some((SERVERS, None)),
        RaftRequest::Charged { inner, .. }
        | RaftRequest::PutIfMoved { inner }
        | RaftRequest::PutIfAbsent { inner }
        | RaftRequest::Asked { inner, .. }
        | RaftRequest::Proposed { inner, .. } => shape(inner),
        RaftRequest::Registry {
            from,
            order: bytes,
            objects,
            at: _,
            sure: _,
        } => match (from, objects) {
            (OrderFrom::Somebody, Some(objects)) => shape(objects),
            // Without an account it is alone. In one line with the orders of all servers, whoever sends a lot of them would
            // hold up everybody.
            (OrderFrom::Somebody, None) => {
                let account = order::account_of(bytes)?;
                Some((line_of(Bucket::of(&account).as_str()), None))
            }
            // the regular work goes over many rows
            (OrderFrom::Leader, Some(_) | None) => None,
        },
        RaftRequest::BucketPurge { .. }
        | RaftRequest::Restore { .. }
        | RaftRequest::Retention { .. }
        | RaftRequest::PurgeBucketPage { .. }
        | RaftRequest::RetentionPage { .. }
        | RaftRequest::RestorePage { .. }
        | RaftRequest::GcDone { .. }
        | RaftRequest::FoundGroup { .. }
        | RaftRequest::Noop
        // only the leader puts requests together, and it does so after this question
        | RaftRequest::Batch { .. } => None,
    }
}

/// A request that waits for its entry.
#[derive(Debug)]
struct Waiting {
    request: RaftRequest,
    target: Option<Target>,
    answer: oneshot::Sender<Answer>,
}

/// Where a request stands in the queue.
#[derive(Debug, Clone, Copy)]
struct Ticket {
    line: AccountKey,
    id: RequestId,
}

/// Whether a request that nobody waits for any more was still in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Withdrawn {
    /// It was. It is out now and was never logged.
    InTime,
    /// It is on its way into the log, or in it.
    TooLate,
}

/// What the task that logs has to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// An entry is due.
    Entry,
    /// One is due then, or earlier when more comes in.
    At(Instant),
    /// Nobody waits.
    Idle,
    /// The node is gone.
    Over,
}

struct State {
    batcher: Batcher<Waiting>,
    /// The number of the next request. The queue tells requests apart by it and not by the id that the sender chose: when a
    /// request comes twice, both are logged, and the second gets the answer of the first when it applies.
    next: u128,
    over: bool,
}

/// The queue in front of the log.
struct Book {
    state: Mutex<State>,
    /// Something came in that changes when the next entry is due.
    kick: Notify,
    began: Instant,
}

impl Book {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> MonoTime {
        MonoTime::from_millis(Millis::from_duration(self.began.elapsed()))
    }

    fn put(
        &self,
        request: RaftRequest,
        place: Place,
        answer: oneshot::Sender<Answer>,
    ) -> Result<Ticket, Refused> {
        let now = self.now();
        let mut state = self.state();
        let id = RequestId::from_bytes(state.next.to_be_bytes());
        state.next = state.next.wrapping_add(1);
        let due = state.batcher.next_deadline();
        let waiting = Waiting {
            request,
            target: place.target,
            answer,
        };
        let queued = Request {
            account: place.line,
            id,
            cost: place.cost,
            payload: waiting,
        };
        state.batcher.push(queued, now)?;
        if state.batcher.next_deadline() != due {
            self.kick.notify_one();
        }
        Ok(Ticket {
            line: place.line,
            id,
        })
    }

    fn withdraw(&self, ticket: Ticket) -> Withdrawn {
        if self.state().batcher.cancel(&ticket.line, &ticket.id) {
            Withdrawn::InTime
        } else {
            Withdrawn::TooLate
        }
    }

    fn next(&self) -> Next {
        let now = self.now();
        let state = self.state();
        if state.over {
            return Next::Over;
        }
        match state.batcher.next_deadline() {
            None => Next::Idle,
            Some(due) if due <= now => Next::Entry,
            Some(due) => Next::At(self.began + due.since_origin().to_duration()),
        }
    }

    fn take(&self) -> Option<Batch<Waiting>> {
        let now = self.now();
        self.state().batcher.poll(now)
    }
}

/// The door to the log for all who write.
pub(super) struct Queue {
    book: Arc<Book>,
}

impl Queue {
    pub(super) fn new() -> Result<Queue, LimitsError> {
        let limits = BatchLimits::new(
            DEFAULT_MAX_WAIT,
            DEFAULT_MAX_REQUESTS,
            ENTRY_MAX,
            DEFAULT_MAX_QUEUED_PER_ACCOUNT,
            DEFAULT_MAX_QUEUED_TOTAL,
        )?;
        Ok(Queue::with(limits))
    }

    fn with(limits: BatchLimits) -> Queue {
        Queue {
            book: Arc::new(Book {
                state: Mutex::new(State {
                    batcher: Batcher::new(limits),
                    next: 0,
                    over: false,
                }),
                kick: Notify::new(),
                began: Instant::now(),
            }),
        }
    }

    /// Starts the task that takes the requests out of the queue and hands them to `log`. It ends with the queue.
    pub(super) fn start<L: Log>(&self, log: Weak<L>) {
        tokio::spawn(run(log, self.book.clone()));
    }

    /// Puts `request` into the queue and waits for its answer, for at most `wait`.
    ///
    /// Without an answer by then: a request that is still in the queue is taken out, and nothing of it will ever apply. One
    /// that was handed to the log may still apply, and the error says so.
    pub(super) async fn write(&self, request: RaftRequest, place: Place, wait: Duration) -> Answer {
        let (answer, mut answered) = oneshot::channel();
        let ticket = self
            .book
            .put(request, place, answer)
            .map_err(|why| not_queued(&why))?;
        if let Ok(Ok(answer)) = tokio::time::timeout(wait, &mut answered).await {
            return answer;
        }
        match self.book.withdraw(ticket) {
            Withdrawn::InTime => Err(ProposeError::NotProposed(format!(
                "the request waited {} s behind others that no majority answered, and was taken out of the queue",
                wait.as_secs()
            ))),
            // the answer may have come just now
            Withdrawn::TooLate => answered.try_recv().unwrap_or_else(|_| {
                Err(ProposeError::MaybeApplied(format!(
                    "the entry did not commit within {} s (no majority answers this leader); it may still apply",
                    wait.as_secs()
                )))
            }),
        }
    }

    /// What was put together so far, for the page that shows how much a group carries.
    pub(super) fn stats(&self) -> BatchStats {
        self.book.state().batcher.stats().clone()
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.book.state().over = true;
        self.book.kick.notify_one();
    }
}

/// The answer to a request that found no place in the queue. It was not logged, so its sender may try again.
fn not_queued(why: &Refused) -> ProposeError {
    ProposeError::NotProposed(match why {
        Refused::Overloaded {
            account_queue_full: true,
        } => "too many writes of this drive are waiting".into(),
        Refused::Overloaded {
            account_queue_full: false,
        } => "too many writes are waiting".into(),
        Refused::Duplicate | Refused::TooBig => format!("the queue did not take it: {why}"),
    })
}

/// Hands what is due to `log`, one batch after the other. While one is on its way, the next one fills.
async fn run<L: Log>(log: Weak<L>, book: Arc<Book>) {
    loop {
        match book.next() {
            Next::Entry => {
                // before anything leaves the queue: what is left in it was certainly not logged
                let Some(log) = log.upgrade() else {
                    return;
                };
                if let Some(batch) = book.take() {
                    hand_over(&*log, batch).await;
                }
            }
            Next::At(due) => {
                tokio::select! {
                    () = tokio::time::sleep_until(due) => {}
                    () = book.kick.notified() => {}
                }
            }
            Next::Idle => book.kick.notified().await,
            Next::Over => return,
        }
    }
}

/// Logs a batch and gives each request its answer.
///
/// Mostly this is one entry. When somebody wrote the same object three times within the 2 ms, it is three entries, and only
/// the second and the third write of that object are in the later ones.
async fn hand_over<L: Log>(log: &L, batch: Batch<Waiting>) {
    let (entries, senders): (Vec<Vec<_>>, Vec<Vec<_>>) = entries_of(batch)
        .into_iter()
        .map(|entry| entry.into_iter().map(|w| (w.request, w.answer)).unzip())
        .unzip();
    let answers = log.append(entries).await;
    // a request without an answer hears that it may have applied: its sender is dropped here
    for (sender, answer) in senders
        .into_iter()
        .zip(answers)
        .flat_map(|(senders, answers)| senders.into_iter().zip(answers))
    {
        // whoever asked may be gone
        drop(sender.send(answer));
    }
}

/// The answers to the `many` requests of one entry, from the answer to the entry.
pub(super) fn deal(many: usize, answer: Answer) -> Vec<Answer> {
    match answer {
        Ok(RaftResponse::Batch(answers)) if answers.len() == many => {
            answers.into_iter().map(Ok).collect()
        }
        // nobody can say which answer is whose
        Ok(_) => vec![Err(no_answer()); many],
        Err(why) => vec![Err(why); many],
    }
}

/// What a request hears whose entry was logged and that got no answer.
pub(super) fn no_answer() -> ProposeError {
    ProposeError::MaybeApplied(
        "the entry gave no answer to this request; it may still apply".into(),
    )
}

/// The entries of a batch: no object is written twice in one of them, and every request is in the earliest one that takes
/// it.
fn entries_of(batch: Batch<Waiting>) -> Vec<Vec<Waiting>> {
    let mut entries: Vec<Vec<Waiting>> = Vec::new();
    // how many of the entries hold a write of that object already: the first ones, without a gap
    let mut written: BTreeMap<Target, usize> = BTreeMap::new();
    let requests = batch.requests.into_iter().map(|r| r.payload);
    for waiting in batch.internal.into_iter().chain(requests) {
        let at = match &waiting.target {
            None => 0,
            Some(target) => {
                let times = written.entry(target.clone()).or_insert(0);
                let at = *times;
                *times = times.saturating_add(1);
                at
            }
        };
        match entries.get_mut(at) {
            Some(entry) => entry.push(waiting),
            None => entries.push(vec![waiting]),
        }
    }
    entries
}

#[cfg(test)]
#[path = "batch_test.rs"]
mod tests;
