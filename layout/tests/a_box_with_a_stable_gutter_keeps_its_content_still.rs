//! `scrollbar-gutter: stable`: the room of the vertical bar is taken before there is one, so the content is as wide
//! with a short text as with a long one. It did nothing: only a bar that was there took its room.

use crate::table_markup::{body, rect};

/// The width of the content of a box 300 px wide and 100 px high, laid out with `css`, when it is `height` px high.
fn width_of_the_content(css: &str, gutter: &str, height: u32) -> f32 {
    let lw = body(&format!(
        "<div style=\"width: 300px; height: 100px; overflow-x: hidden; overflow-y: auto; \
         -azul-scrollbar-visibility: always; scrollbar-gutter: {gutter}; {css}\">\
         <div id=\"content\" style=\"height: {height}px; flex-grow: 1; flex-shrink: 0\"></div></div>"
    ));
    rect(&lw, "content").size.width
}

#[test]
fn the_content_is_as_wide_without_a_bar_as_beside_one() {
    for css in ["", "display: flex; flex-direction: column", "display: flex; flex-direction: row", "display: grid"] {
        let beside_a_bar = width_of_the_content(css, "auto", 400);
        assert!((200.0..299.0).contains(&beside_a_bar), "{css:?}: the bar takes room, {beside_a_bar}");
        assert!((width_of_the_content(css, "auto", 40) - 300.0).abs() < 0.5, "{css:?}: no bar, no room taken");
        for height in [40, 400] {
            let width = width_of_the_content(css, "stable", height);
            assert!((width - beside_a_bar).abs() < 0.5, "{css:?}, {height} px high: {width}, not {beside_a_bar}");
        }
    }
}
