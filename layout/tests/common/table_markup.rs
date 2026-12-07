//! Shared helpers for the table layout tests (TABLE_A): lay a piece of XHTML
//! markup out in a window of a given size and read back element rects and
//! display-list items by element id.
//!
//! Box sizes in these tests come from fixed-size inline-blocks
//! (`<i style="display: inline-block; width: 100px; height: 10px"></i>`)
//! wherever a number is asserted, so the results do not depend on the fonts
//! of the machine; text is only used where the assertion is about wrapping.

use azul_core::{
    dom::{DomId, DomNodeId, IdOrClass, NodeData, NodeId},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    solver3::display_list::{DisplayListItem, WindowLogicalRect},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// `markup` parsed by the XML loader, styled and laid out in a
/// `width` x `height` window.
pub fn laid_out(markup: &str, width: f32, height: f32) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lay_out_in(&mut lw, markup, width, height);
    lw
}

/// `markup` parsed, styled and laid out AGAIN in the existing window `lw`,
/// now `width` x `height`: the window's caches survive, as across a resize.
pub fn lay_out_in(lw: &mut LayoutWindow, markup: &str, width: f32, height: f32) {
    let parsed = azul_layout::xml::parse_xml(markup).expect("the markup parses");
    let styled = StyledDom::create_from_dom(azul_layout::xml::dom_from_parsed_xml(parsed));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(width, height);
    lw.current_window_state = ws.clone();
    let rr = RendererResources::default();
    let sc = ExternalSystemCallbacks::rust_internal();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(styled, &ws, &rr, &sc, &mut dbg)
        .expect("the markup lays out");
}

/// `<html><head></head><body style="margin: 0">{body}</body></html>` laid
/// out in an 800 x 600 window.
pub fn body(body: &str) -> LayoutWindow {
    laid_out(
        &format!("<html><head></head><body style=\"margin: 0\">{body}</body></html>"),
        800.0,
        600.0,
    )
}

/// The element with `id`.
pub fn node(lw: &LayoutWindow, id: &str) -> DomNodeId {
    let sd = &lw
        .get_layout_result(&DomId::ROOT_ID)
        .expect("laid out")
        .styled_dom;
    let n = sd
        .node_data
        .as_ref()
        .iter()
        .position(|nd: &NodeData| {
            nd.get_ids_and_classes()
                .iter()
                .any(|c| matches!(c, IdOrClass::Id(s) if s.as_str() == id))
        })
        .unwrap_or_else(|| panic!("no element with id {id}"));
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
    }
}

/// The border-box rect of the element with `id` (its placed position and
/// its used size). Panics if the element has no size: every box the tests
/// ask for is expected to have one.
pub fn rect(lw: &LayoutWindow, id: &str) -> LogicalRect {
    let n = node(lw, id);
    let size = lw
        .get_node_size(n)
        .unwrap_or_else(|| panic!("#{id} has no size (no box)"));
    let origin = lw
        .get_node_position(n)
        .unwrap_or_else(|| panic!("#{id} has no position"));
    LogicalRect::new(origin, size)
}

/// Every display-list item of the root DOM.
pub fn items(lw: &LayoutWindow) -> Vec<DisplayListItem> {
    lw.get_layout_result(&DomId::ROOT_ID)
        .expect("laid out")
        .display_list
        .items
        .clone()
}

/// The bounds of every solid `Rect` painted in exactly `color` (r, g, b).
pub fn rects_of_color(lw: &LayoutWindow, (r, g, b): (u8, u8, u8)) -> Vec<LogicalRect> {
    items(lw)
        .into_iter()
        .filter_map(|item| match item {
            DisplayListItem::Rect {
                bounds: WindowLogicalRect(bounds),
                color,
                ..
            } if color.r == r && color.g == g && color.b == b && color.a > 0 => Some(bounds),
            _ => None,
        })
        .collect()
}

/// The bounds of every `Border` item.
pub fn borders(lw: &LayoutWindow) -> Vec<LogicalRect> {
    items(lw)
        .into_iter()
        .filter_map(|item| match item {
            DisplayListItem::Border {
                bounds: WindowLogicalRect(bounds),
                ..
            } => Some(bounds),
            _ => None,
        })
        .collect()
}

/// `a` and `b` within `tolerance`.
pub fn near(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

/// A fixed-size inline box: content whose min- and max-content widths are
/// both exactly `w` px, whatever the fonts.
pub fn block(w: u32) -> String {
    format!("<i style=\"display: inline-block; width: {w}px; height: 10px\"></i>")
}

/// `n` words of prose: a max-content of several hundred px per ten words
/// and a min-content of one word, whatever the font - for the tests that
/// only need "wider than the container" and "narrower than it".
///
/// For fixed sizes use [`words`]: these depend on the machine's fonts.
pub fn prose(n: usize) -> String {
    const WORDS: [&str; 10] = [
        "lorem",
        "ipsum",
        "dolor",
        "sit",
        "amet",
        "consectetur",
        "adipiscing",
        "elit",
        "sed",
        "eiusmod",
    ];
    (0..n)
        .map(|i| WORDS[i % WORDS.len()])
        .collect::<Vec<_>>()
        .join(" ")
}

/// `n` fixed-size inline boxes of `w` px separated by spaces: min-content
/// `w`, max-content `n * w` plus the spaces - a "word" per box.
///
/// The boxes are `<span>`s, not [`block`]'s `<i>`: the UA makes `<i>`
/// italic, and the spaces beside an italic box got no font on the parent's
/// run (2026-10-01: `words(10, 100)` measured 1000 px - no space, no break
/// opportunity). That is a text/font bug, pinned on its own by
/// `text_beside_an_italic_or_bold_box_keeps_a_font`; the table tests here
/// test the table.
pub fn words(n: usize, w: u32) -> String {
    (0..n)
        .map(|_| {
            format!("<span style=\"display: inline-block; width: {w}px; height: 10px\"></span>")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The right edge of a rect.
pub fn right(r: &LogicalRect) -> f32 {
    r.origin.x + r.size.width
}

/// The bottom edge of a rect.
pub fn bottom(r: &LogicalRect) -> f32 {
    r.origin.y + r.size.height
}

/// Every text run's glyph pens `(x, y)` (baseline points), in paint order.
pub fn glyph_runs(lw: &LayoutWindow) -> Vec<Vec<(f32, f32)>> {
    items(lw)
        .into_iter()
        .filter_map(|item| match item {
            DisplayListItem::Text { glyphs, .. } if !glyphs.is_empty() => {
                Some(glyphs.iter().map(|g| (g.point.x, g.point.y)).collect())
            }
            _ => None,
        })
        .collect()
}

/// The glyph pens `(x, y)` painted for the text inside the element with
/// `id` (its own text nodes and its descendants'), in paint order.
pub fn glyphs_inside(lw: &LayoutWindow, id: &str) -> Vec<(f32, f32)> {
    let element = node(lw, id)
        .node
        .into_crate_internal()
        .expect("the element is a node");
    let result = lw.get_layout_result(&DomId::ROOT_ID).expect("laid out");
    let hierarchy = result.styled_dom.node_hierarchy.as_container();
    let is_inside = |mut at: NodeId| loop {
        if at == element {
            return true;
        }
        match hierarchy[at].parent_id() {
            Some(parent) => at = parent,
            None => return false,
        }
    };
    let mut out = Vec::new();
    for item in result.display_list.items.iter() {
        if let DisplayListItem::Text {
            glyphs,
            source_node_index: Some(source),
            ..
        } = item
        {
            let dom_node = result
                .layout_tree
                .nodes
                .get(*source)
                .and_then(|n| n.dom_node_id);
            if dom_node.is_some_and(&is_inside) {
                out.extend(glyphs.iter().map(|g| (g.point.x, g.point.y)));
            }
        }
    }
    out
}

// ==== TABLE_B: pages and pixels ====
//
// The WPT reftest runner's pipeline (`layout/tests/wpt/reftest.rs`) in
// miniature, for the table tests that are "this table paints exactly like
// these divs": a page from a stylesheet and a body (the UA body margin
// kept, as in the WPT pages) in the runner's 800 x 600 window, painted by
// the CPU renderer.

/// A page from a stylesheet and a body, the UA body margin kept.
pub fn page(style: &str, body: &str) -> String {
    format!(
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><style>{style}</style></head>\
         <body>{body}</body></html>"
    )
}

/// `markup` laid out in the WPT runner's 800 x 600 window.
pub fn laid_out_page(markup: &str) -> LayoutWindow {
    laid_out(markup, 800.0, 600.0)
}

/// `a` and `b` agree to the tenth of a pixel the box model is stored in.
pub fn near_tenth(a: f32, b: f32) -> bool {
    near(a, b, 0.11)
}

/// The page laid out at 800 x 600 and painted by the CPU renderer.
pub fn render(markup: &str) -> azul_layout::cpurender::AzulPixmap {
    let lw = laid_out_page(markup);
    let result = lw
        .get_layout_result(&DomId::ROOT_ID)
        .expect("no layout result");
    let rr = RendererResources::default();
    let mut glyphs = azul_layout::glyph_cache::GlyphCache::new();
    azul_layout::cpurender::render_with_font_manager(
        &result.display_list,
        &rr,
        &lw.font_manager,
        azul_layout::cpurender::RenderOptions {
            width: 800.0,
            height: 600.0,
            dpi_factor: 1.0,
        },
        &mut glyphs,
    )
    .expect("the page renders")
}

/// How many pixels the test page and the reference page differ in (WPT's
/// `match` with no fuzz): 0 when they paint alike.
pub fn pixels_differing(test: &str, reference: &str) -> u64 {
    let t = render(test);
    let r = render(reference);
    let d = azul_layout::cpurender::pixel_diff(&r, &t, 0);
    assert!(d.dimensions_match, "both pages render at 800x600");
    d.diff_count
}

/// How many pixels are (close to) the colour `rgb`.
pub fn count_colour(pixmap: &azul_layout::cpurender::AzulPixmap, rgb: (u8, u8, u8)) -> usize {
    pixmap
        .data()
        .as_chunks::<4>().0.iter()
        .filter(|p| {
            p[0].abs_diff(rgb.0) < 8 && p[1].abs_diff(rgb.1) < 8 && p[2].abs_diff(rgb.2) < 8
        })
        .count()
}
