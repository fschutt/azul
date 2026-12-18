//! The help of `azci cache`: it lists the commands that the dispatch has, in the order of use; its examples run through the argument
//! parser as they stand; and a flag that was retired names the command that took its effect.

use super::*;
use crate::cache_store::{self, Verb};

fn words(example: &str) -> (String, Vec<String>) {
    let text = example.strip_prefix("azci cache ").unwrap_or_else(|| panic!("an example starts with azci cache: {example}"));
    let mut all = text.split_whitespace().map(str::to_string);
    let name = all.next().unwrap();
    (name, all.collect())
}

/// Every example the help shows: those of each command and the one under each group.
fn examples() -> Vec<&'static str> {
    let mut all: Vec<&'static str> = COMMANDS.iter().flat_map(|c| c.examples.iter().map(|(_, example)| *example)).collect();
    all.extend(GROUPS.iter().map(|(_, _, example, _)| *example));
    all
}

/// Every line of every help text: the overview and the help of each command.
fn help_lines() -> Vec<String> {
    let mut lines = overview();
    for command in COMMANDS.iter() {
        lines.extend(command_help(command));
    }
    lines
}

#[test]
fn the_overview_is_short_lists_every_command_once_in_the_order_of_use_and_has_an_example_for_each_group() {
    let lines = overview();
    assert!(lines.len() <= 31, "{} lines", lines.len());
    // a command line begins with `azci cache NAME` and has its sentence after it; an example line begins with `azci cache` and a flag
    let listed: Vec<String> = lines.iter().filter(|l| l.starts_with("azci cache ") && !l.contains("  Example: ")).map(|l| l.split_whitespace().nth(2).unwrap().to_string()).collect();
    let table: Vec<String> = COMMANDS.iter().map(|c| c.name.to_string()).collect();
    assert_eq!(listed, table, "the overview lists the commands of the table, once each, in the order of use");
    assert_eq!(lines.iter().filter(|l| l.contains("Example: ")).count(), GROUPS.len());
    for (title, ..) in GROUPS.iter() {
        assert!(lines.iter().any(|l| l == title), "{title}");
    }
    // the order the owner asked for: look first, then the database is set up, then entries go in and come out
    let at = |name: &str| table.iter().position(|n| n == name).unwrap();
    assert!(at("stats") < at("summary") && at("summary") < at("env") && at("env") < at("init-schema") && at("init-schema") < at("set-capacity"));
    assert!(at("set-capacity") < at("set-pool-list") && at("set-pool-list") < at("pool-key") && at("pool-list") < at("store") && at("store") < at("evict"));
    assert!(at("evict") < at("purge"));
}

#[test]
fn a_help_line_holds_one_command_and_no_shorthand() {
    let lines = help_lines();
    for line in &lines {
        assert!(line.is_ascii() && line.len() <= 260, "{line}");
        // one command for each line: `azci cache` starts a command once
        assert!(line.matches("azci cache ").count() <= 1, "two commands in one line: {line}");
        // no shorthand that merges commands or forms
        let plain = line.replace("libsql://", "");
        assert!(!plain.contains(" | ") && !plain.contains('|') && !plain.contains('/'), "a bar or a slash: {line}");
        assert!(!plain.contains("...") && !plain.contains('[') && !plain.contains(']') && !plain.to_lowercase().contains("and so on"), "shorthand: {line}");
        assert!(!plain.to_lowercase().contains("nothing"), "{line}");
    }
    // the lines that show a command begin with `azci `: the commands of the overview, each usage form, each example
    for command in COMMANDS.iter() {
        let help = command_help(command);
        let at = |marker: &str| help.iter().position(|l| l == marker).unwrap();
        let (forms, flags, examples) = (at("usage, one line for each form:"), at("flags, in the order of use:"), at("examples:"));
        assert_eq!(flags - forms - 1, command.usages.len(), "{}", command.name);
        for line in &help[forms + 1..flags] {
            assert!(line.starts_with(&format!("azci cache {}", command.name)), "{line}");
        }
        let shown = &help[examples + 1..];
        assert_eq!(shown.len(), 2 * command.examples.len());
        for pair in shown.chunks(2) {
            assert!(pair[0].starts_with("# ") && pair[1].starts_with("azci cache "), "{pair:?}");
        }
    }
    for line in overview() {
        let first = line.chars().next().unwrap();
        // a heading, a command, an example, or the last sentence: none is a list of commands
        assert!(first.is_ascii_uppercase() || line.starts_with("azci cache "), "{line}");
    }
}

#[test]
fn the_dispatch_of_cache_cmd_and_the_table_name_the_same_commands() {
    let source = include_str!("cache_cmd.rs");
    let start = source.find("fn dispatch(").expect("the dispatch");
    let body = &source[start..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let mut arms: Vec<String> = body
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let rest = l.strip_prefix('"')?;
            let (name, after) = rest.split_once('"')?;
            after.trim_start().starts_with("=>").then(|| name.to_string())
        })
        .collect();
    let mut table: Vec<String> = COMMANDS.iter().map(|c| c.name.to_string()).collect();
    arms.sort();
    table.sort();
    assert_eq!(arms, table, "a command of the dispatch is in the help and the other way round");
    // the commands of cache_store are the ones with a verb
    for verb in Verb::ALL {
        assert!(find(verb.word()).is_some(), "{}", verb.word());
    }
    let with_verb: Vec<&str> = COMMANDS.iter().filter(|c| Verb::of(c.name).is_some()).map(|c| c.name).collect();
    assert_eq!(with_verb.len(), Verb::ALL.len());
}

#[test]
fn every_example_of_the_help_goes_through_the_argument_parser_and_sends_no_request() {
    for example in examples() {
        let (name, rest) = words(example);
        validate(&name, &rest).unwrap_or_else(|why| panic!("{example}: {why}"));
        if let Some(verb) = Verb::of(&name) {
            // the parser of the commands that talk to a database: it reads no file and opens no connection
            cache_store::parse_only(verb, &rest).unwrap_or_else(|why| panic!("{example}: {why}"));
        }
    }
}

/// Whether a line of the help starts with the whole flag `shown` (a flag that only begins with the same letters is another flag).
fn shows_flag(line: &str, shown: &str) -> bool {
    line.trim_start().strip_prefix(shown).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

#[test]
fn a_flag_that_begins_like_another_is_not_counted_as_the_other() {
    assert!(shows_flag("  --all         every entry of the pool", "--all"));
    assert!(!shows_flag("  --all-hosts   copy the entries made for another target", "--all"));
    assert!(shows_flag("  --workers N   entries fetched at a time", "--workers N"));
    let pull = find("pull").unwrap();
    let lines = command_help(pull);
    assert_eq!(lines.iter().filter(|l| shows_flag(l, "--all")).count(), 1);
    assert_eq!(lines.iter().filter(|l| shows_flag(l, "--all-hosts")).count(), 1);
}

#[test]
fn the_help_of_a_command_has_its_sentence_its_usage_its_flags_and_examples_and_no_file_name_or_token() {
    for command in COMMANDS.iter() {
        let lines = command_help(command);
        assert_eq!(lines[0], command.sentence);
        assert!(lines[1] == "usage, one line for each form:" && lines[2].starts_with(&format!("azci cache {}", command.name)), "{}", lines[2]);
        assert!(lines.iter().any(|l| l == "examples:") && lines.iter().any(|l| l == "flags, in the order of use:"));
        assert!(!command.examples.is_empty(), "{}", command.name);
        assert!(command.sentence.ends_with('.') && !command.sentence.contains('\n'), "{}", command.sentence);
        // each flag of the command is in its help once, with its value named
        for f in command.all_flags() {
            let shown = if f.value.is_empty() { f.name.to_string() } else { format!("{} {}", f.name, f.value) };
            assert_eq!(lines.iter().filter(|l| shows_flag(l, &shown)).count(), 1, "{} {shown}", command.name);
        }
    }
    // a database is given by --url and --token, whichever database it is, and --token - is the way that the help recommends
    for name in ["init-schema", "init-hits-db", "set-capacity", "set-pool-list", "store", "evict", "remove-entries"] {
        let command = find(name).unwrap();
        assert!(command.flag("--url").is_some() && command.flag("--token").is_some(), "{name}");
        assert!(command.usages.iter().all(|u| u.contains("--url URL --token -")), "{name}: {:?}", command.usages);
    }
    assert!(REMOTE_FLAGS[1].text.contains("--token - reads it from standard input") && REMOTE_FLAGS[1].text.contains("better way"));
    // only evict works on two databases
    for command in COMMANDS.iter() {
        assert_eq!(command.flag("--hits-url").is_some(), command.name == "evict", "{}", command.name);
        assert_eq!(command.flag("--hits-token").is_some(), command.name == "evict", "{}", command.name);
    }
    // the examples name placeholders, never a file of the owner
    for example in examples() {
        assert!(!example.contains(".txt") && !example.contains("Downloads") && !example.contains("wasix"), "{example}");
    }
}

/// The words that turn a sentence into a statement of what a tool does not do.
const NEGATIONS: [&str; 11] = ["not", "no", "never", "cannot", "can't", "don't", "doesn't", "without", "nothing", "neither", "nor"];

fn negations(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !(c.is_ascii_alphabetic() || c == '\'')).filter(|w| NEGATIONS.contains(w)).map(str::to_string).collect()
}

#[test]
fn the_help_says_what_the_commands_do_and_no_text_says_what_they_do_not() {
    assert_eq!(negations("It does not run, and nobody never asks."), ["not", "never"], "the scan finds a negation");
    let mut texts: Vec<String> = help_lines();
    texts.extend(RETIRED.iter().map(|(_, instead)| instead.to_string()));
    for command in COMMANDS.iter() {
        texts.push(command.sentence.to_string());
        texts.extend(command.all_flags().iter().map(|f| f.text.to_string()));
        texts.extend(command.examples.iter().map(|(comment, _)| comment.to_string()));
    }
    texts.extend(GROUPS.iter().flat_map(|(title, _, _, about)| [title.to_string(), about.to_string()]));
    assert!(texts.len() > 150, "{}", texts.len());
    for text in texts {
        let found = negations(&text);
        assert!(found.is_empty(), "a text of the help says what a command does not do ({found:?}): {text}");
        assert!(text.is_ascii(), "{text}");
    }
}

#[test]
fn a_flag_that_was_retired_gives_a_one_line_error_that_names_the_command_to_use() {
    let cases = [
        ("store", "--schema", "azci cache init-schema"),
        ("store", "--hits-schema", "azci cache init-hits-db"),
        ("store", "--max-bytes", "azci cache set-capacity"),
        ("store", "--pool-list", "azci cache set-pool-list"),
        ("store", "--quorum", "azci cache set-pool-list FILE --quorum N"),
        ("store", "--evict", "azci cache evict"),
        ("store", "--remove", "azci cache remove-entries"),
        ("store", "--url-file", "--url URL"),
        ("store", "--token-file", "--token TOKEN"),
        ("evict", "--hits-url-file", "--hits-url URL"),
        ("evict", "--hits-token-file", "--hits-token TOKEN"),
        ("init-schema", "--url-file", "--url URL"),
        ("set-capacity", "--token-file", "--token - reads it from standard input"),
    ];
    for (command, flag, instead) in cases {
        let args = vec![flag.to_string(), "x".to_string()];
        let why = validate(command, &args).unwrap_err();
        assert!(!why.contains('\n') && why.contains(instead) && why.contains(flag), "{command} {flag}: {why}");
        // the table of the retired flags has the flag, and the real parser says the same
        assert!(RETIRED.iter().any(|(name, _)| *name == flag));
        if let Some(verb) = Verb::of(command) {
            let parsed = cache_store::parse_only(verb, &args).unwrap_err();
            assert!(parsed.contains(instead), "{command} {flag}: {parsed}");
        }
    }
    // the same flag is a flag of the command that has it now
    assert!(validate("set-pool-list", &["POOLLIST".to_string(), "--quorum".to_string(), "2".to_string()]).is_ok());
    assert!(validate("evict", &["--hits-url".to_string(), "libsql://NAME.turso.io".to_string()]).is_ok());
}

#[test]
fn the_arguments_of_a_command_are_checked_against_its_row() {
    let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    assert!(validate("nonsense", &[]).unwrap_err().contains("not a command"));
    let why = validate("stats", &args(&["--nonsense"])).unwrap_err();
    assert!(why.contains("--nonsense: not a flag of azci cache stats") && why.contains("usage, one line for each form:\nazci cache stats"), "{why}");
    assert!(validate("stats", &args(&["--crates"])).unwrap_err().contains("--crates needs a value"));
    assert!(validate("stats", &args(&["--crates", "3", "--json", "--dir", "D"])).is_ok());
    assert!(validate("set-capacity", &[]).unwrap_err().contains("0 words where 1 to 1"));
    assert!(validate("set-capacity", &args(&["1", "2"])).unwrap_err().contains("2 words where 1 to 1"));
    assert!(validate("sync", &args(&["node", "--pull"])).is_ok());
    assert!(validate("purge", &args(&["--yes"])).is_ok());
    assert!(validate("init-schema", &args(&["--url", "U", "--token", "-"])).is_ok());
    // a command that talks to one database has no flag for a second one
    assert!(validate("store", &args(&["--hits-url", "U"])).is_err());
    assert!(validate("init-hits-db", &args(&["--hits-url", "U"])).is_err());
}
