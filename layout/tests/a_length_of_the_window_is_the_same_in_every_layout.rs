//! A length in a unit of the window (`vw`, `vh`, `vmin`, `vmax`) is the same length wherever it
//! stands: in a block, on a flex item, in the tracks and the gap of a grid, on a table column. The
//! style handed to taffy knew no window: `flex-basis: 50vw` was `auto`, a track of `10vw` was
//! `auto`, and a `min-width` in `vw` on a block was dropped. A track in percent is one of the grid,
//! `calc()` counts `em`, `rem` and `vw` by the node it stands on.
//!
//! The window is 1,000 x 500 px. All boxes have fixed sizes, so no number depends on a font.
//! Written with the change, not run by the author.

use azul_core::dom::DomId;

use crate::table_markup::{lay_out_in, laid_out, near, rect};

const WIDTH: f32 = 1000.0;
const HEIGHT: f32 = 500.0;

fn page(body: &str) -> String {
    format!("<html><head></head><body style=\"margin: 0\">{body}</body></html>")
}

/// The boxes `id: (x, width)` of `body` in the window.
#[track_caller]
fn assert_across(body: &str, expected: &[(&str, f32, f32)]) {
    let lw = laid_out(&page(body), WIDTH, HEIGHT);
    for (id, x, width) in expected {
        let r = rect(&lw, id);
        assert!(
            near(r.origin.x, *x, 0.1) && near(r.size.width, *width, 0.1),
            "#{id} is {r:?}, expected x {x} and width {width}\n{body}"
        );
    }
}

/// The boxes `id: (y, height)` of `body` in the window.
#[track_caller]
fn assert_down(body: &str, expected: &[(&str, f32, f32)]) {
    let lw = laid_out(&page(body), WIDTH, HEIGHT);
    for (id, y, height) in expected {
        let r = rect(&lw, id);
        assert!(
            near(r.origin.y, *y, 0.1) && near(r.size.height, *height, 0.1),
            "#{id} is {r:?}, expected y {y} and height {height}\n{body}"
        );
    }
}

#[test]
fn a_flex_item_has_its_basis_and_its_limits_of_the_window() {
    assert_across(
        "<div style=\"display: flex; width: 800px\">\
         <div id=\"a\" style=\"flex-basis: 50vw; flex-shrink: 0; height: 10px\"></div>\
         <div id=\"b\" style=\"width: 10vw; height: 10px\"></div>\
         <div id=\"c\" style=\"width: 10px; min-width: 5vw; height: 10px\"></div></div>",
        &[("a", 0.0, 500.0), ("b", 500.0, 100.0), ("c", 600.0, 50.0)],
    );
    assert_down(
        "<div style=\"display: flex; flex-direction: column; row-gap: 2vh\">\
         <div id=\"a\" style=\"height: 10vh\"></div>\
         <div id=\"b\" style=\"flex-basis: 20vmin\"></div>\
         <div id=\"c\" style=\"height: 400px; max-height: 5vmax; flex-shrink: 0\"></div></div>",
        &[("a", 0.0, 50.0), ("b", 60.0, 100.0), ("c", 170.0, 50.0)],
    );
}

#[test]
fn margins_and_paddings_of_a_flex_item_are_of_the_window() {
    assert_across(
        "<div style=\"display: flex\">\
         <div id=\"a\" style=\"width: 100px; margin-left: 2vw; padding-right: 3vw; height: 10px\"></div>\
         <div id=\"b\" style=\"width: 100px; height: 10px\"></div></div>",
        &[("a", 20.0, 130.0), ("b", 150.0, 100.0)],
    );
}

#[test]
fn a_block_has_its_limits_of_the_window() {
    assert_across(
        "<div style=\"width: 300px\"><div id=\"wide\" style=\"min-width: 40vw; height: 10px\"></div>\
         <div id=\"narrow\" style=\"max-width: 10vw; height: 10px\"></div></div>",
        &[("wide", 0.0, 400.0), ("narrow", 0.0, 100.0)],
    );
    assert_down(
        "<div id=\"high\" style=\"min-height: 20vh\"></div>\
         <div id=\"low\" style=\"height: 300px; max-height: 10vh\"></div>",
        &[("high", 0.0, 100.0), ("low", 100.0, 50.0)],
    );
}

#[test]
fn the_tracks_of_a_grid_are_of_the_window_or_of_the_grid() {
    assert_across(
        "<div style=\"display: grid; width: 600px; grid-template-columns: 10vw 50% 1fr\">\
         <div id=\"a\"></div><div id=\"b\"></div><div id=\"c\"></div></div>",
        &[("a", 0.0, 100.0), ("b", 100.0, 300.0), ("c", 400.0, 200.0)],
    );
    assert_across(
        "<div style=\"display: grid; width: 600px; grid-template-columns: minmax(20vw, 1fr) 450px\">\
         <div id=\"a\"></div><div id=\"b\"></div></div>",
        &[("a", 0.0, 200.0), ("b", 200.0, 450.0)],
    );
    assert_down(
        "<div style=\"display: grid; height: 400px; grid-template-rows: 25% 10vh; grid-auto-rows: 4vh\">\
         <div id=\"a\"></div><div id=\"b\"></div><div id=\"c\"></div></div>",
        &[("a", 0.0, 100.0), ("b", 100.0, 50.0), ("c", 150.0, 20.0)],
    );
}

#[test]
fn the_gap_of_a_grid_is_of_the_window() {
    assert_across(
        "<div style=\"display: grid; width: 600px; grid-template-columns: 100px 100px; column-gap: 5vw\">\
         <div id=\"a\"></div><div id=\"b\"></div></div>",
        &[("a", 0.0, 100.0), ("b", 150.0, 100.0)],
    );
}

#[test]
fn a_calc_counts_by_the_font_of_its_node_and_by_the_window() {
    assert_across(
        "<div style=\"display: flex\">\
         <div id=\"a\" style=\"font-size: 20px; width: calc(2em + 10vw); flex-shrink: 0; height: 10px\"></div>\
         <div id=\"b\" style=\"width: calc(50% - 5vw); flex-shrink: 0; height: 10px\"></div></div>",
        &[("a", 0.0, 140.0), ("b", 140.0, 450.0)],
    );
    assert_across(
        "<div id=\"a\" style=\"font-size: 20px; width: calc(2em + 10vw); height: 10px\"></div>",
        &[("a", 0.0, 140.0)],
    );
}

/// `em` is of the zoomed font already; a second zoom of it made the box a quarter.
#[test]
fn a_zoom_is_applied_once() {
    assert_across(
        "<div style=\"display: flex\"><div id=\"a\" style=\"zoom: 50%; font-size: 20px; width: 10em; \
         padding-left: 2em; height: 10px\"></div></div>",
        &[("a", 0.0, 120.0)],
    );
}

/// The window's caches survive a resize; a length of the window does not.
#[test]
fn a_resize_reaches_every_length_of_the_window() {
    let markup = page(
        "<div style=\"display: grid; grid-template-columns: 10vw 100px; column-gap: 1vw; width: 400px\">\
         <div id=\"track\"></div><div id=\"next\"></div></div>\
         <div style=\"display: flex\"><div id=\"item\" style=\"flex-basis: 20vw; height: 10px\"></div></div>\
         <div id=\"block\" style=\"width: 1px; min-width: 30vw; height: 10px\"></div>",
    );
    let mut lw = laid_out(&markup, WIDTH, HEIGHT);
    for width in [WIDTH, 600.0, WIDTH] {
        lay_out_in(&mut lw, &markup, width, HEIGHT);
        let part = width / 100.0;
        for (id, x, wide) in [
            ("track", 0.0, 10.0 * part),
            ("next", 11.0 * part, 100.0),
            ("item", 0.0, 20.0 * part),
            ("block", 0.0, 30.0 * part),
        ] {
            let r = rect(&lw, id);
            assert!(
                near(r.origin.x, x, 0.1) && near(r.size.width, wide, 0.1),
                "a window of {width}: #{id} is {r:?}, expected x {x} and width {wide}"
            );
        }
    }
}

/// The mark that makes a resize look at the page again is set by a gap and by a track.
#[test]
fn a_gap_and_a_track_of_the_window_mark_the_page() {
    let marked = |style: &str| {
        let lw = laid_out(
            &page(&format!("<div style=\"display: grid; {style}\"><div></div></div>")),
            WIDTH,
            HEIGHT,
        );
        lw.layout_results[&DomId::ROOT_ID]
            .styled_dom
            .css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .map(|cache| cache.uses_viewport_units)
    };
    for style in [
        "column-gap: 1vw",
        "row-gap: 1vh",
        "gap: 1vmin",
        "grid-template-columns: 10px 10vw",
        "grid-template-rows: minmax(10px, 10vh)",
        "grid-auto-rows: 2vmax",
    ] {
        assert_eq!(marked(style), Some(true), "{style}");
    }
    assert_eq!(marked("gap: 10px; grid-template-columns: 50% 1fr"), Some(false));
}
