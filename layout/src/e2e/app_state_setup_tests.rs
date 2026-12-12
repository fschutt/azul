//! `setup.app_state` through the real runner: the state a scenario names replaces the app's state before step 0, and a
//! state that cannot be restored fails the scenario at its setup, with the reason, before any step or picture.
//!
//! A child of `runner`: the tests run the real dispatcher on a headless window, with an app state of their own (a
//! counter with the JSON hooks an app registers on its root `RefAny`). The hooks here are written by hand; the way an
//! app makes them with few lines is `azul_appkit::app_state`, tested where it lives.

use azul_core::{json::Json, refany::RefAny, resources::AppConfig};
use azul_css::AzString;

use super::run_e2e_test_with_app;
use crate::{
    e2e::{limits::MAX_APP_STATE_BYTES, E2eTest, E2eTestResult},
    json::ResultRefAnyString,
};

/// The format version the hooks below read and write.
const VERSION: i64 = 2;

/// An app's state: plain data (`n`, `name`) and a part that is only runtime (`rebuilt`: the hook made it, the JSON does
/// not hold it).
struct Counter {
    n: i64,
    name: String,
    rebuilt: bool,
}

extern "C" fn serialize_counter(mut state: RefAny) -> Json {
    let (n, name) = match state.downcast_ref::<Counter>() {
        Some(c) => (c.n, c.name.clone()),
        None => return Json::null(),
    };
    Json::from_serde_value(serde_json::json!({ "version": VERSION, "n": n, "name": name }))
}

/// Strict: a version other than its own and a field it does not know are refused with the reason.
extern "C" fn deserialize_counter(json: Json) -> ResultRefAnyString {
    let refuse = |why: String| ResultRefAnyString::Err(AzString::from(why));
    let value = json.to_serde_value();
    let Some(fields) = value.as_object() else {
        return refuse("the state is not an object".to_string());
    };
    if let Some(unknown) = fields.keys().find(|k| !["version", "n", "name"].contains(&k.as_str())) {
        return refuse(format!("unknown field `{unknown}`"));
    }
    match fields.get("version").and_then(serde_json::Value::as_i64) {
        Some(VERSION) => {}
        Some(other) => {
            return refuse(format!("this build reads state version {VERSION}, the scene has version {other}"));
        }
        None => return refuse("the state has no version".to_string()),
    }
    let (Some(n), Some(name)) = (
        fields.get("n").and_then(serde_json::Value::as_i64),
        fields.get("name").and_then(serde_json::Value::as_str),
    ) else {
        return refuse("the state needs `n` and `name`".to_string());
    };
    ResultRefAnyString::Ok(RefAny::new(Counter { n, name: name.to_string(), rebuilt: true }))
}

/// The root `RefAny` of an app that registered its hooks: the state starts at `n` = 1, not rebuilt.
fn counter_state() -> RefAny {
    let mut state = RefAny::new(Counter { n: 1, name: "start".to_string(), rebuilt: false });
    state.set_serialize_fn(serialize_counter as usize);
    state.set_deserialize_fn(deserialize_counter as usize);
    state
}

fn scenario(setup_state: serde_json::Value, steps: serde_json::Value) -> E2eTest {
    serde_json::from_value(serde_json::json!({
        "name": "setup_app_state",
        "setup": { "window_width": 200, "window_height": 100, "dpi": 96, "app_state": setup_state },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest")
}

fn run_in(state: &RefAny, test: &E2eTest) -> E2eTestResult {
    run_e2e_test_with_app(test, state.clone(), &AppConfig::create())
}

/// What the state holds after a run: `(n, name, rebuilt)`.
fn counter_of(state: &RefAny) -> (i64, String, bool) {
    let mut state = state.clone();
    let c = state.downcast_ref::<Counter>().expect("the state is still a Counter");
    (c.n, c.name.clone(), c.rebuilt)
}

/// The one failed step of a scenario that failed at its setup, and what it did not run.
fn assert_failed_at_setup(result: &E2eTestResult, steps_in_scenario: usize) -> String {
    assert_eq!(result.status, "fail", "{result:#?}");
    assert_eq!(result.step_count, steps_in_scenario, "{result:#?}");
    assert_eq!(result.steps.len(), 1, "no step may run after a failed setup: {result:#?}");
    let setup = &result.steps[0];
    assert_eq!(setup.op, "setup", "{result:#?}");
    assert_eq!(setup.status, "fail", "{result:#?}");
    assert!(setup.screenshot.is_none(), "no picture of the old state: {result:#?}");
    assert!(result.final_screenshot.is_none(), "{result:#?}");
    setup.error.clone().expect("the failed setup says why")
}

/// A scenario that names a state needs it: a root `RefAny` without a deserialize hook must not pass a screenshot-only
/// scenario with the picture of the old state.
#[test]
fn a_state_without_a_deserialize_hook_fails_the_setup_before_the_steps() {
    let test = scenario(serde_json::json!({ "n": 7 }), serde_json::json!([{ "op": "take_screenshot" }]));
    let result = run_e2e_test_with_app(&test, RefAny::new(()), &AppConfig::create());
    let error = assert_failed_at_setup(&result, 1);
    assert!(error.contains("setup.app_state"), "names the setup: {error}");
    assert!(error.contains("no deserialize fn"), "names the cause: {error}");
    assert!(error.contains("set_deserialize_fn"), "says what registers the hook: {error}");
}

/// With the hooks the state is restored before step 0: the first step already reads it, and the hook's own work (the
/// part it rebuilds) is done.
#[test]
fn a_state_with_hooks_is_restored_before_step_zero() {
    let state = counter_state();
    let test = scenario(
        serde_json::json!({ "version": 2, "n": 7, "name": "from-setup" }),
        serde_json::json!([
            { "op": "assert_app_state", "path": "n", "expected": 7 },
            { "op": "assert_app_state", "path": "name", "expected": "from-setup" },
            { "op": "take_screenshot" },
        ]),
    );
    let result = run_in(&state, &test);
    assert_eq!(result.status, "pass", "{result:#?}");
    assert_eq!(result.steps_passed, 3, "{result:#?}");
    assert_eq!(result.steps_failed, 0, "{result:#?}");
    assert_eq!(result.steps[2].op, "take_screenshot", "{result:#?}");
    assert_eq!(counter_of(&state), (7, "from-setup".to_string(), true));
    // The hooks are still the app's own after the restore: a second state can follow.
    assert!(state.can_serialize() && state.can_deserialize());
}

/// The hooks survive every restore, so a scenario can set a state again in a step, and again.
#[test]
fn the_hooks_stay_registered_across_restores() {
    let state = counter_state();
    let test = scenario(
        serde_json::json!({ "version": 2, "n": 2, "name": "a" }),
        serde_json::json!([
            { "op": "assert_app_state", "path": "n", "expected": 2 },
            { "op": "set_app_state", "state": { "version": 2, "n": 3, "name": "b" } },
            { "op": "assert_app_state", "path": "n", "expected": 3 },
            { "op": "set_app_state", "state": { "version": 2, "n": 4, "name": "c" } },
            { "op": "assert_app_state", "path": "name", "expected": "c" },
        ]),
    );
    let result = run_in(&state, &test);
    assert_eq!(result.status, "pass", "{result:#?}");
    assert_eq!(result.steps_passed, 5, "{result:#?}");
    assert_eq!(counter_of(&state), (4, "c".to_string(), true));
}

/// A state of another version fails the setup with the hook's own words, and the app's state stays as it was.
#[test]
fn a_state_of_another_version_fails_the_setup_with_the_hooks_reason() {
    let state = counter_state();
    let test = scenario(
        serde_json::json!({ "version": 9, "n": 7, "name": "later" }),
        serde_json::json!([{ "op": "assert_app_state", "path": "n", "expected": 7 }, { "op": "take_screenshot" }]),
    );
    let result = run_in(&state, &test);
    let error = assert_failed_at_setup(&result, 2);
    assert!(error.contains("setup.app_state"), "names the setup: {error}");
    assert!(error.contains("state version 2"), "says what this build reads: {error}");
    assert!(error.contains("version 9"), "says what the scene has: {error}");
    assert_eq!(counter_of(&state), (1, "start".to_string(), false), "the state is as it was");
}

/// A field the hook does not know is a failure with its name, not a silent drop.
#[test]
fn an_unknown_field_fails_the_setup_with_its_name() {
    let state = counter_state();
    let test = scenario(
        serde_json::json!({ "version": 2, "n": 7, "name": "x", "colour": "blue" }),
        serde_json::json!([{ "op": "take_screenshot" }]),
    );
    let result = run_in(&state, &test);
    let error = assert_failed_at_setup(&result, 1);
    assert!(error.contains("unknown field `colour`"), "names the field: {error}");
    assert_eq!(counter_of(&state), (1, "start".to_string(), false));
}

/// A state past the cap is refused by name, with the cap, and nothing is parsed or built from it.
#[test]
fn a_state_past_the_cap_fails_the_setup_with_the_cap() {
    let state = counter_state();
    let big = "x".repeat(MAX_APP_STATE_BYTES + 1);
    let test = scenario(
        serde_json::json!({ "version": 2, "n": 7, "name": big }),
        serde_json::json!([{ "op": "take_screenshot" }]),
    );
    let result = run_in(&state, &test);
    let error = assert_failed_at_setup(&result, 1);
    assert!(error.contains("setup.app_state"), "names the setup: {error}");
    assert!(error.contains(&MAX_APP_STATE_BYTES.to_string()), "names the cap: {error}");
    assert_eq!(counter_of(&state), (1, "start".to_string(), false), "nothing was built from it");
}

/// A scenario without a state in its setup leaves the app's state alone.
#[test]
fn a_setup_without_a_state_leaves_the_app_state_alone() {
    let state = counter_state();
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": "setup_without_state",
        "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
        "steps": [{ "op": "assert_app_state", "path": "n", "expected": 1 }],
    }))
    .expect("the scenario literal is a valid E2eTest");
    let result = run_in(&state, &test);
    assert_eq!(result.status, "pass", "{result:#?}");
    assert_eq!(counter_of(&state), (1, "start".to_string(), false));
}
