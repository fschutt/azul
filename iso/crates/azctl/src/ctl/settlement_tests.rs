//! The settlement reports' parsers and the import's plan, on the fixtures in iso/fixtures/settlement.

use super::*;

const EBANX: &str = include_str!("../../../../fixtures/settlement/ebanx-settlement-eur.csv");
const DLOCAL: &str = include_str!("../../../../fixtures/settlement/dlocal-settlement-eur.csv");
const HASH1: &str = "5ef6208cc0ae84cee0a3850148e1417a0a2e70495c6b2807";
const HASH2: &str = "6af7319dd1bf95dff1b4961259f2528b1b3f81506d7c3918";

#[test]
fn ebanx_s_report_gives_each_payment_refund_and_chargeback_its_euros_and_nothing_of_the_payer() {
    let rows = parse_ebanx(EBANX).expect("parses");
    let got: Vec<(RowKind, i64)> = rows.iter().map(|r| (r.kind, r.eur_cents)).collect();
    assert_eq!(
        got,
        [
            (RowKind::Paid, 6005),
            (RowKind::Paid, 5400),
            (RowKind::Refund, 600),
            (RowKind::Chargeback, 5400)
        ]
    );
    assert!(
        rows[0].ids.contains(&HASH1.to_string())
            && rows[0]
                .ids
                .contains(&"pr_settlementsettlementsett01".to_string())
    );
    assert!(
        rows[3].ids.contains(&HASH2.to_string()),
        "the chargeback names its payment"
    );
    let kept = format!("{rows:?}");
    for payer in ["Ana", "Testpagadora", "530.333.155-50", "Bruno"] {
        assert!(!kept.contains(payer), "{payer} was read");
    }
}

#[test]
fn a_report_settled_in_another_currency_is_refused_not_converted() {
    let usd = EBANX.replacen("SET-BR-261031-001,EUR,", "SET-BR-261031-001,USD,", 1);
    let err = parse_ebanx(&usd).expect_err("USD");
    assert!(err.contains("euros only"), "{err}");
    let dlocal = DLOCAL.replacen(",EUR,60.05,", ",USD,60.05,", 1);
    assert!(parse_dlocal(&dlocal)
        .expect_err("USD")
        .contains("euros only"));
    assert!(
        parse_ebanx("Hash,amount\n1,2\n").is_err(),
        "no settlement header"
    );
}

#[test]
fn dlocal_s_report_is_read_by_its_column_names_and_skips_what_is_no_payment() {
    let rows = parse_dlocal(DLOCAL).expect("parses");
    let got: Vec<(RowKind, i64)> = rows.iter().map(|r| (r.kind, r.eur_cents)).collect();
    assert_eq!(
        got,
        [
            (RowKind::Paid, 6005),
            (RowKind::Paid, 6000),
            (RowKind::Refund, 600)
        ],
        "the fee row is no payment"
    );
    assert!(rows[0].ids.contains(&"D-4-6b0e1a11-0001".to_string()));
    // a layout without the documented columns is said, never guessed
    let other = DLOCAL.replacen("GROSS_AMOUNT", "AMOUNT", 1);
    assert!(parse_dlocal(&other)
        .expect_err("no GROSS_AMOUNT")
        .contains("GROSS_AMOUNT"));
}

fn event(id: i64, kind: &str, names: &[&str], eur: Option<i64>) -> EventFx {
    EventFx {
        event_id: id,
        kind: kind.into(),
        names: names.iter().map(|n| n.to_string()).collect(),
        own: None,
        eur_cents: eur,
    }
}

#[test]
fn an_import_settles_each_event_once_and_a_second_import_changes_nothing() {
    let rows = parse_ebanx(EBANX).expect("parses");
    let events = vec![
        event(11, "paid", &["pr_settlementsettlementsett01", HASH1], None),
        event(
            12,
            "refund",
            &["pr_settlementsettlementsett01", HASH1, "1001"],
            None,
        ),
        event(21, "paid", &["pr_settlementsettlementsett02", HASH2], None),
        event(
            22,
            "chargeback",
            &["pr_settlementsettlementsett02", HASH2, "cb.x"],
            None,
        ),
    ];
    let first = plan(&rows, &events);
    assert_eq!(
        first.settle,
        [(11, 6005), (21, 5400), (12, 600), (22, 5400)]
    );
    assert!(
        first.unmatched.is_empty() && first.differing.is_empty(),
        "{first:?}"
    );
    // imported: the same report again finds every event settled with these euros
    let settled: Vec<EventFx> = events
        .iter()
        .map(|e| EventFx {
            eur_cents: first
                .settle
                .iter()
                .find(|(id, _)| *id == e.event_id)
                .map(|(_, c)| *c),
            ..e.clone()
        })
        .collect();
    let again = plan(&rows, &settled);
    assert_eq!((again.settle.len(), again.already), (0, 4), "{again:?}");
    // an event with other euros is said, not overwritten; a payment we never had is listed
    let mut other = settled.clone();
    other[0].eur_cents = Some(6000);
    other.retain(|e| e.event_id != 21);
    let p = plan(&rows, &other);
    assert_eq!(p.differing.len(), 1, "{p:?}");
    assert!(p.differing[0].contains("#11"), "{p:?}");
    assert_eq!(p.unmatched.len(), 1, "{p:?}");
    assert!(p.settle.is_empty());
}

/// TESTREVIEW27 (settlement_tests.rs:85): two part refunds of one payment are told apart by their
/// refund ids, never by their order in the report. Before, a report listing the 400 first gave it
/// to the first refund event (the 600), and a re-import with the rows in another order said both
/// differ.
#[test]
fn two_partial_refunds_of_one_payment_settle_by_their_refund_ids_in_any_order() {
    let first = EBANX
        .lines()
        .find(|l| l.starts_with("1001,"))
        .expect("the fixture's refund row");
    let second = first
        .replacen("1001,", "1002,", 1)
        .replacen(",-6.00,-6.50,", ",-4.00,-4.50,", 1)
        .replacen("-r3429,", "-r2286,", 1);
    let in_order = EBANX.replacen(first, &format!("{first}\n{second}"), 1);
    let other_order = EBANX.replacen(first, &format!("{second}\n{first}"), 1);
    let refunds = |text: &str| -> Vec<SettlementRow> {
        let rows = parse_ebanx(text).expect("parses");
        rows.into_iter()
            .filter(|r| r.kind == RowKind::Refund)
            .collect()
    };
    let (a, b) = (refunds(&in_order), refunds(&other_order));
    assert_eq!(a.len(), 2, "{a:?}");
    assert_eq!(a[0].event.as_deref(), Some("refund.1001"), "{a:?}");
    assert_eq!(a[1].event.as_deref(), Some("refund.1002"), "{a:?}");
    let names = ["pr_settlementsettlementsett01", HASH1];
    let refund = |id: i64, own: &str, eur: Option<i64>| EventFx {
        own: Some(own.into()),
        ..event(id, "refund", &names, eur)
    };
    let events = vec![
        refund(12, "refund.1001", None),
        refund(13, "refund.1002", None),
    ];
    for rows in [&a, &b] {
        let mut p = plan(rows, &events);
        p.settle.sort();
        assert_eq!(p.settle, [(12, 600), (13, 400)], "{rows:?}");
        assert!(p.differing.is_empty() && p.unmatched.is_empty(), "{p:?}");
    }
    // imported: the report again, its rows in the other order, finds both settled as they are
    let settled = vec![
        refund(12, "refund.1001", Some(600)),
        refund(13, "refund.1002", Some(400)),
    ];
    for rows in [&a, &b] {
        let p = plan(rows, &settled);
        assert_eq!((p.settle.len(), p.already), (0, 2), "{p:?}");
        assert!(p.differing.is_empty(), "{p:?}");
    }
    // an event before it kept its own id still takes a row that names its payment
    let legacy = vec![event(12, "refund", &names, None)];
    let p = plan(&a, &legacy);
    assert_eq!(p.settle, [(12, 600)], "{p:?}");
    assert_eq!(p.unmatched.len(), 1, "{p:?}");
}

/// dLocal's refund row carries the refund's own id (TRANSACTION_ID), which its event keeps.
#[test]
fn a_dlocal_refund_row_names_its_refund() {
    let rows = parse_dlocal(DLOCAL).expect("parses");
    let refund = rows
        .iter()
        .find(|r| r.kind == RowKind::Refund)
        .expect("a refund");
    assert_eq!(refund.event.as_deref(), Some("REF-0001"), "{refund:?}");
    assert!(rows
        .iter()
        .filter(|r| r.kind != RowKind::Refund)
        .all(|r| r.event.is_none()));
}
