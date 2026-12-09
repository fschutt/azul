//! The code view's pairs, smart indent and bracket matching: typing an opening bracket or a quote, stepping over
//! the closing one, Backspace between a pair, Enter between brackets, a closing bracket on a blank line, and the
//! brackets the caret marks.

use azul_core::window::VirtualKeyCode as K;

use super::{
    fixtures::{over, VecLines},
    *,
};

fn p(line: u32, column: u32) -> CodeViewPosition {
    CodeViewPosition::create(line, column)
}

const NONE: Mods = Mods { shift: false, primary: false, word: false, line: false, alt: false };

/// `text` after an event's edits, applied in order - what the app does.
fn apply(text: &str, edits: &[CodeViewEdit]) -> String {
    let mut s = String::from(text);
    for e in edits {
        let offset = |s: &str, at: CodeViewPosition| -> usize {
            s.split('\n').take(at.line as usize).map(|l| l.len() + 1).sum::<usize>() + at.column as usize
        };
        let (a, b) = (offset(&s, e.start), offset(&s, e.end));
        s = format!("{}{}{}", &s[..a], e.text.as_str(), &s[b..]);
    }
    s
}

fn heads(view: &CodeViewView) -> Vec<CodeViewPosition> {
    view.cursors.as_slice().iter().map(|c| c.head).collect()
}

/// A view over `text` with the caret at `(line, column)` and the pairing options on.
fn pairing(text: &str, line: u32, column: u32) -> CodeView {
    let mut cv = over(text).with_auto_pairs(true).with_smart_indent(true);
    cv.view.set_cursor(p(line, column));
    cv
}

fn typed(cv: &CodeView, text: &str, c: &str) -> CodeViewEvent {
    typed_event(cv, &VecLines::of(text), c).expect("the view takes the character")
}

#[test]
fn the_options_are_off_by_default() {
    let cv = over("x");
    assert!(!cv.auto_pairs && !cv.smart_indent && !cv.match_brackets);
    let mut plain = over("");
    plain.view.set_cursor(p(0, 0));
    let e = typed(&plain, "", "(");
    assert_eq!(apply("", e.edits.as_slice()), "(");
    assert_eq!(heads(&e.view), vec![p(0, 1)]);
}

#[test]
fn an_opening_bracket_brings_its_closing_one_and_the_caret_stays_between() {
    for (open, both) in [("(", "()"), ("[", "[]"), ("{", "{}"), ("\"", "\"\""), ("`", "``")] {
        let cv = pairing("let x = ", 0, 8);
        let e = typed(&cv, "let x = ", open);
        assert_eq!(apply("let x = ", e.edits.as_slice()), format!("let x = {both}"), "{open}");
        assert_eq!(heads(&e.view), vec![p(0, 9)], "{open}");
    }
}

#[test]
fn a_bracket_before_a_word_is_typed_alone() {
    let cv = pairing("foo bar", 0, 4);
    let e = typed(&cv, "foo bar", "(");
    assert_eq!(apply("foo bar", e.edits.as_slice()), "foo (bar");
    assert_eq!(heads(&e.view), vec![p(0, 5)]);
}

#[test]
fn a_bracket_before_a_closing_one_pairs() {
    let cv = pairing("f(a)", 0, 3);
    let e = typed(&cv, "f(a)", "[");
    assert_eq!(apply("f(a)", e.edits.as_slice()), "f(a[])");
    assert_eq!(heads(&e.view), vec![p(0, 4)]);
}

#[test]
fn a_quote_after_a_word_is_an_apostrophe_and_after_a_quote_a_third() {
    let cv = pairing("don", 0, 3);
    let e = typed(&cv, "don", "\"");
    assert_eq!(apply("don", e.edits.as_slice()), "don\"");
    let cv = pairing("\"\"", 0, 2);
    let e = typed(&cv, "\"\"", "\"");
    assert_eq!(apply("\"\"", e.edits.as_slice()), "\"\"\"");
}

#[test]
fn a_closing_character_is_stepped_over_not_typed_again() {
    let cv = pairing("f()", 0, 2);
    let e = typed(&cv, "f()", ")");
    assert!(e.edits.as_slice().is_empty(), "no edit: the caret moves");
    assert_eq!(heads(&e.view), vec![p(0, 3)]);
    let cv = pairing("\"a\"", 0, 2);
    let e = typed(&cv, "\"a\"", "\"");
    assert!(e.edits.as_slice().is_empty());
    assert_eq!(heads(&e.view), vec![p(0, 3)]);
}

#[test]
fn a_closing_character_with_another_after_it_is_typed() {
    let cv = pairing("f(a", 0, 3);
    let e = typed(&cv, "f(a", ")");
    assert_eq!(apply("f(a", e.edits.as_slice()), "f(a)");
}

#[test]
fn a_selection_is_wrapped_in_the_pair() {
    let mut cv = pairing("let x = 1;", 0, 8);
    cv.view.select(p(0, 8), p(0, 9));
    let e = typed(&cv, "let x = 1;", "(");
    assert_eq!(apply("let x = 1;", e.edits.as_slice()), "let x = (1);");
    assert_eq!(heads(&e.view), vec![p(0, 11)], "the caret after the closing bracket");
}

#[test]
fn every_cursor_pairs_where_it_may() {
    let text = "a b";
    let mut cv = pairing(text, 0, 0);
    cv.view.cursors = CodeViewCursorVec::from_vec(vec![
        CodeViewCursor::create(p(0, 1)),
        CodeViewCursor::create(p(0, 3)),
    ]);
    let e = typed(&cv, text, "(");
    assert_eq!(apply(text, e.edits.as_slice()), "a() b()");
    assert_eq!(heads(&e.view), vec![p(0, 2), p(0, 6)]);
}

#[test]
fn text_of_more_than_one_character_is_never_paired() {
    let cv = pairing("", 0, 0);
    let e = typed(&cv, "", "()");
    assert_eq!(apply("", e.edits.as_slice()), "()");
    assert_eq!(heads(&e.view), vec![p(0, 2)]);
}

#[test]
fn backspace_between_a_pair_deletes_both() {
    for text in ["f()", "f[]", "f{}", "f\"\"", "f``"] {
        let cv = pairing(text, 0, 2);
        let e = key_event(&cv, &VecLines::of(text), K::Back, NONE).expect("an edit");
        assert_eq!(apply(text, e.edits.as_slice()), "f", "{text}");
        assert_eq!(heads(&e.view), vec![p(0, 1)], "{text}");
    }
}

#[test]
fn backspace_beside_a_lone_bracket_deletes_it_alone() {
    let text = "f(a)";
    let cv = pairing(text, 0, 2);
    let e = key_event(&cv, &VecLines::of(text), K::Back, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "fa)");
    // not a pair of the bracket kind either
    let text = "f(]";
    let cv = pairing(text, 0, 2);
    let e = key_event(&cv, &VecLines::of(text), K::Back, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "f]");
}

#[test]
fn backspace_keeps_its_old_ways_without_the_option() {
    let text = "f()";
    let mut cv = over(text);
    cv.view.set_cursor(p(0, 2));
    let e = key_event(&cv, &VecLines::of(text), K::Back, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "f)");
}

#[test]
fn enter_between_brackets_puts_the_closing_one_on_its_own_line() {
    let text = "fn main() {}";
    let cv = pairing(text, 0, 11);
    let e = key_event(&cv, &VecLines::of(text), K::Return, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "fn main() {\n    \n}");
    assert_eq!(heads(&e.view), vec![p(1, 4)]);
}

#[test]
fn enter_between_brackets_keeps_the_indentation_of_the_line() {
    let text = "    if a {}";
    let cv = pairing(text, 0, 10);
    let e = key_event(&cv, &VecLines::of(text), K::Return, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "    if a {\n        \n    }");
    assert_eq!(heads(&e.view), vec![p(1, 8)]);
    let text = "\tcall()";
    let cv = pairing(text, 0, 6);
    let e = key_event(&cv, &VecLines::of(text), K::Return, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "\tcall(\n\t\t\n\t)");
    assert_eq!(heads(&e.view), vec![p(1, 2)]);
}

#[test]
fn enter_with_blanks_between_the_brackets_swallows_them() {
    let text = "x = [  ]";
    let cv = pairing(text, 0, 5);
    let e = key_event(&cv, &VecLines::of(text), K::Return, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "x = [\n    \n]");
}

#[test]
fn enter_before_a_closing_bracket_of_another_kind_does_not_split() {
    let text = "f(]";
    let cv = pairing(text, 0, 2);
    let e = key_event(&cv, &VecLines::of(text), K::Return, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "f(\n    ]");
}

#[test]
fn enter_without_the_option_does_not_split() {
    let text = "fn main() {}";
    let mut cv = over(text);
    cv.view.set_cursor(p(0, 11));
    let e = key_event(&cv, &VecLines::of(text), K::Return, NONE).expect("an edit");
    assert_eq!(apply(text, e.edits.as_slice()), "fn main() {\n    }");
    assert_eq!(heads(&e.view), vec![p(1, 4)]);
}

#[test]
fn a_closing_bracket_on_a_blank_line_moves_back_one_level() {
    let text = "fn f() {\n    let a = 1;\n    ";
    let cv = pairing(text, 2, 4);
    let e = typed(&cv, text, "}");
    assert_eq!(apply(text, e.edits.as_slice()), "fn f() {\n    let a = 1;\n}");
    assert_eq!(heads(&e.view), vec![p(2, 1)]);
    let text = "{\n\t\t";
    let cv = pairing(text, 1, 2);
    let e = typed(&cv, text, "}");
    assert_eq!(apply(text, e.edits.as_slice()), "{\n\t}");
}

#[test]
fn a_closing_bracket_after_text_is_typed_where_it_is() {
    let text = "    a";
    let cv = pairing(text, 0, 5);
    let e = typed(&cv, text, ")");
    assert_eq!(apply(text, e.edits.as_slice()), "    a)");
}

#[test]
fn a_closing_bracket_off_a_tab_stop_goes_back_to_the_stop() {
    let text = "      ";
    let cv = pairing(text, 0, 6);
    let e = typed(&cv, text, "}");
    assert_eq!(apply(text, e.edits.as_slice()), "    }");
}

#[test]
fn matching_finds_the_partner_of_the_bracket_before_the_caret() {
    let lines = VecLines::of("fn f(a: (u8, u8)) {\n    g(a);\n}");
    assert_eq!(matching_brackets(&lines, p(0, 17)), Some((p(0, 16), p(0, 4))), "the outer pair");
    assert_eq!(matching_brackets(&lines, p(0, 9)), Some((p(0, 8), p(0, 15))), "the inner pair");
}

#[test]
fn matching_prefers_the_bracket_before_the_caret_and_falls_back_to_the_one_after() {
    let lines = VecLines::of("(a)(b)");
    assert_eq!(matching_brackets(&lines, p(0, 3)), Some((p(0, 2), p(0, 0))), "between ) and (: the one before");
    assert_eq!(matching_brackets(&lines, p(0, 0)), Some((p(0, 0), p(0, 2))), "at the start: the one after");
}

#[test]
fn matching_crosses_lines_both_ways() {
    let lines = VecLines::of("fn f() {\n    if a {\n        b();\n    }\n}");
    assert_eq!(matching_brackets(&lines, p(0, 8)), Some((p(0, 7), p(4, 0))));
    assert_eq!(matching_brackets(&lines, p(4, 1)), Some((p(4, 0), p(0, 7))));
    assert_eq!(matching_brackets(&lines, p(1, 10)), Some((p(1, 9), p(3, 4))));
}

#[test]
fn matching_counts_only_its_own_kind() {
    let lines = VecLines::of("{ ( } )");
    assert_eq!(matching_brackets(&lines, p(0, 1)), Some((p(0, 0), p(0, 4))));
}

#[test]
fn a_bracket_without_a_partner_marks_nothing() {
    assert_eq!(matching_brackets(&VecLines::of("f(a"), p(0, 2)), None);
    assert_eq!(matching_brackets(&VecLines::of("a b"), p(0, 1)), None);
    assert_eq!(matching_brackets(&VecLines::of(""), p(0, 0)), None);
}

#[test]
fn matching_gives_up_after_a_long_way() {
    let mut text = String::from("{");
    for _ in 0..(MATCH_SCAN_LINES + 5) {
        text.push_str("\nx");
    }
    text.push_str("\n}");
    assert_eq!(matching_brackets(&VecLines::of(&text), p(0, 1)), None);
}

#[test]
fn a_marked_bracket_is_a_piece_of_its_own() {
    let marks = LineMarks { selected: &[], carets: &[], brackets: &[3, 5] };
    let got = line_pieces_marked("fn (a)", &[], &marks, 4, 0, 80);
    let kinds: Vec<String> = got
        .pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text { text, .. } => format!("t:{text}"),
            Piece::Bracket { text, .. } => format!("b:{text}"),
            Piece::Caret => String::from("caret"),
        })
        .collect();
    assert_eq!(kinds, vec!["t:fn ", "b:(", "t:a", "b:)"]);
}

#[test]
fn a_marked_bracket_outside_the_columns_in_view_is_left_out() {
    let marks = LineMarks { selected: &[], carets: &[], brackets: &[0] };
    let got = line_pieces_marked("(abcdef)", &[], &marks, 4, 3, 3);
    assert!(got.pieces.iter().all(|piece| !matches!(piece, Piece::Bracket { .. })));
}
