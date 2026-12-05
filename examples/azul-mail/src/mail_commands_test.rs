//! The "/" commands of the search line: what a line is, which commands there are.

use super::*;

#[test]
fn a_line_is_nothing_a_search_or_a_command() {
    assert_eq!(classify(""), Line::Empty);
    assert_eq!(classify("   "), Line::Empty);
    assert_eq!(classify("garden"), Line::Search("garden"));
    assert_eq!(classify("a / b"), Line::Search("a / b"), "a slash inside is text");
    assert_eq!(classify("/reply"), Line::Command { name: "reply", args: "" });
    assert_eq!(classify("  /archive  "), Line::Command { name: "archive", args: "" });
    assert_eq!(classify("/move  Work / Projects "), Line::Command { name: "move", args: "Work / Projects" });
}

#[test]
fn a_lone_slash_is_a_command_with_no_name_yet() {
    assert_eq!(classify("/"), Line::Command { name: "", args: "" });
}

#[test]
fn every_command_has_a_lower_case_name_and_no_two_share_one() {
    let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
    for name in &names {
        assert!(!name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{name}");
    }
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), COMMANDS.len());
}

#[test]
fn a_name_finds_its_command_in_any_case() {
    assert_eq!(find("reply").map(|c| c.outcome), Some(Outcome::Do(Action::Reply)));
    assert_eq!(find("Reply-All").map(|c| c.outcome), Some(Outcome::Do(Action::ReplyAll)));
    assert!(find("replies").is_none());
    assert!(find("").is_none());
}

#[test]
fn tab_completes_a_prefix_in_the_tables_order() {
    assert_eq!(complete("re"), vec!["reply", "reply-all", "read"]);
    assert_eq!(complete("REPLY-"), vec!["reply-all"]);
    assert_eq!(complete("z"), Vec::<&str>::new());
    assert_eq!(complete("").len(), COMMANDS.len());
}
