//! `assert_layout` with `center_x`, `center_y` and `within`: a box is centred in its container whatever the page around them does.
//!
//! A scenario of an app cannot say where a pill stands in the window, because the tabs before it move it. It can say that the icon of the
//! pill has its middle in the pill's middle: `{"selector": ".icon", "within": ".pill", "property": "center_x", "expected": 0}`.

use super::{run_e2e_test, E2eTest, E2eTestResult};

/// A 100 x 60 box that centres a 20 x 10 child, 30 px from the left of the page and 20 px from its top, and a second box the same size
/// that leaves its child in the top left corner.
fn page() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "op": "mount",
            "html": [
                "<div id=\"centred\"><div id=\"icon\"></div></div>",
                "<div id=\"corner\"><div id=\"mark\"></div></div>",
            ],
            "css": [
                "html, body { margin: 0; }",
                "#centred { margin: 20px 0 0 30px; width: 100px; height: 60px; display: flex; align-items: center; justify-content: center; }",
                "#icon { width: 20px; height: 10px; }",
                "#corner { margin: 20px 0 0 30px; width: 100px; height: 60px; }",
                "#mark { width: 20px; height: 10px; }",
            ],
        }),
        serde_json::json!({ "op": "wait_frame" }),
    ]
}

fn run(steps: Vec<serde_json::Value>, continue_on_failure: bool) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "assert_layout_centre",
        "config": { "continue_on_failure": continue_on_failure },
        "setup": { "window_width": 300, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
}

fn assert_layout(selector: &str, within: Option<&str>, property: &str, expected: f64) -> serde_json::Value {
    let mut step = serde_json::json!({
        "op": "assert_layout", "selector": selector, "property": property, "expected": expected, "tolerance": 0.5
    });
    if let Some(container) = within {
        step["within"] = serde_json::Value::String(container.to_string());
    }
    step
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

#[test]
fn a_centred_child_has_its_middle_in_the_middle_of_its_container() {
    let mut steps = page();
    steps.extend([
        assert_layout("#icon", Some("#centred"), "center_x", 0.0),
        assert_layout("#icon", Some("#centred"), "center_y", 0.0),
    ]);
    let result = run(steps, false);
    assert!(result.status == "pass" && result.steps_failed == 0, "{}", failures(&result));
}

#[test]
fn a_child_in_the_corner_is_off_the_middle_by_the_rest_of_the_container() {
    let mut steps = page();
    steps.extend([
        // (100 - 20) / 2 to the left of the middle, (60 - 10) / 2 above it
        assert_layout("#mark", Some("#corner"), "center_x", -40.0),
        assert_layout("#mark", Some("#corner"), "center_y", -25.0),
        // with a container, x and y count from the container's corner
        assert_layout("#mark", Some("#corner"), "x", 0.0),
        assert_layout("#mark", Some("#corner"), "y", 0.0),
        // and the middle, asked for centred, is not: the assertion fails
        assert_layout("#mark", Some("#corner"), "center_x", 0.0),
    ]);
    let result = run(steps, true);
    let failed: Vec<usize> = result.steps.iter().filter(|s| s.status != "pass").map(|s| s.step_index).collect();
    assert_eq!(failed, vec![6], "only the last assertion fails:\n{}", failures(&result));
}

#[test]
fn without_a_container_the_values_are_the_windows() {
    let mut steps = page();
    steps.extend([
        assert_layout("#centred", None, "x", 30.0),
        assert_layout("#centred", None, "center_x", 80.0),
        assert_layout("#centred", None, "center_y", 50.0),
    ]);
    let result = run(steps, false);
    assert!(result.status == "pass" && result.steps_failed == 0, "{}", failures(&result));
}

#[test]
fn a_container_that_is_not_there_fails_and_says_so() {
    let mut steps = page();
    steps.push(assert_layout("#icon", Some("#nowhere"), "center_x", 0.0));
    let result = run(steps, true);
    let message = result.steps.last().and_then(|s| s.error.clone()).unwrap_or_default();
    assert!(message.contains("no node matches the 'within' selector '#nowhere'"), "{message}");
}
