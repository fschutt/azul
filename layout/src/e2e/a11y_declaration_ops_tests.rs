//! The accessibility value and states an app declares on a node in place (`CallbackInfo::set_accessibility_value`,
//! `set_accessibility_state`: a slider that moves its thumb, a switch that flips) are in the accessibility tree a
//! screen reader reads at once, through the real dispatcher on a headless window. The node is written in place and
//! no layout follows, and the tree puts a document whose generation did not move back unread: the declaration used
//! to reach it only with a later layout.

use super::{run_e2e_test, E2eTest, E2eTestResult};

/// Run `steps` after the mount of a label and a box, as one headless scenario. A red step does not end the run, so
/// every assertion is read.
fn run(steps: Vec<serde_json::Value>) -> E2eTestResult {
    let mut all = vec![
        serde_json::json!({
            "op": "mount",
            "html": ["<div id=\"root\"><p id=\"label\">hello</p><div id=\"box\">box</div></div>"],
            "css": ["#root { width: 400px; height: 300px; font-size: 16px; }"],
        }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    all.extend(steps);
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "a11y_declarations",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
}

/// Every red step, one line each - what a failing run prints.
fn failures(result: &E2eTestResult) -> String {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("  step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The value a node declares in place is the value the tree answers the next step with, and a second declaration
/// replaces the first.
#[test]
fn a_value_declared_on_a_node_in_place_is_in_the_accessibility_tree_at_once() {
    let result = run(vec![
        serde_json::json!({ "op": "get_node_accessibility", "selector": "#label" }),
        serde_json::json!({ "op": "assert_response", "path": "value", "equals": null }),
        serde_json::json!({ "op": "set_accessibility_value", "node_id": "#label", "value": "seven" }),
        serde_json::json!({ "op": "get_node_accessibility", "selector": "#label" }),
        serde_json::json!({ "op": "assert_response", "path": "value", "equals": "seven" }),
        serde_json::json!({ "op": "assert_response", "path": "name", "equals": "hello" }),
        serde_json::json!({ "op": "set_accessibility_value", "node_id": "#label", "value": "eight" }),
        serde_json::json!({ "op": "get_node_accessibility", "selector": "#label" }),
        serde_json::json!({ "op": "assert_response", "path": "value", "equals": "eight" }),
    ]);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the declared value did not reach the tree:\n{}",
        failures(&result)
    );
}

/// The same for the states: a box declared expanded is announced expanded.
#[test]
fn states_declared_on_a_node_in_place_are_in_the_accessibility_tree_at_once() {
    let result = run(vec![
        serde_json::json!({ "op": "get_node_accessibility", "selector": "#box" }),
        serde_json::json!({ "op": "assert_response", "path": "expanded", "equals": null }),
        serde_json::json!({ "op": "set_accessibility_state", "node_id": "#box", "states": ["expanded"] }),
        serde_json::json!({ "op": "get_node_accessibility", "selector": "#box" }),
        serde_json::json!({ "op": "assert_response", "path": "expanded", "equals": true }),
    ]);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the declared states did not reach the tree:\n{}",
        failures(&result)
    );
}
