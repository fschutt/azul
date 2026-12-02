//! Screen-capture backends for `ScreenCaptureWidget` (used by `azul-screenshare`).
//!
//! Registers a per-OS [`CaptureVTable`] via `register_screen_backend` so the widget reads live
//! frames instead of falling back to its test pattern:
//! - Linux: `xdg-desktop-portal` ScreenCast + PipeWire (`libpipewire-0.3.so.0` loaded via dlopen).
//! - macOS: ScreenCaptureKit loaded at runtime (macOS 12.3+; older versions use the test pattern).
//! - Windows: DXGI Desktop Duplication (`dxgi.dll` / `d3d11.dll` loaded at runtime).

#[cfg(target_os = "linux")]
mod dmabuf;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(all(target_os = "macos", feature = "objc2-av-foundation"))]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Idempotently register the platform screen-capture backend. Called by `App::run` with the
/// other backends (`extra::ensure_platform_backends`), before the first window.
pub fn ensure_screen_backend() {
    #[cfg(target_os = "linux")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!(
                "[screencap] registering xdg-desktop-portal ScreenCast + PipeWire backend"
            );
            azul_layout::widgets::capture_common::register_screen_backend(
                azul_layout::widgets::capture_common::CaptureVTable {
                    open: linux::open,
                    read: linux::read,
                    close: linux::close,
                    reconfigure: None,
                },
            );
        });
    }
    #[cfg(all(target_os = "macos", feature = "objc2-av-foundation"))]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!(
                "[screencap] registering ScreenCaptureKit backend (runtime-loaded, macOS 12.3+)"
            );
            azul_layout::widgets::capture_common::register_screen_backend(
                azul_layout::widgets::capture_common::CaptureVTable {
                    open: macos::open,
                    read: macos::read,
                    close: macos::close,
                    reconfigure: Some(macos::reconfigure),
                },
            );
        });
    }
    #[cfg(target_os = "windows")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!("[screencap] registering DXGI desktop duplication backend");
            azul_layout::widgets::capture_common::register_screen_backend(
                azul_layout::widgets::capture_common::CaptureVTable {
                    open: windows::open,
                    read: windows::read,
                    close: windows::close,
                    reconfigure: None,
                },
            );
        });
    }
}
