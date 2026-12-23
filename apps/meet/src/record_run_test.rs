use super::*;

const CONN: u64 = 1;

/// Ada in a call with Ben.
fn in_a_call() -> (MeetState, u64) {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    let mut room = room_at_start(String::new(), rooms::Relay::Default, "a test");
    room.stage = Stage::InRoom;
    room.room_id = String::from("a2h859hyqkfaa11nhzxfh3gd7f");
    s.room = Some(room);
    s.remotes.push(Remote::new(CONN, String::from("node-ben")));
    let ben = s.remotes[0].key;
    (s, ben)
}

#[test]
fn who_records_is_shown_with_a_question_and_a_no_keeps_the_mark() {
    let _words = crate::l10n::in_english();
    let (mut s, ben) = in_a_call();
    assert_eq!(view(&s), View::default());
    assert_eq!(on_message(&mut s, ben, &encode(Word::Started(3))), Some(true));
    let shown = view(&s);
    assert!(!shown.mark.is_empty() && !shown.on);
    assert_eq!(shown.asks.len(), 1);
    let app = RefAny::new(s);
    answer(RefAny::new(About { app: app.clone(), what: ben }), false);
    let mut app = app;
    let mut s = app.downcast_mut::<MeetState>().expect("the state");
    let shown = view(&s);
    assert!(shown.asks.is_empty() && shown.inside.is_empty() && !shown.mark.is_empty(), "a no hides nothing: {shown:?}");
    assert_eq!(on_message(&mut s, ben, &encode(Word::Ended(3))), Some(true));
    assert!(view(&s).mark.is_empty());
}

#[test]
fn a_message_about_something_else_is_left_to_the_others() {
    let (mut s, ben) = in_a_call();
    assert_eq!(on_message(&mut s, ben, &[1, 0]), None);
    assert_eq!(on_message(&mut s, ben, &crate::transcript::encode_consent(true)), None);
}

#[test]
fn the_file_beside_the_sound_says_who_was_in_it_and_when() {
    let mut r = crate::record::Recordings::default();
    r.start(5, 1_000, [(7, String::from("Ben")), (9, String::from("Cleo"))]);
    r.heard(7, Word::Yes(5), 3_000);
    let (own, _) = r.stop(9_000).expect("it ran");
    let text: serde_json::Value = serde_json::from_str(&about_text("Ada", &own, Some(9_000), 2)).expect("JSON");
    assert_eq!(text["voices"][0], serde_json::json!({ "name": "Ben", "in": [[2_000, 8_000]] }));
    assert_eq!(text["voices"][1], serde_json::json!({ "name": "Cleo", "in": [] }));
    assert_eq!((text["by"].as_str(), text["lost_ms"].as_u64()), (Some("Ada"), Some(40)));
}
