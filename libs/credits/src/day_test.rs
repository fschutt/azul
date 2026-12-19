use super::*;

#[test]
fn known_dates_have_known_day_numbers() {
    assert_eq!(Day::from_date(1970, 1, 1), Some(Day(0)));
    assert_eq!(Day::from_date(2000, 3, 1), Some(Day(11_017)));
    assert_eq!(Day::from_date(2026, 12, 19), Some(Day(20_806)));
    assert_eq!(Day(20_806).date(), (2026, 12, 19));
    assert_eq!(Day(20_806).to_string(), "2026-12-19");
}

#[test]
fn every_day_of_four_centuries_round_trips() {
    let last = Day::from_date(2400, 12, 31).map(|d| d.0).unwrap_or(0);
    let mut prev = None;
    for n in 0..=last {
        let (y, m, d) = Day(n).date();
        assert_eq!(Day::from_date(y, m, d), Some(Day(n)), "day {n}");
        if let Some((py, pm)) = prev {
            assert!((y, m) >= (py, pm));
        }
        prev = Some((y, m));
    }
}

#[test]
fn months_know_their_length_and_name() {
    assert_eq!(Month { year: 2028, month: 2 }.days(), 29);
    assert_eq!(Month { year: 2100, month: 2 }.days(), 28);
    assert_eq!(Month { year: 2000, month: 2 }.days(), 29);
    assert_eq!(Month { year: 2026, month: 12 }.name(), "December");
    assert_eq!(Month { year: 2026, month: 12 }.to_string(), "2026-12");
}

#[test]
fn invalid_dates_are_refused() {
    assert_eq!(Day::from_date(2026, 2, 29), None);
    assert_eq!(Day::from_date(2026, 13, 1), None);
    assert_eq!(Day::from_date(1969, 12, 31), None);
}

#[test]
fn unix_milliseconds_map_to_the_utc_day() {
    assert_eq!(Day::from_unix_ms(86_399_999), Day(0));
    assert_eq!(Day::from_unix_ms(86_400_000), Day(1));
    assert_eq!(Day(10).since(Day(3)), 7);
    assert_eq!(Day(3).since(Day(10)), 0);
}
