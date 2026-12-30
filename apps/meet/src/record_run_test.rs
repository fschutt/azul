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
    assert!(!shown.mark.is_empty() && shown.own == OwnState::Off);
    assert_eq!(shown.asks.len(), 1);
    let app = RefAny::new(s);
    answer(RefAny::new(About { app: app.clone(), what: vec![ben] }), Answer::No);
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
    let _words = crate::l10n::in_english();
    let mut r = crate::record::Recordings::default();
    r.start(5, 1_000, [(7, String::from("Ben")), (9, String::from("Cleo"))]);
    r.heard(7, Word::Yes(5), 2_000);
    let (own, _) = r.stop(8_000).expect("it ran");
    let (mut tape, _turns) = Tape::new();
    tape.skip(75);
    let text: serde_json::Value = serde_json::from_str(&as_text(&about("Ada", &own, Some(9_000), Some(&tape)))).expect("JSON");
    assert_eq!(text["voices"][0], serde_json::json!({ "name": "Ben", "in": [[3_000, 8_000]], "missing_ms": 0 }), "ms of the sound");
    assert_eq!(text["voices"][1], serde_json::json!({ "name": "Cleo", "in": [], "missing_ms": 0 }));
    assert_eq!((text["by"].as_str(), text["lost_ms"].as_u64()), (Some("Ada"), Some(1_500)));
    assert_eq!(note(&text), "Not recorded: Cleo. 2 s are silent because this device did not keep up.");
}

/// The strip says it during the call; the finished recording says it too, with how much is missing.
#[test]
fn the_recording_says_who_is_not_in_it_and_for_how_long() {
    let _words = crate::l10n::in_english();
    let mut r = crate::record::Recordings::default();
    let people = [(6, "Emil"), (7, "Ben"), (8, "Dora"), (9, "Cleo")].map(|(key, name)| (key, String::from(name)));
    r.start(5, 1_000, people);
    r.heard(7, Word::Yes(5), 0);
    let (mut tape, _turns) = Tape::new();
    tape.set_voices(&r.voices(), r.left_out());
    let loud = vec![9_000i16; crate::record_tape::TURN];
    // Cleo speaks for 2 s and never agrees, while the microphone here gives something; Dora says nothing at all
    for _ in 0..100 {
        tape.push_mine(crate::record_tape::RATE, &vec![0.25; crate::record_tape::TURN]);
        assert!(tape.turn([(9, crate::record_tape::RATE, loud.as_slice())]));
    }
    // Emil speaks for 2.5 s and agrees after the first
    let emil = |tape: &mut Tape, turns: usize| (0..turns).all(|_| tape.turn([(6, crate::record_tape::RATE, loud.as_slice())]));
    assert!(emil(&mut tape, 50));
    r.heard(6, Word::Yes(5), tape.at_ms());
    tape.set_voices(&r.voices(), r.left_out());
    assert!(emil(&mut tape, 75));
    let (own, _) = r.stop(tape.at_ms()).expect("it ran");
    let text = about("Ada", &own, Some(9_000), Some(&tape));
    let missing: Vec<_> = text["voices"].as_array().expect("everybody").iter().map(|v| v["missing_ms"].as_u64().expect("a number")).collect();
    assert_eq!(missing, [2_000, 0, 0, 2_000], "Emil until his yes and in the second after it");
    assert_eq!(note(&text), "Not recorded: Dora and Cleo (2 s). 2 s of Emil are missing. 3 s of everybody are missing because somebody spoke who was not recorded.");
    assert_eq!(note(&serde_json::json!({ "voices": [{ "name": "Ben", "in": [[0, 9]], "missing_ms": 0 }], "lost_ms": 20 })), "", "everybody is in it");
}

/// The program can be killed long after the last word of anybody.
#[test]
fn the_file_beside_the_sound_grows_without_a_word_of_anybody() {
    let _words = crate::l10n::in_english();
    let (mut s, ben) = in_a_call();
    s.recordings.start(1, 0, [(ben, String::from("Ben"))]);
    s.writing = Some(Writing { file: PathBuf::from("1.wav"), about: Arc::default(), note: Arc::default(), done: Arc::default(), told: (OwnState::Runs, 0) });
    let (mut tape, _turns) = Tape::new();
    let loud = vec![9_000i16; crate::record_tape::TURN];
    for _ in 0..100 {
        assert!(tape.turn([(ben, crate::record_tape::RATE, loud.as_slice())]));
    }
    s.play_audio = false;
    lock(s.playout.get_or_insert_with(|| start_playout(false, None))).tape = Some(tape);
    pump(&mut s);
    let text = lock(&s.writing.as_ref().expect("it is written").about).clone();
    let said = note(&serde_json::from_str(&text).expect("JSON"));
    assert!(said.starts_with("Not recorded: Ben (2 s)."), "{said}");
}

/// Ben agreed, spoke, lost the connection and is back.
#[test]
fn somebody_who_comes_back_hears_that_something_of_them_is_in_the_file() {
    let _words = crate::l10n::in_english();
    let (mut s, ben) = in_a_call();
    s.recordings.start(1, 0, [(ben, String::from("Ben"))]);
    // the connection takes nothing now, so what is said to it can be read here
    s.unsaid.keep(CONN, Word::Seen(9));
    connected(&mut s, CONN, ben);
    assert_eq!(s.unsaid.0[1..], [(CONN, Word::Started(1))], "nothing of him yet");
    s.recordings.heard(ben, Word::Yes(1), 0);
    s.recordings.left(ben, 5_000);
    connected(&mut s, CONN, ben);
    assert_eq!(s.unsaid.0[1..], [(CONN, Word::Started(1)), (CONN, Word::Out(1, Stays::WhatWasSaid))]);
}

#[test]
fn a_room_lists_its_recordings_the_newest_first_and_nothing_else_of_the_folder() {
    let room = azul_storage::testing::TempDir::new("meet-shelf");
    let dir = room.path().to_path_buf();
    for name in ["1.wav", "10.wav", "9.wav", "10.json", "notes.wav", "2.wav.part"] {
        std::fs::write(dir.join(name), if name.ends_with("json") { "{\"started_unix_ms\": 1790000000000}" } else { "" }).expect("a file");
    }
    let _words = crate::l10n::in_english();
    let kept = kept_in(&dir);
    std::fs::remove_dir_all(&dir).expect("gone");
    let names: Vec<_> = kept.iter().map(|k| k.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["10.wav", "9.wav", "1.wav"]);
    assert!(kept[0].title.starts_with("2026-") && kept[1].title == "9", "{kept:?}");
    assert_eq!(kept[1].note, "It is not known who can be heard.", "it has no file beside it");
    assert!(kept_in(&dir).is_empty(), "no folder, no recordings");
}

#[test]
fn a_word_that_waits_is_the_last_one_of_its_subject() {
    let mut unsaid = Unsaid::default();
    for word in [Word::Started(1), Word::Yes(4), Word::Ended(1), Word::No(4)] {
        unsaid.keep(CONN, word);
    }
    unsaid.keep(2, Word::Started(1));
    assert_eq!(unsaid.0, [(CONN, Word::Ended(1)), (CONN, Word::No(4)), (2, Word::Started(1))]);
}

#[test]
fn a_yes_that_was_taken_back_is_shown_until_who_records_says_that_the_voice_is_out() {
    let _words = crate::l10n::in_english();
    let (mut s, ben) = in_a_call();
    on_message(&mut s, ben, &encode(Word::Started(3)));
    assert_eq!(s.recordings.answer(ben, Answer::Yes), Some(Word::Yes(3)));
    assert_eq!(view(&s).inside_of, [ben]);
    assert_eq!(s.recordings.answer(ben, Answer::No), Some(Word::No(3)));
    let shown = view(&s);
    assert!(shown.inside.is_empty() && !shown.leaving.is_empty(), "{shown:?}");
    assert_eq!(on_message(&mut s, ben, &encode(Word::Out(3, crate::record::Stays::Nothing))), Some(true));
    assert!(view(&s).leaving.is_empty());
}

#[test]
fn a_recording_is_off_runs_and_says_when_nothing_is_heard() {
    let (mut s, _) = in_a_call();
    assert_eq!(own_state(&s), OwnState::Off);
    s.recordings.start(1, 0, []);
    assert_eq!(own_state(&s), OwnState::Runs);
    let (mut tape, _turns) = Tape::new();
    tape.skip(SILENT_FOR_MS / 20);
    s.play_audio = false;
    let playout = s.playout.get_or_insert_with(|| start_playout(false, None));
    lock(playout).tape = Some(tape);
    assert_eq!(own_state(&s), OwnState::NothingHeard);
    assert!(own_state(&s).is_on() && own_state(&s).key().is_some());
}

/// The program was killed in the middle of a call: Ben was in the recording, Cleo never agreed.
#[test]
fn a_recording_of_a_killed_program_gets_its_end_when_the_page_lists_it() {
    let _words = crate::l10n::in_english();
    let room = azul_storage::testing::TempDir::new("meet-cut");
    let dir = room.path().to_path_buf();
    let sound = dir.join("1.wav");
    let mut r = crate::record::Recordings::default();
    r.start(5, 1_000, [(7, String::from("Ben")), (9, String::from("Cleo"))]);
    r.heard(7, Word::Yes(5), 0);
    let (mut tape, turns) = Tape::new();
    for _ in 0..100 {
        assert!(tape.turn([]));
    }
    std::fs::write(sound.with_extension("json"), as_text(&about("Ada", r.own().expect("it runs"), None, Some(&tape)))).expect("a file");
    drop(tape);
    drop(write(&sound, &turns, &mut || {}).expect("written"));
    let sound_only = std::fs::read(&sound).expect("the sound");
    let beside = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(sound.with_extension("json")).expect("a file")).expect("JSON");

    let now = std::fs::metadata(&sound).and_then(|file| file.modified()).expect("a time");
    end_cut_ones(&dir, None, now + Span::from_secs(1));
    assert!(beside()["ended_unix_ms"].is_null(), "another window can still be writing it");
    end_cut_ones(&dir, Some(&sound), now + Span::from_secs(60));
    assert!(beside()["ended_unix_ms"].is_null(), "this window is writing it");

    end_cut_ones(&dir, None, now + Span::from_secs(60));
    let (about, noted) = (beside(), std::fs::read(&sound).expect("the sound"));
    end_cut_ones(&dir, None, now + Span::from_secs(600));
    let again = std::fs::read(&sound).expect("the sound");
    assert_eq!(about["ended_unix_ms"], 3_000, "two seconds after it began");
    assert_eq!(about["voices"][0]["in"], serde_json::json!([[1_000, 2_000]]));
    assert!(noted.len() > sound_only.len() && String::from_utf8_lossy(&noted).contains("Not recorded: Cleo."));
    assert_eq!(again, noted, "once");
}

/// The disk is full after two seconds, and three more waited for it: Ben is in the sound for one second, and not for four.
#[test]
fn a_recording_that_ended_by_itself_names_no_time_after_its_sound() {
    let _words = crate::l10n::in_english();
    let room = azul_storage::testing::TempDir::new("meet-full");
    let sound = room.path().join("1.wav");
    let (mut on_the_disk, turns) = Tape::new();
    assert!((0..100).all(|_| on_the_disk.turn([])));
    drop(on_the_disk);
    drop(write(&sound, &turns, &mut || {}).expect("written"));

    let (mut s, ben) = in_a_call();
    s.recordings.start(1, 1_000, [(ben, String::from("Ben"))]);
    s.recordings.heard(ben, Word::Yes(1), 0);
    let (mut tape, _waiting) = Tape::new();
    assert!((0..250).all(|_| tape.turn([])));
    s.play_audio = false;
    lock(s.playout.get_or_insert_with(|| start_playout(false, None))).tape = Some(tape);
    let done = Arc::new(Mutex::new(Some(End::DiskFull)));
    s.writing = Some(Writing { file: sound.clone(), about: Arc::default(), note: Arc::default(), done, told: (OwnState::Runs, 0) });
    assert!(pump(&mut s));
    let beside = std::fs::read_to_string(sound.with_extension("json")).expect("the file beside it");
    let about: serde_json::Value = serde_json::from_str(&beside).expect("JSON");
    assert_eq!(about["voices"][0]["in"], serde_json::json!([[1_000, 2_000]]), "ms of the sound");
}

/// The disk is slow: the last seconds and the note were missing when somebody closed the window twice.
#[test]
fn a_second_wish_to_close_waits_for_the_recording_but_not_for_the_service() {
    use closing::{ask, Closing, OnClose};
    let writing = || Some(Writing { file: PathBuf::from("1.wav"), about: Arc::default(), note: Arc::default(), done: Arc::default(), told: (OwnState::Finishing, 0) });
    let (mut s, _) = in_a_call();
    s.writing = writing();
    assert!(matches!(ask(&mut s, 1_000, 0), OnClose::Leave(_)));
    assert!(matches!(ask(&mut s, 1_100, 0), OnClose::FinishRecording));
    assert_eq!(s.closing, Closing::Told { from_ms: 1_100, until_ms: 3_000 }, "the time does not begin again");
    s.writing = None;
    assert!(matches!(ask(&mut s, 1_200, 0), OnClose::Go), "it is saved");

    let (mut s, _) = in_a_call();
    s.writing = writing();
    assert!(matches!(ask(&mut s, 1_000, 0), OnClose::Leave(_)));
    assert!(matches!(ask(&mut s, 3_000, 0), OnClose::Go), "a disk that hangs keeps nobody");
}

#[test]
fn the_page_of_a_room_never_lists_the_recordings_of_another() {
    let kept = vec![Kept { path: PathBuf::from("1.wav"), title: String::from("1"), note: String::new(), to_delete: false }];
    let shelf = Shelf { room: Some(String::from("a")), kept: kept.clone(), to_delete: None };
    assert_eq!(shelf.of("a"), kept);
    assert!(shelf.of("b").is_empty() && shelf.of_direct_calls().is_empty());
}

/// Ben starts to record while the pointer is on the yes for Ada.
#[test]
fn the_oldest_question_comes_first_and_a_yes_counts_only_for_one_that_stood_a_moment() {
    let _words = crate::l10n::in_english();
    let (mut s, ben) = in_a_call();
    s.remotes.push(Remote::new(2, String::from("node-ada")));
    let ada = s.remotes[1].key;
    on_message(&mut s, ada, &encode(Word::Started(3)));
    // (the message has looked at the app's own clock already)
    s.question = Question::default();
    s.question.look(first_question(&s), 1_000);
    on_message(&mut s, ben, &encode(Word::Started(8)));
    s.question.look(first_question(&s), 1_100);
    assert_eq!(view(&s).asks.iter().map(|(key, _)| *key).collect::<Vec<_>>(), [ada, ben]);
    assert!(!s.question.is_meant((ada, 3), 1_499) && s.question.is_meant((ada, 3), 1_500) && !s.question.is_meant((ben, 8), 9_000));
    assert!(!s.question.is_meant((ada, 4), 9_000), "another recording of the same person");
    s.recordings.answer(ada, Answer::Yes);
    s.question.look(first_question(&s), 2_000);
    assert!(!s.question.is_meant((ben, 8), 2_100), "the second click of a double click");
    assert!(s.question.is_meant((ben, 8), 2_500));
    assert_eq!(recorders(&s).len(), 2);
}

#[test]
fn a_recording_is_deleted_with_the_file_beside_it_and_nothing_else_is() {
    let room = azul_storage::testing::TempDir::new("meet-delete");
    let dir = room.path().to_path_buf();
    for name in ["1.wav", "1.json", "2.wav", "2.json", "3.wav"] {
        std::fs::write(dir.join(name), "").expect("a file");
    }
    delete(&dir.join("1.wav")).expect("deleted");
    delete(&dir.join("3.wav")).expect("one without its other half");
    let mut left: Vec<_> = std::fs::read_dir(&dir).expect("the folder").map(|entry| entry.expect("an entry").file_name()).collect();
    left.sort();
    assert_eq!(left, ["2.json", "2.wav"]);
}

#[test]
fn only_the_recording_that_was_picked_asks() {
    let kept = |name: &str| Kept { path: PathBuf::from(name), title: String::from(name), note: String::new(), to_delete: false };
    let shelf = Shelf { room: Some(String::from("a")), kept: vec![kept("2.wav"), kept("1.wav")], to_delete: Some(PathBuf::from("1.wav")) };
    assert_eq!(shelf.of("a").iter().map(|k| k.to_delete).collect::<Vec<_>>(), [false, true]);
}
