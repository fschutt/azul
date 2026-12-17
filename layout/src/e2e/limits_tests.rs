//! The harness caps: a value past one is refused with a message that names the
//! op, the field, the value and the cap; a value at the cap passes the check.

use serde_json::{json, Value};

use super::{
    limits::{self, *},
    run_e2e_test, E2eTest,
};

#[test]
fn a_frame_at_the_cap_passes_and_one_past_it_is_refused() {
    assert!(check_window_size("resize", "width x height", 8192.0, 8192.0, 96).is_ok());
    assert!(check_window_size("resize", "width x height", 16_384.0, 4096.0, 96).is_ok());

    let wide = check_window_size("resize", "width x height", 16_385.0, 1.0, 96).unwrap_err();
    assert!(wide.contains("resize") && wide.contains("16385"), "{wide}");
    assert!(wide.contains(&MAX_FRAME_SIDE_PX.to_string()), "names the cap: {wide}");

    let many = check_window_size("resize", "width x height", 8193.0, 8192.0, 96).unwrap_err();
    assert!(many.contains(&MAX_FRAME_PIXELS.to_string()), "names the cap: {many}");

    let huge = check_window_size("resize", "width x height", 1e30, 1e30, 96).unwrap_err();
    assert!(huge.contains("over the cap"), "{huge}");
}

#[test]
fn the_dpi_scales_the_frame_it_is_checked_at() {
    // 4096 logical px at 2x is the 8192 px cap exactly; one more is past it.
    assert!(check_window_size("dpi_changed", "w x h", 4096.0, 4096.0, 192).is_ok());
    assert!(check_window_size("dpi_changed", "w x h", 4097.0, 4096.0, 192).is_err());
    // 800 x 600 is fine at the DPI cap and refused just past it.
    assert!(check_window_size("dpi_changed", "w x h", 800.0, 600.0, MAX_DPI).is_ok());
    let past = check_window_size("dpi_changed", "w x h", 800.0, 600.0, MAX_DPI + 1).unwrap_err();
    assert!(past.contains(&MAX_DPI.to_string()), "names the cap: {past}");
}

#[test]
fn a_size_that_is_not_finite_is_refused() {
    assert!(check_frame_px("resize", "w x h", f64::NAN, 10.0, 1.0).is_err());
    assert!(check_frame_px("resize", "w x h", 10.0, f64::INFINITY, 1.0).is_err());
    // A negative size paints nothing, so it costs nothing.
    assert!(check_frame_px("resize", "w x h", -5.0, 10.0, 1.0).is_ok());
}

#[test]
fn a_preview_is_checked_at_its_physical_size() {
    assert!(check_preview("get_component_preview", None, None, None).is_ok());
    assert!(check_preview("get_component_preview", None, None, Some(2.0)).is_ok());
    // 4096 logical px a side (the preview's own limit) at 5x is past 16384 px a side.
    assert!(check_preview("get_component_preview", None, None, Some(5.0)).is_err());
    assert!(check_preview("get_component_preview", Some(100.0), Some(100.0), Some(1e30)).is_err());
    assert!(check_preview("get_component_preview", Some(1e30), Some(1e30), Some(1.0)).is_ok());
}

#[test]
fn an_image_at_the_cap_passes_and_one_past_it_is_refused() {
    assert!(check_image_size("set_node_image", "width x height", 4096, 4096).is_ok());
    assert!(check_image_size("set_node_image", "width x height", 16_384, 1).is_ok());
    assert!(check_image_size("set_node_image", "width x height", 0, 0).is_ok());

    let tall = check_image_size("set_node_image", "width x height", 1, 100_000).unwrap_err();
    assert!(tall.contains("set_node_image") && tall.contains("100000"), "{tall}");
    assert!(tall.contains(&MAX_IMAGE_SIDE_PX.to_string()), "names the cap: {tall}");

    let many = check_image_size("set_node_image", "width x height", 4097, 4096).unwrap_err();
    assert!(many.contains(&MAX_IMAGE_PIXELS.to_string()), "names the cap: {many}");

    // A side past u32::MAX is refused, never wrapped into a small image.
    assert!(check_image_size("x", "w x h", u64::from(u32::MAX) + 2, 1).is_err());
}

#[test]
fn the_synthesized_image_refuses_a_size_past_the_cap_before_allocating() {
    let err = match super::full::synthesize_solid_image("add_image_to_cache", 1, 1_000_000_000, "red")
    {
        Ok(_) => panic!("a 1 x 1e9 image must be refused"),
        Err(e) => e,
    };
    assert!(err.contains("add_image_to_cache"), "{err}");
    assert!(err.contains(&MAX_IMAGE_SIDE_PX.to_string()), "{err}");
    assert!(super::full::synthesize_solid_image("add_image_to_cache", 2, 2, "red").is_ok());
}

#[test]
fn a_step_with_too_much_text_or_too_many_values_is_refused() {
    let at_cap = json!({ "text": "a".repeat(MAX_STEP_STRING_BYTES - "text".len()) });
    assert!(check_step("text_input", &at_cap).is_ok());

    let one_big = json!({ "text": "a".repeat(MAX_STEP_STRING_BYTES + 1) });
    let err = check_step("text_input", &one_big).unwrap_err();
    assert!(err.contains("text_input") && err.contains("'text'"), "{err}");
    assert!(err.contains(&MAX_STEP_STRING_BYTES.to_string()), "names the cap: {err}");

    // 2000 characters 1000 times is 2 MB of text in one step.
    let lines: Vec<Value> = (0..1000).map(|_| Value::String("x".repeat(2000))).collect();
    let err = check_step("mount", &json!({ "html": lines })).unwrap_err();
    assert!(err.contains("'html'"), "{err}");

    let values: Vec<Value> = (0..=MAX_STEP_JSON_VALUES).map(|i| json!(i)).collect();
    let err = check_step("simulate_open", &json!({ "files": values })).unwrap_err();
    assert!(err.contains(&MAX_STEP_JSON_VALUES.to_string()), "names the cap: {err}");
}

#[test]
fn waits_past_their_caps_are_refused() {
    assert!(check_step("wait", &json!({ "ms": MAX_ENGINE_TIME_STEP_MS })).is_ok());
    assert!(check_step("wait", &json!({ "ms": MAX_ENGINE_TIME_STEP_MS + 1 })).is_err());
    assert!(check_step("wait", &json!({ "ms": 1e30 })).is_err());
    assert!(check_step("wait", &json!({ "ms": MAX_REAL_WAIT_MS, "real": true })).is_ok());
    let real = check_step("wait", &json!({ "ms": MAX_REAL_WAIT_MS + 1, "real": true })).unwrap_err();
    assert!(real.contains(&MAX_REAL_WAIT_MS.to_string()), "names the cap: {real}");
    assert!(check_step("wait_settled", &json!({ "timeout_ms": MAX_WAIT_SETTLED_MS })).is_ok());
    assert!(check_step("wait_settled", &json!({ "timeout_ms": u64::MAX })).is_err());

    assert!(check_engine_time("tick_ms", "ms", MAX_ENGINE_TIME_STEP_MS).is_ok());
    assert!(check_engine_time("tick_ms", "ms", MAX_ENGINE_TIME_STEP_MS + 1).is_err());
    assert!(check_tick_steps("tick_animations", MAX_TICK_STEPS).is_ok());
    assert!(check_tick_steps("tick_animations", u32::MAX).is_err());
    assert!(check_real_wait("wait", MAX_REAL_WAIT_MS + 1).is_err());
}

#[test]
fn artifacts_past_their_caps_are_refused() {
    assert!(check_artifact("assert_screenshot", "the screenshot", MAX_ARTIFACT_BYTES).is_ok());
    let err = check_artifact("assert_screenshot", "the screenshot", MAX_ARTIFACT_BYTES + 1)
        .unwrap_err();
    assert!(err.contains(&MAX_ARTIFACT_BYTES.to_string()), "names the cap: {err}");

    let used = MAX_TEST_ARTIFACT_BYTES - 10;
    assert_eq!(add_test_artifact_bytes("take_screenshot", used, 10), Ok(MAX_TEST_ARTIFACT_BYTES));
    let err = add_test_artifact_bytes("take_screenshot", used, 11).unwrap_err();
    assert!(err.contains(&MAX_TEST_ARTIFACT_BYTES.to_string()), "names the cap: {err}");

    assert!(check_frame_snapshot("snapshot_frame", "a", MAX_FRAME_SNAPSHOTS - 1, 0, 10).is_ok());
    let err = check_frame_snapshot("snapshot_frame", "a", MAX_FRAME_SNAPSHOTS, 0, 10).unwrap_err();
    assert!(err.contains(&MAX_FRAME_SNAPSHOTS.to_string()), "names the cap: {err}");
}

#[test]
fn a_test_config_past_its_caps_is_refused() {
    assert!(check_test_config(Some((800, 600, 96)), 0).is_ok());
    assert!(check_test_config(None, MAX_STEP_DELAY_MS).is_ok());
    assert!(check_test_config(Some((100_000, 100_000, 96)), 0).is_err());
    assert!(check_test_config(Some((800, 600, 96)), u64::MAX).is_err());
}

fn scenario(setup: Value, steps: Value) -> E2eTest {
    serde_json::from_value(json!({
        "name": "limits",
        "config": { "continue_on_failure": true },
        "setup": setup,
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest")
}

fn small_window() -> Value {
    json!({ "window_width": 200, "window_height": 100, "dpi": 96 })
}

/// A resize past the frame cap is refused by the op: a failure that names the
/// cap, or with `may_refuse` a pass whose answer is the refusal.
#[test]
fn a_resize_or_dpi_past_the_cap_is_refused() {
    let test = scenario(
        small_window(),
        json!([
            { "op": "mount", "html": ["<div id=\"a\">x</div>"] },
            { "op": "resize", "width": 100_000.0, "height": 100_000.0, "may_refuse": true },
            { "op": "resize", "width": 100_000.0, "height": 100_000.0 },
            { "op": "dpi_changed", "dpi": 96 * 1000, "may_refuse": true },
        ]),
    );
    let result = run_e2e_test(&test);
    let step = |i: usize| {
        result
            .steps
            .iter()
            .find(|s| s.step_index == i)
            .unwrap_or_else(|| panic!("step {i} ran: {result:?}"))
    };

    assert_eq!(step(1).status, "pass", "may_refuse turns the refusal into a pass");
    let refused = step(1).response.as_ref().and_then(|r| r.get("refused")).and_then(Value::as_str);
    assert!(
        refused.is_some_and(|m| m.contains("resize") && m.contains(&MAX_FRAME_SIDE_PX.to_string())),
        "the answer is the refusal: {:?}",
        step(1).response
    );

    assert_eq!(step(2).status, "fail", "without may_refuse it is a failure");
    let error = step(2).error.as_deref().unwrap_or_default();
    assert!(error.contains(&MAX_FRAME_SIDE_PX.to_string()), "names the cap: {error}");

    assert_eq!(step(3).status, "pass", "a DPI past the cap is refused too");
}

/// A resize at the cap is not refused by the size check.
#[test]
fn a_resize_at_the_cap_is_not_refused() {
    assert!(limits::check_window_size("resize", "width x height", 8192.0, 8192.0, 96).is_ok());
    let test = scenario(small_window(), json!([{ "op": "resize", "width": 1024.0, "height": 768.0 }]));
    let result = run_e2e_test(&test);
    assert_eq!(result.status, "pass", "{result:?}");
}

/// A setup window past the cap fails the test before any step runs.
#[test]
fn a_setup_past_the_cap_fails_the_test_before_it_runs() {
    let test = scenario(
        json!({ "window_width": 100_000, "window_height": 100_000, "dpi": 96 }),
        json!([{ "op": "mount", "html": ["<div>x</div>"] }]),
    );
    let result = run_e2e_test(&test);
    assert_eq!(result.status, "fail");
    assert_eq!(result.steps.len(), 1, "no step ran: {result:?}");
    assert_eq!(result.steps[0].op, "setup");
    let error = result.steps[0].error.as_deref().unwrap_or_default();
    assert!(error.contains("window_width") && error.contains(&MAX_FRAME_SIDE_PX.to_string()), "{error}");
}

/// A step with too much text is refused before its op runs.
#[test]
fn a_step_with_too_much_text_is_refused_in_a_run() {
    let test = scenario(
        small_window(),
        json!([
            { "op": "mount", "html": ["<div>x</div>"] },
            { "op": "print", "text": "a".repeat(MAX_STEP_STRING_BYTES + 1), "may_refuse": true },
            { "op": "wait", "ms": u64::MAX },
        ]),
    );
    let result = run_e2e_test(&test);
    let by_index = |i: usize| result.steps.iter().find(|s| s.step_index == i).expect("ran");
    assert_eq!(by_index(1).status, "pass", "{result:?}");
    assert_eq!(by_index(2).status, "fail", "{result:?}");
    let error = by_index(2).error.as_deref().unwrap_or_default();
    assert!(error.contains(&MAX_ENGINE_TIME_STEP_MS.to_string()), "names the cap: {error}");
}

#[test]
fn a_repeated_step_is_unrolled_and_a_repeat_past_the_cap_does_not_load() {
    let test: E2eTest = serde_json::from_value(json!({
        "name": "repeat",
        "steps": [
            {"op": "mouse_move", "x": 1, "y": 2, "repeat": 3, "frame_each": true},
            {"op": "wait_frame"}
        ]
    }))
    .unwrap();
    let ops: Vec<&str> = test.steps.iter().map(|s| s.op.as_str()).collect();
    assert_eq!(
        ops,
        ["mouse_move", "wait_frame", "mouse_move", "wait_frame", "mouse_move", "wait_frame", "wait_frame"]
    );
    assert!(test.steps.iter().all(|s| s.repeat.is_none() && !s.frame_each));

    let too_many = serde_json::from_value::<E2eTest>(json!({
        "name": "too many",
        "steps": [{"op": "wait_frame", "repeat": MAX_STEP_REPEAT + 1}]
    }))
    .unwrap_err()
    .to_string();
    assert!(too_many.contains(&MAX_STEP_REPEAT.to_string()), "{too_many}");

    let zero = serde_json::from_value::<E2eTest>(json!({
        "name": "zero",
        "steps": [{"op": "wait_frame", "repeat": 0}]
    }));
    assert!(zero.is_err(), "a step repeated 0 times would silently vanish");
}

#[test]
fn an_app_state_at_the_cap_passes_and_one_past_it_is_refused() {
    assert!(check_app_state_size("set_app_state", "state", 0).is_ok());
    assert!(check_app_state_size("set_app_state", "state", MAX_APP_STATE_BYTES).is_ok());

    let past = check_app_state_size("set_app_state", "state", MAX_APP_STATE_BYTES + 1).unwrap_err();
    assert!(past.contains("set_app_state") && past.contains("'state'"), "names the op and the field: {past}");
    assert!(past.contains(&(MAX_APP_STATE_BYTES + 1).to_string()), "names the size: {past}");
    assert!(past.contains(&MAX_APP_STATE_BYTES.to_string()), "names the cap: {past}");
}

#[test]
fn the_timeout_of_a_step_that_waits_for_its_node_is_held_to_its_cap() {
    let step = |timeout: Value| json!({ "selector": "#a", "timeout_ms": timeout });
    assert!(check_step("click", &step(json!(MAX_TARGET_WAIT_MS))).is_ok());
    assert!(check_step("click", &step(json!(0))).is_ok());
    assert!(check_step("click", &json!({ "selector": "#a" })).is_ok());
    assert!(check_step("click", &step(Value::Null)).is_ok());

    let past = check_step("focus_node", &step(json!(MAX_TARGET_WAIT_MS + 1))).unwrap_err();
    assert!(past.contains("focus_node") && past.contains("timeout_ms"), "{past}");
    assert!(past.contains(&MAX_TARGET_WAIT_MS.to_string()), "names the cap: {past}");
    assert!(check_step("click", &step(json!(u64::MAX))).is_err());

    for bad in [json!("soon"), json!(-5), json!(1.5), json!(true)] {
        let refused = check_step("click", &step(bad.clone())).unwrap_err();
        assert!(refused.contains("not a whole number of milliseconds"), "{bad}: {refused}");
    }

    // an op outside the wait table takes its own fields as they are
    assert!(check_step("mount", &json!({ "timeout_ms": u64::MAX })).is_ok());
}
