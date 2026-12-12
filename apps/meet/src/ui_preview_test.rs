use super::*;

#[test]
fn a_size_a_drag_reported_is_held_to_what_the_app_keeps() {
    assert_eq!(clamped_preview_size(320.0), 320.0);
    assert_eq!(clamped_preview_size(0.0), 0.0);
    assert_eq!(clamped_preview_size(-5.0), 0.0, "no size is the widget's default");
    assert_eq!(clamped_preview_size(f32::NAN), 0.0);
    assert_eq!(clamped_preview_size(f32::INFINITY), 0.0);
    assert_eq!(clamped_preview_size(1.0e9), PREVIEW_SIZE_MAX);
}

#[test]
fn only_a_room_and_a_call_have_a_preview() {
    assert!(has_preview(UiScreen::Room));
    assert!(has_preview(UiScreen::Call));
    // the start page has no room, the waiting room's page holds the meeting, the others are pages
    for screen in [UiScreen::Lobby, UiScreen::Waiting, UiScreen::Direct, UiScreen::Settings] {
        assert!(!has_preview(screen), "{screen:?}");
    }
}
