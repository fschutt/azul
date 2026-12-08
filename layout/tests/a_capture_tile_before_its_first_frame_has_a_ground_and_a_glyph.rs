//! A camera or screen tile that has no frame yet is no empty rectangle: it is a dark ground with
//! the glyph of its device in the middle.
//!
//! The tile is an `<img>` node (the frames reach it as images on that node), so the ground is its
//! own background and the glyph is a child under the tile's picture: a child with a negative
//! `z-index` in a tile that is a stacking context. The first frame covers both, and nothing has
//! to take the glyph away. These tests say where the ground and the glyph box lie, and that the
//! app's own style, which comes after the widget's, wins.
//!
//! What the glyph looks like depends on the icon pack of the app, so the pictures of the widgets
//! page (every look, both widgets) are where it is seen; here it is the boxes.

#![cfg(all(feature = "cpurender", feature = "text_layout", feature = "widgets"))]

use azul_core::{
    camera::CameraConfig,
    dom::{Dom, DomId, NodeId, NodeType},
    geom::LogicalSize,
    resources::RendererResources,
    screencap::ScreenCaptureConfig,
    styled_dom::StyledDom,
};
use azul_css::props::basic::ColorU;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    solver3::display_list::DisplayListItem,
    widgets::{camera::CameraWidget, screencap::ScreenCaptureWidget},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// The ground of an idle tile (`#1a1b1e`).
static GROUND: ColorU = ColorU::new(0x1a, 0x1b, 0x1e, 255);

/// `tile` in a 600 by 400 window, sized by `css` as an app sizes it.
fn laid_out(tile: Dom, css: &str) -> LayoutWindow {
    let mut dom = Dom::create_body().with_child(tile.with_css(css));
    let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(600.0, 400.0);
    lw.current_window_state = ws.clone();
    let rr = RendererResources::default();
    let sc = ExternalSystemCallbacks::rust_internal();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(styled_dom, &ws, &rr, &sc, &mut dbg)
        .unwrap();
    lw
}

/// The node ids of the tile (the image) and of its glyph box (the div under it).
fn tile_and_box(lw: &LayoutWindow) -> (NodeId, NodeId) {
    let result = &lw.layout_results[&DomId::ROOT_ID];
    let nodes = result.styled_dom.node_data.as_container();
    let tile = nodes
        .iter()
        .position(|nd| matches!(nd.get_node_type(), NodeType::Image(_)))
        .expect("the tile is an Image node");
    let glyph_box = nodes
        .iter()
        .enumerate()
        .skip(tile + 1)
        .find_map(|(at, nd)| matches!(nd.get_node_type(), NodeType::Div).then_some(at))
        .expect("the tile holds the box of its glyph");
    (NodeId::new(tile), NodeId::new(glyph_box))
}

/// A box as `(x, y, width, height)`.
type Boxed = (f32, f32, f32, f32);

/// A filled rectangle of the display list: its place in the list, its box and its color.
type Filled = (usize, Boxed, ColorU);

/// The box of a node as `(x, y, width, height)`: the layout counts whole pixels, the display list
/// has floats, and the boxes here are whole pixels.
#[allow(clippy::cast_precision_loss)]
fn rect_of(lw: &LayoutWindow, node: NodeId) -> Boxed {
    let b = lw
        .get_node_bounds(DomId::ROOT_ID, node)
        .expect("the node has bounds");
    (
        b.origin.x as f32,
        b.origin.y as f32,
        b.size.width as f32,
        b.size.height as f32,
    )
}

/// The items of the display list: the filled rectangles `(index, bounds, color)`, and the index of
/// the first image item.
fn painted(lw: &LayoutWindow) -> (Vec<Filled>, Option<usize>) {
    let mut rects = Vec::new();
    let mut image = None;
    for (at, item) in lw.layout_results[&DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .enumerate()
    {
        match item {
            DisplayListItem::Rect { bounds, color, .. } => rects.push((
                at,
                (bounds.0.origin.x, bounds.0.origin.y, bounds.0.size.width, bounds.0.size.height),
                *color,
            )),
            DisplayListItem::Image { .. } if image.is_none() => image = Some(at),
            _ => {}
        }
    }
    (rects, image)
}

fn tiles() -> [(&'static str, Dom); 2] {
    [
        ("camera", CameraWidget::create(CameraConfig::default()).dom()),
        ("screen", ScreenCaptureWidget::create(ScreenCaptureConfig::default()).dom()),
    ]
}

#[test]
fn the_glyph_box_is_as_large_as_the_tile_and_lies_on_it() {
    for (name, tile) in tiles() {
        let lw = laid_out(tile, "width: 320px; height: 180px;");
        let (tile, glyph_box) = tile_and_box(&lw);
        let on_tile = rect_of(&lw, tile);
        assert_eq!((on_tile.2, on_tile.3), (320.0, 180.0), "{name}: the tile is the size the app gave");
        assert_eq!(rect_of(&lw, glyph_box), on_tile, "{name}: the glyph box covers the tile");
    }
}

#[test]
fn the_ground_is_painted_on_the_tile_before_its_picture() {
    for (name, tile) in tiles() {
        let lw = laid_out(tile, "width: 320px; height: 180px;");
        let (tile, _) = tile_and_box(&lw);
        let (rects, image) = painted(&lw);
        let on_tile = rect_of(&lw, tile);
        let ground = rects
            .iter()
            .find(|(_, bounds, color)| *color == GROUND && *bounds == on_tile)
            .unwrap_or_else(|| panic!("{name}: no dark ground on the tile {on_tile:?} in {rects:?}"));
        let image = image.unwrap_or_else(|| panic!("{name}: the tile has no picture item"));
        assert!(ground.0 < image, "{name}: the ground ({}) is under the picture ({image})", ground.0);
    }
}

#[test]
fn the_apps_own_background_wins_over_the_ground() {
    for (name, tile) in tiles() {
        let lw = laid_out(tile, "width: 320px; height: 180px; background-color: #ff0000;");
        let (tile, _) = tile_and_box(&lw);
        let (rects, _) = painted(&lw);
        let on_tile = rect_of(&lw, tile);
        assert!(
            rects
                .iter()
                .any(|(_, bounds, color)| *bounds == on_tile && *color == ColorU::new(255, 0, 0, 255)),
            "{name}: the app's red is on the tile: {rects:?}"
        );
        assert!(
            !rects.iter().any(|(_, _, color)| *color == GROUND),
            "{name}: the widget's ground is gone where the app has its own: {rects:?}"
        );
    }
}
