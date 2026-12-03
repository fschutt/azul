//! The scripted gamepad backend, driven through the real op dispatch on a headless window: the
//! `gamepad_*` ops park snapshots in the app's queue, the runner's event pass folds them into the
//! `GamepadManager`, and both the manager and the callback-API readers (`get_gamepad_state`,
//! `get_primary_gamepad`) see the pad come, press a button and go.

use azul_core::gamepad::{GamepadButton, GamepadId};
use serde_json::{json, Value};

use super::{run_e2e_test_keeping_runner, E2eTest, E2eTestResult, Runner};

fn run(steps: Value) -> (E2eTestResult, Runner) {
    let test: E2eTest = serde_json::from_value(json!({
        "name": "gamepad_ops",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    run_e2e_test_keeping_runner(&test, None)
}

fn assert_passes(result: &E2eTestResult) {
    let failed: Vec<(usize, String, String)> = result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| (s.step_index, s.op.clone(), s.error.clone().unwrap_or_default()))
        .collect();
    assert!(failed.is_empty(), "failing steps: {failed:#?}");
}

fn path_equals(path: &str, value: Value) -> Value {
    json!({ "op": "assert_response", "path": path, "equals": value })
}

/// Three focusable boxes in a row, for the D-pad's focus moves.
fn row() -> Value {
    json!({
        "op": "mount",
        "html": ["<div id=\"row\"><div id=\"a\" tabindex=\"0\">a</div><div id=\"b\" tabindex=\"0\">b</div><div id=\"c\" tabindex=\"0\">c</div></div>"],
        "css": ["body { margin: 0; } #row { display: flex; } #a, #b, #c { width: 60px; height: 40px; }"],
    })
}

#[test]
fn a_pad_connects_presses_a_button_is_read_back_and_unplugs() {
    let (result, runner) = run(json!([
        row(),
        { "op": "wait_frame" },
        { "op": "get_primary_gamepad" },
        json!({ "op": "assert_response", "path": "result", "type": "null" }),
        // the op answers the snapshot it reported
        { "op": "gamepad_connect", "id": 3 },
        path_equals("reported.connected", json!(true)),
        { "op": "wait_frame" },
        { "op": "get_gamepad_state", "id": 3 },
        path_equals("result.connected", json!(true)),
        path_equals("result.buttons", json!(0)),
        { "op": "gamepad_button", "id": 3, "button": "south" },
        { "op": "wait_frame" },
        { "op": "get_gamepad_state", "id": 3 },
        path_equals("result.buttons", json!(1)),
        path_equals("result.pressed[0]", json!("south")),
        { "op": "gamepad_axis", "id": 3, "axis": "left_stick_x", "value": -0.5 },
        { "op": "wait_frame" },
        { "op": "get_primary_gamepad" },
        path_equals("result.id", json!(3)),
        path_equals("result.left_stick_x", json!(-0.5)),
        // the axis op kept the button the pad still holds
        path_equals("result.buttons", json!(1)),
        { "op": "gamepad_disconnect", "id": 3 },
        { "op": "wait_frame" },
        // the slot stays, so the disconnect is observable; nothing is held any more
        { "op": "get_gamepad_state", "id": 3 },
        path_equals("result.connected", json!(false)),
        path_equals("result.buttons", json!(0)),
        { "op": "get_primary_gamepad" },
        json!({ "op": "assert_response", "path": "result", "type": "null" }),
    ]));
    assert_passes(&result);

    let manager = &runner.layout_window.gamepad_manager;
    assert_eq!(manager.gamepads().len(), 1, "one pad, one slot");
    let pad = manager.state(GamepadId { id: 3 }).expect("the slot of pad 3 is kept");
    assert!(!pad.connected);
    assert!(!pad.is_pressed(GamepadButton::South));
    assert!(manager.primary().is_none());
    assert!(
        runner.layout_window.app_services.gamepad.is_empty(),
        "every parked snapshot was folded in"
    );
}

#[test]
fn a_dpad_press_moves_focus_once_and_a_held_button_does_not_repeat() {
    let (result, runner) = run(json!([
        row(),
        { "op": "wait_frame" },
        { "op": "focus_node", "selector": "#a" },
        { "op": "wait_frame" },
        { "op": "gamepad_connect", "id": 0 },
        { "op": "wait_frame" },
        { "op": "gamepad_button", "id": 0, "button": "dpad_right" },
        { "op": "wait_frame" },
        { "op": "get_focused_node" },
        { "op": "assert_response", "path": "result.selector", "contains": "#b" },
        // still held while the stick moves: a new snapshot, but no new press
        { "op": "gamepad_axis", "id": 0, "axis": "left_stick_y", "value": 0.25 },
        { "op": "wait_frame" },
        { "op": "get_focused_node" },
        { "op": "assert_response", "path": "result.selector", "contains": "#b" },
        // released and pressed again: one more step to the right
        { "op": "gamepad_button", "id": 0, "button": "dpad_right", "pressed": false },
        { "op": "wait_frame" },
        { "op": "gamepad_button", "id": 0, "button": 16 },
        { "op": "wait_frame" },
        { "op": "get_focused_node" },
        { "op": "assert_response", "path": "result.selector", "contains": "#c" },
    ]));
    assert_passes(&result);
    let pad = runner
        .layout_window
        .gamepad_manager
        .state(GamepadId { id: 0 })
        .expect("pad 0 was seen");
    assert!(pad.is_pressed(GamepadButton::DPadRight));
}

/// What no `GamepadState` can hold is refused by name; everything else reaches the engine as
/// given, a NaN stick and a bit no button names included.
#[test]
fn only_what_a_gamepad_state_cannot_hold_is_refused() {
    let (result, runner) = run(json!([
        row(),
        { "op": "wait_frame" },
        { "op": "gamepad_connect", "id": 18446744073709551615u64 },
        { "op": "gamepad_button", "id": 1, "button": 32 },
        { "op": "gamepad_button", "id": 1, "button": "jump" },
        { "op": "gamepad_axis", "id": 1, "axis": "throttle", "value": 0.5 },
        // these reach the manager
        { "op": "gamepad_connect", "id": 4294967295u64 },
        { "op": "gamepad_axis", "id": 4294967295u64, "axis": "right_z", "value": "NaN" },
        { "op": "gamepad_button", "id": 4294967295u64, "button": 31 },
        { "op": "wait_frame" },
        { "op": "get_gamepad_state", "id": 4294967295u64 },
        path_equals("result.right_z", json!("NaN")),
        path_equals("result.pressed[0]", json!("bit31")),
    ]));
    let refused: Vec<&str> = result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| s.op.as_str())
        .collect();
    assert_eq!(
        refused,
        ["gamepad_connect", "gamepad_button", "gamepad_button", "gamepad_axis"],
        "{:#?}",
        result.steps
    );
    let pad = runner
        .layout_window
        .gamepad_manager
        .state(GamepadId { id: u32::MAX })
        .expect("pad u32::MAX was seen");
    assert!(pad.connected && pad.right_z.is_nan() && pad.buttons == 1 << 31);
}
