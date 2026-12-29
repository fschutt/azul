//! A row that held only words and gets a block beside them is laid out as a stack: the words in an anonymous block, the
//! new block below them. When the block goes again, the row is lines again.
//!
//! What a box holds decides how it is laid out, and a rebuild keeps the box of a node whose own data did not change. The
//! row was kept as lines when blocks came into it: two blocks as wide as the row stood side by side, the page scrolled
//! sideways to the second one, and words in a span were not drawn.

use azul_core::dom::Dom;

use crate::{
    a_measured_label_flows_its_text_only_at_a_new_width::{
        assert_lays_out_like_a_fresh_window, node_with_class, painted_glyphs, rebuild, rect,
    },
    a_one_box_slide_does_not_re_lay_out_the_page::window,
};

/// The rows' width.
const ROW_PX: f32 = 200.0;

/// The words of the row.
#[derive(Debug, Clone, Copy)]
enum Words {
    Absent,
    Plain,
    InASpan,
}

/// A row with `words` and `blocks` blocks after them, `.block-0`, `.block-1`, each 6 px high. Another row stands below it.
fn page(style: &str, words: Words, blocks: usize) -> Dom {
    let mut row = Dom::create_div().with_css(&format!("width: {ROW_PX}px; {style}"));
    match words {
        Words::Absent => {}
        Words::Plain => row = row.with_child(Dom::create_text_do_not_use_without_block_level_wrapper("row 1")),
        Words::InASpan => row = row.with_child(Dom::create_span_with_text("row 1")),
    }
    for n in 0..blocks {
        row = row.with_child(
            Dom::create_div().with_class(format!("block-{n}").into()).with_css("height: 6px; background: #cccccc;"),
        );
    }
    Dom::create_html().with_child(
        Dom::create_body().with_css("margin: 0px;").with_child(row).with_child(Dom::create_div_with_text("row 2")),
    )
}

/// The words and the blocks come and go: each page lays out as a window opened on it does.
fn words_and_blocks_come_and_go(style: &str) {
    for words in [Words::InASpan, Words::Plain] {
        let mut lw = window(page(style, words, 0));
        for (words, blocks) in [
            (words, 2),
            (words, 0),
            (words, 1),
            (Words::Absent, 1),
            (words, 2),
            (words, 0),
            (Words::Absent, 0),
            (words, 0),
        ] {
            rebuild(&mut lw, page(style, words, blocks));
            let what = format!("`{style}`, words {words:?}, {blocks} blocks");
            assert_lays_out_like_a_fresh_window(&lw, page(style, words, blocks), &what);
        }
    }
}

#[test]
fn blocks_that_come_into_a_row_of_words_stand_below_them() {
    let mut lw = window(page("", Words::InASpan, 0));
    rebuild(&mut lw, page("", Words::InASpan, 2));
    let [first, second] = ["block-0", "block-1"].map(|class| rect(&lw, node_with_class(&lw, class)));
    assert!(first.origin.x.abs() < 0.1 && second.origin.x.abs() < 0.1, "both start at the row: {first:?}, {second:?}");
    assert!(first.origin.y > 6.0, "below the words: {first:?}");
    assert!((second.origin.y - first.origin.y - 6.0).abs() < 0.1, "one below the other: {first:?}, {second:?}");
}

#[test]
fn a_row_lays_out_like_a_fresh_one_when_its_content_comes_and_goes() {
    words_and_blocks_come_and_go("");
}

#[test]
fn a_list_item_lays_out_like_a_fresh_one_when_its_content_comes_and_goes() {
    words_and_blocks_come_and_go("display: list-item;");
}

/// An item without words has no line for its bullet, so the bullet is laid out as a box of its own. It is painted after
/// a block has come or gone, as in a window that is opened on the page.
#[test]
fn a_list_item_without_words_keeps_its_bullet_when_blocks_come_and_go() {
    let style = "display: list-item;";
    let mut lw = window(page(style, Words::Absent, 1));
    let bullet_and_row_2 = painted_glyphs(&lw).len();
    assert!(bullet_and_row_2 > "row 2".len(), "premise: the bullet is painted: {bullet_and_row_2} glyphs");
    for blocks in [2, 1, 0, 2] {
        rebuild(&mut lw, page(style, Words::Absent, blocks));
        let what = format!("`{style}`, no words, {blocks} blocks");
        assert_eq!(painted_glyphs(&lw).len(), bullet_and_row_2, "{what}: the bullet and `row 2`");
        assert_lays_out_like_a_fresh_window(&lw, page(style, Words::Absent, blocks), &what);
    }
}
