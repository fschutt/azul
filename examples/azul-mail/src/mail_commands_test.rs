//! The "/" commands of the search line: what a line is, which commands there are.

use super::*;

#[test]
fn a_line_is_nothing_a_search_or_a_command() {
    assert_eq!(parse(""), Line::Empty);
    assert_eq!(parse("   "), Line::Empty);
    assert_eq!(parse("garden"), Line::Search("garden"));
    assert_eq!(parse("  garden  "), Line::Search("garden"));
    assert_eq!(parse("a / b"), Line::Search("a / b"), "a slash inside is text");
    assert_eq!(parse("/reply"), Line::Command { name: "reply", args: "" });
    assert_eq!(parse("  /archive  "), Line::Command { name: "archive", args: "" });
    assert_eq!(parse("/ reply all"), Line::Command { name: "reply all", args: "" });
}

#[test]
fn a_lone_slash_is_a_command_with_no_name_yet() {
    assert_eq!(parse("/"), Line::Command { name: "", args: "" });
}

#[test]
fn every_command_has_a_lower_case_name_and_no_two_share_one() {
    let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
    for name in &names {
        assert!(!name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == ' '), "{name}");
        assert_eq!(name.trim(), *name, "{name}");
    }
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), COMMANDS.len());
}

#[test]
fn a_name_finds_its_command_in_any_case() {
    assert_eq!(resolve("reply").map(|(c, _)| c.outcome), Some(Outcome::Do(Action::Reply)));
    assert_eq!(resolve("Reply All").map(|(c, _)| c.outcome), Some(Outcome::Do(Action::ReplyAll)));
    assert_eq!(resolve("  ARCHIVE ").map(|(c, _)| c.outcome), Some(Outcome::Do(Action::Archive)));
    assert!(resolve("replies").is_none());
    assert!(resolve("").is_none());
}

#[test]
fn the_longest_name_wins_and_the_rest_is_the_argument() {
    let (command, args) = resolve("reply all now").expect("reply all");
    assert_eq!(command.name, "reply all");
    assert_eq!(args, "now");
    let (command, args) = resolve("reply to ben").expect("reply");
    assert_eq!(command.name, "reply");
    assert_eq!(args, "to ben");
}

#[test]
fn a_start_that_fits_one_command_runs_it() {
    assert_eq!(resolve("arch").map(|(c, _)| c.name), Some("archive"));
    assert_eq!(resolve("rep").map(|(c, _)| c.name), None, "reply and reply all both start so");
    assert_eq!(resolve("z").map(|(c, _)| c.name), None);
}

#[test]
fn a_name_ends_at_a_space_not_inside_a_word() {
    assert_eq!(after_name("replying", "reply"), None);
    assert_eq!(after_name("reply ", "reply"), Some(" "));
    assert_eq!(after_name("REPLY", "reply"), Some(""));
    assert_eq!(after_name("rep", "reply"), None);
    assert_eq!(after_name("\u{e9}clair", "e"), None, "a cut inside a character is no match");
}

#[test]
fn tab_completes_a_prefix_in_the_tables_order() {
    let names = |typed: &str| complete(typed).iter().map(|c| c.name).collect::<Vec<_>>();
    assert_eq!(names("re"), vec!["reply", "reply all", "read"]);
    assert_eq!(names("REPLY "), vec!["reply", "reply all"]);
    assert_eq!(names("reply a"), vec!["reply all"]);
    assert_eq!(names("z"), Vec::<&str>::new());
    assert_eq!(complete("").len(), COMMANDS.len());
}
