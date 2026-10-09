use super::*;

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

#[test]
fn every_member_state_has_its_standard_rate_on_10_october_2026() {
    // TAX-PLAN §4, the Your Europe table "Last checked: 13/07/2026" and the dated changes.
    let want = [
        ("AT", 200),
        ("BE", 210),
        ("BG", 200),
        ("CY", 190),
        ("CZ", 210),
        ("DE", 190),
        ("DK", 250),
        ("EE", 240),
        ("ES", 210),
        ("FI", 255),
        ("FR", 200),
        ("GR", 240),
        ("HR", 250),
        ("HU", 270),
        ("IE", 230),
        ("IT", 220),
        ("LT", 210),
        ("LU", 170),
        ("LV", 210),
        ("MT", 180),
        ("NL", 210),
        ("PL", 230),
        ("PT", 230),
        ("RO", 210),
        ("SE", 250),
        ("SI", 220),
        ("SK", 230),
    ];
    let got = table_on(d("2026-10-10"));
    let want: Vec<(Country, u32)> = want.iter().map(|(k, r)| (c(k), *r)).collect();
    assert_eq!(got, want);
}

#[test]
fn the_changes_since_2024_take_effect_on_their_day() {
    for (country, day, rate) in [
        ("EE", "2023-12-31", 200),
        ("EE", "2024-01-01", 220),
        ("EE", "2025-06-30", 220),
        ("EE", "2025-07-01", 240),
        ("FI", "2024-08-31", 240),
        ("FI", "2024-09-01", 255),
        ("LU", "2023-12-31", 160),
        ("LU", "2024-01-01", 170),
        ("SK", "2024-12-31", 200),
        ("SK", "2025-01-01", 230),
        ("RO", "2025-07-31", 190),
        ("RO", "2025-08-01", 210),
    ] {
        assert_eq!(
            standard_rate(c(country), d(day)),
            Some(rate),
            "{country} on {day}"
        );
    }
}

#[test]
fn there_is_no_rate_before_the_table_or_outside_the_eu() {
    assert_eq!(standard_rate(c("DE"), d("2022-12-31")), None);
    assert_eq!(standard_rate(c("CH"), d("2026-10-10")), None);
    assert_eq!(
        standard_rate(c("AX"), d("2026-10-10")),
        None,
        "Åland is outside"
    );
    assert_eq!(
        standard_rate(c("MC"), d("2026-10-10")),
        Some(200),
        "Monaco: France's rate"
    );
}

#[test]
fn a_prepaid_year_lists_the_rate_change_it_straddles() {
    let paid = d("2025-06-15");
    let ends = d("2026-06-14");
    let ee = changes_within(c("EE"), paid, ends);
    assert_eq!(
        ee,
        vec![RateChange {
            country: c("EE"),
            day: d("2025-07-01"),
            from_permille: 220,
            to_permille: 240,
        }]
    );
    assert!(changes_within(c("DE"), paid, ends).is_empty());
    // paid on the day of the change: the new rate already applies, nothing straddled
    let on_the_day = changes_within(c("FI"), d("2024-09-01"), d("2025-08-31"));
    assert!(on_the_day.is_empty());
    let the_day_before = changes_within(c("FI"), d("2024-08-31"), d("2025-08-30"));
    assert_eq!(the_day_before.len(), 1);
}

#[test]
fn the_changes_after_a_day_come_in_date_order() {
    let after = changes_after(d("2024-06-30"));
    let days: Vec<String> = after
        .iter()
        .map(|ch| format!("{} {}", ch.country, ch.day))
        .collect();
    let want = "FI 2024-09-01, SK 2025-01-01, EE 2025-07-01, RO 2025-08-01";
    assert_eq!(days.join(", "), want);
    let none = changes_after(d("2026-10-10"));
    assert!(none.is_empty(), "none enacted (TAX-PLAN §4)");
}

#[test]
fn every_row_has_a_source_and_the_rows_are_sorted() {
    let rows = rows();
    assert_eq!(rows.len(), STANDARD.len());
    for pair in rows.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(
            (a.country, a.from) < (b.country, b.from),
            "{a:?} before {b:?}"
        );
    }
    for r in &rows {
        assert!(!r.source.is_empty(), "{r:?}");
        assert!(country::is_member_state(r.country), "{r:?}");
    }
}
