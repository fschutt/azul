//! The scripted gamepad backend of a scenario: `gamepad_connect`, `gamepad_disconnect`,
//! `gamepad_button` and `gamepad_axis` report a controller the way the platform's backend does
//! (gilrs on desktop, `GCController` on iOS, `InputDevice` on Android).
//!
//! Each op parks one whole `GamepadState` snapshot in the app's gamepad queue
//! (`AppServices::gamepad`), the queue the real backends push into. The next event pass folds it
//! into the `GamepadManager` (`set_state`), which raises `DeviceConnected`, `DeviceDisconnected`
//! and `GamepadInput` and the D-pad's focus move, so everything after the queue is the engine's
//! own code.
//!
//! Nothing here checks what the engine is meant to cope with: a NaN or out-of-range stick, a
//! button bit no `GamepadButton` names, a press on a pad that never connected all reach the
//! manager as given. Only what cannot be written into a `GamepadState` at all is refused: an id
//! past `u32` and a button bit past 31.

use azul_core::gamepad::{GamepadAxis, GamepadButton, GamepadId, GamepadState};
use serde_json::{json, Value};

use super::{float_words::f32_json, DebugEvent};
use crate::window::LayoutWindow;

/// The name of every button, as the ops take it and the answers write it. The index in this
/// table is the button's bit in `GamepadState::buttons`.
pub(crate) const BUTTON_NAMES: [(&str, GamepadButton); 23] = [
    ("south", GamepadButton::South),
    ("east", GamepadButton::East),
    ("north", GamepadButton::North),
    ("west", GamepadButton::West),
    ("left_bumper", GamepadButton::LeftBumper),
    ("right_bumper", GamepadButton::RightBumper),
    ("left_trigger", GamepadButton::LeftTrigger),
    ("right_trigger", GamepadButton::RightTrigger),
    ("select", GamepadButton::Select),
    ("start", GamepadButton::Start),
    ("mode", GamepadButton::Mode),
    ("left_thumb", GamepadButton::LeftThumb),
    ("right_thumb", GamepadButton::RightThumb),
    ("dpad_up", GamepadButton::DPadUp),
    ("dpad_down", GamepadButton::DPadDown),
    ("dpad_left", GamepadButton::DPadLeft),
    ("dpad_right", GamepadButton::DPadRight),
    ("misc1", GamepadButton::Misc1),
    ("paddle1", GamepadButton::Paddle1),
    ("paddle2", GamepadButton::Paddle2),
    ("paddle3", GamepadButton::Paddle3),
    ("paddle4", GamepadButton::Paddle4),
    ("touchpad", GamepadButton::Touchpad),
];

/// The name of every axis, as `gamepad_axis` takes it and the answers write it.
pub(crate) const AXIS_NAMES: [(&str, GamepadAxis); 6] = [
    ("left_stick_x", GamepadAxis::LeftStickX),
    ("left_stick_y", GamepadAxis::LeftStickY),
    ("right_stick_x", GamepadAxis::RightStickX),
    ("right_stick_y", GamepadAxis::RightStickY),
    ("left_z", GamepadAxis::LeftZ),
    ("right_z", GamepadAxis::RightZ),
];

/// Runs one of the four gamepad ops against the window's app queue and answers the snapshot it
/// parked (`{"reported": {...}}`). Any other op is an error: the dispatcher only sends these.
pub(crate) fn run(event: &DebugEvent, lw: &LayoutWindow) -> Result<Value, String> {
    let state = match event {
        DebugEvent::GamepadConnect { id, battery } => {
            let mut state = GamepadState::empty(pad_id("gamepad_connect", *id)?);
            state.connected = true;
            if let Some(battery) = battery {
                state.battery = *battery;
            }
            state
        }
        // What gilrs reports on an unplug: an empty snapshot, not the last one with the flag
        // lowered, so a button held at the unplug does not stay held in the slot.
        DebugEvent::GamepadDisconnect { id } => {
            GamepadState::empty(pad_id("gamepad_disconnect", *id)?)
        }
        DebugEvent::GamepadButton { id, button, pressed } => {
            let id = pad_id("gamepad_button", *id)?;
            let bit = button_bit(button)?;
            let mut state = last_reported(lw, id);
            if *pressed {
                state.buttons |= bit;
            } else {
                state.buttons &= !bit;
            }
            state
        }
        DebugEvent::GamepadAxis { id, axis, value } => {
            let id = pad_id("gamepad_axis", *id)?;
            let axis = axis_named(axis)?;
            let mut state = last_reported(lw, id);
            set_axis(&mut state, axis, *value);
            state
        }
        _ => return Err("gamepad ops: not a gamepad op".to_string()),
    };
    lw.app_services.gamepad.push(state);
    Ok(json!({ "reported": state_json(&state) }))
}

/// The engine's id for a scenario's `id`. `GamepadId` is a `u32` (the backends normalise the
/// platform's device ids into it), so a larger one cannot be reported by any backend.
fn pad_id(op: &str, id: u64) -> Result<GamepadId, String> {
    u32::try_from(id).map(|id| GamepadId { id }).map_err(|_| {
        format!(
            "{op}: id {id} is past 4294967295 - the engine's GamepadId is a u32, so no backend \
             can report it"
        )
    })
}

/// The bit of `button`: a name from [`BUTTON_NAMES`] or a bit index 0..=31. Bits no button
/// names (23..=31) are allowed on purpose: a backend may set them and the engine must cope.
fn button_bit(button: &Value) -> Result<u32, String> {
    if let Some(index) = button.as_u64() {
        return u32::try_from(index)
            .ok()
            .and_then(|i| 1u32.checked_shl(i))
            .ok_or_else(|| {
                format!(
                    "gamepad_button: bit {index} is past 31 - GamepadState::buttons is a 32-bit \
                     set, so no backend can report it"
                )
            });
    }
    let name = button.as_str().unwrap_or_default();
    BUTTON_NAMES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, b)| b.bit())
        .ok_or_else(|| {
            format!(
                "gamepad_button: 'button' is {button}, not one of {} or a bit index 0..=31",
                BUTTON_NAMES.map(|(n, _)| n).join(", ")
            )
        })
}

fn axis_named(axis: &str) -> Result<GamepadAxis, String> {
    AXIS_NAMES
        .iter()
        .find(|(n, _)| *n == axis)
        .map(|(_, a)| *a)
        .ok_or_else(|| {
            format!(
                "gamepad_axis: 'axis' is \"{axis}\", not one of {}",
                AXIS_NAMES.map(|(n, _)| n).join(", ")
            )
        })
}

const fn set_axis(state: &mut GamepadState, axis: GamepadAxis, value: f32) {
    match axis {
        GamepadAxis::LeftStickX => state.left_stick_x = value,
        GamepadAxis::LeftStickY => state.left_stick_y = value,
        GamepadAxis::RightStickX => state.right_stick_x = value,
        GamepadAxis::RightStickY => state.right_stick_y = value,
        GamepadAxis::LeftZ => state.left_z = value,
        GamepadAxis::RightZ => state.right_z = value,
    }
}

/// The last snapshot the backend reported for `id`, which a button or axis op changes one
/// thing of, as a backend's next poll does. The newest one still waiting in the queue wins
/// (several ops before the next pass build on each other), then the manager's slot, then an
/// empty, disconnected pad: an event for a pad that never connected is reported as such.
fn last_reported(lw: &LayoutWindow, id: GamepadId) -> GamepadState {
    let queue = &lw.app_services.gamepad;
    // The queue has no peek: take everything and put it back in the same order.
    let parked = queue.drain();
    let newest = parked.iter().rev().find(|s| s.id == id).copied();
    for state in parked {
        queue.push(state);
    }
    newest
        .or_else(|| lw.gamepad_manager.state(id))
        .unwrap_or_else(|| GamepadState::empty(id))
}

/// A snapshot as the answers write it: every field, the held buttons by name (a bit no button
/// names as `bitN`), and a non-finite float as its word.
pub(crate) fn state_json(s: &GamepadState) -> Value {
    let pressed: Vec<String> = (0..32u32)
        .filter(|bit| s.buttons & (1u32 << bit) != 0)
        .map(|bit| {
            BUTTON_NAMES
                .get(bit as usize)
                .map_or_else(|| format!("bit{bit}"), |(n, _)| (*n).to_string())
        })
        .collect();
    json!({
        "id": s.id.id,
        "connected": s.connected,
        "buttons": s.buttons,
        "pressed": pressed,
        "left_stick_x": f32_json(s.left_stick_x),
        "left_stick_y": f32_json(s.left_stick_y),
        "right_stick_x": f32_json(s.right_stick_x),
        "right_stick_y": f32_json(s.right_stick_y),
        "left_z": f32_json(s.left_z),
        "right_z": f32_json(s.right_z),
        "battery": f32_json(s.battery),
        "touchpad_active": s.touchpad_active,
        "touchpad_x": f32_json(s.touchpad_x),
        "touchpad_y": f32_json(s.touchpad_y),
        "touchpad2_active": s.touchpad2_active,
        "touchpad2_x": f32_json(s.touchpad2_x),
        "touchpad2_y": f32_json(s.touchpad2_y),
        "gyro_x": f32_json(s.gyro_x),
        "gyro_y": f32_json(s.gyro_y),
        "gyro_z": f32_json(s.gyro_z),
        "accel_x": f32_json(s.accel_x),
        "accel_y": f32_json(s.accel_y),
        "accel_z": f32_json(s.accel_z),
    })
}
