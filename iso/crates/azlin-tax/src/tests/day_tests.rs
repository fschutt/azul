use super::*;

fn d(s: &str) -> Day {
    Day::parse(s).unwrap_or_else(|| panic!("{s} is a day"))
}

#[test]
fn a_day_is_the_utc_calendar_day_of_a_unix_time() {
    assert_eq!(Day::from_unix(0), Day(0));
    assert_eq!(Day::from_unix(0).to_string(), "1970-01-01");
    assert_eq!(Day::from_unix(-1).to_string(), "1969-12-31");
    assert_eq!(Day::from_unix(1_791_590_400), Day(20_736));
    assert_eq!(Day(20_736).to_string(), "2026-10-10");
    assert_eq!(Day(20_736).unix(), 1_791_590_400);
    assert_eq!(Day::from_ymd(2026, 10, 10), Day(20_736));
    assert_eq!(Day(20_736).ymd(), (2026, 10, 10));
    assert_eq!(d("2026-10-10"), Day(20_736));
    assert_eq!(Day(20_736).plus(22).to_string(), "2026-11-01");
}

#[test]
fn a_day_that_is_no_date_does_not_parse() {
    let bad = ["", "2026-13-01", "2026-02-29", "2026-1-1", "2026/10/10"];
    for s in bad {
        assert_eq!(Day::parse(s), None, "{s:?}");
    }
    assert_eq!(
        Day::parse("2028-02-29").map(|d| d.ymd()),
        Some((2028, 2, 29))
    );
}

#[test]
fn a_payment_at_23_30_utc_on_31_march_is_booked_in_the_first_quarter() {
    // TAX-PLAN §6: the UTC day decides, although it is 1 April in Berlin.
    let paid = Day::from_unix(1_774_999_800);
    assert_eq!(paid.to_string(), "2026-03-31");
    assert_eq!(paid.quarter(), Quarter::new(2026, 1));
    assert_eq!(paid.month(), Month::new(2026, 3));
}

#[test]
fn weekdays_count_from_monday() {
    assert_eq!(Day(0).weekday(), 3, "1970-01-01 was a Thursday");
    assert_eq!(d("2026-10-10").weekday(), 5, "a Saturday");
    assert_eq!(d("2026-10-31").weekday(), 5, "a Saturday (TAX-PLAN §9)");
    assert_eq!(d("2027-01-10").weekday(), 6, "a Sunday");
    assert_eq!(d("2026-10-12").weekday(), 0, "a Monday");
}

#[test]
fn months_quarters_and_years_print_and_parse_as_the_returns_name_them() {
    assert_eq!(Month::parse("2026-10"), Some(Month::new(2026, 10)));
    assert_eq!(Month::new(2026, 1).to_string(), "2026-01");
    assert_eq!(Quarter::parse("2026-Q4"), Some(Quarter::new(2026, 4)));
    assert_eq!(Quarter::new(2026, 4).to_string(), "2026-Q4");
    assert_eq!(
        Period::parse("2026-10"),
        Some(Period::Month(Month::new(2026, 10)))
    );
    assert_eq!(
        Period::parse("2026-Q2"),
        Some(Period::Quarter(Quarter::new(2026, 2)))
    );
    assert_eq!(Period::parse("2026"), Some(Period::Year(2026)));
    for bad in [
        "2026-00", "2026-13", "2026-Q0", "2026-Q5", "26-10", "2026-q4x", "",
    ] {
        assert_eq!(Period::parse(bad), None, "{bad:?}");
    }
    let json = serde_json::to_string(&Quarter::new(2026, 4)).expect("json");
    assert_eq!(json, "\"2026-Q4\"");
    let back: Period = serde_json::from_str("\"2026-03\"").expect("a period");
    assert_eq!(back, Period::Month(Month::new(2026, 3)));
}

#[test]
fn a_period_runs_from_its_first_to_its_last_day() {
    let q1 = Quarter::new(2028, 1);
    assert_eq!(q1.first_day(), d("2028-01-01"));
    assert_eq!(q1.last_day(), d("2028-03-31"));
    let months: Vec<String> = q1.months().iter().map(Month::to_string).collect();
    assert_eq!(months.join(" "), "2028-01 2028-02 2028-03");
    assert_eq!(Month::new(2028, 2).last_day(), d("2028-02-29"));
    assert_eq!(Month::new(2026, 2).last_day(), d("2026-02-28"));
    assert_eq!(days_in_month(2100, 2), 28, "not a leap year");
    assert_eq!(days_in_month(2000, 2), 29, "a leap year");
    assert_eq!(Quarter::new(2026, 4).next(), Quarter::new(2027, 1));
    assert_eq!(Quarter::new(2027, 1).prev(), Quarter::new(2026, 4));
    assert_eq!(Month::new(2026, 12).next(), Month::new(2027, 1));
    assert_eq!(Month::new(2027, 1).prev(), Month::new(2026, 12));
    assert_eq!(Month::new(2026, 11).quarter(), Quarter::new(2026, 4));
    assert!(Quarter::new(2026, 4).contains(d("2026-12-31")));
    assert!(!Quarter::new(2026, 4).contains(d("2027-01-01")));
    assert!(Period::Year(2026).contains(d("2026-06-30")));
    assert_eq!(Period::Year(2026).last_day(), d("2026-12-31"));
    assert!(!Month::new(2026, 10).contains(d("2026-09-30")));
}

#[test]
fn easter_sunday_falls_on_the_known_dates() {
    for (year, easter) in [
        (2000, "2000-04-23"),
        (2019, "2019-04-21"),
        (2024, "2024-03-31"),
        (2025, "2025-04-20"),
        (2026, "2026-04-05"),
        (2027, "2027-03-28"),
        (2028, "2028-04-16"),
        (2038, "2038-04-25"),
    ] {
        assert_eq!(easter_sunday(year), d(easter), "{year}");
    }
}

#[test]
fn germanys_national_holidays_are_no_working_days() {
    for holiday in [
        "2026-01-01",
        "2026-04-03",
        "2026-04-06",
        "2026-05-01",
        "2026-05-14",
        "2026-05-25",
        "2026-10-03",
        "2026-12-25",
        "2026-12-26",
    ] {
        assert!(is_public_holiday(d(holiday)), "{holiday}");
        assert!(!is_working_day(d(holiday)), "{holiday}");
    }
    assert!(!is_public_holiday(d("2026-10-13")));
    assert!(is_working_day(d("2026-10-13")), "a Tuesday");
    assert!(!is_working_day(d("2026-10-31")), "a Saturday");
}

#[test]
fn the_next_working_day_skips_weekends_and_holidays() {
    assert_eq!(next_working_day(d("2026-10-13")), d("2026-10-13"));
    assert_eq!(next_working_day(d("2026-10-10")), d("2026-10-12"));
    assert_eq!(next_working_day(d("2027-01-10")), d("2027-01-11"));
    assert_eq!(next_working_day(d("2026-12-25")), d("2026-12-28"));
    assert_eq!(
        next_working_day(d("2026-04-03")),
        d("2026-04-07"),
        "Good Friday to Tuesday"
    );
}
