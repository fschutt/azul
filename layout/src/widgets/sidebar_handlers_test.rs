//! The sidebar's pointer handlers, fired as the engine fires them on the DOM the widget builds: a row's click, long
//! press and right click, a rail button's tooltip, and the swipe inward from the rail that opens the drawer (by a
//! mouse or by a finger).

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use super::*;
use crate::widgets::{roving::test_support as rv, sidebar_layout::EDGE_SWIPE_PX};

type Log = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

fn log() -> Log {
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))
}

fn heard(log: &Log) -> Vec<String> {
    log.lock().expect("log").clone()
}

extern "C" fn record(mut data: RefAny, _: CallbackInfo, e: SidebarEvent) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(format!("{:?} {} {}", e.kind, e.index, e.tag));
    }
    Update::DoNothing
}

fn sidebar(state: SidebarState, log: &Log) -> Sidebar {
    let mailboxes = SidebarSection::create(AzString::from("Mailboxes"))
        .with_row(SidebarRow::create(AzString::from("Inbox")).with_icon(AzString::from("inbox")).with_tag(3))
        .with_row(SidebarRow::create(AzString::from("Archive")).with_icon(AzString::from("archive")).with_tag(4));
    Sidebar::create()
        .with_section(mailboxes)
        .with_state(state)
        .with_form(FormFactor::Desktop)
        .with_on_event(RefAny::new(log.clone()), record as SidebarOnEventCallbackType)
}

fn node(idx: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
    }
}

/// The nodes that carry `class`, in document order.
fn with_class(styled: &StyledDom, class: &str) -> Vec<DomNodeId> {
    let nodes = styled.node_data.as_container();
    (0..nodes.len()).filter(|i| nodes[NodeId::new(*i)].has_class(class)).map(node).collect()
}

fn hover(event: HoverEventFilter) -> EventFilter {
    EventFilter::Hover(event)
}

fn window(event: WindowEventFilter) -> EventFilter {
    EventFilter::Window(event)
}

#[test]
fn a_row_reports_a_click_a_long_press_and_a_right_click() {
    let heard_by = log();
    let styled = StyledDom::create_from_dom(sidebar(SidebarState::Expanded, &heard_by).dom());
    let rows = with_class(&styled, SIDEBAR_ROW_CLASS);
    assert_eq!(rows.len(), 2);
    rv::fire(&styled, rows[1], hover(HoverEventFilter::Click)).expect("a row takes the click");
    rv::fire(&styled, rows[1], hover(HoverEventFilter::LongPress)).expect("a row takes the long press");
    rv::fire(&styled, rows[0], hover(HoverEventFilter::RightMouseUp)).expect("a row takes the right click");
    assert_eq!(
        heard(&heard_by),
        vec!["RowClicked 1 4".to_string(), "RowLongPressed 1 4".to_string(), "RowMenuRequested 0 3".to_string()],
        "each names the row's place and its tag"
    );
}

#[test]
fn a_rail_button_reports_a_click_and_a_right_click() {
    let heard_by = log();
    let styled = StyledDom::create_from_dom(sidebar(SidebarState::Rail, &heard_by).dom());
    let buttons = with_class(&styled, SIDEBAR_BUTTON_CLASS);
    assert_eq!(buttons.len(), 2);
    rv::fire(&styled, buttons[1], hover(HoverEventFilter::Click)).expect("a button takes the click");
    rv::fire(&styled, buttons[0], hover(HoverEventFilter::RightMouseUp)).expect("a button takes the right click");
    assert_eq!(heard(&heard_by), vec!["RowClicked 1 4".to_string(), "RowMenuRequested 0 3".to_string()]);
}

#[test]
fn a_rail_button_says_its_name_while_the_pointer_is_on_it_and_after_a_long_press() {
    let heard_by = log();
    let styled = StyledDom::create_from_dom(sidebar(SidebarState::Rail, &heard_by).dom());
    let button = with_class(&styled, SIDEBAR_BUTTON_CLASS)[1];
    let shown = rv::tooltips;
    let (_, enter) = rv::fire(&styled, button, hover(HoverEventFilter::MouseEnter)).expect("the pointer arrives");
    assert_eq!(shown(&enter), vec!["Archive".to_string()]);
    let (_, leave) = rv::fire(&styled, button, hover(HoverEventFilter::MouseLeave)).expect("the pointer leaves");
    assert!(rv::tooltip_hidden(&leave), "the name goes with the pointer");
    assert!(shown(&leave).is_empty());
    let (_, held) = rv::fire(&styled, button, hover(HoverEventFilter::LongPress)).expect("a finger has no hover");
    assert_eq!(shown(&held), vec!["Archive".to_string()], "a finger sees the name by holding the button");
}

/// A point `dx` inward from the rail's edge, `dy` down.
fn inward(dx: f32, dy: f32) -> (f32, f32) {
    let sign = sidebar_edge(BUILT_FOR).inward();
    (100.0 + dx * sign, 300.0 + dy)
}

#[test]
fn a_swipe_inward_from_the_rail_by_the_mouse_asks_for_the_drawer_once() {
    let heard_by = log();
    let styled = StyledDom::create_from_dom(sidebar(SidebarState::Rail, &heard_by).dom());
    let root = node(0);
    let start = inward(0.0, 0.0);
    rv::fire_in(&styled, root, hover(HoverEventFilter::MouseDown), rv::mouse_at(start, true), start)
        .expect("the press lands on the rail");

    let short = inward(EDGE_SWIPE_PX / 2.0, 0.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::MouseMove), rv::mouse_at(short, true), short)
        .expect("the window's moves are followed");
    assert!(heard(&heard_by).is_empty(), "a short drag is no swipe");

    let sideways = inward(EDGE_SWIPE_PX * 2.0, EDGE_SWIPE_PX * 3.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::MouseMove), rv::mouse_at(sideways, true), sideways)
        .expect("moves");
    assert!(heard(&heard_by).is_empty(), "a drag that is mostly down is a scroll");

    let loose = inward(EDGE_SWIPE_PX * 3.0, 0.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::MouseMove), rv::mouse_at(loose, false), loose)
        .expect("moves");
    assert!(heard(&heard_by).is_empty(), "a move with the button up is nobody's swipe");

    let far = inward(EDGE_SWIPE_PX * 3.0, 0.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::MouseMove), rv::mouse_at(far, true), far).expect("moves");
    assert_eq!(heard(&heard_by), vec!["StateChanged 0 0".to_string()]);
    rv::fire_in(&styled, root, window(WindowEventFilter::MouseMove), rv::mouse_at(far, true), far).expect("moves");
    assert_eq!(heard(&heard_by).len(), 1, "once per gesture");
}

#[test]
fn the_end_of_a_swipe_forgets_where_it_began() {
    let heard_by = log();
    let styled = StyledDom::create_from_dom(sidebar(SidebarState::Rail, &heard_by).dom());
    let root = node(0);
    let start = inward(0.0, 0.0);
    rv::fire_in(&styled, root, hover(HoverEventFilter::MouseDown), rv::mouse_at(start, true), start).expect("press");
    rv::fire_in(&styled, root, window(WindowEventFilter::MouseUp), rv::mouse_at(start, false), start)
        .expect("the release is followed wherever the pointer is");
    let far = inward(EDGE_SWIPE_PX * 3.0, 0.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::MouseMove), rv::mouse_at(far, true), far).expect("moves");
    assert!(heard(&heard_by).is_empty(), "a later drag that began elsewhere is no swipe");
}

#[test]
fn a_swipe_inward_from_the_rail_by_a_finger_asks_for_the_drawer() {
    let heard_by = log();
    let styled = StyledDom::create_from_dom(sidebar(SidebarState::Rail, &heard_by).dom());
    let root = node(0);
    let start = inward(0.0, 0.0);
    rv::fire_in(&styled, root, hover(HoverEventFilter::TouchStart), rv::finger_at(start), start)
        .expect("the touch lands on the rail");
    let near = inward(EDGE_SWIPE_PX / 2.0, 0.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::TouchMove), rv::finger_at(near), near).expect("moves");
    assert!(heard(&heard_by).is_empty());
    let far = inward(EDGE_SWIPE_PX * 3.0, 0.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::TouchMove), rv::finger_at(far), far).expect("moves");
    assert_eq!(heard(&heard_by), vec!["StateChanged 0 0".to_string()], "a finger needs no button");
    rv::fire_in(&styled, root, window(WindowEventFilter::TouchEnd), rv::finger_at(far), far).expect("lifts");
    let again = inward(EDGE_SWIPE_PX * 4.0, 0.0);
    rv::fire_in(&styled, root, window(WindowEventFilter::TouchMove), rv::finger_at(again), again).expect("moves");
    assert_eq!(heard(&heard_by).len(), 1, "the lifted finger's gesture is over");
}

#[test]
fn a_sidebar_nobody_listens_to_has_no_swipe() {
    let dom = Sidebar::create()
        .with_section(SidebarSection::create(AzString::from("A")).with_row(SidebarRow::create(AzString::from("One"))))
        .with_state(SidebarState::Rail)
        .with_form(FormFactor::Desktop)
        .dom();
    let styled = StyledDom::create_from_dom(dom);
    let start = inward(0.0, 0.0);
    assert!(
        rv::fire_in(&styled, node(0), hover(HoverEventFilter::MouseDown), rv::mouse_at(start, true), start).is_none(),
        "no callback, no handler to run"
    );
}
