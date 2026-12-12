//! The calculator's look helpers that need no window: the block of text.

use super::*;

#[test]
fn a_block_of_text_is_a_div_that_holds_its_words_in_a_span() {
    // a div whose only child is text says nothing about what the text is (the engine's `div-as-text` lint names it): the words are a span's
    let block = text_div("7");
    assert!(!block.root.is_text_node(), "the block is the box that lays out, not the text");
    let children = block.children.as_ref();
    assert_eq!(children.len(), 1, "one span holds the words");
    assert!(!children[0].root.is_text_node(), "the span is an element");
    let words = children[0].children.as_ref();
    assert_eq!(words.len(), 1);
    assert!(words[0].root.is_text_node(), "the words are the text node");
}

#[test]
fn the_text_comes_from_a_str_a_string_or_an_azstring() {
    for block in [text_div("x"), text_div(String::from("x")), text_div(AzString::from("x"))] {
        assert_eq!(block.children.as_ref().len(), 1);
    }
}
