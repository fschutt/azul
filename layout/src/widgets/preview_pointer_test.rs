//! The Preview's pointer handlers, fired as the engine fires them on the DOM the widget builds: a drag of the right
//! dock's border and of the bottom pane's grip, by a mouse and by a finger, a tap on the grip, a pointer that leaves
//! with the button up, and the (?) buttons of the header.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use super::*;
use crate::{callbacks::CallbackChange, widgets::roving::test_support as rv};

type Log = std::sync::Arc<std::sync::Mutex<Vec<PreviewEvent>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, event: PreviewEvent) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(event);
    }
    Update::DoNothing
}

fn told(log: &Log) -> Vec<PreviewEvent> {
    log.lock().expect("log").clone()
}

/// The container the Preview stands in: laid out 800 x 600 at the window's origin.
const CONTAINER: (f32, f32) = (800.0, 600.0);
const LAID_OUT: [(usize, (f32, f32)); 1] = [(0, CONTAINER)];

fn preview(dock: PreviewDock, form: FormFactor, log: &Log) -> Preview {
    Preview::create(Dom::create_div(), Dom::create_div())
        .with_title(AzString::from("Preview"))
        .with_form(form)
        .with_dock(dock)
        .with_on_event(RefAny::new(log.clone()), record as PreviewOnEventCallbackType)
}

fn node(idx: usize) -> DomNodeId {
    DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))) }
}

fn with_class(styled: &StyledDom, class: &str) -> Vec<usize> {
    let nodes = styled.node_data.as_container();
    (0..nodes.len()).filter(|i| nodes[NodeId::new(*i)].has_class(class)).collect()
}

fn hover(event: HoverEventFilter) -> EventFilter {
    EventFilter::Hover(event)
}

fn window(event: WindowEventFilter) -> EventFilter {
    EventFilter::Window(event)
}

fn pointer(
    styled: &StyledDom,
    event: EventFilter,
    state: crate::window_state::FullWindowState,
    at: (f32, f32),
) -> Vec<CallbackChange> {
    rv::fire_in_sized(styled, node(0), event, state, at, &LAID_OUT).expect("the root is wired for the event").1
}

/// The writes of `changes` to the pane's width or height: `(the override channel's, what it writes)`.
fn size_writes(changes: &[CallbackChange], pane: usize) -> Vec<(bool, CssProperty)> {
    changes
        .iter()
        .filter_map(|c| {
            let (overridden, node_id, properties) = match c {
                CallbackChange::ChangeNodeCssProperties { node_id, properties, .. } => (false, node_id, properties),
                CallbackChange::OverrideNodeCssProperties { node_id, properties, .. } => (true, node_id, properties),
                _ => return None,
            };
            if node_id.index() != pane {
                return None;
            }
            properties
                .as_ref()
                .iter()
                .find(|p| matches!(p.get_type(), CssPropertyType::Width | CssPropertyType::Height))
                .map(|p| (overridden, p.clone()))
        })
        .collect()
}

/// Where the right dock's border is in the window, and the point `by` px further in (the pane grows by it).
fn border(size: f32, by: f32) -> ((f32, f32), (f32, f32)) {
    let edge = preview_edge(BUILT_FOR);
    let x = if edge == Edge::Right { CONTAINER.0 - size } else { size };
    ((x, 300.0), (x + by * edge.inward(), 300.0))
}

#[test]
fn a_drag_of_the_right_docks_border_resizes_the_pane_and_the_release_settles_it() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Right, FormFactor::Desktop, &log).with_size(320.0).dom());
    let pane = with_class(&styled, PREVIEW_PANE_CLASS)[0];
    let (down, to) = border(320.0, 80.0);

    pointer(&styled, hover(HoverEventFilter::MouseDown), rv::mouse_at(down, true), down);
    let moved = pointer(&styled, window(WindowEventFilter::MouseMove), rv::mouse_at(to, true), to);
    let events = told(&log);
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].kind, events[0].dock), (PreviewEventKind::Resized, PreviewDock::Right));
    assert!((events[0].size - 400.0).abs() < 0.01, "80 px further in: {}", events[0].size);
    assert_eq!(size_writes(&moved, pane), vec![(false, CssProperty::const_width(LayoutWidth::px(events[0].size)))]);

    let released = pointer(&styled, window(WindowEventFilter::MouseUp), rv::mouse_at(to, false), to);
    let events = told(&log);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].kind, PreviewEventKind::Settled);
    assert_eq!(
        size_writes(&released, pane),
        vec![
            (false, CssProperty::const_width(LayoutWidth::px(events[1].size))),
            (true, CssProperty::initial(CssPropertyType::Width)),
        ],
        "the pane's own style says so, and the drag's override is handed back"
    );
}

#[test]
fn a_finger_drags_the_border_too() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Right, FormFactor::Desktop, &log).with_size(320.0).dom());
    let (down, to) = border(320.0, 80.0);
    pointer(&styled, hover(HoverEventFilter::TouchStart), rv::finger_at(down), down);
    pointer(&styled, window(WindowEventFilter::TouchMove), rv::finger_at(to), to);
    assert_eq!(told(&log).len(), 1);
    pointer(&styled, window(WindowEventFilter::TouchEnd), rv::finger_at(to), to);
    let events = told(&log);
    assert_eq!(events.len(), 2);
    assert_eq!((events[0].kind, events[1].kind), (PreviewEventKind::Resized, PreviewEventKind::Settled));
}

#[test]
fn a_move_within_the_slop_is_still_a_press_and_a_tap_on_the_border_is_nothing() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Right, FormFactor::Desktop, &log).with_size(320.0).dom());
    let (down, near) = border(320.0, GRIP_SLOP / 2.0);
    pointer(&styled, hover(HoverEventFilter::MouseDown), rv::mouse_at(down, true), down);
    pointer(&styled, window(WindowEventFilter::MouseMove), rv::mouse_at(near, true), near);
    let released = pointer(&styled, window(WindowEventFilter::MouseUp), rv::mouse_at(near, false), near);
    assert!(told(&log).is_empty(), "the border toggles nothing");
    assert!(released.is_empty());
}

#[test]
fn a_press_away_from_the_border_is_not_the_previews() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Right, FormFactor::Desktop, &log).with_size(320.0).dom());
    let away = (100.0, 300.0);
    let further = (60.0, 300.0);
    pointer(&styled, hover(HoverEventFilter::MouseDown), rv::mouse_at(away, true), away);
    pointer(&styled, window(WindowEventFilter::MouseMove), rv::mouse_at(further, true), further);
    pointer(&styled, window(WindowEventFilter::MouseUp), rv::mouse_at(further, false), further);
    assert!(told(&log).is_empty());
}

#[test]
fn a_drag_of_the_bottom_panes_grip_resizes_it_and_the_release_settles_it_on_a_detent() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Bottom, FormFactor::Phone, &log).dom());
    let pane = with_class(&styled, PREVIEW_PANE_CLASS)[0];
    let size = preview(PreviewDock::Bottom, FormFactor::Phone, &log).built_size();
    // the grip bar is the top of the pane
    let down = (400.0, CONTAINER.1 - size + 10.0);
    let to = (400.0, down.1 - 100.0);

    pointer(&styled, hover(HoverEventFilter::MouseDown), rv::mouse_at(down, true), down);
    let moved = pointer(&styled, window(WindowEventFilter::MouseMove), rv::mouse_at(to, true), to);
    let events = told(&log);
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].kind, events[0].dock), (PreviewEventKind::Resized, PreviewDock::Bottom));
    assert!(events[0].size > size, "the pane grew with the pointer: {} over {size}", events[0].size);
    assert_eq!(size_writes(&moved, pane), vec![(false, CssProperty::const_height(LayoutHeight::px(events[0].size)))]);

    let released = pointer(&styled, window(WindowEventFilter::MouseUp), rv::mouse_at(to, false), to);
    let events = told(&log);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].kind, PreviewEventKind::Settled);
    assert_eq!(
        size_writes(&released, pane),
        vec![
            (false, CssProperty::const_height(LayoutHeight::px(events[1].size))),
            (true, CssProperty::initial(CssPropertyType::Height)),
        ]
    );
}

#[test]
fn a_tap_on_the_bottom_panes_grip_toggles_the_peek_and_the_half() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Bottom, FormFactor::Phone, &log).dom());
    let size = preview(PreviewDock::Bottom, FormFactor::Phone, &log).built_size();
    let down = (400.0, CONTAINER.1 - size + 10.0);
    pointer(&styled, hover(HoverEventFilter::MouseDown), rv::mouse_at(down, true), down);
    pointer(&styled, window(WindowEventFilter::MouseUp), rv::mouse_at(down, false), down);
    let events = told(&log);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, PreviewEventKind::Settled);
    assert!((events[0].size - size).abs() > 1.0, "the peek became the half: {} from {size}", events[0].size);
}

#[test]
fn a_pointer_that_leaves_with_the_button_up_ends_the_drag_and_one_with_it_down_does_not() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Right, FormFactor::Desktop, &log).with_size(320.0).dom());
    let (down, to) = border(320.0, 80.0);
    pointer(&styled, hover(HoverEventFilter::MouseDown), rv::mouse_at(down, true), down);
    pointer(&styled, window(WindowEventFilter::MouseMove), rv::mouse_at(to, true), to);
    pointer(&styled, hover(HoverEventFilter::MouseLeave), rv::mouse_at(to, true), to);
    assert_eq!(told(&log).len(), 1, "the button is down: the drag goes on outside the Preview");
    pointer(&styled, hover(HoverEventFilter::MouseLeave), rv::mouse_at(to, false), to);
    let events = told(&log);
    assert_eq!(events.len(), 2, "the release never came: the drag ends where it was");
    assert_eq!(events[1].kind, PreviewEventKind::Settled);
}

#[test]
fn the_system_taking_the_touch_ends_the_drag_where_it_was() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Right, FormFactor::Desktop, &log).with_size(320.0).dom());
    let (down, to) = border(320.0, 80.0);
    pointer(&styled, hover(HoverEventFilter::TouchStart), rv::finger_at(down), down);
    pointer(&styled, window(WindowEventFilter::TouchMove), rv::finger_at(to), to);
    pointer(&styled, window(WindowEventFilter::TouchCancel), rv::finger_at(to), to);
    let events = told(&log);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].kind, PreviewEventKind::Settled);
}

#[test]
fn a_move_and_a_release_with_no_press_are_nobodys() {
    let log: Log = Log::default();
    let styled = StyledDom::create_from_dom(preview(PreviewDock::Right, FormFactor::Desktop, &log).with_size(320.0).dom());
    let (_, to) = border(320.0, 80.0);
    let moved = pointer(&styled, window(WindowEventFilter::MouseMove), rv::mouse_at(to, true), to);
    let released = pointer(&styled, window(WindowEventFilter::MouseUp), rv::mouse_at(to, false), to);
    assert!(told(&log).is_empty() && moved.is_empty() && released.is_empty());
}

#[test]
fn a_help_button_keeps_the_press_from_the_drag_and_names_itself_under_the_pointer() {
    let log: Log = Log::default();
    let dom = preview(PreviewDock::Right, FormFactor::Desktop, &log)
        .with_detail(PreviewDetail::create(AzString::from("Properties"), Dom::create_div()))
        .dom();
    let styled = StyledDom::create_from_dom(dom);
    let button = node(with_class(&styled, PREVIEW_HELP_CLASS)[0]);

    let (_, down) = rv::fire(&styled, button, hover(HoverEventFilter::MouseDown)).expect("the button takes the press");
    assert!(down.iter().any(|c| matches!(c, CallbackChange::StopPropagation)), "the drag under it must not begin");
    let (_, touch) = rv::fire(&styled, button, hover(HoverEventFilter::TouchStart)).expect("and the touch");
    assert!(touch.iter().any(|c| matches!(c, CallbackChange::StopPropagation)));

    let (_, enter) = rv::fire(&styled, button, hover(HoverEventFilter::MouseEnter)).expect("the pointer arrives");
    assert!(
        enter.iter().any(|c| matches!(c, CallbackChange::ShowTooltip { text, .. } if text.as_str() == "Properties")),
        "the button says what it opens"
    );
    let (_, leave) = rv::fire(&styled, button, hover(HoverEventFilter::MouseLeave)).expect("the pointer leaves");
    assert!(leave.iter().any(|c| matches!(c, CallbackChange::HideTooltip { .. })));
}
