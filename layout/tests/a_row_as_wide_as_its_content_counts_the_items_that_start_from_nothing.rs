//! A row that is not stretched is as wide as its content: its max-content width where there is room for it, else what is
//! left, and never less than its min-content (CSS Sizing 3, fit-content). An item with `flex: 1 1 0px` counted nothing:
//! the overview of AzWorkspace said "One", "Needs", "No" where a sentence stood.

use azul_core::{dom::DomId, geom::LogicalRect};
use azul_layout::{solver3::display_list::DisplayListItem, window::LayoutWindow};

use crate::table_markup::{body, node, rect};

fn card(width: u32, row: &str, words: &str) -> LayoutWindow {
    body(&format!(
        "<div style=\"display: flex; flex-direction: column; align-items: flex-start; width: {width}px\">\
         <div id=\"row\" style=\"display: flex; flex-direction: row; align-items: center; gap: 8px; {row}\">\
         <div id=\"dot\" style=\"width: 10px; height: 10px; flex-shrink: 0\"></div>\
         <div id=\"words\" style=\"flex-grow: 1; flex-shrink: 1; flex-basis: 0px; min-width: 0px\">{words}</div>\
         </div></div>"
    ))
}

/// The words as they stand where nothing wraps.
fn free(words: &str) -> LogicalRect {
    let lw = body(&format!("<div style=\"display: flex\"><div id=\"words\" style=\"white-space: nowrap\">{words}</div></div>"));
    rect(&lw, "words")
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

const WORDS: &str = "One server does not answer";

#[test]
fn the_words_stand_on_one_line_where_there_is_room() {
    let free = free(WORDS).size;
    for row in ["", "min-width: 0px;", "flex-wrap: wrap;"] {
        let lw = card(600, row, WORDS);
        let (words, all) = (rect(&lw, "words").size, rect(&lw, "row").size);
        assert!(near(words.width, free.width) && near(words.height, free.height), "{row:?}: {words:?}, free {free:?}");
        assert!(near(all.width, free.width + 18.0), "{row:?}: the row is as wide as what is in it: {all:?}");
    }
}

#[test]
fn a_row_with_less_room_takes_what_is_left_and_a_longest_width_holds() {
    let free = free(WORDS).size;
    let left = (free.width * 0.7).round();
    let lw = card(left as u32, "", WORDS);
    let (words, all) = (rect(&lw, "words").size, rect(&lw, "row").size);
    assert!(near(all.width, left), "{all:?} of {left}");
    assert!(words.height > free.height * 1.5, "the words wrap: {words:?}");
    let lw = card(600, &format!("max-width: {left}px;"), WORDS);
    assert!(near(rect(&lw, "row").size.width, left), "max-width: {:?}", rect(&lw, "row"));
}

/// The row's own margins are part of the room: with them the row ends where the column ends.
#[test]
fn the_margins_of_the_row_are_taken_from_the_room() {
    let words = WORDS.repeat(6);
    let lw = card(360, "margin: 0px 12px;", &words);
    assert!(near(rect(&lw, "row").size.width, 336.0), "{:?}", rect(&lw, "row"));
}

/// Items that start wider than their content stay beside each other in a row that wraps, as they did.
#[test]
fn a_row_of_cards_that_start_wider_than_their_content_does_not_fall_apart() {
    let card = |id: &str| {
        format!("<div id=\"{id}\" style=\"flex-grow: 1; flex-shrink: 1; flex-basis: 260px\"><div style=\"width: 150px; height: 20px\"></div></div>")
    };
    let lw = body(&format!(
        "<div style=\"display: flex; flex-direction: column; align-items: flex-start; width: 790px\">\
         <div style=\"display: flex; flex-direction: row; flex-wrap: wrap\">{}{}{}</div></div>",
        card("a"), card("b"), card("c")
    ));
    let (a, c) = (rect(&lw, "a"), rect(&lw, "c"));
    assert!(near(a.origin.y, c.origin.y) && near(a.size.width, 260.0), "{a:?}, {c:?}");
}

/// A box of no width shows every line of the text in it, each a word that stands out of it.
#[test]
fn a_box_of_no_width_shows_all_its_lines() {
    let lw = body("<div id=\"none\" style=\"width: 0px\">One server runs</div>");
    let _ = node(&lw, "none");
    let glyphs: usize = lw.layout_results[&DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .map(|item| match item {
            DisplayListItem::Text { glyphs, .. } => glyphs.len(),
            _ => 0,
        })
        .sum();
    assert!(glyphs >= "Oneserverruns".len(), "{glyphs} glyphs are drawn");
}

/// A label that ends in an ellipsis where it has no room, in a row as wide as its content.
const LABEL: &str = "flex-grow: 1; flex-shrink: 1; flex-basis: 0px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis";

fn labelled(around: &str) -> LayoutWindow {
    body(&format!(
        "<div style=\"display: flex; {around}\"><div id=\"row\" style=\"display: flex; flex-direction: row; gap: 8px\">\
         <div style=\"width: 10px; height: 10px; flex-shrink: 0\"></div><div id=\"words\" style=\"{LABEL}\">{WORDS}</div>\
         </div></div>"
    ))
}

/// What a box does with content that does not fit says nothing about how wide the content is: a clipped label counts its
/// words. It counted nothing, and the row showed the dot and an ellipsis.
#[test]
fn a_clipped_label_stands_whole_where_there_is_room() {
    let free = free(WORDS).size;
    for around in [
        "flex-direction: column; align-items: flex-start; width: 600px",
        "flex-direction: row; align-items: flex-start; width: 600px",
        "flex-direction: row; justify-content: center; width: 600px",
    ] {
        let lw = labelled(around);
        let (words, all) = (rect(&lw, "words").size, rect(&lw, "row").size);
        assert!(near(words.width, free.width), "{around:?}: the label is {words:?}, its words {free:?}");
        assert!(near(all.width, free.width + 18.0), "{around:?}: the row is {all:?}");
    }
}

/// With less room the row takes what is left and the label gives way, on one line.
#[test]
fn a_clipped_label_gives_way_where_there_is_less_room() {
    let free = free(WORDS).size;
    let left = (free.width * 0.7).round();
    let lw = labelled(&format!("flex-direction: column; align-items: flex-start; width: {left}px"));
    let (words, all) = (rect(&lw, "words").size, rect(&lw, "row").size);
    assert!(near(all.width, left), "the row is {all:?} of {left}");
    assert!(near(words.width, left - 18.0) && near(words.height, free.height), "the label is {words:?}");
}
