//! `max-height` and `min-height` limit an inline-block whose height is `auto` (CSS 2.2 10.7): with
//! 120 px of content and `max-height: 40px`, it is 40 px tall. A tooltip on X11 and Wayland is such a
//! box. It was 120 px tall on a screen of 40 px, because only block boxes were limited.

use crate::table_markup::{body, near, rect};

/// The height of an inline-block with `css` around a block that is 120 px tall.
fn height_with(css: &str) -> f32 {
    let lw = body(&format!(
        "<div id=\"box\" style=\"display: inline-block; width: 100px; {css}\">\
         <div style=\"height: 120px\"></div></div>"
    ));
    rect(&lw, "box").size.height
}

#[test]
fn the_limits_apply_to_the_content_box_or_the_border_box() {
    for (css, expected) in [
        ("", 120.0),
        ("max-height: 40px; overflow: hidden", 40.0),
        ("max-height: 200px", 120.0),
        ("min-height: 150px", 150.0),
        // `min-height` wins over a smaller `max-height`.
        ("max-height: 40px; min-height: 60px", 60.0),
        // The limit is the height of the content, so the padding is added to it...
        ("max-height: 40px; padding: 5px 0px", 50.0),
        // ...unless the box is measured with its padding.
        ("max-height: 40px; padding: 5px 0px; box-sizing: border-box", 40.0),
    ] {
        let height = height_with(css);
        assert!(near(height, expected, 0.5), "`{css}`: {height} px instead of {expected} px");
    }
}
