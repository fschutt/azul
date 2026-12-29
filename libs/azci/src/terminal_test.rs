use super::*;

#[test]
fn text_without_control_is_kept_as_it_is() {
    assert_eq!(plain("build (linux, x64)\n\tstep 3 cargo test: exit 101"), "build (linux, x64)\n\tstep 3 cargo test: exit 101");
    assert_eq!(plain("Gr\u{f6}\u{df}e \u{65e5}\u{672c}"), "Gr\u{f6}\u{df}e \u{65e5}\u{672c}");
    assert_eq!(plain(""), "");
    assert_eq!(plain("reach a.example\u{202e}elpmaxe.b\nyes"), "reach a.example?elpmaxe.b\nyes");
}

#[test]
fn an_osc_sequence_that_writes_the_clipboard_or_the_title_is_dropped() {
    assert_eq!(plain("a\u{1b}]52;c;aGVsbG8=\u{7}b"), "ab");
    assert_eq!(plain("a\u{1b}]0;title\u{1b}\\b"), "ab");
    assert_eq!(plain("a\u{1b}Pq data\u{1b}\\b\u{1b}_apc\u{7}c"), "abc");
}

#[test]
fn colour_and_cursor_sequences_are_dropped() {
    assert_eq!(plain("\u{1b}[31mred\u{1b}[0m \u{1b}[2J\u{1b}[10;5Hhome \u{1b}[?25l"), "red home ");
}

#[test]
fn short_escape_forms_are_dropped() {
    assert_eq!(plain("a\u{1b}cb\u{1b}(Bc\u{1b}=d"), "abcd");
    assert_eq!(plain("end\u{1b}"), "end");
}

#[test]
fn other_control_characters_become_a_question_mark() {
    assert_eq!(plain("a\rb\u{8}c\u{0}d\u{7f}e\u{9b}f\u{7}g"), "a?b?c?d?e?f?g");
    assert_eq!(plain("a\u{b}b\u{c}c\u{85}d\u{2028}e\u{2029}f"), "a?b?c?d?e?f", "signs that end a line somewhere");
}

#[test]
fn a_sequence_that_is_never_closed_ends_at_its_line() {
    assert_eq!(plain("one\u{1b}]52;c;AAAA\ntwo\n"), "one\ntwo\n");
    assert_eq!(plain("one\u{1b}[12;4\ntwo"), "one\ntwo");
    assert_eq!(plain("one\u{1b}]0;title"), "one");
}

#[test]
fn the_result_holds_no_escape_and_no_bell() {
    let text = plain("x\u{1b}]52;c;aGVsbG8=\u{7}y\u{1b}[2Jz\u{1b}\u{1b}]0;t\u{7}");
    assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'), "{text:?}");
    assert_eq!(text, "xyz");
}
