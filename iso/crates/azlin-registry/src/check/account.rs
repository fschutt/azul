//! What an account lets its people do now: work as always, only read, or nothing.
//!
//! The row of an account says it in four fields: its state, the reasons that stop it, the end of a
//! ban, and that it is being deleted. [`access`] makes one word of them, and the table of that word
//! ([`DriveAccess::permits`]) is the one that the storage servers and the apps use as well.
//!
//! ```text
//!  not paid since May ──► ReadOnly(Unpaid) ──► reads yes, writes no, deletes yes
//!  banned until 3 June ─► Banned ───────────► reads yes, the rest no; from 3 June on: Closed
//! ```

use azlin_contract::{BucketOp, DriveAccess, ReadOnlyWhy};
use azlin_regbase::LeaderTime;

use crate::account::ban;
use crate::apply::{Code, Refusal};
use crate::rows::{AccountRow, AccountState, Holds};

/// The reasons that can stop an account, the strictest first. While somebody used the recovery code
/// or the account is being closed, no change is taken. While its files are moved, no new entry of
/// them. The operator and an unpaid bill stop only what adds something.
const STRICTEST_FIRST: [ReadOnlyWhy; 5] = [
    ReadOnlyWhy::LockdownPending,
    ReadOnlyWhy::Closing,
    ReadOnlyWhy::Moving,
    ReadOnlyWhy::Operator,
    ReadOnlyWhy::Unpaid,
];

fn strictest(holds: Holds) -> Option<ReadOnlyWhy> {
    STRICTEST_FIRST.into_iter().find(|why| holds.contains(*why))
}

/// What the account lets its people do at `now`.
///
/// A row that says two things counts by the stricter one. Example: an unpaid account whose owner
/// has asked for its deletion is read and takes no change, not even a delete.
pub fn access(row: &AccountRow, now: LeaderTime) -> DriveAccess {
    if ban::is_over(row.ban_until, now) || row.holds.contains(ReadOnlyWhy::Archived) {
        return DriveAccess::Closed;
    }
    match row.state {
        AccountState::Locked | AccountState::Archived => return DriveAccess::Closed,
        AccountState::Writable | AccountState::ReadOnly | AccountState::Deleting => {}
    }
    if row.ban_until.is_some() {
        return DriveAccess::Banned;
    }
    match (row.state, strictest(row.holds)) {
        (AccountState::Deleting, Some(ReadOnlyWhy::LockdownPending)) => {
            DriveAccess::ReadOnly(ReadOnlyWhy::LockdownPending)
        }
        (AccountState::Deleting, _) => DriveAccess::ReadOnly(ReadOnlyWhy::Closing),
        (_, Some(why)) => DriveAccess::ReadOnly(why),
        // a row without a reason does not say "not paid", so nobody hears that
        (AccountState::ReadOnly, None) => DriveAccess::ReadOnly(ReadOnlyWhy::Unknown),
        (AccountState::Writable, None) => DriveAccess::Writable,
        (AccountState::Locked | AccountState::Archived, None) => DriveAccess::Closed,
    }
}

/// Why an account does not take something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountSays {
    /// It is read, and takes less than this.
    ReadOnly(ReadOnlyWhy),
    /// It is banned and may be read for some more days.
    Banned,
    /// It is closed: also nothing is read.
    Closed,
}

impl Refusal for AccountSays {
    /// `Locked` is the word for a lock on one object, so it is not used here.
    fn code(&self) -> Code {
        Code::Forbidden
    }

    fn reason(&self) -> &'static str {
        match self {
            AccountSays::ReadOnly(why) => match why {
                ReadOnlyWhy::Unpaid => "account_unpaid",
                ReadOnlyWhy::LockdownPending => "account_lockdown",
                ReadOnlyWhy::Operator => "account_held",
                ReadOnlyWhy::Archived => "account_archived",
                ReadOnlyWhy::Moving => "account_moving",
                ReadOnlyWhy::Closing => "account_closing",
                ReadOnlyWhy::Unknown => "account_read_only",
            },
            AccountSays::Banned => "account_banned",
            AccountSays::Closed => "account_closed",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// Whether the account takes `op` at `now`.
///
/// # Errors
/// It does not, and why.
pub fn takes(row: &AccountRow, now: LeaderTime, op: BucketOp) -> Result<(), AccountSays> {
    let access = access(row, now);
    if access.permits(op) {
        return Ok(());
    }
    Err(match access {
        DriveAccess::ReadOnly(why) => AccountSays::ReadOnly(why),
        DriveAccess::Banned => AccountSays::Banned,
        // a writable account takes everything, so it never comes here
        DriveAccess::Closed | DriveAccess::Writable => AccountSays::Closed,
    })
}
