//! Orders that go on after their first answer.
//!
//! A desk carries out one order at a time, and whoever brought it waits for the answer on an open connection. An order that takes minutes would keep
//! every other one away meanwhile. So after a few seconds it goes on by itself, and the operator gets a ticket with which he asks for its end.
//!
//! *Example:* the operator has two hundred chunks checked. He hears "it goes on", can still look at the server meanwhile, and gets the result when he
//! asks again.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use azlin_orders::Does;
use futures::FutureExt as _;
use tokio::task::JoinHandle;

use crate::contract::orders::{StoreDone, StoreNo, Ticket};

/// What came of an order.
pub(super) type End = Result<StoreDone, StoreNo>;

/// So many orders stand here at most, those that go on and those that ended.
const MOST: usize = 8;

/// The orders that go on, and the ends that somebody may still ask for. The oldest one stands first.
#[derive(Default)]
pub(super) struct Later {
    runs: Mutex<VecDeque<Run>>,
}

struct Run {
    ticket: Ticket,
    does: Does,
    job: Job,
}

enum Job {
    Goes(JoinHandle<End>),
    Ended(End),
}

/// How it stands with the order of a ticket.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Stands {
    Goes,
    Ended(Does, End),
    /// It has left its place to newer ones, or the server has started again since.
    NotHere,
}

fn new_ticket() -> Ticket {
    let mut number = [0; 8];
    azlin_proto::random_bytes(&mut number);
    Ticket::new(u64::from_le_bytes(number))
}

impl Later {
    /// Lets `job` go on. `None`: so many go on already that nobody could ask for the end of this one. It goes on all the same.
    pub(super) fn keep(&self, does: Does, job: JoinHandle<End>) -> Option<Ticket> {
        let mut runs = self.runs.lock().unwrap_or_else(PoisonError::into_inner);
        if runs.len() >= MOST {
            runs.iter_mut().for_each(Run::look);
            let ended = runs
                .iter()
                .position(|run| matches!(run.job, Job::Ended(_)))?;
            runs.remove(ended);
        }
        let ticket = new_ticket();
        let job = Job::Goes(job);
        runs.push_back(Run { ticket, does, job });
        Some(ticket)
    }

    /// The end stays here after it was asked for, because the answer can get lost on its way.
    pub(super) fn look(&self, ticket: Ticket) -> Stands {
        let mut runs = self.runs.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(run) = runs.iter_mut().find(|run| run.ticket == ticket) else {
            return Stands::NotHere;
        };
        run.look();
        match &run.job {
            Job::Goes(_) => Stands::Goes,
            Job::Ended(end) => Stands::Ended(run.does, end.clone()),
        }
    }
}

impl Run {
    /// Takes the end over when it is there.
    fn look(&mut self) {
        let Job::Goes(job) = &mut self.job else {
            return;
        };
        if !job.is_finished() {
            return;
        }
        if let Some(end) = job.now_or_never() {
            self.job = Job::Ended(end.unwrap_or_else(|_| Err(broke_off())));
        }
    }
}

/// The program stopped in the middle of this order, because of a fault of its own.
pub(super) fn broke_off() -> StoreNo {
    StoreNo::Failed {
        why: "the server broke off while it did this. Its log says where".into(),
    }
}

#[cfg(test)]
#[path = "later_test.rs"]
mod tests;
