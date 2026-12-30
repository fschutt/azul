//! The leader tries a batch before it writes it (planning/architecture.md section 2.4: "the leader first applies each batch in a scratch
//! transaction that it rolls back, and appends only what passed").
//!
//! Example: ten requests wait. The fourth one writes a row and then fails a check. Its row is taken back, the client of the fourth
//! request gets `bad_request`, and the entry that goes into the log holds the other nine. The scratch transaction itself is always rolled
//! back; the real apply comes when the entry is committed.
//!
//! What a dry run cannot see: a server with another release may fail at an entry that this one could apply. For that there is
//! [`crate::crashloop`].

use std::panic::{catch_unwind, AssertUnwindSafe};

use azlin_regbase::LogIndex;
use azul_crypto::hash::sha384_parts;

/// The most requests of one batch: as many as the leader's queue puts into one entry (`azlin_metabatch::DEFAULT_MAX_REQUESTS`).
pub const MAX_BATCH: usize = 1_000;

/// The scratch transaction failed, with the words of the store. It is a fault of the store, not of a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ScratchFault(pub String);

/// Why a request did not apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyFailure {
    /// The request breaks a rule that the apply checks. The word is a fixed one of the program, never text of the request.
    Rule(&'static str),
    /// The store could not be read or written. Whether the request is good is not known.
    Store(ScratchFault),
}

/// SHA-384 over what a request answered and changed. The dry run and the real apply have to agree on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutcomeHash([u8; 48]);

impl OutcomeHash {
    /// The hash of an outcome that was written down as `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> OutcomeHash {
        OutcomeHash(sha384_parts(&[b"azlin-meta-outcome-1\0", bytes]))
    }
}

/// A transaction on the leader's own copy that is never committed. With SQLite: `BEGIN`, a `SAVEPOINT` for each request, `ROLLBACK`.
pub trait Scratch {
    /// One request of a batch.
    type Request;

    /// The last entry that this copy has applied. The scratch begins from there.
    ///
    /// # Errors
    /// The store does not answer.
    fn applied(&mut self) -> Result<LogIndex, ScratchFault>;

    /// Begins the part of one request.
    ///
    /// # Errors
    /// The store does not answer.
    fn savepoint(&mut self) -> Result<(), ScratchFault>;

    /// Applies one request with the function that the real apply uses, with the same number and the same time as the entry will have.
    ///
    /// # Errors
    /// The request breaks a rule, or the store fails.
    fn try_apply(&mut self, request: &Self::Request) -> Result<OutcomeHash, ApplyFailure>;

    /// Takes back what this request wrote.
    ///
    /// # Errors
    /// The store does not answer.
    fn rollback_to_savepoint(&mut self) -> Result<(), ScratchFault>;

    /// Keeps what this request wrote, for the requests behind it.
    ///
    /// # Errors
    /// The store does not answer.
    fn release_savepoint(&mut self) -> Result<(), ScratchFault>;

    /// Takes everything back. Called once at the end, also after a failure.
    ///
    /// # Errors
    /// The store does not answer.
    fn rollback_all(&mut self) -> Result<(), ScratchFault>;
}

/// The code panicked inside [`Contain::contain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panicked;

/// Runs code that may panic and comes back all the same.
///
/// A program whose panic hook ends the process needs its own one that tells the hook to wait: in azinit that is
/// `util::panics::guard_sync`. [`Unwind`] is for programs without such a hook.
pub trait Contain {
    /// # Errors
    /// `run` panicked.
    fn contain<T>(&self, run: impl FnOnce() -> T) -> Result<T, Panicked>;
}

/// [`std::panic::catch_unwind`]. It needs a build with `panic = "unwind"`, which the release of the node is.
#[derive(Debug, Clone, Copy)]
pub struct Unwind;

impl Contain for Unwind {
    fn contain<T>(&self, run: impl FnOnce() -> T) -> Result<T, Panicked> {
        catch_unwind(AssertUnwindSafe(run)).map_err(|_| Panicked)
    }
}

/// A request that goes into the entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted<R> {
    /// Its place in the batch, for the answer to its client.
    pub place: usize,
    pub request: R,
    /// What the real apply has to come to as well.
    pub outcome: OutcomeHash,
}

/// Why a request does not go into the entry. Its client gets `bad_request`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedWhy {
    /// It breaks the rule with this name.
    Rule(&'static str),
    /// The program panicked over it. It would have stopped every server.
    Panicked,
}

/// A request that does not go into the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused {
    /// Its place in the batch.
    pub place: usize,
    pub why: RefusedWhy,
}

/// What became of a batch. The entry holds the requests of `accepted` in this order and no others; with none of them the leader writes no
/// entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRun<R> {
    pub accepted: Vec<Accepted<R>>,
    pub refused: Vec<Refused>,
}

/// Why there is no answer about the batch. No request is refused then: the leader tries the batch again.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DryRunError {
    #[error("a batch of {count} requests; one entry holds at most {MAX_BATCH}")]
    TooBig { count: usize },
    /// The log holds entries that this copy has not applied yet. On an older state a request can pass that fails on the real one.
    #[error("the log ends at entry {log}, the leader's copy stands at {copy}")]
    CopyIsBehind { copy: LogIndex, log: LogIndex },
    #[error("the scratch transaction failed: {0}")]
    Scratch(#[from] ScratchFault),
}

/// Tries every request of `batch` in its order and says which ones may be written. `log_end` is the last entry that the leader's log holds.
///
/// # Errors
/// The batch is too big, the copy stands behind the log, or the scratch transaction failed.
///
/// Caller: the leader, between its queue and its log.
pub fn dry_run_batch<S: Scratch>(
    scratch: &mut S,
    batch: Vec<S::Request>,
    log_end: LogIndex,
    contain: &impl Contain,
) -> Result<DryRun<S::Request>, DryRunError> {
    if batch.len() > MAX_BATCH {
        return Err(DryRunError::TooBig { count: batch.len() });
    }
    let tried = try_all(scratch, batch, log_end, contain);
    let undone = scratch.rollback_all();
    let run = tried?;
    undone?;
    Ok(run)
}

fn try_all<S: Scratch>(
    scratch: &mut S,
    batch: Vec<S::Request>,
    log_end: LogIndex,
    contain: &impl Contain,
) -> Result<DryRun<S::Request>, DryRunError> {
    let copy = scratch.applied()?;
    if copy != log_end {
        return Err(DryRunError::CopyIsBehind { copy, log: log_end });
    }
    let mut run = DryRun {
        accepted: Vec::with_capacity(batch.len()),
        refused: Vec::new(),
    };
    for (place, request) in batch.into_iter().enumerate() {
        scratch.savepoint()?;
        let why = match contain.contain(|| scratch.try_apply(&request)) {
            Ok(Ok(outcome)) => {
                scratch.release_savepoint()?;
                run.accepted.push(Accepted {
                    place,
                    request,
                    outcome,
                });
                continue;
            }
            Ok(Err(ApplyFailure::Store(fault))) => return Err(DryRunError::Scratch(fault)),
            Ok(Err(ApplyFailure::Rule(rule))) => RefusedWhy::Rule(rule),
            Err(Panicked) => RefusedWhy::Panicked,
        };
        scratch.rollback_to_savepoint()?;
        run.refused.push(Refused { place, why });
    }
    Ok(run)
}

/// The real apply came to something else than the dry run. So the apply depends on more than the entry (a clock, the order of a hash
/// table), and two servers can drift apart. An operator has to be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Divergence {
    #[error("request {place} of the entry came to another outcome than in the dry run")]
    Outcome { place: usize },
    #[error("the dry run had {tried} requests, the entry {applied}")]
    Count { tried: usize, applied: usize },
}

/// Compares the outcomes of the dry run with those of the real apply of the same entry, in the entry's order.
///
/// # Errors
/// They differ.
///
/// Caller: the leader, after its own apply.
pub fn compare_outcomes(tried: &[OutcomeHash], applied: &[OutcomeHash]) -> Result<(), Divergence> {
    if tried.len() != applied.len() {
        return Err(Divergence::Count {
            tried: tried.len(),
            applied: applied.len(),
        });
    }
    match tried.iter().zip(applied).position(|(a, b)| a != b) {
        Some(place) => Err(Divergence::Outcome { place }),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "dryrun_test.rs"]
mod tests;
