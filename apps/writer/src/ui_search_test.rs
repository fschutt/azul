//! The commands of the band's bar and how a search walks the blocks.

use azul_appkit::command_bar_rules::check;

use super::*;

fn blocks(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| (*t).to_string()).collect()
}

#[test]
fn every_command_runs_something_and_the_apps_own_have_their_position() {
    for command in &COMMANDS {
        assert!(command_of(command.action).is_some(), "{}", command.name);
    }
    let own: Vec<usize> = COMMANDS.iter().map(|command| command.action).filter(|action| Quick::of_command(*action).is_none()).collect();
    assert_eq!(own, (0..own.len()).collect::<Vec<_>>());
    assert!(command_of(own.len()).is_none());
}

#[test]
fn the_table_has_no_problem_the_kit_knows_of() {
    assert_eq!(check(&COMMANDS), Vec::<String>::new());
}

#[test]
fn a_name_finds_the_command() {
    let run = |typed: &str| COMMANDS.iter().find(|c| c.name == typed).and_then(|c| command_of(c.action));
    assert_eq!(run("bold"), Some(Command::Quick(Quick::Bold)));
    assert_eq!(run("heading 2"), Some(Command::Quick(Quick::Heading2)));
    assert_eq!(run("pages"), Some(Command::View(View::Pages)));
    assert_eq!(run("word count"), Some(Command::WordCount), "the count of pages and words is there on demand");
    assert_eq!(run("collaboration"), Some(Command::ToggleCollab), "collaboration is switched with a command: the rows carry no invitation");
    assert_eq!(run("reflow"), Some(Command::View(View::Flow)));
    assert_eq!(run("undo"), Some(Command::Quick(Quick::Undo)));
    assert_eq!(run("sing"), None);
}

#[test]
fn a_search_finds_the_blocks_that_hold_the_text_case_aside_in_the_order_of_the_document() {
    let doc = blocks(&["Lake Sorrel weekend", "We leave on Friday", "Pack a towel", "The lake is cold"]);
    assert_eq!(matching_blocks(&doc, "lake"), vec![0, 3]);
    assert_eq!(matching_blocks(&doc, "TOWEL"), vec![2]);
    assert!(matching_blocks(&doc, "boat").is_empty());
}

#[test]
fn an_empty_search_and_an_empty_document_find_nothing() {
    assert!(matching_blocks(&blocks(&["a"]), "  ").is_empty());
    assert!(matching_blocks(&[], "a").is_empty());
}
