//! The pointer handlers of the colour picker's panel, fired through the registration its plane, hue bar and opacity bar
//! carry: a press picks where it lands, a move follows while the button is down, the release ends the drag.

use std::sync::{Arc, Mutex};

use azul_core::{
    dom::{DomNodeId, EventFilter, HoverEventFilter, NodeId},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use super::*;
use crate::widgets::roving::test_support as rv;

type Log = Arc<Mutex<Vec<ColorU>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: ColorInputState) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(state.color);
    }
    Update::DoNothing
}

const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };

/// A red colour input with its panel open, and what the app is told.
fn picker() -> (StyledDom, Log) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let input = ColorInput::create(RED)
        .with_on_value_change(RefAny::new(log.clone()), record as ColorInputOnValueChangeCallbackType);
    (StyledDom::create_from_dom(input.dom_with_panel()), log)
}

/// The one node that carries `class`, and its index.
fn part(styled: &StyledDom, class: &str) -> (DomNodeId, usize) {
    let nodes = styled.node_data.as_container();
    let found: Vec<usize> = (0..nodes.len()).filter(|i| nodes[NodeId::new(*i)].has_class(class)).collect();
    assert_eq!(found.len(), 1, "one {class}");
    let node = DomNodeId {
        dom: azul_core::dom::DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(found[0]))),
    };
    (node, found[0])
}

/// `event` on `node`, which is `size` px, with the pointer at `at` from its top left.
fn on(styled: &StyledDom, (node, index): (DomNodeId, usize), event: HoverEventFilter, at: (f32, f32), size: (f32, f32)) {
    rv::fire_sized(styled, node, EventFilter::Hover(event), at, &[], &[(index, size)])
        .expect("the part registered a handler for the event");
}

fn heard(log: &Log) -> Vec<ColorU> {
    log.lock().expect("log").clone()
}

#[test]
fn the_plane_picks_where_the_press_lands_and_follows_the_moves_until_the_release() {
    let (styled, log) = picker();
    let plane = part(&styled, COLOR_PICKER_PLANE_CLASS);
    let size = (PLANE_WIDTH, PLANE_HEIGHT);
    on(&styled, plane, HoverEventFilter::MouseDown, (PLANE_WIDTH, 0.0), size);
    on(&styled, plane, HoverEventFilter::MouseMove, (0.0, 0.0), size);
    on(&styled, plane, HoverEventFilter::MouseUp, (0.0, 0.0), size);
    on(&styled, plane, HoverEventFilter::MouseMove, (PLANE_WIDTH / 2.0, PLANE_HEIGHT), size);
    assert_eq!(
        heard(&log),
        [RED, ColorU { r: 255, g: 255, b: 255, a: 255 }],
        "the top right is the full hue, the top left white; a move after the release is nobody's"
    );
}

#[test]
fn the_hue_bar_picks_the_hue_where_the_press_lands() {
    let (styled, log) = picker();
    let hue = part(&styled, COLOR_PICKER_HUE_CLASS);
    let size = (PLANE_WIDTH, 12.0);
    on(&styled, hue, HoverEventFilter::MouseDown, (0.0, 6.0), size);
    on(&styled, hue, HoverEventFilter::MouseMove, (PLANE_WIDTH / 2.0, 6.0), size);
    on(&styled, hue, HoverEventFilter::MouseUp, (PLANE_WIDTH / 2.0, 6.0), size);
    on(&styled, hue, HoverEventFilter::MouseMove, (PLANE_WIDTH, 6.0), size);
    assert_eq!(
        heard(&log),
        [RED, ColorU { r: 0, g: 255, b: 255, a: 255 }],
        "a half is the hue opposite the red: cyan"
    );
}

#[test]
fn the_opacity_bar_picks_the_opacity_where_the_press_lands() {
    let (styled, log) = picker();
    let alpha = part(&styled, COLOR_PICKER_ALPHA_CLASS);
    let size = (PLANE_WIDTH, 12.0);
    on(&styled, alpha, HoverEventFilter::MouseDown, (0.0, 6.0), size);
    on(&styled, alpha, HoverEventFilter::MouseMove, (PLANE_WIDTH, 6.0), size);
    on(&styled, alpha, HoverEventFilter::MouseUp, (PLANE_WIDTH, 6.0), size);
    on(&styled, alpha, HoverEventFilter::MouseMove, (0.0, 6.0), size);
    assert_eq!(
        heard(&log),
        [ColorU { a: 0, ..RED }, RED],
        "the left edge is clear, the right edge opaque; a move after the release is nobody's"
    );
}
