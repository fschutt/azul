//! One frame of the scroll easings (`ScrollManager::advance_easings`): the step every frame driver takes before it paints.

use azul_core::{
    dom::{DomId, NodeId, ScrollbarOrientation},
    events::EasingFunction,
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    task::{Duration, Instant, SystemTick, SystemTickDiff},
};

use super::ScrollManager;
use crate::solver3::scrollbar::ScrollbarPresence;

const DOM: DomId = DomId::ROOT_ID;

fn node() -> NodeId {
    NodeId::new(0)
}

/// A deterministic instant on the tick clock.
fn at(t: u64) -> Instant {
    Instant::Tick(SystemTick::new(t))
}

fn ticks(d: u64) -> Duration {
    Duration::Tick(SystemTickDiff { tick_diff: d })
}

/// A box of 100 x 100 over 100 x 500, with a classic bar down its right edge, scrolling to 400 over 100 ticks.
fn gliding_box() -> ScrollManager {
    let mut manager = ScrollManager::new();
    manager.register_or_update_scroll_node(
        DOM,
        node(),
        LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(100.0, 100.0)),
        LogicalSize::new(100.0, 500.0),
        at(0),
        ScrollbarPresence::None,
        ScrollbarPresence::Classic { thickness: 16.0 },
    );
    manager.scroll_to(
        DOM,
        node(),
        LogicalPosition::new(0.0, 400.0),
        ticks(100),
        EasingFunction::Linear,
        at(0),
    );
    manager
}

fn offset_y(manager: &ScrollManager) -> f32 {
    manager
        .get_current_offset(DOM, node())
        .expect("the box has a scroll state")
        .y
}

/// An easing is where the clock puts it, and the frame that moves it is owed until it has landed.
#[test]
fn a_running_easing_is_moved_to_where_the_clock_puts_it() {
    let mut manager = gliding_box();

    assert!(manager.advance_easings(|| at(50)), "half way: a repaint is owed");
    assert!((offset_y(&manager) - 200.0).abs() < 0.001, "half of 400 px: {}", offset_y(&manager));
    assert!(manager.has_active_animations(), "the easing is not over");

    assert!(manager.advance_easings(|| at(100)), "the landing frame is owed too");
    assert!((offset_y(&manager) - 400.0).abs() < 0.001, "the target: {}", offset_y(&manager));
    assert!(!manager.has_active_animations(), "the easing ended at its target");

    assert!(!manager.advance_easings(|| at(500)), "a landed easing owes nothing");
    assert!((offset_y(&manager) - 400.0).abs() < 0.001);
}

/// A manager with nothing running does not ask for the clock: an idle window pays nothing per frame.
#[test]
fn an_idle_manager_does_not_read_the_clock() {
    let mut idle = ScrollManager::new();
    assert!(!idle.advance_easings(|| panic!("an idle manager asked for the time")));

    let mut landed = gliding_box();
    assert!(landed.advance_easings(|| at(100)));
    assert!(!landed.advance_easings(|| panic!("a landed easing asked for the time")));
}

/// The thumb of the bar follows the offset the frame painted: a press finds it where it is drawn.
#[test]
fn the_bar_is_built_again_for_the_offset_the_frame_moved_to() {
    let mut manager = gliding_box();
    manager.calculate_scrollbar_states();
    let thumb_at = |manager: &ScrollManager| {
        manager
            .get_scrollbar_state(DOM, node(), ScrollbarOrientation::Vertical)
            .expect("the box overflows, so it has a bar")
            .thumb_offset
    };
    assert_eq!(thumb_at(&manager), 0.0, "the thumb starts at the top");

    assert!(manager.advance_easings(|| at(50)));
    assert!(thumb_at(&manager) > 0.0, "the thumb moved with the offset: {}", thumb_at(&manager));

    assert!(manager.advance_easings(|| at(100)));
    let landed = thumb_at(&manager);
    assert!(landed > 0.0);

    assert!(!manager.advance_easings(|| at(500)));
    assert_eq!(thumb_at(&manager), landed, "a frame that moves nothing leaves the bar as it is");
}
