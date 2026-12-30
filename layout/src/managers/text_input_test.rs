//! The queue between the letters that are typed and the pass that puts them into the text.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    styled_dom::NodeHierarchyItemId,
    task::SystemTick,
    window::PRIMARY_POINTER_SEAT,
};

use super::*;
use crate::managers::{NodeIdMap, NodeIdRemap};

fn node(dom: usize, index: usize) -> DomNodeId {
    DomNodeId { dom: DomId { inner: dom }, node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(index))) }
}

/// Three letters: two from the keyboard into the field 1, one from a screen reader into the field 2.
fn typed() -> TextInputManager {
    let mut m = TextInputManager::new();
    assert_eq!(m.record_input(node(0, 1), "a".into(), String::new(), TextInputSource::Keyboard), node(0, 1));
    let _ = m.record_input_for_seat(5, node(0, 2), "b".into(), "x".into(), TextInputSource::Accessibility);
    let _ = m.record_input(node(0, 1), "\u{e9}".into(), "a".into(), TextInputSource::Keyboard);
    m
}

fn queued(m: &TextInputManager) -> Vec<(DomNodeId, &str, u64)> {
    m.pending_changesets.iter().map(|q| (q.edit.node, q.edit.inserted_text.as_str(), q.seat_id)).collect()
}

#[test]
fn every_letter_waits_in_its_order_with_who_typed_it() {
    let m = typed();
    let first = PRIMARY_POINTER_SEAT;
    assert_eq!(queued(&m), [(node(0, 1), "a", first), (node(0, 2), "b", 5), (node(0, 1), "\u{e9}", first)]);
    assert_eq!(m.get_pending_changeset().map(|edit| edit.inserted_text.as_str()), Some("a"), "the oldest is next");
}

#[test]
fn the_oldest_is_told_as_an_input_with_its_keyboard() {
    let mut m = typed();
    for (field, text, seat) in [
        (node(0, 1), "a", PRIMARY_POINTER_SEAT),
        (node(0, 2), "b", 5),
    ] {
        let events = m.get_pending_events(Instant::Tick(SystemTick { tick_counter: 0 }));
        let told: Vec<_> = events
            .iter()
            .map(|event| (event.event_type, event.target, event.source))
            .collect();
        assert_eq!(
            told,
            [(EventType::Input, field, CoreEventSource::User)],
            "one, for the callbacks read one"
        );
        let EventData::TextInput(data) = &events[0].data else {
            panic!("an input carries its text");
        };
        assert_eq!((data.inserted_text.as_str(), data.seat_id), (text, seat));
        m.pending_changesets.pop_front();
    }
}

/// A callback that changes "the text that is about to go in" means the next letter, not the ones behind it.
#[test]
fn a_changed_text_takes_the_place_of_the_next_one() {
    let changed = PendingTextEdit { node: node(0, 1), inserted_text: "A".into(), old_text: "".into() };
    let mut m = typed();
    m.set_changeset(changed.clone());
    assert_eq!(queued(&m).iter().map(|(_, text, _)| *text).collect::<Vec<_>>(), ["A", "b", "\u{e9}"]);
    m.clear_changeset();
    assert!(m.pending_changesets.is_empty(), "a veto takes all of them");
    m.set_changeset(changed);
    assert_eq!(m.pending_changesets[0].source, TextInputSource::Programmatic, "with none it is a text of the app");
}

#[test]
fn letters_follow_their_field_into_the_next_page_and_end_with_it() {
    let mut m = typed();
    let _ = m.record_input(node(7, 1), "z".into(), String::new(), TextInputSource::Keyboard);
    m.remap_node_ids(DomId::ROOT_ID, &NodeIdMap::from_pairs([(NodeId::new(2), NodeId::new(1))]));
    assert_eq!(queued(&m), [(node(0, 1), "b", 5), (node(7, 1), "z", PRIMARY_POINTER_SEAT)]);
}
