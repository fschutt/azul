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

/// The log of a job at a terminal: a sequence that writes the clipboard, moves the cursor or hides a line does not reach it, also when it comes in pieces.
#[test]
fn a_log_keeps_its_colours_and_nothing_else() {
    let mut out = Vec::new();
    let mut shown = Shown { out: &mut out, line: Vec::new() };
    for piece in ["\u{1b}[1;31mred\u{1b}[0m\n10%\r20%\r\na\u{1b}]52;", "c;aGVsbG8=\u{7}b\u{1b}[2K\u{1b}[1A\u{1b}[?7m\nend\u{1b}[3", "2m"] {
        shown.write_all(piece.as_bytes()).unwrap();
    }
    drop(shown);
    assert_eq!(String::from_utf8(out).unwrap(), "\u{1b}[1;31mred\u{1b}[0m\n10%\n20%\nab\nend\u{1b}[32m\u{1b}[0m");
    assert_eq!(without(&format!("a\u{1b}[{}mb", "1;".repeat(100)), Keep::Colours), "ab");
}

/// The macro of `lib.rs` stands in for the one of the standard library in each file.
#[test]
fn a_line_on_the_error_output_is_plain_text() {
    if std::env::var_os("AZCI_TEST_SAYS").is_some() {
        let name = "main\u{1b}]52;c;aGVsbG8=\u{7}\u{1b}[2A";
        eprintln!("said {name}: {}", 3);
        return;
    }
    let own = std::env::current_exe().unwrap();
    let out = std::process::Command::new(own).args(["--exact", "terminal::tests::a_line_on_the_error_output_is_plain_text", "--nocapture"]).env("AZCI_TEST_SAYS", "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("said main: 3\n") && !said.contains('\u{1b}'), "{said:?}");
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
