use super::*;
use crate::Currency;

/// Days since 1970 of a date.
fn day(text: &str) -> i64 {
    Rfc3339::parse(&format!("{text}T00:00:00Z")).unwrap().unix() / DAY
}

fn at(text: &str) -> i64 {
    Rfc3339::parse(text).unwrap().unix()
}

fn cents(amount: u64, currency: &str) -> Cents {
    Cents { amount, currency: Currency::parse(currency).unwrap() }
}

#[test]
fn the_last_day_is_the_fourteenth_after_the_order_and_never_a_saturday_or_a_sunday() {
    // Tuesday to Tuesday.
    assert_eq!(withdrawal_last_day(day("2026-12-22")), day("2027-01-05"));
    // The fourteenth day is a Saturday, then a Sunday: the Monday after.
    assert_eq!(withdrawal_last_day(day("2026-12-26")), day("2027-01-11"));
    assert_eq!(withdrawal_last_day(day("2026-12-27")), day("2027-01-11"));
    assert_eq!(withdrawal_last_day(day("2026-12-28")), day("2027-01-11"));
    for ordered in 20_000..20_400 {
        let last = withdrawal_last_day(ordered);
        assert!((14..=16).contains(&(last - ordered)));
        assert!(!matches!((last + 4) % 7, 0 | 6), "{last} is on a weekend");
    }
}

#[test]
fn a_withdrawal_is_taken_through_the_last_day_wherever_the_person_is_and_over_holidays() {
    let ordered = day("2026-12-22");
    assert!(withdrawal_in_time(ordered, at("2026-12-22T00:00:00Z")));
    assert!(withdrawal_in_time(ordered, at("2027-01-05T23:59:59Z")));
    // Still the 5th in Honolulu.
    assert!(withdrawal_in_time(ordered, at("2027-01-05T23:59:59-10:00")));
    // An order of Good Friday's fortnight: Friday to Monday are holidays, the last day is Tuesday.
    let ordered = day("2027-03-12");
    assert_eq!(withdrawal_last_day(ordered), day("2027-03-26"), "Good Friday 2027");
    assert!(withdrawal_in_time(ordered, at("2027-03-30T23:59:59-11:00")));
    assert!(!withdrawal_in_time(ordered, at("2027-04-01T00:00:00Z")));
}

#[test]
fn the_used_days_cost_their_share_rounded_for_the_customer() {
    let from = day("2026-12-22");
    let used = DaysUsed::at(from, 0, 365, at("2026-12-29T10:00:00Z"));
    assert_eq!(used, DaysUsed { used: 7, of: 365 });
    // 4990 * 7 / 365 = 95.69...
    assert_eq!(used.value(&cents(4_990, "EUR")), cents(95, "EUR"));
    // The yen has no smaller unit.
    assert_eq!(used.value(&cents(8_100, "JPY")), cents(155, "JPY"));
    // The free month costs nothing, day 0 costs nothing.
    assert_eq!(DaysUsed::at(from, 30, 365, at("2027-01-05T10:00:00Z")).used, 0);
    assert_eq!(DaysUsed::at(from, 0, 365, at("2026-12-22T23:00:00Z")).used, 0);
    // A clock that is behind, an order that paid for no day, more days than there are.
    assert_eq!(DaysUsed::at(from, 0, 365, at("2026-12-01T00:00:00Z")).used, 0);
    assert_eq!(DaysUsed { used: 3, of: 0 }.value(&cents(500, "EUR")).amount, 0);
    assert_eq!(DaysUsed::at(from, 0, 30, at("2030-01-01T00:00:00Z")), DaysUsed { used: 30, of: 30 });
    assert_eq!(DaysUsed { used: 1, of: 1 }.value(&cents(u64::MAX, "EUR")).amount, u64::MAX);
}

#[test]
fn a_name_is_one_short_line() {
    assert_eq!(withdrawal_name("  Ada\tLovelace \n").as_deref(), Some("Ada Lovelace"));
    assert_eq!(withdrawal_name(" \n\u{7}\t"), None);
    assert_eq!(withdrawal_name(&"ä".repeat(500)).unwrap().chars().count(), WITHDRAWAL_NAME_MAX);
}

#[test]
fn the_messages_read_back_and_no_debug_line_shows_the_key_or_the_name() {
    let request = WithdrawalRequest { issue_key: "s3cr3t".into(), name: Some("Ada".into()) };
    let shown = format!("{request:?}");
    assert!(!shown.contains("s3cr3t") && !shown.contains("Ada"), "{shown}");
    let receipt = WithdrawalReceipt {
        received_at: Rfc3339::parse("2026-12-23T09:12:44Z").unwrap(),
        name: Some("Ada".into()),
        refund_by: Rfc3339::parse("2027-01-06T00:00:00Z").unwrap(),
    };
    assert!(!format!("{receipt:?}").contains("Ada"));
    let json = serde_json::to_string(&receipt).unwrap();
    assert_eq!(serde_json::from_str::<WithdrawalReceipt>(&json).unwrap(), receipt);
    let refusal = serde_json::from_str::<WithdrawalRefusal>(
        r#"{"error": "withdrawal_over", "message": "x", "last_day": "2027-01-05T00:00:00Z"}"#,
    );
    assert_eq!(refusal.unwrap(), WithdrawalRefusal::WithdrawalOver { last_day: Rfc3339::parse("2027-01-05T00:00:00Z").unwrap() });
    assert_eq!(serde_json::from_str::<WithdrawalRefusal>(r#"{"error": "tomorrow"}"#).unwrap(), WithdrawalRefusal::Unknown);
}
