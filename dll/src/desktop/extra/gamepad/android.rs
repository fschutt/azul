//! Android gamepad backend (`InputDevice` / `InputManager` via JNI).
//!
//! Push-based: Java owns `InputManager.InputDeviceListener` and source filtering (`SOURCE_GAMEPAD` /
//! `SOURCE_JOYSTICK`) and invokes the JNI callbacks below, so `poll()` is a no-op.
//!
//! Because `GamepadManager::set_state` replaces slots outright, [`PADS`] accumulates partial button,
//! axis, sensor, and touchpad updates per device ID and publishes complete [`GamepadState`] snapshots.
//!
//! - API 31 `InputDevice.getSensorManager()` provides controller-scoped IMU readings (`m/s^2`, `rad/s`).
//! - Touchpad coordinates arrive only during pointer capture (`View.requestPointerCapture`,
//!   `SOURCE_TOUCHPAD`), normalized by `AzulGamepad.onCapturedPointer`.

use azul_core::gamepad::{GamepadButton, GamepadId, GamepadState};
use super::{apply_axial_deadzone, apply_radial_deadzone};

/// Enqueues `state` into the app's `GamepadStates` via `process_app::services()` (JNI callbacks carry no context pointer).
fn push_gamepad_state(state: GamepadState) {
    if let Some(services) = crate::desktop::process_app::services() {
        services.gamepad.push(state);
    }
}

/// A no-op on the Rust side: the listener is a Java object, and registering
/// it is the Java half's job at activity start. Kept so the dispatcher's
/// `start()` has the same shape on every platform.
pub fn start() {}

/// Maps an Android `KEYCODE_BUTTON_*` constant to a [`GamepadButton`].
///
/// Uses positional mapping (`KEYCODE_BUTTON_A` -> `South`, `KEYCODE_BUTTON_B` -> `East`) so
/// Nintendo-layout pads match physical face button positions.
fn keycode_to_button(keycode: i32) -> Option<GamepadButton> {
    Some(match keycode {
        96 => GamepadButton::South,         // KEYCODE_BUTTON_A
        97 => GamepadButton::East,          // KEYCODE_BUTTON_B
        99 => GamepadButton::North,         // KEYCODE_BUTTON_X
        100 => GamepadButton::West,         // KEYCODE_BUTTON_Y
        102 => GamepadButton::LeftBumper,   // KEYCODE_BUTTON_L1
        103 => GamepadButton::RightBumper,  // KEYCODE_BUTTON_R1
        104 => GamepadButton::LeftTrigger,  // KEYCODE_BUTTON_L2
        105 => GamepadButton::RightTrigger, // KEYCODE_BUTTON_R2
        106 => GamepadButton::LeftThumb,    // KEYCODE_BUTTON_THUMBL
        107 => GamepadButton::RightThumb,   // KEYCODE_BUTTON_THUMBR
        108 => GamepadButton::Start,        // KEYCODE_BUTTON_START
        109 => GamepadButton::Select,       // KEYCODE_BUTTON_SELECT
        110 => GamepadButton::Mode,         // KEYCODE_BUTTON_MODE
        19 => GamepadButton::DPadUp,        // KEYCODE_DPAD_UP
        20 => GamepadButton::DPadDown,      // KEYCODE_DPAD_DOWN
        21 => GamepadButton::DPadLeft,      // KEYCODE_DPAD_LEFT
        22 => GamepadButton::DPadRight,     // KEYCODE_DPAD_RIGHT
        _ => return None,
    })
}

/// Per-pad accumulated state keyed by Android device ID (shared `PadAccumulator` is unit-tested in `mod.rs`).
static PADS: std::sync::Mutex<Option<super::PadAccumulator>> = std::sync::Mutex::new(None);

/// Updates one pad's accumulated state and returns the full snapshot, or `None` if the mutex is poisoned.
fn with_pad(device_id: i32, f: impl FnOnce(&mut GamepadState)) -> Option<GamepadState> {
    let mut guard = PADS.lock().ok()?;
    Some(
        guard
            .get_or_insert_with(Default::default)
            .update(device_id as u32, f),
    )
}

/// `Sensor.TYPE_ACCELEROMETER`. The wire code IS Android's own constant,
/// passed straight through from `Sensor.getType()`, so there is no second
/// numbering to drift out of sync with the Java side.
const ANDROID_SENSOR_ACCELEROMETER: i32 = 1;
/// `Sensor.TYPE_GYROSCOPE`.
const ANDROID_SENSOR_GYROSCOPE: i32 = 4;

/// A gamepad button went down or up.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gamepad_AzulGamepad_nativeOnButton(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    device_id: i32,
    keycode: i32,
    is_down: i32,
) {
    let Some(button) = keycode_to_button(keycode) else {
        return;
    };
    let Some(state) = with_pad(device_id, |p| {
        p.connected = true;
        if is_down != 0 {
            p.buttons |= button.bit();
        } else {
            p.buttons &= !button.bit();
        }
    }) else {
        return;
    };
    push_gamepad_state(state);
}

/// Touchpad contact update under pointer capture: two fingers normalized to `0..=1` (y-up); `active == 0` marks lift-off.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gamepad_AzulGamepad_nativeOnTouchpad(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    device_id: i32,
    active: i32,
    x: f32,
    y: f32,
    active2: i32,
    x2: f32,
    y2: f32,
) {
    let Some(state) = with_pad(device_id, |p| {
        p.connected = true;
        p.touchpad_active = active != 0;
        if active != 0 {
            p.touchpad_x = x.clamp(0.0, 1.0);
            p.touchpad_y = y.clamp(0.0, 1.0);
        }
        p.touchpad2_active = active2 != 0;
        if active2 != 0 {
            p.touchpad2_x = x2.clamp(0.0, 1.0);
            p.touchpad2_y = y2.clamp(0.0, 1.0);
        }
    }) else {
        return;
    };
    push_gamepad_state(state);
}

/// Handles gamepad axis motion (`AXIS_X`/`AXIS_Y` left stick, `AXIS_Z`/`AXIS_RZ` right stick per Android convention).
///
/// Folds `AXIS_HAT_X`/`AXIS_HAT_Y` (`-1`, `0`, `+1`) into the same D-pad bits as key events.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gamepad_AzulGamepad_nativeOnAxes(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    device_id: i32,
    x: f32,
    y: f32,
    z: f32,
    rz: f32,
    ltrigger: f32,
    rtrigger: f32,
    hat_x: f32,
    hat_y: f32,
) {
    let (lx, ly) = apply_radial_deadzone(x, y);
    let (rx, ry) = apply_radial_deadzone(z, rz);

    let hat_bits = {
        let mut b = 0u32;
        if hat_y < -0.5 {
            b |= GamepadButton::DPadUp.bit();
        }
        if hat_y > 0.5 {
            b |= GamepadButton::DPadDown.bit();
        }
        if hat_x < -0.5 {
            b |= GamepadButton::DPadLeft.bit();
        }
        if hat_x > 0.5 {
            b |= GamepadButton::DPadRight.bit();
        }
        b
    };
    // Merged with the key-event buttons rather than replacing them: a pad can
    // report its d-pad either way, and clobbering would make whichever
    // arrived second win.
    let dpad_mask = GamepadButton::DPadUp.bit()
        | GamepadButton::DPadDown.bit()
        | GamepadButton::DPadLeft.bit()
        | GamepadButton::DPadRight.bit();
    let Some(state) = with_pad(device_id, |p| {
        p.connected = true;
        p.buttons = (p.buttons & !dpad_mask) | hat_bits;
        p.left_stick_x = lx;
        p.left_stick_y = ly;
        p.right_stick_x = rx;
        p.right_stick_y = ry;
        p.left_z = apply_axial_deadzone(ltrigger);
        p.right_z = apply_axial_deadzone(rtrigger);
    }) else {
        return;
    };
    push_gamepad_state(state);
}

/// Handles a controller-scoped accelerometer or gyroscope reading (`InputDevice.getSensorManager()`).
///
/// `kind` is Android's `Sensor.getType()` in `m/s^2` / `rad/s`; unrecognized sensor types are ignored.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gamepad_AzulGamepad_nativeOnMotionSensor(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    device_id: i32,
    kind: i32,
    x: f32,
    y: f32,
    z: f32,
) {
    let Some(state) = with_pad(device_id, |p| match kind {
        ANDROID_SENSOR_ACCELEROMETER => {
            p.accel_x = x;
            p.accel_y = y;
            p.accel_z = z;
        }
        ANDROID_SENSOR_GYROSCOPE => {
            p.gyro_x = x;
            p.gyro_y = y;
            p.gyro_z = z;
        }
        _ => {}
    }) else {
        return;
    };
    push_gamepad_state(state);
}

/// A gamepad was attached or detached.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gamepad_AzulGamepad_nativeOnDeviceChanged(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    device_id: i32,
    connected: i32,
) {
    if connected == 0 {
        // Clear accumulated state so a reconnected pad on the same ID starts fresh.
        if let Ok(mut guard) = PADS.lock() {
            if let Some(acc) = guard.as_mut() {
                acc.forget(device_id as u32);
            }
        }
    }
    push_gamepad_state(GamepadState {
        id: GamepadId {
            id: device_id as u32,
        },
        connected: connected != 0,
        battery: -1.0,
        ..Default::default()
    });
}
