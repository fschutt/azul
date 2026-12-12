use super::*;

#[test]
fn an_iso_date_with_a_time_is_read_in_utc() {
    assert_eq!(unix_from_iso("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(unix_from_iso("2026-10-27T10:00:00Z"), Some(1_793_095_200));
    assert_eq!(unix_from_iso("2026-10-27"), Some(1_793_059_200));
}

#[test]
fn a_zone_offset_and_a_fraction_are_honoured() {
    assert_eq!(unix_from_iso("2026-10-27T12:00:00+02:00"), unix_from_iso("2026-10-27T10:00:00Z"));
    assert_eq!(unix_from_iso("2026-10-27T05:00:00-05:00"), unix_from_iso("2026-10-27T10:00:00Z"));
    assert_eq!(unix_from_iso("2026-10-27T10:00:00.250Z"), unix_from_iso("2026-10-27T10:00:00Z"));
}

#[test]
fn text_that_is_no_date_is_none() {
    for bad in ["", "yesterday", "2026-13-01", "2026-00-10", "2026-10-27T25:00:00Z", "2026-10-27T10:00:00X", "2026-10-27T10:00"] {
        assert_eq!(unix_from_iso(bad), None, "{bad}");
    }
}

#[test]
fn a_date_goes_there_and_back() {
    for unix in [0, 86_399, 1_793_095_200, 4_102_444_800] {
        assert_eq!(unix_from_iso(&iso_from_unix(unix)), Some(unix));
    }
    assert_eq!(iso_from_unix(1_793_095_200), "2026-10-27T10:00:00Z");
}

#[test]
fn the_counting_pace_moves_its_clock_when_somebody_sleeps() {
    let pace = CountingPace::at(1000);
    pace.sleep(30);
    pace.sleep(5);
    assert_eq!(pace.now(), 1035);
    assert_eq!(pace.slept(), 35);
}
