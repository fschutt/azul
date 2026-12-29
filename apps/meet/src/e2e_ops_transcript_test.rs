//! The scenario ops of the transcript: the state a demo call shows without a stream, the question of the room, and the notes of a
//! sample room from a made-up transcript.

use super::*;

fn call() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start(String::new(), rooms::Relay::Default, "a test"));
    s.identity = Some(crypto::Identity::from_seed([7u8; 32]));
    load_sample(&mut s);
    assert!(demo_call(&mut s, &SAMPLE[0]));
    s
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_string()).collect()
}

#[test]
fn the_ops_are_listed_with_the_apps_prefix() {
    for op in [OP_TRANSCRIPT, OP_WRITE_NOTES] {
        assert!(OPS.iter().any(|(name, _)| *name == op), "{op}");
    }
}

#[test]
fn a_demo_call_shows_the_button_and_asks_the_question_once_for_its_room() {
    let _words = crate::l10n::in_english();
    let mut s = call();
    let v = transcribe::view(&s);
    assert!(v.shown && v.ask && !v.on);
    assert_eq!(v.banner, "");
    transcribe::answer(&mut s, false);
    let v = transcribe::view(&s);
    assert!(!v.ask, "a room is asked once");
    assert_eq!(s.transcribe_answers.get("release-night"), Some(false));
    assert!(!s.transcription.consent().me(), "not now is no");
    // The answer is kept with the settings: the next start knows it.
    assert_eq!(kit_prefs(&s.kit).transcribe_asked, vec!["-release-night".to_string()]);
}

#[test]
fn allowing_lets_the_others_transcribe_this_voice_and_the_banner_says_so() {
    let _words = crate::l10n::in_english();
    let mut s = call();
    transcribe::answer(&mut s, true);
    assert!(s.transcription.consent().me());
    assert_eq!(transcribe::view(&s).banner, "Transcription allowed: you.");
    assert_eq!(kit_prefs(&s.kit).transcribe_asked, vec!["+release-night".to_string()]);
    // The answer is for the room: another room asks again.
    assert_eq!(s.transcribe_answers.get("support"), None);
}

#[test]
fn the_setting_lets_the_others_in_every_room_and_no_question_is_asked() {
    let _words = crate::l10n::in_english();
    let mut s = call();
    transcribe::set_setting(&mut s, true);
    assert!(s.transcription.consent().me());
    assert!(!transcribe::view(&s).ask);
    assert!(kit_prefs(&s.kit).transcribe_me);
    transcribe::set_setting(&mut s, false);
    assert!(!s.transcription.consent().me());
    assert!(transcribe::view(&s).ask, "the room was not answered");
}

#[test]
fn the_transcript_op_names_who_agreed_and_the_banner_lists_them_with_this_device_first() {
    let _words = crate::l10n::in_english();
    let mut s = call();
    let found = show_transcript(&mut s, &names(&["anna", "Bernd", "Nobody"]), true, true, false);
    assert_eq!(found, vec!["Anna".to_string(), "Bernd".to_string()], "the people of the call, by name");
    let v = transcribe::view(&s);
    assert!(v.on && v.shown);
    let list = azul_appkit::l10n::and_list(names(&["you", "Anna", "Bernd"]));
    assert_eq!(v.banner, format!("This device is transcribing the call. Being transcribed: {list}."));
    // Anna takes it back.
    let found = show_transcript(&mut s, &names(&["Bernd"]), true, true, false);
    assert_eq!(found, vec!["Bernd".to_string()]);
    assert_eq!(transcribe::view(&s).banner, "This device is transcribing the call. Being transcribed: you and Bernd.");
}

#[test]
fn a_call_where_no_recognizer_takes_the_sound_says_so_and_writes_nothing() {
    let _words = crate::l10n::in_english();
    let mut s = call();
    show_transcript(&mut s, &names(&["Anna"]), false, true, true);
    let v = transcribe::view(&s);
    assert_eq!(v.problem, "This device has no speech recognition");
    assert!(!v.on, "the button is off again");
    show_transcript(&mut s, &names(&[]), false, false, false);
    assert_eq!(transcribe::view(&s), transcribe::View { shown: true, ask: true, ..transcribe::View::default() });
}

#[test]
fn a_reset_forgets_the_answers_the_consent_and_the_notes() {
    let mut s = call();
    transcribe::answer(&mut s, true);
    s.notes.begin("release-night");
    reset(&mut s);
    assert!(s.transcribe_answers.get("release-night").is_none());
    assert!(!s.transcribe_me && !s.transcription.consent().any());
    assert!(!s.notes.busy());
}

#[test]
fn the_sample_transcript_gives_notes_with_a_decision_an_action_and_a_question() {
    let _words = crate::l10n::in_english();
    let s = call();
    let chat = store::chat_lines(s.chats.get("release-night").expect("the sample room").messages());
    let out = write_notes::write_notes("Release night", SAMPLE_TRANSCRIPT, Some(&chat), None, &|| false).expect("notes");
    assert!(!out.empty);
    assert!(out.markdown.contains("We decided to publish the release on Thursday"), "{}", out.markdown);
    assert!(out.markdown.contains("I will check the sizes"), "{}", out.markdown);
    assert!(out.markdown.contains("Are the release notes already in the shared folder?"), "{}", out.markdown);
    assert!(write_notes::excerpt(&out.markdown).len() >= 5);
}

#[test]
fn notes_of_a_room_that_is_not_there_are_not_started() {
    let mut s = MeetState::new("Ada", make_kit());
    // No data tree and no inputs: the run says so and no thread is needed.
    s.notes.end("release-night", Text::default(), Vec::new());
    assert!(!s.notes.busy());
    assert!(!s.chats.contains_key("release-night"));
}

#[test]
fn the_sample_talk_in_german_gives_notes_in_german() {
    let _words = crate::l10n::speak_in(azul_appkit::args::LanguagePref::German, "de-DE");
    let out = write_notes::write_notes("4k7-29q", &sample_transcript("de-DE"), None, None, &|| false).expect("notes");
    for part in ["Anna: Wir haben beschlossen", "Bernd: Ich schicke den Bericht", "Dario: Ich k\u{fc}mmere mich", "Anna: Es ist noch unklar"] {
        assert!(out.markdown.contains(part), "{part}: {}", out.markdown);
    }
    for room in &SAMPLE {
        for (_, line) in room.lines {
            assert!(crate::sample_de::GERMAN.iter().any(|(english, _)| english == line), "{line} has its German");
        }
    }
}
