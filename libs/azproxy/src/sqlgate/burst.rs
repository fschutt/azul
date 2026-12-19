//! The burst gate of a site's relay (DESIGN 4.11): under load a query waits in a bounded queue for a few seconds instead of
//! failing, and only past its deadline is it answered with 503 and Retry-After.
//!
//! - At most `max_running` queries of the site run on its database at once.
//! - Reads wait in one queue and writes in another, each with a cap; a full queue answers at once with Retry-After.
//! - Writes start in the order they came, never reordered among themselves. A free place goes to the oldest write first, then to
//!   the oldest read.
//! - A query that waited past `deadline_ms` leaves the queue with Retry-After; it never ran, so nothing is half done.
//! - Retry-After is the time the queue ahead needs at the measured pace, from 1 to `max_retry_after_s` seconds.
//! - No clock, no threads and no I/O: the relay passes the time in milliseconds and runs what [`Gate::poll`] gives it. Every
//!   number is capped; nothing grows without a limit and nothing panics.

use std::collections::VecDeque;

/// The settings of the gate of one site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub max_running: usize,
    pub max_queued_reads: usize,
    pub max_queued_writes: usize,
    pub deadline_ms: u64,
    pub max_retry_after_s: u64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { max_running: 8, max_queued_reads: 256, max_queued_writes: 64, deadline_ms: 5_000, max_retry_after_s: 30 }
    }
}

impl Settings {
    pub const HARD: Settings = Settings { max_running: 256, max_queued_reads: 16_384, max_queued_writes: 4_096, deadline_ms: 60_000, max_retry_after_s: 300 };

    /// Each number inside its hard cap, and at least one place to run.
    #[must_use]
    pub fn capped(self) -> Settings {
        let hard = Settings::HARD;
        Settings {
            max_running: self.max_running.clamp(1, hard.max_running),
            max_queued_reads: self.max_queued_reads.min(hard.max_queued_reads),
            max_queued_writes: self.max_queued_writes.min(hard.max_queued_writes),
            deadline_ms: self.deadline_ms.min(hard.deadline_ms),
            max_retry_after_s: self.max_retry_after_s.clamp(1, hard.max_retry_after_s),
        }
    }
}

/// Whether a query reads or writes. A session setting is answered by the relay itself and never comes here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Read,
    Write,
}

/// The answer of [`Gate::admit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// Run it now; call [`Gate::finish`] with the ticket when it is done.
    Run(u64),
    /// It waits; [`Gate::poll`] names it when it may run or when its deadline is over.
    Queued(u64),
    /// The queue is full: answer 503 with this Retry-After (seconds).
    Busy { retry_after_s: u64 },
}

/// What [`Gate::poll`] decided.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Polled {
    /// Tickets that may run now, in the order to start them.
    pub start: Vec<u64>,
    /// Tickets past their deadline, each with its Retry-After (seconds): answer 503.
    pub expired: Vec<(u64, u64)>,
}

/// The counts of a gate, for the measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub ran_at_once: u64,
    pub queued: u64,
    pub started_from_queue: u64,
    pub busy: u64,
    pub expired: u64,
    /// The longest wait of a query that ran, in milliseconds.
    pub longest_wait_ms: u64,
}

struct Waiting {
    ticket: u64,
    since_ms: u64,
}

/// The gate of one site.
pub struct Gate {
    settings: Settings,
    running: Vec<(u64, u64)>,
    reads: VecDeque<Waiting>,
    writes: VecDeque<Waiting>,
    next: u64,
    /// The mean time a query runs, in microseconds (a moving mean, 1/8 weight of the newest).
    mean_us: u64,
    pub counts: Counts,
}

impl Gate {
    #[must_use]
    pub fn new(settings: Settings) -> Gate {
        let settings = settings.capped();
        Gate { settings, running: Vec::with_capacity(settings.max_running), reads: VecDeque::new(), writes: VecDeque::new(), next: 1, mean_us: 20_000, counts: Counts::default() }
    }

    #[must_use]
    pub fn running(&self) -> usize {
        self.running.len()
    }

    #[must_use]
    pub fn waiting(&self) -> (usize, usize) {
        (self.reads.len(), self.writes.len())
    }

    fn ticket(&mut self) -> u64 {
        let ticket = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        ticket
    }

    /// Seconds until the queue ahead of a new query is through, at the measured pace.
    #[must_use]
    pub fn retry_after_s(&self) -> u64 {
        let ahead = (self.reads.len() + self.writes.len() + self.running.len()) as u64;
        let micros = ahead.saturating_mul(self.mean_us) / self.settings.max_running as u64;
        micros.div_ceil(1_000_000).clamp(1, self.settings.max_retry_after_s)
    }

    /// A query arrives.
    pub fn admit(&mut self, lane: Lane, now_ms: u64) -> Admit {
        let free = self.running.len() < self.settings.max_running;
        // A read may pass the queue only when nothing waits; a write only when no write waits (writes keep their order).
        let first = match lane {
            Lane::Read => self.reads.is_empty() && self.writes.is_empty(),
            Lane::Write => self.writes.is_empty(),
        };
        if free && first {
            let ticket = self.ticket();
            self.running.push((ticket, now_ms));
            self.counts.ran_at_once += 1;
            return Admit::Run(ticket);
        }
        let (queue, cap) = match lane {
            Lane::Read => (&self.reads, self.settings.max_queued_reads),
            Lane::Write => (&self.writes, self.settings.max_queued_writes),
        };
        if queue.len() >= cap || self.settings.deadline_ms == 0 {
            self.counts.busy += 1;
            return Admit::Busy { retry_after_s: self.retry_after_s() };
        }
        let ticket = self.ticket();
        let waiting = Waiting { ticket, since_ms: now_ms };
        match lane {
            Lane::Read => self.reads.push_back(waiting),
            Lane::Write => self.writes.push_back(waiting),
        }
        self.counts.queued += 1;
        Admit::Queued(ticket)
    }

    /// A query that ran is done (or failed). An unknown ticket changes nothing.
    pub fn finish(&mut self, ticket: u64, now_ms: u64) {
        if let Some(at) = self.running.iter().position(|(have, _)| *have == ticket) {
            let (_, since) = self.running.swap_remove(at);
            let took_us = now_ms.saturating_sub(since).saturating_mul(1_000).min(60_000_000);
            self.mean_us = (self.mean_us.saturating_mul(7).saturating_add(took_us)) / 8;
        }
    }

    /// A query that was queued and is no longer wanted (the client went away). An unknown ticket changes nothing.
    pub fn cancel(&mut self, ticket: u64) {
        self.reads.retain(|waiting| waiting.ticket != ticket);
        self.writes.retain(|waiting| waiting.ticket != ticket);
    }

    /// The queries that may start now, and the ones past their deadline. Call it after [`Gate::finish`] and on a timer.
    pub fn poll(&mut self, now_ms: u64) -> Polled {
        let mut polled = Polled::default();
        let deadline = self.settings.deadline_ms;
        for queue in [&mut self.reads, &mut self.writes] {
            while queue.front().is_some_and(|waiting| now_ms.saturating_sub(waiting.since_ms) >= deadline) {
                if let Some(waiting) = queue.pop_front() {
                    polled.expired.push((waiting.ticket, 0));
                }
            }
        }
        let retry = self.retry_after_s();
        for expired in &mut polled.expired {
            expired.1 = retry;
        }
        self.counts.expired += polled.expired.len() as u64;
        while self.running.len() < self.settings.max_running {
            let Some(waiting) = self.writes.pop_front().or_else(|| self.reads.pop_front()) else { break };
            self.counts.longest_wait_ms = self.counts.longest_wait_ms.max(now_ms.saturating_sub(waiting.since_ms));
            self.counts.started_from_queue += 1;
            self.running.push((waiting.ticket, now_ms));
            polled.start.push(waiting.ticket);
        }
        polled
    }
}

#[cfg(test)]
#[path = "burst_test.rs"]
mod tests;
