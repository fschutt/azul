//! A flick in the scroll physics, with the loop closed: each tick reads the offset the tick before it wrote.

use azul_core::{
    dom::{Dom, DomId, NodeId},
    geom::{LogicalPosition, LogicalSize},
    refany::RefAny,
    resources::RendererResources,
    styled_dom::StyledDom,
    task::{Instant, TerminateTimer},
};
use azul_css::props::style::scrollbar::ScrollPhysics;
use rust_fontconfig::FcFontCache;

use super::{
    autotest_generated::{
        closed_loop_tick_full, closed_loop_tick_spaced, offset_of, register_node,
    },
    ScrollPhysicsState,
};
use crate::{
    callbacks::ExternalSystemCallbacks,
    managers::{
        fling::FlingCurve,
        scroll_state::{ScrollInput, ScrollInputDevice, ScrollInputSource},
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};

/// The harness ticks every 16 ms.
const TICKS_A_SECOND: f32 = 62.5;

struct List {
    window: LayoutWindow,
    data: RefAny,
}

impl List {
    /// Node 1, 100 x 100 px, over a page of `height` px.
    fn new(physics: ScrollPhysics, height: f32) -> Self {
        let mut window = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
        register_node(&mut window, 1, (100.0, 100.0), (100.0, height));
        Self::of(window, physics)
    }

    fn of(window: LayoutWindow, physics: ScrollPhysics) -> Self {
        let data = RefAny::new(ScrollPhysicsState::new(
            window.scroll_manager.get_input_queue(),
            physics,
        ));
        Self { window, data }
    }

    /// An input of the finger for box `node`; `delta` is in the direction the offset grows.
    fn push(&self, node: usize, delta: (f32, f32), source: ScrollInputSource) {
        self.window
            .scroll_manager
            .get_input_queue()
            .push(ScrollInput {
                dom_id: DomId::ROOT_ID,
                node_id: NodeId::new(node),
                delta: LogicalPosition {
                    x: delta.0,
                    y: delta.1,
                },
                timestamp: Instant::now(),
                source,
                device: ScrollInputDevice::Touchscreen,
            });
    }

    /// One tick; `false` when the timer ended itself.
    fn tick(&mut self) -> bool {
        closed_loop_tick_full(&mut self.window, &self.data).1 == TerminateTimer::Continue
    }

    fn at(&self, node: usize) -> f32 {
        offset_of(&self.window, node).y
    }

    /// Ticks until the timer ends; the offsets of `node` after each.
    fn until_it_rests(&mut self, node: usize) -> Vec<f32> {
        let mut seen = Vec::new();
        while self.tick() {
            seen.push(self.at(node));
            assert!(
                seen.len() < 2000,
                "it never rests: {:?}",
                &seen[seen.len() - 5..]
            );
        }
        seen
    }
}

fn near(a: f32, b: f32, off: f32) -> bool {
    (a - b).abs() <= off
}

#[test]
fn a_flicked_list_rolls_on_and_rests_where_the_systems_own_list_would() {
    for (curve, physics, seconds, way) in [
        (FlingCurve::Android, ScrollPhysics::android(), 0.555, 194.3),
        (FlingCurve::Ios, ScrollPhysics::ios(), 2.646, 497.0),
    ] {
        let mut list = List::new(physics, 5000.0);
        list.push(1, (0.0, 1000.0), ScrollInputSource::TouchFling(curve));
        let seen = list.until_it_rests(1);
        assert!(
            seen.windows(2).all(|w| w[1] >= w[0]),
            "{curve:?}: never backwards"
        );
        assert!(
            near(list.at(1), way, 1.5),
            "{curve:?}: rests at {}, wanted {way}",
            list.at(1)
        );
        #[allow(clippy::cast_precision_loss)] // some hundred ticks
        let took = seen.len() as f32 / TICKS_A_SECOND;
        assert!(
            near(took, seconds, 0.05),
            "{curve:?}: took {took} s, wanted {seconds}"
        );
    }
}

#[test]
fn the_roll_goes_on_from_the_last_step_of_the_finger_without_a_gap() {
    let mut list = List::new(ScrollPhysics::android(), 5000.0);
    for _ in 0..4 {
        list.push(1, (0.0, 16.0), ScrollInputSource::TrackpadContinuous);
        assert!(list.tick());
    }
    list.push(1, (0.0, 16.0), ScrollInputSource::TrackpadContinuous);
    list.push(
        1,
        (0.0, 1000.0),
        ScrollInputSource::TouchFling(FlingCurve::Android),
    );
    assert!(list.tick());
    assert!(
        near(list.at(1), 80.0, 0.01),
        "the finger's last step counts: {}",
        list.at(1)
    );
    let mut before = list.at(1);
    for i in 0..4 {
        assert!(list.tick());
        let step = list.at(1) - before;
        assert!(
            step > 10.0 && step <= 16.5,
            "tick {i} after the lift: {step} px, the finger made 16"
        );
        before = list.at(1);
    }
}

#[test]
fn a_slow_phone_shows_fewer_pictures_of_the_same_roll() {
    let mut list = List::new(ScrollPhysics::android(), 5000.0);
    list.push(
        1,
        (0.0, 3000.0),
        ScrollInputSource::TouchFling(FlingCurve::Android),
    );
    let mut ticks = 0;
    loop {
        let before = list.at(1);
        // 96 ms from one picture to the next
        let _ = closed_loop_tick_spaced(&mut list.window, &list.data, 6);
        ticks += 1;
        if ticks > 1 && list.at(1) == before {
            break;
        }
        assert!(ticks < 40, "3000 px/s rolls 1.25 s, not {ticks} x 96 ms");
    }
    assert!(near(list.at(1), 1308.9, 1.5), "{}", list.at(1));
}

#[test]
fn a_finger_stops_the_list_where_it_is() {
    let mut list = List::new(ScrollPhysics::ios(), 5000.0);
    list.push(
        1,
        (0.0, 2000.0),
        ScrollInputSource::TouchFling(FlingCurve::Ios),
    );
    for _ in 0..10 {
        assert!(list.tick());
    }
    let caught = list.at(1);
    assert!(caught > 100.0, "it was rolling: {caught}");
    list.push(0, (0.0, 0.0), ScrollInputSource::TouchCatch);
    list.until_it_rests(1);
    assert_eq!(list.at(1), caught);
}

#[test]
fn a_finger_that_goes_on_moving_takes_the_list_with_it() {
    let mut list = List::new(ScrollPhysics::android(), 5000.0);
    list.push(
        1,
        (0.0, 2000.0),
        ScrollInputSource::TouchFling(FlingCurve::Android),
    );
    for _ in 0..5 {
        assert!(list.tick());
    }
    let caught = list.at(1);
    list.push(0, (0.0, 0.0), ScrollInputSource::TouchCatch);
    list.push(1, (0.0, -30.0), ScrollInputSource::TrackpadContinuous);
    assert!(list.tick());
    assert!(
        near(list.at(1), caught - 30.0, 0.01),
        "{} from {caught}",
        list.at(1)
    );
}

#[test]
fn at_the_end_of_the_list_it_bounces_and_rests_on_the_edge() {
    for (curve, physics) in [
        (FlingCurve::Android, ScrollPhysics::android()),
        (FlingCurve::Ios, ScrollPhysics::ios()),
    ] {
        let mut list = List::new(physics, 300.0);
        list.push(1, (0.0, 3000.0), ScrollInputSource::TouchFling(curve));
        let seen = list.until_it_rests(1);
        let furthest = seen.iter().copied().fold(0.0_f32, f32::max);
        assert!(
            furthest > 200.5 && furthest <= 200.0 + physics.max_overscroll_distance,
            "{curve:?}: a small bounce past 200, not {furthest}"
        );
        assert_eq!(list.at(1), 200.0, "{curve:?}");
    }
}

#[test]
fn a_box_that_does_not_bounce_stops_at_its_edge() {
    let mut list = List::new(ScrollPhysics::windows(), 300.0);
    list.push(
        1,
        (0.0, 3000.0),
        ScrollInputSource::TouchFling(FlingCurve::Android),
    );
    let seen = list.until_it_rests(1);
    assert!(seen.iter().all(|y| *y <= 200.0), "{seen:?}");
    assert_eq!(list.at(1), 200.0);
}

#[test]
fn a_flick_moves_a_box_only_the_way_it_can_go() {
    let mut list = List::new(ScrollPhysics::android(), 5000.0);
    list.push(
        1,
        (900.0, 1000.0),
        ScrollInputSource::TouchFling(FlingCurve::Android),
    );
    while list.tick() {
        assert_eq!(offset_of(&list.window, 1).x, 0.0);
    }
    assert!(near(list.at(1), 194.3, 1.5));
}

#[test]
fn a_flick_of_a_box_that_cannot_move_ends_at_once() {
    let mut list = List::new(ScrollPhysics::android(), 100.0);
    list.push(
        1,
        (0.0, 1000.0),
        ScrollInputSource::TouchFling(FlingCurve::Android),
    );
    assert!(list.until_it_rests(1).len() < 3);
    assert_eq!(list.at(1), 0.0);
}

/// `body(0) > outer(1) > [inner(2) > tall(3), page(4)]`: a list of 300 px in a window of 100 px, on a page.
fn a_list_in_a_page() -> LayoutWindow {
    let mut window = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(400.0, 400.0);
    window.current_window_state = state.clone();
    let page = Dom::create_body().with_css("margin: 0px;").with_child(
        Dom::create_div()
            .with_css("width: 200px; height: 200px; overflow-y: scroll;")
            .with_child(
                Dom::create_div()
                    .with_css("width: 100px; height: 100px; overflow-y: scroll;")
                    .with_child(Dom::create_div().with_css("height: 300px;")),
            )
            .with_child(Dom::create_div().with_css("height: 4000px;")),
    );
    window
        .layout_and_generate_display_list(
            StyledDom::create_from_dom(page),
            &state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
    register_node(&mut window, 1, (200.0, 200.0), (200.0, 4100.0));
    register_node(&mut window, 2, (100.0, 100.0), (100.0, 300.0));
    window
}

#[test]
fn a_list_at_its_end_hands_the_rest_of_the_flick_to_the_page() {
    for (curve, physics) in [
        (FlingCurve::Android, ScrollPhysics::android()),
        (FlingCurve::Ios, ScrollPhysics::ios()),
    ] {
        let mut list = List::of(a_list_in_a_page(), physics);
        list.push(2, (0.0, 3000.0), ScrollInputSource::TouchFling(curve));
        let inner = list.until_it_rests(2);
        assert!(
            inner.iter().all(|y| *y <= 200.0),
            "{curve:?}: the list does not bounce when the page can go on"
        );
        assert_eq!(list.at(2), 200.0, "{curve:?}");
        let both = list.at(2) + list.at(1);
        let alone = curve.at(3000.0, 60.0).0;
        assert!(
            near(both, alone, 60.0),
            "{curve:?}: list and page together went {both}, one long list {alone}"
        );
    }
}

#[test]
fn a_page_at_its_end_too_lets_the_list_bounce() {
    let mut list = List::of(a_list_in_a_page(), ScrollPhysics::ios());
    list.push(1, (0.0, 3900.0), ScrollInputSource::Programmatic);
    assert!(list.tick());
    list.push(
        2,
        (0.0, 3000.0),
        ScrollInputSource::TouchFling(FlingCurve::Ios),
    );
    let seen = list.until_it_rests(2);
    assert!(seen.iter().any(|y| *y > 200.5), "{seen:?}");
    assert_eq!((list.at(2), list.at(1)), (200.0, 3900.0));
}

/// The page is built again while the list rolls, and a banner before the list moves every number up by one.
#[test]
fn a_list_goes_on_rolling_when_the_page_is_built_again_with_other_numbers() {
    use crate::managers::{NodeIdMap, NodeIdRemap};

    let mut list = List::new(ScrollPhysics::android(), 5000.0);
    register_node(&mut list.window, 0, (100.0, 100.0), (100.0, 900.0));
    list.push(
        1,
        (0.0, 3000.0),
        ScrollInputSource::TouchFling(FlingCurve::Android),
    );
    for _ in 0..5 {
        assert!(list.tick());
    }
    let before = list.at(1);
    for number in 0..2 {
        // twice before the physics looks again
        let map = NodeIdMap::from_pairs(
            (0..4).map(|i| (NodeId::new(i + number), NodeId::new(i + number + 1))),
        );
        list.window
            .scroll_manager
            .remap_node_ids(DomId::ROOT_ID, &map);
    }
    assert_eq!(list.at(3), before, "the manager's half");
    let seen = list.until_it_rests(3);
    assert!(
        seen[0] > before + 5.0,
        "no jump and no stop: {before}, then {}",
        seen[0]
    );
    assert!(near(list.at(3), 1308.9, 1.5), "{}", list.at(3));
    assert_eq!(
        list.at(2),
        0.0,
        "the box that stood before it stays where it is"
    );
}

#[test]
fn the_roll_of_a_list_that_is_gone_ends() {
    use crate::managers::{NodeIdMap, NodeIdRemap};

    let mut list = List::new(ScrollPhysics::ios(), 5000.0);
    list.push(
        1,
        (0.0, 3000.0),
        ScrollInputSource::TouchFling(FlingCurve::Ios),
    );
    for _ in 0..5 {
        assert!(list.tick());
    }
    list.window.scroll_manager.remap_node_ids(
        DomId::ROOT_ID,
        &NodeIdMap::from_pairs([(NodeId::new(0), NodeId::new(0))]),
    );
    // Another box of the new page has the number now.
    register_node(&mut list.window, 1, (100.0, 100.0), (100.0, 5000.0));
    list.until_it_rests(1);
    assert_eq!(list.at(1), 0.0);
}
