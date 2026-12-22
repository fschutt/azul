//! The daily pass: "a period ends unpaid, a downgrade ... the payments service's daily pass" (planning/architecture.md
//! 4.1, flow row 3; "an entitlement for the lower plan -> the metadata group sets read-only (6.10 V7)"; build unit S13,
//! lane W1-S13a).
//!
//! One bounded page of accounts at a time ([`MAX_PAGE`]), by keyset: the caller keeps the page token and calls again
//! until [`DailyPage::next`] is none. For each account the store lists, the pass issues
//!
//! - a LAPSE when the period ended before `today` and the latest entitlement does not say so yet: ONE new version with
//!   `state: Lapsed` (N8); the pass the same day or the next finds the account no longer due;
//! - else the draft that is still OWED (the version was applied, the hand-over was never marked: a crash, N17).
//!
//! A failed page read is an error, never "no more accounts" (N9): the pass resumes from the token it was given. A store
//! failure while an account is settled ends the page with the error too; what was written for the accounts before it is
//! owed and comes out again on the next call of the same page. An account the pass cannot settle for its own reason (a
//! tier the book lost) is listed in [`DailyPage::skipped`] and the page goes on; the account stays due.

use crate::draft::EntitlementDraft;
use crate::ids::{AccountId, Day};
use crate::ledger::{Ledger, LedgerError};
use crate::plan::PlanBook;
use crate::store::{AccountStore, PageToken, MAX_PAGE};

/// An account the pass could not settle, and why. It stays due: the next pass tries again, and a person looks at it.
///
/// Seam: first caller is S13-INT-3's daily tick, which pages on a non-empty list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The account.
    pub account: AccountId,
    /// Why it was not settled.
    pub why: LedgerError,
}

/// One page of the daily pass.
///
/// Seam: first caller is S13-INT-3's daily tick, which hands every draft over and keeps `next`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyPage {
    /// The entitlements to issue: lapses and owed drafts.
    pub drafts: Vec<EntitlementDraft>,
    /// Where the next page starts; none: this was the last page.
    pub next: Option<PageToken>,
    /// The accounts of the page that could not be settled.
    pub skipped: Vec<Skipped>,
}

/// 4.1 "a period ends unpaid, a downgrade ... the payments service's daily pass": settles one page of due accounts.
///
/// # Errors
///
/// [`LedgerError::Store`] when the page could not be read or a store failure ended the page (call again with the same
/// `page`), [`LedgerError::PageTooLarge`] when the store listed more than [`MAX_PAGE`] accounts.
///
/// Seam: first caller is S13-INT-3's daily tick (the payments service's own timer).
pub fn daily_pass<S: AccountStore, P: PlanBook + ?Sized>(
    ledger: &mut Ledger<'_, S, P>,
    today: Day,
    page: PageToken,
) -> Result<DailyPage, LedgerError> {
    let (accounts, next) = ledger
        .store()
        .accounts_due(today, page, MAX_PAGE)
        .map_err(LedgerError::Store)?;
    if accounts.len() > MAX_PAGE {
        return Err(LedgerError::PageTooLarge);
    }
    let mut drafts = Vec::new();
    let mut skipped = Vec::new();
    for account in accounts {
        match ledger.settle_due(&account, today) {
            Ok(Some(draft)) => drafts.push(draft),
            Ok(None) => {}
            Err(LedgerError::Store(error)) => return Err(LedgerError::Store(error)),
            Err(why) => skipped.push(Skipped { account, why }),
        }
    }
    Ok(DailyPage {
        drafts,
        next,
        skipped,
    })
}
