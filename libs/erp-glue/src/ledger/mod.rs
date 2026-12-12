//! The ledger: posting and reversing a journal entry, the trial balance and the books' invariants.
//!
//! This is the one cross-lane signature of design section 14.3: lane L3a writes it, lane L3b and
//! lane L5 call it. Lane L0 wrote the types and the shells. A shell returns
//! [`PostError::NotBuilt`] until L3a fills it.
//!
//! The three invariants every scene load and every rule test checks:
//!
//! - G1: every posted entry balances (the debit sum equals the credit sum per entry);
//! - G2: the trial balance over all posted lines is zero;
//! - G3: `stock_levels.quantity_on_hand` equals the signed sum of `stock_movements` per product and
//!   warehouse.
//!
//! lane L3a: owns this folder (`ledger/**`): accounting, ap, ar, assets and banking tools and the
//! posting core. It keeps the signatures below.

use std::fmt;

use azul_erp_core::db::{DbError, ErpDb};
use azul_erp_core::error::ErpError;
use serde::{Deserialize, Serialize};

use crate::ctx::{Ctx, ToolRegistry};

/// A journal entry that is posted: its id and its number.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostedEntry {
    /// The id of the entry.
    pub id: String,
    /// The number of the entry, gap-free per period.
    pub number: String,
}

/// One row of the trial balance: an account and its debit and credit sums, in minor units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrialRow {
    /// The account.
    pub account_id: String,
    /// The sum of the debits, in minor units.
    pub debit: i64,
    /// The sum of the credits, in minor units.
    pub credit: i64,
}

/// Why an entry was not posted or reversed. A refused entry stays as it was: no line changes and no
/// number is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostError {
    /// The debits and the credits of the entry differ.
    Unbalanced {
        /// The debit sum, in minor units.
        debit: i64,
        /// The credit sum, in minor units.
        credit: i64,
    },
    /// The line with this number has an amount on both sides.
    LineHasBothSides(u32),
    /// A line has a negative amount.
    NegativeAmount,
    /// A line is on an account that is not active.
    AccountInactive(String),
    /// A line is on an account that does not exist.
    UnknownAccount(String),
    /// The entry is posted already and cannot change.
    AlreadyPosted,
    /// The entry is not posted, so it cannot be reversed.
    NotPosted,
    /// The entry is dated in a closed or locked period.
    PeriodClosed {
        /// The period.
        period: String,
    },
    /// This device is not the one that posts legal documents.
    NoPostingDevice,
    /// The function is not built yet.
    NotBuilt(ErpError),
}

impl fmt::Display for PostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unbalanced { debit, credit } => {
                write!(f, "the entry does not balance: debit {debit}, credit {credit} (minor units)")
            }
            Self::LineHasBothSides(line) => write!(f, "line {line} has a debit and a credit"),
            Self::NegativeAmount => write!(f, "a line has a negative amount"),
            Self::AccountInactive(account) => write!(f, "the account {account} is not active"),
            Self::UnknownAccount(account) => write!(f, "the account {account} does not exist"),
            Self::AlreadyPosted => write!(f, "the entry is posted already and cannot change"),
            Self::NotPosted => write!(f, "the entry is not posted"),
            Self::PeriodClosed { period } => write!(f, "the period {period} is closed"),
            Self::NoPostingDevice => write!(f, "only the posting device posts legal documents"),
            Self::NotBuilt(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for PostError {}

impl From<ErpError> for PostError {
    fn from(error: ErpError) -> Self {
        Self::NotBuilt(error)
    }
}

/// Posts the draft entry `entry_id`: checks it, gives it the next number, marks it posted and
/// writes its audit row, all in one transaction.
///
/// lane L3a
///
/// # Errors
///
/// A [`PostError`] that says why the entry stays a draft.
pub fn post_journal_entry(ctx: &mut Ctx, entry_id: &str) -> Result<PostedEntry, PostError> {
    let _ = (ctx, entry_id);
    Err(ErpError::not_built("post_journal_entry", "L3a").into())
}

/// Reverses the posted entry `entry_id` with a new entry dated `on`: debits and credits swapped,
/// linked to the first, which becomes reversed.
///
/// lane L3a
///
/// # Errors
///
/// A [`PostError`]; [`PostError::NotPosted`] for an entry that is not posted or is reversed
/// already, [`PostError::PeriodClosed`] when `on` is in a closed period.
pub fn reverse_journal_entry(ctx: &mut Ctx, entry_id: &str, on: chrono::NaiveDate, reason: &str) -> Result<PostedEntry, PostError> {
    let _ = (ctx, entry_id, on, reason);
    Err(ErpError::not_built("reverse_journal_entry", "L3a").into())
}

/// The trial balance: every account with its debit and credit sums over the posted lines, of one
/// fiscal year or of all.
///
/// lane L3a
///
/// # Errors
///
/// A [`DbError`].
pub fn trial_balance(ctx: &Ctx, year: Option<i32>) -> Result<Vec<TrialRow>, DbError> {
    let _ = (ctx, year);
    Err(ErpError::not_built("trial_balance", "L3a").into())
}

/// Checks the invariants G1, G2 and G3 on `db`; the reason names the failing entry.
///
/// lane L3a
///
/// # Errors
///
/// The reason, as a sentence.
pub fn check_invariants(db: &dyn ErpDb) -> Result<(), String> {
    let _ = db;
    Err(ErpError::not_built("check_invariants", "L3a").to_string())
}

/// Registers the tools of this lane.
///
/// lane L3a
pub fn register(reg: &mut ToolRegistry) {
    let _ = reg;
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
