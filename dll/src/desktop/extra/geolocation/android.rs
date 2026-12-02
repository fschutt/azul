//! Android geolocation backend bridging `GeolocationDiffEvent` to `com.azul.geolocation.AzulGeolocation`
//! via JNI (`subscribe` / `release`).
//!
//! Java calls `FusedLocationProviderClient` / `LocationManager` and forwards fixes to
//! `nativeOnLocationFix`, which pushes them into `GeolocationChannel` via `process_app` for the
//! next layout pass. Pending permission grants start on approval; denials report via
//! `nativeOnLocationError`. Requires `ACCESS_FINE/COARSE/BACKGROUND_LOCATION` in the manifest;
//! without the Java helper class, `subscribe` and `release` are no-ops.

#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicU64, Ordering};

use azul_layout::managers::geolocation::{GeolocationDiffEvent, LocationError, LocationFix};

// Single live subscription handle; lets `release` target the active Java listener and drop stale fixes.
#[cfg(target_os = "android")]
static SUBSCRIPTION_HANDLE: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "android")]
static HANDLE_COUNTER: AtomicU64 = AtomicU64::new(1);

#[cfg(target_os = "android")]
pub fn handle_event(event: &GeolocationDiffEvent) {
    match event {
        GeolocationDiffEvent::Subscribe { config } => {
            subscribe(config.high_accuracy, config.min_interval_ms);
        }
        GeolocationDiffEvent::Reconfigure { config } => {
            // Re-issue with the new options; the Java side replaces the
            // previous request under a fresh handle.
            release();
            subscribe(config.high_accuracy, config.min_interval_ms);
        }
        GeolocationDiffEvent::Release => release(),
    }
}

#[cfg(not(target_os = "android"))]
pub fn handle_event(event: &GeolocationDiffEvent) {
    let _ = event;
}

#[cfg(target_os = "android")]
fn subscribe(high_accuracy: bool, min_interval_ms: u32) {
    let handle = HANDLE_COUNTER.fetch_add(1, Ordering::Relaxed);
    SUBSCRIPTION_HANDLE.store(handle, Ordering::Relaxed);
    let ok = attach(|env, activity| {
        use jni::objects::JValue;
        let class = crate::desktop::extra::find_app_class(
            env,
            &activity,
            "com/azul/geolocation/AzulGeolocation",
        )?;
        env.call_static_method(
            class,
            "subscribe",
            "(Landroid/app/Activity;JZI)V",
            &[
                JValue::Object(&activity),
                JValue::Long(handle as i64),
                JValue::Bool(high_accuracy as u8),
                JValue::Int(min_interval_ms as i32),
            ],
        )
        .ok()?;
        Some(())
    });
    if ok.is_none() {
        // JNI / Java helper unavailable — don't leave a dangling handle.
        SUBSCRIPTION_HANDLE.store(0, Ordering::Relaxed);
    }
}

#[cfg(target_os = "android")]
fn release() {
    let handle = SUBSCRIPTION_HANDLE.swap(0, Ordering::Relaxed);
    if handle == 0 {
        return;
    }
    let _ = attach(|env, activity| {
        use jni::objects::JValue;
        let class = crate::desktop::extra::find_app_class(
            env,
            &activity,
            "com/azul/geolocation/AzulGeolocation",
        )?;
        env.call_static_method(class, "release", "(J)V", &[JValue::Long(handle as i64)])
            .ok()?;
        Some(())
    });
}

/// Attaches the current thread to the published `JavaVM` and runs `f` with `JNIEnv` and the
/// activity `JObject`. Returns `None` if the VM or activity is unavailable.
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

/// Receives a fix from `AzulGeolocation`, ignoring stale subscription handles, and queues it in
/// `GeolocationChannel` for the next layout pass.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_geolocation_AzulGeolocation_nativeOnLocationFix(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    handle: jni::sys::jlong,
    latitude_deg: jni::sys::jdouble,
    longitude_deg: jni::sys::jdouble,
    accuracy_m: jni::sys::jfloat,
    altitude_m: jni::sys::jfloat,
    altitude_accuracy_m: jni::sys::jfloat,
    heading_deg: jni::sys::jfloat,
    speed_mps: jni::sys::jfloat,
    timestamp_ms: jni::sys::jlong,
) {
    if (handle as u64) != SUBSCRIPTION_HANDLE.load(Ordering::Relaxed) {
        return;
    }
    // The JNI entry has no context: the App's services are where `App::run` put them.
    let Some(services) = crate::desktop::process_app::services() else {
        return;
    };
    services.geolocation.push_fix(LocationFix {
        latitude_deg,
        longitude_deg,
        accuracy_m,
        altitude_m,
        altitude_accuracy_m,
        heading_deg,
        speed_mps,
        timestamp_ms: timestamp_ms as u64,
    });
}

/// Receives a subscription error from `AzulGeolocation` (`code == 1` for permission denied),
/// ignoring stale handles, and wakes the event loop.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_geolocation_AzulGeolocation_nativeOnLocationError(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    handle: jni::sys::jlong,
    code: jni::sys::jint,
) {
    if (handle as u64) != SUBSCRIPTION_HANDLE.load(Ordering::Relaxed) {
        return;
    }
    let Some(services) = crate::desktop::process_app::services() else {
        return;
    };
    let message = match code {
        1 => "the location permission was refused",
        _ => "the location subscription failed",
    };
    services.geolocation.push_error(LocationError {
        code: u32::try_from(code).unwrap_or(0),
        message: message.to_string(),
    });
    crate::desktop::shell2::android::wake_event_loop();
}
