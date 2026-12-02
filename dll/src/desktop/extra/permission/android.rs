//! Android runtime permission backend (`Activity.requestPermissions`, API 23+).
//!
//! - Subscribe (`handle_event`): probes current system status first (`probe_status`), then queues
//!   at most one `AzulPermissions.request` dialog on the UI thread when `NotDetermined`; results
//!   arrive via `nativeOnPermissionResult` / `nativeOnPermissionCancelled` and wake the event loop.
//! - Worker threads (`ensure`): probe, prompt once if needed, and block up to `DIALOG_PATIENCE`.
//! - Release: no-op for OS permissions (feature backends tear down active sessions).
//! - Probe (`probe_status`): queries `checkSelfPermission` and `shouldShowRequestPermissionRationale`
//!   without prompting.

#[cfg(target_os = "android")]
use std::collections::BTreeMap;
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(target_os = "android")]
use std::sync::Mutex;

use azul_layout::managers::permission::{
    Capability, PermissionDiffEvent, PermissionQuality, PermissionState,
};

#[cfg(target_os = "android")]
use super::android_table::{gate, may_show_dialog, needs, state_of_check, state_of_result, Gate, Needs};

/// Maps `requestCode` to its `Capability` for asynchronous JNI permission callbacks.
#[cfg(target_os = "android")]
static PENDING_REQUESTS: Mutex<BTreeMap<i32, Capability>> = Mutex::new(BTreeMap::new());
#[cfg(target_os = "android")]
static REQUEST_CODE_COUNTER: AtomicU32 = AtomicU32::new(1);

/// Generates a nonzero 15-bit request code (`requestPermissions` requires 16-bit signed values).
#[cfg(target_os = "android")]
fn next_request_code() -> i32 {
    loop {
        let n = REQUEST_CODE_COUNTER.fetch_add(1, Ordering::Relaxed) & 0x7FFF;
        if n != 0 {
            return n as i32;
        }
    }
}

#[cfg(target_os = "android")]
pub fn handle_event(event: &PermissionDiffEvent) {
    // Only initial `Subscribe` may prompt; `Release`/`Reconfigure` are no-ops, and denials are
    // not re-prompted automatically (`may_show_dialog`).
    let capability = match event {
        PermissionDiffEvent::Subscribe { capability, .. } => *capability,
        PermissionDiffEvent::Release { .. } | PermissionDiffEvent::Reconfigure { .. } => return,
    };
    // The manager learns what the system says before anything is asked: `probe_status` had no caller, a granted
    // permission read NotDetermined for ever. NotDetermined is not parked: an unknown never replaces a known state.
    let probed = probe_status(capability);
    if probed != PermissionState::NotDetermined {
        park(capability, probed);
    }
    let _ = request_with(capability, false);
}

/// Park `state` of `capability` in the app's permission queue, for the next pass to fold into the manager. The
/// JNI entries have no context: the App's services are where `App::run` put them.
#[cfg(target_os = "android")]
fn park(capability: Capability, state: PermissionState) {
    if let Some(services) = crate::desktop::process_app::services() {
        services.permission.push((capability, state));
    }
}

/// Whether the dialog of a request for `capability` is on its way or on the screen (not yet answered).
#[cfg(target_os = "android")]
fn request_pending(capability: Capability) -> bool {
    PENDING_REQUESTS
        .lock()
        .is_ok_and(|pending| pending.values().any(|c| *c == capability))
}

/// How long a worker waits for a person to answer a permission dialog.
#[cfg(target_os = "android")]
pub const DIALOG_PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// Worker-thread permission gate: returns settled status immediately, or prompts once and waits up
/// to `patience` for the dialog result. Do not call from the UI or event-loop thread.
///
/// Any non-granted state must fail closed rather than falling back to synthetic/test media.
#[cfg(target_os = "android")]
pub fn ensure(capability: Capability, patience: std::time::Duration) -> PermissionState {
    let state = probe_status(capability);
    if gate(state) != Gate::Ask {
        // Propagate pre-settled OS grants/denials to the manager so `get_permission_status` stays accurate.
        park(capability, state);
        return state;
    }
    if !request_with(capability, false) {
        return probe_status(capability);
    }
    let started = std::time::Instant::now();
    while request_pending(capability) && started.elapsed() < patience {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    probe_status(capability)
}

/// Shows the runtime permission dialog for `capability` if applicable at the current API level,
/// allowing re-prompts when Android reports a rationale. Returns `true` if a request was issued.
#[cfg(target_os = "android")]
pub fn request(capability: Capability) -> bool {
    request_with(capability, true)
}

/// [`request`], with whether a denial may be asked about again (`reask`, see `android_table::may_show_dialog`).
#[cfg(target_os = "android")]
fn request_with(capability: Capability, reask: bool) -> bool {
    let Some(sdk) = sdk_int() else {
        return false;
    };
    let perms = match needs(capability, sdk) {
        Needs::Ask(perms) => perms,
        Needs::NothingToAsk | Needs::NotAPermission => return false,
    };
    // Join any in-flight dialog for this capability.
    if request_pending(capability) {
        return true;
    }
    // Granted already (or the JNI failed), or denied and not to be asked again: no dialog.
    match probe_permissions(capability, perms) {
        Some(probe) if may_show_dialog(probe.state, probe.rationale, reask) => {}
        _ => return false,
    }

    let request_code = next_request_code();
    if let Ok(mut pending) = PENDING_REQUESTS.lock() {
        pending.insert(request_code, capability);
    }
    // Park `Requested` before dispatching so the asynchronous answer always follows in queue order.
    park(capability, PermissionState::Requested);
    if request_permissions(perms, request_code).is_none() {
        // JNI failed -- drop the pending entry and restore the probed state.
        if let Ok(mut pending) = PENDING_REQUESTS.lock() {
            pending.remove(&request_code);
        }
        park(capability, probe_status(capability));
        return false;
    }
    true
}

#[cfg(not(target_os = "android"))]
pub fn handle_event(event: &PermissionDiffEvent) {
    let _ = event;
}

#[cfg(target_os = "android")]
pub fn probe_status(capability: Capability) -> PermissionState {
    let Some(sdk) = sdk_int() else {
        return PermissionState::NotDetermined;
    };
    match needs(capability, sdk) {
        Needs::Ask(perms) => {
            // JNI failure (VM not yet published, etc.) degrades to NotDetermined.
            probe_permissions(capability, perms).map_or(PermissionState::NotDetermined, |probe| probe.state)
        }
        // Install-time permissions need no runtime prompt, except notifications below API 33 where
        // the user may toggle `NotificationManager.areNotificationsEnabled()` in system settings.
        Needs::NothingToAsk => {
            if capability == Capability::Notifications && notifications_switched_off() {
                PermissionState::Denied
            } else {
                PermissionState::Granted(PermissionQuality::Full)
            }
        }
        Needs::NotAPermission => PermissionState::NotDetermined,
    }
}

/// Whether the user turned the app's notifications off in the system settings
/// (`AzulNotifications.areEnabled(activity)`); `false` when the answer cannot be had.
#[cfg(target_os = "android")]
fn notifications_switched_off() -> bool {
    use jni::objects::JValue;

    attach(|env, activity| {
        let helper = crate::desktop::extra::find_app_class(
            env,
            &activity,
            "com/azul/notify/AzulNotifications",
        )?;
        let enabled = env
            .call_static_method(
                &helper,
                "areEnabled",
                "(Landroid/content/Context;)Z",
                &[JValue::Object(&activity)],
            )
            .and_then(|v| v.z());
        match enabled {
            Ok(on) => Some(!on),
            Err(_) => {
                let _ = env.exception_clear();
                None
            }
        }
    })
    .unwrap_or(false)
}

#[cfg(not(target_os = "android"))]
pub fn probe_status(capability: Capability) -> PermissionState {
    let _ = capability;
    PermissionState::NotDetermined
}

/// `Build.VERSION.SDK_INT` of the device: what `android_table::needs` keys on.
#[cfg(target_os = "android")]
fn sdk_int() -> Option<u32> {
    attach(|env, _activity| {
        let sdk = env
            .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")
            .ok()?
            .i()
            .ok()?;
        u32::try_from(sdk).ok()
    })
}

/// Attaches the current thread to the published `JavaVM` and invokes `f` with `JNIEnv` and the
/// `Activity`, returning `None` if unavailable or if `f` returns `None`.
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

/// What a quiet check of a capability's permissions found.
#[cfg(target_os = "android")]
struct Probe {
    /// The state `android_table::state_of_check` makes of it.
    state: PermissionState,
    /// Whether Android would still show its dialog after a denial (`shouldShowRequestPermissionRationale`).
    rationale: bool,
}

/// Queries `checkSelfPermission`, `shouldShowRequestPermissionRationale`, and `AzulPermissions.wasDenied`
/// (to distinguish "never asked" from "don't ask again") without prompting.
#[cfg(target_os = "android")]
fn probe_permissions(capability: Capability, perms: &[&str]) -> Option<Probe> {
    use jni::objects::JValue;

    attach(|env, activity| {
        let mut granted = Vec::with_capacity(perms.len());
        let mut rationale = false;
        let mut denied_before = false;
        let helper = crate::desktop::extra::find_app_class(
            env,
            &activity,
            "com/azul/permission/AzulPermissions",
        );
        for perm in perms {
            let perm_jstr = env.new_string(*perm).ok()?;

            // PackageManager.PERMISSION_GRANTED == 0, PERMISSION_DENIED == -1.
            let check = env
                .call_method(
                    &activity,
                    "checkSelfPermission",
                    "(Ljava/lang/String;)I",
                    &[JValue::Object(&perm_jstr)],
                )
                .ok()?
                .i()
                .ok()?;
            granted.push(check == 0);

            if check != 0 {
                // `shouldShowRequestPermissionRationale` is false both before first ask and after
                // "don't ask again", so `AzulPermissions.wasDenied` disambiguates prior denials.
                rationale |= env
                    .call_method(
                        &activity,
                        "shouldShowRequestPermissionRationale",
                        "(Ljava/lang/String;)Z",
                        &[JValue::Object(&perm_jstr)],
                    )
                    .ok()?
                    .z()
                    .ok()?;
                if let Some(helper) = helper.as_ref() {
                    let remembered = env
                        .call_static_method(
                            helper,
                            "wasDenied",
                            "(Landroid/app/Activity;Ljava/lang/String;)Z",
                            &[JValue::Object(&activity), JValue::Object(&perm_jstr)],
                        )
                        .and_then(|v| v.z());
                    match remembered {
                        Ok(was) => denied_before |= was,
                        Err(_) => {
                            let _ = env.exception_clear();
                        }
                    }
                }
            }
        }
        Some(Probe {
            state: state_of_check(capability, &granted, rationale || denied_before),
            rationale,
        })
    })
}

/// Dispatches `AzulPermissions.request` on the Android UI thread via the activity's class loader
/// (required from native threads for APK classes).
#[cfg(target_os = "android")]
fn request_permissions(perms: &[&str], request_code: i32) -> Option<()> {
    use jni::objects::JValue;

    attach(|env, activity| {
        let helper = crate::desktop::extra::find_app_class(
            env,
            &activity,
            "com/azul/permission/AzulPermissions",
        )?;
        let str_cls = env.find_class("java/lang/String").ok()?;
        let first = env.new_string(*perms.first()?).ok()?;
        let arr = env
            .new_object_array(i32::try_from(perms.len()).ok()?, &str_cls, &first)
            .ok()?;
        for (i, perm) in perms.iter().enumerate() {
            let jstr = env.new_string(*perm).ok()?;
            env.set_object_array_element(&arr, i32::try_from(i).ok()?, &jstr)
                .ok()?;
        }
        let called = env.call_static_method(
            &helper,
            "request",
            "(Landroid/app/Activity;[Ljava/lang/String;I)V",
            &[
                JValue::Object(&activity),
                JValue::Object(&arr),
                JValue::Int(request_code),
            ],
        );
        if called.is_err() {
            // A pending exception aborts the process at the next JNI call.
            let _ = env.exception_clear();
            return None;
        }
        Some(())
    })
}

// JNI inbound: Java -> Rust

/// Handles `AzulActivity.onRequestPermissionsResult` via `AzulPermissions.nativeOnPermissionResult`,
/// maps the request code back to `Capability`, enqueues the result, and wakes the event loop.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_permission_AzulPermissions_nativeOnPermissionResult(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    request_code: jni::sys::jint,
    all_granted: jni::sys::jboolean,
    any_granted: jni::sys::jboolean,
) {
    let capability = match PENDING_REQUESTS.lock() {
        Ok(mut pending) => pending.remove(&(request_code as i32)),
        Err(_) => None,
    };
    let Some(capability) = capability else {
        return;
    };
    park(
        capability,
        state_of_result(capability, all_granted != 0, any_granted != 0),
    );
    crate::desktop::shell2::android::wake_event_loop();
}

/// Handles system-cancelled permission requests (e.g. activity paused or Home pressed) without
/// recording a user denial, re-probing OS state and releasing any waiting [`ensure`] call.
#[cfg(target_os = "android")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_permission_AzulPermissions_nativeOnPermissionCancelled(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    request_code: jni::sys::jint,
) {
    let capability = match PENDING_REQUESTS.lock() {
        Ok(mut pending) => pending.remove(&(request_code as i32)),
        Err(_) => None,
    };
    let Some(capability) = capability else {
        return;
    };
    park(capability, probe_status(capability));
    crate::desktop::shell2::android::wake_event_loop();
}
