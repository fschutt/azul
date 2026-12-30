//! The transcript of a call without a speech engine: whose sound may go to a recognizer, which packets are new, what a line says, what
//! the banner shows, what the person answered, what a peer that does not know the messages does with them. What needs a recognizer is
//! tested where there is one (the feeds of the speech crate); here a device without one must say so and go on.

use std::time::{Duration, Instant};

use super::*;
use crate::transcript::{decode_consent, encode_consent, KIND_TRANSCRIPTION_OFF as OFF, KIND_TRANSCRIPTION_ON as ON};

fn packet(sequence: u32, n: usize) -> audio::Packet {
    audio::Packet { sequence, samples: vec![1000; n] }
}

fn said(source: &str, text: &str, started_unix_ms: u64, first_ms: u32, last_ms: u32) -> Said {
    Said { source: source.to_string(), text: text.to_string(), language: "en".to_string(), started_unix_ms, first_ms, last_ms }
}

fn lines_of(text: &str) -> Vec<serde_json::Value> {
    text.lines().map(|line| serde_json::from_str(line).expect("a JSON line")).collect()
}

#[test]
fn nothing_of_a_voice_reaches_a_feed_unless_this_device_writes_a_stream_runs_and_the_person_agreed() {
    let mut t = Transcription::new();
    assert!(!t.takes(Voice::Remote(7)));
    assert!(!t.takes(Voice::Me));
    // The voice agreed, but this device does not write.
    assert!(t.peer_consent(7, ON));
    assert!(t.consent().allows(Some("7")));
    assert!(!t.takes(Voice::Remote(7)), "no stream, no sound");
    t.push(Voice::Remote(7), "Ana", 16_000, vec![0.1; 160]);
    assert!(t.lanes.is_empty(), "a voice that is not taken has no feed");
    // This device writes, but a voice that did not agree is not taken.
    t.wants = true;
    assert!(!t.takes(Voice::Remote(8)));
    assert!(!t.takes(Voice::Me), "the person's own voice agreed to nothing");
}

#[test]
fn a_consent_message_changes_what_the_call_shows_once_and_off_ends_it() {
    let mut t = Transcription::new();
    assert!(t.peer_consent(7, ON), "the first yes changes the banner");
    assert!(!t.peer_consent(7, ON), "the same yes again changes nothing");
    assert!(t.peer_consent(7, OFF));
    assert!(!t.consent().allows(Some("7")));
    assert!(!t.peer_consent(7, OFF));
    assert!(!t.peer_consent(7, 99), "a message of another kind is no consent");
}

#[test]
fn a_call_with_more_voices_than_the_limit_leaves_the_rest_out_without_a_panic() {
    let mut t = Transcription::new();
    for key in 0..crate::transcript::MAX_VOICES as u64 {
        assert!(t.peer_consent(key, ON));
    }
    assert!(!t.peer_consent(10_000, ON), "the voice beyond the limit is not taken");
    assert!(!t.consent().allows(Some("10000")));
}

#[test]
fn a_voice_that_leaves_is_forgotten_with_its_consent_and_its_packet_numbers() {
    let mut t = Transcription::new();
    t.peer_consent(7, ON);
    t.peer_consent(8, ON);
    assert_eq!(t.fresh(7, &[packet(5, 4)]).len(), 4);
    t.forget_voice(Some(7));
    assert!(!t.consent().allows(Some("7")));
    assert!(t.consent().allows(Some("8")), "the others stay");
    assert_eq!(t.fresh(7, &[packet(1, 4)]).len(), 4, "a voice that comes back numbers its packets from the start");
    t.forget_voice(None);
    assert!(!t.consent().allows(Some("8")));
}

#[test]
fn a_frame_repeats_the_two_packets_before_it_and_each_packet_is_taken_once() {
    let mut t = Transcription::new();
    assert_eq!(t.fresh(1, &[packet(10, 2), packet(11, 2), packet(12, 2)]).len(), 6);
    // The next frame: two it repeats, one that is new.
    assert_eq!(t.fresh(1, &[packet(11, 2), packet(12, 2), packet(13, 2)]).len(), 2);
    // A late packet that was passed is not taken.
    assert_eq!(t.fresh(1, &[packet(9, 2)]).len(), 0);
    // Another voice numbers its own.
    assert_eq!(t.fresh(2, &[packet(9, 2)]).len(), 2);
}

#[test]
fn the_numbers_wrap_around_and_a_new_numbering_starts_over_when_asked() {
    let mut t = Transcription::new();
    assert_eq!(t.fresh(1, &[packet(u32::MAX - 1, 2), packet(u32::MAX, 2), packet(0, 2), packet(1, 2)]).len(), 8);
    assert_eq!(t.fresh(1, &[packet(u32::MAX, 2)]).len(), 0, "a number from before the wrap is a repeat");
    t.restart_numbers(1);
    assert_eq!(t.fresh(1, &[packet(5, 2)]).len(), 2, "the codec was switched: its numbers start again");
}

#[test]
fn an_utterance_becomes_a_line_with_its_times_after_the_start_of_the_recording() {
    let mut t = Transcription::new();
    t.zero_unix_ms = 1_000_000;
    assert!(t.take_said(&said("Ana", "hello there", 1_002_000, 100, 800)));
    let text = t.take_unsaved().expect("a line to write");
    let lines = lines_of(&text);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["speaker"], "Ana");
    assert_eq!(lines[0]["text"], "hello there");
    assert_eq!(lines[0]["lang"], "en");
    assert_eq!(lines[0]["t0_us"], 2_100_000, "two seconds after the start and 100 ms into the audio");
    assert_eq!(lines[0]["t1_us"], 2_800_000);
    assert!(t.take_unsaved().is_none(), "the file is written once per change");
    assert_eq!(t.lines(), 1);
}

#[test]
fn an_utterance_without_words_lasts_a_second_and_one_before_the_start_begins_at_zero() {
    let mut t = Transcription::new();
    t.zero_unix_ms = 5_000;
    assert!(t.take_said(&said("Ana", "yes", 1_000, 0, 0)));
    let lines = lines_of(&t.take_unsaved().unwrap());
    assert_eq!(lines[0]["t0_us"], 0);
    assert_eq!(lines[0]["t1_us"], 1_000_000);
}

#[test]
fn what_an_earlier_visit_wrote_stays_and_the_new_lines_follow_it_in_time() {
    let mut t = Transcription::new();
    let earlier = "{\"t0_us\":1000000,\"t1_us\":4000000,\"speaker\":\"Ana\",\"text\":\"first visit\"}\n";
    t.resume("room-1", earlier);
    assert_eq!(t.meeting(), "room-1");
    assert_eq!(t.lines(), 1);
    t.zero_unix_ms = 100;
    assert!(t.take_said(&said("Ben", "second visit", 100, 0, 500)));
    let text = t.take_unsaved().unwrap();
    let lines = lines_of(&text);
    assert_eq!(lines.len(), 2, "{text}");
    assert_eq!(lines[0]["text"], "first visit");
    assert_eq!(lines[1]["t0_us"], 4_000_000, "after the end of the first visit's last line");
}

#[test]
fn an_earlier_transcript_of_another_meeting_or_over_lines_in_hand_is_not_taken() {
    let mut t = Transcription::new();
    t.zero_unix_ms = 1;
    t.take_said(&said("Ana", "hello there", 1, 0, 100));
    t.resume("room-1", "{\"t0_us\":0,\"t1_us\":1,\"speaker\":\"X\",\"text\":\"old\"}\n");
    assert_eq!(t.lines(), 1, "the lines of this visit are in hand: the file is not read over them");
    let mut other = Transcription::new();
    other.meeting = "room-2".to_string();
    other.resume("room-1", "{\"t0_us\":0,\"t1_us\":1,\"speaker\":\"X\",\"text\":\"old\"}\n");
    assert_eq!(other.lines(), 0);
    let mut empty = Transcription::new();
    empty.resume("room-1", "  \n");
    assert_eq!(empty.lines(), 0);
}

/// The file is written whole: whoever called back at once had the transcript of the call before overwritten by the first new line.
#[test]
fn whoever_is_back_before_the_text_is_let_go_keeps_it() {
    let mut t = Transcription::new();
    t.meeting = "room-1".to_string();
    t.zero_unix_ms = 1;
    t.take_said(&said("Ana", "first call", 1, 0, 100));
    t.leave();
    // the file did not have the last line yet when it was read
    t.resume("room-1", "");
    t.take_unsaved();
    t.pump();
    t.take_said(&said("Ana", "second call", 5_000, 0, 100));
    let text = t.take_unsaved().expect("a line was added");
    assert_eq!(lines_of(&text).iter().map(|line| line["text"].clone()).collect::<Vec<_>>(), ["first call", "second call"]);
}

/// The same loss, when the text of another call was still in hand while this one's file was read.
#[test]
fn the_text_of_a_call_before_does_not_cost_this_one_its_earlier_transcript() {
    const EARLIER: &str = "{\"t0_us\":0,\"t1_us\":9000000,\"speaker\":\"Ben\",\"text\":\"last week\"}\n";
    let left_room_1 = || {
        let mut t = Transcription::new();
        t.meeting = "room-1".to_string();
        t.zero_unix_ms = 1;
        t.take_said(&said("Ana", "hello there", 1, 0, 100));
        t.leave();
        t.resume("room-2", EARLIER);
        assert_eq!((t.meeting(), t.lines()), ("room-1", 1), "the first text is not written yet");
        t.take_unsaved();
        t
    };
    let mut waited = left_room_1();
    waited.pump();
    let mut at_once = left_room_1();
    at_once.start("room-2", 50);
    at_once.stop();
    for t in [&mut waited, &mut at_once] {
        assert_eq!((t.meeting(), t.lines()), ("room-2", 1));
        t.take_said(&said("Ana", "today", 50, 0, 100));
        let text = t.take_unsaved().expect("a line was added");
        assert!(text.starts_with(EARLIER) && text.contains("today") && !text.contains("hello there"), "{text}");
    }
}

#[test]
fn a_full_file_stops_the_lines_and_says_so_once() {
    let mut t = Transcription::new();
    t.zero_unix_ms = 1;
    // Long utterances fill the character limit of the file long before its line limit.
    let long = "word ".repeat(380);
    let mut i = 0u64;
    while !t.is_full() && i < 10_000 {
        t.take_said(&said("Ana", &long, 1 + i, 0, 100));
        i += 1;
    }
    assert!(t.is_full(), "the file has a limit ({} lines were taken)", t.lines());
    let kept = t.lines();
    assert!(!t.take_said(&said("Ana", "one more", 1, 0, 100)), "nothing is added to a full file");
    assert_eq!(t.lines(), kept);
}

#[test]
fn the_person_s_own_consent_follows_the_setting_and_the_peers_hear_each_change_once() {
    let mut t = Transcription::new();
    assert_eq!(t.sync_me(false), None, "nothing to tell: no is what a peer assumes");
    assert_eq!(t.sync_me(true), Some(true));
    assert!(t.consent().me());
    assert_eq!(t.sync_me(true), None);
    assert_eq!(t.sync_me(false), Some(false));
    assert!(!t.consent().me());
    assert_eq!(t.sync_me(false), None);
}

#[test]
fn leaving_the_call_ends_what_the_people_agreed_to() {
    let mut t = Transcription::new();
    t.sync_me(true);
    t.peer_consent(7, ON);
    t.leave();
    assert!(!t.consent().me() && !t.consent().any());
    assert!(!t.wants());
    // The peers are told again in the next call.
    assert_eq!(t.sync_me(true), Some(true));
}

#[test]
fn the_text_of_a_call_is_let_go_once_the_call_is_over_and_its_lines_are_written() {
    let mut t = Transcription::new();
    t.meeting = "room-1".to_string();
    t.zero_unix_ms = 1;
    t.take_said(&said("Ana", "hello there", 1, 0, 100));
    t.leave();
    t.pump();
    assert_eq!(t.meeting(), "room-1", "a line waits to be written: the text stays");
    t.take_unsaved();
    t.pump();
    assert_eq!(t.meeting(), "");
    assert_eq!(t.lines(), 0);
}

#[test]
fn a_meeting_that_starts_over_a_text_of_another_meeting_starts_a_file_of_its_own() {
    let mut t = Transcription::new();
    t.meeting = "room-1".to_string();
    t.zero_unix_ms = 1;
    t.take_said(&said("Ana", "hello there", 1, 0, 100));
    t.take_unsaved();
    t.start("room-2", 50);
    assert_eq!(t.meeting(), "room-2");
    assert_eq!(t.lines(), 0, "nothing of the first meeting goes into the second one's file");
    t.stop();
}

#[test]
fn a_device_without_a_recognizer_for_a_call_s_sound_says_so_and_the_call_goes_on() {
    let _words = crate::l10n::in_english();
    let mut t = Transcription::new();
    t.start("room-1", 1_700_000_000_000);
    assert!(t.wants());
    assert_eq!(*t.phase(), Phase::Starting);
    let began = Instant::now();
    while !matches!(t.phase(), Phase::Unavailable(_) | Phase::Listening) && began.elapsed() < Duration::from_secs(30) {
        t.pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    match t.phase() {
        // The public build ships without the built-in recognizer.
        Phase::Unavailable(_) => {
            assert!(!t.wants(), "nothing is written: the button is off again");
            let tr = banner(&[], t.wants());
            assert_eq!(tr, "");
        }
        // A device that has one listens.
        Phase::Listening => assert!(t.wants()),
        other => panic!("the recognizer did not answer: {other:?}"),
    }
    t.stop();
    t.leave();
}

#[test]
fn the_banner_says_what_is_on_and_whose_voices_in_the_words_of_the_language() {
    let _words = crate::l10n::in_english();
    assert_eq!(banner(&[], false), "");
    assert_eq!(banner(&[], true), "This device is transcribing the call. Nobody has allowed it for their voice yet.");
    let names = vec!["you".to_string(), "Ana".to_string()];
    assert_eq!(banner(&names, false), "Transcription allowed: you and Ana.");
    assert_eq!(banner(&names, true), "This device is transcribing the call. Being transcribed: you and Ana.");
    let _language = azul_appkit::l10n::set_locale("de-DE");
    let names = vec!["du".to_string(), "Ana".to_string()];
    assert_eq!(banner(&names, false), "Mitschrift erlaubt: du und Ana.");
    assert_eq!(banner(&[], true), "Dieses Gerät schreibt das Gespräch mit. Noch niemand hat das für die eigene Stimme erlaubt.");
    let _language = azul_appkit::l10n::set_locale("en-US");
}

#[test]
fn the_answers_of_the_rooms_are_kept_newest_last_and_the_oldest_are_asked_again() {
    let mut a = Answers::default();
    assert_eq!(a.get("room-1"), None);
    a.set("room-1", true);
    a.set("room-2", false);
    assert_eq!((a.get("room-1"), a.get("room-2")), (Some(true), Some(false)));
    a.set("room-1", false);
    assert_eq!(a.get("room-1"), Some(false), "the newer answer replaces the older");
    assert_eq!(a.to_saved(), vec!["-room-2".to_string(), "-room-1".to_string()]);
    assert_eq!(Answers::from_saved(&a.to_saved()), a);
    for i in 0..store::MAX_ASKED + 10 {
        a.set(&format!("r{i}"), true);
    }
    assert_eq!(a.to_saved().len(), store::MAX_ASKED);
    assert_eq!(a.get("room-2"), None, "the oldest fell off");
    assert_eq!(a.get(&format!("r{}", store::MAX_ASKED + 9)), Some(true));
}

#[test]
fn saved_answers_that_are_not_answers_are_left_out() {
    let saved = ["+room-1", "-room-2", "room-3", "+", "", "*room-4", "-"].map(str::to_string);
    let a = Answers::from_saved(&saved);
    assert_eq!(a.to_saved(), vec!["+room-1".to_string(), "-room-2".to_string()]);
    assert_eq!(store::asked_rooms("+a, -b,,c,+,-d"), vec!["+a", "-b", "-d"]);
}

#[test]
fn the_message_is_one_byte_and_a_peer_that_does_not_know_it_takes_it_for_no_message_of_its_own() {
    assert_eq!(encode_consent(true), vec![10]);
    assert_eq!(encode_consent(false), vec![11]);
    assert_eq!(decode_consent(&[10]), Some(ON));
    assert_eq!(decode_consent(&[11, 1, 2, 3]), Some(OFF), "a later version may add bytes");
    assert_eq!(decode_consent(&[]), None);
    assert_eq!(decode_consent(&[1]), None);
    assert_eq!(decode_consent(&[12]), None);
    // What an AzMeet that has no such message does with the two bytes: none of its decoders is theirs, so the message falls to the
    // call state, which reads none, and the connection stays.
    for kind in [encode_consent(true), encode_consent(false)] {
        assert!(audio::decode_control(&kind).is_none());
        assert!(video_wire::decode_message(&kind).is_none());
        assert!(routes::decode_sync(&kind).is_none());
        assert!(routes::decode_relay(&kind).is_none());
        assert!(chatroom::ChatRecord::decode(&kind).is_none());
        assert!(chatroom::ChatHave::decode(&kind).is_none());
        assert_eq!(direct::decode(&kind), direct::Decoded::NotDirect);
    }
}

#[test]
fn a_call_state_reader_drops_a_consent_message_and_keeps_the_peer() {
    let mut s = MeetState::new("Ada", make_kit());
    s.remotes.push(Remote::new(3, "node-a".to_string()));
    assert!(!apply_peer_state(&mut s, 3, &encode_consent(true)));
    assert_eq!(s.remotes.len(), 1, "the connection stays");
    assert!(s.remotes[0].state.is_none(), "nothing was read as a call state");
}

#[test]
fn outside_a_call_nothing_is_shown_and_nobody_is_asked() {
    let _words = crate::l10n::in_english();
    let s = MeetState::new("Ada", make_kit());
    let v = view(&s);
    assert_eq!(v, View::default());
    assert!(!asks(&s));
    assert!(!lets_others(&s));
}

#[test]
fn the_setting_is_off_until_it_is_turned_on_and_the_answers_are_kept_in_the_settings_file() {
    use azul_appkit::settings::AppSettings;
    let fresh = store::Prefs::read(&AppSettings::default());
    assert!(!fresh.transcribe_me, "nobody's voice is transcribed until the person says so");
    assert!(fresh.transcribe_asked.is_empty());
    let prefs = store::Prefs {
        transcribe_me: true,
        transcribe_asked: vec!["+room-1".to_string(), "-room-2".to_string()],
        ..store::Prefs::default()
    };
    let mut settings = AppSettings::default();
    prefs.write(&mut settings);
    assert_eq!(settings.get(store::TRANSCRIBE_ME), Some("true"));
    assert_eq!(settings.get(store::TRANSCRIBE_ASKED), Some("+room-1,-room-2"));
    let (back, problem) = AppSettings::parse(&settings.to_json());
    assert_eq!(problem, None);
    assert_eq!(store::Prefs::read(&back), prefs, "through the file and back");
    store::Prefs::default().write(&mut settings);
    assert_eq!(settings.get(store::TRANSCRIBE_ASKED), None, "no answers, no line");
    assert_eq!(settings.get(store::TRANSCRIBE_ME), Some("false"));
}

#[test]
fn only_the_newest_answers_are_written_to_the_settings_file() {
    use azul_appkit::settings::AppSettings;
    let many: Vec<String> = (0..store::MAX_ASKED + 5).map(|i| format!("+r{i}")).collect();
    let prefs = store::Prefs { transcribe_asked: many, ..store::Prefs::default() };
    let mut settings = AppSettings::default();
    prefs.write(&mut settings);
    let back = store::Prefs::read(&settings);
    assert_eq!(back.transcribe_asked.len(), store::MAX_ASKED);
    assert_eq!(back.transcribe_asked.last().map(String::as_str), Some(format!("+r{}", store::MAX_ASKED + 4).as_str()));
    assert_eq!(back.transcribe_asked.first().map(String::as_str), Some("+r5"));
}

/// The question stood over the whole direct call, and no button answered it: such a call has no room that the answer could belong to.
#[test]
fn a_direct_call_takes_the_answer_for_itself_and_the_next_one_asks_again() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(RoomSession::new(String::new(), rooms::Relay::Default));
    let begins = |s: &mut MeetState| {
        s.room.as_mut().expect("a room").enter_direct();
        s.direct.in_call = true;
        s.remotes.push(Remote::new(2, String::from("node-ben")));
        assert!(asks(s) && !lets_others(s));
    };
    begins(&mut s);
    answer(&mut s, true);
    assert!(!asks(&s) && lets_others(&s) && s.transcription.consent().me());
    let _ = leave_meeting(&mut s);
    begins(&mut s);
    answer(&mut s, false);
    assert!(!asks(&s) && !lets_others(&s) && !s.transcription.consent().me());
    assert!(kit_prefs(&s.kit).transcribe_asked.is_empty(), "it is the answer to no room");
}

/// The button did nothing in a direct call: it has no room, so the lines had no file.
#[test]
fn a_direct_call_is_written_behind_the_ones_before_it_and_only_with_the_voices_that_said_yes() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(RoomSession::new(String::new(), rooms::Relay::Default));
    s.room.as_mut().expect("a room").enter_direct();
    s.direct.in_call = true;
    s.remotes.push(Remote::new(2, String::from("node-ben")));
    let ben = s.remotes[0].key;
    toggle(&mut s);
    assert!(!s.transcription.wants(), "the file is written whole: the lines of the calls before have to be here first");
    s.direct.earlier_text = EarlierText::Asked;
    let before = "{\"t0_us\":0,\"t1_us\":1000000,\"speaker\":\"Carl\",\"text\":\"the call before\"}\n";
    earlier_read(&mut s, store::DIRECT_CALLS_ROOM, Some(before));

    toggle(&mut s);
    assert!(s.transcription.wants());
    assert!(!s.transcription.takes(Voice::Remote(ben)) && !s.transcription.takes(Voice::Me), "nobody said yes yet");
    on_consent(&mut s, ben, ON);
    assert!(s.transcription.takes(Voice::Remote(ben)) && !s.transcription.takes(Voice::Me));
    let now = data_tree::wall_ms();
    s.transcription.take_said(&said("Ben", "hello", now, 0, 100));
    let text = s.transcription.take_unsaved().expect("a line was added");
    assert_eq!(lines_of(&text).iter().map(|line| line["text"].clone()).collect::<Vec<_>>(), ["the call before", "hello"]);
    let key = crate::notes::transcript_key(s.transcription.meeting()).expect("a file");
    assert!(key.ends_with("meet/_direct-calls/transcript.jsonl"), "{key}");

    let _ = leave_meeting(&mut s);
    assert!(!s.transcription.wants() && !s.transcription.consent().any(), "the yes was for this call");
    assert_eq!(s.direct.earlier_text, EarlierText::NotRead, "the next call reads what this one wrote");
}

/// Whoever looked something up in the settings during a call was missing from the transcript for as long.
#[test]
fn the_settings_over_a_call_take_no_permission_back() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(RoomSession::new(String::new(), rooms::Relay::Default));
    s.room.as_mut().expect("a room").enter_direct();
    s.direct.in_call = true;
    answer(&mut s, true);
    kit::open_settings(&s.kit, None);
    sync_consent(&mut s);
    assert!(s.transcription.consent().me());
    let _ = leave_meeting(&mut s);
    sync_consent(&mut s);
    assert!(!s.transcription.consent().me(), "the call is over");
}
