//! Process-wide application identity shared across desktop shells and OS services.
//!
//! [`current`] resolves the identity once via `AppIdentity::resolve` in priority order:
//! platform-declared ID (macOS/iOS `CFBundleIdentifier`, Flatpak `FLATPAK_ID`, Android package),
//! `AppConfig::app_id` ([`declare`]), then the executable name.
//!
//! Consumers read platform-specific views of `azul_layout::managers::notification::wire::AppIdentity`:
//! - Windows toasts: `windows_aumid()` (HKCU AUMID and COM activator key) and `display_name()`
//! - Freedesktop notifications / Wayland / X11: `desktop_entry()` and `display_name()`
//! - `azul-doc bundle macos`: `apple_bundle_id()` (default `CFBundleIdentifier` unless overridden)

use std::sync::OnceLock;

use azul_layout::managers::notification::wire::{AppIdentity, PlatformAppId};

/// The app's own id (`AppConfig::app_id`), as [`declare`] received it.
static DECLARED: OnceLock<String> = OnceLock::new();
/// The identity, resolved at the first [`current`] call.
static IDENTITY: OnceLock<AppIdentity> = OnceLock::new();

/// Declares `AppConfig::app_id` (empty means unset). Called by `App::create`.
///
/// Resolves the process identity immediately and warns if it conflicts with the platform
/// declaration or if a later `App` tries to declare a different ID.
pub fn declare(app_id: &str) {
    let app_id = app_id.trim();
    if app_id.is_empty() {
        return;
    }
    if let Err(rejected) = DECLARED.set(app_id.to_string()) {
        let first = DECLARED.get().map_or("", String::as_str);
        if first != rejected {
            crate::plog_warn!(
                "[azul] AppConfig::app_id {rejected:?} ignored: this process already declared \
                 {first:?}, and an app keeps one identity for its whole run"
            );
        }
        return;
    }
    if let Some(identity) = IDENTITY.get() {
        crate::plog_warn!(
            "[azul] AppConfig::app_id {app_id:?} ignored: the app's identity was read before the \
             App was created and stays {:?} for this run",
            identity.id
        );
        return;
    }
    let _ = current();
}

/// This process's identity, read once.
#[must_use]
pub fn current() -> &'static AppIdentity {
    IDENTITY.get_or_init(|| {
        let exe = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let app_id = DECLARED.get().map_or("", String::as_str);
        let platform = platform_app_id();
        let resolved = AppIdentity::resolve(app_id, platform.as_ref(), &exe);
        if let Some(warning) = &resolved.warning {
            crate::plog_warn!("[azul] {warning}");
        }
        resolved.identity
    })
}

/// The bundle's `CFBundleIdentifier` - only when the process runs from a
/// `.app` (an unbundled binary's main bundle is its directory, whose
/// identifier nobody chose).
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn platform_app_id() -> Option<PlatformAppId> {
    crate::desktop::notifications::apple_bundle_id().map(PlatformAppId::AppleBundle)
}

/// Inside a Flatpak sandbox, `FLATPAK_ID`: the id the portal attributes
/// notifications to and the `.desktop` file is named after.
#[cfg(all(target_os = "linux", not(target_arch = "wasm32")))]
fn platform_app_id() -> Option<PlatformAppId> {
    std::env::var("FLATPAK_ID")
        .ok()
        .filter(|id| !id.trim().is_empty())
        .map(PlatformAppId::Flatpak)
}

/// Android package name from `/proc/self/cmdline` (`current_exe` points to `app_process`).
///
/// Secondary processes use `<package>:<name>`, so this strips the suffix at `:`.
#[cfg(target_os = "android")]
fn platform_app_id() -> Option<PlatformAppId> {
    let cmdline = std::fs::read("/proc/self/cmdline").ok()?;
    let first = cmdline.split(|b| *b == 0).next()?;
    let name = String::from_utf8_lossy(first);
    let package = name.split(':').next().unwrap_or("").trim();
    (!package.is_empty()).then(|| PlatformAppId::AndroidPackage(package.to_string()))
}

/// Returns `None` on Windows (unpackaged executables have no platform-declared ID) and other targets.
#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    all(target_os = "linux", not(target_arch = "wasm32"))
)))]
fn platform_app_id() -> Option<PlatformAppId> {
    None
}
