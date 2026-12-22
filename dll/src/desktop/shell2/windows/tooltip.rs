//! Native Win32 tooltip window (`TOOLTIPS_CLASS` / `tooltips_class32`).
//!
//! Configures wrap width at window DPI, queries measured bubble size via `TTM_GETBUBBLESIZE`,
//! and positions the tracking tooltip (`TTM_TRACKPOSITION`) using `azul_layout::placement`
//! within the anchor monitor's physical work area.
//!
//! What it says, when it opens and how it looks comes from `azul_layout::tooltip`. The control draws
//! its text in the system's tooltip font, in the colours it is given once its own visual style is off;
//! Windows 11 rounds its corners.

use std::ptr;

use azul_core::geom::LogicalRect;
use azul_css::props::basic::ColorU;
use azul_layout::{
    placement::{floating_frame, screen_for_anchor, tooltip_text_width, ScreenSize, WindowToScreen},
    tooltip::{TooltipLook, TooltipView},
};

use super::dlopen::{
    DynamicLibrary, Win32Libraries, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUNDSMALL, HWND, LPARAM, RECT,
};
use crate::desktop::shell2::common::DynamicLibrary as _;

// Win32 Constants for tooltips
const WM_USER: u32 = 0x0400;
const TTM_ADDTOOLW: u32 = WM_USER + 50;
const TTM_TRACKACTIVATE: u32 = WM_USER + 17;
const TTM_TRACKPOSITION: u32 = WM_USER + 18;
const TTM_SETMAXTIPWIDTH: u32 = WM_USER + 24;
const TTM_UPDATETIPTEXTW: u32 = WM_USER + 57;
const TTM_GETBUBBLESIZE: u32 = WM_USER + 30;
const TTM_SETTIPBKCOLOR: u32 = WM_USER + 19;
const TTM_SETTIPTEXTCOLOR: u32 = WM_USER + 20;
const TTM_SETMARGIN: u32 = WM_USER + 26;

const TTS_ALWAYSTIP: u32 = 0x01;
const TTS_NOPREFIX: u32 = 0x02;
const TTS_NOANIMATE: u32 = 0x10;
const TTS_NOFADE: u32 = 0x20;

const TTF_TRACK: u32 = 0x0020;
const TTF_ABSOLUTE: u32 = 0x0080;
const TTF_IDISHWND: u32 = 0x0001;


const WS_POPUP: u32 = 0x80000000;
const WS_EX_TOPMOST: u32 = 0x00000008;
const WS_EX_TOOLWINDOW: u32 = 0x00000080;
const WS_EX_TRANSPARENT: u32 = 0x00000020;
const WS_EX_LAYERED: u32 = 0x00080000;
/// `SetLayeredWindowAttributes`: the alpha byte counts, not a colour key.
const LWA_ALPHA: u32 = 0x00000002;

/// `SetWindowTheme(hwnd, sub_app_name, sub_id_list)` of uxtheme.dll.
type SetWindowTheme = unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32;

const CW_USEDEFAULT: i32 = 0x80000000u32 as i32;

// TOOLINFOW structure for Win32 tooltip API
#[repr(C)]
struct TOOLINFOW {
    cbSize: u32,
    uFlags: u32,
    hwnd: HWND,
    uId: usize,
    rect: super::dlopen::RECT,
    hinst: super::dlopen::HINSTANCE,
    lpszText: *mut u16,
    lParam: LPARAM,
    lpReserved: *mut std::ffi::c_void,
}

impl Default for TOOLINFOW {
    fn default() -> Self {
        Self {
            cbSize: std::mem::size_of::<TOOLINFOW>() as u32,
            uFlags: 0,
            hwnd: ptr::null_mut(),
            uId: 0,
            rect: super::dlopen::RECT::default(),
            hinst: ptr::null_mut(),
            lpszText: ptr::null_mut(),
            lParam: 0,
            lpReserved: ptr::null_mut(),
        }
    }
}

/// Wrapper for a Win32 tooltip window
pub struct TooltipWindow {
    /// Tooltip control handle
    pub hwnd_tooltip: HWND,
    /// Parent window handle
    pub hwnd_parent: HWND,
    /// Win32 libraries for SendMessageW
    pub win32: Win32Libraries,
    /// Current text buffer (must stay alive while tooltip is shown)
    text_buffer: Vec<u16>,
    /// The look the control wears, and the DPI scale its margins are for
    worn: Option<(TooltipLook, f32)>,
    /// Is tooltip currently visible
    is_visible: bool,
}

impl TooltipWindow {
    /// Creates a hidden Win32 tooltip control attached to `hwnd_parent`.
    pub fn new(hwnd_parent: HWND, win32: Win32Libraries) -> Result<Self, String> {
        // TOOLTIPS_CLASS name as wide string
        let class_name = "tooltips_class32\0".encode_utf16().collect::<Vec<u16>>();

        // Create tooltip control
        let hwnd_tooltip = unsafe {
            (win32.user32.CreateWindowExW)(
                WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                class_name.as_ptr(),
                ptr::null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_NOANIMATE | TTS_NOFADE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                hwnd_parent,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };

        if hwnd_tooltip.is_null() {
            return Err("Failed to create tooltip window".to_string());
        }

        // With its visual style on, the control ignores the colours it is given.
        if let Ok(uxtheme) = DynamicLibrary::load("uxtheme.dll") {
            // SAFETY: the signature of the exported function; two empty strings, zero-terminated.
            unsafe {
                if let Ok(set_theme) = uxtheme.get_symbol::<SetWindowTheme>("SetWindowTheme") {
                    let none = [0u16];
                    let _ = set_theme(hwnd_tooltip, none.as_ptr(), none.as_ptr());
                }
            }
        }

        Ok(Self {
            hwnd_tooltip,
            hwnd_parent,
            win32,
            text_buffer: Vec::new(),
            worn: None,
            is_visible: false,
        })
    }

    /// Put `look` on the control, its margins at `scale` pixels per logical px.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a margin in pixels
    fn wear(&mut self, look: &TooltipLook, scale: f32) {
        if self.worn == Some((*look, scale)) {
            return;
        }
        self.worn = Some((*look, scale));
        let pixels = |length: f32| (length * scale).round() as i32;
        let mut margin = RECT {
            left: pixels(look.padding_x),
            top: pixels(look.padding_y),
            right: pixels(look.padding_x),
            bottom: pixels(look.padding_y),
        };
        // SAFETY: the control is this tooltip's own; the rectangle and the values live through the calls.
        unsafe {
            let send = self.win32.user32.SendMessageW;
            send(self.hwnd_tooltip, TTM_SETTIPBKCOLOR, colorref(look.background) as usize, 0);
            send(self.hwnd_tooltip, TTM_SETTIPTEXTCOLOR, colorref(look.text) as usize, 0);
            send(self.hwnd_tooltip, TTM_SETMARGIN, 0, &raw mut margin as LPARAM);
            if let Some(dwmapi) = &self.win32.dwmapi_funcs {
                let rule = if look.border_width > 0.0 { look.border } else { look.background };
                #[allow(clippy::cast_possible_wrap)] // a COLORREF has no sign
                let attributes = [
                    (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL),
                    (DWMWA_BORDER_COLOR, colorref(rule) as i32),
                ];
                for (attribute, value) in attributes {
                    let _ = (dwmapi.DwmSetWindowAttribute)(
                        self.hwnd_tooltip,
                        attribute,
                        (&raw const value).cast::<core::ffi::c_void>(),
                        std::mem::size_of::<i32>() as u32,
                    );
                }
            }
        }
    }

    /// One step of the fade, from 0 to 1.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a share of a byte
    pub fn set_opacity(&self, opacity: f32) {
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        // SAFETY: the control is this tooltip's own, created layered.
        unsafe {
            (self.win32.user32.SetLayeredWindowAttributes)(self.hwnd_tooltip, 0, alpha, LWA_ALPHA);
        }
    }

    /// Show `tip`, placed in the parent's client area (logical px), which `window` maps onto the
    /// screen. If the tooltip is already visible, its text and place are updated.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )] // screen pixels and packed words
    pub fn show(
        &mut self,
        tip: &TooltipView,
        window: WindowToScreen,
    ) -> Result<(), String> {
        self.wear(&tip.look, window.scale);
        self.set_opacity(tip.opacity);
        // The screens in the window's logical px, where the tooltip is placed.
        let screens = window.screens(&crate::desktop::display::desktop_screens());
        let screen = screen_for_anchor(tip.placement.anchor, &screens);

        // Wrap at the tooltip width at this DPI, or the monitor's if narrower.
        let screen_width = screen.map_or(f32::INFINITY, |s| s.size.width);
        let max_width = window.size(azul_core::geom::LogicalSize::new(
            tooltip_text_width(screen_width, 0.0),
            0.0,
        ));
        let max_width = max_width.width.round() as LPARAM;
        unsafe {
            (self.win32.user32.SendMessageW)(self.hwnd_tooltip, TTM_SETMAXTIPWIDTH, 0, max_width);
        }

        // Convert text to UTF-16
        self.text_buffer = tip.text.as_str().encode_utf16().chain(Some(0u16)).collect();

        // If first time showing, register the tooltip
        if !self.is_visible {
            let mut ti = TOOLINFOW {
                uFlags: TTF_TRACK | TTF_ABSOLUTE | TTF_IDISHWND,
                hwnd: self.hwnd_parent,
                uId: self.hwnd_parent as usize,
                lpszText: self.text_buffer.as_mut_ptr(),
                ..Default::default()
            };

            unsafe {
                (self.win32.user32.SendMessageW)(
                    self.hwnd_tooltip,
                    TTM_ADDTOOLW,
                    0,
                    &mut ti as *mut TOOLINFOW as LPARAM,
                );
            }

            self.is_visible = true;
        } else {
            // Update text
            let mut ti = TOOLINFOW {
                uFlags: TTF_IDISHWND,
                hwnd: self.hwnd_parent,
                uId: self.hwnd_parent as usize,
                lpszText: self.text_buffer.as_mut_ptr(),
                ..Default::default()
            };

            unsafe {
                (self.win32.user32.SendMessageW)(
                    self.hwnd_tooltip,
                    TTM_UPDATETIPTEXTW,
                    0,
                    &mut ti as *mut TOOLINFOW as LPARAM,
                );
            }
        }

        // The size the control shows this text at, wrapped: width in the low
        // word, height in the high word.
        let mut ti = TOOLINFOW {
            uFlags: TTF_IDISHWND,
            hwnd: self.hwnd_parent,
            uId: self.hwnd_parent as usize,
            ..Default::default()
        };
        let bubble = unsafe {
            (self.win32.user32.SendMessageW)(
                self.hwnd_tooltip,
                TTM_GETBUBBLESIZE,
                0,
                &mut ti as *mut TOOLINFOW as LPARAM,
            )
        } as usize;
        let size = window.window_size(ScreenSize::new(
            (bubble & 0xFFFF) as f32,
            ((bubble >> 16) & 0xFFFF) as f32,
        ));

        let frame = match screen {
            Some(work_area) => floating_frame(&tip.placement, size, work_area),
            None => LogicalRect::new(tip.placement.preferred_origin(size), size),
        };
        // TTM_TRACKPOSITION takes physical screen coordinates.
        let origin = window.point(frame.origin);
        let (x, y) = (origin.x.round() as i32, origin.y.round() as i32);

        // Set tooltip position (screen coordinates, a signed word each)
        let pos_param = ((y as u32) << 16) | (x as u32 & 0xFFFF);
        unsafe {
            (self.win32.user32.SendMessageW)(
                self.hwnd_tooltip,
                TTM_TRACKPOSITION,
                0,
                pos_param as LPARAM,
            );
        }

        // Activate tooltip
        let mut ti = TOOLINFOW {
            uFlags: TTF_IDISHWND,
            hwnd: self.hwnd_parent,
            uId: self.hwnd_parent as usize,
            ..Default::default()
        };

        unsafe {
            (self.win32.user32.SendMessageW)(
                self.hwnd_tooltip,
                TTM_TRACKACTIVATE,
                1, // TRUE = activate
                &mut ti as *mut TOOLINFOW as LPARAM,
            );
        }

        Ok(())
    }

    /// Deactivates the tooltip without destroying it.
    pub fn hide(&mut self) -> Result<(), String> {
        if !self.is_visible {
            return Ok(());
        }

        let mut ti = TOOLINFOW {
            uFlags: TTF_IDISHWND,
            hwnd: self.hwnd_parent,
            uId: self.hwnd_parent as usize,
            ..Default::default()
        };

        unsafe {
            (self.win32.user32.SendMessageW)(
                self.hwnd_tooltip,
                TTM_TRACKACTIVATE,
                0, // FALSE = deactivate
                &mut ti as *mut TOOLINFOW as LPARAM,
            );
        }

        self.is_visible = false;

        Ok(())
    }

    /// Check if tooltip is currently visible
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.is_visible
    }
}

/// `color` as a `COLORREF`: 0x00BBGGRR.
fn colorref(color: ColorU) -> u32 {
    u32::from(color.r) | u32::from(color.g) << 8 | u32::from(color.b) << 16
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        // Destroy tooltip window
        if !self.hwnd_tooltip.is_null() {
            unsafe {
                (self.win32.user32.DestroyWindow)(self.hwnd_tooltip);
            }
        }
    }
}
