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
fn back_shuts_what_lies_over_the_call_first_then_leads_one_screen_back_and_only_on_a_phone() {
    // a desktop's Escape is the text field's, but for an open menu
    for screen in [UiScreen::Room, UiScreen::Waiting, UiScreen::Direct, UiScreen::Lobby, UiScreen::Call] {
        assert_eq!(back_step_of(false, false, screen), None);
    }
    assert_eq!(back_step_of(false, true, UiScreen::Call), Some(BackStep::Sheet));
    assert_eq!(back_step_of(true, true, UiScreen::Call), Some(BackStep::Sheet));
    // a room's page, the lobby and the direct-call page lead back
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
