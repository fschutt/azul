//! The on-screen keyboard over the debug server: `set_keyboard_inset` puts one up on a window that has none (what a phone's
//! shell reports), the focused field is scrolled above it, and `assert_above_keyboard` says whether a node is drawn above it,
//! through the real dispatcher on a headless window.
//!
//! A child of `runner`: the tests read the scroll offset the scenario left.

use azul_core::{
    dom::{Dom, DomId, NodeId, TabIndex},
    styled_dom::StyledDom,
};

use super::run_e2e_test_keeping_runner;
use crate::e2e::{E2eTest, E2eTestResult};

/// body(0) > scroller(1: as high as the 300 px window, scrolls) > [filler(2), field(3: 40 px, focusable, `#field`), tail(4)]:
/// a field `field_top` px down a scrolling page.
fn page(field_top: f32) -> StyledDom {
    let scroller = Dom::create_div()
        .with_css("display: block; width: 400px; height: 300px; margin: 0; padding: 0; overflow-y: auto;")
        .with_child(Dom::create_div().with_css(format!("display: block; height: {field_top}px; margin: 0;").as_str()))
        .with_child(
            Dom::create_div()
                .with_id("field".into())
                .with_tab_index(TabIndex::Auto)
                .with_css("display: block; height: 40px; margin: 0;"),
        )
        .with_child(Dom::create_div().with_css("display: block; height: 1000px; margin: 0;"));
    StyledDom::create_from_dom(Dom::create_body().with_css("margin: 0; padding: 0;").with_child(scroller))
}

/// Run `steps` on a 400 x 300 window showing [`page`]; the result and the scroller's offset after.
fn run(name: &str, field_top: f32, continue_on_failure: bool, steps: serde_json::Value) -> (E2eTestResult, f32) {
    let mut scenario = serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": continue_on_failure },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
    });
    scenario["steps"] = steps;
    let test: E2eTest = serde_json::from_value(scenario).expect("the scenario literal is a valid E2eTest");
    let (result, runner) = run_e2e_test_keeping_runner(&test, Some(page(field_top)));
    let offset = runner
        .layout_window
        .scroll_manager
        .get_current_offset(DomId::ROOT_ID, NodeId::new(1))
        .map_or(0.0, |o| o.y);
    (result, offset)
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

/// The error of the first step that ran `op`.
fn error_of(result: &E2eTestResult, op: &str) -> String {
    result
        .steps
        .iter()
        .find(|s| s.op == op && s.status != "pass")
        .unwrap_or_else(|| panic!("no failed `{op}` step:\n{}", failures(result)))
        .error
        .clone()
        .unwrap_or_default()
}

/// A field at y = 200..240 of a 300 px window; a 120 px keyboard starts at y = 180, so the page scrolls by 60.
///
/// Mutation: the shell's insets stored with no word to the scroll manager (the state before this op existed): the field counts
/// as visible at y = 240 and the page stays where it is.
#[test]
fn a_keyboard_the_scenario_puts_up_scrolls_the_focused_field_above_it() {
    let (result, offset) = run(
        "keyboard_up_after_focus",
        200.0,
        false,
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "focus_node", "selector": "#field" },
            { "op": "wait_frame" },
            { "op": "set_keyboard_inset", "height": 120 },
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard", "selector": "#field" },
        ]),
    );
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario failed:\n{}", failures(&result));
    assert!((offset - 60.0).abs() < 1.0, "the scroller moved by the 60 px the keyboard covers of the field, got {offset}");
}

/// A field that is under the keyboard fails the assertion, which says so; focusing it with the keyboard up (a tab to the next
/// field of a form) scrolls it above the keyboard on its own: the focus reveal aims above the keyboard too.
#[test]
fn a_field_under_the_keyboard_fails_the_assertion_until_it_is_focused() {
    let (result, offset) = run(
        "keyboard_up_before_focus",
        200.0,
        true,
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "set_keyboard_inset", "height": 120 },
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard", "selector": "#field" },
            { "op": "focus_node", "selector": "#field" },
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard", "selector": "#field" },
        ]),
    );
    let first = result.steps.iter().filter(|s| s.op == "assert_above_keyboard").collect::<Vec<_>>();
    assert_eq!(first.len(), 2, "both assertions ran:\n{}", failures(&result));
    assert_eq!(first[0].status, "fail", "nothing is focused: the field is under the keyboard");
    assert!(
        first[0].error.clone().unwrap_or_default().contains("under the keyboard"),
        "the failure says why: {:?}",
        first[0].error
    );
    assert_eq!(first[1].status, "pass", "focused with the keyboard up: above it ({})", failures(&result));
    assert!((offset - 60.0).abs() < 1.0, "the focus reveal moved the scroller by 60 px, got {offset}");
}

/// A field that already ends above the keyboard stays where it is, and a keyboard that leaves leaves the page where it is.
#[test]
fn a_field_above_the_keyboard_is_not_scrolled_and_a_keyboard_that_leaves_scrolls_nothing() {
    let (result, offset) = run(
        "keyboard_over_a_high_field",
        20.0,
        false,
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "focus_node", "selector": "#field" },
            { "op": "set_keyboard_inset", "height": 120 },
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard", "selector": "#field" },
            { "op": "assert_scroll", "selector": "div", "y": 0 },
        ]),
    );
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario failed:\n{}", failures(&result));
    assert!(offset.abs() < 0.5, "nothing scrolled, got {offset}");

    let (result, offset) = run(
        "keyboard_leaves",
        200.0,
        true,
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "focus_node", "selector": "#field" },
            { "op": "set_keyboard_inset", "height": 120 },
            { "op": "wait_frame" },
            { "op": "set_keyboard_inset", "height": 0 },
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard", "selector": "#field" },
        ]),
    );
    assert!((offset - 60.0).abs() < 1.0, "the page stays where the keyboard left it, got {offset}");
    let error = error_of(&result, "assert_above_keyboard");
    assert!(error.contains("no keyboard is up"), "with the keyboard gone the assertion does not hold vacuously: {error}");
}

/// The assertion does not hold for any layout while no keyboard is up, and the op refuses a height that is none.
#[test]
fn the_assertion_needs_a_keyboard_and_the_op_a_height() {
    let (result, _) = run(
        "no_keyboard",
        200.0,
        true,
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard", "selector": "#field" },
            { "op": "set_keyboard_inset", "height": -5 },
            { "op": "set_keyboard_inset", "height": 120 },
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard", "selector": "#nothing" },
            { "op": "assert_above_keyboard", "selector": "" },
            { "op": "assert_above_keyboard" },
        ]),
    );
    let failed: Vec<(String, String)> = result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| (s.op.clone(), s.error.clone().unwrap_or_default()))
        .collect();
    assert_eq!(failed.len(), 5, "five steps refuse: {failed:#?}");
    assert!(failed[0].1.contains("no keyboard is up"), "{:?}", failed[0]);
    assert!(failed[1].1.contains("no height"), "a negative height is refused: {:?}", failed[1]);
    assert!(failed[2].1.contains("no node matches"), "{:?}", failed[2]);
    assert!(failed[3].1.contains("'selector' is empty"), "{:?}", failed[3]);
    assert!(failed[4].1.contains("nothing is focused"), "without a selector the focused node is meant: {:?}", failed[4]);
}

/// The display the window sits on tells the keyboard too: its top edge and height, `null` while none is up (on a phone, what the shell
/// reported: how a scenario sees that the engine heard the keyboard at all).
#[test]
fn the_display_features_tell_the_keyboard() {
    let (result, _) = run(
        "keyboard_in_the_display_features",
        200.0,
        false,
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "get_display_features" },
            { "op": "assert_response", "contains": "\"keyboard\":null" },
            { "op": "set_keyboard_inset", "height": 120 },
            { "op": "wait_frame" },
            { "op": "get_display_features" },
            { "op": "assert_response", "contains": "\"keyboard\":{" },
            { "op": "assert_response", "contains": "\"top\":180.0" },
            { "op": "assert_response", "contains": "\"height\":120.0" },
        ]),
    );
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario failed:\n{}", failures(&result));
}

/// Without a selector the assertion is about the focused node: the field the person types in, whatever the app calls it.
#[test]
fn without_a_selector_the_assertion_is_about_the_focused_node() {
    let (result, _) = run(
        "focused_node_above_keyboard",
        200.0,
        false,
        serde_json::json!([
            { "op": "wait_frame" },
            { "op": "focus_node", "selector": "#field" },
            { "op": "set_keyboard_inset", "height": 120 },
            { "op": "wait_frame" },
            { "op": "assert_above_keyboard" },
        ]),
    );
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario failed:\n{}", failures(&result));
}
