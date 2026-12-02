//! Synchronous polling of desktop session state: frontmost app, pointer position, screen lock,
//! and display sleep.
//!
//! - macOS ([`macos`]): reads `NSWorkspace`, `CGEvent`, session lock state, and `CGDisplayIsAsleep`
//!   without requesting OS permissions.
//! - Other platforms: returns [`DesktopState::UNKNOWN`] (unlocked).
//! - Headless/E2E (`AZ_BACKEND=headless`, `AZ_E2E_TEST` with `test-hooks`): reads
//!   [`DesktopState::HEADLESS`] or the file in `AZ_DESKTOP_STATE_FILE` on each query.
//!
//! Only reads frontmost app bundle ID/name, pointer coordinates, lock state, and display sleep;
//! window titles/contents, input events, background apps, and files are never accessed or retained.

mod script;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

use azul_core::geom::{OptionScreenPosition, ScreenPosition};
use azul_css::{AzString, OptionString};

/// Snapshot of desktop session state (frontmost app bundle ID and name, pointer position, screen lock, and display sleep), polled without OS permissions.
///
/// - Implemented on macOS; unsupported platforms report unknown fields and an unlocked screen.
/// - In headless or E2E runs, reads from the file specified by `AZ_DESKTOP_STATE_FILE`.
/// - Captures no window contents, keystrokes, clicks, or background app lists, and stores or transmits no data.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopState {
    /// The bundle id of the app in front (com.apple.Safari); none where it is not known.
    pub front_bundle: OptionString,
    /// The name of the app in front.
    pub front_name: OptionString,
    /// The pointer's place on the desktop, points from the top left of the primary display; none where it is not known.
    pub pointer: OptionScreenPosition,
    /// The screen is locked, or the screen saver shows.
    pub locked: bool,
    /// The main display is asleep.
    pub display_asleep: bool,
}

#[cfg(not(target_os = "macos"))]
mod platform {
    /// Returns [`DesktopState::UNKNOWN`] on platforms without desktop-state support.
    pub(super) fn read() -> super::DesktopState {
        super::DesktopState::UNKNOWN
    }
}

impl DesktopState {
    /// Fallback state for unsupported platforms: all fields unknown and screen unlocked.
    pub const UNKNOWN: DesktopState = DesktopState {
        front_bundle: OptionString::None,
        front_name: OptionString::None,
        pointer: OptionScreenPosition::None,
        locked: false,
        display_asleep: false,
    };

    /// What a headless or E2E run reports when no script says otherwise: the same.
    pub const HEADLESS: DesktopState = DesktopState::UNKNOWN;

    /// The desktop now (see the module documentation).
    #[must_use]
    pub fn query() -> DesktopState {
        if crate::desktop::extra::sensors::headless_run() {
            let hooks = azul_core::run_mode::test_hooks();
            return Self::of_file(hooks.desktop_state_file.as_deref().map(std::path::Path::new));
        }
        platform::read()
    }

    /// Default state reported in headless or E2E runs when unscripted (all optional fields unknown, screen unlocked).
    #[must_use]
    pub fn headless() -> DesktopState {
        DesktopState::HEADLESS
    }

    /// The desktop a script says (the words of [`script`]); what the script cannot say is not known.
    #[must_use]
    pub fn from_script(text: &str) -> DesktopState {
        let s = script::parse(text);
        DesktopState {
            front_bundle: s.front.as_ref().map_or(OptionString::None, |(b, _)| OptionString::Some(AzString::from(b.clone()))),
            front_name: s.front.as_ref().map_or(OptionString::None, |(_, n)| OptionString::Some(AzString::from(n.clone()))),
            pointer: s.pointer.map_or(OptionScreenPosition::None, |(x, y)| OptionScreenPosition::Some(ScreenPosition::new(x, y))),
            locked: s.locked,
            display_asleep: s.display_asleep,
        }
    }

    /// The desktop the file at `path` says; without a file, or one that cannot be read,
    /// [`DesktopState::HEADLESS`].
    fn of_file(path: Option<&std::path::Path>) -> DesktopState {
        crate::desktop::extra::sensors::switch_file_words(path).map_or(DesktopState::HEADLESS, |text| Self::from_script(&text))
    }
}

#[cfg(test)]
#[path = "desktop_state_test.rs"]
mod desktop_state_test;
