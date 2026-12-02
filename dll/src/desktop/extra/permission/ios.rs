//! iOS permission backend (iOS 14+ baseline).
//!
//! - Request path (`request`): called after a user gesture for `NotDetermined` capabilities one
//!   at a time (`AVCaptureDevice` for camera/mic, `CLLocationManager` for location,
//!   `UNUserNotificationCenter` for notifications). Backends validate required `Info.plist` usage
//!   keys beforehand to avoid iOS `SIGABRT`; capabilities triggered only on first use are logged.
//! - Probe path (`probe_status`): queries synchronous Objective-C status getters without prompting,
//!   using `Class::get` so unlinked frameworks degrade cleanly to `NotDetermined`.

use azul_layout::managers::permission::{
    Capability, PermissionDiffEvent, PermissionQuality, PermissionState,
};
use objc::{
    msg_send,
    runtime::{Class, Object},
    sel, sel_impl,
};

/// Handles permission manager diff events for a single undecided capability after a user gesture.
/// Location is requested by the geolocation backend's own `Subscribe`, and `Release` is a no-op.
pub fn handle_event(event: &PermissionDiffEvent) {
    if let PermissionDiffEvent::Subscribe { capability, .. } = event {
        match capability {
            Capability::Geolocation | Capability::GeolocationBackground => {}
            other => request(*other),
        }
    }
}

/// Prompts the system for `capability` on the main thread after a user gesture and posts the
/// response to `AppServices::permission`.
pub fn request(capability: Capability) {
    let Some(services) = crate::desktop::process_app::services() else {
        return;
    };
    match capability {
        #[cfg(feature = "objc2-av-foundation")]
        Capability::Camera => {
            crate::desktop::extra::camera::avf_auth::request_av_access_nonblocking(true, &services.permission);
        }
        #[cfg(feature = "objc2-av-foundation")]
        Capability::Microphone => {
            crate::desktop::extra::camera::avf_auth::request_av_access_nonblocking(false, &services.permission);
        }
        Capability::Geolocation => crate::desktop::extra::geolocation::ios::request_authorization(false),
        Capability::GeolocationBackground => crate::desktop::extra::geolocation::ios::request_authorization(true),
        Capability::Notifications => crate::desktop::notifications::request_permission(),
        other => {
            crate::plog_info!(
                "[permission] ios: {:?} has no request of its own (see extra/permission/ios.rs); it is asked by its first use",
                other
            );
        }
    }
}

pub fn probe_status(capability: Capability) -> PermissionState {
    match capability {
        // AVCaptureDevice gates camera and microphone separately, keyed by
        // the AVMediaType NSString (whose values are the FourCCs "vide" /
        // "soun").
        Capability::Camera => av_media_status("vide"),
        Capability::Microphone => av_media_status("soun"),
        Capability::Geolocation => cl_status(false),
        Capability::GeolocationBackground => cl_status(true),
        // PHAccessLevel: addOnly = 1, readWrite = 2.
        Capability::PhotoLibrary => ph_status(2),
        Capability::PhotoLibraryWrite => ph_status(1),
        Capability::AppTrackingTransparency => att_status(),
        // UN's getter is async-only; the notification backend reads it at
        // launch (did_finish_launching) and keeps the answer.
        Capability::Notifications => crate::desktop::notifications::apple_permission_state(),
        // Capabilities with async-only or per-framework status APIs (Motion, Contacts, Calendars,
        // Reminders, Bluetooth*, NearbyWifi, LocalNetwork, Biometric, ScreenCapture) stay NotDetermined.
        _ => PermissionState::NotDetermined,
    }
}

/// Non-panicking class lookup returning `None` (`NotDetermined`) when a framework is not linked.
fn lookup(name: &str) -> Option<&'static Class> {
    Class::get(name)
}

/// `[NSString stringWithUTF8String: s]`. `s` must be NUL-free (callers pass
/// static ASCII literals). Returns null on failure.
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

/// Queries `[AVCaptureDevice authorizationStatusForMediaType:]` as `PermissionState`.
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

/// Queries `CLLocationManager.authorizationStatus` (class method, avoiding per-probe allocation)
/// and `accuracyAuthorization` on grant (iOS 14+). Background requires `authorizedAlways`.
fn cl_status(background: bool) -> PermissionState {
    let cls = match lookup("CLLocationManager") {
        Some(c) => c,
        None => return PermissionState::NotDetermined,
    };
    unsafe {
        // CLAuthorizationStatus: notDetermined 0, restricted 1, denied 2,
        // authorizedAlways 3, authorizedWhenInUse 4.
        let status: isize = msg_send![cls, authorizationStatus];
        match status {
            0 => PermissionState::NotDetermined,
            1 => PermissionState::Restricted,
            2 => PermissionState::Denied,
            3 => PermissionState::Granted(cl_quality(cls)),
            4 => {
                if background {
                    // When-in-use cannot satisfy a background subscription, and it is not a refusal either: the
                    // app may still ask for the upgrade to Always (once). `Denied` read as final.
                    PermissionState::NotDetermined
                } else {
                    PermissionState::Granted(cl_quality(cls))
                }
            }
            _ => PermissionState::NotDetermined,
        }
    }
}

/// `accuracyAuthorization`: fullAccuracy 0, reducedAccuracy 1 (iOS 14+): an instance property, read from a manager made
/// for the question and released.
unsafe fn cl_quality(cls: &Class) -> PermissionQuality {
    let mgr: *mut Object = msg_send![cls, new];
    if mgr.is_null() {
        return PermissionQuality::Full;
    }
    let acc: isize = msg_send![mgr, accuracyAuthorization];
    let _: () = msg_send![mgr, release];
    if acc == 1 {
        PermissionQuality::Reduced
    } else {
        PermissionQuality::Full
    }
}

/// Queries `[PHPhotoLibrary authorizationStatusForAccessLevel:]` (`limited` maps to `Reduced`).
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

/// Queries `[ATTrackingManager trackingAuthorizationStatus]` as `PermissionState`.
fn att_status() -> PermissionState {
    let cls = match lookup("ATTrackingManager") {
        Some(c) => c,
        None => return PermissionState::NotDetermined,
    };
    unsafe {
        let status: isize = msg_send![cls, trackingAuthorizationStatus];
        map_common(status)
    }
}

/// The status layout shared by AVAuthorizationStatus and
/// ATTrackingManagerAuthorizationStatus: 0 NotDetermined, 1 Restricted,
/// 2 Denied, 3 Authorized.
fn map_common(status: isize) -> PermissionState {
    match status {
        0 => PermissionState::NotDetermined,
        1 => PermissionState::Restricted,
        2 => PermissionState::Denied,
        3 => PermissionState::Granted(PermissionQuality::Full),
        _ => PermissionState::NotDetermined,
    }
}
