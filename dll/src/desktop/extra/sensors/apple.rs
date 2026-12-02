//! Apple (iOS / macOS) motion-sensor backend via CoreMotion `CMMotionManager`.
//!
//! Polls raw accelerometer, gyroscope, magnetometer, and fused `CMDeviceMotion`
//! (`gravity`, `userAcceleration`, `attitude`) once per layout pass into `SensorChannel`
//! using a process-lifetime `CMMotionManager` singleton. Accelerometer values are scaled
//! from G to m/s^2 ([`G_TO_MS2`]); timestamps use `timestamp_ms`.
//!
//! On iOS only (push-based handler blocks): `CMAltimeter`, `CMPedometer` (requires
//! `NSMotionUsageDescription`), and `UIDevice` boolean proximity. `AmbientLight` and
//! `HingeAngle` are unsupported on Apple.

use std::sync::atomic::{AtomicPtr, Ordering};

use azul_core::sensors::{SensorKind, SensorReading};
use azul_layout::managers::sensors::SensorChannel;
use objc2::rc::Retained;
use objc2_core_motion::CMMotionManager;

use super::units::G_TO_MS2;
/// Target sample interval (s). CoreMotion clamps to the hardware max rate.
const UPDATE_INTERVAL_S: f64 = 1.0 / 60.0;

/// Process-lifetime `CMMotionManager` (leaked +1 retain); null until started.
static MANAGER: AtomicPtr<CMMotionManager> = AtomicPtr::new(core::ptr::null_mut());

/// The backend groups the pump starts and stops on demand (bits of `SensorChannel::started_groups`).
const GROUP_MOTION: u32 = 1;
const GROUP_BAROMETER: u32 = 1 << 1;
const GROUP_STEPS: u32 = 1 << 2;
const GROUP_PROXIMITY: u32 = 1 << 3;

/// What the app wants right now ([`sync`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wanted {
    /// The raw three (accelerometer, gyroscope, magnetometer) and the three the OS fuses from them: no prompt.
    pub motion: bool,
    /// `CMAltimeter`: behind the Motion & Fitness prompt on an iPhone.
    pub barometer: bool,
    /// `CMPedometer`: behind the same prompt.
    pub steps: bool,
    /// `UIDevice` proximity monitoring: blanks the screen near the face.
    pub proximity: bool,
}

/// What a sync does about one group: start it, stop it, or leave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Start,
    Stop,
    Keep,
}

/// Computes the transition for a sensor group (`Start`, `Stop`, or `Keep`);
/// non-stoppable push-only groups remain active once started.
const fn step_for(running: bool, wants: bool, stoppable: bool) -> Step {
    match (running, wants) {
        (false, true) => Step::Start,
        (true, false) if stoppable => Step::Stop,
        _ => Step::Keep,
    }
}

/// Starts newly requested sensor groups and stops unused ones; no group runs until read.
pub fn sync(channel: &std::sync::Arc<SensorChannel>, wanted: Wanted) {
    let running = channel.started_groups();
    let is = |bit: u32| running & bit != 0;
    match step_for(is(GROUP_MOTION), wanted.motion, true) {
        Step::Start => {
            start_motion();
            channel.set_group_started(GROUP_MOTION, true);
        }
        Step::Stop => {
            stop_motion();
            channel.set_group_started(GROUP_MOTION, false);
        }
        Step::Keep => {}
    }
    #[cfg(target_os = "ios")]
    {
        if step_for(is(GROUP_BAROMETER), wanted.barometer, false) == Step::Start {
            start_barometer(channel);
            channel.set_group_started(GROUP_BAROMETER, true);
        }
        if step_for(is(GROUP_STEPS), wanted.steps, false) == Step::Start {
            start_steps(channel);
            channel.set_group_started(GROUP_STEPS, true);
        }
        match step_for(is(GROUP_PROXIMITY), wanted.proximity, true) {
            Step::Start => {
                start_proximity();
                channel.set_group_started(GROUP_PROXIMITY, true);
            }
            Step::Stop => {
                stop_proximity();
                channel.set_group_started(GROUP_PROXIMITY, false);
            }
            Step::Keep => {}
        }
    }
    #[cfg(not(target_os = "ios"))]
    let _ = (GROUP_BAROMETER, GROUP_STEPS, GROUP_PROXIMITY, wanted.barometer, wanted.steps, wanted.proximity);
}

/// The app goes to the background: stop what can be stopped (the pump starts what is wanted when it is back).
pub fn pause(channel: &SensorChannel) {
    if channel.started_groups() & GROUP_MOTION != 0 {
        stop_motion();
        channel.set_group_started(GROUP_MOTION, false);
    }
    #[cfg(target_os = "ios")]
    if channel.started_groups() & GROUP_PROXIMITY != 0 {
        stop_proximity();
        channel.set_group_started(GROUP_PROXIMITY, false);
    }
}

/// Create the motion manager (once) and begin sampling the raw three and the fused stream.
fn start_motion() {
    unsafe {
        let existing = MANAGER.load(Ordering::Acquire);
        let mgr: &CMMotionManager = if existing.is_null() {
            // Leak a +1 retain so the manager outlives the call; `poll` reads it through the pointer, and a stop and
            // a later start reuse it.
            let created = Retained::into_raw(CMMotionManager::new());
            MANAGER.store(created, Ordering::Release);
            &*created
        } else {
            &*existing
        };
        if mgr.isAccelerometerAvailable() {
            mgr.setAccelerometerUpdateInterval(UPDATE_INTERVAL_S);
            mgr.startAccelerometerUpdates();
        }
        if mgr.isGyroAvailable() {
            mgr.setGyroUpdateInterval(UPDATE_INTERVAL_S);
            mgr.startGyroUpdates();
        }
        if mgr.isMagnetometerAvailable() {
            mgr.setMagnetometerUpdateInterval(UPDATE_INTERVAL_S);
            mgr.startMagnetometerUpdates();
        }
        // Fused device-motion stream; devices may support raw sensors without fusion.
        if mgr.isDeviceMotionAvailable() {
            mgr.setDeviceMotionUpdateInterval(UPDATE_INTERVAL_S);
            mgr.startDeviceMotionUpdates();
        }
    }
}

/// Stops motion sampling when no reader needs it to save battery.
fn stop_motion() {
    let ptr = MANAGER.load(Ordering::Acquire);
    if ptr.is_null() {
        return;
    }
    // SAFETY: the manager is the leaked, process-lifetime one `start_motion` published.
    unsafe {
        let mgr: &CMMotionManager = &*ptr;
        mgr.stopAccelerometerUpdates();
        mgr.stopGyroUpdates();
        mgr.stopMagnetometerUpdates();
        mgr.stopDeviceMotionUpdates();
    }
}

/// Checks `NSMotionUsageDescription` before starting iOS push sensors (`CMAltimeter` / `CMPedometer`).
///
/// Missing the key or permission degrades to no readings rather than crashing.
#[cfg(target_os = "ios")]
fn motion_key_blocks(what: &str) -> bool {
    use crate::desktop::extra::info_plist::{keys, missing_key_message, request_would_stop_the_process};

    // Motion & Fitness data needs `NSMotionUsageDescription`: "If you don't include this key, your
    // app will crash when it attempts to access motion data" (Apple). A bundle without it gets
    // no barometer and no step counter - and the reason, not a crash and not a silent no-op.
    if request_would_stop_the_process(keys::MOTION) {
        crate::plog_warn!("[sensors] {}", missing_key_message(what, keys::MOTION));
        return true;
    }
    false
}

/// Starts the iOS barometer (`CMAltimeter`) on first read; leaks the altimeter, queue, and
/// handler block for the process lifetime because CoreMotion retains the block.
#[cfg(target_os = "ios")]
fn start_barometer(channel: &std::sync::Arc<SensorChannel>) {
    use block2::RcBlock;
    use objc2_core_motion::CMAltimeter;
    use objc2_foundation::NSOperationQueue;

    if motion_key_blocks("The barometer") {
        return;
    }
    unsafe {
        if CMAltimeter::isRelativeAltitudeAvailable() {
            let altimeter = CMAltimeter::new();
            let queue = NSOperationQueue::new();
            let channel = std::sync::Arc::clone(channel);
            let handler = RcBlock::new(
                move |data: *mut objc2_core_motion::CMAltitudeData,
                      _err: *mut objc2_foundation::NSError| {
                    let Some(data) = data.as_ref() else {
                        return;
                    };
                    // Pressure in kilopascals (matching iio, unlike WinRT's barometer).
                    let kpa = data.pressure().doubleValue() as f32;
                    channel.push_reading(SensorReading {
                        kind: SensorKind::Barometer,
                        x: super::units::kpa_to_hpa(kpa),
                        y: 0.0,
                        z: 0.0,
                        timestamp_ms: (data.timestamp() * 1000.0) as u64,
                    });
                },
            );
            altimeter
                .startRelativeAltitudeUpdatesToQueue_withHandler(&queue, RcBlock::as_ptr(&handler));
            // Deliberately leaked for process lifetime because CoreMotion retains the block.
            core::mem::forget(handler);
            core::mem::forget(queue);
            core::mem::forget(altimeter);
        }
    }
}

/// Starts the iOS step counter (`CMPedometer`) on first read and leaks it for the process lifetime.
#[cfg(target_os = "ios")]
fn start_steps(channel: &std::sync::Arc<SensorChannel>) {
    use block2::RcBlock;
    use objc2_core_motion::CMPedometer;
    use objc2_foundation::NSDate;

    if motion_key_blocks("The step counter") {
        return;
    }
    unsafe {
        if CMPedometer::isStepCountingAvailable() {
            let pedometer = CMPedometer::new();
            // From now (not from boot, unlike Android's TYPE_STEP_COUNTER); still monotonic,
            // so callers diff against their own baseline.
            let from = NSDate::dateWithTimeIntervalSinceNow(0.0);
            let channel = std::sync::Arc::clone(channel);
            let handler = RcBlock::new(
                move |data: *mut objc2_core_motion::CMPedometerData,
                      _err: *mut objc2_foundation::NSError| {
                    let Some(data) = data.as_ref() else {
                        return;
                    };
                    channel.push_reading(SensorReading {
                        kind: SensorKind::StepCounter,
                        x: data.numberOfSteps().floatValue(),
                        y: 0.0,
                        z: 0.0,
                        timestamp_ms: now_ms(),
                    });
                },
            );
            pedometer.startPedometerUpdatesFromDate_withHandler(&from, RcBlock::as_ptr(&handler));
            core::mem::forget(handler);
            core::mem::forget(pedometer);
        }
    }
}

#[cfg(target_os = "ios")]
/// Turn proximity monitoring on. UIKit answers by leaving
/// `proximityMonitoringEnabled` false on a device without the sensor, which
/// is the only way it says so.
#[cfg(target_os = "ios")]
fn start_proximity() {
    use objc2::runtime::AnyObject;
    unsafe {
        let device: *mut AnyObject = objc2::msg_send![objc2::class!(UIDevice), currentDevice];
        if device.is_null() {
            return;
        }
        let _: () = objc2::msg_send![device, setProximityMonitoringEnabled: true];
        let enabled: bool = objc2::msg_send![device, isProximityMonitoringEnabled];
        if !enabled {
            crate::plog_info!("[sensors] no proximity sensor on this device");
        }
    }
}

/// Turn proximity monitoring off again: left on, the screen blanks whenever something is near the sensor, for the
/// whole life of the process.
#[cfg(target_os = "ios")]
fn stop_proximity() {
    use objc2::runtime::AnyObject;
    unsafe {
        let device: *mut AnyObject = objc2::msg_send![objc2::class!(UIDevice), currentDevice];
        if !device.is_null() {
            let _: () = objc2::msg_send![device, setProximityMonitoringEnabled: false];
        }
    }
}

/// Publishes `UIDevice.proximityState` as `Near` / `Far` whenever it changes.
#[cfg(target_os = "ios")]
fn poll_proximity(channel: &SensorChannel) {
    use core::sync::atomic::AtomicU8;

    use azul_core::sensors::Proximity;
    use objc2::runtime::AnyObject;

    /// 2 = not yet read; UIKit's answer is published on every change.
    static LAST: AtomicU8 = AtomicU8::new(2);
    unsafe {
        let device: *mut AnyObject = objc2::msg_send![objc2::class!(UIDevice), currentDevice];
        if device.is_null() {
            return;
        }
        let enabled: bool = objc2::msg_send![device, isProximityMonitoringEnabled];
        if !enabled {
            return;
        }
        let near: bool = objc2::msg_send![device, proximityState];
        let now = u8::from(near);
        if LAST.swap(now, Ordering::Relaxed) != now {
            channel.push_proximity(if near {
                Proximity::Near
            } else {
                Proximity::Far
            });
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Probes whether IMU hardware is present, reusing the active `CMMotionManager` when started
/// or creating a temporary instance otherwise.
pub fn has_motion_hardware() -> bool {
    unsafe {
        let existing = MANAGER.load(Ordering::Acquire);
        if !existing.is_null() {
            let mgr = &*existing;
            return mgr.isAccelerometerAvailable()
                || mgr.isGyroAvailable()
                || mgr.isMagnetometerAvailable();
        }
        let mgr = CMMotionManager::new();
        mgr.isAccelerometerAvailable() || mgr.isGyroAvailable() || mgr.isMagnetometerAvailable()
    }
}

/// Read the latest sample of each running sensor and park it for the layout pass.
/// No-op for a group that is not running (see [`sync`]).
pub fn poll(channel: &SensorChannel) {
    let running = channel.started_groups();
    // Independent of CoreMotion: a device with no IMU can still have the
    // proximity sensor.
    #[cfg(target_os = "ios")]
    if running & GROUP_PROXIMITY != 0 {
        poll_proximity(channel);
    }
    // A stopped stream keeps its last sample: reading it again would publish stale numbers as new ones.
    if running & GROUP_MOTION == 0 {
        return;
    }
    let ptr = MANAGER.load(Ordering::Acquire);
    if ptr.is_null() {
        return;
    }
    // SAFETY: `start` published a leaked, process-lifetime manager; the
    // pull-API data accessors are read-only and safe to call per frame.
    let mgr: &CMMotionManager = unsafe { &*ptr };
    unsafe {
        if let Some(d) = mgr.accelerometerData() {
            let a = d.acceleration();
            channel.push_reading(SensorReading {
                kind: SensorKind::Accelerometer,
                x: a.x as f32 * G_TO_MS2,
                y: a.y as f32 * G_TO_MS2,
                z: a.z as f32 * G_TO_MS2,
                timestamp_ms: (d.timestamp() * 1000.0) as u64,
            });
        }
        if let Some(d) = mgr.gyroData() {
            let r = d.rotationRate();
            channel.push_reading(SensorReading {
                kind: SensorKind::Gyroscope,
                x: r.x as f32,
                y: r.y as f32,
                z: r.z as f32,
                timestamp_ms: (d.timestamp() * 1000.0) as u64,
            });
        }
        if let Some(d) = mgr.magnetometerData() {
            let m = d.magneticField();
            channel.push_reading(SensorReading {
                kind: SensorKind::Magnetometer,
                x: m.x as f32,
                y: m.y as f32,
                z: m.z as f32,
                timestamp_ms: (d.timestamp() * 1000.0) as u64,
            });
        }
        // Read gravity, linear acceleration, and attitude together from CMDeviceMotion.
        if let Some(d) = mgr.deviceMotion() {
            let ts = (d.timestamp() * 1000.0) as u64;
            let g = d.gravity();
            channel.push_reading(SensorReading {
                kind: SensorKind::Gravity,
                x: g.x as f32 * G_TO_MS2,
                y: g.y as f32 * G_TO_MS2,
                z: g.z as f32 * G_TO_MS2,
                timestamp_ms: ts,
            });
            let u = d.userAcceleration();
            channel.push_reading(SensorReading {
                kind: SensorKind::LinearAcceleration,
                x: u.x as f32 * G_TO_MS2,
                y: u.y as f32 * G_TO_MS2,
                z: u.z as f32 * G_TO_MS2,
                timestamp_ms: ts,
            });
            // Vector part only, matching Android `TYPE_ROTATION_VECTOR` and WinRT
            // `SensorQuaternion` (`w` is recoverable from unit quaternion).
            let q = d.attitude().quaternion();
            channel.push_reading(SensorReading {
                kind: SensorKind::RotationVector,
                x: q.x as f32,
                y: q.y as f32,
                z: q.z as f32,
                timestamp_ms: ts,
            });
        }
    }
}
