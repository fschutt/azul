//! Unified [`DesktopState`] re-export (desktop) and `#[repr(C)]` wasm/stub fallback.

#[cfg(az_desktop)]
pub use crate::desktop::extra::desktop_state::DesktopState;

/// Wasm stub of `DesktopState` with identical `#[repr(C)]` layout; returns unknown values
/// because browsers do not expose other apps or global pointer coordinates.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopState {
    pub front_bundle: azul_css::OptionString,
    pub front_name: azul_css::OptionString,
    pub pointer: azul_core::geom::OptionScreenPosition,
    pub locked: bool,
    pub display_asleep: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl DesktopState {
    pub const UNKNOWN: DesktopState = DesktopState {
        front_bundle: azul_css::OptionString::None,
        front_name: azul_css::OptionString::None,
        pointer: azul_core::geom::OptionScreenPosition::None,
        locked: false,
        display_asleep: false,
    };
    pub const HEADLESS: DesktopState = DesktopState::UNKNOWN;

    #[must_use]
    pub fn query() -> DesktopState {
        DesktopState::UNKNOWN
    }

    #[must_use]
    pub fn headless() -> DesktopState {
        DesktopState::HEADLESS
    }
}
