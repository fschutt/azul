//! A drag by a distance from a node whose place the scenario does not know: `mouse_move` to the node, `mouse_down` with no place
//! (where the pointer is), `mouse_move` to the node with `dx`, `mouse_up` with no place. AzWriter's Table scene drags a column
//! border 40 px so (R-092); it needed the border's place measured in a first run before.

use serde_json::json;

use super::{parse_debug_event, DebugEvent};

#[test]
fn a_press_and_a_release_without_a_place_are_where_the_pointer_is() {
    for op in ["mouse_down", "mouse_up"] {
        match parse_debug_event(json!({ "op": op })) {
            Ok(DebugEvent::MouseDown { x, y, .. } | DebugEvent::MouseUp { x, y, .. }) => {
                assert!(x.is_nan() && y.is_nan(), "{op}: no place");
            }
            other => panic!("{op} did not parse: {other:?}"),
        }
    }
    match parse_debug_event(json!({ "op": "mouse_down", "x": 10, "y": 20 })) {
        Ok(DebugEvent::MouseDown { x, y, .. }) => assert_eq!((x, y), (10.0, 20.0)),
        other => panic!("mouse_down did not parse: {other:?}"),
    }
}

#[test]
fn a_move_to_a_node_can_go_a_distance_past_its_centre() {
    match parse_debug_event(json!({ "op": "mouse_move", "selector": "#border", "dx": 40 })) {
        Ok(DebugEvent::MouseMove { selector, dx, dy, .. }) => {
            assert_eq!(selector.as_deref(), Some("#border"));
            assert_eq!((dx, dy), (40.0, 0.0));
        }
        other => panic!("mouse_move did not parse: {other:?}"),
    }
}
