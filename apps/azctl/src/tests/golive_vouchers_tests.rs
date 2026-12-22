//! Vouchers: an amount typed as euros, the sheet the form asks for, the cash address as the
//! token server reads it, the unused vouchers and the step's status.

use super::*;
use crate::golive::StepState;
use crate::model::{VoucherRow, VoucherSummary};

#[test]
fn an_amount_reads_as_cents_with_a_point_or_a_comma() {
    assert_eq!(cents("50"), Some(5000));
    assert_eq!(cents("12.5"), Some(1250));
    assert_eq!(cents("12,50"), Some(1250));
    assert_eq!(cents(" 0.99 "), Some(99));
    for bad in ["", "12.505", "-5", "1e3", "eur 5", ".5"] {
        assert_eq!(cents(bad), None, "{bad}");
    }
}

#[test]
fn the_form_asks_for_months_of_a_tier_or_an_amount_and_a_count() {
    let _words = crate::l10n::in_english();
    let m = request_of("months", "1TB", "12", "", "10").unwrap();
    assert_eq!((m.tier.as_deref(), m.months, m.value_cents, m.count), (Some("1TB"), 12, 0, 10));
    let v = request_of("value", "ignored", "", "25,00", "3").unwrap();
    assert_eq!((v.tier.as_deref(), v.months, v.value_cents, v.count), (None, 0, 2500, 3));
    for (kind, tier, months, value, count) in [
        ("months", "", "12", "", "10"),
        ("months", "1TB", "0", "", "10"),
        ("months", "1TB", "500", "", "10"),
        ("value", "", "", "0", "10"),
        ("value", "", "", "abc", "10"),
        ("months", "1TB", "12", "", "0"),
        ("months", "1TB", "12", "", &(MAX_VOUCHERS + 1).to_string()),
    ] {
        let why = request_of(kind, tier, months, value, count).unwrap_err();
        assert!(!why.starts_with("azctl-"), "{kind} {tier} {months} {value} {count}: {why}");
    }
    // what the library checks agrees with the form
    assert!(m.check().is_ok() && v.check().is_ok());
}

#[test]
fn the_cash_address_is_a_name_and_its_lines_as_the_token_server_reads_it() {
    let _words = crate::l10n::in_english();
    let json = mail_to_json(" Example GmbH ", "Street 1, 12345 Town ; Country").unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["name"], "Example GmbH");
    assert_eq!(v["lines"], serde_json::json!(["Street 1", "12345 Town", "Country"]));
    assert!(mail_to_json("", "Street 1").is_err());
    assert!(mail_to_json("Example", " , ").is_err());
}

fn vouchers(open: usize, redeemed: usize) -> VouchersDoc {
    let row = |redeemed| VoucherRow {
        redeemed,
        ..VoucherRow::default()
    };
    VouchersDoc {
        vouchers: (0..open).map(|_| row(false)).chain((0..redeemed).map(|_| row(true))).collect(),
        summary: VoucherSummary::default(),
    }
}

#[test]
fn vouchers_are_needed_only_with_cash_by_post_and_then_some_unused_ones() {
    let _words = crate::l10n::in_english();
    let cash = PaymentsDoc {
        cash_key: true,
        cash_mail_to: true,
        ..PaymentsDoc::default()
    };
    assert_eq!(status(None, Some(&vouchers(1, 0))).state, StepState::Unknown);
    assert_eq!(status(Some(&PaymentsDoc::default()), Some(&vouchers(0, 0))).state, StepState::NotNeeded);
    assert_eq!(status(Some(&cash), Some(&vouchers(0, 5))).state, StepState::ToDo);
    let st = status(Some(&cash), Some(&vouchers(3, 5)));
    assert_eq!(st.state, StepState::Done);
    assert!(st.detail.contains('3'), "{}", st.detail);
    assert_eq!(unused(&vouchers(3, 5)), 3);
}
