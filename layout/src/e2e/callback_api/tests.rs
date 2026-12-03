//! The `CallbackInfo` ops driven end to end: the scenario runner parses the op
//! by the method's name, the step's callback calls the method, and the answer
//! is read back with `assert_response`.

use serde_json::{json, Value};

use super::super::{run_e2e_test, E2eTest, E2eTestResult};

fn run(steps: Value) -> E2eTestResult {
    let test: E2eTest = serde_json::from_value(json!({
        "name": "callback_api",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test(&test)
}

fn failures(result: &E2eTestResult) -> Vec<(usize, String)> {
    result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| (s.step_index, s.error.clone().unwrap_or_default()))
        .collect()
}

fn assert_passes(result: &E2eTestResult) {
    let failed = failures(result);
    assert!(failed.is_empty(), "failing steps: {failed:#?}");
}

const EDITOR: &str = "<div id=\"ed\" contenteditable=\"true\">hello world</div>";

#[test]
fn a_reader_is_called_by_its_method_name_and_its_answer_is_the_result() {
    assert_passes(&run(json!([
        { "op": "mount", "html": [EDITOR] },
        { "op": "wait_frame" },
        { "op": "get_node_text_length", "target": "#ed" },
        { "op": "assert_response", "path": "method", "equals": "get_node_text_length" },
        { "op": "assert_response", "path": "result", "equals": 11 },
        { "op": "get_node_tag_name", "node_id": "#ed" },
        { "op": "assert_response", "path": "result", "contains": "div" },
    ])));
}

#[test]
fn a_mutator_goes_through_the_callbacks_changes_and_is_seen_on_the_next_frame() {
    assert_passes(&run(json!([
        { "op": "mount", "html": [EDITOR] },
        { "op": "wait_frame" },
        { "op": "focus_next" },
        { "op": "wait_frame" },
        { "op": "get_focus_state" },
        { "op": "assert_response", "contains": "\"has_focus\":true" },
        { "op": "clear_focus" },
        { "op": "wait_frame" },
        { "op": "get_focus_state" },
        { "op": "assert_response", "contains": "\"has_focus\":false" },
    ])));
}

#[test]
fn a_selector_that_names_no_node_fails_the_step_and_says_which_field() {
    let result = run(json!([
        { "op": "mount", "html": [EDITOR] },
        { "op": "wait_frame" },
        { "op": "get_node_text_length", "target": "#nope" },
    ]));
    let failed = failures(&result);
    assert_eq!(failed.len(), 1, "{failed:#?}");
    assert!(
        failed[0].1.contains("get_node_text_length") && failed[0].1.contains("'target'"),
        "{failed:#?}"
    );
}

#[test]
fn a_missing_required_field_is_refused_when_the_op_is_parsed() {
    let result = run(json!([
        { "op": "mount", "html": [EDITOR] },
        { "op": "wait_frame" },
        { "op": "move_cursor_left", "target": "#ed" },
    ]));
    let failed = failures(&result);
    assert_eq!(failed.len(), 1, "{failed:#?}");
    assert!(failed[0].1.contains("extend_selection"), "{failed:#?}");
}

#[test]
fn a_plain_enum_argument_is_spelled_in_snake_case_and_a_wrong_one_lists_the_choices() {
    let result = run(json!([
        { "op": "mount", "html": [EDITOR] },
        { "op": "wait_frame" },
        { "op": "play_system_sound", "sound": "click" },
        { "op": "play_system_sound", "sound": "Clack" },
    ]));
    let failed = failures(&result);
    assert_eq!(failed.len(), 1, "{failed:#?}");
    assert!(failed[0].1.contains("toggle_on"), "{failed:#?}");
}

#[test]
fn a_keyring_op_refuses_unless_the_runs_keyring_is_the_stand_in() {
    let result = run(json!([
        { "op": "mount", "html": [EDITOR] },
        { "op": "wait_frame" },
        { "op": "keyring_get", "key": "vault" },
    ]));
    // Either the run's keyring is the stand-in (test-hooks builds) and the
    // request goes out, or the op refuses and names why.
    for (_, why) in failures(&result) {
        assert!(why.contains("stand-in"), "{why}");
    }
}

#[test]
fn every_op_documents_its_json_and_every_method_without_one_says_why() {
    let src = include_str!("ops.rs");
    let variants = src.matches("    /// JSON: `{\"op\": ").count();
    assert!(variants > 300, "only {variants} documented ops");
    for (name, why) in super::NOT_AN_OP {
        assert!(!why.is_empty(), "{name} has no reason");
        assert!(!src.contains(&format!("\"op\": \"{name}\"")), "{name} is both an op and not one");
    }
}

#[test]
fn a_json_type_word_without_a_path_checks_the_response_value() {
    let result = run(json!([
        { "op": "mount", "html": [EDITOR] },
        { "op": "wait_frame" },
        { "op": "get_selection_state" },
        { "op": "assert_response", "type": "object" },
        { "op": "assert_response", "type": "selection_state" },
        { "op": "assert_response", "type": "array" },
    ]));
    let failed = failures(&result);
    assert_eq!(failed.len(), 1, "only the wrong JSON type fails: {failed:#?}");
    assert_eq!(failed[0].0, 5);
    assert!(failed[0].1.contains("wrong JSON type"), "{}", failed[0].1);
}

#[test]
fn a_float_argument_takes_a_number_or_a_float_word() {
    assert_eq!(super::float_arg(&json!(1.5), "scale", "zoom"), Ok(1.5));
    assert_eq!(super::float_arg(&json!("-inf"), "scale", "zoom"), Ok(f64::NEG_INFINITY));
    assert_eq!(super::float_arg(&json!("Inf"), "scale", "zoom"), Ok(f64::INFINITY));
    assert!(super::float_arg(&json!("NaN"), "scale", "zoom").is_ok_and(f64::is_nan));
    let err = super::float_arg(&json!("wide"), "scale", "zoom").expect_err("not a float");
    assert!(err.contains("zoom") && err.contains("'scale'"), "{err}");
}

#[test]
fn a_float_answer_writes_nan_and_infinity_as_words() {
    use super::ToApiJson;
    assert_eq!(f32::NAN.to_api_json(), json!("NaN"));
    assert_eq!(f64::NEG_INFINITY.to_api_json(), json!("-inf"));
    assert_eq!(2.5f32.to_api_json(), json!(2.5));
    let rect = azul_core::geom::LogicalRect::new(
        azul_core::geom::LogicalPosition::new(f32::INFINITY, 1.0),
        azul_core::geom::LogicalSize::new(2.0, f32::NAN),
    );
    assert_eq!(
        rect.to_api_json(),
        json!({ "x": "inf", "y": 1.0, "width": 2.0, "height": "NaN" })
    );
}
