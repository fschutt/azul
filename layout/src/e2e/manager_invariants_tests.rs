//! The invariant X6 of `assert_manager_invariants`: an editing session in editable text has a live focus, and a selection
//! over static text needs none. A click on a paragraph places a caret, no element takes the focus, and a browser's selection
//! lives the same way.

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

#[test]
fn an_editing_session_without_a_focus_is_a_violation() {
    assert!(x6_violation(true, None).is_some_and(|why| why.starts_with("X6")));
}

#[test]
fn a_selection_over_static_text_without_a_focus_holds() {
    assert_eq!(x6_violation(false, None), None);
}

#[test]
fn a_live_focus_holds_for_either_kind_of_session() {
    assert_eq!(x6_violation(true, Some(true)), None);
    assert_eq!(x6_violation(false, Some(true)), None);
}

#[test]
fn a_focus_on_a_node_that_is_gone_is_a_violation_for_either_kind_of_session() {
    assert!(x6_violation(true, Some(false)).is_some_and(|why| why.contains("no longer exists")));
    assert!(x6_violation(false, Some(false)).is_some_and(|why| why.contains("no longer exists")));
}
