//! Shared AVFoundation / TCC authorization gate for capture backends.
//!
//! Unsigned or non-bundled binaries never trigger `requestAccessForMediaType:` on their own, so
//! `startRunning` silently produces black frames or silence when unauthorized. Camera and mic
//! initialization call [`ensure_av_access`], and the macOS permission backend calls
//! [`request_av_access_nonblocking`]. On macOS, TCC grants attach to the responsible process (such
//! as the launching terminal app).

use std::{sync::mpsc, time::Duration};

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVCaptureDevice, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo};

/// `AVAuthorizationStatus` raw values (`AVCaptureDevice.h`).
/// NotDetermined (0) is the catch-all `_` arm in the matches below.
const STATUS_RESTRICTED: isize = 1;
const STATUS_DENIED: isize = 2;
const STATUS_AUTHORIZED: isize = 3;

/// Returns whether the device has video (`video = true`) or audio capture hardware without
/// prompting or starting a session (Simulators report capability without a camera).
pub fn has_capture_device(video: bool) -> bool {
    // SAFETY: the media-type constants are process-lifetime NSStrings; the lookup starts nothing and asks nothing.
    let media = unsafe {
        if video {
            AVMediaTypeVideo
        } else {
            AVMediaTypeAudio
        }
    };
    let Some(media) = media else {
        return false;
    };
    unsafe { AVCaptureDevice::defaultDeviceWithMediaType(media) }.is_some()
}

/// Human label for a media type ("camera" / "microphone") for log lines.
fn media_label(media: &AVMediaType) -> &'static str {
    // AVMediaType is an NSString four-cc: "vide" / "soun".
    if media.to_string() == "soun" {
        "microphone"
    } else {
        "camera"
    }
}

/// The `Info.plist` purpose string behind a media label ("camera" / "microphone").
fn purpose_key(label: &str) -> &'static str {
    use crate::desktop::extra::info_plist::keys;
    if label == "microphone" {
        keys::MICROPHONE
    } else {
        keys::CAMERA
    }
}

/// Check (and if undetermined, request) TCC access for `media`, returning `true` when capture may proceed.
///
/// - `Authorized`: returns `true`.
/// - `Denied` / `Restricted`: logs remediation steps and returns `false`.
/// - `NotDetermined`: calls `requestAccessForMediaType:completionHandler:` and blocks up to 60s
///   (safe on dedicated capture worker threads). Returns `true` on timeout so capture can still proceed.
pub fn ensure_av_access(media: &AVMediaType) -> bool {
    let label = media_label(media);
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) };
    match status.0 {
        STATUS_AUTHORIZED => true,
        STATUS_DENIED | STATUS_RESTRICTED => {
            let state = if status.0 == STATUS_DENIED {
                "denied"
            } else {
                "restricted (MDM / parental controls)"
            };
            crate::plog_warn!(
                "[avf_auth] {} access is {} — capture would only produce black/silent samples. On \
                 macOS the grant is per responsible process (the terminal app when launched from \
                 a terminal); enable it under System Settings → Privacy & Security → {}.",
                label,
                state,
                if label == "camera" {
                    "Camera"
                } else {
                    "Microphone"
                }
            );
            false
        }
        // STATUS_NOT_DETERMINED (or an unknown future value).
        _ => {
            // A bundle missing its usage-description key is terminated by TCC on request; report the missing key instead.
            let key = purpose_key(label);
            if crate::desktop::extra::info_plist::request_would_stop_the_process(key) {
                crate::plog_error!(
                    "[avf_auth] {}",
                    crate::desktop::extra::info_plist::missing_key_message(
                        &format!("The {label} permission request"),
                        key
                    )
                );
                return false;
            }
            crate::plog_info!(
                "[avf_auth] {} access not determined — requesting (OS prompt)…",
                label
            );
            let (tx, rx) = mpsc::channel::<bool>();
            let handler = RcBlock::new(move |granted: Bool| {
                let _ = tx.send(granted.as_bool());
            });
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &handler);
            }
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(true) => {
                    crate::plog_info!("[avf_auth] {} access granted by user", label);
                    true
                }
                Ok(false) => {
                    crate::plog_warn!(
                        "[avf_auth] {} access denied by user — capture backend will report \
                         failure (widget keeps its test pattern)",
                        label
                    );
                    false
                }
                Err(_) => {
                    // No answer within 60 s (prompt still up, or the request
                    // path didn't fire at all). Let the session try anyway —
                    // never make things worse.
                    crate::plog_warn!(
                        "[avf_auth] {} access request unanswered after 60s — proceeding \
                         optimistically",
                        label
                    );
                    true
                }
            }
        }
    }
}

/// [`ensure_av_access`] for the camera, returning `true` if `AVMediaTypeVideo` is unavailable.
pub fn ensure_camera_access() -> bool {
    match unsafe { AVMediaTypeVideo } {
        Some(m) => ensure_av_access(m),
        None => true,
    }
}

/// [`ensure_av_access`] for the microphone, returning `true` if `AVMediaTypeAudio` is unavailable.
pub fn ensure_mic_access() -> bool {
    match unsafe { AVMediaTypeAudio } {
        Some(m) => ensure_av_access(m),
        None => true,
    }
}

/// Non-blocking TCC access request for the permission manager (`extra/permission/macos.rs`).
/// Logs already-determined states or dispatches `requestAccessForMediaType:completionHandler:`.
pub fn request_av_access_nonblocking(
    video: bool,
    results: &azul_layout::managers::permission::AsyncPermissionResults,
) {
    let media = match unsafe {
        if video {
            AVMediaTypeVideo
        } else {
            AVMediaTypeAudio
        }
    } {
        Some(m) => m,
        None => return,
    };
    let label = media_label(media);
    // Push every outcome to `results` so the capability pump updates `PermissionManager` on the
    // next event pass and emits `PermissionChanged`.
    use azul_layout::managers::permission::{Capability, PermissionQuality, PermissionState};
    let capability = if video {
        Capability::Camera
    } else {
        Capability::Microphone
    };
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) };
    match status.0 {
        STATUS_AUTHORIZED => {
            crate::plog_info!("[avf_auth] {} access already granted", label);
            results.push((
                capability,
                PermissionState::Granted(PermissionQuality::Full),
            ));
        }
        STATUS_DENIED | STATUS_RESTRICTED => {
            crate::plog_warn!(
                "[avf_auth] {} access denied/restricted — re-prompting is not possible; grant it \
                 under System Settings → Privacy & Security (the grant is keyed to the \
                 responsible process, e.g. the terminal app when launched from a terminal)",
                label
            );
            results.push((
                capability,
                if status.0 == STATUS_RESTRICTED {
                    PermissionState::Restricted
                } else {
                    PermissionState::Denied
                },
            ));
        }
        _ => {
            // Not asked: a bundle without the purpose string is stopped by the system at the
            // request. The capability reads `Restricted` (unavailable) with the reason logged.
            let key = purpose_key(label);
            if crate::desktop::extra::info_plist::request_would_stop_the_process(key) {
                crate::plog_error!(
                    "[avf_auth] {}",
                    crate::desktop::extra::info_plist::missing_key_message(
                        &format!("The {label} permission request"),
                        key
                    )
                );
                results.push((capability, PermissionState::Restricted));
                return;
            }
            crate::plog_info!("[avf_auth] requesting {} access (async, OS prompt)…", label);
            results.push((capability, PermissionState::Requested));
            let results = results.clone();
            let handler = RcBlock::new(move |granted: Bool| {
                // Runs on a TCC dispatch-queue thread; `results` hands the outcome back to the event pump.
                let state = if granted.as_bool() {
                    crate::plog_info!("[avf_auth] async request: access granted");
                    PermissionState::Granted(PermissionQuality::Full)
                } else {
                    crate::plog_warn!("[avf_auth] async request: access denied by user");
                    PermissionState::Denied
                };
                results.push((capability, state));
            });
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &handler);
            }
        }
    }
}
