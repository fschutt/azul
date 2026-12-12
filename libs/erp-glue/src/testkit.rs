//! Stand-ins for the tests of every lane: a fixed clock, a counter of ids and an outbox that is a
//! `Vec`. The rules of design section 10: a deterministic clock, deterministic ids, no network, no
//! keyring, no file outside a temporary folder.
//!
//! lane L0: owns this file. A lane that needs another stand-in writes it in its own test files.

use crate::ctx::{Clock, IdSource, OutgoingMailDto, Outbox, ToolError};

/// A clock that always says the same day and the same time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FixedClock {
    /// The day `today` returns.
    pub date: chrono::NaiveDate,
    /// The time `now_ms` returns, in milliseconds since the Unix epoch.
    pub now_ms: i64,
}

impl FixedClock {
    /// A clock at `date` and `now_ms`.
    #[must_use]
    pub fn new(date: chrono::NaiveDate, now_ms: i64) -> FixedClock {
        FixedClock { date, now_ms }
    }
}

impl Clock for FixedClock {
    fn today(&self) -> chrono::NaiveDate {
        self.date
    }

    fn now_ms(&self) -> i64 {
        self.now_ms
    }
}

/// Ids that count: `inv-1`, `inv-2`, ... for the prefix `inv`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CounterIds {
    prefix: String,
    next: u64,
}

impl CounterIds {
    /// Ids of this prefix, from 1.
    #[must_use]
    pub fn new(prefix: &str) -> CounterIds {
        CounterIds { prefix: prefix.to_string(), next: 1 }
    }
}

impl IdSource for CounterIds {
    fn next(&mut self) -> String {
        let id = format!("{}-{}", self.prefix, self.next);
        self.next = self.next.saturating_add(1);
        id
    }
}

/// An outbox that keeps what was sent, so a test can read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VecOutbox {
    /// The mails sent, in order.
    pub sent: Vec<OutgoingMailDto>,
}

impl Outbox for VecOutbox {
    fn send(&mut self, mail: &OutgoingMailDto) -> Result<(), ToolError> {
        self.sent.push(mail.clone());
        Ok(())
    }
}

#[cfg(test)]
#[path = "testkit_test.rs"]
mod testkit_test;
