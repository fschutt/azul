//! The commands of the band's search line and how a search walks the blocks.

use azul_appkit::command_line_rules::resolve;

use super::*;

fn blocks(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| (*t).to_string()).collect()
}

#[test]
fn every_command_has_its_own_name_and_a_tag_that_is_its_position_and_runs_something() {
    for (i, spec) in COMMANDS.iter().enumerate() {
        assert_eq!(spec.tag, i, "{}", spec.name);
        assert!(command_of(spec.tag).is_some(), "{}", spec.name);
        assert_eq!(spec.name, spec.name.to_lowercase());
        for other in &COMMANDS[i + 1..] {
            assert_ne!(spec.name, other.name);
        }
    }
    assert!(command_of(COMMANDS.len()).is_none());
}

#[test]
fn what_a_person_types_finds_the_command() {
    let run = |typed: &str| resolve(typed, &COMMANDS).and_then(|(spec, _)| command_of(spec.tag));
    assert_eq!(run("bold"), Some(Command::Quick(Quick::Bold)));
    assert_eq!(run("Heading 2"), Some(Command::kind(RichBlockKind::Heading(2))));
    assert_eq!(run("pages"), Some(Command::View(View::Pages)));
    assert_eq!(run("reflow"), Some(Command::View(View::Flow)));
    assert_eq!(run("undo"), Some(Command::Quick(Quick::Undo)));
    assert_eq!(run("sing"), None);
}

#[test]
fn a_search_finds_the_next_block_that_holds_the_text_case_aside_and_wraps_round() {
    let doc = blocks(&["Lake Sorrel weekend", "We leave on Friday", "Pack a towel", "The lake is cold"]);
    assert_eq!(next_block_with(&doc, "lake", 0), Some(0));
    assert_eq!(next_block_with(&doc, "lake", 1), Some(3), "from the block after the last find");
    assert_eq!(next_block_with(&doc, "lake", 4), Some(0), "past the end it wraps to the first");
    assert_eq!(next_block_with(&doc, "TOWEL", 0), Some(2));
    assert_eq!(next_block_with(&doc, "boat", 0), None);
}

#[test]
fn an_empty_search_and_an_empty_document_find_nothing() {
    assert_eq!(next_block_with(&blocks(&["a"]), "  ", 0), None);
    assert_eq!(next_block_with(&[], "a", 0), None);
}
