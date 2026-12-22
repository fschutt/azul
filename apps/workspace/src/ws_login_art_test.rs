//! The pictures of the login screen: one for every month, each a picture the engine reads.

use super::*;

#[test]
fn every_month_has_its_own_picture_and_name() {
    for (index, miniature) in MINIATURES.iter().enumerate() {
        let month = u32::try_from(index).expect("a small number") + 1;
        assert!(decode(miniature).is_some(), "resources/login-art/{month:02}.webp is a picture the engine reads");
        assert!(miniature.bytes.len() <= 200_000, "{month}: {} bytes", miniature.bytes.len());
        assert!(miniature.anchor.0 <= 100 && miniature.anchor.1 <= 100, "{month}");
        assert_eq!(MINIATURES.iter().filter(|other| other.month_key == miniature.month_key).count(), 1, "{month}");
        assert!(std::ptr::eq(of(month), miniature), "{month}");
    }
}

#[test]
fn a_month_outside_the_calendar_is_january() {
    for month in [0, 13, u32::MAX] {
        assert_eq!(of(month).month_key, "kit-month-january", "{month}");
    }
    assert!((1..=12).contains(&this_month()));
}
