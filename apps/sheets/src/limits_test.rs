//! The limits of a cell's text and of a paste: what fits is untouched, what does not is cut where a person would cut it.

use super::*;
use crate::engine::CellAddr;

fn at() -> CellAddr {
    CellAddr::new(0, 1, 1)
}

#[test]
fn a_text_that_fits_is_left_alone() {
    assert_eq!(cell_text(""), None);
    assert_eq!(cell_text("=SUM(A1:A9)"), None);
    assert_eq!(cell_text(&"x".repeat(MAX_CELL_CHARS)), None, "exactly the limit fits");
    // 3 bytes a character: more bytes than the limit, as many characters as it
    assert_eq!(cell_text(&"€".repeat(MAX_CELL_CHARS)), None, "the limit counts characters, not bytes");
}

#[test]
fn a_text_over_the_limit_keeps_its_first_characters() {
    let text = "ä".repeat(MAX_CELL_CHARS + 5);
    let cut = cell_text(&text).expect("five characters too many");
    assert_eq!(cut.chars().count(), MAX_CELL_CHARS);
    assert!(text.starts_with(&cut));
    let ascii = "a".repeat(MAX_CELL_CHARS + 1);
    assert_eq!(cell_text(&ascii).expect("one too many").len(), MAX_CELL_CHARS);
}

#[test]
fn a_paste_that_fits_is_left_alone() {
    assert_eq!(paste_text(""), None);
    assert_eq!(paste_text("a\tb\nc\td\n"), None);
    assert_eq!(paste_text(&"x".repeat(MAX_PASTE_BYTES)), None, "exactly the limit fits");
}

#[test]
fn a_paste_over_the_limit_keeps_the_lines_that_fit_whole() {
    let line = "1\t2\t3\n";
    let lines = MAX_PASTE_BYTES / line.len() + 10;
    let text = line.repeat(lines);
    let cut = paste_text(&text).expect("ten lines too many");
    assert!(cut.len() <= MAX_PASTE_BYTES);
    assert!(cut.ends_with('\n'), "the last line is whole: a table cut mid-row would paste a row that is not there");
    assert_eq!(cut.len() % line.len(), 0);
    assert!(MAX_PASTE_BYTES - cut.len() < line.len(), "no more than one line is given up");
}

#[test]
fn a_paste_of_one_endless_line_is_cut_at_a_character_boundary() {
    let text = "€".repeat(MAX_PASTE_BYTES / 3 + 10);
    let cut = paste_text(&text).expect("over the limit");
    assert!(cut.len() <= MAX_PASTE_BYTES);
    assert!(cut.chars().all(|c| c == '€'), "no character is cut in half");
}

#[test]
fn a_command_is_capped_only_where_it_carries_text() {
    let long = "x".repeat(MAX_CELL_CHARS + 1);
    match capped(Command::SetInput { at: at(), input: long }) {
        (Command::SetInput { input, .. }, Some(Cut::Cell)) => assert_eq!(input.len(), MAX_CELL_CHARS),
        other => panic!("a cell text over the limit is cut: {other:?}"),
    }
    match capped(Command::SetInput { at: at(), input: String::from("12") }) {
        (Command::SetInput { input, .. }, None) => assert_eq!(input, "12"),
        other => panic!("a short text is as it came: {other:?}"),
    }
    let big = "a\n".repeat(MAX_PASTE_BYTES / 2 + 4);
    match capped(Command::Paste { at: at(), tsv: big }) {
        (Command::Paste { tsv, .. }, Some(Cut::Paste)) => assert!(tsv.len() <= MAX_PASTE_BYTES),
        other => panic!("a paste over the limit is cut: {other:?}"),
    }
    match capped(Command::Paste { at: at(), tsv: String::from("a\tb\n") }) {
        (Command::Paste { tsv, .. }, None) => assert_eq!(tsv, "a\tb\n"),
        other => panic!("a short paste is as it came: {other:?}"),
    }
    assert!(matches!(capped(Command::Fetch), (Command::Fetch, None)));
}
