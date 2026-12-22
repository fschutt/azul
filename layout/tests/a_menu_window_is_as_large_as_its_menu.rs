//! A window as large as its page (a menu, a tooltip) has room for all of it: the frame's border and what
//! stands behind the last entry, too. It came out short by them, so one scroll bar appeared, took its room and
//! brought the other one, and the last entry of a menu lay behind it (`AzDrive`, a right click on a drive).

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_layout::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};
use rust_fontconfig::FcFontCache;

/// A menu as the engine draws one: a frame with a border and paddings, entries of their own widths.
fn menu(entries: usize) -> StyledDom {
    let mut frame = Dom::create_div()
        .with_class("frame".into())
        .with_css("border: 1px solid black; padding: 4px 0px; display: flex; flex-direction: column;");
    for i in 0..entries {
        let entry = Dom::create_div().with_css(&format!("width: {}px; height: 20.5px;", 100 + 7 * (i % 5)));
        let row = Dom::create_div().with_css("display: flex; flex-direction: row; padding: 4px 12px;").with_child(entry);
        frame.add_child(row);
    }
    let mut body = Dom::create_body().with_css("margin: 0px; padding: 0px;").with_child(frame);
    StyledDom::create(&mut body, azul_css::css::Css::empty())
}

fn window(size: LogicalSize, dpi: u32, entries: usize) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    let mut state = FullWindowState::default();
    state.size.dimensions = size;
    state.size.dpi = dpi;
    lw.current_window_state = state.clone();
    lw.layout_and_generate_display_list(
        menu(entries),
        &state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("laid out");
    lw
}

fn frame_of(lw: &LayoutWindow) -> LogicalRect {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    let is_the_frame = |n: &NodeId| nodes[*n].get_ids_and_classes().iter().any(|c| c.as_class() == Some("frame"));
    let node = (0..nodes.len()).map(NodeId::new).find(is_the_frame).expect("the frame");
    lw.get_node_layout_rect(DomNodeId { dom: DomId::ROOT_ID, node: Some(node).into() }).expect("laid out")
}

#[test]
fn the_window_has_room_for_the_frame_and_the_last_entry() {
    // The widest entry, its paddings and the border; the rows, the paddings and the border.
    let (width, height) = (128.0 + 24.0 + 2.0, 11.0 * 28.5 + 8.0 + 2.0);
    for dpi in [96, 120, 192] {
        // Whatever size the window had while it was measured: an estimate too small, or too large.
        for before in [LogicalSize::new(16.0, 16.0), LogicalSize::new(176.0, 300.0), LogicalSize::new(900.0, 900.0)] {
            let size = window(before, dpi, 11).size_of_the_page().expect("a page");
            let pixel = 96.0 / dpi as f32;
            assert!(size.width >= width - 0.01 && size.width < width + pixel + 0.01, "{dpi} dpi, {before:?}: {size:?}");
            assert!(size.height >= height - 0.01 && size.height < height + pixel + 0.01, "{dpi} dpi, {before:?}: {size:?}");
            // In a window of that size everything shows, without a scroll bar beside it.
            let lw = window(size, dpi, 11);
            let frame = frame_of(&lw);
            assert!((frame.size.width - size.width).abs() < 0.01, "{dpi} dpi: no bar takes room: {frame:?} in {size:?}");
            let bottom = frame.origin.y + frame.size.height;
            assert!(bottom <= size.height + 0.01, "{dpi} dpi: {frame:?} in {size:?}");
        }
    }
}
