//! A scroll box scrolls to everything that is seen in it, not only to the boxes of its children.
//!
//! CSS Overflow 3 §2.2: the scrollable overflow of a box holds the border boxes of all its
//! descendants, as far as nothing between them and the box clips them. The extent was the margin
//! boxes of the children alone: a paragraph of 100 px with something of 300 px in it was 100 px, and
//! the scroll box around it had no bar and no way to the rest.
//!
//! Every size is a box's own, so no number depends on a font; only the typing test needs one.
//! Written with the change, not run by the author.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    solver3::{layout_tree::LayoutNodeId, scrollbar::ScrollbarRequirements},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

use crate::table_markup::{body, near, node, rect};

/// What the layout says of the box `node`: its scroll bars and how far it scrolls.
fn scrolls(lw: &LayoutWindow, node: NodeId) -> (ScrollbarRequirements, LogicalSize) {
    let tree = &lw.get_layout_result(&DomId::ROOT_ID).expect("laid out").layout_tree;
    let index: LayoutNodeId = *tree
        .dom_to_layout
        .get(&node)
        .and_then(|boxes| boxes.first())
        .expect("the box is in the tree");
    let bars = tree.warm(index).and_then(|warm| warm.scrollbar_info).unwrap_or_default();
    (bars, tree.scroll_extent(index, node.index() == 0))
}

fn of_id(lw: &LayoutWindow, id: &str) -> (ScrollbarRequirements, LogicalSize) {
    scrolls(lw, node(lw, id).node.into_crate_internal().expect("a node"))
}

#[track_caller]
fn assert_extent(extent: LogicalSize, width: f32, height: f32) {
    assert!(
        near(extent.width, width, 0.1) && near(extent.height, height, 0.1),
        "the box scrolls over {extent:?}, expected {width} x {height}"
    );
}

const WIDE: &str = "<div style=\"width: 300px; height: 10px\"></div>";

#[test]
fn a_block_that_overflows_its_parent_is_reached() {
    let lw = body(&format!(
        "<div id=\"box\" style=\"width: 200px; height: 100px; padding: 10px; overflow: auto\">\
           <div style=\"width: 100px; height: 20px\"><div style=\"width: 50px\">{WIDE}</div></div>\
         </div>"
    ));
    let (bars, extent) = of_id(&lw, "box");
    assert!(bars.needs_horizontal && !bars.needs_vertical, "{bars:?}");
    // The leading padding and the 300 px: nothing follows what overflows. Down it is the padding box's own flow.
    assert_extent(extent, 310.0, 40.0);
}

#[test]
fn what_a_box_between_them_clips_is_not_reached() {
    for clip in ["hidden", "clip", "auto"] {
        let lw = body(&format!(
            "<div id=\"box\" style=\"width: 200px; height: 100px; padding: 10px; overflow: auto\">\
               <div style=\"width: 100px; height: 40px; overflow: {clip}\">{WIDE}</div>\
             </div>"
        ));
        let (bars, extent) = of_id(&lw, "box");
        assert!(!bars.needs_horizontal && !bars.needs_vertical, "{clip}: {bars:?}");
        assert_extent(extent, 120.0, 60.0);
    }
}

#[test]
fn what_overflows_into_the_end_padding_makes_no_bar() {
    let lw = body(
        "<div id=\"box\" style=\"width: 200px; height: 100px; padding: 10px; overflow: auto\">\
           <div style=\"width: 100px; height: 20px\"><div style=\"width: 207px; height: 10px\"></div></div>\
         </div>",
    );
    let (bars, _) = of_id(&lw, "box");
    assert!(!bars.needs_horizontal && !bars.needs_vertical, "{bars:?}");
}

#[test]
fn a_box_as_tall_as_its_content_is_as_tall_as_its_flow() {
    let lw = body(
        "<div id=\"box\" style=\"width: 200px\">\
           <div style=\"height: 20px\"><div style=\"height: 60px\"></div></div>\
         </div><div id=\"next\" style=\"height: 5px\"></div>",
    );
    assert!(near(rect(&lw, "box").size.height, 20.0, 0.1), "{:?}", rect(&lw, "box"));
    assert!(near(rect(&lw, "next").origin.y, 20.0, 0.1), "{:?}", rect(&lw, "next"));
}

#[test]
fn a_flex_container_reaches_what_overflows_out_of_its_items() {
    let lw = body(&format!(
        "<div id=\"box\" style=\"display: flex; width: 200px; height: 100px; padding: 10px; overflow: auto\">\
           <div style=\"width: 100px; height: 20px; flex-shrink: 0; padding-left: 5px; box-sizing: border-box\">\
             <div style=\"width: 50px\">{WIDE}</div>\
           </div>\
         </div>"
    ));
    let (bars, extent) = of_id(&lw, "box");
    assert!(bars.needs_horizontal && !bars.needs_vertical, "{bars:?}");
    assert_extent(extent, 315.0, 40.0);
}

#[test]
fn a_table_cell_is_as_large_as_its_flow() {
    let lw = body(
        "<table style=\"border-spacing: 0\"><tr><td id=\"cell\" style=\"padding: 0\">\
           <div style=\"width: 40px; height: 20px\"><div style=\"width: 90px; height: 70px\"></div></div>\
         </td></tr></table>",
    );
    let cell = rect(&lw, "cell").size;
    assert!(near(cell.width, 40.0, 0.1) && near(cell.height, 20.0, 0.1), "{cell:?}");
}

#[test]
fn the_window_reaches_what_overflows_out_of_the_page() {
    let lw = body("<div style=\"width: 100px; height: 20px\"><div style=\"width: 1200px; height: 10px\"></div></div>");
    let (bars, extent) = scrolls(&lw, NodeId::ZERO);
    assert!(bars.needs_horizontal, "{bars:?}");
    assert!(near(extent.width, 1200.0, 0.1), "{extent:?}");
}

/// body(0) > scroll box(1) > editor(2) > paragraph(3) of 50 px, on one line.
const BOX: NodeId = NodeId::new(1);
const PARAGRAPH: NodeId = NodeId::new(3);

fn editor(text: &str) -> LayoutWindow {
    let paragraph = Dom::create_div()
        .with_ids_and_classes(vec![IdOrClass::Class("p".into())].into())
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text));
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_ids_and_classes(vec![IdOrClass::Class("scroll".into())].into())
            .with_child(Dom::create_div().with_contenteditable(true).with_child(paragraph)),
    );
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { font-size: 14px; } .p { width: 50px; height: 20px; white-space: pre; } \
         .scroll { overflow: auto; width: 100px; height: 60px; padding: 10px; }",
    );
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(800.0, 600.0);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lw.current_window_state = ws.clone();
    lw.set_system_animations(false);
    lw.layout_and_generate_display_list(
        StyledDom::create(&mut dom, css),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    lw
}

/// A typed letter lengthens the line in place. The box around it says of its bars and its extent what
/// a layout of the longer text says.
#[test]
fn a_typed_letter_moves_the_end_as_a_layout_does() {
    const LINE: &str = "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww";
    let mut lw = editor(LINE);
    let (_, before) = scrolls(&lw, BOX);
    lw.focus_manager.set_focused_node(Some(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(PARAGRAPH)),
    }));
    let start = TextCursor {
        cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: 0 },
        affinity: CursorAffinity::Leading,
    };
    assert!(lw.start_editing_at(start, DomId::ROOT_ID, PARAGRAPH), "premise: an editing session opens");
    let _ = lw.record_text_input("w");
    let _ = lw.apply_text_changeset();

    let (bars, extent) = scrolls(&lw, BOX);
    let (laid_out_bars, laid_out) = scrolls(&editor(&format!("w{LINE}")), BOX);
    assert!(extent.width > before.width + 1.0, "{before:?} -> {extent:?}");
    assert!(near(extent.width, laid_out.width, 0.5), "{extent:?}, a layout says {laid_out:?}");
    assert_eq!(
        (bars.needs_horizontal, bars.needs_vertical),
        (laid_out_bars.needs_horizontal, laid_out_bars.needs_vertical)
    );
    assert!(bars.needs_horizontal, "premise: the line is wider than the box");
}
