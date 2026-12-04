//! The invariant X6 of `assert_manager_invariants`, and the focus rule it rests on.
//!
//! X6: a text session needs no focus, and a focus that is set names a node that exists. A click on a paragraph places a caret
//! and focuses nothing. An app that calls `move_cursor` on a host that never took the focus has a session there. The
//! selection of a browser lives the same way.

use super::{run_e2e_test, run_e2e_test_keeping_runner, E2eTest, E2eTestResult};
use crate::e2e::full::x6_violation;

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

/// The window after `steps` ran on a page of `html`, to read the managers.
fn window_after(html: &[&str], steps: Vec<serde_json::Value>) -> crate::window::LayoutWindow {
    let mut all = vec![
        serde_json::json!({
            "op": "mount",
            "html": html,
            "css": [
                "* { margin: 0; padding: 0; }",
                "#target { width: 300px; height: 40px; font-size: 16px; user-select: text; }",
                "#other { width: 100px; height: 40px; }",
            ],
        }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    all.extend(steps);
    all.push(serde_json::json!({ "op": "wait_frame" }));
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "manager_invariants_focus_rule",
        "setup": { "window_width": 400, "window_height": 200, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let (result, runner) = run_e2e_test_keeping_runner(&test, None);
    assert!(result.status == "pass" && result.steps_failed == 0, "{}", failures(&result));
    runner.layout_window
}

fn has_session(lw: &crate::window::LayoutWindow) -> bool {
    lw.text_edit_manager.multi_cursor.is_some()
}

fn has_range(lw: &crate::window::LayoutWindow) -> bool {
    lw.text_edit_manager.multi_cursor.as_ref().is_some_and(|mc| {
        mc.selections
            .iter()
            .any(|s| matches!(s.selection, azul_core::selection::Selection::Range(_)))
    })
}

const EDITABLE_AND_ANOTHER_FOCUS: [&str; 2] = [
    "<div id=\"target\" contenteditable=\"true\">Editable text</div>",
    "<div id=\"other\" tabindex=\"0\">Another focus</div>",
];

/// The rule X6 rests on, premise: a click into an editing host opens a session in it.
#[test]
fn a_click_into_an_editing_host_opens_a_session() {
    let lw = window_after(&EDITABLE_AND_ANOTHER_FOCUS, vec![serde_json::json!({ "op": "click", "selector": "#target" })]);
    assert!(has_session(&lw), "the click opened no session");
    assert!(lw.focus_manager.get_focused_node().is_some(), "the click focused nothing");
}

/// A session in an editing host ends when the host loses the focus: the blur clears it, so a caret nobody can type into
/// does not stay. Without the clear of the focus handler the session outlives its focus and this test is red.
#[test]
fn a_session_in_an_editing_host_ends_when_the_host_loses_the_focus() {
    let lw = window_after(
        &EDITABLE_AND_ANOTHER_FOCUS,
        vec![
            serde_json::json!({ "op": "click", "selector": "#target" }),
            serde_json::json!({ "op": "wait_frame" }),
            serde_json::json!({ "op": "focus_node", "selector": "#other" }),
        ],
    );
    assert!(!has_session(&lw), "the session outlived the focus of its host");
}

/// A range over static text is a selection, not an editing session: the same focus change leaves it alone, as a click
/// on a button leaves the selection of a browser.
#[test]
fn a_range_over_static_text_survives_a_focus_change() {
    let steps = |focus: bool| {
        let mut steps = vec![
            serde_json::json!({ "op": "mouse_move", "x": 2, "y": 8 }),
            serde_json::json!({ "op": "mouse_down", "x": 2, "y": 8, "button": "left" }),
            serde_json::json!({ "op": "mouse_move", "x": 120, "y": 8 }),
            serde_json::json!({ "op": "mouse_up", "x": 120, "y": 8, "button": "left" }),
            serde_json::json!({ "op": "wait_frame" }),
        ];
        if focus {
            steps.push(serde_json::json!({ "op": "focus_node", "selector": "#other" }));
        }
        steps
    };
    let page = [
        "<p id=\"target\">Selectable text that nothing focuses, long enough to drag over.</p>",
        "<div id=\"other\" tabindex=\"0\">Another focus</div>",
    ];
    assert!(has_range(&window_after(&page, steps(false))), "premise: the drag selected a range");
    assert!(has_range(&window_after(&page, steps(true))), "the focus change took the selection away");
}
