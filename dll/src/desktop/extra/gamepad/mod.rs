//! Platform dispatcher for gamepad input, backing `azul_layout::managers::gamepad::GamepadManager`.
//!
//! - Desktop (Windows, Linux, macOS): `gilrs` snapshots pads per frame in [`poll`] into `GamepadStates`.
//! - iOS: `GCController` reads the current controller snapshot in [`poll`].
//! - Android: `InputDevice` / `InputManager` (JNI) pushes updates from input callbacks.
//!
//! [`ensure_started`] performs one-time native setup (no-op on desktop, where `gilrs` initializes
//! lazily on first poll). Shared deadzone helpers live here because `state_bitwise_eq` treats any
//! resting jitter difference as a state change and would otherwise emit `GamepadInput` continuously.

#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "ios")]
pub mod apple;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub mod desktop;
/// Platform-independent DualSense / DualShock 4 report decoding.
pub mod playstation;

/// Marks a `GamepadId` minted for a pad the raw HID stream sees but gilrs
/// does not pair with (no unique vendor/product twin): the low bits are the
/// HID instance's. Never collides with gilrs's small dense ids.
pub const HID_PAD_ID_FLAG: u32 = 0x4000_0000;

/// Last decoded PlayStation sample and source device per HID instance.
/// Retained across passes so `overlay_hid_motion` preserves the previous motion sample when a poll has no new report.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
static LAST_PS_SAMPLES: std::sync::Mutex<
    std::collections::BTreeMap<u64, (azul_core::hid::HidDevice, playstation::PadSample)>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Cached per-instance PlayStation calibration feature reports, read once on first sight
/// (`None` falls back to nominal resolutions) and evicted on disconnect.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
static PS_CALIBRATIONS: std::sync::Mutex<
    std::collections::BTreeMap<u64, Option<playstation::PadCalibration>>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The calibration of `device`, reading it on first sight. The DualShock 4
/// over Bluetooth is known to answer garbage or zeros to the first request,
/// so a rejected report is asked for once more before settling on nominal.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn calibration_of(
    cache: &mut std::collections::BTreeMap<u64, Option<playstation::PadCalibration>>,
    device: &azul_core::hid::HidDevice,
    pad: playstation::PlayStationPad,
    transport: playstation::Transport,
) -> Option<playstation::PadCalibration> {
    if let Some(known) = cache.get(&device.instance) {
        return *known;
    }
    let (id, len) = playstation::calibration_report(pad, transport);
    let mut found = None;
    for _attempt in 0..2 {
        let Some(bytes) = crate::desktop::extra::hid::feature_report(device, id, len) else {
            break;
        };
        if let Some(cal) = playstation::parse_calibration(pad, transport, &bytes) {
            found = Some(cal);
            break;
        }
    }
    cache.insert(device.instance, found);
    found
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn ingest_hid_reports(lw: &mut azul_layout::window::LayoutWindow) -> bool {
    use azul_core::gamepad::{GamepadId, GamepadState};
    use playstation::PlayStationPad;

    let mut last = LAST_PS_SAMPLES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut calibrations = PS_CALIBRATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Forget pads that are gone, so a re-plugged one is asked again.
    {
        let present = lw.hid_manager.devices();
        calibrations.retain(|instance, _| present.iter().any(|d| d.instance == *instance));
    }
    for report in lw.hid_manager.reports() {
        let Some(pad) = PlayStationPad::of(&report.device) else {
            continue;
        };
        let bytes = report.bytes.as_ref();
        let calibration = playstation::transport_of(pad, bytes)
            .and_then(|t| calibration_of(&mut calibrations, &report.device, pad, t));
        if let Some(sample) = playstation::parse_with(pad, bytes, calibration.as_ref()) {
            last.insert(report.device.instance, (report.device.clone(), sample));
        }
    }
    if last.is_empty() {
        return false;
    }
    let identities = desktop::pad_identities();
    let mut changed = false;
    for (instance, (device, sample)) in last.iter() {
        // Paired by serial (on Linux, evdev's uniq matches hidraw's uniq) or unique model;
        // `gilrs` poll overlays this motion onto its own state.
        let serial = device.serial.as_str();
        let paired_by_serial = !serial.is_empty() && identities.iter().any(|i| i.serial == serial);
        let twins = identities
            .iter()
            .filter(|i| i.vendor == device.vendor_id && i.product == device.product_id)
            .count();
        if paired_by_serial || twins == 1 {
            continue;
        }
        // No twin (e.g., Windows XInput ignores DualSense) or multiple identical devices:
        // publish as a standalone device with buttons, sticks, triggers, and motion from the report.
        let id = GamepadId {
            id: HID_PAD_ID_FLAG | (*instance as u32 & !HID_PAD_ID_FLAG),
        };
        let mut state = lw
            .gamepad_manager
            .state(id)
            .unwrap_or_else(|| GamepadState::empty(id));
        state.connected = true;
        state.buttons = sample.buttons;
        state.left_stick_x = sample.left_stick.0;
        state.left_stick_y = sample.left_stick.1;
        state.right_stick_x = sample.right_stick.0;
        state.right_stick_y = sample.right_stick.1;
        state.left_z = sample.left_trigger;
        state.right_z = sample.right_trigger;
        apply_sample_motion(&mut state, sample);
        // `set_state` compares bitwise, so an unchanged pad triggers no update.
        changed |= lw.gamepad_manager.set_state(state);
    }
    changed
}

/// Overlays the last decoded PlayStation motion and touch sample onto a matching `gilrs` pad `state`.
/// Matches by serial (where available, e.g., Linux) or unique vendor/product ID so one writer owns the slot.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn overlay_hid_motion(
    state: &mut azul_core::gamepad::GamepadState,
    vendor_id: u16,
    product_id: u16,
    serial: &str,
    twins_of_this_kind: usize,
) {
    let last = LAST_PS_SAMPLES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !serial.is_empty() {
        if let Some((_, sample)) = last.values().find(|(d, _)| d.serial.as_str() == serial) {
            apply_sample_motion(state, sample);
            return;
        }
    }
    if twins_of_this_kind != 1 {
        return;
    }
    let mut matching = last
        .values()
        .filter(|(d, _)| d.vendor_id == vendor_id && d.product_id == product_id);
    let (Some((_, sample)), None) = (matching.next(), matching.next()) else {
        // Ambiguous or missing HID match: leave motion fields untouched.
        return;
    };
    apply_sample_motion(state, sample);
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn apply_sample_motion(
    state: &mut azul_core::gamepad::GamepadState,
    sample: &playstation::PadSample,
) {
    state.gyro_x = sample.gyro[0];
    state.gyro_y = sample.gyro[1];
    state.gyro_z = sample.gyro[2];
    state.accel_x = sample.accel[0];
    state.accel_y = sample.accel[1];
    state.accel_z = sample.accel[2];
    match sample.touch {
        Some((x, y)) => {
            state.touchpad_active = true;
            state.touchpad_x = x;
            state.touchpad_y = y;
        }
        None => {
            state.touchpad_active = false;
        }
    }
    match sample.touch2 {
        Some((x, y)) => {
            state.touchpad2_active = true;
            state.touchpad2_x = x;
            state.touchpad2_y = y;
        }
        None => {
            state.touchpad2_active = false;
        }
    }
}

/// Stick deadzone radius (Xbox/DualShock resting jitter stays well below
/// 0.15; SDL and XInput use comparable defaults).
pub(crate) const STICK_DEADZONE: f32 = 0.15;
/// Trigger deadzone (triggers rest at exactly 0.0 on most drivers; small
/// guard for worn hardware).
pub(crate) const TRIGGER_DEADZONE: f32 = 0.05;

/// Radial deadzone with `[0, 1]` rescaling outside the radius to avoid an edge jump while reaching `1.0`.
///
/// Shared across backends so resting jitter (which fails `state_bitwise_eq`) does not emit spurious `GamepadInput` events.
pub(crate) fn apply_radial_deadzone(x: f32, y: f32) -> (f32, f32) {
    let mag = (x * x + y * y).sqrt();
    if mag <= STICK_DEADZONE {
        return (0.0, 0.0);
    }
    let scale = ((mag - STICK_DEADZONE) / (1.0 - STICK_DEADZONE)).min(1.0) / mag;
    (x * scale, y * scale)
}

/// Axial deadzone for triggers (1-D), with the same edge rescaling.
pub(crate) fn apply_axial_deadzone(v: f32) -> f32 {
    if v.abs() <= TRIGGER_DEADZONE {
        return 0.0;
    }
    let sign = v.signum();
    sign * ((v.abs() - TRIGGER_DEADZONE) / (1.0 - TRIGGER_DEADZONE)).min(1.0)
}

/// One-time native subscription, guarded so only the first frame does it.
/// No-op on desktop (gilrs initialises lazily inside [`poll`]).
pub fn ensure_started() {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    STARTED.get_or_init(start);
}

fn start() {
    #[cfg(target_os = "ios")]
    apple::start();
    #[cfg(target_os = "android")]
    android::start();
    // desktop: gilrs initializes lazily on the first `poll`.
}

/// Stops all active controller rumble motors on shutdown.
///
/// Necessary because rumble actuators can keep running after process exit on some OSes, and
/// dropping a `gilrs` effect handle (`HandleDropped`) only removes it from the map without stopping the motor.
pub fn stop_all_rumble() {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    desktop::stop_all_rumble();
    #[cfg(target_os = "ios")]
    apple::stop_all_rumble();
}

/// Pull the current state of every connected pad into the app's `states` queue.
/// Called once per layout pass (after [`ensure_started`]).
pub fn poll(states: &azul_layout::managers::gamepad::GamepadStates) {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    desktop::poll(states);
    #[cfg(target_os = "ios")]
    apple::poll(states);
    // Android is push-driven via JNI callbacks; no polling required.
    #[cfg(target_os = "android")]
    let _ = states;
}

/// Accumulated per-pad state for push-driven backends (currently Android).
///
/// `GamepadManager::set_state` replaces a pad's entire slot, whereas push-driven platforms deliver
/// partial events (single button, axes, or sensor sample). This merges each update into the last
/// complete snapshot before publishing. Lives here rather than in `android.rs` so host tests cover it.
#[derive(Debug, Default)]
pub(crate) struct PadAccumulator {
    pads: std::collections::BTreeMap<u32, azul_core::gamepad::GamepadState>,
}

impl PadAccumulator {
    /// Applies `f` to a pad's accumulated state and returns the updated snapshot.
    ///
    /// Newly seen pads start connected with `battery = -1.0` ("not reported") rather than `0.0`.
    pub(crate) fn update(
        &mut self,
        id: u32,
        f: impl FnOnce(&mut azul_core::gamepad::GamepadState),
    ) -> azul_core::gamepad::GamepadState {
        let slot = self
            .pads
            .entry(id)
            .or_insert_with(|| azul_core::gamepad::GamepadState {
                id: azul_core::gamepad::GamepadId { id },
                connected: true,
                battery: -1.0,
                ..Default::default()
            });
        f(slot);
        *slot
    }

    /// Clears stored state for a disconnected pad so reconnecting on the same ID starts fresh.
    pub(crate) fn forget(&mut self, id: u32) {
        self.pads.remove(&id);
    }
}

/// Target controller actuator for a rumble effect.
///
/// Maps `Strong`/`Weak` motor selection to Apple Game Controller handle locality (DualShock/DualSense
/// place the low-frequency motor in the left grip and the high-frequency one in the right);
/// `Default` is used when neither handle is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RumbleLocality {
    LeftHandle,
    RightHandle,
    Default,
}

/// One rumble, resolved from a request into what CoreHaptics is told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RumblePlan {
    pub locality: RumbleLocality,
    /// CoreHaptics `HapticIntensity`, 0..=1.
    pub intensity: f32,
    /// CoreHaptics `HapticSharpness`, 0..=1: a thud is dull, a buzz is sharp.
    pub sharpness: f32,
    /// Event duration in seconds - CoreHaptics counts in `NSTimeInterval`.
    pub seconds: f64,
}

/// Converts a rumble request into a [`RumblePlan`], or `None` if it should not play.
///
/// - Zero or non-positive intensity returns `None` (a zero-intensity continuous event would stop an active actuator).
/// - `strong` selects the motor (`0.0` sharpness for low-frequency thud, `1.0` for high-frequency buzz).
/// - `duration_ms` expects an already-resolved duration (e.g., `0` mapped to the 150 ms default).
#[must_use]
pub fn rumble_plan(intensity: f32, duration_ms: u32, strong: bool) -> Option<RumblePlan> {
    if intensity.is_nan() || intensity <= 0.0 {
        return None;
    }
    Some(RumblePlan {
        locality: if strong {
            RumbleLocality::LeftHandle
        } else {
            RumbleLocality::RightHandle
        },
        intensity: intensity.min(1.0),
        sharpness: if strong { 0.0 } else { 1.0 },
        seconds: f64::from(duration_ms) / 1000.0,
    })
}

#[cfg(test)]
mod rumble_plan_tests {
    use super::*;

    #[test]
    fn strong_is_the_left_grip_and_dull_weak_is_the_right_grip_and_sharp() {
        let strong = rumble_plan(0.8, 150, true).expect("plays");
        assert_eq!(strong.locality, RumbleLocality::LeftHandle);
        assert_eq!(strong.sharpness, 0.0);
        assert_eq!(strong.intensity, 0.8);
        assert_eq!(strong.seconds, 0.15);
        let weak = rumble_plan(0.8, 150, false).expect("plays");
        assert_eq!(weak.locality, RumbleLocality::RightHandle);
        assert_eq!(weak.sharpness, 1.0);
    }

    #[test]
    fn zero_or_negative_or_nan_intensity_does_not_play() {
        assert!(rumble_plan(0.0, 150, true).is_none());
        assert!(rumble_plan(-1.0, 150, true).is_none());
        assert!(rumble_plan(f32::NAN, 150, true).is_none());
    }

    #[test]
    fn intensity_is_capped_and_duration_is_seconds() {
        let plan = rumble_plan(7.0, 2500, false).expect("plays");
        assert_eq!(plan.intensity, 1.0);
        assert_eq!(plan.seconds, 2.5);
    }
}

#[cfg(test)]
mod pad_accumulator_tests {
    use azul_core::gamepad::GamepadButton;

    use super::*;

    /// Regression test: a button press must preserve existing stick positions.
    #[test]
    fn an_update_preserves_every_field_another_update_set() {
        let mut acc = PadAccumulator::default();

        acc.update(7, |p| {
            p.left_stick_x = 0.5;
            p.left_stick_y = -0.25;
            p.right_z = 1.0;
        });
        let after_button = acc.update(7, |p| p.buttons |= GamepadButton::South.bit());

        assert_eq!(
            after_button.left_stick_x, 0.5,
            "a button press zeroed a stick"
        );
        assert_eq!(after_button.left_stick_y, -0.25);
        assert_eq!(after_button.right_z, 1.0);
        assert_ne!(after_button.buttons & GamepadButton::South.bit(), 0);

        // ...and the other direction: a stick sample must not release buttons.
        let after_stick = acc.update(7, |p| p.left_stick_x = -1.0);
        assert_ne!(
            after_stick.buttons & GamepadButton::South.bit(),
            0,
            "a stick sample released a held button"
        );

        // A pad IMU sample must disturb neither.
        let after_imu = acc.update(7, |p| {
            p.gyro_x = 2.0;
            p.accel_z = 9.8;
        });
        assert_ne!(after_imu.buttons & GamepadButton::South.bit(), 0);
        assert_eq!(after_imu.left_stick_x, -1.0);
        assert_eq!(after_imu.gyro_x, 2.0);
        assert_eq!(after_imu.accel_z, 9.8);
    }

    #[test]
    fn a_first_sighting_reports_no_battery_rather_than_a_flat_one() {
        let mut acc = PadAccumulator::default();
        let s = acc.update(1, |_| {});
        assert_eq!(s.battery, -1.0, "an unknown battery must not read as flat");
        assert!(s.connected);
        assert_eq!(s.id.id, 1);
    }

    #[test]
    fn pads_do_not_share_state() {
        let mut acc = PadAccumulator::default();
        acc.update(1, |p| p.left_stick_x = 1.0);
        let other = acc.update(2, |_| {});
        assert_eq!(
            other.left_stick_x, 0.0,
            "one pad's stick leaked into another"
        );
    }

    /// A pad that reconnects on the same id must not come back mid-press.
    #[test]
    fn forgetting_a_pad_clears_everything_it_was_holding() {
        let mut acc = PadAccumulator::default();
        acc.update(3, |p| {
            p.buttons = GamepadButton::South.bit();
            p.gyro_x = 5.0;
        });
        acc.forget(3);
        let back = acc.update(3, |_| {});
        assert_eq!(
            back.buttons, 0,
            "a reconnecting pad came back with buttons held"
        );
        assert_eq!(back.gyro_x, 0.0, "and with a stale gyro reading");
    }
}
