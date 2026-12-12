//! A room's title: a meeting is its code alone, a chat room says what it is, in both languages.

use super::*;

use azul_appkit::l10n::set_locale;

#[test]
fn a_meeting_is_titled_by_its_code_alone() {
    let _words = crate::l10n::in_english();
    assert_eq!(room_title(chatroom::RoomKind::Meeting, "4k7-29q"), "4k7-29q");
}

#[test]
fn a_chat_room_says_what_it_is_and_a_meeting_has_no_word_of_its_own_in_a_title() {
    let _words = crate::l10n::in_english();
    assert_eq!(room_title(chatroom::RoomKind::Chat, "xq4-8kd"), "Chat room xq4-8kd");
    assert!(!room_title(chatroom::RoomKind::Meeting, "4k7-29q").contains("Meeting"));
}

#[test]
fn a_meeting_that_has_no_code_yet_says_meeting() {
    let _words = crate::l10n::in_english();
    assert_eq!(room_title(chatroom::RoomKind::Meeting, ""), "Meeting");
}

#[test]
fn the_german_title_of_a_meeting_is_its_code_too() {
    let _words = crate::l10n::in_english();
    let _language = set_locale("de-DE");
    let title = room_title(chatroom::RoomKind::Meeting, "4k7-29q");
    let empty = room_title(chatroom::RoomKind::Meeting, "");
    assert_eq!(title, "4k7-29q");
    assert_eq!(empty, "Besprechung");
}
