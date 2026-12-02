//! Pure decision logic for window capture exclusion (`WindowFlags::exclude_from_capture`).
//!
//! Maps flag changes to platform values on macOS and Windows; X11 and Wayland expose no
//! programmatic capture-exclusion API and ignore this flag.

use azul_core::window::WindowFlags;

/// Computes whether to update capture exclusion: `None` when unchanged, or `Some(excluded)`
/// when transitioning.
///
/// When `previous` is `None` (new window), only `true` triggers a call so unexcluded windows
/// keep the system default.
#[must_use]
pub fn exclusion_to_apply(previous: Option<&WindowFlags>, current: &WindowFlags) -> Option<bool> {
    match previous {
        None => current.exclude_from_capture.then_some(true),
        Some(before) if before.exclude_from_capture != current.exclude_from_capture => Some(current.exclude_from_capture),
        Some(_) => None,
    }
}

/// The macOS `NSWindowSharingType` of a window that is `excluded` from captures: `NSWindowSharingNone` (0) when it
/// is, else `NSWindowSharingReadOnly` (1), the system's default.
#[must_use]
pub const fn macos_sharing_type(excluded: bool) -> usize {
    if excluded {
        0
    } else {
        1
    }
}

/// The Windows `SetWindowDisplayAffinity` value for a window that is `excluded` from captures:
/// `WDA_EXCLUDEFROMCAPTURE` (0x11) when it is, else `WDA_NONE` (0).
#[must_use]
pub const fn windows_display_affinity(excluded: bool) -> u32 {
    if excluded {
        0x11
    } else {
        0
    }
}

#[cfg(test)]
#[path = "capture_exclusion_test.rs"]
mod capture_exclusion_test;
