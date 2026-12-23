use super::*;

fn state() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start(String::new(), rooms::Relay::Default, "a test"));
    s
}

#[test]
fn the_controls_fade_only_after_the_pointer_moved_and_rested_and_nothing_is_open() {
    let mut ui = CallUi::default();
    assert!(!ui.rest(100_000, false), "nobody moved a pointer yet: they stay");
    ui.wake(100_000);
    assert!(!ui.rest(100_000 + IDLE_MS - 1, false));
    ui.popup = Some(Popup::More);
    assert!(!ui.rest(100_000 + IDLE_MS, false), "a menu is open");
    ui.popup = None;
    assert!(ui.rest(100_000 + IDLE_MS, false) && ui.idle);
    assert!(ui.wake(200_000) && !ui.idle, "they come back");
}

#[test]
fn a_reaction_flies_for_its_time_and_only_so_many_at_once() {
    let mut ui = CallUi::default();
    assert!(!ui.react(String::from("Ben"), REACTIONS.len() as u8, 0), "a reaction of a newer version is passed over");
    for i in 0..10 {
        assert!(ui.react(String::from("Ben"), 0, i));
    }
    assert_eq!(ui.reactions.len(), REACTIONS_SHOWN);
    let serials: BTreeSet<u64> = ui.reactions.iter().map(|r| r.serial).collect();
    assert_eq!(serials.len(), REACTIONS_SHOWN, "the same reaction twice is two");
    assert!(ui.expire(9 + REACTION_MS) && ui.reactions.is_empty());
}

#[test]
fn leaving_the_call_takes_the_hand_down_and_shuts_what_was_open() {
    let mut s = state();
    s.call.hand = true;
    s.call.popup = Some(Popup::React);
    s.call.pinned = Some(7);
    assert!(my_state(&s).hand, "the others see the hand");
    s.call.leave();
    assert!(!my_state(&s).hand && s.call.popup.is_none() && s.call.pinned.is_none());
}

#[test]
fn a_pin_puts_a_person_on_the_stage_and_the_same_pin_takes_them_off() {
    let mut s = state();
    s.remotes = vec![Remote::new(1, String::from("node-a")), Remote::new(2, String::from("node-b"))];
    let second = s.remotes[1].key;
    pin(&mut s, second);
    assert_eq!(arrangement(&s).stage, Some(camera_of(second)), "without the speaker view");
    pin(&mut s, second);
    assert_eq!(arrangement(&s).stage, None);
}

#[test]
fn a_reaction_and_a_hand_of_a_peer_arrive_with_its_messages() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.remotes = vec![Remote::new(4, String::from("node-a"))];
    assert!(apply_peer_state(&mut s, 4, &audio::encode_reaction(1)));
    assert_eq!(s.call.reactions.len(), 1);
    assert!(!apply_peer_state(&mut s, 4, &audio::encode_reaction(200)));
    let hand = audio::PeerState { hand: true, ..audio::PeerState::default() };
    assert!(apply_peer_state(&mut s, 4, &audio::encode_state(hand)));
    assert!(s.remotes[0].state.is_some_and(|state| state.hand));
}

#[test]
fn faded_controls_come_back_with_a_move_of_the_mouse_and_with_a_fingers_tap_only() {
    let mut ui = CallUi::default();
    ui.stage_idle(true);
    assert!(!ui.moved(1, true, false, 400.0, 860.0) && ui.idle, "a phone: the press must not land on a button nobody saw");
    assert!(!ui.moved(2, false, true, 400.0, 860.0) && ui.idle, "nor a finger's on a computer");
    assert!(ui.wake(3) && !ui.idle, "the tap brings them back");
    ui.stage_idle(true);
    assert!(ui.moved(4, false, false, 400.0, 860.0) && !ui.idle);
}

#[test]
fn the_controls_stay_under_a_pointer_that_rests_on_them() {
    let mut ui = CallUi::default();
    let later = 10 * IDLE_MS;
    ui.moved(1, false, false, 780.0, 800.0);
    assert!(!ui.rest(later, false), "on the bar");
    ui.moved(1, false, false, 20.0, 800.0);
    assert!(!ui.rest(later, false), "on the row at the top");
    ui.moved(1, false, false, 400.0, 800.0);
    assert!(ui.rest(later, false), "on the pictures");
    ui.wake(1);
    ui.moved(1, true, false, 780.0, 800.0);
    assert!(ui.rest(later, false), "a finger does not rest");
}

#[test]
fn a_window_that_was_maximized_is_maximized_again_after_the_whole_screen() {
    let mut ui = CallUi::default();
    assert_eq!(ui.next_frame(WindowFrame::Maximized), WindowFrame::Fullscreen);
    assert_eq!(ui.next_frame(WindowFrame::Fullscreen), WindowFrame::Maximized);
    assert_eq!(ui.next_frame(WindowFrame::Fullscreen), WindowFrame::Normal, "nothing is known of before");
}

#[test]
fn the_controls_stay_for_who_uses_the_keyboard() {
    let mut ui = CallUi::default();
    let later = 10 * IDLE_MS;
    assert!(!ui.key(1, false) && !ui.rest(later, false), "keys alone never start the fading");
    ui.moved(1, false, false, 400.0, 800.0);
    ui.key(2, true);
    assert!(!ui.rest(later, false), "the focus is on a control: Enter presses one that is seen");
    ui.moved(3, false, false, 400.0, 800.0);
    assert!(ui.rest(later, false));
    assert!(ui.key(later, false) && !ui.idle, "a shortcut brings them back");
}

fn room_of(id: &str) -> chatroom::ChatRoom {
    chatroom::ChatRoom::sample(id, "4k7-29q", chatroom::RoomKind::Chat, "me", &[("me", "Ada"), ("ben", "Ben")], &[(1, "Hello")], 1)
}

#[test]
fn a_knock_put_aside_is_put_aside_in_its_room_until_it_is_gone_or_the_call_is_left() {
    let mut s = state();
    for id in ["r1", "r2"] {
        let mut chat = room_of(id);
        chat.sample_knock("cleo", "Cleo");
        s.chats.insert(String::from(id), chat);
    }
    let shown = |s: &MeetState, id: &str| knock_rows(s, &s.chats[id]).len();
    let key = s.chats["r1"].knocks().next().map(|k| knock_key("r1", k)).expect("a knock");
    s.call.refused.insert(key);
    assert_eq!((shown(&s, "r1"), shown(&s, "r2")), (0, 1), "another room asks on its own");
    tick(&mut s);
    assert_eq!(shown(&s, "r1"), 0, "it still stands");
    s.chats.get_mut("r1").expect("the room").sample_knock("cleo", "");
    tick(&mut s);
    s.chats.get_mut("r1").expect("the room").sample_knock("cleo", "Cleo");
    assert_eq!(shown(&s, "r1"), 1, "she asks again");
    let key = s.chats["r1"].knocks().next().map(|k| knock_key("r1", k)).expect("a knock");
    s.call.refused.insert(key);
    s.call.leave();
    assert_eq!(shown(&s, "r1"), 1, "the room's page has it after the call");
}

#[test]
fn leave_room_asks_in_the_room_it_was_pressed_in_only() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    for id in ["r1", "r2"] {
        s.chats.insert(String::from(id), room_of(id));
    }
    s.open_room = Some(String::from("r1"));
    s.call.leaving = Some(String::from("r1"));
    assert!(snapshot(&s).call.leaving);
    s.open_room = Some(String::from("r2"));
    assert!(!snapshot(&s).call.leaving, "nobody pressed it here");
    close_room_view(&mut s);
    s.open_room = Some(String::from("r1"));
    assert!(!snapshot(&s).call.leaving, "nor is it still open on the way back");
}

#[test]
fn a_message_is_read_only_while_the_window_is_in_use() {
    let mut s = state();
    s.chats.insert(String::from("r1"), room_of("r1"));
    s.open_room = Some(String::from("r1"));
    assert_eq!(s.chats["r1"].unread(), 1);
    assert!(!read_what_shows(&mut s, false));
    assert_eq!(s.chats["r1"].unread(), 1, "the window is behind another: it is announced");
    assert!(read_what_shows(&mut s, true));
    assert_eq!(s.chats["r1"].unread(), 0);
}

#[test]
fn a_report_names_the_person_and_the_code_of_the_device() {
    let who = Reported { name: String::from("Eve"), code: String::from("1234 5678") };
    let report = report_of(&state(), &who);
    assert_eq!((report.app, report.name.as_str(), report.person.as_str(), report.room.as_str()), ("AzMeet", "Eve", "1234 5678", ""));
    let link = azul_appkit::abuse::link(&report);
    assert!(link.starts_with("mailto:abuse@azlin.io?") && link.contains("Person%3A%201234%205678"), "{link}");
}
