//! macOS permission backend.
//!
//! Shares `AVCaptureDevice`, `CLLocationManager`, and `PHPhotoLibrary` probing with
//! iOS (excluding iOS-only `ATTrackingManager`), with macOS-specific behaviors:
//! - TCC database prompts once and caches per responsible process (bundle ID or
//!   host terminal for bare binaries).
//! - Screen capture uses `CGPreflightScreenCaptureAccess` via runtime `dlopen` of
//!   CoreGraphics.
//! - Camera/mic async prompts route through the `objc2`-based `camera::avf_auth`
//!   helper because the `objc` crate lacks block support; classes are resolved with
//!   `Class::get` so unlinked frameworks fall back to `NotDetermined`.

use azul_layout::managers::permission::{
    AsyncPermissionResults, Capability, PermissionDiffEvent, PermissionQuality, PermissionState,
};
#[cfg(target_os = "macos")]
use objc::runtime::{Class, Object};
#[cfg(target_os = "macos")]
use objc::{msg_send, sel, sel_impl};

/// `results` is the app's queue the permission outcomes are parked in.
pub fn handle_event(event: &PermissionDiffEvent, results: &AsyncPermissionResults) {
    match event {
        PermissionDiffEvent::Subscribe { capability, .. } => {
            // Seed the manager with current non-prompting TCC state on Subscribe
            // while skipping `NotDetermined` so unknown probes never regress live state.
            let probed = probe_status(*capability);
            if probed != PermissionState::NotDetermined {
                results.push((*capability, probed));
            }
            match capability {
                Capability::Camera => request_av_capture_access(true, results),
                Capability::Microphone => request_av_capture_access(false, results),
                // The HID backend only checks `IOHIDCheckAccess` during enumeration;
                // an explicit `Subscribe` is where the app requests Input Monitoring access.
                Capability::InputMonitoring => request_input_monitoring(),
                // Geolocation prompts are owned by `extra/geolocation/macos.rs`;
                // ScreenCapture prompts on first capture use; PhotoLibrary is probe-only.
                _ => {}
            }
        }
        // Capture sessions are owned by worker threads and closed on their teardown paths.
        PermissionDiffEvent::Release { .. } | PermissionDiffEvent::Reconfigure { .. } => {}
    }
}

/// Fire-and-forget `requestAccessForMediaType:completionHandler:` for camera (`video == true`)
/// or mic, routed via `objc2`-based [`crate::desktop::extra::camera::avf_auth`] (since the `objc`
/// crate lacks block support). Non-blocking; subsequent `probe_status` polls observe updates.
#[cfg(all(target_os = "macos", feature = "objc2-av-foundation"))]
fn request_av_capture_access(video: bool, results: &AsyncPermissionResults) {
    crate::desktop::extra::camera::avf_auth::request_av_access_nonblocking(video, results);
}

/// Logs when the AVFoundation backend is disabled and lets `probe_status` report state.
#[cfg(not(all(target_os = "macos", feature = "objc2-av-foundation")))]
fn request_av_capture_access(video: bool, _results: &AsyncPermissionResults) {
    crate::plog_warn!(
        "[permission] macos: no AVFoundation request path built in (feature objc2-av-foundation \
         off) — cannot prompt for {} access",
        if video { "camera" } else { "microphone" }
    );
}

#[cfg(target_os = "macos")]
pub fn probe_status(capability: Capability) -> PermissionState {
    match capability {
        Capability::Camera => av_media_status("vide"),
        Capability::Microphone => av_media_status("soun"),
        Capability::Geolocation => cl_status(false),
        Capability::GeolocationBackground => cl_status(true),
        // PHAccessLevel: addOnly = 1, readWrite = 2.
        Capability::PhotoLibrary => ph_status(2),
        Capability::PhotoLibraryWrite => ph_status(1),
        Capability::ScreenCapture => screen_capture_status(),
        Capability::InputMonitoring => input_monitoring_status(),
        // UN's getter is async-only; the notification backend reads it at
        // launch and on activation and keeps the answer.
        Capability::Notifications => crate::desktop::notifications::apple_permission_state(),
        // Everything else here is iOS-only or has no synchronous macOS
        // status getter.
        _ => PermissionState::NotDetermined,
    }
}

/// Probes Input Monitoring via `IOHIDCheckAccess`, keeping `NotDetermined`
/// (`kIOHIDAccessTypeUnknown`) distinct from `Denied` (`kIOHIDAccessTypeDenied`)
/// so callers know whether prompting is still valid.
#[cfg(all(target_os = "macos", feature = "libloading"))]
fn input_monitoring_status() -> PermissionState {
    use crate::desktop::extra::hid::macos::InputMonitoringAccess;
    match crate::desktop::extra::hid::macos::input_monitoring_access() {
        InputMonitoringAccess::Granted => {
            PermissionState::Granted(PermissionQuality::Full)
        }
        InputMonitoringAccess::Denied => PermissionState::Denied,
        InputMonitoringAccess::Unknown => PermissionState::NotDetermined,
    }
}

/// Fallback when the HID `libloading` backend is disabled.
#[cfg(all(target_os = "macos", not(feature = "libloading")))]
fn input_monitoring_status() -> PermissionState {
    PermissionState::NotDetermined
}

/// See [`input_monitoring_status`]; requesting needs the same backend.
#[cfg(all(target_os = "macos", feature = "libloading"))]
fn request_input_monitoring() {
    crate::desktop::extra::hid::macos::request_input_monitoring();
}

#[cfg(all(target_os = "macos", not(feature = "libloading")))]
fn request_input_monitoring() {
    crate::plog_warn!(
        "[permission] macos: no HID backend built in (feature libloading off) - cannot prompt for \
         Input Monitoring"
    );
}

#[cfg(not(target_os = "macos"))]
pub fn probe_status(capability: Capability) -> PermissionState {
    let _ = capability;
    PermissionState::NotDetermined
}

/// Non-panicking class lookup -- returns `None` (-> `NotDetermined`) when the
/// owning framework is not linked, instead of aborting like `class!`.
#[cfg(target_os = "macos")]
fn lookup(name: &str) -> Option<&'static Class> {
    Class::get(name)
}

/// `[NSString stringWithUTF8String: s]`. `s` must be NUL-free (callers pass
/// static ASCII literals). Returns null on failure.
#[cfg(target_os = "macos")]
unsafe fn ns_string(s: &str) -> *mut Object {
    let cls = match lookup("NSString") {
        Some(c) => c,
        None => return core::ptr::null_mut(),
    };
    let cstr = match std::ffi::CString::new(s) {
        Ok(c) => c,
        Err(_) => return core::ptr::null_mut(),
    };
    msg_send![cls, stringWithUTF8String: cstr.as_ptr()]
}

/// `[AVCaptureDevice authorizationStatusForMediaType:]` -> `PermissionState`.
#[cfg(target_os = "macos")]
fn av_media_status(media_four_cc: &str) -> PermissionState {
    let cls = match lookup("AVCaptureDevice") {
        Some(c) => c,
        None => return PermissionState::NotDetermined,
    };
    unsafe {
        let media = ns_string(media_four_cc);
        if media.is_null() {
            return PermissionState::NotDetermined;
        }
        let status: isize = msg_send![cls, authorizationStatusForMediaType: media];
        map_common(status)
    }
}

/// `CLLocationManager.authorizationStatus` (+ `accuracyAuthorization`).
/// `background` capabilities are only satisfied by `authorizedAlways`.
#[cfg(target_os = "macos")]
fn cl_status(background: bool) -> PermissionState {
    let cls = match lookup("CLLocationManager") {
        Some(c) => c,
        None => return PermissionState::NotDetermined,
    };
    unsafe {
        let mgr: *mut Object = msg_send![cls, new];
        if mgr.is_null() {
            return PermissionState::NotDetermined;
        }
        // CLAuthorizationStatus: notDetermined 0, restricted 1, denied 2,
        // authorizedAlways 3, authorizedWhenInUse 4.
        let status: isize = msg_send![mgr, authorizationStatus];
        let result = match status {
            0 => PermissionState::NotDetermined,
            1 => PermissionState::Restricted,
            2 => PermissionState::Denied,
            3 => PermissionState::Granted(cl_quality(mgr)),
            4 => {
                if background {
                    PermissionState::Denied
                } else {
                    PermissionState::Granted(cl_quality(mgr))
                }
            }
            _ => PermissionState::NotDetermined,
        };
        let _: () = msg_send![mgr, release];
        result
    }
}

/// `accuracyAuthorization`: fullAccuracy 0, reducedAccuracy 1 (macOS 11+).
#[cfg(target_os = "macos")]
unsafe fn cl_quality(mgr: *mut Object) -> PermissionQuality {
    let acc: isize = msg_send![mgr, accuracyAuthorization];
    if acc == 1 {
        PermissionQuality::Reduced
    } else {
        PermissionQuality::Full
    }
}

/// `[PHPhotoLibrary authorizationStatusForAccessLevel:]` -> `PermissionState`.
/// `limited` (Selected Photos) maps to `Granted { Reduced }`.
#[cfg(target_os = "macos")]
fn ph_status(access_level: isize) -> PermissionState {
    let cls = match lookup("PHPhotoLibrary") {
        Some(c) => c,
        None => return PermissionState::NotDetermined,
    };
    unsafe {
        // PHAuthorizationStatus: notDetermined 0, restricted 1, denied 2,
        // authorized 3, limited 4.
        let status: isize = msg_send![cls, authorizationStatusForAccessLevel: access_level];
        match status {
            0 => PermissionState::NotDetermined,
            1 => PermissionState::Restricted,
            2 => PermissionState::Denied,
            3 => PermissionState::Granted(PermissionQuality::Full),
            4 => PermissionState::Granted(PermissionQuality::Reduced),
            _ => PermissionState::NotDetermined,
        }
    }
}

/// Calls `CGPreflightScreenCaptureAccess()` (macOS 10.15+) via runtime `dlopen`
/// of CoreGraphics, degrading to `NotDetermined` when unavailable.
///
/// Maps `false` to `NotDetermined` (preserving `could_re_prompt()`) because TCC
/// does not distinguish never-asked from user-denied in this preflight.
#[cfg(all(target_os = "macos", feature = "libloading"))]
fn screen_capture_status() -> PermissionState {
    // Resolved once (probes can run per-frame); the Library is leaked so the
    // cached fn pointer stays valid — CoreGraphics never unloads anyway.
    static PREFLIGHT: std::sync::OnceLock<Option<unsafe extern "C" fn() -> bool>> =
        std::sync::OnceLock::new();
    let preflight = PREFLIGHT.get_or_init(|| unsafe {
        let lib = libloading::Library::new(
            "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics",
        )
        .ok()?;
        let sym: libloading::Symbol<'_, unsafe extern "C" fn() -> bool> =
            lib.get(b"CGPreflightScreenCaptureAccess\0").ok()?;
        let f = *sym;
        std::mem::forget(lib);
        Some(f)
    });
    match preflight {
        Some(f) => {
            if unsafe { f() } {
                PermissionState::Granted(PermissionQuality::Full)
            } else {
                PermissionState::NotDetermined
            }
        }
        None => PermissionState::NotDetermined,
    }
}

/// Fallback when `libloading` is disabled: cannot look up CoreGraphics, returns `NotDetermined`.
#[cfg(all(target_os = "macos", not(feature = "libloading")))]
fn screen_capture_status() -> PermissionState {
    PermissionState::NotDetermined
}

/// The status layout shared by AVAuthorizationStatus: 0 NotDetermined,
/// 1 Restricted, 2 Denied, 3 Authorized.
#[cfg(target_os = "macos")]
fn map_common(status: isize) -> PermissionState {
    match status {
        0 => PermissionState::NotDetermined,
        1 => PermissionState::Restricted,
        2 => PermissionState::Denied,
        3 => PermissionState::Granted(PermissionQuality::Full),
        _ => PermissionState::NotDetermined,
    }
}
