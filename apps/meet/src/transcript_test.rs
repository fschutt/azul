use azul_localai::{limits::Limits, summary::parse_transcript};

use crate::transcript::{Appended, Consent, Recorder, Utterance, KIND_TRANSCRIPTION_OFF, KIND_TRANSCRIPTION_ON, MAX_SPEAKER_CHARS, MAX_UTTERANCE_CHARS, MAX_VOICES};

fn say<'a>(speaker: &'a str, text: &'a str) -> Utterance<'a> {
    Utterance { t0_us: 2_000_000, t1_us: 5_000_000, speaker, text, lang: "en-US" }
}

#[test]
fn nobody_is_transcribed_until_they_agree() {
    let mut c = Consent::none();
    assert!(!c.allows(None));
    assert!(!c.allows(Some("peer-a")));
    assert!(!c.any());
    c.set_me(true);
    assert!(c.allows(None));
    assert_eq!(c.apply("peer-a", KIND_TRANSCRIPTION_ON), Ok(Some(true)));
    assert!(c.allows(Some("peer-a")));
    assert!(!c.allows(Some("peer-b")), "only the voice that said yes");
    assert_eq!(c.apply("peer-a", KIND_TRANSCRIPTION_OFF), Ok(Some(false)));
    assert!(!c.allows(Some("peer-a")));
    c.set_me(false);
    assert!(!c.any());
}

#[test]
fn another_kind_changes_nothing() {
    let mut c = Consent::none();
    for kind in [0u8, 6, 7, 8, 9, 12, 255] {
        assert_eq!(c.apply("peer-a", kind), Ok(None));
    }
    assert!(!c.any());
}

#[test]
fn a_voice_that_leaves_is_forgotten_and_the_voices_are_capped_with_a_note() {
    let mut c = Consent::none();
    for i in 0..MAX_VOICES {
        assert_eq!(c.apply(&format!("p{i}"), KIND_TRANSCRIPTION_ON), Ok(Some(true)));
    }
    let note = c.apply("one-more", KIND_TRANSCRIPTION_ON).unwrap_err();
    assert_eq!((note.key, note.asked, note.used), ("ai-limit-voices", MAX_VOICES as u64 + 1, MAX_VOICES as u64));
    assert!(!c.allows(Some("one-more")));
    // a voice that is in already may say yes again
    assert_eq!(c.apply("p3", KIND_TRANSCRIPTION_ON), Ok(Some(true)));
    c.forget("p3");
    assert!(!c.allows(Some("p3")));
    assert_eq!(c.apply("one-more", KIND_TRANSCRIPTION_ON), Ok(Some(true)));
}

#[test]
fn a_line_is_what_the_summary_reads() {
    let mut r = Recorder::new(Limits::DEFAULT);
    let Appended::Line { json, cut } = r.append(&say("Dana", "  We will ship on Friday.  ")) else { panic!("no line") };
    assert!(cut.is_empty());
    assert!(json.ends_with("}\n"));
    assert_eq!(json.matches('\n').count(), 1);
    assert_eq!(json, "{\"t0_us\":2000000,\"t1_us\":5000000,\"speaker\":\"Dana\",\"text\":\"We will ship on Friday.\",\"lang\":\"en-US\"}\n");
    let (lines, notes) = parse_transcript(&json, &Limits::DEFAULT);
    assert!(notes.is_empty());
    assert_eq!((lines[0].speaker.as_str(), lines[0].text.as_str(), lines[0].t0_us, lines[0].t1_us), ("Dana", "We will ship on Friday.", 2_000_000, 5_000_000));
    assert_eq!(r.lines(), 1);
}

#[test]
fn text_with_quotes_newlines_and_unicode_stays_one_line() {
    let mut r = Recorder::new(Limits::DEFAULT);
    let Appended::Line { json, .. } = r.append(&Utterance { t0_us: 1, t1_us: 0, speaker: "Zoë", text: "She said \"ja\"\nand left – 日本", lang: "" }) else { panic!("no line") };
    assert_eq!(json.matches('\n').count(), 1, "the newline in the text is escaped");
    assert!(!json.contains("\"lang\""), "no language, no field");
    let (lines, _) = parse_transcript(&json, &Limits::DEFAULT);
    assert_eq!(lines[0].text, "She said \"ja\"\nand left – 日本");
    assert_eq!(lines[0].t1_us, 1, "an end before the start is the start");
}

#[test]
fn nothing_to_say_is_dropped() {
    let mut r = Recorder::new(Limits::DEFAULT);
    assert_eq!(r.append(&say("Dana", "   \n ")), Appended::Dropped);
    assert_eq!(r.lines(), 0);
}

#[test]
fn a_very_long_utterance_is_cut_and_says_so() {
    let mut r = Recorder::new(Limits::DEFAULT);
    let long = "wort ".repeat(1_000);
    let Appended::Line { json, cut } = r.append(&say("Dana", &long)) else { panic!("no line") };
    assert_eq!(cut.len(), 1);
    let note = cut[0];
    assert_eq!((note.key, note.used), ("ai-limit-utterance", MAX_UTTERANCE_CHARS as u64));
    assert!(note.asked > note.used);
    let (lines, _) = parse_transcript(&json, &Limits::DEFAULT);
    assert_eq!(lines[0].text.chars().count(), MAX_UTTERANCE_CHARS - 1, "the trailing space of the cut is trimmed");
    assert!(!json.contains(" \""), "the line ends at a word");
}

#[test]
fn a_speaker_name_over_the_ceiling_is_cut_and_says_so() {
    let mut r = Recorder::new(Limits::DEFAULT);
    let name = "N".repeat(MAX_SPEAKER_CHARS + 5);
    let Appended::Line { json, cut } = r.append(&say(&name, "hello there")) else { panic!("no line") };
    assert_eq!(cut.len(), 1);
    assert_eq!((cut[0].key, cut[0].asked, cut[0].used), ("ai-limit-speaker", MAX_SPEAKER_CHARS as u64 + 5, MAX_SPEAKER_CHARS as u64));
    let (lines, _) = parse_transcript(&json, &Limits::DEFAULT);
    assert_eq!(lines[0].speaker.chars().count(), MAX_SPEAKER_CHARS);
}

#[test]
fn a_full_file_says_so_once_and_then_drops() {
    let limits = Limits { transcript_lines: 2, ..Limits::DEFAULT };
    let mut r = Recorder::new(limits);
    assert!(matches!(r.append(&say("A", "one")), Appended::Line { .. }));
    assert!(matches!(r.append(&say("B", "two")), Appended::Line { .. }));
    let Appended::Full(note) = r.append(&say("A", "three")) else { panic!("not full") };
    assert_eq!((note.key, note.asked, note.used), ("ai-limit-transcript", 3, 2));
    assert_eq!(r.append(&say("A", "four")), Appended::Dropped);
    assert_eq!(r.lines(), 2);
}

#[test]
fn the_character_ceiling_counts_too() {
    let limits = Limits { transcript_chars: 10, ..Limits::DEFAULT };
    let mut r = Recorder::new(limits);
    assert!(matches!(r.append(&say("A", "123456")), Appended::Line { .. }));
    assert!(matches!(r.append(&say("A", "12345")), Appended::Full(_)), "6 and 5 are over 10");
}

#[test]
fn a_file_that_is_there_already_counts() {
    let mut first = Recorder::new(Limits::DEFAULT);
    let mut text = String::new();
    for word in ["alpha", "beta"] {
        if let Appended::Line { json, .. } = first.append(&say("A", word)) {
            text.push_str(&json);
        }
    }
    text.push_str("{\"t0_us\":9,\"speaker\":\"A\",\"te"); // the line a crash tore
    let limits = Limits { transcript_lines: 3, ..Limits::DEFAULT };
    let mut again = Recorder::resume(limits, &text);
    assert_eq!(again.lines(), 2);
    assert!(matches!(again.append(&say("A", "gamma")), Appended::Line { .. }));
    assert!(matches!(again.append(&say("A", "delta")), Appended::Full(_)));
    assert!(Recorder::resume(Limits { transcript_lines: 2, ..Limits::DEFAULT }, &text).append(&say("A", "x")) == Appended::Dropped, "full from the start");
}
