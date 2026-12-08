use super::*;

fn words() -> Words {
    Words {
        rooms: String::from("Rooms"),
        direct: String::from("Direct call"),
        waiting: String::from("Waiting room"),
        call: String::from("Call"),
        settings: String::from("Settings"),
    }
}

#[test]
fn the_start_screen_is_rooms_and_a_room_is_its_name_under_rooms() {
    let start = place_of(UiScreen::Lobby, None, &words());
    assert_eq!((start.crumbs.len(), start.name.as_str()), (0, "Rooms"));
    let room = place_of(UiScreen::Room, Some("Chat room xq4-8kd-2nm"), &words());
    assert_eq!(room.crumbs, vec![(String::from("Rooms"), TAG_ROOMS)]);
    assert_eq!(room.name, "Chat room xq4-8kd-2nm");
}

#[test]
fn a_waiting_room_and_a_call_without_a_name_say_what_they_are() {
    assert_eq!(place_of(UiScreen::Waiting, None, &words()).name, "Waiting room");
    assert_eq!(place_of(UiScreen::Call, None, &words()).name, "Call");
    assert_eq!(place_of(UiScreen::Call, Some("Meeting 4k7-29q"), &words()).name, "Meeting 4k7-29q");
    assert_eq!(place_of(UiScreen::Call, None, &words()).crumbs.len(), 1, "still under Rooms");
}

#[test]
fn the_direct_call_page_and_the_settings_have_their_own_names_and_no_trail() {
    let direct = place_of(UiScreen::Direct, None, &words());
    assert_eq!((direct.crumbs.len(), direct.name.as_str()), (0, "Direct call"));
    let settings = place_of(UiScreen::Settings, Some("Meeting 4k7-29q"), &words());
    assert_eq!((settings.crumbs.len(), settings.name.as_str()), (0, "Settings"), "the room's name does not leak into the settings");
}

#[test]
fn the_places_words_are_said_in_the_windows_language() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azmeet-sidebar-rooms"), "Rooms");
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(t("azmeet-sidebar-rooms"), "Räume");
    let _language = azul_appkit::l10n::set_locale("en-US");
}

#[test]
fn the_band_says_rooms_over_a_room_and_the_apps_name_over_a_place_at_the_top() {
    let room = place_of(UiScreen::Room, Some("Chat room xq4-8kd-2nm"), &words());
    assert_eq!(where_of(&room), "Rooms");
    let call = place_of(UiScreen::Call, None, &words());
    assert_eq!(where_of(&call), "Rooms", "a call is under Rooms too");
    assert_eq!(where_of(&place_of(UiScreen::Lobby, None, &words())), "AzMeet");
    assert_eq!(where_of(&place_of(UiScreen::Settings, None, &words())), "AzMeet");
}
