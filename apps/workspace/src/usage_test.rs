use super::*;
use crate::model::{entry, split_switches};
use crate::wish::Wish;
use crate::{ABOUT, SPEC};

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

/// The words that turn a sentence of the help into a statement of what the program lacks. A flag such as `--no-check` is one word.
static NEGATIVE: [&str; 14] = [
    "not", "no", "never", "nothing", "neither", "nor", "without", "cannot", "can't", "doesn't", "don't", "didn't", "isn't", "won't",
];

fn negative_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '_' | '-'))
        .map(str::to_lowercase)
        .filter(|word| NEGATIVE.contains(&word.as_str()))
        .collect()
}

/// The usage is the kit's text, and then the table of AzWorkspace's own switches, each on a line of its own.
#[test]
fn the_usage_is_the_kit_s_text_and_then_the_table_of_the_own_switches_one_on_each_line() {
    let text = usage(&SPEC);
    assert!(text.starts_with(&help(&SPEC)), "{text}");
    assert!(text.lines().any(|l| l == OWN_HEADING), "{text}");
    for switch in OWN_SWITCHES.iter() {
        let lines: Vec<&str> = text.lines().filter(|l| l.trim_start().split_whitespace().next() == Some(switch.flag)).collect();
        assert_eq!(lines.len(), 1, "{} on one line of the usage: {text}", switch.flag);
        assert!(lines[0].contains(switch.help), "{}", lines[0]);
    }
    for flag in ["--screen", "--size", "--theme", "--shot", "--data-dir", "--help"] {
        assert!(text.contains(flag), "{flag} in the usage: {text}");
    }
}

/// Every switch of the table is taken out of the arguments by `split_switches`, and the key in the help of `--apply` is the key of an app.
#[test]
fn every_switch_of_the_table_is_one_that_split_switches_takes() {
    for switch in OWN_SWITCHES.iter() {
        let value = match switch.value {
            "<APP>" => "azwriter",
            "<FOLDER>" => ".",
            other => panic!("{}: a value for {other} belongs here", switch.flag),
        };
        let (wish, rest) = split_switches(words(&[switch.flag, value])).expect("the usage names it, so it parses");
        assert_ne!(wish, Wish::Window, "{}", switch.flag);
        assert!(rest.is_empty(), "{rest:?}");
    }
    assert!(entry("azwriter").is_some(), "the key the usage gives as an example is the key of an app");
    let (wish, rest) = split_switches(words(&["--apply=azwriter", "--size", "800x600"])).expect("both forms");
    assert_eq!((wish, rest), (Wish::Update("azwriter".to_string()), words(&["--size", "800x600"])));
}

/// The help says what the program does: plain ASCII, no line over 260 characters, no negative word, no table of markdown.
#[test]
fn the_help_says_what_azworkspace_does_in_plain_ascii_lines_of_at_most_260_characters() {
    let text = usage(&SPEC);
    assert!(text.is_ascii(), "{text}");
    assert!(text.lines().all(|l| l.len() <= 260), "{text}");
    assert!(!text.contains("|---") && !text.contains("| ---"), "{text}");
    let mut texts: Vec<(String, String)> = vec![("the usage".to_string(), text), ("the summary under the name".to_string(), SPEC.summary.to_string())];
    texts.push(("the summary of the About box".to_string(), ABOUT.summary.to_string()));
    for switch in OWN_SWITCHES.iter() {
        texts.push((switch.flag.to_string(), switch.help.to_string()));
    }
    for (name, text) in &texts {
        assert!(!text.to_lowercase().contains("it does not"), "{name}: {text}");
        assert_eq!(negative_words(text), Vec::<String>::new(), "{name}: {text}");
    }
    assert!(SPEC.summary.is_ascii() && SPEC.summary.len() <= 260);
}

/// The negative-word reader finds what it is meant to find.
#[test]
fn the_negative_word_reader_finds_what_it_is_meant_to_find() {
    assert_eq!(negative_words("It does not run, and nothing is left."), words(&["not", "nothing"]));
    assert_eq!(negative_words("Runs without a node. Never asks."), words(&["without", "never"]));
    assert!(negative_words("Installs the update with --no-check and not_encrypted drives.").is_empty());
    assert!(negative_words("A note about nodes and a norm.").is_empty());
}

/// A switch nobody knows and a switch without its value are errors (stderr, the code 2), never a request for the help.
#[test]
fn a_switch_nobody_knows_and_a_missing_value_are_errors_and_no_request_for_the_help() {
    for case in [&["--bogus"][..], &["--apply"], &["--apply", "nobody"], &["--deploy"], &["--size"]] {
        assert!(!azlin_start_mode::asks_for_help(&words(case)), "{case:?}");
    }
    assert!(split_switches(words(&["--apply"])).unwrap_err().starts_with("--apply needs"));
    assert!(split_switches(words(&["--apply", "nobody"])).unwrap_err().starts_with("--apply:"));
    assert!(split_switches(words(&["--deploy"])).unwrap_err().starts_with("--deploy needs"));
    let (_, rest) = split_switches(words(&["--bogus"])).expect("the kit refuses it, not split_switches");
    let why = azul_appkit::AppArgs::parse(&SPEC, rest).expect_err("an unknown switch is an error");
    assert!(why.starts_with("unknown option"), "{why}");
}

/// The words that ask for the help are found next to the switch of AzWorkspace too.
#[test]
fn the_help_words_are_found_next_to_the_switch_of_azworkspace() {
    for case in [&["--help"][..], &["-h"], &["--apply", "azwriter", "--help"], &["--screen", "apps", "-h"]] {
        assert!(azlin_start_mode::asks_for_help(&words(case)), "{case:?}");
    }
}
