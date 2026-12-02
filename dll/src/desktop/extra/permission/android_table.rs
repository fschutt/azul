//! Pure API-level lookup tables mapping capabilities to Android runtime permissions (JNI lives in `android.rs`).
//!
//! - Location: requests both `ACCESS_FINE_LOCATION` and `ACCESS_COARSE_LOCATION` together (Android 12+
//!   may ignore fine-only requests); approximate-only grants map to `Granted(Reduced)`.
//! - Background location: separate request on API 29+; included with foreground below API 29.
//! - Notifications: `POST_NOTIFICATIONS` on API 33+; install-time (`NothingToAsk`) below API 33.
//! - Photos: `READ_MEDIA_IMAGES` on API 33+; `READ_EXTERNAL_STORAGE` below API 33.
//! - Bluetooth: `BLUETOOTH_CONNECT` on API 31+; install-time below API 31.
//! - Nearby Wi-Fi: `NEARBY_WIFI_DEVICES` on API 33+; `ACCESS_FINE_LOCATION` below API 33.

use azul_layout::managers::permission::{Capability, PermissionQuality, PermissionState};

/// Required Android permission action at a given API level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// Install-time permission or unnecessary at this API level; capability is usable immediately.
    NothingToAsk,
    /// Runtime permissions to request together in a single prompt.
    Ask(&'static [&'static str]),
    /// Not a runtime permission of Android (a consent dialog, a concept of another platform).
    NotAPermission,
}

/// What `capability` needs on a device running API level `sdk_int`.
#[must_use]
pub fn needs(capability: Capability, sdk_int: u32) -> Needs {
    use Capability::*;
    match capability {
        Camera => Needs::Ask(&["android.permission.CAMERA"]),
        Microphone => Needs::Ask(&["android.permission.RECORD_AUDIO"]),
        Geolocation => Needs::Ask(&[
            "android.permission.ACCESS_FINE_LOCATION",
            "android.permission.ACCESS_COARSE_LOCATION",
        ]),
        GeolocationBackground => {
            if sdk_int >= 29 {
                Needs::Ask(&["android.permission.ACCESS_BACKGROUND_LOCATION"])
            } else {
                Needs::NothingToAsk
            }
        }
        PhotoLibrary => {
            if sdk_int >= 33 {
                Needs::Ask(&["android.permission.READ_MEDIA_IMAGES"])
            } else {
                Needs::Ask(&["android.permission.READ_EXTERNAL_STORAGE"])
            }
        }
        Contacts => Needs::Ask(&["android.permission.READ_CONTACTS"]),
        // Android folds reminders into the calendar permission.
        Calendars | Reminders => Needs::Ask(&["android.permission.READ_CALENDAR"]),
        Notifications => {
            if sdk_int >= 33 {
                Needs::Ask(&["android.permission.POST_NOTIFICATIONS"])
            } else {
                Needs::NothingToAsk
            }
        }
        Bluetooth => {
            if sdk_int >= 31 {
                Needs::Ask(&["android.permission.BLUETOOTH_CONNECT"])
            } else {
                Needs::NothingToAsk
            }
        }
        NearbyWifi => {
            if sdk_int >= 33 {
                Needs::Ask(&["android.permission.NEARBY_WIFI_DEVICES"])
            } else {
                Needs::Ask(&["android.permission.ACCESS_FINE_LOCATION"])
            }
        }
        // USE_BIOMETRIC is a normal (install-time) permission; whether a finger is enrolled is the
        // biometric module's question, not a permission's.
        Biometric => Needs::NothingToAsk,
        // Scoped storage needs no runtime permission to ADD media; the motion sensors need none;
        // ScreenCapture is a MediaProjection consent dialog; the rest are concepts of other platforms
        // (and `InputMonitoring` is macOS's TCC gate: Android exposes no raw HID at all).
        PhotoLibraryWrite
        | ScreenCapture
        | Motion
        | BluetoothBackground
        | LocalNetwork
        | AppTrackingTransparency
        | InputMonitoring => Needs::NotAPermission,
    }
}

/// Maps `checkSelfPermission` results (in requested permission order) and
/// `shouldShowRequestPermissionRationale` to `PermissionState`.
#[must_use]
pub fn state_of_check(capability: Capability, granted: &[bool], rationale: bool) -> PermissionState {
    if !granted.is_empty() && granted.iter().all(|g| *g) {
        return PermissionState::Granted(PermissionQuality::Full);
    }
    // Approximate location only: the second permission of the pair without the first.
    if capability == Capability::Geolocation && granted.len() == 2 && granted[1] && !granted[0] {
        return PermissionState::Granted(PermissionQuality::Reduced);
    }
    if rationale {
        PermissionState::Denied
    } else {
        // A fresh install and "don't ask again" both read false: asking learns which it was.
        PermissionState::NotDetermined
    }
}

/// Returns whether a permission dialog may be shown for `state`.
///
/// Diff-driven probes (`reask == false`) prompt once while `NotDetermined`; explicit user
/// actions (`reask == true`) may prompt again after an initial denial while `rationale` is true
/// (after "don't ask again" / double-denial, Android stops showing dialogs).
#[must_use]
pub fn may_show_dialog(state: PermissionState, rationale: bool, reask: bool) -> bool {
    match state {
        PermissionState::NotDetermined => true,
        PermissionState::Denied => reask && rationale,
        _ => false,
    }
}

/// Initial action for a worker thread requiring a capability (camera, microphone, speech recognizer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Granted: proceed.
    Go,
    /// Not decided yet (or prompt active): request permission once and await the result.
    Ask,
    /// Refused, by the user or by a policy: stop, and never ask again from here. The app tells the user and offers
    /// the settings; the worker does not open the device and does not stand in for it with a test pattern.
    Stop,
}

/// The [`Gate`] for the state the quiet probe reports.
#[must_use]
pub const fn gate(state: PermissionState) -> Gate {
    match state {
        PermissionState::Granted(_) | PermissionState::EphemeralGranted(_) => Gate::Go,
        PermissionState::Denied | PermissionState::Restricted => Gate::Stop,
        PermissionState::NotDetermined | PermissionState::Requested => Gate::Ask,
    }
}

/// Maps a permission-request response to `PermissionState`, returning `Granted(Reduced)` when
/// only approximate location was granted.
#[must_use]
pub fn state_of_result(capability: Capability, all_granted: bool, any_granted: bool) -> PermissionState {
    if all_granted {
        PermissionState::Granted(PermissionQuality::Full)
    } else if any_granted && capability == Capability::Geolocation {
        PermissionState::Granted(PermissionQuality::Reduced)
    } else {
        PermissionState::Denied
    }
}

#[cfg(test)]
#[path = "android_table_test.rs"]
mod tests;
