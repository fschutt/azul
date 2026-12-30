//! What the people of an account hear about it with each new credential: that its paid time ends, or that it is
//! closed.
//!
//! No e-mail reminds anybody, so the line in the app is the only word. It follows the same days as
//! [`derive_state`](super::derive_state), and changes nothing itself:
//!
//! | since | what the people hear |
//! |---|---|
//! | a week before the paid time ends | [`AccountNotice::EndsSoon`] |
//! | the end of the paid time | [`AccountNotice::Ended`], for two weeks |
//! | the first second after these two weeks | [`AccountNotice::ReadOnly`], until somebody pays |
//!
//! Nobody hears of the money where a payment would change nothing, because the line has a button "Pay" beside it.
//! Of an account that is banned the people hear the day on which it closes. Of one whose files lie in the archive its
//! owners and admins hear just that: nobody else gets a credential for it, and theirs opens no file, so without a word
//! an empty window would be all that they see. Of one that its owner is deleting they hear nothing here. An account
//! that nobody pays for, and one that is paid for long enough, have no notice either.

use azlin_contract::ReadOnlyWhy;
use azlin_creds::AccountNotice;
use azlin_keys::Span;
use azlin_regbase::{DayStart, LeaderTime};

use super::lifecycle::WRITABLE_GRACE;
use crate::rows::{AccountRow, AccountState};

/// How long before the end of the paid time the people hear of it: 7 days.
pub const ENDS_SOON: Span = Span::days(7);

/// The notice about `account` at `now`.
///
/// Caller: azinit's `registry::issue`, which puts it beside the credential.
pub fn notice(account: &AccountRow, now: LeaderTime) -> Option<AccountNotice> {
    if let Some(closes_on) = account.ban_until {
        return Some(AccountNotice::Banned { closes_on });
    }
    match account.state {
        AccountState::Archived => Some(AccountNotice::Archived),
        // Whoever stops this deletion finds the files still in the archive.
        AccountState::Deleting if account.holds.contains(ReadOnlyWhy::Archived) => {
            Some(AccountNotice::Archived)
        }
        // A payment does not end a deletion.
        AccountState::Deleting => None,
        AccountState::Writable | AccountState::ReadOnly | AccountState::Locked => {
            paid_until(account.period_until?, now)
        }
    }
}

fn paid_until(ends_on: DayStart, now: LeaderTime) -> Option<AccountNotice> {
    // A day that no calendar has any more never comes.
    let read_only_from = ends_on.plus_days(WRITABLE_GRACE)?;
    // An end in the first week of 1970 has no day a week before it.
    let soon = ends_on.minus_days(ENDS_SOON);
    if now > read_only_from.start() {
        Some(AccountNotice::ReadOnly { ended_on: ends_on })
    } else if now >= ends_on.start() {
        Some(AccountNotice::Ended {
            ended_on: ends_on,
            read_only_from,
        })
    } else if soon.is_none_or(|soon| now >= soon.start()) {
        Some(AccountNotice::EndsSoon { ends_on })
    } else {
        None
    }
}
