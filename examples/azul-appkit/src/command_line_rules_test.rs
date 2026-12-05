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

#[test]
fn the_longest_name_the_line_starts_with_is_the_command_and_the_rest_is_its_arguments() {
    let found = |typed: &str| resolve(typed, &SPECS).map(|(spec, args)| (spec.tag, args));
    assert_eq!(found("bold"), Some((1, "")));
    assert_eq!(found("fill"), Some((3, "")), "an exact name beats a longer one that starts with it");
    assert_eq!(found("fill colour red"), Some((4, "red")), "a name with a space, then its argument");
    assert_eq!(found("heading 2"), Some((5, "2")));
    assert_eq!(found("Bold"), Some((1, "")), "case aside");
}

#[test]
fn a_prefix_is_the_command_only_when_it_is_the_only_one() {
    let found = |typed: &str| resolve(typed, &SPECS).map(|(spec, _)| spec.tag);
    assert_eq!(found("head"), Some(5), "one command starts with it");
    assert_eq!(found("bo"), None, "bold and border both start with it");
    assert_eq!(found("zzz"), None);
    assert_eq!(found(""), None, "nothing typed is no command");
}

#[test]
fn a_name_that_only_starts_a_longer_word_is_not_that_command() {
    assert_eq!(resolve("bolder", &SPECS).map(|(spec, _)| spec.tag), None, "bolder is not bold with an argument");
}
