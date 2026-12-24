//! The menu of a right click opens where the pointer is, and the menu of a control under the
//! control where it is on the screen - also in a box that is scrolled.
//!
//! The menu of a right click on a list's empty ground was opened for the node that was hit: it hung
//! under the ground, which ends at the foot of the window, far below the click. And a control
//! without a callback of its own (nothing for the display list to hit) was looked for where it had
//! been laid out, so its menu hung lower by as much as the list was scrolled.

use azul_core::{
    callbacks::Update,
    dom::{DomId, DomNodeId, IdOrClass, NodeId},
    events::{EventFilter, HoverEventFilter, MouseButton},
    geom::LogicalRect,
    menu::{Menu, MenuItem, StringMenuItem},
    styled_dom::NodeHierarchyItemId,
};
use azul_layout::callbacks::CallbackInfo;

use super::*;

fn menu() -> Menu {
    Menu::create(vec![MenuItem::String(StringMenuItem::create("Open".into()))].into())
}

/// The right click of the row: its context menu.
extern "C" fn on_right_click(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.open_menu(menu());
    Update::DoNothing
}

/// The left click of the row: the menu of the badge in it, the node after the row's.
extern "C" fn on_click(_data: RefAny, mut info: CallbackInfo) -> Update {
    let row = info.get_hit_node();
    let badge = row
        .node
        .into_crate_internal()
        .map(|node| NodeId::new(node.index() + 1));
    let opened = info.open_menu_for_node(
        menu(),
        DomNodeId {
            dom: row.dom,
            node: NodeHierarchyItemId::from_crate_internal(badge),
        },
    );
    assert!(opened, "the badge is laid out");
    Update::DoNothing
}

/// `body > div.box (300 x 100, scrolls) > [div 200 px high, div.row (200 x 60) > div (40 x 20)]`.
extern "C" fn page(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let row = Dom::create_div()
        .with_css("width: 200px; height: 60px; background: #dddddd;")
        .with_callback(
            EventFilter::Hover(HoverEventFilter::RightMouseUp),
            RefAny::new(()),
            on_right_click as usize,
        )
        .with_callback(
            EventFilter::Hover(HoverEventFilter::LeftMouseUp),
            RefAny::new(()),
            on_click as usize,
        )
        .with_child(Dom::create_div().with_css("width: 40px; height: 20px;"));
    Dom::create_body()
        .with_css("margin: 0px;")
        .with_child(
            Dom::create_div()
                .with_ids_and_classes(vec![IdOrClass::Class("box".into())].into())
                .with_css("width: 300px; height: 100px; overflow: auto;")
                .with_child(Dom::create_div().with_css("height: 200px;"))
                .with_child(row),
        )
}

/// The page with its box scrolled to its end: the row, laid out at y = 200, is on the screen
/// from 40 to 100.
fn scrolled() -> HeadlessWindow {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_sized(&state, page, 400.0, 300.0);
    window.regenerate_layout().expect("the first layout");
    window.regenerate_layout().expect("settle");
    let lw = window.common.layout_window.as_mut().expect("a layout window");
    let scroller = NodeId::new(1);
    lw.scroll_manager.set_scroll_position(
        DomId::ROOT_ID,
        scroller,
        LogicalPosition::new(0.0, 160.0),
        azul_core::task::Instant::now(),
    );
    let offset = lw
        .scroll_manager
        .get_current_offset(DomId::ROOT_ID, scroller)
        .unwrap_or_default();
    assert!((offset.y - 160.0).abs() < 0.5, "scrolled to its end: {offset:?}");
    window
}

/// What the menu hangs from that a click with `button` at (`x`, `y`) opens.
fn menu_of_a_click(window: &mut HeadlessWindow, button: MouseButton, x: f32, y: f32) -> LogicalRect {
    let _ = step(window, HeadlessEvent::MouseMove { x, y });
    let _ = step(window, HeadlessEvent::MouseDown { button });
    let _ = step(window, HeadlessEvent::MouseUp { button });
    let options = window
        .pending_window_creates
        .pop()
        .expect("the click opens a menu");
    crate::desktop::menu::menu_placement_of(&options)
        .expect("the window is a menu's")
        .anchor
}

#[test]
fn the_menu_of_a_right_click_in_a_scrolled_box_opens_at_the_pointer() {
    let mut window = scrolled();
    let anchor = menu_of_a_click(&mut window, MouseButton::Right, 120.0, 70.0);
    assert_eq!(
        anchor,
        LogicalRect::new(LogicalPosition::new(120.0, 70.0), LogicalSize::zero())
    );
}

#[test]
fn the_menu_of_a_node_in_a_scrolled_box_hangs_from_where_the_node_is_on_the_screen() {
    let mut window = scrolled();
    let anchor = menu_of_a_click(&mut window, MouseButton::Left, 120.0, 70.0);
    assert!(
        (anchor.origin.x).abs() < 0.5 && (anchor.origin.y - 40.0).abs() < 0.5,
        "the badge is at the row's top left, at y = 40 on the screen: {anchor:?}"
    );
    assert_eq!((anchor.size.width, anchor.size.height), (40.0, 20.0));
}
