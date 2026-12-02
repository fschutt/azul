//! Android biometric backend (JNI).
//!
//! - `request` invokes `com.azul.biometric.AzulBiometric.authenticate(Activity, long, String,
//!   String, boolean)`, which delegates to AndroidX `BiometricPrompt` and reports back via
//!   `nativeOnBiometricResult` into `BiometricChannels::results` (accessed via `process_app`).
//! - `probe_availability` calls `canAuthenticate(Activity) -> int`, combining
//!   `BiometricManager.canAuthenticate(BIOMETRIC_STRONG)` with `PackageManager` sensor features.
//!
//! Requires `AzulBiometric.java` and `USE_BIOMETRIC` in the manifest; until present,
//! `find_class` fails so `request` yields `Unavailable` and `probe` yields `NotAvailable`.

#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicU64, Ordering};

use azul_core::biometric::{BiometricKind, BiometricPrompt, BiometricResult};
use azul_layout::managers::shared_queue::SharedQueue;

// One request is in flight at a time. A nonzero handle lets a late result
// from a superseded request be dropped instead of applied (the user could
// dismiss + re-tap unlock before the first prompt's callback fires).
#[cfg(target_os = "android")]
static REQUEST_HANDLE: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "android")]
static HANDLE_COUNTER: AtomicU64 = AtomicU64::new(1);

#[cfg(target_os = "android")]
pub fn request(prompt: &BiometricPrompt, results: &SharedQueue<BiometricResult>) {
    let handle = HANDLE_COUNTER.fetch_add(1, Ordering::Relaxed);
    REQUEST_HANDLE.store(handle, Ordering::Relaxed);
    let ok = attach(|env, activity| {
        use jni::objects::JValue;
        let class = crate::desktop::extra::find_app_class(
            env,
            &activity,
            "com/azul/biometric/AzulBiometric",
        )?;
        let reason = env.new_string(prompt.reason.as_str()).ok()?;
        let cancel = env.new_string(prompt.cancel_label.as_str()).ok()?;
        env.call_static_method(
            class,
            "authenticate",
            "(Landroid/app/Activity;JLjava/lang/String;Ljava/lang/String;Z)V",
            &[
                JValue::Object(&activity),
                JValue::Long(handle as i64),
                JValue::Object(&reason),
                JValue::Object(&cancel),
                JValue::Bool(prompt.allow_device_credential as u8),
            ],
        )
        .ok()?;
        Some(())
    });
    if ok.is_none() {
        // No JNI / Java helper -- resolve the round-trip rather than hang.
        REQUEST_HANDLE.store(0, Ordering::Relaxed);
        results.push(BiometricResult::Unavailable);
    }
}

#[cfg(not(target_os = "android"))]
pub fn request(prompt: &BiometricPrompt, results: &SharedQueue<BiometricResult>) {
    let _ = (prompt, results);
}

#[cfg(target_os = "android")]
pub fn probe_availability() -> BiometricKind {
    attach(|env, activity| {
        use jni::objects::JValue;
        let class = crate::desktop::extra::find_app_class(
            env,
            &activity,
            "com/azul/biometric/AzulBiometric",
        )?;
        let res = env
            .call_static_method(
                class,
                "canAuthenticate",
                "(Landroid/app/Activity;)I",
                &[JValue::Object(&activity)],
            )
            .ok()?;
        Some(map_kind(res.i().ok()?))
    })
    .unwrap_or(BiometricKind::NotAvailable)
}

#[cfg(not(target_os = "android"))]
pub fn probe_availability() -> BiometricKind {
    BiometricKind::NotAvailable
}

// Java kind codes when `canAuthenticate` succeeds: 0=NotAvailable, 1=Fingerprint, 2=Face, 3=Iris.
#[cfg(any(target_os = "android", test))]
fn map_kind(code: i32) -> BiometricKind {
    match code {
        1 => BiometricKind::Fingerprint,
        2 => BiometricKind::Face,
        3 => BiometricKind::Iris,
        _ => BiometricKind::NotAvailable,
    }
}

// Java `AzulBiometric.mapError` result codes: 0=Authenticated (biometric), 1=Failed,
// 2=Cancelled (user cancel / timeout), 3=FellBackToPasscode (device credential),
// 4=Unavailable, 5=Error, 6=LockedOut, 7=NotEnrolled.
#[cfg(any(target_os = "android", test))]
fn map_result(code: i32) -> BiometricResult {
    match code {
        0 => BiometricResult::Authenticated,
        1 => BiometricResult::Failed,
        2 => BiometricResult::Cancelled,
        3 => BiometricResult::FellBackToPasscode,
        4 => BiometricResult::Unavailable,
        6 => BiometricResult::LockedOut,
        7 => BiometricResult::NotEnrolled,
        _ => BiometricResult::Error,
    }
}

/// Attaches the current thread to the published `JavaVM` and runs `f` with `(JNIEnv, activity)`.
/// Returns `None` if either is unavailable or `f` returns `None`.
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

/// Receives results from `AzulBiometric`'s `AuthenticationCallback` and queues them for layout.
/// Drops stale deliveries whose `handle` no longer matches the active request.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_biometric_AzulBiometric_nativeOnBiometricResult(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    handle: jni::sys::jlong,
    result_code: jni::sys::jint,
) {
    if (handle as u64) != REQUEST_HANDLE.load(Ordering::Relaxed) {
        return;
    }
    REQUEST_HANDLE.store(0, Ordering::Relaxed);
    // The JNI entry has no context: the App's services are where `App::run` put them.
    if let Some(services) = crate::desktop::process_app::services() {
        services.biometric.results.push(map_result(result_code));
    }
}

#[cfg(test)]
#[path = "android_test.rs"]
mod tests;
