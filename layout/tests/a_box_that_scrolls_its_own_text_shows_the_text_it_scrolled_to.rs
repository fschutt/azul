//! A box that scrolls its own text shows the text it was scrolled to, over the whole of its viewport.
//!
//! The text of a box with `overflow: auto` is painted inside the box's scroll frame, where an item moves by the frame's offset
//! together with its clip. The run's clip was the viewport of the box, so it moved with the text: scrolled by 60 px, the box showed
//! only the first 40 px of its 100 px, with the letters that were 60 px further on, and the rest stayed bare. The command line of
//! AzDocs, a narrow field that scrolls to its caret, showed one letter next to the caret and a gap after it (2026-12-17).

use std::collections::HashMap;

use azul_core::{
    dom::{Dom, DomId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, cpurender, glyph_cache::GlyphCache,
    solver3::display_list::DisplayListItem, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const W: u32 = 220;
const H: u32 = 140;
/// The box: 100 x 60 px at (10, 10).
const BOX_X: u32 = 10;
const BOX_Y: u32 = 10;
const BOX_W: u32 = 100;
const BOX_H: u32 = 60;

/// How far the frame of the box is scrolled.
#[derive(Clone, Copy)]
enum Scroll {
    By(f32, f32),
    /// As far as its content goes.
    ToEnd,
}

/// The box with `css` (its overflow), holding `text`, rendered through the layered compositor with its frame scrolled.
fn rendered(css: &str, text: &str, scroll: Scroll) -> cpurender::AzulPixmap {
    let page = Dom::create_body().with_css("margin: 0; padding: 0; background: #ffffff;").with_child(
        Dom::create_div()
            .with_css(&format!(
                "position: absolute; left: {BOX_X}px; top: {BOX_Y}px; width: {BOX_W}px; height: {BOX_H}px; font-size: 16px; \
                 line-height: 20px; color: #000000; background: #ffffff; {css}"
            ))
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text)),
    );
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(W as f32, H as f32);
    lw.current_window_state = ws.clone();
    let rr = RendererResources::default();
    let mut debug = None;
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(page),
        &ws,
        &rr,
        &ExternalSystemCallbacks::rust_internal(),
        &mut debug,
    )
    .expect("the page lays out");
    let dl = &lw.layout_results[&DomId::ROOT_ID].display_list;

    let mut offsets = cpurender::ScrollOffsetMap::new();
    let frame = dl.items.iter().find_map(|item| match item {
        DisplayListItem::PushScrollFrame { clip_bounds, content_size, scroll_id }
            if (clip_bounds.inner().origin.x - BOX_X as f32).abs() < 1.5 && (clip_bounds.inner().origin.y - BOX_Y as f32).abs() < 1.5 =>
        {
            Some((*scroll_id, clip_bounds.inner().size, *content_size))
        }
        _ => None,
    });
    let (frame, viewport, content) = frame.expect("harness: the box is a scroll frame");
    offsets.insert(
        frame,
        match scroll {
            Scroll::By(x, y) => (x, y),
            Scroll::ToEnd => ((content.width - viewport.width).max(0.0), (content.height - viewport.height).max(0.0)),
        },
    );

    let mut glyph_cache = GlyphCache::new();
    let render_state = cpurender::CpuRenderState::new(offsets);
    let mut compositor = cpurender::CompositorState::new(W, H);
    compositor.allocate_layers_from_display_list(dl, 1.0, &HashMap::new(), &HashMap::new());
    compositor
        .render_layers(dl, 1.0, &rr, &lw.font_manager, &mut glyph_cache, &render_state)
        .expect("the layers render");
    let mut out = cpurender::AzulPixmap::new(W, H).expect("a pixmap");
    out.fill(255, 255, 255, 255);
    compositor.composite_frame(&mut out, 1.0);
    out
}

/// The pixels of the box in the columns `x0..x1` and the rows `y0..y1` (relative to the box) that are darker than a light grey.
fn ink(p: &cpurender::AzulPixmap, x0: u32, x1: u32, y0: u32, y1: u32) -> usize {
    let d = p.data();
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (((BOX_Y + y) * W + BOX_X + x) * 4) as usize))
        .filter(|&i| u32::from(d[i]) + u32::from(d[i + 1]) + u32::from(d[i + 2]) < 600)
        .count()
}

const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZ";
const WORDS: &str = "the quick brown fox jumps over the lazy dog and runs on across the field to the river and back home again \
                     before the night falls over the hills and the farm";

#[test]
fn a_line_scrolled_sideways_shows_letters_over_the_whole_width_of_the_box() {
    let css = "overflow-x: auto; overflow-y: hidden; white-space: pre;";
    let reference = rendered(css, LETTERS, Scroll::By(0.0, 0.0));
    let scrolled = rendered(css, LETTERS, Scroll::By(60.0, 0.0));
    let (first_ref, second_ref) = (ink(&reference, 0, 50, 0, 20), ink(&reference, 50, 100, 0, 20));
    assert!(first_ref > 30 && second_ref > 30, "harness: both halves of the line are painted unscrolled ({first_ref}, {second_ref})");
    let (first, second) = (ink(&scrolled, 0, 50, 0, 20), ink(&scrolled, 50, 100, 0, 20));
    assert!(first * 2 >= first_ref, "the left half shows letters: {first} dark pixels, {first_ref} unscrolled");
    assert!(second * 2 >= second_ref, "the right half shows letters: {second} dark pixels, {second_ref} unscrolled");
}

#[test]
fn a_line_scrolled_to_its_end_shows_the_end() {
    let css = "overflow-x: auto; overflow-y: hidden; white-space: pre;";
    let scrolled = rendered(css, LETTERS, Scroll::ToEnd);
    let (first, second) = (ink(&scrolled, 0, 50, 0, 20), ink(&scrolled, 50, 100, 0, 20));
    assert!(first > 30 && second > 30, "both halves hold the last letters: {first} and {second} dark pixels");
}

#[test]
fn text_scrolled_down_shows_lines_over_the_whole_height_of_the_box() {
    let css = "overflow-x: hidden; overflow-y: auto;";
    let reference = rendered(css, WORDS, Scroll::By(0.0, 0.0));
    let scrolled = rendered(css, WORDS, Scroll::By(0.0, 40.0));
    let (top_ref, bottom_ref) = (ink(&reference, 0, 100, 0, 30), ink(&reference, 0, 100, 30, 60));
    assert!(top_ref > 30 && bottom_ref > 30, "harness: both halves of the box are painted unscrolled ({top_ref}, {bottom_ref})");
    let (top, bottom) = (ink(&scrolled, 0, 100, 0, 30), ink(&scrolled, 0, 100, 30, 60));
    assert!(top * 2 >= top_ref, "the upper half shows lines: {top} dark pixels, {top_ref} unscrolled");
    assert!(bottom * 2 >= bottom_ref, "the lower half shows lines: {bottom} dark pixels, {bottom_ref} unscrolled");
}
