//! What happens to metered storage while its account has no credit, as data. The days are the ones
//! every unpaid Azlin drive has ([`azlin_contract::UNPAID_DAYS`]): one rule for both.

use azlin_contract::{UnpaidDays, UNPAID_DAYS};

/// Metered storage without credit: writes stop at once, because each one costs money that is not
/// there (a drive has a fixed size and takes writes through the grace days). Reads go on until
/// the grace days and the read-only days are over. Then the files go to one offline copy; nothing
/// is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageRule {
    pub days: UnpaidDays,
    /// The unpaid days after which the account's status shows a reminder with the days left.
    pub remind_after: u32,
}

/// The rule of every account.
pub static STORAGE_RULE: StorageRule = StorageRule { days: UNPAID_DAYS, remind_after: 30 };

impl StorageRule {
    /// The unpaid days after which the files go to offline storage (104).
    #[must_use]
    pub fn archive_after(&self) -> u32 {
        u32::try_from(self.days.lock).unwrap_or(u32::MAX)
    }

    /// The days left before that.
    #[must_use]
    pub fn days_left(&self, unpaid_days: u32) -> u32 {
        self.archive_after().saturating_sub(unpaid_days)
    }
}

#[cfg(test)]
#[path = "rule_test.rs"]
mod tests;
