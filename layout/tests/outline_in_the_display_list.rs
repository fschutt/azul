//! The outline in the display list: a ring around the border box, painted as a `Border` item.
//!
//! The engine had no outline. These tests lay out small documents and read the `Border` items the
//! display list holds: where the ring is, how thick, in which line style and colour, with which
//! corner radii, and that it takes no room.

use std::collections::{BTreeMap, HashMap};

use azul_core::{
    dom::{Dom, DomId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    resources::RendererResources,
};
use azul_css::props::{
    basic::{color::ColorU, pixel::PixelValue},
    style::border::BorderStyle,
};
use azul_layout::{
    font::loading::build_font_cache,
    font_traits::{FontManager, TextLayoutCache},
    paged::FragmentationContext,
    solver3::{
        display_list::DisplayListItem, paged_layout::layout_document_paged_with_config,
        pagination::FakePageConfig,
    },
    text3::default::PathLoader,
    xml::DomXmlExt,
    Solver3LayoutCache,
};

const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };
const BLUE: ColorU = ColorU { r: 0, g: 0, b: 255, a: 255 };

/// Helper function to run layout and return display list items
pub(crate) fn run_layout(html: &str) -> Vec<DisplayListItem> {
    let styled_dom = Dom::from_xml_string(html);

    let fc_cache = build_font_cache();
    let mut font_manager = FontManager::new(fc_cache).expect("Failed to create font manager");

    let mut layout_cache = Solver3LayoutCache {
        tree: None,
        calculated_positions: Vec::new(),
        viewport: None,
        scroll_ids: HashMap::new(),
        scroll_id_to_node_id: HashMap::new(),
        counters: HashMap::new(),
        float_cache: HashMap::new(),
        cache_map: Default::default(),
        previous_positions: Vec::new(),
        cached_display_list: None,
        prev_dom_ptr: 0,
        prev_viewport: LogicalRect {
            origin: LogicalPosition::zero(),
            size: LogicalSize::zero(),
        },
        ..Default::default()
    };
    let mut text_cache = TextLayoutCache::new();

    let content_size = LogicalSize::new(800.0, 600.0);
    let fragmentation_context = FragmentationContext::new_paged(content_size);

    let viewport = LogicalRect {
        origin: LogicalPosition::zero(),
        size: content_size,
    };

    let renderer_resources = RendererResources::default();
    let mut debug_messages = Some(Vec::new());

    let loader = PathLoader::new();
    let font_loader = |bytes: std::sync::Arc<rust_fontconfig::FontBytes>, index: usize| {
        loader.load_font_shared(bytes, index)
    };
    let page_config = FakePageConfig::new();

    let display_lists = layout_document_paged_with_config(
        &mut layout_cache,
        &mut text_cache,
        fragmentation_context,
        &styled_dom,
        viewport,
        &mut font_manager,
        &BTreeMap::new(),
        &mut debug_messages,
        None,
        &renderer_resources,
        azul_core::resources::IdNamespace(0),
        DomId::ROOT_ID,
        font_loader,
        page_config,
        &azul_core::resources::ImageCache::default(),
        azul_core::task::GetSystemTimeCallback {
            cb: azul_core::task::get_system_time_libstd,
        },
        false,
    )
    .expect("Layout should succeed");

    display_lists
        .into_iter()
        .flat_map(|dl| dl.items.into_iter())
        .collect()
}


/// One `Border` item of a list: its rect, the width of its top side, the colour and the style of
/// its top side, and its four corner radii in px (top left, top right, bottom left, bottom right).
#[derive(Debug, Clone, PartialEq)]
struct Ring {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    thickness: f32,
    color: ColorU,
    style: BorderStyle,
    radii: [f32; 4],
}

fn rings(html: &str) -> Vec<Ring> {
    let px = |v: PixelValue| v.to_pixels_internal(0.0, 16.0, 16.0);
    run_layout(html)
        .into_iter()
        .filter_map(|item| match item {
            DisplayListItem::Border { bounds, widths, colors, styles, border_radius } => {
                let r = bounds.0;
                Some(Ring {
                    x: r.origin.x,
                    y: r.origin.y,
                    width: r.size.width,
                    height: r.size.height,
                    thickness: widths.top.and_then(|w| w.get_property().copied()).map_or(0.0, |w| px(w.inner)),
                    color: colors.top.and_then(|c| c.get_property().copied()).map_or(ColorU::TRANSPARENT, |c| c.inner),
                    style: styles.top.and_then(|s| s.get_property().copied()).map_or(BorderStyle::None, |s| s.inner),
                    radii: [
                        px(border_radius.top_left),
                        px(border_radius.top_right),
                        px(border_radius.bottom_left),
                        px(border_radius.bottom_right),
                    ],
                })
            }
            _ => None,
        })
        .collect()
}

/// The one ring of colour `color` of a document.
fn ring_of(html: &str, color: ColorU) -> Ring {
    let found: Vec<Ring> = rings(html).into_iter().filter(|r| r.color == color).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

/// The body holds its boxes 40px in from the page, so that no ring is cut at the page edge (the
/// paged build slices what lies outside the page).
fn page(style: &str, body: &str) -> String {
    format!(
        "<html><head><style>body {{ margin: 0; padding: 40px; }} {style}</style></head><body>{body}</body></html>"
    )
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

/// The ring is the border box grown by the offset and the width, painted as a `Border` item of
/// the width, the line style and the colour of the outline, next to the box's own border.
#[test]
fn the_outline_is_a_ring_around_the_border_box() {
    let html = page(
        ".a { width: 100px; height: 50px; border: 2px solid blue; \
             outline: 3px dashed red; outline-offset: 5px; }",
        "<div class=\"a\"></div>",
    );
    let border = ring_of(&html, BLUE);
    let outline = ring_of(&html, RED);
    assert_eq!((border.width, border.height), (104.0, 54.0));
    assert!(close(outline.x, border.x - 8.0) && close(outline.y, border.y - 8.0), "{outline:?}");
    assert!(close(outline.width, 120.0) && close(outline.height, 70.0), "{outline:?}");
    assert_eq!((outline.thickness, outline.style), (3.0, BorderStyle::Dashed));
}

/// Without an outline the display list holds the border only; with `outline-style: none` too.
#[test]
fn a_box_without_a_visible_style_has_no_ring() {
    for outline in ["", "outline: 3px none red;", "outline-width: 3px; outline-color: red;"] {
        let html = page(
            &format!(".a {{ width: 100px; height: 50px; border: 2px solid blue; {outline} }}"),
            "<div class=\"a\"></div>",
        );
        let all = rings(&html);
        assert!(all.iter().all(|r| r.color == BLUE), "{outline:?}: {all:?}");
    }
}

/// A ring without a colour is painted in the text colour of its box.
#[test]
fn a_ring_without_a_colour_takes_the_text_colour() {
    let html = page(
        ".a { width: 40px; height: 40px; color: rgb(255, 0, 0); outline: 2px solid; }",
        "<div class=\"a\"></div>",
    );
    let all = rings(&html);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].color, RED);
}

/// Every line style of a border paints as a ring of that style.
#[test]
fn every_line_style_paints() {
    for (word, style) in [
        ("solid", BorderStyle::Solid),
        ("dotted", BorderStyle::Dotted),
        ("dashed", BorderStyle::Dashed),
        ("double", BorderStyle::Double),
        ("groove", BorderStyle::Groove),
        ("ridge", BorderStyle::Ridge),
        ("inset", BorderStyle::Inset),
        ("outset", BorderStyle::Outset),
        ("auto", BorderStyle::Solid),
    ] {
        let html = page(
            &format!(".a {{ width: 40px; height: 40px; outline: 4px {word} red; }}"),
            "<div class=\"a\"></div>",
        );
        let ring = ring_of(&html, RED);
        assert_eq!(ring.style, style, "{word}");
        assert_eq!(ring.thickness, 4.0, "{word}");
    }
}

/// The ring takes no room: the box after it stays where it is, and the ring of the first box
/// reaches over it.
#[test]
fn the_outline_takes_no_room() {
    let boxes = "<div class=\"a\"></div><div class=\"b\"></div>";
    let without = page(
        ".a, .b { width: 60px; height: 30px; } .b { border: 1px solid blue; }",
        boxes,
    );
    let with = page(
        ".a, .b { width: 60px; height: 30px; } .b { border: 1px solid blue; } \
         .a { outline: 12px solid red; outline-offset: 4px; }",
        boxes,
    );
    assert_eq!(ring_of(&without, BLUE), ring_of(&with, BLUE));
    let ring = ring_of(&with, RED);
    assert!(close(ring.width, 60.0 + 32.0) && close(ring.height, 30.0 + 32.0), "{ring:?}");
}

/// The ring follows the curve of the box: each rounded corner grows by the offset and the width,
/// a square one stays square.
#[test]
fn the_ring_follows_the_corner_radii() {
    let html = page(
        ".a { width: 100px; height: 50px; border-radius: 10px 0 0 20px; \
             outline: 2px solid red; outline-offset: 3px; }",
        "<div class=\"a\"></div>",
    );
    let ring = ring_of(&html, RED);
    // top left, top right, bottom left, bottom right of the item
    assert_eq!(ring.radii, [15.0, 0.0, 25.0, 0.0], "{ring:?}");
}

/// A negative offset draws the ring over the border edge, inside the box.
#[test]
fn a_negative_offset_draws_the_ring_inside_the_border_box() {
    let html = page(
        ".a { width: 100px; height: 50px; border: 4px solid blue; \
             outline: 2px solid red; outline-offset: -6px; }",
        "<div class=\"a\"></div>",
    );
    let border = ring_of(&html, BLUE);
    let outline = ring_of(&html, RED);
    // The outer edge of the ring is 4px in from the border edge.
    assert!(close(outline.x, border.x + 4.0) && close(outline.width, border.width - 8.0), "{outline:?}");
}

/// A hidden box paints no ring.
#[test]
fn a_hidden_box_paints_no_ring() {
    let html = page(
        ".a { width: 40px; height: 40px; outline: 3px solid red; visibility: hidden; }",
        "<div class=\"a\"></div>",
    );
    assert!(rings(&html).iter().all(|r| r.color != RED));
}

/// A box with `display: none` has no box to draw a ring around.
#[test]
fn a_box_that_is_not_displayed_has_no_ring() {
    let html = page(
        ".a { width: 40px; height: 40px; outline: 3px solid red; display: none; }",
        "<div class=\"a\"></div>",
    );
    assert!(rings(&html).iter().all(|r| r.color != RED));
}

/// An inline-block is a box in a line: its ring is around its own border box.
#[test]
fn an_inline_block_has_a_ring_around_its_border_box() {
    let html = page(
        ".a { display: inline-block; width: 80px; height: 20px; border: 2px solid blue; \
             outline: 3px solid red; }",
        "<div class=\"a\"></div>",
    );
    let border = ring_of(&html, BLUE);
    let outline = ring_of(&html, RED);
    assert!(
        close(outline.x, border.x - 3.0)
            && close(outline.y, border.y - 3.0)
            && close(outline.width, border.width + 6.0)
            && close(outline.height, border.height + 6.0),
        "{border:?} {outline:?}"
    );
}

/// A box that is a flex item and one in a grid have rings too.
#[test]
fn flex_and_grid_items_have_rings() {
    for display in ["flex", "grid"] {
        let html = page(
            &format!(
                ".c {{ display: {display}; }} .a {{ width: 40px; height: 40px; \
                 outline: 2px solid red; }}"
            ),
            "<div class=\"c\"><div class=\"a\"></div></div>",
        );
        let ring = ring_of(&html, RED);
        assert!(close(ring.width, 44.0) && close(ring.height, 44.0), "{display}: {ring:?}");
    }
}

/// A zoomed box scales the ring with it.
#[test]
fn a_zoomed_box_scales_its_ring() {
    let html = page(
        ".a { width: 40px; height: 40px; zoom: 2; outline: 2px solid red; outline-offset: 1px; }",
        "<div class=\"a\"></div>",
    );
    let ring = ring_of(&html, RED);
    assert_eq!(ring.thickness, 4.0);
    // the zoomed 80x80 box grown by 2 * (2 + 4)
    assert!(close(ring.width, 80.0 + 12.0), "{ring:?}");
}

/// A ring set by a descendant selector paints as one set on the box itself.
#[test]
fn a_ring_in_a_descendant_rule_paints() {
    let html = page(
        ".a { width: 40px; height: 40px; } .x .a { outline: 2px solid red; }",
        "<div class=\"x\"><div class=\"a\"></div></div>",
    );
    assert_eq!(rings(&html).len(), 1);
}

/// A span has a ring around each of its fragments, one per line it sits on.
#[test]
fn a_span_has_a_ring_around_its_text() {
    let html = page(
        ".s { outline: 2px solid red; }",
        "<p><span class=\"s\">outlined words</span></p>",
    );
    let ring = ring_of(&html, RED);
    assert_eq!(ring.thickness, 2.0);
    // Wider and taller than the 4px the ring itself adds to nothing.
    assert!(ring.width > 4.0 && ring.height > 4.0, "{ring:?}");
}

fn is_red_ring(item: &DisplayListItem) -> bool {
    matches!(item, DisplayListItem::Border { colors, .. }
        if colors.top.and_then(|c| c.get_property().copied()).is_some_and(|c| c.inner == RED))
}

/// How many clips are open at each item of the list.
fn clip_depths(items: &[DisplayListItem]) -> Vec<usize> {
    let mut depth = 0_usize;
    items
        .iter()
        .map(|item| {
            match item {
                DisplayListItem::PushClip { .. } => depth += 1,
                DisplayListItem::PopClip => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth
        })
        .collect()
}

/// An outline is painted over everything of its stacking context (CSS 2.2 Appendix E, step 10):
/// over the background of the box that follows, which a ring of the box before it reaches. In the
/// list the ring is after that box's fill.
#[test]
fn a_ring_is_painted_over_the_boxes_that_follow_its_box() {
    let html = page(
        ".a { width: 60px; height: 30px; outline: 6px solid red; } \
         .b { width: 60px; height: 30px; background: blue; }",
        "<div class=\"a\"></div><div class=\"b\"></div>",
    );
    let items = run_layout(&html);
    let ring = items.iter().position(is_red_ring).expect("the ring");
    let fill = items
        .iter()
        .position(|item| matches!(item, DisplayListItem::Rect { color, .. } if *color == BLUE))
        .expect("the fill of the box after");
    assert!(ring > fill, "ring at {ring}, the fill of the next box at {fill}");
}

/// The ring of a box inside a clipping box is clipped with the rest of what it holds.
#[test]
fn the_ring_of_a_box_inside_a_clip_is_inside_the_clip() {
    let html = page(
        ".p { overflow: hidden; width: 200px; height: 100px; } \
         .a { width: 40px; height: 40px; outline: 2px solid red; }",
        "<div class=\"p\"><div class=\"a\"></div></div>",
    );
    let items = run_layout(&html);
    let ring = items.iter().position(is_red_ring).expect("the ring");
    assert!(clip_depths(&items)[ring] >= 1, "the ring is outside the clip of its parent");
}

/// The ring of a box that clips its own overflow is outside that clip: it is not part of what the
/// box holds.
#[test]
fn the_ring_of_a_clipping_box_is_outside_its_own_clip() {
    let boxed = |overflow: &str| {
        page(
            &format!(".a {{ {overflow} width: 40px; height: 40px; outline: 2px solid red; }}"),
            "<div class=\"a\"></div>",
        )
    };
    let depth_of_the_ring = |html: &str| {
        let items = run_layout(html);
        let ring = items.iter().position(is_red_ring).expect("the ring");
        clip_depths(&items)[ring]
    };
    assert_eq!(depth_of_the_ring(&boxed("overflow: hidden;")), depth_of_the_ring(&boxed("")));
}

/// A ring painted after its box's content: the text of a box that follows is under it too.
#[test]
fn a_ring_is_painted_over_the_content_of_the_next_box() {
    let html = page(
        ".a { width: 60px; height: 30px; outline: 6px solid red; }",
        "<div class=\"a\"></div><p>after</p>",
    );
    let items = run_layout(&html);
    let ring = items.iter().position(is_red_ring).expect("the ring");
    let text = items
        .iter()
        .position(|item| matches!(item, DisplayListItem::Text { .. }))
        .expect("the text");
    assert!(ring > text, "ring at {ring}, text at {text}");
}
