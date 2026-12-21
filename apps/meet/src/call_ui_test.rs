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
