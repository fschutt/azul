//! The stamp of "recently added" and the 30 days: plain numbers, no vCard.

use super::*;

#[test]
fn a_stamp_names_the_utc_date_and_time() {
    assert_eq!(stamp(0), "19700101T000000Z");
    assert_eq!(stamp(951_868_800), "20000301T000000Z");
    assert_eq!(stamp(1_000_000_000), "20010909T014640Z");
    assert_eq!(stamp(1_700_000_000), "20231114T221320Z");
    assert_eq!(stamp(1_709_208_000), "20240229T120000Z", "a leap day");
}

#[test]
fn a_stamp_is_read_back_in_each_of_its_spellings() {
    assert_eq!(parse_stamp("20231114T221320Z"), Some(1_700_000_000));
    assert_eq!(parse_stamp("2023-11-14T22:13:20Z"), Some(1_700_000_000));
    assert_eq!(parse_stamp("20231114T221320"), Some(1_700_000_000), "no zone");
    assert_eq!(parse_stamp("  20231114T221320Z\n"), Some(1_700_000_000));
    assert_eq!(parse_stamp("20000301"), Some(951_868_800), "a date alone is its midnight");
    assert_eq!(parse_stamp("19700101T000000Z"), Some(0));
}

#[test]
fn text_that_is_no_date_is_no_stamp() {
    for bad in [
        "", "x", "recently", "2023", "202311", "20231114T2213", "20231301T000000Z", "20230230T000000Z",
        "20231114T250000Z", "20231114T226000Z", "20231100", "19691231T235959Z",
    ] {
        assert_eq!(parse_stamp(bad), None, "{bad:?}");
    }
    assert_eq!(parse_stamp("20240229"), Some(1_709_164_800), "29 February of a leap year");
    assert_eq!(parse_stamp("20230229"), None, "29 February of another");
}

#[test]
fn every_second_survives_the_round_trip() {
    let mut secs = 0u64;
    // a spread of moments from 1970 to 2300: the step is not a multiple of a day, a month or a year
    while secs < 10_000_000_000 {
        assert_eq!(parse_stamp(&stamp(secs)), Some(secs), "{secs}");
        secs += 4_321_987;
    }
    for edge in [86_399, 86_400, 951_868_799, 951_868_800, 4_107_542_400] {
        assert_eq!(parse_stamp(&stamp(edge)), Some(edge), "{edge}");
    }
}

#[test]
fn a_contact_is_recent_for_thirty_days() {
    let now = 1_700_000_000;
    let day = 86_400;
    assert!(is_recent(Some(now), now));
    assert!(is_recent(Some(now - 29 * day), now));
    assert!(is_recent(Some(now - 30 * day), now), "the thirtieth day is still in");
    assert!(!is_recent(Some(now - 30 * day - 1), now));
    assert!(!is_recent(Some(0), now));
    assert!(is_recent(Some(now + 5 * day), now), "a clock set back: recent");
}

#[test]
fn a_contact_without_a_date_is_not_recent() {
    assert!(!is_recent(None, 1_700_000_000));
    assert!(!is_recent(None, 0));
}

#[test]
fn the_property_has_the_azlin_prefix_of_the_favourite_flag() {
    assert!(PROPERTY.starts_with("X-AZLIN-"));
    assert_eq!(PROPERTY, PROPERTY.to_uppercase(), "vCard names are read upper case");
}
