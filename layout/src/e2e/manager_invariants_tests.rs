//! The invariants of `assert_manager_invariants` that the corpus found broken by an ordinary interaction.
//!
//! X6: a text session needs no focus, and a focus that is set names a node that exists. A click on a paragraph places a caret
//! and focuses nothing. An app that calls `move_cursor` on a host that never took the focus has a session there. The
//! selection of a browser lives the same way.
//!
//! X10 for the GPU state: a virtual view whose host lays out no box (hidden, or deleted in place) loses its child DOM, and the
//! state the window keeps for that DOM goes with it.

use super::{full::x6_violation, run_e2e_test, E2eTest, E2eTestResult};

fn run(steps: serde_json::Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "manager_invariants_x6",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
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

/// Mount `html`, click `#target`, and sweep X6 over the managers that hold the session.
fn click_then_sweep(html: &str) -> E2eTestResult {
    run(serde_json::json!([
        {
            "op": "mount",
            "html": [html],
            "css": ["#target { width: 300px; height: 40px; font-size: 16px; user-select: text; }"],
        },
        { "op": "wait_frame" },
        { "op": "click", "selector": "#target" },
        { "op": "wait_frame" },
        { "op": "assert_manager_invariants", "cross": ["X6"], "managers": ["text_edit", "focus"], "min_checked": 1 },
    ]))
}

/// The click on selectable text opens a session and sets no focus. Before X6 knew that, the sweep called it a dangling state.
#[test]
fn a_click_on_static_text_leaves_a_selection_that_needs_no_focus() {
    let result = click_then_sweep("<p id=\"target\">Selectable text that nothing focuses.</p>");
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "X6 held a selection over static text to a focus:\n{}",
        failures(&result)
    );
}

/// A click into an editing host focuses it, and the session has its focus.
#[test]
fn a_click_into_an_editing_host_leaves_a_session_with_its_focus() {
    let result = click_then_sweep("<div id=\"target\" contenteditable=\"true\">Editable text</div>");
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "X6 failed a session that has its focus:\n{}",
        failures(&result)
    );
}

/// An app that moves the caret of a host that never took the focus has a session there, and no focus anywhere.
#[test]
fn a_caret_an_app_placed_in_an_unfocused_editing_host_needs_no_focus() {
    let result = run(serde_json::json!([
        {
            "op": "mount",
            "html": ["<div id=\"target\" contenteditable=\"true\">Editable text</div>"],
            "css": ["#target { width: 300px; height: 40px; font-size: 16px; }"],
        },
        { "op": "wait_frame" },
        { "op": "move_cursor", "node_id": "#target", "cursor": 3 },
        { "op": "wait_frame" },
        { "op": "assert_manager_invariants", "cross": ["X6"], "managers": ["text_edit", "focus"], "min_checked": 1 },
    ]));
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "X6 held a programmatic session to a focus:\n{}",
        failures(&result)
    );
}

#[test]
fn a_session_without_a_focus_holds() {
    assert_eq!(x6_violation(None), None);
}

#[test]
fn a_live_focus_holds() {
    assert_eq!(x6_violation(Some(true)), None);
}

#[test]
fn a_focus_on_a_node_that_is_gone_is_a_violation() {
    assert!(x6_violation(Some(false)).is_some_and(|why| why.contains("no longer exists")));
}

/// A page with one virtual-view list in `#list` inside `#frame`, then `steps` after the first frame.
fn list_page_then(steps: &[serde_json::Value]) -> E2eTestResult {
    let mut all = vec![
        serde_json::json!({
            "op": "mount",
            "collapse_whitespace": true,
            "html": ["<div id=\"frame\"><div id=\"list\"></div></div>"],
            "css": [
                "#frame { width: 400px; height: 300px; background: white; }",
                "#list { display: block; width: 300px; height: 200px; overflow: auto; background: lightgray; }",
            ],
            "virtual_views": [{
                "selector": "#list",
                "rows": 500,
                "row_height": 24,
                "row_html": ["<div class=\"label\">Row {n}</div>"],
                "row_css": [".label { font-size: 14px; font-family: \"Azul Mock Mono\"; }"],
            }],
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 100 }),
        serde_json::json!({ "op": "assert_manager_invariants", "managers": ["gpu_state"] }),
    ];
    all.extend(steps.iter().cloned());
    all.push(serde_json::json!({ "op": "wait_frame" }));
    all.push(serde_json::json!({ "op": "wait", "ms": 100 }));
    all.push(serde_json::json!({ "op": "assert_manager_invariants", "managers": ["gpu_state"], "min_checked": 1 }));
    run(serde_json::Value::Array(all))
}

#[test]
fn hiding_the_host_of_a_virtual_view_lets_go_of_the_gpu_state_of_its_child_dom() {
    let result = list_page_then(&[serde_json::json!({
        "op": "set_node_css_override", "selector": "#list", "property": "display", "value": "none",
    })]);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the hidden view's child DOM left its GPU cache behind:\n{}",
        failures(&result)
    );
}

#[test]
fn deleting_the_host_of_a_virtual_view_lets_go_of_the_gpu_state_of_its_child_dom() {
    let result = list_page_then(&[serde_json::json!({ "op": "delete_node", "selector": "#list" })]);
    assert!(
        result.status == "pass" && result.steps_failed == 0,
        "the deleted view's child DOM left its GPU cache behind:\n{}",
        failures(&result)
    );
}
