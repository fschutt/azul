//! The title of the Home band: the room's name stands where a small line named the section ("Rooms") before.
//! The band has no such line, so the name of the place is all the band says about where the person is.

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
fn a_meeting_is_the_title_and_a_chat_room_says_what_it_is() {
    let meeting = place_of(UiScreen::Room, Some("4k7-29q"), &words());
    assert_eq!(meeting.name, "4k7-29q");
    let chat = place_of(UiScreen::Room, Some("Chat room xq4-8kd"), &words());
    assert_eq!(chat.name, "Chat room xq4-8kd");
}

#[test]
fn the_places_at_the_top_are_titled_by_their_own_names() {
    assert_eq!(place_of(UiScreen::Lobby, None, &words()).name, "Rooms");
    assert_eq!(place_of(UiScreen::Settings, None, &words()).name, "Settings");
}

#[test]
fn a_call_or_a_waiting_room_with_no_name_says_what_it_is() {
    assert_eq!(place_of(UiScreen::Call, None, &words()).name, "Call");
    assert_eq!(place_of(UiScreen::Waiting, None, &words()).name, "Waiting room");
}
