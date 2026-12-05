//! The reading of the search line and the commands an app registers.

use super::*;

const SPECS: [CommandSpec; 5] = [
    CommandSpec { name: "bold", tag: 1 },
    CommandSpec { name: "border", tag: 2 },
    CommandSpec { name: "fill", tag: 3 },
    CommandSpec { name: "fill colour", tag: 4 },
    CommandSpec { name: "heading", tag: 5 },
];

#[test]
fn a_line_is_a_search_unless_it_starts_with_a_slash() {
    assert_eq!(parse(""), Line::Empty);
    assert_eq!(parse("   "), Line::Empty);
    assert_eq!(parse("  budget "), Line::Search("budget"));
    assert_eq!(parse("a/b"), Line::Search("a/b"), "a slash inside a search is part of it");
    assert_eq!(parse("/bold"), Line::Command { name: "bold", args: "" });
    assert_eq!(parse("/ bold"), Line::Command { name: "bold", args: "" });
}

#[test]
fn typing_a_few_letters_offers_the_commands_that_start_with_them_in_the_order_they_were_registered() {
    let names = |typed: &str| complete(typed, &SPECS).iter().map(|s| s.name).collect::<Vec<_>>();
    assert_eq!(names("b"), ["bold", "border"]);
    assert_eq!(names("FILL"), ["fill", "fill colour"], "case aside");
    assert_eq!(names(""), ["bold", "border", "fill", "fill colour", "heading"], "nothing typed offers them all");
    assert!(names("x").is_empty());
}

/// The tag of the command `typed` stands for and its arguments.
fn found(typed: &str) -> Option<(usize, String)> {
    resolve(typed, &SPECS).map(|(spec, args)| (spec.tag, args.to_string()))
}

#[test]
fn the_longest_name_the_line_starts_with_is_the_command_and_the_rest_is_its_arguments() {
    let is = |tag: usize, args: &str| Some((tag, args.to_string()));
    assert_eq!(found("bold"), is(1, ""));
    assert_eq!(found("fill"), is(3, ""), "an exact name beats a longer one that starts with it");
    assert_eq!(found("fill colour red"), is(4, "red"), "a name with a space, then its argument");
    assert_eq!(found("heading 2"), is(5, "2"));
    assert_eq!(found("Bold"), is(1, ""), "case aside");
}

#[test]
fn a_prefix_is_the_command_only_when_it_is_the_only_one() {
    let tag = |typed: &str| found(typed).map(|(tag, _)| tag);
    assert_eq!(tag("head"), Some(5), "one command starts with it");
    assert_eq!(tag("bo"), None, "bold and border both start with it");
    assert_eq!(tag("zzz"), None);
    assert_eq!(tag(""), None, "nothing typed is no command");
}

#[test]
fn a_name_that_only_starts_a_longer_word_is_not_that_command() {
    assert_eq!(found("bolder"), None, "bolder is not bold with an argument");
}
