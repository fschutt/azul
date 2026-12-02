//! iOS/tvOS gamepad backend using Apple's Game Controller framework (`GCController`; macOS uses gilrs).
//!
//! Uses raw `objc::msg_send!` for scalar properties, and `objc2::msg_send!` for `GCMotion`
//! 24-byte vector struct returns (`GCAcceleration`/`GCRotationRate`) so arm64 (HFA in registers)
//! and x86_64 simulator (`objc_msgSend_stret`) both select the right ABI.
//!
//! Note: DualSense controllers report `sensorsRequireManualActivation` and return zeroed IMU
//! readings until `sensorsActive` is enabled.

use core::ptr;

use azul_core::gamepad::{GamepadButton, GamepadId, GamepadState};
use azul_layout::managers::gamepad::GamepadStates;
use objc::{msg_send, runtime::Object, sel, sel_impl};

use super::{apply_axial_deadzone, apply_radial_deadzone};

/// Three-double C struct matching `GCAcceleration` and `GCRotationRate`.
#[repr(C)]
#[derive(Copy, Clone, Default)]
struct GcVector3 {
    x: f64,
    y: f64,
    z: f64,
}

// SAFETY: the layout matches GCMotion.h's `typedef struct { double x, y, z; }`
// exactly, which is what the encoding has to describe for objc2 to choose
// between `objc_msgSend` and `objc_msgSend_stret`.
unsafe impl objc2::encode::Encode for GcVector3 {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
        "?",
        &[
            objc2::encode::Encoding::Double,
            objc2::encode::Encoding::Double,
            objc2::encode::Encoding::Double,
        ],
    );
}

/// Standard gravity: `GCAcceleration` is in G, `GamepadState::accel_*` is m/s^2.
const G_TO_MS2: f32 = 9.806_65;

/// `GCTouchStateUp` - no finger on the surface.
const GC_TOUCH_STATE_UP: i64 = 0;

/// Starts wireless controller discovery so controllers currently pairing (not yet in `controllers()`) are detected.
pub fn start() {
    let Some(cls) = game_controller_class() else {
        return;
    };
    unsafe {
        let _: () = msg_send![cls, startWirelessControllerDiscoveryWithCompletionHandler: core::ptr::null::<core::ffi::c_void>()];
    }
}

/// Loads `GameController.framework` via `dlopen` (it is not link-time linked) and returns `GCController` if present.
fn game_controller_class() -> Option<&'static objc::runtime::Class> {
    game_controller()?;
    objc::runtime::Class::get("GCController")
}

/// Read a `GCControllerButtonInput.isPressed`.
unsafe fn pressed(button: *mut Object) -> bool {
    if button.is_null() {
        return false;
    }
    msg_send![button, isPressed]
}

/// Read a `GCControllerButtonInput.value` (analog triggers).
unsafe fn analog(button: *mut Object) -> f32 {
    if button.is_null() {
        return 0.0;
    }
    let v: f32 = msg_send![button, value];
    v
}

/// Read a `GCControllerAxisInput.value` off a thumbstick.
unsafe fn axis(stick: *mut Object, sel_name: objc::runtime::Sel) -> f32 {
    if stick.is_null() {
        return 0.0;
    }
    let ax: *mut Object =
        objc::__send_message(&*stick, sel_name, ()).unwrap_or(core::ptr::null_mut());
    if ax.is_null() {
        return 0.0;
    }
    let v: f32 = msg_send![ax, value];
    v
}

/// Snapshot every connected controller into the app's `states` queue.
pub fn poll(states: &GamepadStates) {
    let Some(cls) = game_controller_class() else {
        return;
    };
    unsafe {
        let controllers: *mut Object = msg_send![cls, controllers];
        if controllers.is_null() {
            return;
        }
        let count: usize = msg_send![controllers, count];
        for i in 0..count {
            let controller: *mut Object = msg_send![controllers, objectAtIndex: i];
            if controller.is_null() {
                continue;
            }
            // `extendedGamepad` is nil for a controller that only implements
            // the older micro profile (a Siri Remote), which is not a gamepad
            // in any useful sense — skipping is correct, not a gap.
            let pad: *mut Object = msg_send![controller, extendedGamepad];
            if pad.is_null() {
                continue;
            }

            let mut buttons = 0u32;
            let mut set = |b: GamepadButton, on: bool| {
                if on {
                    buttons |= b.bit();
                }
            };

            // Map face buttons positionally (`buttonA` = bottom = South) rather than by label.
            set(GamepadButton::South, pressed(msg_send![pad, buttonA]));
            set(GamepadButton::East, pressed(msg_send![pad, buttonB]));
            set(GamepadButton::North, pressed(msg_send![pad, buttonX]));
            set(GamepadButton::West, pressed(msg_send![pad, buttonY]));
            set(
                GamepadButton::LeftBumper,
                pressed(msg_send![pad, leftShoulder]),
            );
            set(
                GamepadButton::RightBumper,
                pressed(msg_send![pad, rightShoulder]),
            );
            set(
                GamepadButton::LeftTrigger,
                pressed(msg_send![pad, leftTrigger]),
            );
            set(
                GamepadButton::RightTrigger,
                pressed(msg_send![pad, rightTrigger]),
            );

            // Probe optional iOS 13+ selectors via `respondsToSelector:` rather than OS version checks (tvOS versions differ).
            let responds =
                |s: objc::runtime::Sel| -> bool { msg_send![pad, respondsToSelector: s] };
            if responds(sel!(buttonMenu)) {
                set(GamepadButton::Start, pressed(msg_send![pad, buttonMenu]));
            }
            if responds(sel!(buttonOptions)) {
                set(
                    GamepadButton::Select,
                    pressed(msg_send![pad, buttonOptions]),
                );
            }
            if responds(sel!(buttonHome)) {
                set(GamepadButton::Mode, pressed(msg_send![pad, buttonHome]));
            }
            if responds(sel!(leftThumbstickButton)) {
                set(
                    GamepadButton::LeftThumb,
                    pressed(msg_send![pad, leftThumbstickButton]),
                );
            }
            if responds(sel!(rightThumbstickButton)) {
                set(
                    GamepadButton::RightThumb,
                    pressed(msg_send![pad, rightThumbstickButton]),
                );
            }

            let dpad: *mut Object = msg_send![pad, dpad];
            if !dpad.is_null() {
                set(GamepadButton::DPadUp, pressed(msg_send![dpad, up]));
                set(GamepadButton::DPadDown, pressed(msg_send![dpad, down]));
                set(GamepadButton::DPadLeft, pressed(msg_send![dpad, left]));
                set(GamepadButton::DPadRight, pressed(msg_send![dpad, right]));
            }

            let lstick: *mut Object = msg_send![pad, leftThumbstick];
            let rstick: *mut Object = msg_send![pad, rightThumbstick];
            let (lx, ly) =
                apply_radial_deadzone(axis(lstick, sel!(xAxis)), axis(lstick, sel!(yAxis)));
            let (rx, ry) =
                apply_radial_deadzone(axis(rstick, sel!(xAxis)), axis(rstick, sel!(yAxis)));

            // `playerIndex` can remain -1 for single controllers; derive a stable ID from the object address.
            let id = (controller as usize as u64 >> 4) as u32;

            // Battery via `GCDeviceBattery` (macOS 11 / iOS 14+); return -1.0 when `batteryState` is `unknown` (-1) for wired pads.
            const BATTERY_STATE_UNKNOWN: i64 = -1;
            let battery = if msg_send![controller, respondsToSelector: sel!(battery)] {
                let battery_obj: *mut Object = msg_send![controller, battery];
                if battery_obj.is_null() {
                    -1.0
                } else {
                    let state: i64 = msg_send![battery_obj, batteryState];
                    if state == BATTERY_STATE_UNKNOWN {
                        -1.0
                    } else {
                        let level: f32 = msg_send![battery_obj, batteryLevel];
                        level.clamp(0.0, 1.0)
                    }
                }
            } else {
                -1.0
            };

            // Pad IMU (`motion` is nil on controllers without sensors such as Xbox pads).
            let mut gyro = GcVector3::default();
            let mut accel = GcVector3::default();
            let motion: *mut Object = msg_send![controller, motion];
            if !motion.is_null() {
                let motion_responds =
                    |s: objc::runtime::Sel| -> bool { msg_send![motion, respondsToSelector: s] };

                // DualSense keeps IMU sensors powered down until `sensorsActive` is enabled.
                if motion_responds(sel!(sensorsRequireManualActivation)) {
                    let manual: bool = msg_send![motion, sensorsRequireManualActivation];
                    let active: bool = msg_send![motion, sensorsActive];
                    if manual && !active {
                        let _: () = msg_send![motion, setSensorsActive: true];
                    }
                }

                // `hasRotationRate` is iOS 14+; an older SDK has no such
                // property and simply always has the rate, so an absent
                // selector reads as "yes" rather than as "no".
                let has_rate = !motion_responds(sel!(hasRotationRate)) || {
                    let v: bool = msg_send![motion, hasRotationRate];
                    v
                };
                if has_rate {
                    // `rotationRate` is already in rad/s per `GCMotion.h`.
                    gyro = objc2::msg_send![motion as *mut objc2::runtime::AnyObject, rotationRate];
                }

                if motion_responds(sel!(acceleration)) {
                    accel =
                        objc2::msg_send![motion as *mut objc2::runtime::AnyObject, acceleration];
                } else if motion_responds(sel!(hasGravityAndUserAcceleration)) {
                    // Pre-iOS-14 fallback. `acceleration` is exactly gravity
                    // plus user acceleration, so summing the two older
                    // properties reconstructs it rather than approximating it.
                    let has: bool = msg_send![motion, hasGravityAndUserAcceleration];
                    if has {
                        let g: GcVector3 =
                            objc2::msg_send![motion as *mut objc2::runtime::AnyObject, gravity];
                        let u: GcVector3 = objc2::msg_send![
                            motion as *mut objc2::runtime::AnyObject,
                            userAcceleration
                        ];
                        accel = GcVector3 {
                            x: g.x + u.x,
                            y: g.y + u.y,
                            z: g.z + u.z,
                        };
                    }
                }
            }

            // Touch surface (`touchpadPrimary` exists only on DualShock/DualSense profiles).
            let mut touchpad_x = 0.0f32;
            let mut touchpad_y = 0.0f32;
            let mut touchpad_active = false;
            // Secondary touch finger (`touchpadSecondary` on PlayStation profiles).
            let mut touchpad2_x = 0.0f32;
            let mut touchpad2_y = 0.0f32;
            let mut touchpad2_active = false;
            if responds(sel!(touchpadSecondary)) {
                let tp: *mut Object = msg_send![pad, touchpadSecondary];
                if !tp.is_null() {
                    let tx = axis(tp, sel!(xAxis));
                    let ty = axis(tp, sel!(yAxis));
                    touchpad2_x = (tx + 1.0) * 0.5;
                    touchpad2_y = (ty + 1.0) * 0.5;
                    let has_state: bool = msg_send![tp, respondsToSelector: sel!(touchState)];
                    touchpad2_active = if has_state {
                        let st: i64 = msg_send![tp, touchState];
                        st != GC_TOUCH_STATE_UP
                    } else {
                        tx != 0.0 || ty != 0.0
                    };
                }
            }
            if responds(sel!(touchpadPrimary)) {
                let tp: *mut Object = msg_send![pad, touchpadPrimary];
                if !tp.is_null() {
                    // The axes are [-1, 1] like a thumbstick;
                    // `GamepadState::touchpad_*` is [0, 1] across the surface.
                    let tx = axis(tp, sel!(xAxis));
                    let ty = axis(tp, sel!(yAxis));
                    touchpad_x = (tx + 1.0) * 0.5;
                    touchpad_y = (ty + 1.0) * 0.5;

                    // `touchState` lives on `GCControllerTouchpad`, though `touchpadPrimary` is typed as
                    // `GCControllerDirectionPad`; fall back to non-zero coordinates (cannot distinguish center touch).
                    let has_state: bool = msg_send![tp, respondsToSelector: sel!(touchState)];
                    touchpad_active = if has_state {
                        let st: i64 = msg_send![tp, touchState];
                        st != GC_TOUCH_STATE_UP
                    } else {
                        tx != 0.0 || ty != 0.0
                    };
                }
            }

            states.push(GamepadState {
                id: GamepadId { id },
                connected: true,
                buttons,
                left_stick_x: lx,
                left_stick_y: ly,
                right_stick_x: rx,
                right_stick_y: ry,
                left_z: apply_axial_deadzone(analog(msg_send![pad, leftTrigger])),
                right_z: apply_axial_deadzone(analog(msg_send![pad, rightTrigger])),
                battery,
                touchpad_x,
                touchpad_y,
                touchpad_active,
                touchpad2_x,
                touchpad2_y,
                touchpad2_active,
                gyro_x: gyro.x as f32,
                gyro_y: gyro.y as f32,
                gyro_z: gyro.z as f32,
                accel_x: accel.x as f32 * G_TO_MS2,
                accel_y: accel.y as f32 * G_TO_MS2,
                accel_z: accel.z as f32 * G_TO_MS2,
            });
        }
    }
}

// CoreHaptics rumble (`GCController.haptics`, iOS 14+).
//
// Engines are cached per `(pad, locality)` because `startAndReturnError:` is expensive, and the
// active player is stopped before starting a new pattern so overlapping buzzes do not sum.
// CoreHaptics is loaded via `dlopen` (absent on older tvOS/simulators) and its `NSString * const`
// identifiers are resolved via `dlsym`.

use super::{rumble_plan, RumbleLocality, RumblePlan};

/// One engine per (pad, locality), plus the player last started on it.
struct PadEngine {
    pad: u32,
    locality: RumbleLocality,
    engine: *mut Object,
    /// The last player, kept so the next rumble can stop it. Retained by us
    /// (`createPlayerWithPattern:` returns an autoreleased object that is
    /// `retain`ed here) and released when replaced.
    player: *mut Object,
}

// The raw pointers are Objective-C objects owned by this cache and only ever
// touched from the main thread the shell pumps on; the mutex exists so the
// cache is a plain static rather than a `static mut`.
unsafe impl Send for PadEngine {}

static ENGINES: std::sync::Mutex<Vec<PadEngine>> = std::sync::Mutex::new(Vec::new());

/// CoreHaptics.framework, dlopen'd once. `None` where it does not exist.
fn core_haptics() -> Option<&'static libloading::Library> {
    static LIB: std::sync::OnceLock<Option<libloading::Library>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| unsafe {
        libloading::Library::new("/System/Library/Frameworks/CoreHaptics.framework/CoreHaptics")
            .ok()
    })
    .as_ref()
}

/// GameController.framework, `dlopen`ed once: it is not linked, so this is what makes its classes
/// ([`game_controller_class`]) and its `GCHapticsLocality*` data symbols reachable at all.
fn game_controller() -> Option<&'static libloading::Library> {
    static LIB: std::sync::OnceLock<Option<libloading::Library>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| unsafe {
        libloading::Library::new(
            "/System/Library/Frameworks/GameController.framework/GameController",
        )
        .ok()
    })
    .as_ref()
}

/// An exported `NSString * const`: `dlsym` gives the address of the variable,
/// the variable holds the object.
unsafe fn string_constant(lib: &libloading::Library, symbol: &[u8]) -> Option<*mut Object> {
    // `Symbol<T>` derefs to the symbol address; for `NSString * const` that yields `*mut *mut Object`.
    let sym: libloading::Symbol<'_, *mut *mut Object> = lib.get(symbol).ok()?;
    let slot: *mut *mut Object = *sym;
    if slot.is_null() {
        return None;
    }
    let value: *mut Object = *slot;
    (!value.is_null()).then_some(value)
}

unsafe fn locality_constant(locality: RumbleLocality) -> Option<*mut Object> {
    let lib = game_controller()?;
    let symbol: &[u8] = match locality {
        RumbleLocality::LeftHandle => b"GCHapticsLocalityLeftHandle\0",
        RumbleLocality::RightHandle => b"GCHapticsLocalityRightHandle\0",
        RumbleLocality::Default => b"GCHapticsLocalityDefault\0",
    };
    string_constant(lib, symbol)
}

/// The `GCController` whose address-derived id (see `poll`) is `pad`.
unsafe fn controller_for_pad(pad: u32) -> Option<*mut Object> {
    let cls = game_controller_class()?;
    let controllers: *mut Object = msg_send![cls, controllers];
    if controllers.is_null() {
        return None;
    }
    let count: usize = msg_send![controllers, count];
    (0..count)
        .map(|i| {
            let c: *mut Object = msg_send![controllers, objectAtIndex: i];
            c
        })
        .find(|c| !c.is_null() && (*c as usize as u64 >> 4) as u32 == pad)
}

/// Returns the started `CHHapticEngine` for `(pad, locality)`, creating and caching it on first use.
///
/// Returns `None` if `haptics` is nil or `locality` is unsupported (callers fall back to `Default`).
unsafe fn engine_for(pad: u32, locality: RumbleLocality) -> Option<*mut Object> {
    if let Ok(cache) = ENGINES.lock() {
        if let Some(e) = cache
            .iter()
            .find(|e| e.pad == pad && e.locality == locality)
        {
            return Some(e.engine);
        }
    }
    let controller = controller_for_pad(pad)?;
    let responds: bool = msg_send![controller, respondsToSelector: sel!(haptics)];
    if !responds {
        return None;
    }
    let haptics: *mut Object = msg_send![controller, haptics];
    if haptics.is_null() {
        return None;
    }
    let locality_obj = locality_constant(locality)?;
    if locality != RumbleLocality::Default {
        let supported: *mut Object = msg_send![haptics, supportedLocalities];
        if supported.is_null() {
            return None;
        }
        let has: bool = msg_send![supported, containsObject: locality_obj];
        if !has {
            return None;
        }
    }
    let engine: *mut Object = msg_send![haptics, createEngineWithLocality: locality_obj];
    if engine.is_null() {
        return None;
    }
    let _: () = msg_send![engine, retain];
    // Start now, once: "you need the engine to play that pattern", and a
    // start per request is the stutter the cache exists to avoid. Auto
    // shutdown lets the framework idle the engine and restart it on the next
    // player, so a backgrounded app does not hold a running engine.
    let _: () = msg_send![engine, setAutoShutdownEnabled: true];
    let mut error: *mut Object = ptr::null_mut();
    let started: bool = msg_send![engine, startAndReturnError: &mut error];
    if !started {
        crate::log_warn!(
            crate::desktop::shell2::common::debug_server::LogCategory::Input,
            "[iOS] CHHapticEngine start failed for pad {pad} ({locality:?})"
        );
        let _: () = msg_send![engine, release];
        return None;
    }
    if let Ok(mut cache) = ENGINES.lock() {
        cache.push(PadEngine {
            pad,
            locality,
            engine,
            player: ptr::null_mut(),
        });
    }
    Some(engine)
}

/// Stop and release whatever player the engine last started, then remember
/// the new one (retained). Passing null just stops.
unsafe fn swap_player(engine: *mut Object, new_player: *mut Object) {
    let Ok(mut cache) = ENGINES.lock() else {
        return;
    };
    let Some(entry) = cache.iter_mut().find(|e| e.engine == engine) else {
        return;
    };
    if !entry.player.is_null() {
        let mut error: *mut Object = ptr::null_mut();
        let _: bool = msg_send![entry.player, stopAtTime: 0.0f64 error: &mut error];
        let _: () = msg_send![entry.player, release];
    }
    entry.player = new_player;
}

/// Build the one-event pattern the plan describes and play it on `engine`.
unsafe fn play_on(engine: *mut Object, plan: RumblePlan) -> bool {
    let Some(lib) = core_haptics() else {
        return false;
    };
    let (Some(ty_continuous), Some(id_intensity), Some(id_sharpness)) = (
        string_constant(lib, b"CHHapticEventTypeHapticContinuous\0"),
        string_constant(lib, b"CHHapticEventParameterIDHapticIntensity\0"),
        string_constant(lib, b"CHHapticEventParameterIDHapticSharpness\0"),
    ) else {
        return false;
    };
    let (Some(param_cls), Some(event_cls), Some(pattern_cls), Some(array_cls)) = (
        objc::runtime::Class::get("CHHapticEventParameter"),
        objc::runtime::Class::get("CHHapticEvent"),
        objc::runtime::Class::get("CHHapticPattern"),
        objc::runtime::Class::get("NSArray"),
    ) else {
        return false;
    };

    let intensity: *mut Object = msg_send![param_cls, alloc];
    let intensity: *mut Object =
        msg_send![intensity, initWithParameterID: id_intensity value: plan.intensity];
    let sharpness: *mut Object = msg_send![param_cls, alloc];
    let sharpness: *mut Object =
        msg_send![sharpness, initWithParameterID: id_sharpness value: plan.sharpness];
    if intensity.is_null() || sharpness.is_null() {
        return false;
    }
    let params_raw: [*mut Object; 2] = [intensity, sharpness];
    let params: *mut Object =
        msg_send![array_cls, arrayWithObjects: params_raw.as_ptr() count: 2usize];

    let event: *mut Object = msg_send![event_cls, alloc];
    let event: *mut Object = msg_send![
        event,
        initWithEventType: ty_continuous
        parameters: params
        relativeTime: 0.0f64
        duration: plan.seconds
    ];
    if event.is_null() {
        return false;
    }
    let events_raw: [*mut Object; 1] = [event];
    let events: *mut Object =
        msg_send![array_cls, arrayWithObjects: events_raw.as_ptr() count: 1usize];
    let empty: *mut Object = msg_send![array_cls, array];

    let mut error: *mut Object = ptr::null_mut();
    let pattern: *mut Object = msg_send![pattern_cls, alloc];
    let pattern: *mut Object = msg_send![
        pattern,
        initWithEvents: events
        parameters: empty
        error: &mut error
    ];
    if pattern.is_null() {
        return false;
    }
    let player: *mut Object = msg_send![engine, createPlayerWithPattern: pattern error: &mut error];
    if player.is_null() {
        return false;
    }
    let _: () = msg_send![player, retain];
    swap_player(engine, player);
    // 0.0 is `CHHapticTimeImmediate`: the macro's value in CHHapticEngine.h,
    // spelled out because a macro has no symbol to dlsym.
    let started: bool = msg_send![player, startAtTime: 0.0f64 error: &mut error];
    started
}

/// Rumbles `pad` at `intensity` for `duration_ms` on the strong (left) or weak (right) actuator,
/// falling back to `GCHapticsLocalityDefault`.
pub fn rumble(pad: u32, intensity: f32, duration_ms: u32, strong: bool) -> bool {
    let Some(plan) = rumble_plan(intensity, duration_ms, strong) else {
        // Not playing is also "stop what was playing": intensity 0 is the
        // documented way to end a rumble early on every backend.
        stop_pad(pad);
        return false;
    };
    unsafe {
        let engine =
            engine_for(pad, plan.locality).or_else(|| engine_for(pad, RumbleLocality::Default));
        let Some(engine) = engine else {
            return false;
        };
        play_on(engine, plan)
    }
}

fn stop_pad(pad: u32) {
    let engines: Vec<*mut Object> = ENGINES
        .lock()
        .map(|c| {
            c.iter()
                .filter(|e| e.pad == pad)
                .map(|e| e.engine)
                .collect()
        })
        .unwrap_or_default();
    for engine in engines {
        unsafe { swap_player(engine, ptr::null_mut()) };
    }
}

/// Stops all active haptic players across all pads at process termination so motors do not keep running after exit.
pub fn stop_all_rumble() {
    let engines: Vec<*mut Object> = ENGINES
        .lock()
        .map(|c| c.iter().map(|e| e.engine).collect())
        .unwrap_or_default();
    for engine in engines {
        unsafe { swap_player(engine, ptr::null_mut()) };
    }
}
