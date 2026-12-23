//! A block that is an item of a column and is not stretched is as wide as its content (CSS Sizing 3, fit-content), also
//! when what it holds are blocks: those are as wide as the room they get, and such an item was as wide as the column and
//! stood at its left, whatever `align-items` said.

use azul_layout::window::LayoutWindow;

use crate::table_markup::{body, rect};

const WORDS: &str = "One server does not answer";

fn column(align: &str, item: &str, words: &str) -> LayoutWindow {
    body(&format!(
        "<div style=\"display: flex; flex-direction: column; align-items: {align}; width: 600px\">\
         <div id=\"item\" style=\"{item}\"><div id=\"words\">{words}</div><div style=\"width: 20px; height: 10px\"></div></div>\
         </div>"
    ))
}

/// The words as they stand where nothing wraps.
fn free() -> f32 {
    let lw = body(&format!("<div style=\"display: flex\"><div id=\"words\" style=\"white-space: nowrap\">{WORDS}</div></div>"));
    rect(&lw, "words").size.width
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

#[test]
fn a_block_of_blocks_in_a_column_is_as_wide_as_the_widest() {
    let free = free();
    for (align, x) in [("center", (600.0 - free) / 2.0), ("flex-start", 0.0), ("flex-end", 600.0 - free)] {
        let lw = column(align, "", WORDS);
        let (item, words) = (rect(&lw, "item"), rect(&lw, "words"));
        assert!(near(item.size.width, free) && near(item.origin.x, x), "{align}: {item:?}, the words are {free}");
        assert!(near(words.size.width, free), "{align}: the block in it fills it: {words:?}");
    }
}

#[test]
fn padding_margins_and_a_width_of_its_own_count_as_they_say() {
    let free = free();
    let lw = column("center", "padding: 0px 10px; margin-left: 20px;", WORDS);
    let item = rect(&lw, "item");
    assert!(near(item.size.width, free + 20.0), "{item:?}");
    assert!(near(item.origin.x, 20.0 + (600.0 - free - 40.0) / 2.0), "{item:?}");
    for (own, width) in [("width: 300px;", 300.0), ("width: 50%;", 300.0), ("min-width: 400px;", 400.0), ("max-width: 90px;", 90.0)] {
        let item = rect(&column("center", own, WORDS), "item");
        assert!(near(item.size.width, width), "{own}: {item:?}");
    }
}

#[test]
fn a_block_with_more_than_there_is_room_for_wraps_in_the_room() {
    let lw = column("center", "margin: 0px 30px;", &WORDS.repeat(8));
    let item = rect(&lw, "item");
    assert!(near(item.size.width, 540.0) && near(item.origin.x, 30.0), "{item:?}");
}

#[test]
fn a_stretched_block_still_fills_the_column() {
    let lw = column("stretch", "", WORDS);
    assert!(near(rect(&lw, "item").size.width, 600.0), "{:?}", rect(&lw, "item"));
}
