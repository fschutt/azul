//! The first-sync window as the settings say it.

use super::*;
use crate::sync::Window;

#[test]
fn recent_mail_only_is_the_default_and_a_switch_turns_it_off() {
    assert_eq!(window_setting(true, None, None), Some(Window::RECENT));
    assert_eq!(window_setting(false, None, None), None, "off: everything is downloaded");
}

#[test]
fn the_months_and_the_count_are_numbers_and_a_limit_of_zero_is_left_out() {
    assert_eq!(
        window_setting(true, Some("3"), Some("200")),
        Some(Window {
            months: 3,
            max_messages: 200
        })
    );
    assert_eq!(
        window_setting(true, Some("0"), Some(" 7 ")),
        Some(Window {
            months: 0,
            max_messages: 7
        })
    );
    assert_eq!(window_setting(true, Some("many"), Some("-4")), Some(Window::RECENT), "no number: the default");
    let huge = window_setting(true, Some("99999999"), Some("99999999")).unwrap();
    assert_eq!((huge.months, huge.max_messages), (1200, 1_000_000), "capped, not crashed");
}
