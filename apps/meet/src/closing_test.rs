use super::*;

fn in_a_call() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    let mut room = room_at_start(String::new(), rooms::Relay::Default, "a test");
    room.stage = Stage::InRoom;
    room.room_id = String::from("a2h859hyqkfaa11nhzxfh3gd7f");
    s.room = Some(room);
    s.remotes.push(Remote::new(1, String::from("node-ben")));
    s
}

#[test]
fn the_window_closes_at_once_outside_a_call() {
    let mut s = MeetState::new("Ada", make_kit());
    assert!(matches!(ask(&mut s, 0, 0), OnClose::Go));
    assert_eq!(s.closing, Closing::No);
}

#[test]
fn during_a_call_it_leaves_first_and_a_second_wish_does_not_wait_for_the_service() {
    let mut s = in_a_call();
    assert!(matches!(ask(&mut s, 1_000, 0), OnClose::Leave(_)));
    assert!(s.remotes.is_empty() && !accepts_peers(&s), "the call is left");
    assert_eq!((s.closing.look(1_000, false), s.closing.look(1_000 + AT_MOST_MS, true)), (Look::Wait, Look::Close), "{:?}", s.closing);
    assert!(matches!(ask(&mut s, 1_100, 0), OnClose::Go));
    assert_eq!(s.closing.look(1_100, false), Look::Over, "the look at the clock closes nothing any more");
}

#[test]
fn the_answer_of_the_service_lets_it_go() {
    let mut s = in_a_call();
    told(&mut s);
    assert_eq!(s.closing, Closing::No, "the button Leave closes no window");
    s.closing = Closing::Telling { until_ms: 2_000 };
    assert_eq!(s.closing.look(1_999, false), Look::Wait);
    told(&mut s);
    assert_eq!(s.closing.look(0, false), Look::Close);
}

/// Once the call was left the window went, with the last lines of the chat still in the queue.
#[test]
fn the_files_are_waited_for_after_the_call_was_left() {
    let mut s = in_a_call();
    s.files.put(vec![(String::from("meet/a/chat.jsonl"), b"1".to_vec()).into()]);
    assert!(matches!(ask(&mut s, 0, 0), OnClose::Leave(_)));
    told(&mut s);
    assert!(matches!(ask(&mut s, 10, 10), OnClose::Save));
    // the window stayed, and the person is in a call again: it is left like the first one
    s.room.as_mut().expect("the room stays on the list").stage = Stage::InRoom;
    assert!(accepts_peers(&s));
    assert!(matches!(ask(&mut s, 20, 20), OnClose::Leave(_)));
}

/// Closed on a slow disk, then into a call: the window went in the middle of it, once the files had landed.
#[test]
fn a_call_that_begins_takes_the_close_back() {
    let mut s = MeetState::new("Ada", make_kit());
    s.files.put(vec![(String::from("meet/a/chat.jsonl"), b"1".to_vec()).into()]);
    assert!(matches!(ask(&mut s, 0, 0), OnClose::Save));
    assert_eq!(s.files.asked(), store::Asked::Saving);
    call_begins(&mut s);
    assert_eq!(s.files.asked(), store::Asked::Nobody);
    let held_back = data_tree::held_back(&s);
    assert_eq!(s.files.held(10, held_back), None, "the landed files close nothing");
}

#[test]
fn a_recording_is_saved_before_the_window_goes_but_not_without_end() {
    let told = Closing::Told { from_ms: 300, until_ms: 2_000 };
    assert_eq!((told.look(1_999, true), told.look(2_000, true)), (Look::Wait, Look::Close), "the file");
    assert_eq!((told.look(299, false), told.look(300, false)), (Look::Wait, Look::Close), "the goodbye of a direct call");
}
