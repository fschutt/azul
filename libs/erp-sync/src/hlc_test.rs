use super::*;

/// Times and their texts, worked out with another tool (Python's datetime): the epoch, leap days,
/// the end of a century that is not a leap year, the 32-bit limit, the last millisecond we write.
const KNOWN: &[(u64, &str)] = &[
    (0, "1970-01-01T00:00:00.000Z"),
    (68_169_600_001, "1972-02-29T00:00:00.001Z"),
    (946_684_799_999, "1999-12-31T23:59:59.999Z"),
    (951_782_400_000, "2000-02-29T00:00:00.000Z"),
    (1_709_208_000_005, "2024-02-29T12:00:00.005Z"),
    (1_790_985_600_000, "2026-10-03T00:00:00.000Z"),
    (1_797_066_843_120, "2026-12-12T09:14:03.120Z"),
    (2_147_483_647_000, "2038-01-19T03:14:07.000Z"),
    (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
    (13_574_563_200_000, "2400-02-29T00:00:00.000Z"),
    (253_402_300_799_999, "9999-12-31T23:59:59.999Z"),
];

#[test]
fn the_text_of_the_design_is_the_text_of_the_code() {
    let clock = Hlc::new(1_797_066_843_120, 7, "d-7f3a");
    assert_eq!(clock.to_text(), "2026-12-12T09:14:03.120Z-0007-d-7f3a");
    assert_eq!(clock.to_string(), clock.to_text());
    assert_eq!(Hlc::parse("2026-12-12T09:14:03.120Z-0007-d-7f3a"), Ok(clock));
}

#[test]
fn every_known_time_is_written_and_read() {
    for (wall_ms, stamp) in KNOWN {
        let clock = Hlc::new(*wall_ms, 12, "dev-1");
        assert_eq!(clock.to_text(), format!("{stamp}-0012-dev-1"));
        assert_eq!(Hlc::parse(&clock.to_text()), Ok(clock), "{stamp}");
    }
}

#[test]
fn a_time_past_the_last_one_is_written_as_the_last_one() {
    assert_eq!(MAX_WALL_MS, 253_402_300_799_999);
    let clock = Hlc::new(u64::MAX, 1, "a");
    assert_eq!(clock.to_text(), "9999-12-31T23:59:59.999Z-0001-a");
}

#[test]
fn a_counter_has_at_least_four_digits_and_may_have_more() {
    assert_eq!(Hlc::new(0, 0, "a").to_text(), "1970-01-01T00:00:00.000Z-0000-a");
    assert_eq!(Hlc::new(0, 12_345, "a").to_text(), "1970-01-01T00:00:00.000Z-12345-a");
    assert_eq!(Hlc::parse("1970-01-01T00:00:00.000Z-12345-a"), Ok(Hlc::new(0, 12_345, "a")));
    assert_eq!(Hlc::parse("1970-01-01T00:00:00.000Z-7-a"), Ok(Hlc::new(0, 7, "a")));
    assert_eq!(Hlc::new(0, u32::MAX, "a").to_text(), "1970-01-01T00:00:00.000Z-4294967295-a");
    assert_eq!(Hlc::parse("1970-01-01T00:00:00.000Z-4294967295-a"), Ok(Hlc::new(0, u32::MAX, "a")));
}

#[test]
fn clocks_are_in_one_total_order_by_time_then_counter_then_device() {
    let first = Hlc::new(1_000, 0, "b");
    let same_time_later_counter = Hlc::new(1_000, 1, "a");
    let later_time = Hlc::new(1_001, 0, "a");
    let same_but_device = Hlc::new(1_000, 1, "b");
    assert!(first < same_time_later_counter);
    assert!(same_time_later_counter < same_but_device);
    assert!(same_but_device < later_time);
    let mut clocks = vec![later_time.clone(), same_but_device.clone(), first.clone(), same_time_later_counter.clone()];
    clocks.sort();
    assert_eq!(clocks, vec![first, same_time_later_counter, same_but_device, later_time]);
}

#[test]
fn the_text_sorts_like_the_clock_for_clocks_of_one_width() {
    let a = Hlc::new(1_797_066_843_120, 7, "d-1");
    let b = Hlc::new(1_797_066_843_121, 0, "d-1");
    assert!(a < b && a.to_text() < b.to_text());
}

#[test]
fn a_text_that_is_no_clock_is_refused_with_a_sentence() {
    let good = "2026-12-12T09:14:03.120Z-0007-d-7f3a";
    assert!(Hlc::parse(good).is_ok());
    for bad in [
        "",
        "2026-12-12",
        "2026-12-12T09:14:03.120Z",
        "2026-12-12T09:14:03.120Z-0007",
        "2026-12-12T09:14:03.120Z-0007-",
        "2026-12-12T09:14:03.120Z--d",
        "2026-12-12T09:14:03.120Z-00x7-d",
        "2026-12-12T09:14:03.120Z-4294967296-d",
        "2026-12-12T09:14:03.120Z-12345678901-d",
        "2026-12-12T09:14:03.120Z-0007-d/x",
        "2026-12-12T09:14:03.120Z-0007-d.x",
        "2026-12-12T09:14:03.120Z-0007-d x",
        "2026-12-12 09:14:03.120Z-0007-d",
        "2026-12-12T09:14:03.120-0007-d",
        "2026-12-12T09:14:03.120Z+0007-d",
        "2026-13-12T09:14:03.120Z-0007-d",
        "2026-00-12T09:14:03.120Z-0007-d",
        "2026-12-00T09:14:03.120Z-0007-d",
        "2026-04-31T09:14:03.120Z-0007-d",
        "2026-02-29T09:14:03.120Z-0007-d",
        "2026-12-32T09:14:03.120Z-0007-d",
        "2026-12-12T24:00:00.000Z-0007-d",
        "2026-12-12T09:60:00.000Z-0007-d",
        "2026-12-12T09:14:60.000Z-0007-d",
        "1969-12-31T23:59:59.999Z-0007-d",
        "é026-12-12T09:14:03.120Z-0007-d",
        "2026-12-12T09:14:03.120Zé-0007-d",
    ] {
        let why = Hlc::parse(bad).err().unwrap_or_else(|| panic!("{bad:?} was read"));
        assert!(why.contains("is not a clock"), "{bad:?}: {why}");
    }
}

#[test]
fn a_device_id_of_sixty_four_bytes_is_read_and_one_of_sixty_five_is_not() {
    let id64 = "a".repeat(64);
    let id65 = "a".repeat(65);
    assert!(Hlc::parse(&format!("1970-01-01T00:00:00.000Z-0000-{id64}")).is_ok());
    assert!(Hlc::parse(&format!("1970-01-01T00:00:00.000Z-0000-{id65}")).is_err());
}

#[test]
fn the_error_does_not_echo_a_long_text() {
    let long = "x".repeat(10_000);
    let why = Hlc::parse(&long).err().expect("refused");
    assert!(why.len() < 300, "{} bytes", why.len());
}

#[test]
fn a_device_id_is_a_short_name_without_a_separator() {
    let longest = "x".repeat(64);
    let too_long = "x".repeat(65);
    for good in ["a", "d-7f3a", "laptop_2", "A1-b2_c3", longest.as_str()] {
        assert!(valid_device_id(good), "{good}");
    }
    for bad in ["", "a b", "a/b", "a\\b", "a.b", "..", "ä", "a\n", too_long.as_str()] {
        assert!(!valid_device_id(bad), "{bad:?}");
    }
}

#[test]
fn every_day_of_a_few_years_goes_to_a_date_and_back() {
    // 1970-01-01 to 2105-12-31 at a step that touches every month and every day of the month.
    let mut wall_ms = 0_u64;
    while wall_ms <= 4_260_000_000_000 {
        let text = Hlc::new(wall_ms, 0, "a").to_text();
        assert_eq!(Hlc::parse(&text).map(|c| c.wall_ms), Ok(wall_ms), "{text}");
        wall_ms += 86_400_000 * 7 + 3_600_000 * 5 + 7;
    }
}
