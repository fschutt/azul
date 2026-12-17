use azlin_start_mode::asks_for_help;

use crate::args::{usage, Args, SPEC};

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

/// Every switch that `Args::parse` takes for itself.
const OWN_FLAGS: [&str; 11] = [
    "--layout",
    "--home",
    "--downloads",
    "--drives",
    "--dialogs",
    "--form",
    "--cache-dir",
    "--open",
    "--token-url",
    "--profile",
    "--pick",
];

/// `-h` and `--help` ask for the usage wherever they stand, and the usage is what `start` prints on stdout.
#[test]
fn the_help_words_ask_for_the_usage_wherever_they_stand() {
    for case in [&["-h"][..], &["--help"], &["--layout", "list", "--help"], &["--screen", "home", "-h"]] {
        assert!(asks_for_help(&words(case)), "{case:?}");
    }
    let text = usage();
    assert!(text.contains("USAGE"), "{text}");
    assert!(text.contains("AzDrive"), "{text}");
}

/// A switch nobody knows and a switch without its value are errors (stderr, the code 2), not requests for the help.
#[test]
fn a_switch_nobody_knows_and_a_missing_value_are_errors_and_no_request_for_the_help() {
    for case in [&["--bogus"][..], &["--layout"], &["--home"], &["--size"], &["--pick", "--nonsense"]] {
        assert!(!asks_for_help(&words(case)), "{case:?}");
        assert!(Args::parse(case.iter().map(|w| w.to_string())).is_err(), "{case:?}");
    }
    let why = Args::parse(["--bogus".to_string()]).unwrap_err();
    assert!(why.starts_with("unknown option"), "{why}");
    let why = Args::parse(["--layout".to_string()]).unwrap_err();
    assert!(why.contains("--layout"), "{why}");
    assert!(!why.contains("USAGE"), "a missing value is said in one line: {why}");
}

/// The usage names the program, the kit's switches and every switch of AzDrive on a line of its own.
#[test]
fn the_usage_names_every_switch_of_azdrive_on_one_line_each() {
    let text = usage();
    assert!(text.starts_with(&azul_appkit::args::help(&SPEC)), "{text}");
    for flag in OWN_FLAGS {
        let lines: Vec<&str> = text.lines().filter(|l| l.trim_start().split_whitespace().next() == Some(flag)).collect();
        assert_eq!(lines.len(), 1, "{flag} on one line of the usage: {text}");
    }
    for flag in ["--screen", "--size", "--theme", "--mode", "--shot", "--sample", "--data-dir", "--help"] {
        assert!(text.contains(flag), "{flag} in the usage: {text}");
    }
}

/// Plain ASCII, no line over 260 characters, none of the words the help never uses, and no line that goes on in the next.
#[test]
fn the_usage_is_plain_ascii_in_lines_of_at_most_260_characters_without_the_words_the_help_never_uses() {
    let text = usage();
    assert!(text.is_ascii(), "{text}");
    assert!(text.lines().all(|l| l.len() <= 260), "{text}");
    let lower = text.to_lowercase();
    for banned in ["nothing", "it does not", "|---", "| ---"] {
        assert!(!lower.contains(banned), "{banned:?} in the usage: {text}");
    }
    assert!(!text.lines().any(|l| l.starts_with("                             ")), "a switch is one line, not a wrapped one: {text}");
}
