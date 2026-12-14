//! The window's readings of the clock and the disk: real for a shipped build, fixed by a test build's script.

use super::*;

/// An environment of `pairs`.
fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_string())
    }
}

const BOTH: [(&str, &str); 2] = [
    ("AZDRIVE_E2E_NOW", "1781516460"),
    ("AZDRIVE_E2E_DISK", "512000000000,320000000000"),
];

/// A shipped build reads neither switch, whatever its environment says.
#[test]
fn a_shipped_build_reads_no_switch() {
    let outside = Outside::declared(false, env(&BOTH));
    assert_eq!(outside, Outside::real());
    assert_eq!(outside.seen(Some(u64::MAX)), Some(u64::MAX));
}

/// A test build holds the values the script names.
#[test]
fn a_test_build_holds_the_values_of_the_script() {
    let outside = Outside::declared(true, env(&BOTH));
    assert_eq!(outside.now(), 1_781_516_460);
    assert_eq!(
        outside.disk("/anywhere"),
        Some((512_000_000_000, 320_000_000_000))
    );
    assert_eq!(outside.local_now().timestamp(), 1_781_516_460);
}

/// Without a switch the readings are the real ones, whatever the build.
#[test]
fn without_a_switch_the_readings_are_real() {
    let outside = Outside::declared(true, env(&[]));
    assert_eq!(outside, Outside::real());
    let before = i64::try_from(crate::actions::now_secs()).unwrap();
    let now = outside.now();
    assert!(now >= before && now <= before + 5, "{now} against {before}");
    assert_eq!(outside.seen(Some(42)), Some(42));
    assert_eq!(outside.seen(None), None);
}

/// The two switches are independent: a fixed clock leaves the disk real and the other way round.
#[test]
fn the_switches_are_independent() {
    let clock = Outside::declared(true, env(&[("AZDRIVE_E2E_NOW", "1000")]));
    assert_eq!(clock.now(), 1000);
    assert!(clock.disk.is_none());
    let disk = Outside::declared(true, env(&[("AZDRIVE_E2E_DISK", "100,40")]));
    assert_eq!(disk.now, None);
    assert_eq!(disk.disk("/anywhere"), Some((100, 40)));
}

/// A fixed clock shows a file's own date, but never one later than itself.
#[test]
fn a_fixed_clock_never_shows_a_file_from_after_itself() {
    let outside = Outside::declared(true, env(&[("AZDRIVE_E2E_NOW", "1000")]));
    assert_eq!(outside.seen(Some(999)), Some(999));
    assert_eq!(outside.seen(Some(1000)), Some(1000));
    assert_eq!(outside.seen(Some(1001)), Some(1000));
    assert_eq!(outside.seen(Some(u64::MAX)), Some(1000));
    assert_eq!(outside.seen(None), None);
}

/// A value that does not read, or is out of its limits, is ignored: the reading is the real one.
#[test]
fn a_bad_value_is_ignored() {
    for now in ["", "soon", "-5", "0", "4102444801", "99999999999999999999"] {
        let outside = Outside::declared(true, env(&[("AZDRIVE_E2E_NOW", now)]));
        assert_eq!(outside.now, None, "{now}");
    }
    for disk in [
        "",
        "100",
        "100,",
        ",40",
        "40,100",
        "a,b",
        "1152921504606846977,1",
        "100,40,1",
    ] {
        let outside = Outside::declared(true, env(&[("AZDRIVE_E2E_DISK", disk)]));
        assert_eq!(outside.disk, None, "{disk}");
    }
}

/// The edges that are allowed read.
#[test]
fn the_edges_of_the_limits_read() {
    let outside = Outside::declared(
        true,
        env(&[
            ("AZDRIVE_E2E_NOW", "4102444800"),
            ("AZDRIVE_E2E_DISK", " 1152921504606846976 , 0 "),
        ]),
    );
    assert_eq!(outside.now, Some(4_102_444_800));
    assert_eq!(outside.disk, Some((1 << 60, 0)));
    let least = Outside::declared(
        true,
        env(&[("AZDRIVE_E2E_NOW", "1"), ("AZDRIVE_E2E_DISK", "0,0")]),
    );
    assert_eq!(least.now, Some(1));
    assert_eq!(least.disk, Some((0, 0)));
}
