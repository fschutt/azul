use super::*;
use crate::model::{ExportFormat, DEFAULT_EXPORT_WIDTH};
use azul_appkit::args::DEFAULT_SHOT_DELAY_MS;

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

/// Every combination of the two facts, as (terminal, display).
const FACTS: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

#[test]
fn no_argument_follows_the_rule_of_the_start_mode_crate() {
    assert_eq!(start_of(&[], false, true), Action::Window(Vec::new()));
    assert_eq!(start_of(&[], true, true), Action::Help { reason: false }, "a person at a shell gets the help");
    assert_eq!(start_of(&[], true, false), Action::Help { reason: true }, "and reads why no window opens");
    assert_eq!(start_of(&[], false, false), Action::Help { reason: true });
}

#[test]
fn the_word_gui_opens_the_window_with_or_without_a_file_and_a_terminal() {
    for terminal in [false, true] {
        assert_eq!(start_of(&words(&["gui"]), terminal, true), Action::Window(Vec::new()));
        assert_eq!(start_of(&words(&["gui", "a.pdf"]), terminal, true), Action::Window(words(&["a.pdf"])));
        assert_eq!(
            start_of(&words(&["gui", "--size", "900x640", "a.pdf"]), terminal, true),
            Action::Window(words(&["--size", "900x640", "a.pdf"])),
            "the switches after gui reach the window"
        );
    }
}

#[test]
fn the_word_gui_without_a_display_is_the_error_and_not_a_window() {
    for terminal in [false, true] {
        assert_eq!(start_of(&words(&["gui"]), terminal, false), Action::NoWindow);
        assert_eq!(start_of(&words(&["gui", "a.pdf"]), terminal, false), Action::NoWindow);
    }
}

#[test]
fn a_bare_file_and_the_window_switches_open_the_window_as_they_always_did() {
    let cases: [&[&str]; 5] = [
        &["a.pdf"],
        &["--screen", "viewer", "a.pdf"],
        &["--size", "900x640"],
        &["--theme", "flora", "a.pdf"],
        &["--sample", "--data-dir", "d"],
    ];
    for case in cases {
        for (terminal, display) in FACTS {
            assert_eq!(start_of(&words(case), terminal, display), Action::Window(words(case)), "{case:?} {terminal} {display}");
        }
    }
}

#[test]
fn gui_later_in_the_arguments_is_a_word_of_the_window_like_any_other() {
    assert_eq!(start_of(&words(&["a.pdf", "gui"]), false, true), Action::Window(words(&["a.pdf", "gui"])));
}

#[test]
fn the_export_switches_write_a_page_whatever_the_machine_has() {
    for (terminal, display) in FACTS {
        let png = start_of(&words(&["--export-png", "o.png", "--page", "2", "in.pdf"]), terminal, display);
        match png {
            Action::Export(Ok(request)) => {
                assert_eq!(request.format, ExportFormat::Png);
                assert_eq!((request.out.as_str(), request.page, request.file.as_str()), ("o.png", 1, "in.pdf"));
                assert_eq!(request.width, DEFAULT_EXPORT_WIDTH);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            start_of(&words(&["--export-svg", "o.svg", "in.pdf"]), terminal, display),
            Action::Export(Ok(ExportRequest { format: ExportFormat::Svg, .. }))
        ));
        assert!(matches!(
            start_of(&words(&["--export-filled", "o.pdf", "--set", "a=b", "in.pdf"]), terminal, display),
            Action::Export(Ok(ExportRequest { format: ExportFormat::Filled, .. }))
        ));
    }
}

#[test]
fn a_malformed_export_is_the_message_of_the_parser() {
    for (terminal, display) in FACTS {
        match start_of(&words(&["--export-png", "o.png"]), terminal, display) {
            Action::Export(Err(why)) => assert!(why.starts_with("usage: AzPdf --export-png"), "{why}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn the_help_switches_print_the_help_on_every_machine_and_in_every_place() {
    let cases: [&[&str]; 5] = [&["-h"], &["--help"], &["--theme", "flat", "--help"], &["gui", "--help"], &["a.pdf", "-h"]];
    for case in cases {
        for (terminal, display) in FACTS {
            assert_eq!(start_of(&words(case), terminal, display), Action::Help { reason: false }, "{case:?} {terminal} {display}");
        }
    }
}

#[test]
fn the_short_help_says_the_window_word_and_lists_every_word_one_per_line() {
    let text = help_text(false);
    assert!(text.lines().any(|l| l == "AzPdf gui opens the window."), "{text}");
    for form in [
        "AzPdf --export-png OUT FILE",
        "AzPdf --export-svg OUT FILE",
        "AzPdf --export-filled OUT FILE",
        "AzPdf --screen NAME [FILE]",
        "AzPdf --size WxH [FILE]",
        "AzPdf --theme NAME [FILE]",
        "AzPdf gui FILE",
        "AzPdf --help",
    ] {
        let lines: Vec<&str> = text.lines().filter(|l| l.trim_start().starts_with(form)).collect();
        assert_eq!(lines.len(), 1, "{form} in one line of the help: {text}");
    }
    for word in ["--page N", "--width PX", "--set NAME=VALUE", "--mode NAME", "--language NAME", "--category NAME", "--shot PNG"] {
        assert_eq!(text.lines().filter(|l| l.trim_start().starts_with(word)).count(), 1, "{word}");
    }
    assert!(text.lines().all(|l| l.len() <= 80), "{text}");
    assert!(text.is_ascii());
}

#[test]
fn the_help_names_the_defaults_the_program_has() {
    let text = help_text(false);
    assert!(text.contains(&format!("({DEFAULT_EXPORT_WIDTH} by default)")), "{text}");
    assert!(text.contains(&format!("({DEFAULT_SHOT_DELAY_MS} by default)")), "{text}");
}

#[test]
fn the_help_states_what_the_program_does_in_positive_words() {
    // The reason line of azlin-start-mode ends the text with its own words; the help is what comes before it.
    let text = help_text(false).to_lowercase();
    for word in [" not ", "never", " no ", "nothing", "cannot", "without", "doesn't", "does not", "none"] {
        assert!(!text.contains(word), "{word:?} in the help: {text}");
    }
}

#[test]
fn the_reason_line_ends_the_help_only_when_asked_for() {
    let with = help_text(true);
    assert!(with.ends_with(NO_DISPLAY), "{with}");
    assert!(with.starts_with(&help_text(false)));
    assert!(!help_text(false).contains("DISPLAY"));
}
