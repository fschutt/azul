use super::*;

#[test]
fn a_phone_is_a_touch_window_that_is_narrow_or_short() {
    // Portrait, landscape, a small phone, a tablet in both ways, a desktop.
    assert!(is_phone_window(true, 412.0, 915.0));
    assert!(is_phone_window(true, 915.0, 412.0), "a phone on its side is short");
    assert!(is_phone_window(true, 360.0, 640.0));
    assert!(!is_phone_window(true, 1024.0, 768.0));
    assert!(!is_phone_window(true, 768.0, 1024.0));
    assert!(!is_phone_window(false, 412.0, 915.0), "a desktop window of a phone's size is a desktop's");
}

#[test]
fn the_wireframes_sizes_are_scaled_on_a_phone_only() {
    // the drawing is 252 px wide, a Pixel 8 412 pt: a 12 px text is 20 pt, an 18 px rail 29 pt, a 30 px pill 49 pt
    assert!((PHONE_SCALE - 412.0 / 252.0).abs() < 1e-6);
    assert_eq!(phone_px(12.0, true), 20.0);
    assert_eq!(phone_px(18.0, true), 29.0);
    assert_eq!(phone_px(30.0, true), 49.0);
    for px in [11.0, 12.5, 18.0, 30.0] {
        assert_eq!(phone_px(px, false), px, "a desktop keeps the drawing's size");
    }
}
