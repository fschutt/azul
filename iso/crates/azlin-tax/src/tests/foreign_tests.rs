use super::*;
use crate::country;

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

#[test]
fn checkout_sells_everywhere_and_leaves_blocking_to_sanctions_and_the_operator() {
    // the user's ruling of 2026-10-15: no country is blocked by default; sanctioned destinations
    // come from the jurisdictions table, single countries from `finance settings --block`
    for code in ["NO", "CH", "GB", "US", "KR", "TR", "IN", "BR", "CN", "JP"] {
        assert_eq!(default_policy(c(code)), Policy::Sell, "{code}");
    }
    assert_eq!(default_policy(c("FR")), Policy::Sell, "the OSS");
    assert_eq!(default_policy(c("DE")), Policy::Sell);
}

#[test]
fn norway_warns_at_half_and_at_80_percent_of_its_threshold() {
    let level = |sales: Cents| status(c("NO"), sales, 0, Policy::Sell).level;
    assert_eq!(level(0), Level::Ok);
    assert_eq!(level(214_999), Level::Ok);
    assert_eq!(level(215_000), Level::Watch);
    assert_eq!(level(344_000), Level::Act);
    assert_eq!(level(430_001), Level::Over);
    let s = status(c("NO"), 215_000, 0, Policy::Sell);
    assert_eq!(s.approx_limit_cents, Some(430_000));
    assert!((s.share - 0.5).abs() < 1e-9);
}

#[test]
fn switzerland_counts_the_worldwide_turnover() {
    // ESTV: CHF 100,000 of turnover worldwide, then from the first Swiss sale
    let s = status(c("CH"), 100, 9_000_000, Policy::Sell);
    assert_eq!(s.counted_cents, 9_000_000);
    assert_eq!(s.level, Level::Act);
}

#[test]
fn a_first_sale_country_is_over_with_its_first_sale() {
    let none = status(c("GB"), 0, 5_000_000, Policy::Block);
    assert_eq!(none.level, Level::Ok);
    let one = status(c("GB"), 99, 5_000_000, Policy::Block);
    assert_eq!(one.level, Level::Over);
    let unknown = status(c("BR"), 99, 0, Policy::Block);
    assert_eq!(unknown.level, Level::Over, "no rule known: treat as over");
}

#[test]
fn each_window_counts_its_own_days() {
    let today = Day::parse("2026-10-10").expect("a day");
    let day = |s: &str| Day::parse(s).expect("a day");
    let rolling = window_days(Window::Rolling12Months, today);
    assert_eq!(rolling, (day("2025-10-11"), today));
    let year = window_days(Window::CalendarYear, today);
    assert_eq!(year, (day("2026-01-01"), today));
    let previous = window_days(Window::PreviousCalendarYear, today);
    assert_eq!(previous, (day("2025-01-01"), day("2025-12-31")));
}

#[test]
fn every_rule_names_its_country_once_and_its_source() {
    let rules = rules();
    assert_eq!(rules.len(), 15);
    let mut seen = std::collections::BTreeSet::new();
    for r in &rules {
        assert!(seen.insert(r.country), "{} twice", r.country);
        assert!(!r.source.is_empty());
        assert!(!country::is_member_state(c(r.country)), "{}", r.country);
        assert_eq!(rule(c(r.country)).map(|x| x.country), Some(r.country));
    }
    assert_eq!(rule(c("US")), None, "per state, not one rule");
}

#[test]
fn sanctioned_destinations_are_blocked_by_default_and_embargoes_of_other_countries_are_not() {
    for code in ["RU", "BY", "KP"] {
        assert_eq!(default_policy(c(code)), Policy::Block, "{code}");
    }
    // the EU Blocking Statute: Iran, Syria and Cuba are sold to
    for code in ["IR", "SY", "CU"] {
        assert_eq!(default_policy(c(code)), Policy::Sell, "{code}");
    }
}
