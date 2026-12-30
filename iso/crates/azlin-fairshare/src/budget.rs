//! What an account may download in one month at full speed.
//!
//! This is about money and not about room. The provider of a server charges for what goes out beyond the traffic that
//! is included. An account that gives out a file to thousands of people would cost more than it pays. So after a few
//! times the size of its plan its downloads become slow, also on an empty line, until the month is over. They never
//! stop.

use azlin_proto::time::civil_from_days;
use azlin_proto::units::{ByteSize, Clock, Throughput, UnixSecs};

use crate::plan::Pace;

/// One month of the calendar, in UTC. A later month is greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MonthKey(i64);

impl MonthKey {
    /// `now` is the time that the leader stamped, so all servers begin the month together.
    #[must_use]
    pub fn of<C: Clock>(now: UnixSecs<C>) -> MonthKey {
        let (year, month, _) = civil_from_days(now.get().div_euclid(86_400));
        MonthKey(year * 12 + i64::from(month) - 1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetRules {
    /// The size of the plan.
    pub quota: ByteSize,
    /// So many times the size of the plan are fast.
    pub factor: u32,
    /// The pace after that.
    pub slow: Throughput,
}

/// The downloads of one account in one month, with those of its public links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadBudget {
    rules: BudgetRules,
    month: MonthKey,
    bytes: ByteSize,
}

impl DownloadBudget {
    /// `so_far` is what the rows say about this month. There is no way to leave it out: somebody who could not read
    /// the rows has an error, and not an account that has downloaded 0 bytes.
    #[must_use]
    pub const fn new(rules: BudgetRules, month: MonthKey, so_far: ByteSize) -> DownloadBudget {
        DownloadBudget {
            rules,
            month,
            bytes: so_far,
        }
    }

    /// The account has another plan now. What it downloaded this month stays.
    pub fn change(&mut self, rules: BudgetRules) {
        self.rules = rules;
    }

    pub fn add(&mut self, month: MonthKey, bytes: ByteSize) {
        // An earlier month comes from a clock that went back. Its bytes belong to the month that is running, or
        // everybody could start again by asking a server with a wrong clock.
        if month > self.month {
            self.month = month;
            self.bytes = ByteSize::ZERO;
        }
        self.bytes = self.bytes.saturating_add(bytes);
    }

    #[must_use]
    pub const fn so_far(&self) -> (MonthKey, ByteSize) {
        (self.month, self.bytes)
    }

    /// How fast downloads may be. `AtMost` begins with the first byte beyond the limit.
    #[must_use]
    pub fn pace(&self, month: MonthKey) -> Pace {
        let fast = self
            .rules
            .quota
            .saturating_mul(u64::from(self.rules.factor));
        if month <= self.month && self.bytes > fast {
            Pace::AtMost(self.rules.slow)
        } else {
            Pace::Free
        }
    }
}

#[cfg(test)]
#[path = "budget_test.rs"]
mod tests;
