//! A caret inside a `VirtualView` (a document, a code editor) stays above the on-screen keyboard.
//!
//! The scroll box of such a caret is a box of the view's own dom, whose rects are in that dom's space. The keyboard's top edge is
//! the window's, so the box's viewport is lifted to the window through the view that mounts its dom (`nested_dom_rect_to_window`)
//! before the part below the keyboard is cut from it.
//!
//! The fixture is the one of `caret_reveal_and_session_identity.rs`: a view at the window's top-left corner whose dom holds an 80 px
//! scroller with a long editable in it, so the scroller's viewport is the window's y 0..80.

use azul_core::{
    callbacks::{VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId, OptionDom},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    refany::RefAny,
    resources::{RendererResources, SystemAnimations},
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

// The nested arena: root(0) > scroller(1) > [ sidebar(2) > text(3), editor(4) > text(5) ].
const NESTED_SCROLLER: usize = 1;
const NESTED_SIDEBAR: usize = 2;
const NESTED_EDITOR: usize = 4;
const NESTED_TEXT: usize = 5;

/// The root arena is a chain deep enough to have a node at every nested index: body(0) > w(1) > w(2) > w(3) > view host(4).
const ROOT_CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 14px; } .w { display: block; } .vv { display: block; width: 600px; \
                        height: 500px; overflow: hidden; }";

fn with_class(dom: Dom, class: &'static str) -> Dom {
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class(class.into())].into();
    dom.with_ids_and_classes(ids)
}

fn text(s: &str) -> Dom {
    Dom::create_text_do_not_use_without_block_level_wrapper(s)
}

fn now() -> Instant {
    Instant::from(std::time::Instant::now())
}

fn keyboard(px: f32) -> SafeAreaInsets {
    SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(px)),
        ..SafeAreaInsets::default()
    }
}

extern "C" fn nested_view(_data: RefAny, _info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let mut editor = Dom::create_div().with_css("display: block; width: 280px;");
    editor.set_contenteditable(true);
    let long = "the caret sits far below the fold of its own container ".repeat(20);
    let editor = editor.with_child(text(long.as_str()));
    let sidebar = Dom::create_div()
        .with_css("display: block; width: 120px; height: 60px; overflow-y: scroll;")
        .with_child(text("sidebar"));
    let scroller = Dom::create_div()
        .with_css("display: block; width: 300px; height: 80px; overflow-y: scroll;")
        .with_child(sidebar)
        .with_child(editor);
    VirtualViewReturn {
        dom: OptionDom::Some(Dom::create_div().with_css("display: block;").with_child(scroller)),
        materialized: LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(600.0, 500.0)),
        virtual_rect: LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(600.0, 500.0)),
    }
}

fn seed_scroll(lw: &mut LayoutWindow, dom: DomId, node: usize, container_h: f32, content_h: f32) {
    let n = NodeId::new(node);
    lw.scroll_manager.update_node_bounds(
        dom,
        n,
        LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(600.0, container_h)),
        LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(600.0, content_h)),
        now(),
    );
    lw.scroll_manager
        .set_scroll_position_unclamped(dom, n, LogicalPosition::zero(), now());
}

fn dom_node(dom: DomId, node: usize) -> DomNodeId {
    DomNodeId {
        dom,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(node))),
    }
}

/// The window (800 x 600) with the view mounted, the keyboard up when `keyboard_px` is given, and the caret revealed: the nested scroller's offset.
fn offset_after_the_reveal(keyboard_px: Option<f32>) -> f32 {
    let host = with_class(
        Dom::create_virtual_view(RefAny::new(0u32), VirtualViewCallback::create(nested_view)),
        "vv",
    );
    let chain = with_class(Dom::create_div(), "w").with_child(
        with_class(Dom::create_div(), "w").with_child(with_class(Dom::create_div(), "w").with_child(host)),
    );
    let mut dom = Dom::create_body().with_child(chain);
    let (css, _) = azul_css::parser2::new_from_str(ROOT_CSS);
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    // Animations off: the reveal takes the instant path and the offset moves at once.
    lw.system_animations_override = Some(SystemAnimations::disabled());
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
    let nested = lw
        .virtual_view_manager
        .get_nested_dom_id(DomId::ROOT_ID, NodeId::new(4))
        .expect("the virtual view mounted a nested dom");

    seed_scroll(&mut lw, nested, NESTED_SCROLLER, 80.0, 900.0);
    seed_scroll(&mut lw, nested, NESTED_SIDEBAR, 60.0, 400.0);
    if let Some(px) = keyboard_px {
        // up before anybody is focused: the setter has no node to reveal, the caret reveal is what is measured
        lw.set_safe_area_insets(keyboard(px), now(), ScrollIntoViewBehavior::Instant);
    }
    lw.focus_manager.set_focused_node(Some(dom_node(nested, NESTED_EDITOR)));
    let tree = &lw.get_layout_result(&nested).expect("layout result").layout_tree;
    let index = tree
        .dom_to_layout
        .get(&NodeId::new(NESTED_EDITOR))
        .and_then(|indices| indices.first())
        .expect("the editor has a layout box");
    let cursor = tree
        .materialized_inline_layout_for_node(index.index())
        .expect("the editor establishes an inline layout")
        .get_last_cluster_cursor()
        .expect("the editor has clusters");
    lw.start_editing_at(cursor, nested, NodeId::new(NESTED_TEXT), 0);
    assert!(
        lw.scroll_selection_into_view(SelectionScrollType::Cursor, ScrollMode::Instant),
        "the caret is far below the nested scroller: a reveal happens"
    );
    lw.scroll_manager
        .get_current_offset(nested, NodeId::new(NESTED_SCROLLER))
        .map_or(0.0, |o| o.y)
}

/// The scroller's viewport is the window's y 0..80. A keyboard of 560 px starts at y = 40 and covers its lower 40 px: the caret is revealed within the
/// upper 40, the view scrolls 40 px further than it does without the keyboard.
///
/// Mutation: the view's box not lifted to the window (no cut for a caret in a view, the state of this change's first version): both offsets are equal.
#[test]
fn a_caret_in_a_view_stays_above_the_keyboard() {
    let plain = offset_after_the_reveal(None);
    assert!(plain > 0.0, "harness: the caret is far below the 80 px scroller, so the view moves ({plain})");
    let lifted = offset_after_the_reveal(Some(560.0));
    assert!(
        (lifted - plain - 40.0).abs() < 2.0,
        "40 px of the scroller are under the keyboard: {plain} without it, {lifted} with it"
    );
}

/// A keyboard below the scroller (it starts at y = 540, the scroller ends at 80) leaves the reveal as it was.
#[test]
fn a_keyboard_below_the_view_leaves_the_caret_reveal_as_it_was() {
    let plain = offset_after_the_reveal(None);
    let with = offset_after_the_reveal(Some(60.0));
    assert!((with - plain).abs() < 0.5, "{plain} against {with}");
}
