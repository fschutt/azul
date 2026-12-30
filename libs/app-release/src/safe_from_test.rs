//! The line `safe-from`.

use super::*;

#[test]
fn a_known_hole_is_not_forgotten() {
    let safe = |value: &str| SafeFrom::parse(value).unwrap();
    for (now, before, below) in [
        ("none", "none", false),
        ("0.3.1", "none", false),
        ("0.3.1", "0.3.1", false),
        ("0.10.0", "0.9.0", false),
        ("none", "0.3.1", true),
        ("0.3.0", "0.3.1", true),
        ("0.9.0", "0.10.0", true),
    ] {
        assert_eq!(
            safe(now).is_below(&safe(before)),
            below,
            "{now} after {before}"
        );
        assert_eq!(safe(now).text(), now);
    }
    for wrong in ["", "None", "0", "v0.3.1", "0.3.1 ", "../x", "0.03.1"] {
        assert_eq!(SafeFrom::parse(wrong), None, "{wrong:?}");
    }
}

#[test]
fn a_version_is_offered_only_when_it_is_safe_itself() {
    let read = |value: &str| SafeFrom::read(value, "8.4.10").map_err(|refusal| refusal.why);
    assert_eq!(read("none"), Ok(SafeFrom::NoHoleKnown));
    for good in ["8.4.9", "8.4.10"] {
        assert_eq!(read(good), Ok(SafeFrom::Version(good.into())));
    }
    for wrong in ["8.4.11", "8.5.0", "", "soon"] {
        assert_eq!(read(wrong), Err(Why::Unreadable), "{wrong:?}");
    }
}
