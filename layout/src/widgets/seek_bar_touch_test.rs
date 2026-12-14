//! A finger moving over the seek bar's trough scrubs it, fired through the handlers the widget registered for the touch
//! events (the mouse's are fired in the widget's own tests): the move follows the finger while a scrub is on, and
//! seeks nowhere when no finger went down on the trough first.

use std::sync::{Arc, Mutex};

use azul_core::{
    dom::{DomId, DomNodeId, EventFilter, HoverEventFilter, IdOrClass::Class, NodeId},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use super::*;
use crate::widgets::roving::test_support as rv;

type Log = Arc<Mutex<Vec<(f64, bool)>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, state: SeekBarState) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push((state.position_s, state.dragging));
    }
    Update::DoNothing
}

/// The trough of a 562 s bar laid out 400 px wide (a pixel is 1.405 s), and what the app was told.
fn trough() -> (StyledDom, DomNodeId, usize, Log) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let seek_bar = SeekBar::create(72.0, 562.0)
        .with_on_seek(RefAny::new(log.clone()), record as SeekBarOnSeekCallbackType)
        .with_theme(UiTheme::Flat);
    let styled = StyledDom::create_from_dom(seek_bar.dom());
    let track = styled
        .node_data
        .as_ref()
        .iter()
        .position(|nd| {
            nd.get_ids_and_classes()
                .as_ref()
                .iter()
                .any(|c| matches!(c, Class(s) if s.as_str() == "__azul-native-seek-bar-track"))
        })
        .expect("the trough");
    let node = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(track))),
    };
    (styled, node, track, log)
}

fn touch(styled: &StyledDom, node: DomNodeId, track: usize, event: HoverEventFilter, x: f32) {
    rv::fire_sized(styled, node, EventFilter::Hover(event), (x, 8.0), &[], &[(track, (400.0, 24.0))])
        .expect("the trough registered a handler for the event");
}

#[test]
fn a_finger_moving_over_the_trough_follows_the_scrub_it_began() {
    let (styled, node, track, log) = trough();
    touch(&styled, node, track, HoverEventFilter::TouchStart, 100.0);
    touch(&styled, node, track, HoverEventFilter::TouchMove, 200.0);
    touch(&styled, node, track, HoverEventFilter::TouchMove, 300.0);
    touch(&styled, node, track, HoverEventFilter::TouchEnd, 300.0);
    assert_eq!(
        log.lock().expect("log").clone(),
        [(140.5, true), (281.0, true), (421.5, true), (421.5, false)],
        "the start seeks, each move follows the finger, the end reports the end of the scrub"
    );
}

#[test]
fn a_finger_that_moves_without_having_gone_down_on_the_trough_seeks_nowhere() {
    let (styled, node, track, log) = trough();
    touch(&styled, node, track, HoverEventFilter::TouchMove, 200.0);
    assert!(log.lock().expect("log").is_empty());
}
