//! Order to cash (`sales`, `ar`): quote, order, invoice, payment, credit note, shipment, ageing,
//! dunning.
//!
//! Lanes L3a (receivables and postings) and L3b (sales documents and stock) fill these in.
//!
//! Each test is a stub: ignored, with the exact assertion of design section 10.1 above it. The body is
//! `todo!()`, so a test whose lane feature is switched on before it is filled in fails. Every test that
//! changes the books ends with the three global invariants (G1 every posted entry balances, G2 the
//! trial balance is zero, G3 the stock levels equal the movements) on the dump of the database;
//! `azul-erp-core/tests/common/mod.rs` has them over a `TableMap`. The fixture is
//! `fixtures/mustermann.json`, today is 2026-10-03, the ids come from a counter.
//!
//! lane L5: owns this file until a lane fills a test in.

/// Design 10.1: converting an ACCEPTED quote gives an order with the same lines and totals
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn otc_quote_to_order_copies_lines() {
    todo!("lane L3b");
}

/// Design 10.1: an invoice draft has subtotal = sum of line totals, tax per rate (19 % and 7 %), total
/// = subtotal + tax; rounding rule: per line, half away from zero
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn otc_order_to_invoice_totals() {
    todo!("lane L3b");
}

/// Design 10.1: invoicing 6 of 10 pieces sets `quantity_invoiced` 6; a second invoice can take only 4
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn otc_partial_invoicing() {
    todo!("lane L3b");
}

/// Design 10.1: posting an invoice of net 1,000.00 at 19 % creates DR receivables 1,190.00, CR revenue
/// 1,000.00, CR output VAT 190.00; the entry balances; `is_posted = 1`, status POSTED,
/// `journal_entry_id` set
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_post_invoice_entry() {
    todo!("lane L3a");
}

/// Design 10.1: updating a posted invoice's lines or amounts returns `AlreadyPosted`; only a credit
/// note or a reversal changes the books
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_posted_invoice_is_immutable() {
    todo!("lane L3a");
}

/// Design 10.1: discarding a draft does not burn a number; two posted invoices have consecutive numbers
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_invoice_numbers_gap_free() {
    todo!("lane L3a");
}

/// Design 10.1: a payment of 1,190.00 allocated to the invoice: DR bank, CR receivables; the invoice is
/// PAID with `amount_due` 0; the payment is ALLOCATED
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_full_payment() {
    todo!("lane L3a");
}

/// Design 10.1: 500.00 then 690.00: PARTIALLY_PAID with `amount_due` 690.00, then PAID
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_partial_payments() {
    todo!("lane L3a");
}

/// Design 10.1: allocating more than the payment or more than `amount_due` is refused
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_over_allocation_refused() {
    todo!("lane L3a");
}

/// Design 10.1: a posted credit note of the full invoice gives DR revenue, DR output VAT, CR
/// receivables; revenue and VAT net to zero for that invoice
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_credit_note_reverses() {
    todo!("lane L3a");
}

/// Design 10.1: applying a credit note of 190.00 to an open invoice lowers its `amount_due` by 190.00
/// and marks the note APPLIED
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn otc_credit_note_applied() {
    todo!("lane L3a");
}

/// Design 10.1: a delivery lowers `quantity_on_hand` and releases `quantity_committed` by the shipped
/// quantity
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn otc_shipment_moves_stock() {
    todo!("lane L3b");
}

/// Design 10.1: a delivery of more than on hand returns `InsufficientStock`
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn otc_negative_stock_refused() {
    todo!("lane L3b");
}

/// Design 10.1: with `AZERP_TODAY` fixed, invoices 10, 40, 70 and 100 days overdue fall into 0-30,
/// 31-60, 61-90, 90+; the bucket sum equals the sum of open `amount_due`
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ar_aging_buckets() {
    todo!("lane L3a");
}

/// Design 10.1: an invoice 20 days overdue with level 1 (grace 14) gets level 1 and the level's fee;
/// one 5 days overdue gets none; a paid invoice is excluded
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ar_dunning_preview_levels() {
    todo!("lane L3a");
}

/// Design 10.1: a run sets `dunning_level_id` and `last_dunned_at`, writes `dunning_run_invoices`, and
/// the same run again on the same day changes nothing
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ar_dunning_run_updates() {
    todo!("lane L3a");
}

/// Design 10.1: a dunning fee entry balances and raises receivables by the fee
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn ar_dunning_fee_posts_balanced() {
    todo!("lane L3a");
}
