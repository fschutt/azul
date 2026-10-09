use super::*;

fn totals(previous: Cents, current: Cents) -> YearTotals {
    YearTotals { previous, current }
}

/// A sale of EUR 4.19 net with the years at `previous` and `current`.
fn home(previous: Cents, current: Cents, oss: bool) -> bool {
    home_taxed(&totals(previous, current), 419, oss)
}

#[test]
fn the_threshold_applies_while_both_years_stay_at_or_under_eur_10000() {
    // § 3a (5) sentence 3 UStG: "nicht mehr als 10 000 Euro im vorangegangenen Kalenderjahr
    // betragen hat und im laufenden Kalenderjahr nicht überschreitet"
    assert!(home(0, 0, false));
    assert!(home(1_000_000, 0, false), "last year exactly at it");
    assert!(!home(1_000_001, 0, false), "last year over it");
    assert!(home(0, 999_581, false), "this sale reaches it exactly");
    assert!(!home(0, 999_582, false), "this sale crosses it");
    assert!(!home(0, 0, true), "waived: the OSS from the first sale");
}

#[test]
fn one_item_suffices_while_neither_year_exceeds_eur_100000() {
    assert!(one_item_allowed(&totals(0, 0)));
    assert!(one_item_allowed(&totals(10_000_000, 10_000_000)));
    assert!(!one_item_allowed(&totals(10_000_001, 0)));
    assert!(!one_item_allowed(&totals(0, 10_000_001)), "as of that time");
}

#[test]
fn the_status_says_how_much_of_a_threshold_is_used() {
    let s = eu_status(&totals(200_000, 250_000));
    assert_eq!(s.name, "eu_10000");
    assert_eq!(s.limit_cents, EU_THRESHOLD);
    assert_eq!(s.previous_cents, 200_000);
    assert_eq!(s.current_cents, 250_000);
    assert!((s.share - 0.25).abs() < 1e-9);
    assert!(!s.exceeded);
    assert!(eu_status(&totals(1_000_001, 0)).exceeded);
    assert!(one_item_status(&totals(0, 10_000_001)).exceeded);
    let none = one_item_status(&totals(0, 0));
    assert_eq!(none.limit_cents, ONE_ITEM_THRESHOLD);
}
