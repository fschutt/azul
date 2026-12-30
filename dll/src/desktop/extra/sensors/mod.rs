//! Cross-platform dispatcher for motion sensors (`SensorManager`) and device-state queries.
//!
//! - Motion sensors (`ensure_started`, `sync`, `poll`, `pause`): continuous push/pull backends
//!   (Apple `CoreMotion` polled per frame, Android `AzulSensors` JNI push, Linux IIO sysfs, Windows
//!   WinRT `Windows.Devices.Sensors`) feeding `SensorChannel`.
//! - Device state (`power`, `battery`, `network`): unprivileged synchronous queries reading only
//!   charging/mains power, battery level/power-saver/thermal tier, and connection/metered status;
//!   never reads SSID, BSSID, carrier, IP/MAC, location, or device serials, and writes no logs/files.

/// Unit conversions, compiled on every platform so the arithmetic each
/// backend depends on is covered by tests that actually run here.
pub mod units;

/// Cached battery and thermal-tier state (`BatteryState`), updated on a background monitor thread
/// (or overridden via test switch files under `test-hooks`); platform backends live in `battery/`.
pub mod battery;
/// Cached network connectivity and metered/constrained state (`NetworkState`), updated by a
/// platform monitor (or test switch files under `test-hooks`); backends live in `network/`.
pub mod network;
/// The computer's power state for background work (`PowerState`: on mains power, seconds
/// since the last input), per platform; a fixed reading in headless runs.
pub mod power;

/// Returns `true` when `test-hooks` sensor overrides are enabled; production builds always query
/// real hardware regardless of environment variables.
pub(crate) fn headless_run() -> bool {
    azul_core::run_mode::test_hooks().no_sensors
}

/// The words of a headless run's switch file at `path` (the battery's, the network's), read at
/// every query so a test changes them while the app runs; `None` without a file, or one that
/// cannot be read.
pub(crate) fn switch_file_words(path: Option<&std::path::Path>) -> Option<String> {
    path.and_then(|path| std::fs::read_to_string(path).ok())
}

/// Runs `read` on the current thread attached to the Android `JavaVM` inside a `LocalFrame`,
/// clearing any pending JNI exception if `read` returns `None`.
#[cfg(target_os = "android")]
pub(crate) fn with_activity<T>(
    read: impl FnOnce(&mut jni::JNIEnv<'_>, &jni::objects::JObject<'_>) -> Option<T>,
) -> Option<T> {
    let vm_ptr = crate::desktop::shell2::android::java_vm_ptr();
    let activity_ptr = crate::desktop::shell2::android::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return None;
    }
    // SAFETY: the VM and the activity (a global reference the activity layer keeps alive) the
    // activity published.
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr.cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    // Released when this helper returns: this thread never returns to Java (see `LocalFrame`).
    let _frame = crate::desktop::extra::LocalFrame::push(&env, crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY);
    // SAFETY: as above.
    let activity = unsafe { jni::objects::JObject::from_raw(activity_ptr.cast()) };
    let answer = read(&mut env, &activity);
    if answer.is_none() {
        let _ = env.exception_clear();
    }
    answer
}

/// The activity's system service `name` (`Context.getSystemService`: "connectivity",
/// "batterymanager", "power"); `None` when it cannot be asked or there is none.
#[cfg(target_os = "android")]
pub(crate) fn system_service<'local>(
    env: &mut jni::JNIEnv<'local>,
    activity: &jni::objects::JObject<'_>,
    name: &str,
) -> Option<jni::objects::JObject<'local>> {
    use jni::objects::{JObject, JValue};

    let name = JObject::from(env.new_string(name).ok()?);
    let service = env
        .call_method(
            activity,
            "getSystemService",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(&name)],
        )
        .and_then(|v| v.l())
        .ok()?;
    (!service.is_null()).then_some(service)
}

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub mod apple;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;

/// Every kind a backend can fill: an app that reads any of them wants the backend (the pump's timer runs for it).
const ALL_KINDS: &[azul_core::sensors::SensorKind] = &[
    azul_core::sensors::SensorKind::Accelerometer,
    azul_core::sensors::SensorKind::Gyroscope,
    azul_core::sensors::SensorKind::Magnetometer,
    azul_core::sensors::SensorKind::RotationVector,
    azul_core::sensors::SensorKind::Gravity,
    azul_core::sensors::SensorKind::LinearAcceleration,
    azul_core::sensors::SensorKind::AmbientLight,
    azul_core::sensors::SensorKind::Proximity,
    azul_core::sensors::SensorKind::Barometer,
    azul_core::sensors::SensorKind::StepCounter,
];

/// The kinds the motion group serves: the raw three and the three the OS fuses from them. None of them is behind a
/// permission prompt.
#[cfg(any(target_os = "ios", target_os = "macos"))]
const MOTION_KINDS: &[azul_core::sensors::SensorKind] = &[
    azul_core::sensors::SensorKind::Accelerometer,
    azul_core::sensors::SensorKind::Gyroscope,
    azul_core::sensors::SensorKind::Magnetometer,
    azul_core::sensors::SensorKind::RotationVector,
    azul_core::sensors::SensorKind::Gravity,
    azul_core::sensors::SensorKind::LinearAcceleration,
];

/// Whether the sensor backend has work: some kind was read within its lease, or a group is running (until
/// [`sync`] has stopped it). The pump's timer runs for exactly this.
#[must_use]
pub fn needs_pump(channel: &azul_layout::managers::sensors::SensorChannel) -> bool {
    channel.wanted_any(ALL_KINDS) || channel.started_groups() != 0
}

/// Synchronizes active OS sensor groups with current listeners and active `SensorChannel` leases.
///
/// Apple starts and stops sensor groups individually (avoiding upfront permission prompts for
/// barometer/step counter or proximity screen blanking); other platforms start once on first demand.
pub fn sync(channel: &std::sync::Arc<azul_layout::managers::sensors::SensorChannel>, listeners: bool) {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        use azul_core::sensors::SensorKind;
        // Another window of the app, in which nobody listens, asks here too, and stopped the sensors
        // of this one. So a window that listens takes the lease of a reader.
        if listeners {
            MOTION_KINDS.iter().for_each(|kind| channel.want(*kind));
        }
        apple::sync(
            channel,
            apple::Wanted {
                motion: channel.wanted_any(MOTION_KINDS),
                barometer: channel.wanted_any(&[SensorKind::Barometer]),
                steps: channel.wanted_any(&[SensorKind::StepCounter]),
                proximity: channel.wanted_any(&[SensorKind::Proximity]),
            },
        );
    }
    #[cfg(not(any(target_os = "ios", target_os = "macos")))]
    if listeners || channel.wanted_any(ALL_KINDS) {
        ensure_started(channel);
    }
}

/// Pauses running sensors when the app moves to the background so active leases do not drain
/// battery or keep proximity screen blanking enabled.
pub fn pause(channel: &azul_layout::managers::sensors::SensorChannel) {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    apple::pause(channel);
    #[cfg(not(any(target_os = "ios", target_os = "macos")))]
    let _ = channel;
}

/// Registers the motion-sensor backend at most once per process via `OnceLock`.
pub fn ensure_started(channel: &std::sync::Arc<azul_layout::managers::sensors::SensorChannel>) {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    STARTED.get_or_init(|| start(channel));
}

fn start(channel: &std::sync::Arc<azul_layout::managers::sensors::SensorChannel>) {
    // Only the backends with a platform callback keep the channel.
    #[cfg(not(target_os = "windows"))]
    let _ = channel;
    // Bracket registration in logs so driver init failures are distinguishable from unavailable hardware.
    crate::plog_info!("[sensors] starting motion-sensor backend");
    // Apple starts its groups one by one on demand (`sync`): there is no start-everything call for it.
    #[cfg(target_os = "android")]
    android::start();
    #[cfg(target_os = "linux")]
    linux::start();
    #[cfg(target_os = "windows")]
    windows::start(channel);
    // Other targets: no motion sensors wired — `get_sensor_reading` stays `None`.
    crate::plog_info!("[sensors] motion-sensor backend start complete");
}

/// Polls backends that require per-frame reads (Apple CoreMotion, Linux IIO, Windows WinRT) into
/// `channel`; no-op on Android (which pushes via JNI) or before [`ensure_started`].
pub fn poll(channel: &azul_layout::managers::sensors::SensorChannel) {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    apple::poll(channel);
    #[cfg(target_os = "linux")]
    linux::poll(channel);
    #[cfg(target_os = "windows")]
    windows::poll(channel);
    #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "linux", target_os = "windows")))]
    let _ = channel;
}

#[cfg(test)]
mod tests {
    /// Production builds without `test-hooks` must read real device state even if `AZ_BACKEND` or
    /// `AZ_E2E_TEST` is set.
    #[cfg(not(feature = "test-hooks"))]
    #[test]
    fn a_shipped_build_reads_the_machine_not_the_fixed_values_of_a_headless_run() {
        assert!(!super::headless_run());
    }

    /// With the hooks, the sensors follow them (`no_sensors`): the test sees what it asked for.
    #[cfg(feature = "test-hooks")]
    #[test]
    fn a_test_build_follows_its_hooks() {
        assert_eq!(
            super::headless_run(),
            azul_core::run_mode::test_hooks().no_sensors
        );
    }
}
