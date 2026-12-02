//! Platform dispatcher for geolocation subscriptions (`Subscribe`, `Release`, `Reconfigure`).
//!
//! Consumes `GeolocationDiffEvent`s queued by `azul_layout::managers::geolocation::GeolocationManager`
//! and routes them to each platform backend (currently stubbed as no-ops across all targets).

use azul_layout::managers::geolocation::{GeolocationDiffEvent, LocationFix};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "ios")]
pub mod ios;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

/// Dispatches `GeolocationDiffEvent`s from the layout pass to native subscribe, release,
/// and reconfigure calls (invoked from `regenerate_layout`).
///
/// Desktop backends receive `services` directly; iOS, macOS, and Android read it from `process_app`.
pub fn apply_diff_events(
    events: &[GeolocationDiffEvent],
    services: &azul_layout::managers::app_services::AppServices,
) {
    if events.is_empty() {
        return;
    }
    for event in events {
        #[cfg(target_os = "ios")]
        ios::handle_event(event);
        #[cfg(target_os = "android")]
        android::handle_event(event);
        #[cfg(target_os = "macos")]
        macos::handle_event(event);
        #[cfg(target_os = "linux")]
        linux::handle_event(event, services);
        #[cfg(target_os = "windows")]
        windows::handle_event(event, services);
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
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let _ = services;
}

/// Probes the platform cache for the most recently observed fix.
///
/// Currently returns `None` on all platforms; callers read fixes stored in `GeolocationManager`.
pub fn probe_last_fix() -> Option<LocationFix> {
    None
}
