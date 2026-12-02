//! A caret that follows typing stays above the on-screen keyboard.
//!
//! The caret reveal (`LayoutWindow::scroll_selection_into_view`) measures against its own scroll container, and the keyboard
//! overlays the window without being part of it: typing in the lower half of a tall field kept the caret under the keyboard.
//! The reveal aims at the part of the container above the keyboard's top edge, as the reveal of a focused node does.
//!
//! The editable is a 500 px box at the top of a 600 px window, holding more lines than it shows.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::Instant,
};
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    managers::scroll_into_view::ScrollIntoViewBehavior,
    window::{LayoutWindow, ScrollMode, SelectionScrollType},
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 14px; width: 600px; } .box { display: block; width: 600px; height: 500px; \
                   overflow-y: scroll; } .line { display: block; }";

const LINES: usize = 60;
const EDITABLE: usize = 1;
/// The line the caret is on: its bottom is below the 500 px box's bottom edge, and the box has room to scroll further than the keyboard needs.
const CARET_LINE: usize = 33;

fn now() -> Instant {
    Instant::from(std::time::Instant::now())
}

fn keyboard(px: f32) -> SafeAreaInsets {
    SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(px)),
        ..SafeAreaInsets::default()
    }
}

fn window() -> LayoutWindow {
    let class: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class("box".into())].into();
    let mut editable = Dom::create_div().with_ids_and_classes(class).with_contenteditable(true);
    for i in 0..LINES {
        let line_class: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class("line".into())].into();
        editable = editable.with_child(
            Dom::create_div()
                .with_ids_and_classes(line_class)
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(format!("line {i}"))),
        );
    }
    let mut dom = Dom::create_body().with_child(editable);
    let (css, _) = azul_css::parser2::new_from_str(CSS);
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    // Animations off: the reveal takes the instant path and the offset moves at once.
    lw.system_animations_override = Some(azul_core::resources::SystemAnimations::disabled());
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(800.0, 600.0);
    lw.current_window_state = window_state.clone();
    lw.layout_and_generate_display_list(
        styled_dom,
        &window_state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .unwrap();
    azul_layout::managers::scroll_registration::register_scroll_nodes(&mut lw, &now());
    lw
}

fn offset_y(lw: &LayoutWindow) -> f32 {
    lw.scroll_manager
        .get_current_offset(DomId::ROOT_ID, NodeId::new(EDITABLE))
        .map_or(0.0, |o| o.y)
}

/// Type at the caret on `CARET_LINE` and let the caret follow, as the shells do after a keystroke.
fn type_at_the_caret(lw: &mut LayoutWindow) {
    // body(0) > editable(1) > [line div, text] * LINES: the text leaf of line i is node 3 + 2 i.
    let text = NodeId::new(3 + 2 * CARET_LINE);
    lw.focus_manager.set_focused_node(Some(DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(text)),
    }));
    lw.start_editing_at(
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: 0,
            },
            affinity: CursorAffinity::Leading,
        },
        DomId::ROOT_ID,
        text,
        0,
    );
    let _ = lw.record_text_input("X");
    let _ = lw.apply_text_changeset();
    let scrolled = lw.scroll_selection_into_view(SelectionScrollType::Cursor, ScrollMode::Instant);
    assert!(scrolled, "the caret is below the box's visible part: the reveal moved the view");
}

/// The keyboard covers y >= 300 of the window, 200 px of the 500 px box: the view scrolls 200 px further than it does without the keyboard.
///
/// Mutation: the caret reveal measuring the whole box (the state before this change): both offsets are equal.
#[test]
fn a_caret_that_follows_typing_stays_above_the_keyboard() {
    let mut without = window();
    type_at_the_caret(&mut without);
    let plain = offset_y(&without);
    assert!(plain > 0.0, "harness: the caret is below the box's bottom edge, so the view moves ({plain})");

    let mut with = window();
    // up before anybody is focused: the setter has no node to reveal, the caret reveal is what is measured
    with.set_safe_area_insets(keyboard(300.0), now(), ScrollIntoViewBehavior::Instant);
    type_at_the_caret(&mut with);
    let lifted = offset_y(&with);
    assert!(
        (lifted - plain - 200.0).abs() < 2.0,
        "200 px of the box are under the keyboard: {plain} without it, {lifted} with it"
    );
}

/// A keyboard that covers nothing of the box (it starts below it) moves the reveal by nothing.
#[test]
fn a_keyboard_below_the_box_leaves_the_caret_reveal_as_it_was() {
    let mut without = window();
    type_at_the_caret(&mut without);
    let plain = offset_y(&without);

    let mut with = window();
    with.set_safe_area_insets(keyboard(60.0), now(), ScrollIntoViewBehavior::Instant);
    type_at_the_caret(&mut with);
    assert!((offset_y(&with) - plain).abs() < 0.5, "the keyboard starts at y = 540, below the box's 500: {plain} against {}", offset_y(&with));
}
