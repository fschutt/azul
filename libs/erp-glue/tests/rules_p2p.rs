//! Procure to pay (`procurement`, `ap`, `inventory`): requisition, purchase order, goods receipt,
//! supplier invoice, payment run, stock moves.
//!
//! Lanes L3a (payables and postings) and L3b (procurement and inventory) fill these in.
//! `inv_stock_equals_movements` is written in `azul-erp-core/tests/rules_fixtures.rs`; the ledger
//! scenarios end by calling the same check on the dump.
//!
//! Each test is a stub: ignored, with the exact assertion of design section 10.1 above it. The body is
//! `todo!()`, so a test whose lane feature is switched on before it is filled in fails. Every test that
//! changes the books ends with the three global invariants (G1 every posted entry balances, G2 the
//! trial balance is zero, G3 the stock levels equal the movements) on the dump of the database;
//! `azul-erp-core/tests/common/mod.rs` has them over a `TableMap`. The fixture is
//! `fixtures/mustermann.json`, today is 2026-10-03, the ids come from a counter.
//!
//! lane L5: owns this file until a lane fills a test in.

/// Design 10.1: an approved requisition becomes a PO draft with the same lines
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn p2p_requisition_to_po() {
    todo!("lane L3b");
}

/// Design 10.1: sending a PO raises `quantity_on_order` per product by the ordered quantity
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn p2p_send_po_updates_on_order() {
    todo!("lane L3b");
}

/// Design 10.1: receiving 10 of 10: `quantity_on_hand` +10, `quantity_on_order` -10, a GOODS_RECEIPT
/// movement, the PO status RECEIVED; receiving 4 of 10 gives PARTIALLY_RECEIVED
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn p2p_goods_receipt() {
    todo!("lane L3b");
}

/// Design 10.1: a posted supplier invoice of net 500.00 at 19 %: DR inventory or expense 500.00, DR
/// input VAT 95.00, CR payables 595.00; balanced
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn p2p_supplier_invoice_posting() {
    todo!("lane L3a");
}

/// Design 10.1: an invoice quantity above the receipt is flagged and cannot be approved
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn p2p_three_way_match() {
    todo!("lane L3a");
}

/// Design 10.1: a payment run: DR payables, CR bank; the invoices are PAID; paying twice is refused
#[test]
#[cfg_attr(not(feature = "lane-l3a"), ignore = "lane L3a is not built yet; the feature switches the test on")]
fn p2p_payment_run() {
    todo!("lane L3a");
}

/// Design 10.1: a transfer of 5 lowers the source by 5, raises the target by 5; the product total is
/// unchanged
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn inv_transfer_conserves() {
    todo!("lane L3b");
}

/// Design 10.1: an adjustment without a reason is refused; with one it creates an ADJUSTMENT movement
#[test]
#[cfg_attr(not(feature = "lane-l3b"), ignore = "lane L3b is not built yet; the feature switches the test on")]
fn inv_adjustment_needs_reason() {
    todo!("lane L3b");
}
