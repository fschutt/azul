//! A `font-size` in `vw`, `vh`, `vmin` or `vmax` is that share of the size the document is laid out
//! in, for everything that is measured by it: the node's own `em`, the `em` and `%` of its
//! children, and the root's size that `rem` counts. The cascade kept the bare number (`5vw` was
//! 5 px), and a child of `2em` in it was 32 px.
//!
//! The boxes are measured in `em` and `rem`, so no number depends on a font. Written with the
//! change, not run by the author.

use azul_core::{dom::DomId, geom::LogicalSize, resources::RendererResources};
use azul_layout::{callbacks::ExternalSystemCallbacks, window::LayoutWindow};

use crate::table_markup::{laid_out, near, rect};

fn page(body: &str) -> String {
    format!("<html><head></head><body style=\"margin: 0\">{body}</body></html>")
}

#[track_caller]
fn assert_widths(lw: &LayoutWindow, expected: &[(&str, f32)]) {
    for (id, width) in expected {
        let r = rect(lw, id);
        assert!(
            near(r.size.width, *width, 0.1),
            "#{id} is {r:?}, expected a width of {width}"
        );
    }
}

/// The window as its shell resizes it: the document stays, the retained tree is laid out again.
fn resize(lw: &mut LayoutWindow, width: f32, height: f32) {
    let styled = lw
        .layout_results
        .remove(&DomId::ROOT_ID)
        .expect("laid out")
        .styled_dom;
    let mut ws = lw.current_window_state.clone();
    ws.size.dimensions = LogicalSize::new(width, height);
    lw.current_window_state = ws.clone();
    lw.layout_cache.resize_only_hint = true;
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the resized window lays out");
}

const BOXES: &str = "\
    <div id=\"own\" style=\"font-size: 5vw; width: 2em; height: 1em\">\
      <div id=\"child\" style=\"font-size: 2em; width: 1em; height: 1px\"></div>\
      <div id=\"share\" style=\"font-size: 50%; width: 1em; height: 1px\"></div>\
      <div id=\"heir\" style=\"width: 1em; height: 1px\"></div>\
      <div id=\"root\" style=\"font-size: 2rem; width: 1em; height: 1px\"></div>\
      <div id=\"fixed\" style=\"font-size: 10px; width: 1em; height: 1px\"></div>\
    </div>\
    <div id=\"vh\" style=\"font-size: 4vh; width: 1em; height: 1px\"></div>\
    <div id=\"vmin\" style=\"font-size: 4vmin; width: 1em; height: 1px\"></div>\
    <div id=\"vmax\" style=\"font-size: 4vmax; width: 1em; height: 1px\"></div>";

#[test]
fn text_in_vw_measures_its_node_and_its_children() {
    let lw = laid_out(&page(BOXES), 1000.0, 500.0);
    assert_widths(
        &lw,
        &[
            ("own", 100.0),
            ("child", 100.0),
            ("share", 25.0),
            ("heir", 50.0),
            ("root", 32.0),
            ("fixed", 10.0),
            ("vh", 20.0),
            ("vmin", 20.0),
            ("vmax", 40.0),
        ],
    );
}

/// The shell's way: the document and its tree are kept, only the size is another one.
#[test]
fn text_in_vw_follows_a_resize_that_keeps_the_document() {
    let mut lw = laid_out(&page(BOXES), 1000.0, 500.0);
    resize(&mut lw, 400.0, 600.0);
    assert_widths(
        &lw,
        &[
            ("own", 40.0),
            ("child", 40.0),
            ("share", 10.0),
            ("heir", 20.0),
            ("root", 32.0),
            ("fixed", 10.0),
            ("vh", 24.0),
            ("vmin", 16.0),
            ("vmax", 24.0),
        ],
    );
    resize(&mut lw, 1000.0, 500.0);
    assert_widths(&lw, &[("own", 100.0), ("child", 100.0), ("heir", 50.0), ("vh", 20.0)]);
}

/// A length a node hands down in pixels was measured in its `em`: a child with a size of its own
/// takes it too.
#[test]
fn a_line_height_in_em_of_text_in_vw_reaches_a_child_of_another_size() {
    let mut lw = laid_out(
        &page(
            "<div style=\"font-size: 5vw; line-height: 1.2em\">\
             <p id=\"p\" style=\"margin: 0; font-size: 10px\">Hi</p></div>",
        ),
        1000.0,
        500.0,
    );
    assert!(near(rect(&lw, "p").size.height, 60.0, 0.5), "{:?}", rect(&lw, "p"));
    resize(&mut lw, 500.0, 500.0);
    assert!(near(rect(&lw, "p").size.height, 30.0, 0.5), "{:?}", rect(&lw, "p"));
}

/// `rem` counts the root's size, in a node whose parent has another one as well.
#[test]
fn a_font_size_in_rem_counts_the_root_under_a_parent_of_another_size() {
    let lw = laid_out(
        "<html style=\"font-size: 2vw\"><head></head><body style=\"margin: 0\">\
         <div style=\"font-size: 50px\">\
         <div id=\"a\" style=\"font-size: 2rem; width: 1em; height: 1px\"></div></div></body></html>",
        1000.0,
        500.0,
    );
    assert_widths(&lw, &[("a", 40.0)]);
}

/// A document without such a size keeps its tree across a resize, as before.
#[test]
fn a_width_in_vw_alone_runs_no_cascade_on_a_resize() {
    let mut lw = laid_out(
        &page("<div id=\"a\" style=\"width: 50vw; height: 10px\"></div>"),
        1000.0,
        500.0,
    );
    resize(&mut lw, 400.0, 500.0);
    assert!(near(rect(&lw, "a").size.width, 200.0, 0.1));
    assert!(lw.layout_cache.last_reconcile_was_skipped, "the resize kept the tree as it was");
}
