//! Platform-agnostic windowing system abstraction (`shell2`).
//!
//! Uses runtime dynamic loading on Linux and Windows, per-window CPU/GPU
//! compositor selection, and platform backends under `common/`, `macos/`,
//! `windows/`, `linux/{x11,wayland}/`, `android/`, `ios/`, and `headless/`.
//!
//! Environment variables:
//! - `AZ_BACKEND`: rendering backend (`"cpu"` default, `"gpu"`, `"auto"`, `"headless"`).
//! - `AZ_WINDOW`: Linux windowing backend (`"x11"`, `"wayland"`, `"auto"`; legacy
//!   `AZ_BACKEND=x11|wayland`). On macOS with `x11-macos`, `"x11"` selects XQuartz
//!   (see `common::x11_host`).

pub mod common;

// Platform-specific modules
#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "ios")]
pub mod ios;
/// Linux: X11 + Wayland. `az_x11` is enabled on Linux, or on macOS with `x11-macos`
/// (built without Wayland or Linux desktop integrations so X11 runs against XQuartz).
#[cfg(az_x11)]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

// The parts of the Android shell that need no Android (present planning, lifecycle, metrics, the
// UI-thread queues): compiled on every host so they are tested where the tests run.
pub mod android_core;
// Always available — headless window (no native window, CPU rendering)
pub mod headless;
// Main event loop implementation
pub mod run;
// How each backend takes a closing window down, pinned in the source of the
// backends a test binary on one host cannot run.
#[cfg(test)]
mod window_teardown_invariants;
// The same for the iOS shell, which a test binary on one host cannot compile: what a phone app dies
// of or silently loses its input to, pinned in the source.
#[cfg(test)]
mod ios_shell_invariants;
// Source invariants for the iOS GPU path (OpenGLES.framework dlopen, UIKit lifecycle, CPU fallback isolation).
#[cfg(test)]
mod ios_gpu_invariants;
// And the frame report: every shell that rasters a frame on the CPU puts it on the window's report, which the e2e counters read.
#[cfg(test)]
mod frame_report_invariants;
// And the VirtualView drain: the phone shells re-invoke views whose content arrived later (a map's tiles) before they raster a CPU frame.
#[cfg(test)]
mod virtual_view_drain_invariants;
// And what the shells ask the window to rebuild: not a thread's start, not a wake-up (the app's whole layout() runs for each).
#[cfg(test)]
mod regeneration_invariants;
// And the log: no shell writes typed letters into it, they can be those of a password.
#[cfg(test)]
mod typed_text_log_invariants;

// Re-export common types
pub use common::{
    check_gpu_blacklist, AzBackend, CompositorMode, CpuCompositor, GpuCheckResult, GpuInfo,
    RenderContext, WindowError,
};
// Re-export run function
pub use run::run;
#[cfg(target_os = "macos")]
pub use run::run_tray_only;

// Platform-specific window type selection
cfg_if::cfg_if! {
    if #[cfg(target_os = "macos")] {
        pub use macos::MacOSWindow as Window;
        pub use macos::MacOSEvent as WindowEvent;
    } else if #[cfg(target_os = "ios")] {
        pub use ios::IOSWindow as Window;
        pub use ios::IOSEvent as WindowEvent;
    } else if #[cfg(target_os = "android")] {
        pub use android::AndroidWindow as Window;
        pub use android::AndroidEvent as WindowEvent;
    } else if #[cfg(target_os = "windows")] {
        pub use windows::Win32Window as Window;
        pub use windows::Win32Event as WindowEvent;
    } else if #[cfg(target_os = "linux")] {
        pub use linux::LinuxWindow as Window;
        pub use linux::LinuxEvent as WindowEvent;
    } else {
        // Unknown platform - use headless
        pub use headless::HeadlessWindow as Window;
        pub use headless::HeadlessEvent as WindowEvent;
    }
}
