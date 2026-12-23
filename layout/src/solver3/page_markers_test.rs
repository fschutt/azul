//! Opacity, filters and transforms on a page: a box keeps them when the canvas is cut
//! into pages (they were dropped, and a page showed a box at half opacity solid), and
//! every page opens and closes them for itself.

use azul_core::{resources::TransformKey, transform::ComputedTransform3D};
use azul_css::props::style::filter::StyleFilter;

use super::*;
use crate::solver3::pagination::{TableHeaderInfo, TableHeaderTracker};

fn area(y: f32, height: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(0.0, y), LogicalSize::new(100.0, height))
}

fn filled(y: f32, height: f32) -> DisplayListItem {
    DisplayListItem::Rect {
        bounds: area(y, height).into(),
        color: ColorU::BLACK,
        border_radius: BorderRadius::default(),
    }
}

fn half_opacity(y: f32, height: f32) -> DisplayListItem {
    DisplayListItem::PushOpacity {
        bounds: area(y, height).into(),
        opacity: 0.5,
        opacity_key: None,
        mix_blend_mode: StyleMixBlendMode::Normal,
    }
}

fn twice_as_large(y: f32, height: f32) -> DisplayListItem {
    DisplayListItem::PushReferenceFrame {
        transform_key: TransformKey::unique(),
        initial_transform: ComputedTransform3D::new_scale(2.0, 2.0, 1.0),
        bounds: area(y, height).into(),
    }
}

/// The pages of 200 px that `items` makes.
fn pages(items: Vec<DisplayListItem>, table_headers: TableHeaderTracker) -> Vec<DisplayList> {
    let config = SlicerConfig {
        table_headers,
        ..SlicerConfig::simple(200.0)
    };
    let list = DisplayList {
        node_mapping: vec![None; items.len()],
        items,
        ..DisplayList::default()
    };
    paginate_display_list_with_slicer_and_breaks(list, &config, &RendererResources::default())
        .expect("the pages")
}

fn structure(page: &DisplayList) -> Vec<&'static str> {
    page.items
        .iter()
        .map(|item| match item {
            DisplayListItem::PushOpacity { .. } => "opacity(",
            DisplayListItem::PopOpacity => ")opacity",
            DisplayListItem::PushFilter { .. } => "filter(",
            DisplayListItem::PopFilter => ")filter",
            DisplayListItem::PushReferenceFrame { .. } => "transform(",
            DisplayListItem::PopReferenceFrame => ")transform",
            DisplayListItem::PushClip { .. } => "clip(",
            DisplayListItem::PopClip => ")clip",
            DisplayListItem::Rect { .. } => "rect",
            _ => "other",
        })
        .collect()
}

/// `(top, height)` of the first item that `wanted` takes.
fn place(page: &DisplayList, wanted: fn(&DisplayListItem) -> bool) -> (f32, f32) {
    let bounds = page
        .items
        .iter()
        .find(|item| wanted(item))
        .and_then(DisplayListItem::bounds)
        .expect("the item is on the page");
    (bounds.origin.y, bounds.size.height)
}

#[test]
fn a_box_over_a_page_break_keeps_its_opacity_and_its_filter_on_both_pages() {
    let pages = pages(
        vec![
            half_opacity(50.0, 300.0),
            DisplayListItem::PushFilter {
                bounds: area(50.0, 300.0).into(),
                filters: vec![StyleFilter::Blur(Default::default())],
            },
            filled(60.0, 280.0),
            DisplayListItem::PopFilter,
            DisplayListItem::PopOpacity,
            filled(450.0, 20.0),
        ],
        TableHeaderTracker::new(),
    );
    let whole = ["opacity(", "filter(", "rect", ")filter", ")opacity"];
    assert_eq!(structure(&pages[0]), whole);
    assert_eq!(structure(&pages[1]), whole);
    assert_eq!(structure(&pages[2]), ["rect"], "nothing of the box is on this page");
    let opacity = |item: &DisplayListItem| matches!(item, DisplayListItem::PushOpacity { opacity, .. } if *opacity == 0.5);
    assert_eq!(place(&pages[0], opacity), (50.0, 150.0));
    assert_eq!(place(&pages[1], opacity), (0.0, 150.0));
}

/// A transform turns about the corner of its box: the box is moved with the page and not
/// cut at its edge.
#[test]
fn a_transform_keeps_its_corner_on_every_page() {
    let pages = pages(
        vec![
            twice_as_large(150.0, 100.0),
            filled(150.0, 100.0),
            DisplayListItem::PopReferenceFrame,
        ],
        TableHeaderTracker::new(),
    );
    let frame = |item: &DisplayListItem| matches!(item, DisplayListItem::PushReferenceFrame { .. });
    for page in &pages[..2] {
        assert_eq!(structure(page), ["transform(", "rect", ")transform"]);
    }
    assert_eq!(place(&pages[0], frame), (150.0, 100.0));
    assert_eq!(place(&pages[1], frame), (-50.0, 100.0), "the corner is on the page before");
}

/// The content of a page goes down by the height of a repeated table head, and what cuts
/// it goes with it: a cell with `overflow: hidden` was cut where it stood without the head.
#[test]
fn a_clip_goes_down_with_the_row_under_a_repeated_table_head() {
    let mut heads = TableHeaderTracker::new();
    heads.register_table_header(TableHeaderInfo {
        table_node_index: 1,
        table_start_y: 0.0,
        table_end_y: 380.0,
        thead_items: vec![filled(0.0, 25.0)],
        thead_height: 25.0,
        thead_offset_y: 0.0,
    });
    let clip = |y: f32, height: f32| DisplayListItem::PushClip {
        bounds: area(y, height).into(),
        border_radius: BorderRadius::default(),
    };
    let pages = pages(
        vec![
            clip(0.0, 380.0),
            clip(230.0, 20.0),
            filled(230.0, 20.0),
            DisplayListItem::PopClip,
            DisplayListItem::PopClip,
        ],
        heads,
    );
    let page = pages.last().expect("a second page");
    assert_eq!(structure(page), ["rect", "clip(", "clip(", "rect", ")clip", ")clip"]);
    let of_the_cell: Vec<(f32, f32)> = page.items[1..4]
        .iter()
        .filter_map(DisplayListItem::bounds)
        .map(|b| (b.origin.y, b.size.height))
        .collect();
    let row = of_the_cell[2];
    assert_eq!(of_the_cell[1], row, "the clip of the cell is where the cell is");
    let around = of_the_cell[0];
    assert!(
        around.0 <= row.0 && around.0 + around.1 >= row.0 + row.1,
        "the clip of the table lets the row through: {around:?} {row:?}"
    );
}
