//! A scripted `click` on a window that sits on a phone is a tap: the pointer is gone once the click is delivered.
//!
//! A finger that lifted leaves nothing under it (touch has no hover), and the shells end a real tap so (`android/mod.rs`,
//! `ios/mod.rs`: the pointer leaves after the click). The `click` op is a mouse click - move, press, release - and left the
//! pointer over the control it clicked, so a picture taken after it on a phone showed the tapped button in its hover face (WP-E1's
//! ledger E10). On a touch platform, and in a window with a simulated phone (`WindowFlags::display_preset`), the op ends with the
//! pointer out of the window; on a desktop it does not.

use super::{run_e2e_test, E2eTest, E2eTestResult};

fn run(name: &str, steps: Vec<serde_json::Value>) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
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

/// A blue box with a green hover face, mounted and landed; `before_the_click` runs between the mount and the click.
fn box_clicked(before_the_click: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let mut steps = vec![
        serde_json::json!({
            "op": "mount",
            "html": ["<div id=\"box\"></div>"],
            "css": ["html, body { margin: 0; }",
                    "#box { width: 200px; height: 100px; background-color: #0000ff; }",
                    "#box:hover { background-color: #00ff00; }"],
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 100 }),
    ];
    steps.extend(before_the_click);
    steps.extend([
        serde_json::json!({ "op": "click", "selector": "#box" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 200 }),
        serde_json::json!({ "op": "get_node_css_properties", "selector": "#box" }),
    ]);
    steps
}

fn answer_contains(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "contains": fragment })
}

fn answer_lacks(fragment: &str) -> serde_json::Value {
    serde_json::json!({ "op": "assert_response", "not_contains": fragment })
}

/// The control: a click on a desktop window is a mouse click, and the pointer stays over the box (its hover face is the
/// face a mouse shows). Without this the test below would pass for any page that never hovers.
#[test]
fn a_click_on_a_desktop_window_leaves_the_pointer_over_the_node() {
    let mut steps = box_clicked(Vec::new());
    steps.push(answer_contains("background-color: #00ff00ff"));
    let result = run("click_on_a_desktop", steps);
    assert!(result.status == "pass" && result.steps_failed == 0, "failed:\n{}", failures(&result));
}

/// On a window that sits on a Pixel 8 the click is a tap: the box is not hovered afterwards.
///
/// Mutation: `click_is_a_tap` answering false (the pointer stays over the node, the hover face is the green one).
#[test]
fn a_click_on_a_window_on_a_phone_is_a_tap_that_leaves_nothing_hovered() {
    let mut steps = box_clicked(vec![
        serde_json::json!({ "op": "set_display_preset", "preset": "pixel8" }),
        serde_json::json!({ "op": "wait_frame" }),
    ]);
    steps.push(answer_contains("background-color: #0000ffff"));
    steps.push(answer_lacks("background-color: #00ff00ff"));
    let result = run("click_on_a_phone", steps);
    assert!(result.status == "pass" && result.steps_failed == 0, "failed:\n{}", failures(&result));
}
