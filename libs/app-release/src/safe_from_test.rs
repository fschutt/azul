//! The line `safe-from`.

use super::*;

fn safe(value: &str) -> SafeFrom {
    SafeFrom::parse(value).unwrap()
}

/// The list before offered 0.3.1.
#[test]
fn a_known_hole_is_not_forgotten() {
    for (now, before, forgets) in [
        ("none", "none", false),
        ("0.3.1", "none", false),
        ("not-yet", "none", false),
        ("0.3.1", "0.3.1", false),
        ("0.10.0", "0.3.1", false),
        ("not-yet", "0.3.1", false),
        ("none", "0.3.1", true),
        ("0.3.0", "0.3.1", true),
        // 0.3.1 has the hole itself: only a newer version can be the fix
        ("not-yet", "not-yet", false),
        ("0.3.2", "not-yet", false),
        ("0.3.1", "not-yet", true),
        ("0.3.0", "not-yet", true),
        ("none", "not-yet", true),
    ] {
        assert_eq!(
            safe(now).forgets(&safe(before), "0.3.1"),
            forgets,
            "{now} after {before}"
        );
        assert_eq!(safe(now).text(), now);
    }
    assert!(
        safe("0.9.0").forgets(&safe("0.10.0"), "0.10.0"),
        "numbers, not words"
    );
    for wrong in [
        "", "None", "0", "v0.3.1", "0.3.1 ", "../x", "0.03.1", "not yet",
    ] {
        assert_eq!(SafeFrom::parse(wrong), None, "{wrong:?}");
    }
}

#[test]
fn a_version_is_offered_only_when_it_is_safe_itself_or_the_line_says_that_none_is() {
    let read = |value: &str| SafeFrom::read(value, "8.4.10").map_err(|refusal| refusal.why);
    for good in ["none", "8.4.9", "8.4.10", "not-yet"] {
        assert_eq!(read(good), Ok(safe(good)));
    }
    for wrong in ["8.4.11", "8.5.0", "", "soon"] {
        assert_eq!(read(wrong), Err(Why::Unreadable), "{wrong:?}");
    }
    // An ending that cannot be put in order is refused, not answered wrongly.
    assert_eq!(SafeFrom::parse("7.6.0-p101"), None);
    assert!(SafeFrom::read("7.5.0", "7.6.0-p101").is_err());
    assert!(safe("7.5.0").has_hole("7.6.0-p101") && !safe("7.5.0").has_hole("7.6.0"));
    assert!(safe("not-yet").has_hole("8.4.9") && safe("not-yet").has_hole("9.0.0"));
}
