use super::*;

#[test]
fn a_line_of_a_server_loses_what_moves_the_cursor_or_turns_the_text() {
    assert_eq!(Text::of("\u{1b}[31mred\u{202e}\u{7}").as_str(), "[31mred");
    assert_eq!(Text::of("Gr\u{fc}\u{df}e \u{4f60}").as_str(), "Gr\u{fc}\u{df}e \u{4f60}");
    assert_eq!(Text::of(&"\u{e4}".repeat(1001)).as_str().chars().count(), 1000);
}

#[test]
fn a_text_that_was_not_cleaned_is_not_read() {
    assert_eq!(serde_json::from_str::<Text>("\"hello\"").unwrap(), Text::of("hello"));
    for bad in ["\"a\\u001b[2J\"", "\"a\\nb\"", "\"\\u202e\""] {
        assert!(serde_json::from_str::<Text>(bad).is_err(), "{bad}");
    }
    assert!(serde_json::from_str::<Text>(&format!("\"{}\"", "a".repeat(1001))).is_err());
}
