//! The pointer handlers of the split pane, fired through the registration: a press on the divider grabs it, a move or a
//! finger follows while the grip lasts, the release or the pointer leaving with the button up lets go, and a press
//! elsewhere is left to the pane under it.

use std::sync::{Arc, Mutex};

use azul_core::{
    dom::{Dom, DomNodeId, EventFilter, HoverEventFilter},
    styled_dom::StyledDom,
};

use super::*;
use crate::widgets::roving::test_support as rv;

type Log = Arc<Mutex<Vec<f32>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: SplitPaneState) -> Update {
    if let Some(log) = data.downcast_mut::<Log>() {
        log.lock().expect("log").push(state.ratio);
    }
    Update::DoNothing
}

/// A side-by-side split, 806 px wide: 800 px for the panes, so the divider stands at 403 px and 100 px are an eighth.
fn split() -> (StyledDom, DomNodeId, Log) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let pane = SplitPane::create(SplitDirection::Horizontal, Dom::create_div(), Dom::create_div())
        .with_on_resize(RefAny::new(log.clone()), record as SplitPaneOnResizeCallbackType);
    let styled = StyledDom::create_from_dom(pane.dom());
    let nodes = rv::nodes_with_handler(&styled, EventFilter::Hover(HoverEventFilter::MouseDown));
    assert_eq!(nodes.len(), 1, "the container takes the presses");
    (styled, nodes[0], log)
}

fn at(styled: &StyledDom, node: DomNodeId, event: HoverEventFilter, x: f32) {
    rv::fire_sized(
        styled,
        node,
        EventFilter::Hover(event),
        (x, 10.0),
        &[],
        &[(node.node.into_crate_internal().expect("a node").index(), (806.0, 300.0))],
    )
    .expect("the container registered a handler for the event");
}

fn ratios(log: &Log) -> Vec<f32> {
    log.lock().expect("log").clone()
}

#[test]
fn a_press_on_the_divider_grabs_it_and_the_moves_follow_until_the_release() {
    let (styled, node, log) = split();
    at(&styled, node, HoverEventFilter::MouseDown, 403.0);
    at(&styled, node, HoverEventFilter::MouseMove, 503.0);
    at(&styled, node, HoverEventFilter::MouseUp, 503.0);
    at(&styled, node, HoverEventFilter::MouseMove, 603.0);
    assert_eq!(ratios(&log), [0.625], "a move after the release is nobody's");
}

#[test]
fn a_finger_on_the_divider_drags_it_like_the_mouse() {
    let (styled, node, log) = split();
    at(&styled, node, HoverEventFilter::TouchStart, 405.0);
    at(&styled, node, HoverEventFilter::TouchMove, 305.0);
    at(&styled, node, HoverEventFilter::TouchEnd, 305.0);
    at(&styled, node, HoverEventFilter::TouchMove, 105.0);
    assert_eq!(ratios(&log), [0.375]);
}

#[test]
fn a_press_away_from_the_divider_grabs_nothing() {
    let (styled, node, log) = split();
    at(&styled, node, HoverEventFilter::MouseDown, 100.0);
    at(&styled, node, HoverEventFilter::MouseMove, 200.0);
    assert!(ratios(&log).is_empty());
}

#[test]
fn the_pointer_leaving_with_the_button_up_lets_go_and_with_the_button_down_does_not() {
    let (styled, node, log) = split();
    let leave = |down: bool| {
        let at = (900.0, 10.0);
        rv::fire_in_sized(
            &styled,
            node,
            EventFilter::Hover(HoverEventFilter::MouseLeave),
            rv::mouse_at(at, down),
            at,
            &[],
        )
        .expect("the container registered a handler for the event");
    };
    at(&styled, node, HoverEventFilter::MouseDown, 403.0);
    leave(true);
    at(&styled, node, HoverEventFilter::MouseMove, 503.0);
    assert_eq!(ratios(&log), [0.625], "the button is held: the grip goes on");
    leave(false);
    at(&styled, node, HoverEventFilter::MouseMove, 603.0);
    assert_eq!(ratios(&log).len(), 1, "the release was lost: the grip is over");
}
