//! Platform dispatcher for permission requests.
//!
//! Consumes `PermissionDiffEvent`s emitted by `azul_layout::managers::permission::PermissionManager`
//! and routes `Subscribe`, `Release`, and `Reconfigure` actions to the per-platform backend
//! (iOS/macOS framework prompts, Android JNI, Linux xdg-desktop-portal, Windows ConsentStore).

use azul_layout::managers::permission::{
    AsyncPermissionResults, Capability, PermissionDiffEvent, PermissionState,
};

#[cfg(target_os = "android")]
pub mod android;
/// Which Android permissions a capability needs by API level, and what the answers mean: pure, so it is
/// compiled (and tested) on every host.
pub mod android_table;
#[cfg(target_os = "ios")]
pub mod ios;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

/// Translates layout `PermissionDiffEvent`s into native subscribe/release calls once per frame.
///
/// Backends running asynchronously enqueue results into `results` (`AppServices::permission`);
/// Android reads `process_app` directly since its JNI callback has no context parameter.
pub fn apply_diff_events(events: &[PermissionDiffEvent], results: &AsyncPermissionResults) {
    if events.is_empty() {
        return;
    }
    for event in events {
        #[cfg(target_os = "ios")]
        ios::handle_event(event);
        #[cfg(target_os = "android")]
        android::handle_event(event);
        #[cfg(target_os = "macos")]
        macos::handle_event(event, results);
        #[cfg(target_os = "linux")]
        linux::handle_event(event, results);
        #[cfg(target_os = "windows")]
        windows::handle_event(event, results);
        // Other targets (wasm32, BSDs, …) silently no-op — these will get
        // their own arm if/when the framework grows a backend for them.
        #[cfg(not(any(
            target_os = "ios",
            target_os = "android",
            target_os = "macos",
            target_os = "linux",
            target_os = "windows",
        )))]
        {
            let _ = event;
        }
        #[cfg(any(target_os = "ios", target_os = "android"))]
        let _ = results;
    }
}

/// Synchronous status probe for `capability` without prompting (`CallbackInfo::get_permission_status`).
///
/// Unsupported targets return `PermissionState::NotDetermined`.
pub fn probe_status(capability: Capability) -> PermissionState {
    #[cfg(target_os = "ios")]
    return ios::probe_status(capability);
    #[cfg(target_os = "android")]
    return android::probe_status(capability);
    #[cfg(target_os = "macos")]
    return macos::probe_status(capability);
    #[cfg(target_os = "linux")]
    return linux::probe_status(capability);
    #[cfg(target_os = "windows")]
    return windows::probe_status(capability);
    #[cfg(not(any(
        target_os = "ios",
        target_os = "android",
        target_os = "macos",
        target_os = "linux",
        target_os = "windows",
    )))]
    {
        let _ = capability;
        PermissionState::NotDetermined
    }
}
