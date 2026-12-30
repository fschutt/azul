//! Android biometric backend (JNI).
//!
//! - `request` invokes `com.azul.biometric.AzulBiometric.authenticate(Activity, long, String,
//!   String, boolean)`, which delegates to AndroidX `BiometricPrompt` and reports back via
//!   `nativeOnBiometricResult` into the `BiometricChannels::results` of the window that asked.
//! - `probe_availability` calls `canAuthenticate(Activity) -> int`, combining
//!   `BiometricManager.canAuthenticate(BIOMETRIC_STRONG)` with `PackageManager` sensor features.
//!
//! Requires `AzulBiometric.java` and `USE_BIOMETRIC` in the manifest; until present,
//! `find_class` fails so `request` yields `Unavailable` and `probe` yields `NotAvailable`.

use azul_core::biometric::{BiometricKind, BiometricPrompt, BiometricResult};
use azul_layout::managers::shared_queue::SharedQueue;

#[cfg(target_os = "android")]
use crate::desktop::extra::open_requests::OpenRequests;

// The helper answers each request once, with the handle it got. A person who dismisses the prompt and taps "Unlock" again
// has two requests open for a moment, and the app hears of both: cancelled, then the answer to the second.
#[cfg(target_os = "android")]
static OPEN: OpenRequests<BiometricResult> = OpenRequests::new();

#[cfg(target_os = "android")]
pub fn request(prompt: &BiometricPrompt, results: &SharedQueue<BiometricResult>) {
    let handle = OPEN.start(results);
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
        if OPEN.answer(handle, BiometricResult::Error) {
            crate::plog_warn!("[biometric] android: the helper could not be asked; the request is answered Error");
        } else {
            crate::plog_warn!("[biometric] android: the helper failed after its answer; the app keeps that answer");
        }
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
/// Drops a second result for the same `handle`.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_biometric_AzulBiometric_nativeOnBiometricResult(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    handle: jni::sys::jlong,
    result_code: jni::sys::jint,
) {
    if OPEN.answer(handle as u64, map_result(result_code)) {
        crate::plog_info!("[biometric] android: the helper answered with code {result_code}");
    } else {
        crate::plog_warn!("[biometric] android: an answer (code {result_code}) of a request that has its answer already is dropped");
    }
}

#[cfg(test)]
#[path = "android_test.rs"]
mod tests;
