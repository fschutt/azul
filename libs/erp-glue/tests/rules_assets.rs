//! Assets and banking: the depreciation methods, the run, the disposal, the bank reconciliation.
//!
//! Lane L3a fills these in. The 82 tests of `azul-erp/src/depreciation.rs` stay where they are;
//! `ast_straight_line` runs the same cases against the database.
//!
//! Each test is a stub: ignored, with the exact assertion of design section 10.1 above it. The body is
//! `todo!()`, so a test whose lane feature is switched on before it is filled in fails. Every test that
//! changes the books ends with the three global invariants (G1 every posted entry balances, G2 the
//! trial balance is zero, G3 the stock levels equal the movements) on the dump of the database;
//! `azul-erp-core/tests/common/mod.rs` has them over a `TableMap`. The fixture is
//! `fixtures/mustermann.json`, today is 2026-10-03, the ids come from a counter.
//!
//! lane L5: owns this file until a lane fills a test in.

/// Design 10.1: cost 12,000.00, 4 years, residual 0: 250.00 a month; the first year is pro rata by
/// month of acquisition (AzERP's existing 82 tests run against the database)
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ast_straight_line() {
    todo!("lane L3a");
}

/// Design 10.1: the rate in basis points; the book value never falls below the residual
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ast_declining_balance() {
    todo!("lane L3a");
}

/// Design 10.1: a run for a year posts DR depreciation expense, CR accumulated depreciation; the entry
/// balances; `book_value` equals cost minus accumulated
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ast_run_posts_balanced() {
    todo!("lane L3a");
}

/// Design 10.1: a second run for the same period is refused
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ast_run_twice_refused() {
    todo!("lane L3a");
}

/// Design 10.1: a disposal posts the gain or loss; the asset is DISPOSED and out of the next run
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ast_disposal_gain_loss() {
    todo!("lane L3a");
}

/// Design 10.1: reconciling a bank transaction creates a balanced entry and marks it RECONCILED
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn bnk_reconcile_creates_entry() {
    todo!("lane L3a");
}

/// Design 10.1: un-reconciling posts a reversal and resets the transaction
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn bnk_unreconcile_reverses() {
    todo!("lane L3a");
}
