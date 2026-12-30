//! How long a client waits for its answer.
//!
//! The store may stay silent for a minute: a server does not answer, or the metadata group has no leader. The client
//! hears in [`Rules::answer`](super::verbs::Rules::answer) what is known, and does not have to guess. A question that
//! only reads is dropped then. One that writes is a task of its own and is never dropped in the middle, because the
//! bytes that are on the disks have to get their name or be given up.
//!
//! What such a client hears hangs on one line in the work: before it nothing was done, behind it something may have
//! been. One example: the bytes of a head are on the disks, and the commit was not asked for yet. When the time runs
//! out here, the line is closed, the client hears "nothing was done", and the work gives the bytes up when it gets to
//! the line. So no head counts of which a client was told that it does not.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::task::{JoinError, JoinHandle};
use tokio::time::{timeout, timeout_at, Instant};

use super::answer::Refused;

/// The line in a piece of work behind which something may have been done.
#[derive(Debug, Clone, Default)]
pub(super) struct Line(Arc<Mutex<At>>);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum At {
    #[default]
    Before,
    /// The work is over it.
    Behind,
    /// The client was told that nothing was done, so the work stops at the line.
    Closed,
}

/// Whether the work may go over the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) enum Crossing {
    Goes,
    /// It undoes what it has done so far, and ends.
    Closed,
}

/// Whether nothing was done, and nothing will be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) enum Closing {
    NothingDone,
    TooLate,
}

impl Line {
    /// For work that may have done something from its first moment on.
    pub fn behind() -> Line {
        Line(Arc::new(Mutex::new(At::Behind)))
    }

    /// The work gets to the line.
    pub fn cross(&self) -> Crossing {
        let mut at = self.held();
        match *at {
            At::Before | At::Behind => {
                *at = At::Behind;
                Crossing::Goes
            }
            At::Closed => Crossing::Closed,
        }
    }

    /// The time is over.
    pub fn close(&self) -> Closing {
        let mut at = self.held();
        match *at {
            At::Before | At::Closed => {
                *at = At::Closed;
                Closing::NothingDone
            }
            At::Behind => Closing::TooLate,
        }
    }

    fn held(&self) -> MutexGuard<'_, At> {
        self.0.lock().unwrap_or_else(|broken| broken.into_inner())
    }
}

/// What a client hears when the time runs out behind the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BehindTheLine {
    /// The metadata group has the entry, and nobody knows for how long: "it may have been done".
    MayBeDone,
    /// It is done, and the answer comes in a moment.
    IsDone,
}

/// What became of a task that writes. It goes on when its time is over.
pub(super) async fn answer_of<T>(
    mut task: JoinHandle<Result<T, Refused>>,
    line: &Line,
    limit: Duration,
    behind: BehindTheLine,
) -> Result<T, Refused> {
    if let Ok(ended) = timeout(limit, &mut task).await {
        return said(ended);
    }
    log::info!(target: "azlin::native", "azlin/1: the store needs more than {limit:?} for a write");
    match (line.close(), behind) {
        (Closing::NothingDone, _) => Err(Refused::TooFew),
        (Closing::TooLate, BehindTheLine::MayBeDone) => Err(Refused::NotNow),
        (Closing::TooLate, BehindTheLine::IsDone) => said(task.await),
    }
}

fn said<T>(ended: Result<Result<T, Refused>, JoinError>) -> Result<T, Refused> {
    ended.unwrap_or_else(|why| {
        // how far it came is not known
        log::error!(target: "azlin::native", "azlin/1: a write broke off: {why}");
        Err(Refused::NotNow)
    })
}

/// A question that can be dropped at any point. `late` is what the client hears when its time is over.
pub(super) async fn in_time<T>(
    limit: Duration,
    late: Refused,
    work: impl Future<Output = Result<T, Refused>>,
) -> Result<T, Refused> {
    // policy: a time that is over is an answer of its own, and the caller names it
    timeout(limit, work).await.unwrap_or(Err(late))
}

/// The end of a time that several pieces of work share.
#[derive(Debug, Clone, Copy)]
pub(super) struct End(Instant);

impl End {
    pub fn after(limit: Duration) -> End {
        End(Instant::now() + limit)
    }

    /// What `work` says, or `late`.
    pub async fn or<T>(self, late: T, work: impl Future<Output = T>) -> T {
        // policy: a time that is over is an answer of its own, and the caller names it
        timeout_at(self.0, work).await.unwrap_or(late)
    }
}

#[cfg(test)]
#[path = "limit_test.rs"]
mod tests;
