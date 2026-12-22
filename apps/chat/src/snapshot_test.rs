//! The text of the state op: plain JSON, no window.

use super::*;

/// A state with something in every field.
fn full() -> Snapshot {
    Snapshot {
        phone: true,
        spaces: 8,
        team: "Harbour Studio".to_string(),
        current: "#general".to_string(),
        kind: "channel",
        listed: 14,
        built: 12,
        first: 2,
        at_end: true,
        filled: true,
        thread_at_end: true,
        last: String::from("Bye"),
        last_quotes: false,
        blocked: 1,
        hovered: String::from("Hi"),
        unread: 5,
        reading: "conversation",
        thread: "Does anyone know why the \"phone\" preview crops the bottom bar?".to_string(),
        thread_answers: 3,
        over: "menu",
        side: "people",
        pinned: 1,
        editing: true,
        quoting: false,
        recording: 1_200,
        mic: true,
        sound: false,
        draft: "line one\nline two".to_string(),
        query: "release".to_string(),
        channels: true,
        notice: "Backed up".to_string(),
        settings: false,
        backup_waiting: 2,
        backup: "ready",
        live: 3,
        peers: 2,
        here: 5,
        writes: 1,
        frame_us: 900,
        layout_us: 700,
    }
}

#[test]
fn the_answer_is_one_object_that_says_success_first() {
    let json = full().to_json();
    assert!(json.starts_with("{\"success\":true,"), "{json}");
    assert!(json.ends_with('}'));
    assert!(!json.contains(",}") && !json.contains(",,"), "{json}");
    assert_eq!(json.matches('{').count(), 1);
}

#[test]
fn every_field_is_named_once_with_its_value() {
    let json = full().to_json();
    for part in [
        "\"phone\":true",
        "\"spaces\":8",
        "\"current\":\"#general\"",
        "\"kind\":\"channel\"",
        "\"listed\":14",
        "\"unread\":5",
        "\"reading\":\"conversation\"",
        "\"thread_answers\":3",
        "\"team\":\"Harbour Studio\"",
        "\"built\":12",
        "\"first\":2",
        "\"at_end\":true",
        "\"filled\":true",
        "\"thread_at_end\":true",
        "\"last\":\"Bye\"",
        "\"last_quotes\":false",
        "\"blocked\":1",
        "\"hovered\":\"Hi\"",
        "\"over\":\"menu\"",
        "\"side\":\"people\"",
        "\"pinned\":1",
        "\"quoting\":false",
        "\"recording\":1200",
        "\"mic\":true",
        "\"sound\":false",
        "\"editing\":true",
        "\"query\":\"release\"",
        "\"channels\":true",
        "\"notice\":\"Backed up\"",
        "\"settings\":false",
        "\"backup_waiting\":2",
        "\"backup\":\"ready\"",
        "\"live\":3",
        "\"peers\":2",
        "\"here\":5",
        "\"writes\":1",
        "\"frame_us\":900",
        "\"layout_us\":700",
    ] {
        assert_eq!(json.matches(part).count(), 1, "{part} in {json}");
    }
}

#[test]
fn a_quote_a_backslash_and_a_newline_in_a_text_are_escaped() {
    let json = full().to_json();
    assert!(json.contains("\\\"phone\\\""), "{json}");
    assert!(json.contains("line one\\nline two"), "{json}");
    assert_eq!(quoted("a\\b\tc\u{1}"), "\"a\\\\b\\tc\\u0001\"");
}

#[test]
fn an_empty_state_is_still_one_object() {
    let json = Snapshot::default().to_json();
    assert!(json.contains("\"current\":\"\""), "{json}");
    assert!(json.contains("\"spaces\":0"), "{json}");
}
