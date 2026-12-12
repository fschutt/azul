//! The form of a window, how its sidebar starts, what a choice does to a phone's drawer.

use azul::widgets::{FormFactor, SidebarState};

use super::*;

#[test]
fn the_form_variable_asks_for_a_phone_or_a_desktop_in_any_case_and_otherwise_the_window_decides() {
    assert_eq!(form_of(Some("phone")), FormFactor::Phone);
    assert_eq!(form_of(Some(" Phone ")), FormFactor::Phone);
    assert_eq!(form_of(Some("DESKTOP")), FormFactor::Desktop);
    assert_eq!(form_of(Some("tablet")), FormFactor::Auto);
    assert_eq!(form_of(Some("")), FormFactor::Auto);
    assert_eq!(form_of(None), FormFactor::Auto);
}

#[test]
fn a_variable_that_is_not_set_is_the_windows_decision() {
    assert_eq!(form_from_env("AZLIN_APPKIT_FORM_TEST_NEVER_SET"), FormFactor::Auto);
}

#[test]
fn the_engines_rule_follows_a_chosen_form_and_asks_the_window_for_auto() {
    // outside a layout no window is being built: a chosen form is itself, `Auto` is no phone
    assert!(phone_of(FormFactor::Phone));
    assert!(!phone_of(FormFactor::Desktop));
    assert!(!phone_of(FormFactor::Auto), "no window is being laid out: nothing simulates a phone");
}

#[test]
fn before_the_first_layout_a_window_is_a_phone_by_its_form_and_on_a_touch_platform_by_its_platform() {
    for touch in [true, false] {
        assert!(starts_as_phone(FormFactor::Phone, touch), "a chosen phone is a phone whatever the platform");
        assert!(!starts_as_phone(FormFactor::Desktop, touch), "a chosen desktop is none whatever the platform");
    }
    assert!(starts_as_phone(FormFactor::Auto, true));
    assert!(!starts_as_phone(FormFactor::Auto, false));
}

#[test]
fn a_phone_starts_with_the_drawer_shut_and_a_desktop_as_it_was_left() {
    for collapsed in [true, false] {
        assert_eq!(initial_sidebar(FormFactor::Phone, false, collapsed), SidebarState::Rail);
        assert_eq!(initial_sidebar(FormFactor::Auto, true, collapsed), SidebarState::Rail, "a touch platform is a phone's");
    }
    assert_eq!(initial_sidebar(FormFactor::Desktop, true, false), SidebarState::Expanded);
    assert_eq!(initial_sidebar(FormFactor::Desktop, true, true), SidebarState::Rail, "a desktop left with the rail starts with it");
    assert_eq!(initial_sidebar(FormFactor::Auto, false, false), SidebarState::Expanded);
    assert_eq!(initial_sidebar(FormFactor::Auto, false, true), SidebarState::Rail);
}

#[test]
fn choosing_a_row_closes_a_phones_drawer_and_nothing_else() {
    assert_eq!(after_choice(SidebarState::Expanded, true), SidebarState::Rail);
    assert_eq!(after_choice(SidebarState::Expanded, false), SidebarState::Expanded);
    assert_eq!(after_choice(SidebarState::Rail, true), SidebarState::Rail);
    assert_eq!(after_choice(SidebarState::Rail, false), SidebarState::Rail);
    assert_eq!(after_choice(SidebarState::Handle, true), SidebarState::Handle);
}
