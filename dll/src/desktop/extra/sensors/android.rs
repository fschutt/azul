//! Android motion-sensor backend (JNI) backed by `scripts/android/AzulSensors.java`.
//!
//! `start` registers a `SensorEventListener` at `SENSOR_DELAY_GAME` (~50 Hz, requiring no extra
//! permissions) for accelerometer, gyroscope, magnetometer, fused orientation/gravity/linear-
//! acceleration, light, proximity, pressure, step-count, and hinge-angle sensors.
//! `nativeOnSensorReading` forwards `SensorEvent.values[0..3]` (already in `azul-core` units:
//! m/s^2, rad/s, uT) into `SensorChannel` for the next layout pass.

use azul_core::sensors::{SensorKind, SensorReading};
#[cfg(target_os = "android")]
use azul_layout::managers::sensors::SensorChannel;

/// Returns the process-wide `SensorChannel` for JNI callbacks that lack a context pointer.
#[cfg(target_os = "android")]
fn channel() -> Option<std::sync::Arc<SensorChannel>> {
    crate::desktop::process_app::services().map(|services| services.sensors)
}

#[cfg(target_os = "android")]
pub fn start() {
    let _ = attach(|env, activity| {
        use jni::objects::JValue;
        let class =
            crate::desktop::extra::find_app_class(env, &activity, "com/azul/sensors/AzulSensors")?;
        env.call_static_method(
            class,
            "start",
            "(Landroid/app/Activity;)V",
            &[JValue::Object(&activity)],
        )
        .ok()?;
        Some(())
    });
}

#[cfg(not(target_os = "android"))]
pub fn start() {}

// Discriminant mapping mirrored in `AzulSensors.java`; both must stay in sync.
// Unknown codes are dropped because misattributing sensor units cannot be detected downstream.
#[cfg(target_os = "android")]
fn map_kind(code: i32) -> Option<SensorKind> {
    match code {
        0 => Some(SensorKind::Accelerometer),
        1 => Some(SensorKind::Gyroscope),
        2 => Some(SensorKind::Magnetometer),
        3 => Some(SensorKind::RotationVector),
        4 => Some(SensorKind::Gravity),
        5 => Some(SensorKind::LinearAcceleration),
        6 => Some(SensorKind::AmbientLight),
        7 => Some(SensorKind::Proximity),
        8 => Some(SensorKind::Barometer),
        9 => Some(SensorKind::StepCounter),
        10 => Some(SensorKind::HingeAngle),
        _ => None,
    }
}

/// Attaches the current thread to the published `JavaVM` and runs `f` with `JNIEnv` and activity.
#[cfg(target_os = "android")]
fn attach<R>(f: impl FnOnce(&mut jni::JNIEnv, jni::objects::JObject) -> Option<R>) -> Option<R> {
    use jni::{objects::JObject, JavaVM};

    let vm_ptr = crate::desktop::shell2::android::java_vm_ptr();
    let activity_ptr = crate::desktop::shell2::android::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return None;
    }
    let vm = unsafe { JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    // Released when this helper returns: this thread never returns to Java (see `LocalFrame`).
    let _frame = crate::desktop::extra::LocalFrame::push(&env, crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY);
    let activity = unsafe { JObject::from_raw(activity_ptr as jni::sys::jobject) };
    f(&mut env, activity)
}

// JNI inbound: Java -> Rust

/// JNI callback receiving one sample from `AzulSensors` on Android's sensor thread and
/// forwarding it into `SensorChannel` (unknown sensor codes are dropped).
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_sensors_AzulSensors_nativeOnSensorReading(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    kind: jni::sys::jint,
    x: jni::sys::jfloat,
    y: jni::sys::jfloat,
    z: jni::sys::jfloat,
    timestamp_ms: jni::sys::jlong,
) {
    if let (Some(kind), Some(channel)) = (map_kind(kind), channel()) {
        channel.push_reading(SensorReading {
            kind,
            x,
            y,
            z,
            timestamp_ms: timestamp_ms as u64,
        });
    }
}

/// JNI proximity callback converting Android's `distance_cm` / `max_range_cm` into [`Proximity`].
///
/// Android sensors report `max_range_cm` when far, `0` when near, or an intermediate distance.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_sensors_AzulSensors_nativeOnProximity(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    distance_cm: jni::sys::jfloat,
    max_range_cm: jni::sys::jfloat,
) {
    use azul_core::sensors::{DistanceUnit, Proximity, ProximityDistance};

    let proximity = if max_range_cm > 0.0 && distance_cm >= max_range_cm {
        Proximity::Far
    } else if distance_cm <= 0.0 {
        Proximity::Near
    } else {
        Proximity::Distance(ProximityDistance {
            value: distance_cm,
            unit: DistanceUnit::Centimeters,
        })
    };
    if let Some(channel) = channel() {
        channel.push_proximity(proximity);
    }
}
