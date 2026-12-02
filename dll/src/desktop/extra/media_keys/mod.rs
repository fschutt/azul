//! Out-of-band media-key transport and now-playing metadata backends.
//!
//! - **Linux**: MPRIS over D-Bus (opt-in via `AppConfig::expose_mpris_media_controls`).
//! - **Android**: `MediaSession` handles both transport callbacks and metadata.
//! - **Windows**: `WM_APPCOMMAND` delivers keys and SMTC (`SystemMediaTransportControls`)
//!   receives metadata (see `windows.rs` for deduplication).
//! - **macOS and iOS**: `MPRemoteCommandCenter` + `MPNowPlayingInfoCenter` (requires
//!   no special permission, gated by the opt-in flag).
//!
//! Both halves share one session via `publish_now_playing` because Linux and macOS
//! only route media keys to an active now-playing session (see `azul_core::media_session`).

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod apple;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;

use azul_layout::managers::{app_services::AppServices, media_keys::MediaKeyQueues};

/// Starts any out-of-band media-key transport supported by this platform.
///
/// `window` is used on Windows where SMTC attaches to a specific window rather
/// than `GetForegroundWindow`. When `exposed` (`AppShared::expose_system_media_controls`)
/// is false, registration is skipped. Callbacks push into `services` (`media_keys`,
/// `raise`), which Android reads via `process_app`.
pub fn ensure_started(
    window: azul_core::window::RawWindowHandle,
    exposed: bool,
    services: &AppServices,
) {
    if !exposed {
        return;
    }
    #[cfg(target_os = "linux")]
    linux::start(registry_id_of(window), &services.media_keys, &services.raise);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    apple::start(&services.media_keys);
    #[cfg(target_os = "windows")]
    windows::start(hwnd_of(window), &services.media_keys);
    #[cfg(target_os = "android")]
    android::start();
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "windows",
        target_os = "android"
    )))]
    let _ = window;
    #[cfg(any(target_os = "android", not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "windows"
    ))))]
    let _ = services;
}

/// Derives the same window identifier as `PlatformWindow::registry_window_id` for raise requests.
#[cfg(target_os = "linux")]
fn registry_id_of(window: azul_core::window::RawWindowHandle) -> u64 {
    use azul_core::window::RawWindowHandle;
    match window {
        RawWindowHandle::Xlib(h) => h.window,
        RawWindowHandle::Wayland(h) => h.surface as usize as u64,
        _ => 0,
    }
}

/// The `HWND` behind a raw window handle, or `0` where there is none.
#[cfg(target_os = "windows")]
fn hwnd_of(window: azul_core::window::RawWindowHandle) -> isize {
    match window {
        azul_core::window::RawWindowHandle::Windows(h) => h.hwnd as isize,
        _ => 0,
    }
}

/// Publishes now-playing metadata to the platform media session.
///
/// Idempotently ensures the session is started when `exposed` is true so metadata
/// published before the first media-key event still creates a session. Platforms
/// without a session API (Windows and mobile stubs) ignore this cleanly.
/// `exposed` matches `AppConfig::expose_system_media_controls` ([`ensure_started`]).
pub fn publish_now_playing(
    info: &azul_core::media_session::NowPlayingInfo,
    window: azul_core::window::RawWindowHandle,
    exposed: bool,
    services: &AppServices,
) {
    if !exposed {
        // Warn once if an app publishes metadata without enabling system media controls.
        static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if WARNED.set(()).is_ok() {
            crate::plog_info!(
                "[media-session] set_now_playing ignored: AppConfig::expose_system_media_controls \
                 is off, so this app is not registered as a media player"
            );
        }
        return;
    }
    ensure_started(window, exposed, services);

    #[cfg(target_os = "linux")]
    linux::publish(info);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    apple::publish(info);
    #[cfg(target_os = "windows")]
    windows::publish(info);
    #[cfg(target_os = "android")]
    android::publish(info);
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "windows",
        target_os = "android"
    )))]
    let _ = info;
}

// Android media keycode mapping lives here rather than in `cfg(target_os = "android")`
// so host unit tests always compile and verify it.

use azul_core::window::VirtualKeyCode;

/// `KeyEvent.KEYCODE_MEDIA_*`, Android's own values.
const KEYCODE_MEDIA_PLAY_PAUSE: i32 = 85;
const KEYCODE_MEDIA_STOP: i32 = 86;
const KEYCODE_MEDIA_NEXT: i32 = 87;
const KEYCODE_MEDIA_PREVIOUS: i32 = 88;
const KEYCODE_MEDIA_PLAY: i32 = 126;
const KEYCODE_MEDIA_PAUSE: i32 = 127;

/// Maps an Android media keycode to the corresponding [`VirtualKeyCode`].
///
/// Both `KEYCODE_MEDIA_PLAY` and `KEYCODE_MEDIA_PAUSE` map to `PlayPause` to match
/// keysyms, `WM_APPCOMMAND`, and SMTC; unrecognized codes return `None`.
pub(crate) fn media_keycode_to_key(keycode: i32) -> Option<VirtualKeyCode> {
    Some(match keycode {
        KEYCODE_MEDIA_PLAY_PAUSE | KEYCODE_MEDIA_PLAY | KEYCODE_MEDIA_PAUSE => {
            VirtualKeyCode::PlayPause
        }
        KEYCODE_MEDIA_STOP => VirtualKeyCode::MediaStop,
        KEYCODE_MEDIA_NEXT => VirtualKeyCode::NextTrack,
        KEYCODE_MEDIA_PREVIOUS => VirtualKeyCode::PrevTrack,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dedicated play and pause keycodes both map to `PlayPause`, matching other
    /// backends; unrelated keycodes return `None`.
    #[test]
    fn the_media_keycodes_map_the_way_every_other_backend_does() {
        assert_eq!(
            media_keycode_to_key(KEYCODE_MEDIA_PLAY_PAUSE),
            Some(VirtualKeyCode::PlayPause)
        );
        assert_eq!(
            media_keycode_to_key(KEYCODE_MEDIA_PLAY),
            Some(VirtualKeyCode::PlayPause)
        );
        assert_eq!(
            media_keycode_to_key(KEYCODE_MEDIA_PAUSE),
            Some(VirtualKeyCode::PlayPause)
        );
        assert_eq!(
            media_keycode_to_key(KEYCODE_MEDIA_STOP),
            Some(VirtualKeyCode::MediaStop)
        );
        assert_eq!(
            media_keycode_to_key(KEYCODE_MEDIA_NEXT),
            Some(VirtualKeyCode::NextTrack)
        );
        assert_eq!(
            media_keycode_to_key(KEYCODE_MEDIA_PREVIOUS),
            Some(VirtualKeyCode::PrevTrack)
        );

        // KEYCODE_A, KEYCODE_HEADSETHOOK and KEYCODE_MEDIA_RECORD: real
        // codes a headset or keyboard sends that this must NOT answer.
        for other in [29, 79, 130, 0, -1] {
            assert_eq!(
                media_keycode_to_key(other),
                None,
                "keycode {other} must not map to a media key"
            );
        }
    }

    /// The constants are ANDROID's, so they are checked against the platform's
    /// documented values rather than against themselves.
    #[test]
    fn the_constants_are_the_android_platform_values() {
        assert_eq!(KEYCODE_MEDIA_PLAY_PAUSE, 85);
        assert_eq!(KEYCODE_MEDIA_STOP, 86);
        assert_eq!(KEYCODE_MEDIA_NEXT, 87);
        assert_eq!(KEYCODE_MEDIA_PREVIOUS, 88);
        assert_eq!(KEYCODE_MEDIA_PLAY, 126);
        assert_eq!(KEYCODE_MEDIA_PAUSE, 127);
    }
}

/// Notifies the platform of a non-linear position jump (`Seeked` signal on MPRIS;
/// SMTC and Apple's command center read the position from the published session).
#[allow(unused_variables)]
pub fn announce_seeked(position_us: i64) {
    #[cfg(target_os = "linux")]
    linux::announce_seeked(position_us);
}

/// Requests or releases exclusive system audio focus.
///
/// Returns `Some(true)` if active, `Some(false)` if refused, or `None` if resolved
/// asynchronously via [`MediaKeyQueues::push_system_audio_change`] (Android). Desktop
/// mixers share output and return `Some(true)` directly; macOS uses `AVAudioSession`
/// like iOS and falls back to `Some(true)` when AVFAudio is unavailable.
#[allow(unused_variables)]
pub fn set_system_audio_takeover(active: bool, queues: &MediaKeyQueues) -> Option<bool> {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        return apple::set_system_audio_takeover(active, queues);
    }
    #[cfg(target_os = "android")]
    {
        return android::set_system_audio_takeover(active);
    }
    #[allow(unreachable_code)]
    Some(true)
}
