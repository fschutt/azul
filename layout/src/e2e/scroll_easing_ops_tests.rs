//! A smooth scroll (`scroll_into_view` with `behavior: smooth`) is an easing of the scroll manager, and the frame of a window
//! moves it. A scenario that waits must see it move: a `wait` is a turn of the loop on a clock the scenario has moved, so the
//! easing is where that clock puts it. Through the real dispatcher on a headless window.
//!
//! A child of `runner`: the tests read the scroll offset and the easing the scenario left.

use azul_core::{
    dom::{Dom, DomId, NodeId},
    styled_dom::StyledDom,
};

use super::run_e2e_test_keeping_runner;
use crate::e2e::{E2eTest, E2eTestResult};

/// body(0) > scroller(1: 200 px high, scrolls) > [filler(2: 900 px), target(3: 40 px, `#target`), tail(4: 800 px)]: the target
/// is 900 px down a page that scrolls to 1540.
fn page() -> StyledDom {
    let scroller = Dom::create_div()
        .with_id("scroller".into())
        .with_css("display: block; width: 300px; height: 200px; margin: 0; padding: 0; overflow-y: auto;")
        .with_child(Dom::create_div().with_css("display: block; height: 900px; margin: 0;"))
        .with_child(
            Dom::create_div()
                .with_id("target".into())
                .with_css("display: block; height: 40px; margin: 0;"),
        )
        .with_child(Dom::create_div().with_css("display: block; height: 800px; margin: 0;"));
    StyledDom::create_from_dom(Dom::create_body().with_css("margin: 0; padding: 0;").with_child(scroller))
}

/// Run `steps` on a 400 x 300 window showing [`page`]; the result, the scroller's offset after and whether an easing still runs.
fn run(name: &str, steps: serde_json::Value) -> (E2eTestResult, f32, bool) {
    let mut scenario = serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
    });
    scenario["steps"] = steps;
    let test: E2eTest = serde_json::from_value(scenario).expect("the scenario literal is a valid E2eTest");
    let (result, runner) = run_e2e_test_keeping_runner(&test, Some(page()));
    let offset = runner
        .layout_window
        .scroll_manager
        .get_current_offset(DomId::ROOT_ID, NodeId::new(1))
        .map_or(0.0, |o| o.y);
    let easing = runner.layout_window.scroll_manager.has_active_animations();
    (result, offset, easing)
}

fn failures(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("  step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The smooth scroll takes 300 ms and eases out: `1 - (1 - t)^3` of the 900 px. A turn of `wait` moves the engine's clock and the
/// frame after it moves the easing: 100 ms in, a third of the way in time and 70 % of the way in distance; 200 ms in, 96 %; at 300 ms
/// it has landed and no easing runs.
#[test]
fn a_smooth_scroll_moves_with_the_waits_of_a_scenario() {
    let (result, offset, easing) = run(
        "a_smooth_scroll_moves_with_the_waits_of_a_scenario",
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "scroll_into_view", "selector": "#target", "block": "start", "behavior": "smooth" },
            { "op": "assert_scroll", "selector": "#scroller", "y": 0, "tolerance": 1 },
            { "op": "wait", "ms": 100 },
            { "op": "assert_scroll", "selector": "#scroller", "y": 633.3, "tolerance": 2 },
            { "op": "wait", "ms": 100 },
            { "op": "assert_scroll", "selector": "#scroller", "y": 866.7, "tolerance": 2 },
            { "op": "wait", "ms": 100 },
            { "op": "assert_scroll", "selector": "#scroller", "y": 900, "tolerance": 0.5 },
        ]),
    );
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the smooth scroll did not follow the waits:\n{}",
        failures(&result)
    );
    assert!((offset - 900.0).abs() < 0.5, "the scroller landed on its target: {offset}");
    assert!(!easing, "the easing is over");
}

/// `wait_settled` ends once the easing has landed, and the scroller stands on its target.
#[test]
fn a_scenario_that_waits_for_a_smooth_scroll_to_settle_finds_it_landed() {
    let (result, offset, easing) = run(
        "a_scenario_that_waits_for_a_smooth_scroll_to_settle_finds_it_landed",
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "scroll_into_view", "selector": "#target", "block": "start", "behavior": "smooth" },
            { "op": "wait_settled", "timeout_ms": 3000 },
            { "op": "assert_scroll", "selector": "#scroller", "y": 900, "tolerance": 0.5 },
        ]),
    );
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the settle did not end on the landed scroll:\n{}",
        failures(&result)
    );
    assert!((offset - 900.0).abs() < 0.5, "the scroller landed on its target: {offset}");
    assert!(!easing, "the easing is over");
}

/// A turn on a window with no easing running is not a frame: `wait` turns on a still page leave the scroller where it is.
#[test]
fn waits_on_a_still_page_leave_the_scroller_where_it_is() {
    let (result, offset, easing) = run(
        "waits_on_a_still_page_leave_the_scroller_where_it_is",
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "wait", "ms": 500 },
            { "op": "wait", "ms": 500 },
            { "op": "assert_scroll", "selector": "#scroller", "y": 0, "tolerance": 0.1 },
        ]),
    );
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "a still page moved:\n{}",
        failures(&result)
    );
    assert_eq!(offset, 0.0);
    assert!(!easing);
}
