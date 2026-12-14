//! The pointer handlers of the slider, fired through the registration each theme builds: a press or a touch sets the
//! value where it lands, a move or a finger follows while the press lasts, the release ends it, and the pointer leaving
//! the track ends it (leaving only the thumb inside the track does not).

use std::sync::{Arc, Mutex};

use azul_core::{
    dom::{DomNodeId, EventFilter, HoverEventFilter},
    styled_dom::StyledDom,
};

use super::*;
use crate::widgets::{roving::test_support as rv, themes::UiTheme};

type Log = Arc<Mutex<Vec<f32>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: SliderState) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(state.value);
    }
    Update::DoNothing
}

/// A slider of 0 to 100 laid out 400 px wide (a pixel is a quarter of a unit) and what the app was told.
fn track(theme: UiTheme) -> (StyledDom, DomNodeId, Log) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let slider = Slider::create(0.0, 0.0, 100.0)
        .with_on_value_change(RefAny::new(log.clone()), record as SliderOnValueChangeCallbackType)
        .with_theme(theme);
    let styled = StyledDom::create_from_dom(slider.dom());
    let nodes = rv::nodes_with_handler(&styled, EventFilter::Hover(HoverEventFilter::MouseDown));
    assert_eq!(nodes.len(), 1, "{}: the track alone takes the press", theme.name());
    (styled, nodes[0], log)
}

fn at(styled: &StyledDom, node: DomNodeId, event: HoverEventFilter, x: f32) {
    let track = node.node.into_crate_internal().expect("a node").index();
    rv::fire_sized(styled, node, EventFilter::Hover(event), (x, 8.0), &[], &[(track, (400.0, 16.0))])
        .expect("the track registered a handler for the event");
}

const BOTH: [UiTheme; 2] = [UiTheme::Flat, UiTheme::Flora];

#[test]
fn a_press_and_a_move_set_the_value_where_they_land_until_the_release() {
    for theme in BOTH {
        let (styled, node, log) = track(theme);
        at(&styled, node, HoverEventFilter::MouseDown, 100.0);
        at(&styled, node, HoverEventFilter::MouseMove, 200.0);
        at(&styled, node, HoverEventFilter::MouseUp, 200.0);
        at(&styled, node, HoverEventFilter::MouseMove, 300.0);
        assert_eq!(*log.lock().expect("log"), [25.0, 50.0], "{}: a move after the release sets nothing", theme.name());
    }
}

#[test]
fn a_finger_sets_the_value_like_the_mouse() {
    for theme in BOTH {
        let (styled, node, log) = track(theme);
        at(&styled, node, HoverEventFilter::TouchStart, 100.0);
        at(&styled, node, HoverEventFilter::TouchMove, 300.0);
        at(&styled, node, HoverEventFilter::TouchEnd, 300.0);
        at(&styled, node, HoverEventFilter::TouchMove, 100.0);
        assert_eq!(*log.lock().expect("log"), [25.0, 75.0], "{}", theme.name());
    }
}

#[test]
fn a_move_with_no_press_sets_nothing() {
    for theme in BOTH {
        let (styled, node, log) = track(theme);
        at(&styled, node, HoverEventFilter::MouseMove, 200.0);
        assert!(log.lock().expect("log").is_empty(), "{}", theme.name());
    }
}

#[test]
fn the_pointer_leaving_the_track_ends_the_press_and_leaving_the_thumb_does_not() {
    for theme in BOTH {
        let (styled, node, log) = track(theme);
        at(&styled, node, HoverEventFilter::MouseDown, 100.0);
        at(&styled, node, HoverEventFilter::MouseLeave, 200.0);
        at(&styled, node, HoverEventFilter::MouseMove, 300.0);
        assert_eq!(
            *log.lock().expect("log"),
            [25.0, 75.0],
            "{}: the pointer is still inside the track, only a child was left",
            theme.name()
        );
        at(&styled, node, HoverEventFilter::MouseLeave, 450.0);
        at(&styled, node, HoverEventFilter::MouseMove, 100.0);
        assert_eq!(log.lock().expect("log").len(), 2, "{}: the pointer left the track", theme.name());
    }
}
