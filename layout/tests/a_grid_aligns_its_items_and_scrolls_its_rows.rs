//! What a grid of a given height does with items that are smaller than their rows, and with rows
//! that do not fit into it.
//!
//! Example: a grid 200 px tall with one row holds an item whose content is 30 px tall. With
//! `align-items: end` the item is 30 px tall and ends at the foot of the row, at 200 px. With
//! `align-items: stretch` it is 200 px tall. And a grid 100 px tall with `overflow: auto` that holds
//! four rows of 50 px scrolls by 100 px and has a scroll bar.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId, ScrollbarOrientation},
    geom::LogicalSize,
    hit_test::ScrollbarHitId,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    solver3::display_list::{DisplayListItem, ScrollbarDrawInfo},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// body (0) > grid (1) > the first item (2).
const GRID: NodeId = NodeId::new(1);
const ITEM: NodeId = NodeId::new(2);

/// One layout of `styled` in a window of 400 x 300.
fn lay_out(lw: &mut LayoutWindow, styled: StyledDom) {
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
}

/// A body without a margin and in it a box with the declarations `css` that holds `items`.
fn page(css: &str, items: Vec<Dom>) -> StyledDom {
    let mut grid = Dom::create_div().with_css(css);
    for item in items {
        grid = grid.with_child(item);
    }
    StyledDom::create_from_dom(Dom::create_body().with_css("margin: 0px;").with_child(grid))
}

fn laid_out(css: &str, items: Vec<Dom>) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lay_out(&mut lw, page(css, items));
    lw
}

/// An item without a height of its own, 30 px tall by the box in it.
fn item_with_a_box_in_it() -> Dom {
    Dom::create_div().with_child(Dom::create_div().with_css("width: 40px; height: 30px;"))
}

/// `(y, height)` of the first item.
fn item(lw: &LayoutWindow) -> (f32, f32) {
    let r = lw
        .get_node_layout_rect(DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(ITEM)),
        })
        .expect("the item has a box");
    (r.origin.y, r.size.height)
}

/// The vertical scroll bar of `node` in the display list.
fn bar(lw: &LayoutWindow, node: NodeId) -> Option<ScrollbarDrawInfo> {
    let thumb = ScrollbarHitId::VerticalThumb(DomId::ROOT_ID, node);
    lw.layout_results
        .get(&DomId::ROOT_ID)?
        .display_list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayListItem::ScrollBarStyled { info } if info.hit_id == Some(thumb) => {
                Some((**info).clone())
            }
            _ => None,
        })
}

#[test]
fn an_item_is_as_tall_as_its_content_unless_it_is_stretched() {
    // The rows: made by the grid itself, declared `auto`, and declared with a height.
    for rows in ["", "grid-template-rows: auto;", "grid-template-rows: 200px;"] {
        for (align, expected) in [
            ("start", (0.0, 30.0)),
            ("center", (85.0, 30.0)),
            ("end", (170.0, 30.0)),
            ("stretch", (0.0, 200.0)),
        ] {
            let css = format!("display: grid; height: 200px; {rows} align-items: {align};");
            let lw = laid_out(&css, vec![item_with_a_box_in_it()]);
            assert_eq!(item(&lw), expected, "(y, height) of the item in `{css}`");
        }
    }
}

#[test]
fn align_self_of_an_item_wins_over_align_items_of_the_grid() {
    let item_at_the_end = item_with_a_box_in_it().with_css("align-self: end;");
    let lw = laid_out("display: grid; height: 200px;", vec![item_at_the_end]);
    assert_eq!(item(&lw), (170.0, 30.0));
}

#[test]
fn a_grid_whose_rows_do_not_fit_has_a_scroll_bar() {
    let with_a_height = || Dom::create_div().with_css("height: 50px;");
    let with_a_tall_child =
        || Dom::create_div().with_child(Dom::create_div().with_css("height: 50px;"));
    // The four rows are 200 px together, the grid is 100 px tall.
    for (what, rows, items) in [
        ("items with a height", "", (0..4).map(|_| with_a_height()).collect::<Vec<_>>()),
        ("items with a child in them", "", (0..4).map(|_| with_a_tall_child()).collect()),
        (
            "empty items in rows with a height",
            "grid-template-rows: 50px 50px 50px 50px;",
            (0..4).map(|_| Dom::create_div()).collect(),
        ),
    ] {
        let css = format!("display: grid; height: 100px; overflow: auto; {rows}");
        let lw = laid_out(&css, items);
        assert!(bar(&lw, GRID).is_some(), "no bar for {what} in `{css}`");
    }
}

/// The scroll bar has a key under which its opacity is looked up when it fades. The first display
/// list of a window and the one of the next layout carry the same key, and it is the one the window
/// writes the opacity to. With another key in the first list the bar would stay as it was painted
/// first, however the page is scrolled.
#[test]
fn the_first_display_list_binds_the_scroll_bar_the_window_fades() {
    let tall = || vec![Dom::create_div().with_css("height: 900px;")];
    for (what, css, node) in [
        ("the page", "", NodeId::new(0)),
        ("a box", "height: 100px; overflow: auto;", GRID),
        ("a grid", "display: grid; height: 100px; overflow: auto;", GRID),
    ] {
        let mut lw = laid_out(css, tall());
        let first = bar(&lw, node).unwrap_or_else(|| panic!("the first list has no bar for {what}"));
        let faded = lw
            .gpu_state_manager
            .caches
            .get(&DomId::ROOT_ID)
            .and_then(|cache| {
                cache.scrollbar_opacity_key(ScrollbarOrientation::Vertical, DomId::ROOT_ID, node)
            });
        assert!(faded.is_some(), "the window has no opacity for the bar of {what}");
        assert_eq!(first.opacity_key, faded, "the key of the bar of {what} in the first list");

        lay_out(&mut lw, page(css, tall()));
        let second = bar(&lw, node).unwrap_or_else(|| panic!("the second list has no bar for {what}"));
        assert_eq!(second.opacity_key, first.opacity_key, "{what}: opacity");
        assert_eq!(second.thumb_transform_key, first.thumb_transform_key, "{what}: thumb");
        assert_eq!(second.track_bounds.0, first.track_bounds.0, "{what}: track");
        assert_eq!(second.thumb_bounds.0, first.thumb_bounds.0, "{what}: thumb");
    }
}
