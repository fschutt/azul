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
    assert!(matches!(ask(&mut s, 0), OnClose::Go));
    assert_eq!(s.closing, Closing::No);
}

#[test]
fn during_a_call_it_leaves_first_and_a_second_wish_closes_at_once() {
    let mut s = in_a_call();
    assert!(matches!(ask(&mut s, 1_000), OnClose::Wait(_)));
    assert!(s.remotes.is_empty() && !accepts_peers(&s), "the call is left");
    let Closing::Telling { until_ms } = s.closing else { panic!("{:?}", s.closing) };
    assert!(!s.closing.may_go(1_000, false) && s.closing.may_go(until_ms, false) && until_ms <= 1_000 + AT_MOST_MS);
    assert!(matches!(ask(&mut s, 1_100), OnClose::Go));
}

#[test]
fn the_answer_of_the_service_lets_it_go() {
    let mut s = in_a_call();
    told(&mut s);
    assert_eq!(s.closing, Closing::No, "the button Leave closes no window");
    drop(ask(&mut s, 0));
    told(&mut s);
    assert!(s.closing.may_go(0, false));
}

#[test]
fn a_recording_is_saved_before_the_window_goes_but_not_without_end() {
    let told = Closing::Told { until_ms: 2_000 };
    assert!(!told.may_go(1_999, true) && told.may_go(2_000, true) && told.may_go(0, false));
}
