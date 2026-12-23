//! A box of automatic height that scrolls sideways is as tall as its content AND the scrollbar under it, where bars take
//! room (CSS 2.2 11.1.1: the bar stands between the border and the padding). It was as tall as its content alone: the last
//! lines lay under the bar, and as `overflow-x: auto` makes `overflow-y` compute to `auto`, a second bar came at the side.

use azul_core::dom::DomId;
use azul_layout::{solver3::display_list::DisplayListItem, window::LayoutWindow};

use crate::table_markup::{body, rect};

/// The width and height of every bar that is drawn.
fn bars(lw: &LayoutWindow) -> Vec<(f32, f32)> {
    lw.layout_results[&DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::ScrollBar { bounds, .. } => Some(bounds.0.size),
            DisplayListItem::ScrollBarStyled { info } => Some(info.bounds.0.size),
            _ => None,
        })
        .map(|size| (size.width, size.height))
        .collect()
}

/// A box `#box` with `css` in a place `around` it, with content `width` x 50 px: its height, and the bars.
fn laid_out(around: &str, css: &str, width: u32) -> (f32, Vec<(f32, f32)>) {
    let lw = body(&format!(
        "<div style=\"width: 300px; {around}\">\
         <div id=\"box\" style=\"overflow-x: auto; -azul-scrollbar-visibility: always; {css}\">\
         <div style=\"width: {width}px; height: 50px; flex-shrink: 0\"></div></div></div>"
    ));
    (rect(&lw, "box").size.height, bars(&lw))
}

const PLACES: [(&str, &str, &str); 6] = [
    ("a block in a block", "", ""),
    ("a block in a column", "display: flex; flex-direction: column", ""),
    ("a row in a block", "", "display: flex; flex-direction: row"),
    ("a row in a column", "display: flex; flex-direction: column", "display: flex; flex-direction: row"),
    ("an inline block", "", "display: inline-block; width: 300px"),
    ("a positioned box", "position: relative; height: 200px", "position: absolute; left: 0px; top: 0px; width: 300px"),
];

#[test]
fn the_bar_stands_under_the_content_and_brings_no_second_one() {
    for (place, around, css) in PLACES {
        let (height, bars) = laid_out(around, css, 600);
        let [(width, bar)] = bars[..] else { panic!("{place}: one bar, not {bars:?}") };
        assert!(width > bar && bar > 0.0, "{place}: the bar lies at the foot, {width} x {bar}");
        assert!((height - 50.0 - bar).abs() < 0.5, "{place}: {height} px for 50 px of content and a bar of {bar}");
    }
}

#[test]
fn a_box_whose_content_fits_is_no_taller() {
    for (place, around, css) in PLACES {
        let (height, bars) = laid_out(around, css, 200);
        assert!(bars.is_empty() && (height - 50.0).abs() < 0.5, "{place}: {height} px, {bars:?}");
    }
}

/// A height that is given stays, and the bar takes its room from the content: a row's stretched items end above it.
#[test]
fn a_given_height_holds_the_bar() {
    let lw = body(
        "<div id=\"box\" style=\"display: flex; flex-direction: row; width: 300px; height: 80px; overflow-x: auto; \
         -azul-scrollbar-visibility: always\"><div id=\"item\" style=\"width: 600px; flex-shrink: 0\"></div></div>",
    );
    let bars = bars(&lw);
    let [(_, bar)] = bars[..] else { panic!("one bar, not {bars:?}") };
    assert!((rect(&lw, "box").size.height - 80.0).abs() < 0.5);
    let item = rect(&lw, "item").size.height;
    assert!((item - (80.0 - bar)).abs() < 0.5, "the item is {item} px high beside a bar of {bar}");
}

/// The padding of a row, a column or a grid is no content to scroll to: a container in a block got a bar for it.
#[test]
fn a_padded_container_whose_content_fits_has_no_bar() {
    for css in ["display: flex; flex-direction: row", "display: flex; flex-direction: column", "display: grid"] {
        for height in ["", "height: 80px;"] {
            let lw = body(&format!(
                "<div style=\"width: 300px\"><div style=\"overflow: auto; -azul-scrollbar-visibility: always; padding: 10px; \
                 box-sizing: border-box; {height} {css}\"><div style=\"width: 200px; height: 50px; flex-shrink: 0\"></div></div></div>"
            ));
            assert!(bars(&lw).is_empty(), "{css:?} {height:?}: {:?}", bars(&lw));
        }
    }
}
