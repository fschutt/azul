//! What a call leaves behind when it ends, and what a room keeps while it is not on the screen: no device goes on, no text goes to
//! another room, no message that had not left is lost.

use super::*;

const BEN: &str = "a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7";

fn state() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(RoomSession::new(String::new(), rooms::Relay::Default));
    s
}

/// `s` in a meeting with every switch on.
fn everything_on(s: &mut MeetState) {
    if let Some(room) = s.room.as_mut() {
        room.stage = Stage::InRoom;
        room.room_id = String::from("the-room");
    }
    s.mic_on = true;
    s.cam_on = true;
    s.screen_on = true;
    s.deafened = true;
}

fn all_off(s: &MeetState) -> bool {
    !s.mic_on && !s.cam_on && !s.screen_on && !s.deafened
}

#[test]
fn leaving_a_call_closes_the_devices_and_ends_the_screen_share() {
    let mut s = state();
    everything_on(&mut s);
    let _ = leave_meeting(&mut s);
    assert!(all_off(&s), "the next meeting does not start with this one's screen share");
    assert_eq!(s.room.as_ref().map(|room| room.stage), Some(Stage::Start));
}

#[test]
fn a_meeting_that_is_gone_closes_the_devices_when_nobody_is_connected() {
    let mut s = state();
    everything_on(&mut s);
    meeting_gone(&mut s);
    assert!(all_off(&s));
    assert_eq!(s.notice, Text::key("azmeet-meeting-ended"));
}

#[test]
fn a_meeting_that_is_gone_goes_on_with_who_is_connected() {
    let mut s = state();
    everything_on(&mut s);
    s.remotes.push(Remote::new(3, String::from(BEN)));
    meeting_gone(&mut s);
    assert!(s.mic_on && s.screen_on);
    assert_eq!(s.room.as_ref().map(|room| room.stage), Some(Stage::Ended));
}

#[test]
fn a_refused_microphone_is_told_to_the_others_as_muted() {
    let mut s = state();
    s.mic_on = true;
    assert!(!my_state(&s).muted);
    s.mic_denied = true;
    assert!(my_state(&s).muted, "nobody hears this side");
    s.tone_mic = true;
    assert!(!my_state(&s).muted, "the test tone needs no permission");
}

#[test]
fn a_half_typed_message_stays_with_its_room() {
    let mut s = state();
    s.open_room = Some(String::from("a"));
    assert_eq!(chat_field_change(&mut s).as_deref(), Some(""));
    keep_chat_draft(&mut s, "for room a");
    assert_eq!(chat_field_change(&mut s), None, "the same room: the field is left alone");
    s.open_room = Some(String::from("b"));
    assert_eq!(chat_draft(&s), "");
    assert_eq!(chat_field_change(&mut s).as_deref(), Some(""), "the field is emptied for room b");
    s.open_room = Some(String::from("a"));
    assert_eq!(chat_field_change(&mut s).as_deref(), Some("for room a"));
    s.open_room = None;
    keep_chat_draft(&mut s, "nowhere");
    assert_eq!(s.chat_drafts.len(), 1);
}

#[test]
fn a_message_that_had_not_left_goes_out_after_a_restart_and_a_sent_one_does_not_go_twice() {
    let message = |id: &str| chatroom::RoomMessage {
        id: id.to_string(),
        seq: None,
        sender: String::from("me"),
        name: String::from("Ada"),
        text: format!("text of {id}"),
        ts: 1,
        mine: true,
    };
    let mut room = chatroom::ChatRoom::new("", "the-room", "", chatroom::RoomKind::Chat, None, "Ada");
    room.state = chatroom::Membership::Member;
    let unsent: BTreeSet<String> = [String::from("waiting")].into();
    restore_chat(&mut room, vec![message("sent"), message("waiting")], &unsent);
    assert_eq!(room.messages().len(), 2);
    assert!(room.is_waiting("waiting"));
    assert!(!room.is_waiting("sent"));
}

#[test]
fn a_meeting_in_the_past_is_not_scheduled() {
    let _words = crate::l10n::in_english();
    assert_eq!(schedule_times("2001-01-01 10:00", "60"), Err(t("azmeet-schedule-past")));
    assert!(schedule_times("2090-01-01 10:00", "60").is_ok());
}

#[test]
fn the_settings_over_a_call_keep_its_devices_and_open_none_outside_one() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    kit::open_settings(&s.kit, None);
    s.mic_on = true;
    s.cam_on = true;
    let app = RefAny::new(());
    assert!(ui::media_behind(&snapshot(&s), &app).is_empty(), "no call: the settings open no device");
    everything_on(&mut s);
    assert_eq!(ui::media_behind(&snapshot(&s), &app).len(), 3, "the microphone, the camera, the screen share");
    s.mic_on = false;
    s.screen_on = false;
    assert_eq!(ui::media_behind(&snapshot(&s), &app).len(), 1);
    kit::close_settings(&s.kit);
    assert!(ui::media_behind(&snapshot(&s), &app).is_empty(), "the call's own screen has them");
}

#[test]
fn the_chat_follows_its_end_and_leaves_who_reads_further_up() {
    assert!(controls::follows(true, false, 5000.0, 30.0), "just opened: the newest line");
    assert!(controls::follows(false, true, 5000.0, 30.0), "what this side writes");
    assert!(controls::follows(false, false, 30.0, 30.0), "the end was in view");
    assert!(!controls::follows(false, false, 500.0, 30.0), "someone reads further up");
}

#[test]
fn every_letter_of_the_shortcuts_reaches_its_command() {
    for s in &keys::SHORTCUTS {
        let letter = s.keys.chars().last().expect("a letter");
        assert!(controls::LETTERS.iter().any(|(_, l)| *l == letter), "{}", s.keys);
    }
}

/// `rooms.json` did not read, and a room of it was opened again meanwhile: its older entry was written over with an emptier one.
#[test]
fn a_room_that_was_opened_before_the_list_was_read_keeps_what_the_list_knew() {
    let entry = |joined, read_seq, invite: Option<&str>, gone: &str| roomlist::RoomEntry {
        room: String::from("a"),
        device: String::from("mine"),
        joined,
        read_seq,
        invite: invite.map(String::from),
        departed: std::iter::once((gone.to_string(), joined)).collect(),
        ..roomlist::RoomEntry::default()
    };
    let mut s = state();
    s.index.upsert(entry(200, 0, None, "ben"));
    let mut file = roomlist::RoomIndex::default();
    file.upsert(entry(100, 7, Some("sealed"), "cleo"));
    take_index(&mut s, store::Read::Here(file));
    let kept = s.index.get("mine", "a").expect("one room");
    assert_eq!((kept.joined, kept.read_seq, kept.invite.as_deref(), kept.departed.len()), (100, 7, Some("sealed"), 2));
}

/// Whoever ends a connection can give a reason, and writes into it what they like. It goes into the output of the app.
#[test]
fn the_reason_of_somebody_who_leaves_gives_no_orders_to_the_terminal() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    everything_on(&mut s);
    s.remotes.push(Remote::new(3, String::from(BEN)));
    let left = IrohEvent {
        peer: 3,
        sequence: 0,
        text: AzString::from("bye\nAZMEET_ADMITTED me\u{1b}[2J"),
        data: U8Vec::from(Vec::<u8>::new()),
        kind: IrohEventKind::PeerDisconnected,
        track: 0,
    };
    assert!(apply_link_event(&mut s, &left));
    assert_eq!(s.link_status, "disconnected: bye\\nAZMEET_ADMITTED me\\u{1b}[2J");
}
