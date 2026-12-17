use super::*;
use crate::model::{split_switches, Frame};
use crate::SPEC;

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

/// The usage is the kit's text, and then both switches of AzSetup, each on a line of its own.
#[test]
fn the_usage_is_the_kit_s_text_and_then_both_switches_of_azsetup_on_one_line_each() {
    let text = usage(&SPEC);
    assert!(text.starts_with(&help(&SPEC)), "{text}");
    assert!(text.lines().any(|l| l == OWN_HEADING), "{text}");
    for flag in ["--frame", "--step"] {
        let lines: Vec<&str> = text.lines().filter(|l| l.trim_start().split_whitespace().next() == Some(flag)).collect();
        assert_eq!(lines.len(), 1, "{flag} on one line of the usage: {text}");
    }
    for flag in ["--screen", "--size", "--theme", "--shot", "--data-dir", "--help"] {
        assert!(text.contains(flag), "{flag} in the usage: {text}");
    }
}

/// Every switch that `split_switches` takes out is in the usage, and the frames the usage names are the frames that parse.
#[test]
fn the_usage_names_the_switches_that_split_switches_takes_and_the_frames_that_parse() {
    let text = usage(&SPEC);
    for (flag, value) in [("--frame", "installer"), ("--frame", "rail"), ("--frame", "side"), ("--step", "3")] {
        assert!(text.contains(flag), "{flag}: {text}");
        let (own, rest) = split_switches(words(&[flag, value])).expect("the usage names it, so it parses");
        assert!(rest.is_empty(), "{flag} {value}: {rest:?}");
        assert!(flag != "--frame" || text.contains(value), "{value} in the usage: {text}");
        assert!(flag != "--step" || own.step == Some(3));
    }
    assert_eq!(split_switches(words(&["--frame", "rail"])).unwrap().0.frame, Frame::Rail);
}

/// Plain ASCII, no line over 260 characters (the line of `--frame` is the longest), and none of the words the help never uses.
#[test]
fn the_usage_is_plain_ascii_in_lines_of_at_most_260_characters_without_the_words_the_help_never_uses() {
    let text = usage(&SPEC);
    assert!(text.is_ascii(), "{text}");
    assert!(text.lines().all(|l| l.len() <= 260), "{text}");
    let lower = text.to_lowercase();
    for banned in ["nothing", "it does not", "|---", "| ---"] {
        assert!(!lower.contains(banned), "{banned:?} in the usage: {text}");
    }
    assert!(SPEC.summary.is_ascii() && SPEC.summary.len() <= 260);
}

/// A switch nobody knows and a switch without its value are errors (stderr, the code 2), never a request for the help.
#[test]
fn a_switch_nobody_knows_and_a_missing_value_are_errors_and_no_request_for_the_help() {
    for case in [&["--bogus"][..], &["--frame"], &["--step"], &["--frame", "round"], &["--step", "soon"]] {
        assert!(!azlin_start_mode::asks_for_help(&words(case)), "{case:?}");
    }
    assert!(split_switches(words(&["--frame"])).is_err());
    assert!(split_switches(words(&["--step", "soon"])).unwrap_err().starts_with("--step"));
    let (_, rest) = split_switches(words(&["--bogus"])).expect("the kit refuses it, not split_switches");
    let why = azul_appkit::AppArgs::parse(&SPEC, rest).expect_err("an unknown switch is an error");
    assert!(why.starts_with("unknown option"), "{why}");
}

/// The words that ask for the help are found next to AzSetup's own switches too.
#[test]
fn the_help_words_are_found_next_to_the_switches_of_azsetup() {
    for case in [&["--help"][..], &["-h"], &["--frame", "rail", "--help"], &["--step", "2", "-h"]] {
        assert!(azlin_start_mode::asks_for_help(&words(case)), "{case:?}");
    }
}
