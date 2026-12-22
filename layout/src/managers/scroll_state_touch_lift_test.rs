//! The lift of a finger, and the finger that stops what rolls (`ScrollManager::record_touch_lift`, `catch_fling`).

use azul_core::{
    dom::{DomId, NodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    hit_test::{FullHitTest, HitTest, OverflowingScrollNode, ScrollHitTestItem},
    task::{Instant, SystemTick},
};

use super::{
    ScrollInput, ScrollInputDevice, ScrollInputSource, ScrollManager, ScrollPhaseTransition,
};
use crate::{
    managers::{
        fling::FlingCurve,
        gesture::GestureConfig,
        hover::{HoverManager, InputPointId},
    },
    solver3::scrollbar::ScrollbarPresence,
};

const DOM: DomId = DomId::ROOT_ID;

fn at(t: u64) -> Instant {
    Instant::Tick(SystemTick::new(t))
}

/// A list of 100 x 100 over 1000 px, and a finger on it or beside it.
struct Phone {
    manager: ScrollManager,
    hover: HoverManager,
    clock: u64,
}

impl Phone {
    fn new(finger_on_the_list: bool) -> Self {
        let mut manager = ScrollManager::new();
        manager.register_or_update_scroll_node(
            DOM,
            NodeId::new(0),
            LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(100.0, 100.0)),
            LogicalSize::new(100.0, 1000.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        let mut under = HitTest::empty();
        if finger_on_the_list {
            under.scroll_hit_test_nodes.insert(
                NodeId::new(0),
                ScrollHitTestItem {
                    point_in_viewport: LogicalPosition::zero(),
                    point_relative_to_item: Default::default(),
                    scroll_node: OverflowingScrollNode::default(),
                },
            );
        }
        let mut hits = FullHitTest::empty(None);
        hits.hovered_nodes.insert(DOM, under);
        let mut hover = HoverManager::new();
        hover.push_hit_test(InputPointId::Mouse, hits);
        Self {
            manager,
            hover,
            clock: 0,
        }
    }

    fn now(&mut self) -> Instant {
        self.clock += 1;
        at(self.clock)
    }

    fn step_up(&mut self) {
        let now = self.now();
        let _ = self.manager.record_scroll_from_hit_test(
            0.0,
            -10.0,
            ScrollInputSource::TrackpadContinuous,
            ScrollInputDevice::Touchscreen,
            &self.hover,
            &InputPointId::Mouse,
            now,
        );
    }

    fn lift(&mut self, y: f32) {
        let now = self.now();
        let _ = self.manager.record_touch_lift(
            LogicalPosition { x: 0.0, y },
            FlingCurve::Android,
            &GestureConfig::default(),
            &self.hover,
            &InputPointId::Mouse,
            now,
        );
    }

    fn queued(&self) -> Vec<ScrollInput> {
        self.manager.get_input_queue().take_all()
    }

    fn told(&mut self) -> Vec<ScrollPhaseTransition> {
        core::mem::take(&mut self.manager.pending_scroll_phase)
    }
}

#[test]
fn a_fast_lift_rolls_the_list_and_the_end_is_told_once_when_it_rests() {
    let mut phone = Phone::new(true);
    phone.step_up();
    phone.step_up();
    assert_eq!(phone.told(), [ScrollPhaseTransition::Started]);
    phone.queued();
    phone.lift(-1200.0);
    let queued = phone.queued();
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].source,
        ScrollInputSource::TouchFling(FlingCurve::Android)
    );
    assert_eq!(queued[0].node_id, NodeId::new(0));
    assert_eq!(
        queued[0].delta,
        LogicalPosition { x: 0.0, y: 1200.0 },
        "a finger that goes up scrolls down"
    );
    assert_eq!(
        phone.manager.pending_wheel_event,
        Some(LogicalPosition::zero()),
        "a speed is no distance: a map must not zoom by it"
    );
    assert_eq!(phone.told(), [], "it still moves");
    phone.manager.settle_scroll_gesture();
    assert_eq!(phone.told(), [ScrollPhaseTransition::Ended]);
    phone.manager.settle_scroll_gesture();
    assert_eq!(phone.told(), []);
}

#[test]
fn a_slow_lift_ends_the_gesture_there() {
    let mut phone = Phone::new(true);
    phone.step_up();
    phone.queued();
    phone.lift(-49.0);
    assert_eq!(phone.queued()[0].source, ScrollInputSource::TrackpadEnd);
    assert_eq!(
        phone.told(),
        [ScrollPhaseTransition::Started, ScrollPhaseTransition::Ended]
    );
    let now = phone.now();
    assert!(
        !phone.manager.catch_fling(now),
        "nothing rolls: the next finger taps"
    );
}

#[test]
fn a_finger_that_never_panned_flicks_nothing() {
    let mut phone = Phone::new(true);
    phone.lift(-3000.0);
    assert_eq!(phone.queued()[0].source, ScrollInputSource::TrackpadEnd);
}

#[test]
fn what_an_app_pans_itself_does_not_roll_behind_it() {
    let mut phone = Phone::new(true);
    phone.step_up();
    assert!(
        phone.manager.cancel_queued_scroll_input(),
        "a map takes the step"
    );
    phone.lift(-3000.0);
    assert_eq!(phone.queued()[0].source, ScrollInputSource::TrackpadEnd);
    // The next pan is the list's own again.
    phone.step_up();
    phone.queued();
    phone.lift(-3000.0);
    assert_eq!(
        phone.queued()[0].source,
        ScrollInputSource::TouchFling(FlingCurve::Android)
    );
}

#[test]
fn an_app_that_takes_the_flick_itself_gets_the_end_all_the_same() {
    let mut phone = Phone::new(true);
    phone.step_up();
    phone.manager.forget_queued_scroll_input();
    phone.queued();
    phone.lift(-3000.0);
    assert!(phone.manager.cancel_queued_scroll_input());
    assert!(phone.queued().is_empty());
    assert_eq!(
        phone.told(),
        [ScrollPhaseTransition::Started, ScrollPhaseTransition::Ended]
    );
    let now = phone.now();
    assert!(
        !phone.manager.catch_fling(now),
        "nothing rolls: the next finger taps"
    );
}

#[test]
fn the_next_finger_stops_the_list_once_and_the_one_after_it_taps() {
    let mut phone = Phone::new(true);
    phone.step_up();
    phone.lift(-3000.0);
    phone.queued();
    phone.told();
    let now = phone.now();
    assert!(phone.manager.catch_fling(now));
    assert_eq!(phone.queued()[0].source, ScrollInputSource::TouchCatch);
    assert_eq!(phone.told(), [ScrollPhaseTransition::Ended]);
    // It lifts without having moved.
    phone.lift(0.0);
    assert_eq!(phone.told(), []);
    let now = phone.now();
    assert!(!phone.manager.catch_fling(now));
}

#[test]
fn a_finger_that_stops_the_list_and_pans_on_is_a_new_gesture() {
    let mut phone = Phone::new(true);
    phone.step_up();
    phone.lift(-3000.0);
    phone.told();
    let now = phone.now();
    assert!(phone.manager.catch_fling(now));
    phone.step_up();
    phone.lift(-3000.0);
    assert_eq!(
        phone.told(),
        [ScrollPhaseTransition::Ended, ScrollPhaseTransition::Started]
    );
    phone.manager.settle_scroll_gesture();
    assert_eq!(phone.told(), [ScrollPhaseTransition::Ended]);
}

#[test]
fn a_flick_over_nothing_that_scrolls_is_over_at_once() {
    let mut phone = Phone::new(false);
    phone.step_up();
    phone.lift(-3000.0);
    assert!(phone.queued().is_empty());
    assert_eq!(
        phone.told(),
        [ScrollPhaseTransition::Started, ScrollPhaseTransition::Ended]
    );
    let now = phone.now();
    assert!(
        !phone.manager.catch_fling(now),
        "nothing rolls: the next finger taps"
    );
}

/// A strip of chips (node 5) that only goes sideways, on a page (node 0) that goes up and down, and a finger on the strip.
fn a_strip_on_a_page() -> Phone {
    let mut phone = Phone::new(true);
    phone.manager.register_or_update_scroll_node(
        DOM,
        NodeId::new(5),
        LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(100.0, 30.0)),
        LogicalSize::new(600.0, 30.0),
        at(0),
        ScrollbarPresence::None,
        ScrollbarPresence::None,
    );
    let mut hits = FullHitTest::empty(None);
    let mut under = HitTest::empty();
    for node in [0, 5] {
        under.scroll_hit_test_nodes.insert(
            NodeId::new(node),
            ScrollHitTestItem {
                point_in_viewport: LogicalPosition::zero(),
                point_relative_to_item: Default::default(),
                scroll_node: OverflowingScrollNode::default(),
            },
        );
    }
    hits.hovered_nodes.insert(DOM, under);
    phone.hover.push_hit_test(InputPointId::Mouse, hits);
    phone
}

fn step(phone: &mut Phone, x: f32, y: f32) {
    let now = phone.now();
    let _ = phone.manager.record_scroll_from_hit_test(
        x,
        y,
        ScrollInputSource::TrackpadContinuous,
        ScrollInputDevice::Touchscreen,
        &phone.hover,
        &InputPointId::Mouse,
        now,
    );
}

fn lift_at(phone: &mut Phone, x: f32, y: f32) -> ScrollInput {
    phone.queued();
    let now = phone.now();
    let _ = phone.manager.record_touch_lift(
        LogicalPosition { x, y },
        FlingCurve::Android,
        &GestureConfig::default(),
        &phone.hover,
        &InputPointId::Mouse,
        now,
    );
    phone.queued().remove(0)
}

/// The speed down the page must not become a speed along the strip, as the wheel of a mouse does.
#[test]
fn a_steep_flick_that_starts_on_a_strip_rolls_the_page_and_not_the_strip() {
    let mut phone = a_strip_on_a_page();
    step(&mut phone, -3.0, -9.0);
    let flick = lift_at(&mut phone, -300.0, -900.0);
    assert_eq!(
        (flick.node_id, flick.delta),
        (NodeId::new(0), LogicalPosition { x: 0.0, y: 900.0 })
    );
}

#[test]
fn a_flick_along_a_strip_rolls_the_strip() {
    let mut phone = a_strip_on_a_page();
    step(&mut phone, -9.0, -1.0);
    let flick = lift_at(&mut phone, -900.0, -100.0);
    assert_eq!(
        (flick.node_id, flick.delta),
        (NodeId::new(5), LogicalPosition { x: 900.0, y: 0.0 })
    );
}
