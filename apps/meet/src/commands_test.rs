use azul_appkit::command_bar_rules::check;

use super::*;

#[test]
fn the_table_has_no_problem_the_bar_can_name() {
    assert_eq!(check(&COMMANDS), Vec::<String>::new());
}

#[test]
fn every_command_runs_the_callback_of_its_button_except_join_which_takes_its_text() {
    for command in &COMMANDS {
        let has = callback_of(command.action).is_some();
        assert_eq!(has, command.action != action::JOIN, "{}", command.name);
    }
    assert_eq!(COMMANDS[2].action, action::JOIN);
    assert!(COMMANDS[2].args.takes_text(), "join takes the link or the code");
}

#[test]
fn the_actions_are_numbered_by_their_place_in_the_table() {
    for (index, command) in COMMANDS.iter().enumerate() {
        assert_eq!(command.action, index, "{}", command.name);
    }
}

#[test]
fn a_command_that_needs_a_call_or_a_room_says_why_it_cannot_run() {
    assert_eq!(unavailable_why(action::MIC, false, false, true), Some("azmeet-needs-call"));
    assert_eq!(unavailable_why(action::LEAVE, false, true, true), Some("azmeet-needs-call"));
    assert_eq!(unavailable_why(action::MIC, true, true, true), None);
    assert_eq!(unavailable_why(action::COPY_LINK, false, false, true), Some("azmeet-needs-room"));
    assert_eq!(unavailable_why(action::COPY_LINK, false, true, true), None);
    // a screen is shared only where the system can capture one
    assert_eq!(unavailable_why(action::SHARE, true, true, false), Some("azmeet-share-unavailable"));
    assert_eq!(unavailable_why(action::SHARE, true, true, true), None);
    // the rest can always run
    for action in [action::NEW_CHAT, action::NEW_MEETING, action::JOIN, action::SETTINGS, action::DIRECT_CALL, action::CONNECTION_SETTINGS] {
        assert_eq!(unavailable_why(action, false, false, false), None);
    }
}

fn room(id: &str, title: &str, lines: &[&str]) -> Searchable {
    Searchable { id: id.to_string(), title: title.to_string(), lines: lines.iter().map(|line| (*line).to_string()).collect() }
}

#[test]
fn a_room_is_found_by_its_title_or_by_a_line_of_its_chat_whatever_the_case() {
    let rooms = [
        room("a", "Chat room xq4-8kd-2nm", &["Is the gate green?", "Yes."]),
        room("b", "Meeting 4k7-29q", &["The icons are in the folder."]),
        room("c", "Chat room m2n-77x", &[]),
    ];
    assert_eq!(matching(&rooms, "meeting"), vec![1]);
    assert_eq!(matching(&rooms, "GATE"), vec![0]);
    assert_eq!(matching(&rooms, "chat room"), vec![0, 2]);
    assert_eq!(matching(&rooms, "  icons "), vec![1], "the needle is trimmed");
}

#[test]
fn an_empty_needle_and_a_word_nobody_wrote_find_nothing() {
    let rooms = [room("a", "Chat room xq4-8kd-2nm", &["hello"])];
    assert!(matching(&rooms, "").is_empty());
    assert!(matching(&rooms, "   ").is_empty());
    assert!(matching(&rooms, "zebra").is_empty());
    assert!(matching(&[], "hello").is_empty());
}

#[test]
fn copy_link_copies_the_link_of_the_room_on_the_screen() {
    let (view, call) = (callback_in(action::COPY_LINK, true), callback_in(action::COPY_LINK, false));
    assert!(view.is_some() && call.is_some());
    assert_ne!(view.map(|f| f as usize), call.map(|f| f as usize), "a room's view has a link of its own");
    assert_eq!(callback_in(action::MIC, true).map(|f| f as usize), callback_in(action::MIC, false).map(|f| f as usize));
}

#[test]
fn a_hit_found_before_a_call_does_not_open_a_room_in_the_call() {
    let mut s = MeetState::new("Ada", make_kit());
    let mut room = RoomSession::new(String::new(), rooms::Relay::Default);
    room.stage = Stage::InRoom;
    s.room = Some(room);
    s.search_hits = vec![String::from("a-room")];
    s.show_hit(0);
    assert_eq!((s.search_shown, s.open_room), (None, None));
}
