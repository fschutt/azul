use super::*;

fn split(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_string).collect()
}

fn ctx<'a>(lines: &'a dyn Fn(usize) -> String, count: usize) -> Ctx<'a> {
    Ctx { lines, count, tab: 4, tabs: false, comment: "//", fill_column: 40, fill_plain: false }
}

/// `edits` applied to `text` (positions before, the last first).
fn apply(text: &str, edits: &[Edit]) -> String {
    let mut lines = split(text);
    for e in edits {
        let head = lines[e.start.line][..e.start.column].to_string();
        let tail = lines[e.end.line][e.end.column..].to_string();
        let joined = format!("{head}{}{tail}", e.text);
        let replacement: Vec<String> = split(&joined);
        lines.splice(e.start.line..=e.end.line, replacement);
    }
    lines.join("\n")
}

fn go(cmd: TextCommand, text: &str, anchor: Pos, head: Pos, extend: bool) -> Option<Done> {
    let lines = split(text);
    let get = |i: usize| lines.get(i).cloned().unwrap_or_default();
    let c = ctx(&get, lines.len());
    run(cmd, &c, anchor, head, extend)
}

fn edit_result(cmd: TextCommand, text: &str, at: Pos) -> (String, Done) {
    let done = go(cmd, text, at, at, false).expect("the command does something");
    (apply(text, &done.edits), done)
}

#[test]
fn line_and_buffer_motion() {
    let text = "alpha\n  beta\n\ngamma";
    let at = Pos::new(1, 4);
    assert_eq!(go(TextCommand::LineStart, text, at, at, false).unwrap().head, Pos::new(1, 0));
    assert_eq!(go(TextCommand::LineEnd, text, at, at, false).unwrap().head, Pos::new(1, 6));
    assert_eq!(go(TextCommand::BufferStart, text, at, at, false).unwrap().head, Pos::new(0, 0));
    assert_eq!(go(TextCommand::BufferEnd, text, at, at, false).unwrap().head, Pos::new(3, 5));
}

#[test]
fn a_motion_keeps_the_anchor_only_when_it_extends() {
    let text = "alpha beta";
    let (anchor, head) = (Pos::new(0, 2), Pos::new(0, 5));
    let plain = go(TextCommand::LineEnd, text, anchor, head, false).unwrap();
    assert_eq!((plain.anchor, plain.head), (Pos::new(0, 10), Pos::new(0, 10)));
    let marked = go(TextCommand::LineEnd, text, anchor, head, true).unwrap();
    assert_eq!((marked.anchor, marked.head), (Pos::new(0, 2), Pos::new(0, 10)));
}

#[test]
fn blank_line_motion_stops_on_lines_of_white_space_only() {
    let text = "a\n\nb\n  \nc\nd";
    let from = Pos::new(2, 1);
    assert_eq!(go(TextCommand::BlankLineDown, text, from, from, false).unwrap().head, Pos::new(3, 0));
    assert_eq!(go(TextCommand::BlankLineUp, text, from, from, false).unwrap().head, Pos::new(1, 0));
    let past = Pos::new(4, 0);
    assert_eq!(go(TextCommand::BlankLineDown, text, past, past, false).unwrap().head, Pos::new(5, 1), "none below: the end");
    let top = Pos::new(0, 0);
    assert_eq!(go(TextCommand::BlankLineUp, text, top, top, false).unwrap().head, Pos::new(0, 0), "none above: the start");
}

#[test]
fn word_motion_counts_letters_digits_and_underscores() {
    let text = "foo_bar  baz9\nnext";
    let at = Pos::new(0, 0);
    assert_eq!(go(TextCommand::WordRight, text, at, at, false).unwrap().head, Pos::new(0, 7));
    let at_start = Pos::new(0, 9);
    assert_eq!(go(TextCommand::WordLeft, text, at_start, at_start, false).unwrap().head, Pos::new(0, 0), "at a word's start the one before");
    let inside = Pos::new(0, 11);
    assert_eq!(go(TextCommand::WordLeft, text, inside, inside, false).unwrap().head, Pos::new(0, 9), "inside a word its own start");
    let end = Pos::new(0, 13);
    assert_eq!(go(TextCommand::WordRight, text, end, end, false).unwrap().head, Pos::new(1, 4), "over the line break");
    assert_eq!(go(TextCommand::WordLeft, text, end, end, false).unwrap().head, Pos::new(0, 9));
}

#[test]
fn select_line_takes_the_line_without_its_break() {
    let done = go(TextCommand::SelectLine, "one\ntwo\nthree", Pos::new(1, 1), Pos::new(1, 1), false).unwrap();
    assert_eq!((done.anchor, done.head), (Pos::new(1, 0), Pos::new(1, 3)));
}

#[test]
fn duplicate_line_copies_under_the_line_and_the_caret_stays() {
    let (out, done) = edit_result(TextCommand::DuplicateLine, "one\ntwo\nthree", Pos::new(1, 2));
    assert_eq!(out, "one\ntwo\ntwo\nthree");
    assert_eq!(done.head, Pos::new(1, 2));
    let (out, _) = edit_result(TextCommand::DuplicateLine, "one\ntwo", Pos::new(1, 0));
    assert_eq!(out, "one\ntwo\ntwo", "the last line, with no break after it");
}

#[test]
fn duplicate_line_copies_every_line_a_selection_touches() {
    let text = "a\nb\nc\nd";
    let done = go(TextCommand::DuplicateLine, text, Pos::new(1, 0), Pos::new(2, 1), false).unwrap();
    assert_eq!(apply(text, &done.edits), "a\nb\nc\nb\nc\nd");
    let ends_at_start = go(TextCommand::DuplicateLine, text, Pos::new(1, 0), Pos::new(2, 0), false).unwrap();
    assert_eq!(apply(text, &ends_at_start.edits), "a\nb\nb\nc\nd", "a line only touched by the end of the selection stays");
}

#[test]
fn kill_word_takes_the_next_word_and_says_what_it_took() {
    let (out, done) = edit_result(TextCommand::KillWord, "alpha beta gamma", Pos::new(0, 5));
    assert_eq!(out, "alpha gamma");
    assert_eq!(done.killed.as_deref(), Some(" beta"));
    assert_eq!(done.head, Pos::new(0, 5));
}

#[test]
fn kill_word_back_takes_the_word_before_the_caret() {
    let (out, done) = edit_result(TextCommand::KillWordBack, "alpha beta gamma", Pos::new(0, 10));
    assert_eq!(out, "alpha  gamma");
    assert_eq!(done.killed.as_deref(), Some("beta"));
    assert_eq!(done.head, Pos::new(0, 6));
    assert!(go(TextCommand::KillWordBack, "  ", Pos::new(0, 2), Pos::new(0, 2), false).is_none(), "no word before");
}

#[test]
fn kill_line_takes_the_rest_and_at_the_end_the_break() {
    let (out, done) = edit_result(TextCommand::KillLine, "alpha beta\ngamma", Pos::new(0, 5));
    assert_eq!(out, "alpha\ngamma");
    assert_eq!(done.killed.as_deref(), Some(" beta"));
    let (out, done) = edit_result(TextCommand::KillLine, "alpha\ngamma", Pos::new(0, 5));
    assert_eq!(out, "alphagamma", "the break goes: the lines join");
    assert_eq!(done.killed.as_deref(), Some("\n"));
    assert!(go(TextCommand::KillLine, "alpha", Pos::new(0, 5), Pos::new(0, 5), false).is_none(), "the end of the file");
}

#[test]
fn word_case_commands_change_the_word_after_the_caret_and_move_past_it() {
    let (out, done) = edit_result(TextCommand::UpcaseWord, "let value = 1;", Pos::new(0, 3));
    assert_eq!(out, "let VALUE = 1;");
    assert_eq!(done.head, Pos::new(0, 9));
    let (out, _) = edit_result(TextCommand::DowncaseWord, "LET VALUE", Pos::new(0, 0));
    assert_eq!(out, "let VALUE");
    let (out, _) = edit_result(TextCommand::CapitalizeWord, "hello WORLD", Pos::new(0, 5));
    assert_eq!(out, "hello World");
    let (out, _) = edit_result(TextCommand::CapitalizeWord, "foobar", Pos::new(0, 3));
    assert_eq!(out, "fooBar", "from the middle of a word the rest is capitalized, as Emacs does");
    let unchanged = go(TextCommand::UpcaseWord, "ABC", Pos::new(0, 0), Pos::new(0, 0), false).unwrap();
    assert!(unchanged.edits.is_empty(), "nothing to change, the caret still moves");
    assert_eq!(unchanged.head, Pos::new(0, 3));
}

#[test]
fn a_letter_with_more_than_one_byte_is_not_cut() {
    let (out, _) = edit_result(TextCommand::UpcaseWord, "gr\u{fc}n baum", Pos::new(0, 0));
    assert_eq!(out, "GR\u{dc}N baum");
}

#[test]
fn move_line_swaps_with_the_neighbour_and_the_caret_follows() {
    let text = "a\nb\nc";
    let up = go(TextCommand::MoveLineUp, text, Pos::new(1, 1), Pos::new(1, 1), false).unwrap();
    assert_eq!(apply(text, &up.edits), "b\na\nc");
    assert_eq!(up.head, Pos::new(0, 1));
    let down = go(TextCommand::MoveLineDown, text, Pos::new(1, 0), Pos::new(1, 0), false).unwrap();
    assert_eq!(apply(text, &down.edits), "a\nc\nb");
    assert_eq!(down.head, Pos::new(2, 0));
    assert!(go(TextCommand::MoveLineUp, text, Pos::new(0, 0), Pos::new(0, 0), false).is_none());
    assert!(go(TextCommand::MoveLineDown, text, Pos::new(2, 0), Pos::new(2, 0), false).is_none());
}

#[test]
fn move_line_moves_every_line_of_a_selection() {
    let text = "a\nb\nc\nd";
    let down = go(TextCommand::MoveLineDown, text, Pos::new(0, 0), Pos::new(1, 1), false).unwrap();
    assert_eq!(apply(text, &down.edits), "c\na\nb\nd");
    assert_eq!((down.anchor, down.head), (Pos::new(1, 0), Pos::new(2, 1)));
}

#[test]
fn toggle_comment_comments_and_uncomments() {
    let text = "    let a = 1;\n\n    let b = 2;";
    let on = go(TextCommand::ToggleComment, text, Pos::new(0, 0), Pos::new(2, 4), false).unwrap();
    let commented = apply(text, &on.edits);
    assert_eq!(commented, "    // let a = 1;\n\n    // let b = 2;", "the blank line stays blank");
    let off = go(TextCommand::ToggleComment, &commented, Pos::new(0, 0), Pos::new(2, 4), false).unwrap();
    assert_eq!(apply(&commented, &off.edits), text);
}

#[test]
fn toggle_comment_comments_all_when_only_some_are() {
    let text = "// a\nb";
    let done = go(TextCommand::ToggleComment, text, Pos::new(0, 0), Pos::new(1, 1), false).unwrap();
    assert_eq!(apply(text, &done.edits), "// // a\n// b");
}

#[test]
fn toggle_comment_without_a_language_comment_does_nothing() {
    let lines = split("a");
    let get = |i: usize| lines.get(i).cloned().unwrap_or_default();
    let mut c = ctx(&get, 1);
    c.comment = "";
    assert!(run(TextCommand::ToggleComment, &c, Pos::default(), Pos::default(), false).is_none());
}

#[test]
fn fill_wraps_a_comment_block_to_the_column() {
    let text = "/// one two three four five six seven eight nine ten eleven twelve\nfn f() {}";
    let (out, _) = edit_result(TextCommand::FillParagraph, text, Pos::new(0, 4));
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines.len() >= 3, "wrapped: {out}");
    assert!(lines.iter().take(lines.len() - 1).all(|l| l.starts_with("/// ") && l.chars().count() <= 40), "{out}");
    assert_eq!(*lines.last().unwrap(), "fn f() {}", "code under it is not touched");
    let words = |s: &str| s.split_whitespace().filter(|w| *w != "///").count();
    assert_eq!(words(&out), words(text), "no word lost");
}

#[test]
fn fill_joins_short_lines() {
    let text = "// aa\n// bb\n// cc\n\n// dd";
    let (out, done) = edit_result(TextCommand::FillParagraph, text, Pos::new(1, 0));
    assert_eq!(out, "// aa bb cc\n\n// dd", "the blank line ends the paragraph");
    assert_eq!(done.head, Pos::new(0, 11));
}

#[test]
fn fill_in_code_does_nothing_and_plain_text_only_where_allowed() {
    assert!(go(TextCommand::FillParagraph, "let a = 1;", Pos::default(), Pos::default(), false).is_none());
    let lines = split("one\ntwo\n\nthree");
    let get = |i: usize| lines.get(i).cloned().unwrap_or_default();
    let mut c = ctx(&get, 4);
    assert!(run(TextCommand::FillParagraph, &c, Pos::default(), Pos::default(), false).is_none());
    c.fill_plain = true;
    let done = run(TextCommand::FillParagraph, &c, Pos::default(), Pos::default(), false).unwrap();
    assert_eq!(apply("one\ntwo\n\nthree", &done.edits), "one two\n\nthree");
}

#[test]
fn reindent_follows_the_line_above_and_the_braces() {
    let text = "fn f() {\nlet a = 1;\n   if a {\nb();\n}\n}";
    let done = go(TextCommand::Reindent, text, Pos::new(1, 0), Pos::new(5, 1), false).unwrap();
    assert_eq!(apply(text, &done.edits), "fn f() {\n    let a = 1;\n    if a {\n        b();\n    }\n}");
}

#[test]
fn reindent_that_changes_nothing_says_so() {
    let text = "fn f() {\n    a();\n}";
    assert!(go(TextCommand::Reindent, text, Pos::new(1, 0), Pos::new(2, 0), false).is_none());
}

#[test]
fn an_empty_file_has_nothing_to_do() {
    let get = |_: usize| String::new();
    let c = Ctx { lines: &get, count: 0, tab: 4, tabs: false, comment: "//", fill_column: 80, fill_plain: false };
    assert!(run(TextCommand::LineEnd, &c, Pos::default(), Pos::default(), false).is_none());
}

#[test]
fn a_caret_past_the_last_line_is_pulled_back() {
    let done = go(TextCommand::LineEnd, "ab\ncd", Pos::new(9, 9), Pos::new(9, 9), false).unwrap();
    assert_eq!(done.head, Pos::new(1, 2));
}

#[test]
fn every_command_has_a_name_of_its_own_and_is_listed_once() {
    let mut names: Vec<&str> = ALL.iter().map(|c| c.name()).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before, "no two commands share a name");
    assert!(names.iter().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase() || c == '-')));
}

#[test]
fn select_all_takes_the_whole_file() {
    let done = go(TextCommand::SelectAll, "ab\ncd\nef", Pos::new(1, 1), Pos::new(1, 1), false).unwrap();
    assert_eq!((done.anchor, done.head), (Pos::new(0, 0), Pos::new(2, 2)));
}

#[test]
fn only_the_moves_are_motions() {
    assert!(TextCommand::LineStart.is_motion() && TextCommand::WordRight.is_motion());
    assert!(!TextCommand::KillLine.is_motion() && !TextCommand::SelectLine.is_motion());
}

#[test]
fn the_language_of_a_file_name_says_its_comment_and_its_tabs() {
    assert_eq!(comment_for("main.rs"), "//");
    assert_eq!(comment_for("server.GO"), "//");
    assert_eq!(comment_for("deploy.yaml"), "#");
    assert_eq!(comment_for("Dockerfile"), "#");
    assert_eq!(comment_for("Makefile"), "#");
    assert_eq!(comment_for("notes"), "");
    assert!(tabs_for("main.go") && tabs_for("Makefile") && tabs_for("data.tsv"));
    assert!(!tabs_for("main.rs"));
    assert!(fill_plain_for("README.md") && !fill_plain_for("lib.rs"));
}

#[test]
fn untabify_turns_each_tab_into_spaces_up_to_the_next_stop() {
    let text = "\tone\n  \ttwo\nplain\na\tb";
    let lines = split(text);
    let get = |i: usize| lines[i].clone();
    let (edits, capped) = untabify(&get, lines.len(), 4);
    assert!(!capped);
    assert_eq!(apply(text, &edits), "    one\n    two\nplain\na   b");
    let (none, _) = untabify(&get, 0, 4);
    assert!(none.is_empty());
}

#[test]
fn untabify_stops_at_its_cap_and_says_so() {
    let get = |_: usize| "\tx".to_string();
    let (edits, capped) = untabify(&get, UNTABIFY_LINES + 10, 4);
    assert_eq!(edits.len(), UNTABIFY_LINES);
    assert!(capped);
}

#[test]
fn characters_move_over_line_breaks_and_stop_at_the_ends_of_the_file() {
    let text = "ab\nä\n";
    let right = |at: Pos| go(TextCommand::CharRight, text, at, at, false).unwrap().head;
    let left = |at: Pos| go(TextCommand::CharLeft, text, at, at, false).unwrap().head;
    assert_eq!(right(Pos::new(0, 1)), Pos::new(0, 2));
    assert_eq!(right(Pos::new(0, 2)), Pos::new(1, 0));
    assert_eq!(right(Pos::new(1, 0)), Pos::new(1, 2), "a two-byte letter is one character");
    assert_eq!(right(Pos::new(1, 2)), Pos::new(2, 0));
    assert_eq!(right(Pos::new(2, 0)), Pos::new(2, 0), "the end of the file stays");
    assert_eq!(left(Pos::new(1, 2)), Pos::new(1, 0));
    assert_eq!(left(Pos::new(1, 0)), Pos::new(0, 2));
    assert_eq!(left(Pos::new(0, 0)), Pos::new(0, 0), "the start of the file stays");
}

#[test]
fn lines_move_at_the_same_character_column() {
    let text = "héllo wörld\nab\nxyz";
    let down = |at: Pos| go(TextCommand::LineDown, text, at, at, false).unwrap().head;
    let up = |at: Pos| go(TextCommand::LineUp, text, at, at, false).unwrap().head;
    // Byte 4 of line 0 is after "h", "é" (two bytes) and "l": three characters in.
    assert_eq!(down(Pos::new(0, 4)), Pos::new(1, 2), "a shorter line: its end");
    assert_eq!(up(Pos::new(2, 2)), Pos::new(1, 2));
    assert_eq!(up(Pos::new(1, 2)), Pos::new(0, 3), "two characters in is byte 3 of the first line (the é takes two bytes)");
    assert_eq!(up(Pos::new(0, 3)), Pos::new(0, 0), "up on the first line goes to its start");
    assert_eq!(down(Pos::new(2, 1)), Pos::new(2, 3), "down on the last line goes to its end");
}

#[test]
fn a_motion_with_a_mark_keeps_the_anchor() {
    let done = go(TextCommand::CharRight, "abc", Pos::new(0, 0), Pos::new(0, 1), true).unwrap();
    assert_eq!((done.anchor, done.head), (Pos::new(0, 0), Pos::new(0, 2)));
    assert!(done.edits.is_empty());
}
