//! General ledger (`accounting`): posting, reversing, the period lock, numbering and the audit rows.
//!
//! Lane L3a fills these in with `post_journal_entry`, `reverse_journal_entry`, `trial_balance` and
//! `check_invariants` of `azlin-erp-glue::ledger`. The three tests that the fixture answers without the
//! ledger (`gl_posted_entries_balance`, `gl_trial_balance_is_zero`, `gl_balance_sheet_equation`) are
//! written in `azul-erp-core/tests/rules_fixtures.rs`, and `gl_posted_entry_raw_update_aborts` is in
//! `azul-erp-core/tests/rules_db.rs` (ignored until lane L1's database is built).
//!
//! Each test is a stub: ignored, with the exact assertion of design section 10.1 above it. The body is
//! `todo!()`, so a test whose lane feature is switched on before it is filled in fails. Every test that
//! changes the books ends with the three global invariants (G1 every posted entry balances, G2 the
//! trial balance is zero, G3 the stock levels equal the movements) on the dump of the database;
//! `azul-erp-core/tests/common/mod.rs` has them over a `TableMap`. The fixture is
//! `fixtures/mustermann.json`, today is 2026-10-03, the ids come from a counter.
//!
//! lane L5: owns this file until a lane fills a test in.

/// Design 10.1: posting a draft with debit 1000, credit 900 returns `PostError::Unbalanced{debit:1000,
/// credit:900}`, the entry stays DRAFT and no line changes
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_unbalanced_draft_refused() {
    todo!("lane L3a");
}

/// Design 10.1: a line with debit 100 and credit 100 returns `LineHasBothSides(n)`
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_line_with_both_sides_refused() {
    todo!("lane L3a");
}

/// Design 10.1: a line with a negative debit returns `NegativeAmount`
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_negative_amount_refused() {
    todo!("lane L3a");
}

/// Design 10.1: a line on an inactive account returns `AccountInactive`
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_inactive_account_refused() {
    todo!("lane L3a");
}

/// Design 10.1: `update_draft_journal_entry` on a POSTED entry returns `AlreadyPosted`; the lines are
/// unchanged
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_posted_entry_cannot_be_edited() {
    todo!("lane L3a");
}

/// Design 10.1: after `reverse_journal_entry(E)`, every account balance equals its balance before E,
/// and the trial balance is zero
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_reversal_restores_balances() {
    todo!("lane L3a");
}

/// Design 10.1: the reversal has `reversal_of_entry_id = E`, swapped debit and credit, and E has status
/// REVERSED
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_reversal_links_and_marks() {
    todo!("lane L3a");
}

/// Design 10.1: reversing E twice returns `NotPosted` the second time
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_double_reversal_refused() {
    todo!("lane L3a");
}

/// Design 10.1: with `fiscal_years.status` CLOSED or LOCKED, posting an entry dated in that year
/// returns `PeriodClosed{period}`
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_closed_year_refuses_posting() {
    todo!("lane L3a");
}

/// Design 10.1: reversing an entry of a closed year with a date in the open year succeeds; with a date
/// in the closed year it is refused
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_reversal_into_open_year() {
    todo!("lane L3a");
}

/// Design 10.1: three posted entries in one period get consecutive numbers; a refused posting consumes
/// none
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_numbers_are_gap_free() {
    todo!("lane L3a");
}

/// Design 10.1: an update with an invalid line leaves the old lines in place
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_update_draft_is_atomic() {
    todo!("lane L3a");
}

/// Design 10.1: each post and reversal writes an `audit_logs` row with old and new status; the audit
/// table refuses updates and deletes
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn gl_audit_row_per_posting() {
    todo!("lane L3a");
}
