//! Windows system tray backend stub (`Shell_NotifyIconW`, unimplemented).
//!
//! Reports unavailable rather than silently failing while the Win32 tray backend is pending.
//! Key Win32 constraints when implementing:
//! - Use a hidden top-level `CreateWindowExW` (`WS_EX_TOOLWINDOW | WS_OVERLAPPED`, not
//!   `HWND_MESSAGE`) so it receives broadcast `TaskbarCreated` messages after Explorer restarts.
//! - Re-send `NIM_SETVERSION` (`NOTIFYICON_VERSION_4`) after every `NIM_ADD`; `LOWORD(lParam)`
//!   is the event, `HIWORD(lParam)` is the 16-bit icon ID, and `wParam` holds screen coordinates.
//! - Build `HICON` via `BITMAPV5HEADER` (`BI_BITFIELDS`, negative height) with straight (non-premultiplied)
//!   BGRA alpha and a computed 1bpp AND mask (`alpha < 128`), deleting both bitmaps after `CreateIconIndirect`.
//! - Call `SetForegroundWindow` before `TrackPopupMenu` and `PostMessage(hwnd, WM_NULL, 0, 0)` after.

use azul_core::tray::TrayIconData;

use super::TrayError;

/// Windows always has a notification area, but this backend does not exist
/// yet, so claiming availability would be a lie that produces a silently
/// missing icon.
pub(super) fn is_available() -> bool {
    false
}

#[derive(Debug)]
pub(super) struct PlatformTray {
    _never: core::convert::Infallible,
}

impl PlatformTray {
    pub(super) fn new(
        _data: &TrayIconData,
        _provider: &azul_core::icon::SharedIconProvider,
        _font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> Result<Self, TrayError> {
        Err(TrayError::Unsupported)
    }

    pub(super) fn update(
        &mut self,
        _old: &TrayIconData,
        _new: &TrayIconData,
        _provider: &azul_core::icon::SharedIconProvider,
        _font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> Result<(), TrayError> {
        match self._never {}
    }
}

impl PlatformTray {
    /// Unreachable while `new()` returns `TrayError::Unsupported`.
    pub(super) fn pump(&mut self) -> Vec<azul_core::menu::CoreMenuCallback> {
        // No menu backend yet.
        Vec::new()
    }

    #[allow(dead_code)]
    fn pump_unused(&mut self) {
        match self._never {}
    }
}
