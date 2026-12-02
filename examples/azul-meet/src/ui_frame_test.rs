use super::*;

#[test]
fn the_form_variable_says_phone_or_desktop_in_any_case_else_the_window_decides() {
    assert_eq!(form_of(Some("phone")), FormFactor::Phone);
    assert_eq!(form_of(Some(" Phone ")), FormFactor::Phone);
    assert_eq!(form_of(Some("DESKTOP")), FormFactor::Desktop);
    assert_eq!(form_of(Some("tablet")), FormFactor::Auto);
    assert_eq!(form_of(Some("")), FormFactor::Auto);
    assert_eq!(form_of(None), FormFactor::Auto);
}

#[test]
fn a_window_is_a_phones_on_a_touch_platform_under_600_dp_or_when_asked() {
    assert!(is_phone(FormFactor::Phone, 1280.0, false));
    assert!(!is_phone(FormFactor::Desktop, 360.0, true));
    assert!(is_phone(FormFactor::Auto, 412.0, true));
    assert!(is_phone(FormFactor::Auto, 599.9, true));
    // a tablet, a landscape phone and a desktop window narrowed are not
    assert!(!is_phone(FormFactor::Auto, 600.0, true));
    assert!(!is_phone(FormFactor::Auto, 800.0, true));
    assert!(!is_phone(FormFactor::Auto, 360.0, false));
    // a width not known yet is no phone's by itself
    assert!(!is_phone(FormFactor::Auto, 0.0, true));
}

#[test]
fn the_sidebar_starts_as_the_rail_on_a_phone_and_open_on_a_desktop() {
    assert_eq!(initial_sidebar(FormFactor::Phone, true), SidebarState::Rail);
    assert_eq!(initial_sidebar(FormFactor::Desktop, false), SidebarState::Expanded);
    assert_eq!(initial_sidebar(FormFactor::Auto, false), SidebarState::Expanded);
    // a touch platform whose width is not known yet starts as a phone does
    assert_eq!(initial_sidebar(FormFactor::Auto, true), SidebarState::Rail);
}

#[test]
fn choosing_a_room_closes_a_phones_drawer_and_leaves_a_desktops_sidebar_open() {
    assert_eq!(after_choice(SidebarState::Expanded, true), SidebarState::Rail);
    assert_eq!(after_choice(SidebarState::Expanded, false), SidebarState::Expanded);
    assert_eq!(after_choice(SidebarState::Rail, true), SidebarState::Rail);
}

#[test]
fn back_folds_the_drawer_first_then_leads_one_screen_back_and_only_on_a_phone() {
    // a desktop's Escape is the text field's
    for screen in [UiScreen::Room, UiScreen::Waiting, UiScreen::Direct, UiScreen::Lobby] {
        assert_eq!(back_step_of(false, false, screen), None);
        assert_eq!(back_step_of(false, true, screen), None);
    }
    // the drawer goes before any screen
    assert_eq!(back_step_of(true, true, UiScreen::Room), Some(BackStep::Drawer));
    assert_eq!(back_step_of(true, true, UiScreen::Call), Some(BackStep::Drawer));
    // then a room's view, the waiting room and the direct-call page lead back
    assert_eq!(back_step_of(true, false, UiScreen::Room), Some(BackStep::Room));
    assert_eq!(back_step_of(true, false, UiScreen::Waiting), Some(BackStep::Waiting));
    assert_eq!(back_step_of(true, false, UiScreen::Direct), Some(BackStep::Direct));
}

#[test]
fn back_never_hangs_up_a_call_and_leaves_the_start_screen_and_the_settings_to_the_system() {
    assert_eq!(back_step_of(true, false, UiScreen::Call), None);
    assert_eq!(back_step_of(true, false, UiScreen::Lobby), None);
    // the settings are the kit's: it closes them on Escape before the app hears it
    assert_eq!(back_step_of(true, false, UiScreen::Settings), None);
}
