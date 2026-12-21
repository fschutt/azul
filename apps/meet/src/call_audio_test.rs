use super::*;

#[test]
fn a_run_without_a_window_opens_no_device_under_either_name() {
    assert!(headless(Some("headless"), None) && headless(Some(" Headless "), Some("0")));
    assert!(headless(None, Some("1")) && headless(None, Some("true")));
    for off in ["", "0", "off", "False", "no", "none"] {
        assert!(!headless(None, Some(off)), "{off:?}");
    }
    assert!(!headless(None, None) && !headless(Some("cpu"), None));
    assert!(!headless(Some("cpu"), Some("1")), "a backend that is named wins");
}
