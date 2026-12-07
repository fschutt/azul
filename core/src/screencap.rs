//! POD types for screen-capture configuration and sources.
//!
//! Defines FFI-safe request types in `azul-core` (reusing [`crate::camera::StreamState`],
//! `CaptureStats`, `CaptureStreamId`, and `CaptureErrorCode`) so callers do not depend on
//! `azul-layout` or platform capture backends.

use crate::resources::RawImageFormat;

/// What to capture.
#[repr(C, u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScreenCaptureSource {
    /// The primary display (the default).
    #[default]
    PrimaryDisplay,
    /// A specific display by index (0-based).
    Display(u32),
    /// A specific window by its platform id / handle.
    Window(u64),
    /// Identifies a display by its platform-native ID (such as `CGDirectDisplayID` on macOS, with `0` selecting the primary display).
    ///
    /// Unlike monitor indices, native IDs remain stable across display hot-plug events and can be persisted from `Monitor::native_id`.
    DisplayId(u32),
}

/// Requested screen-capture configuration - the input to the screencap
/// widget. Zero `fps` means "let the backend pick its default".
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenCaptureConfig {
    /// What to capture (display / window).
    pub source: ScreenCaptureSource,
    /// Preferred frame rate (0 = backend default).
    pub fps: u32,
    /// Texture format the backend should deliver. `BGRA8` is the portable
    /// default; `Nv12` (a later `RawImageFormat` addition) is the zero-copy
    /// path on platforms that produce it natively.
    pub output_format: RawImageFormat,
    /// Whether the cursor is in the picture. Default: yes.
    pub show_cursor: bool,
    /// Whether this application's own windows appear in the capture (default: `false` to avoid recursive feedback loops when displaying the shared screen; set `true` to record in-app previews).
    pub include_own_windows: bool,
}

impl Default for ScreenCaptureConfig {
    fn default() -> Self {
        Self {
            source: ScreenCaptureSource::PrimaryDisplay,
            fps: 0,
            output_format: RawImageFormat::BGRA8,
            show_cursor: true,
            include_own_windows: false,
        }
    }
}

impl ScreenCaptureConfig {
    /// A default config for the given `source` (backend-chosen fps, `BGRA8`).
    #[must_use]
    pub fn new(source: ScreenCaptureSource) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    /// A default config capturing the primary display (backend-chosen fps, `BGRA8`, the cursor
    /// shown, this application's own windows left out).
    #[must_use]
    pub fn primary_display() -> Self {
        Self::new(ScreenCaptureSource::PrimaryDisplay)
    }

    /// The preferred frame rate. A `0` leaves it to the backend.
    #[must_use]
    pub const fn with_fps(mut self, fps: u32) -> Self {
        self.fps = fps;
        self
    }

    /// Whether the cursor is in the picture.
    #[must_use]
    pub const fn with_show_cursor(mut self, show_cursor: bool) -> Self {
        self.show_cursor = show_cursor;
        self
    }

    /// Whether this application's own windows appear in the capture.
    #[must_use]
    pub const fn with_include_own_windows(mut self, include_own_windows: bool) -> Self {
        self.include_own_windows = include_own_windows;
        self
    }
}

#[cfg(test)]
#[path = "screencap_test.rs"]
mod screencap_test;
