//! Dynamic (`dlopen`-style) loading of Win32 DLLs and structs for cross-compilation without link-time Win32 libraries.
//!
//! Safety: All function pointers are checked for null before being wrapped in `Option` types.

use std::sync::Arc;

use super::super::common::{
    debug_server::LogCategory, dlopen::DynamicLibrary as DynamicLibraryTrait, error::DlError,
};
use crate::{log_debug, log_error, log_info, log_trace, log_warn};

// Re-export types that will be used by Win32 API
pub type HINSTANCE = *mut std::ffi::c_void;
pub type HWND = *mut std::ffi::c_void;
pub type HDC = *mut std::ffi::c_void;
pub type HGLRC = *mut std::ffi::c_void;
pub use winapi::um::{wincred::CREDENTIALW, wingdi::PIXELFORMATDESCRIPTOR};
pub type HMENU = *mut std::ffi::c_void;
pub type HMONITOR = *mut std::ffi::c_void;
pub type HICON = *mut std::ffi::c_void;
pub type HCURSOR = *mut std::ffi::c_void;
pub type HBRUSH = *mut std::ffi::c_void;
pub type HDROP = *mut std::ffi::c_void;
pub type HIMC = *mut std::ffi::c_void; // IME input context handle
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type BOOL = i32;
pub type UINT = u32;
pub type HRESULT = i32;
pub type ATOM = u16;

/// Window procedure callback type
pub type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;

/// Win32 `RECT` structure.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

// Raw input (WM_INPUT): provides relative motion deltas even when the cursor is confined or hidden.

/// One device registration for `RegisterRawInputDevices`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RAWINPUTDEVICE {
    pub usUsagePage: u16,
    pub usUsage: u16,
    pub dwFlags: u32,
    pub hwndTarget: HWND,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RAWINPUTHEADER {
    pub dwType: u32,
    pub dwSize: u32,
    pub hDevice: isize,
    pub wParam: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RAWMOUSE {
    pub usFlags: u16,
    /// Union with `{ usButtonFlags, usButtonData }` (4 bytes at same offset); kept as `u32` since only motion fields are read.
    pub ulButtons: u32,
    pub ulRawButtons: u32,
    /// Motion delta since the last report (relative unless `usFlags` indicates absolute).
    pub lLastX: i32,
    pub lLastY: i32,
    pub ulExtraInformation: u32,
}

/// `RAWINPUT` mouse variant; callers must verify `header.dwType == RIM_TYPEMOUSE` before reading `mouse`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RAWINPUTMOUSE {
    pub header: RAWINPUTHEADER,
    pub mouse: RAWMOUSE,
}

// Verified at compile time for 64-bit ABI because GetRawInputData validates header size and silent offset mismatches corrupt reads.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::{align_of, size_of};
    assert!(size_of::<RAWINPUTDEVICE>() == 16);
    assert!(align_of::<RAWINPUTDEVICE>() == 8);
    assert!(size_of::<RAWINPUTHEADER>() == 24);
    assert!(align_of::<RAWINPUTHEADER>() == 8);
    assert!(size_of::<RAWMOUSE>() == 24);
    assert!(align_of::<RAWMOUSE>() == 4);
    // header (24, align 8) + mouse (24, align 4), no tail padding needed.
    assert!(size_of::<RAWINPUTMOUSE>() == 48);
    assert!(align_of::<RAWINPUTMOUSE>() == 8);
};

/// Generic Desktop usage page.
pub const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
/// Mouse, within the Generic Desktop page.
pub const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
/// Stop receiving raw input for this usage.
pub const RIDEV_REMOVE: u32 = 0x0000_0001;
/// Deliver even when the window is NOT in the foreground. Deliberately unused:
/// raw motion while another app has focus is the privacy leak the X11 producer
/// documents, and pointer lock implies focus anyway.
pub const RIDEV_INPUTSINK: u32 = 0x0000_0100;
/// `GetRawInputData` command: give me the payload, not the header alone.
pub const RID_INPUT: u32 = 0x1000_0003;
/// `RAWINPUTHEADER.dwType` for a mouse.
pub const RIM_TYPEMOUSE: u32 = 0;
/// `RAWMOUSE.usFlags`: motion is absolute, not the usual relative.
pub const MOUSE_MOVE_ABSOLUTE: u16 = 0x01;

// Generic HID over WM_INPUT (RIM_TYPEHID): variable-length payload (`dwSizeHid * dwCount` bytes) follows the header.

/// `RAWHID` with flexible `bRawData` tail (`[u8; 1]` placeholder matching the Windows SDK).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RAWHID {
    pub dwSizeHid: u32,
    pub dwCount: u32,
    pub bRawData: [u8; 1],
}

/// `RAWINPUT` restricted to its HID arm, mirroring `RAWINPUTMOUSE`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RAWINPUTHID {
    pub header: RAWINPUTHEADER,
    pub hid: RAWHID,
}

/// One entry from `GetRawInputDeviceList`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RAWINPUTDEVICELIST {
    pub hDevice: isize,
    pub dwType: u32,
}

/// `RID_DEVICE_INFO_HID`: vendor, product, usage page, and usage from `GetRawInputDeviceInfoW(RIDI_DEVICEINFO)` (avoids loading `hid.dll`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RID_DEVICE_INFO_HID {
    pub dwVendorId: u32,
    pub dwProductId: u32,
    pub dwVersionNumber: u32,
    pub usUsagePage: u16,
    pub usUsage: u16,
}

/// `RID_DEVICE_INFO` padded to the largest union arm (keyboard = 24 bytes, total 32 bytes) so `cbSize` validation succeeds.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RID_DEVICE_INFO {
    pub cbSize: u32,
    pub dwType: u32,
    pub hid: RID_DEVICE_INFO_HID,
    /// The keyboard arm is 8 bytes longer than the HID arm.
    pub _union_pad: [u32; 2],
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::{align_of, size_of};
    assert!(size_of::<RAWHID>() == 12);
    assert!(size_of::<RAWINPUTDEVICELIST>() == 16);
    assert!(size_of::<RID_DEVICE_INFO_HID>() == 16);
    // 4 + 4 + 16 + 8 = 32, which is what `cbSize` must be told.
    assert!(size_of::<RID_DEVICE_INFO>() == 32);
    assert!(align_of::<RID_DEVICE_INFO>() == 4);
};

/// `RAWINPUTHEADER.dwType` for a generic HID device.
pub const RIM_TYPEHID: u32 = 2;
/// `GetRawInputDeviceInfoW`: fill a `RID_DEVICE_INFO`.
pub const RIDI_DEVICEINFO: u32 = 0x2000_000b;
/// `GetRawInputDeviceInfoW` device interface path command (size parameter is a character count, not bytes).
pub const RIDI_DEVICENAME: u32 = 0x2000_0007;

impl RECT {
    pub fn width(&self) -> u32 {
        (self.right - self.left).max(0) as u32
    }

    pub fn height(&self) -> u32 {
        (self.bottom - self.top).max(0) as u32
    }
}

// Win32 Constants
pub const PM_REMOVE: u32 = 0x0001;
pub const TME_LEAVE: u32 = 0x00000002;

/// Win32 `POINT` structure.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

/// Win32 `MONITORINFOEXW` structure; `cbSize` must be `size_of::<MONITORINFOEXW>()` (not `MONITORINFO`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MONITORINFOEXW {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
    pub szDevice: [u16; 32],
}

/// `MonitorFromWindow` flag: return the monitor closest to the window.
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;

/// Win32 `TRACKMOUSEEVENT` structure.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TRACKMOUSEEVENT {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub hwndTrack: HWND,
    pub dwHoverTime: u32,
}

/// Win32 MSG structure
#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

impl Default for MSG {
    fn default() -> Self {
        Self {
            hwnd: core::ptr::null_mut(),
            message: 0,
            wParam: 0,
            lParam: 0,
            time: 0,
            pt: POINT { x: 0, y: 0 },
        }
    }
}

/// Win32 `WNDCLASSW` structure.
#[repr(C)]
pub struct WNDCLASSW {
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
}

/// Win32 `COMPOSITIONFORM` structure for IME composition window positioning.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct COMPOSITIONFORM {
    pub dwStyle: u32,
    pub ptCurrentPos: POINT,
    pub rcArea: RECT,
}

/// Win32 `CANDIDATEFORM` structure for IME candidate-list positioning (`ImmSetCompositionWindow` moves only the preedit window).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CANDIDATEFORM {
    pub dwIndex: u32,
    pub dwStyle: u32,
    pub ptCurrentPos: POINT,
    pub rcArea: RECT,
}

/// Win32 `IMECHARPOSITION` buffer for `WM_IME_REQUEST` / `IMR_QUERYCHARPOSITION` (TSF IMEs; app fills screen coordinates `pt`, `cLineHeight`, and `rcDocument`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IMECHARPOSITION {
    pub dwSize: u32,
    pub dwCharPos: u32,
    pub pt: POINT,
    pub cLineHeight: u32,
    pub rcDocument: RECT,
}

// IME Composition Form Styles
pub const CFS_RECT: u32 = 0x0001;
// IME Candidate Form Styles
pub const CFS_CANDIDATEPOS: u32 = 0x0040;

/// Helper to encode ASCII string for GetProcAddress
pub fn encode_ascii(input: &str) -> Vec<i8> {
    debug_assert!(
        input.is_ascii(),
        "encode_ascii called with non-ASCII input: {}",
        input
    );
    input
        .chars()
        .filter(|c| c.is_ascii())
        .map(|c| c as i8)
        .chain(Some(0).into_iter())
        .collect::<Vec<_>>()
}

/// Helper to encode wide string for Win32 APIs
pub fn encode_wide(input: &str) -> Vec<u16> {
    input
        .encode_utf16()
        .chain(Some(0).into_iter())
        .collect::<Vec<_>>()
}

// Win32 Constants
pub mod constants {
    // Window Styles
    pub const WS_OVERLAPPED: u32 = 0x00000000;
    pub const WS_CAPTION: u32 = 0x00C00000;
    pub const WS_SYSMENU: u32 = 0x00080000;
    pub const WS_THICKFRAME: u32 = 0x00040000;
    pub const WS_MINIMIZEBOX: u32 = 0x00020000;
    pub const WS_MAXIMIZEBOX: u32 = 0x00010000;
    /// Shares the `WS_MAXIMIZEBOX` bit, interpreted as tab-stop for child windows.
    pub const WS_TABSTOP: u32 = 0x00010000;
    pub const WS_POPUP: u32 = 0x80000000;

    // Combined Window Style
    // WS_OVERLAPPEDWINDOW = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME |
    // WS_MINIMIZEBOX | WS_MAXIMIZEBOX
    pub const WS_OVERLAPPEDWINDOW: u32 =
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;

    // Extended Window Styles
    pub const WS_EX_APPWINDOW: u32 = 0x00040000;
    pub const WS_EX_ACCEPTFILES: u32 = 0x00000010;
    /// No taskbar button, no Alt-Tab entry: a popup / tool window.
    pub const WS_EX_TOOLWINDOW: u32 = 0x00000080;
    /// A click does not activate the window: a popup that leaves the
    /// keyboard with its owner (a combobox's list).
    pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

    // Window Class Styles
    pub const CS_HREDRAW: u32 = 0x0002;
    pub const CS_VREDRAW: u32 = 0x0001;
    pub const CS_OWNDC: u32 = 0x0020;

    // ShowWindow Commands
    pub const SW_HIDE: i32 = 0;
    pub const SW_SHOWNORMAL: i32 = 1;
    pub const SW_NORMAL: i32 = 1;
    /// Shows the window in its current size and position without
    /// activating it.
    pub const SW_SHOWNOACTIVATE: i32 = 4;
    pub const SW_SHOW: i32 = 5;
    pub const SW_MINIMIZE: i32 = 6;
    pub const SW_MAXIMIZE: i32 = 3;
    pub const SW_RESTORE: i32 = 9;

    // SetWindowPos flags
    pub const SWP_NOSIZE: u32 = 0x0001;
    pub const SWP_NOMOVE: u32 = 0x0002;
    pub const SWP_NOZORDER: u32 = 0x0004;
    pub const SWP_NOACTIVATE: u32 = 0x0010;
    pub const SWP_FRAMECHANGED: u32 = 0x0020;

    // Cursor constants (for LoadCursorW)
    pub const IDC_ARROW: *const u16 = 32512 as *const u16;
    pub const IDC_IBEAM: *const u16 = 32513 as *const u16;
    pub const IDC_WAIT: *const u16 = 32514 as *const u16;
    pub const IDC_CROSS: *const u16 = 32515 as *const u16;
    pub const IDC_UPARROW: *const u16 = 32516 as *const u16;
    pub const IDC_SIZE: *const u16 = 32640 as *const u16;
    pub const IDC_ICON: *const u16 = 32641 as *const u16;
    pub const IDC_SIZENWSE: *const u16 = 32642 as *const u16;
    pub const IDC_SIZENESW: *const u16 = 32643 as *const u16;
    pub const IDC_SIZEWE: *const u16 = 32644 as *const u16;
    pub const IDC_SIZENS: *const u16 = 32645 as *const u16;
    pub const IDC_SIZEALL: *const u16 = 32646 as *const u16;
    pub const IDC_NO: *const u16 = 32648 as *const u16;
    pub const IDC_HAND: *const u16 = 32649 as *const u16;
    pub const IDC_APPSTARTING: *const u16 = 32650 as *const u16;
    pub const IDC_HELP: *const u16 = 32651 as *const u16;

    // GetWindowLongPtr indices
    pub const GWLP_USERDATA: i32 = -21;
    pub const GWL_STYLE: i32 = -16;
    pub const GWL_EXSTYLE: i32 = -20;

    // Special constants
    pub const CW_USEDEFAULT: i32 = 0x80000000_u32 as i32;
    pub const HWND_TOP: *mut core::ffi::c_void = 0 as *mut core::ffi::c_void;
    pub const HWND_TOPMOST: *mut core::ffi::c_void = -1isize as *mut core::ffi::c_void;
    pub const HWND_NOTOPMOST: *mut core::ffi::c_void = -2isize as *mut core::ffi::c_void;

    // Menu flags
    pub const MF_STRING: u32 = 0x00000000;
    pub const MF_POPUP: u32 = 0x00000010;
    pub const MF_SEPARATOR: u32 = 0x00000800;
    pub const MF_MENUBREAK: u32 = 0x00000040;
    pub const MF_GRAYED: u32 = 0x00000001;
    pub const MF_DISABLED: u32 = 0x00000002;
    pub const MF_CHECKED: u32 = 0x00000008;

    // TrackPopupMenu flags
    pub const TPM_LEFTALIGN: u32 = 0x0000;
    pub const TPM_TOPALIGN: u32 = 0x0000;
    pub const TPM_RIGHTBUTTON: u32 = 0x0008;
    pub const TPM_RETURNCMD: u32 = 0x0100;
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;

    pub unsafe fn load_library(name: &str) -> Option<HINSTANCE> {
        azul_core::system_dll::load(name).ok().map(|dll| dll.as_ptr() as HINSTANCE)
    }

    /// Loads the library with this full path. What it needs is looked for in its own folder and in that of Windows.
    pub unsafe fn load_library_at(path: &std::path::Path) -> Option<HINSTANCE> {
        use std::os::windows::ffi::OsStrExt;
        use winapi::um::libloaderapi::LoadLibraryExW;
        const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;
        let path = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let dll = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
        (!dll.is_null()).then_some(dll as HINSTANCE)
    }

    pub unsafe fn get_proc_address(dll: HINSTANCE, name: &str) -> Option<*mut std::ffi::c_void> {
        use winapi::um::libloaderapi::GetProcAddress;
        let mut func_name = encode_ascii(name);
        let addr = GetProcAddress(
            dll as winapi::shared::minwindef::HINSTANCE,
            func_name.as_mut_ptr(),
        );
        if addr.is_null() {
            None
        } else {
            Some(addr as *mut std::ffi::c_void)
        }
    }

    pub unsafe fn free_library(dll: HINSTANCE) {
        use winapi::um::libloaderapi::FreeLibrary;
        FreeLibrary(dll as winapi::shared::minwindef::HINSTANCE);
    }
}

#[cfg(not(target_os = "windows"))]
mod windows_impl {
    use super::*;

    // Stub implementations for non-Windows platforms (for cross-compilation)
    pub unsafe fn load_library(_name: &str) -> Option<HINSTANCE> {
        log_warn!(
            LogCategory::Platform,
            "WARNING: Attempted to load Win32 DLL on non-Windows platform"
        );
        None
    }

    pub unsafe fn load_library_at(_path: &std::path::Path) -> Option<HINSTANCE> {
        None
    }

    pub unsafe fn get_proc_address(_dll: HINSTANCE, _name: &str) -> Option<*mut std::ffi::c_void> {
        None
    }

    pub unsafe fn free_library(_dll: HINSTANCE) {}
}

/// Wrapper for a dynamically loaded DLL
pub struct DynamicLibrary {
    handle: Option<HINSTANCE>,
    name: String,
}

impl DynamicLibraryTrait for DynamicLibrary {
    fn load(name: &str) -> Result<Self, DlError> {
        unsafe {
            match windows_impl::load_library(name) {
                Some(h) => Ok(Self {
                    handle: Some(h),
                    name: name.to_string(),
                }),
                None => Err(DlError::LibraryNotFound {
                    name: name.to_string(),
                    tried: vec![name.to_string()],
                    suggestion: format!(
                        "Windows has no '{}' in its system folder.",
                        name
                    ),
                }),
            }
        }
    }

    unsafe fn get_symbol<T>(&self, name: &str) -> Result<T, DlError> {
        debug_assert_eq!(
            std::mem::size_of::<T>(),
            std::mem::size_of::<*mut core::ffi::c_void>(),
            "get_symbol: T must be pointer-sized"
        );
        let handle = self.handle.ok_or_else(|| DlError::SymbolNotFound {
            symbol: name.to_string(),
            library: self.name.clone(),
            suggestion: "DLL handle is null".to_string(),
        })?;
        let addr = windows_impl::get_proc_address(handle, name).ok_or_else(|| {
            DlError::SymbolNotFound {
                symbol: name.to_string(),
                library: self.name.clone(),
                suggestion: format!("GetProcAddress returned NULL for '{}'", name),
            }
        })?;
        Ok(std::mem::transmute_copy(&addr))
    }

    fn unload(&mut self) {
        if let Some(handle) = self.handle.take() {
            unsafe { windows_impl::free_library(handle) };
        }
    }
}

impl DynamicLibrary {
    /// Convenience wrapper around the trait `load` to keep the inherent-method
    /// call sites readable (`DynamicLibrary::load("user32.dll")`).
    pub fn load(name: &str) -> Result<Self, DlError> {
        <Self as DynamicLibraryTrait>::load(name)
    }

    /// Loads the library `name` that the app ships in `folder` next to the program, for example `webview2\WebView2Loader.dll`.
    ///
    /// It is not looked for beside the program itself: a web page can save a file into the Downloads folder, where a program may have been
    /// started, and it cannot make a folder there.
    pub fn load_shipped(folder: &str, name: &str) -> Result<Self, DlError> {
        let not_found = |tried: String| DlError::LibraryNotFound {
            name: name.to_string(),
            tried: vec![tried],
            suggestion: format!("The app ships it in the folder '{folder}' next to the program."),
        };
        let program = std::env::current_exe().map_err(|why| not_found(why.to_string()))?;
        let path = program.with_file_name(folder).join(name);
        // SAFETY: a full path; the library is one that the app ships.
        let handle = unsafe { windows_impl::load_library_at(&path) }.ok_or_else(|| not_found(path.display().to_string()))?;
        Ok(Self { handle: Some(handle), name: name.to_string() })
    }

    /// Get the DLL handle
    pub fn handle(&self) -> Option<HINSTANCE> {
        self.handle
    }
}

impl Drop for DynamicLibrary {
    fn drop(&mut self) {
        <Self as DynamicLibraryTrait>::unload(self);
    }
}

/// Win32 user32.dll function pointers
#[derive(Copy, Clone)]
pub struct User32Functions {
    // Menu functions
    pub CreateMenu: unsafe extern "system" fn() -> HMENU,
    pub CreatePopupMenu: unsafe extern "system" fn() -> HMENU,
    pub AppendMenuW: unsafe extern "system" fn(HMENU, u32, usize, *const u16) -> i32,
    pub SetMenu: unsafe extern "system" fn(HWND, HMENU) -> i32,
    pub DrawMenuBar: unsafe extern "system" fn(HWND) -> i32,
    pub DestroyMenu: unsafe extern "system" fn(HMENU) -> i32,
    pub GetSystemMenu: unsafe extern "system" fn(HWND, i32) -> HMENU,
    pub TrackPopupMenu:
        unsafe extern "system" fn(HMENU, u32, i32, i32, i32, HWND, *const core::ffi::c_void) -> i32,
    pub SetForegroundWindow: unsafe extern "system" fn(HWND) -> i32,

    // Window creation and management
    pub CreateWindowExW: unsafe extern "system" fn(
        u32,        // dwExStyle
        *const u16, // lpClassName
        *const u16, // lpWindowName
        u32,        // dwStyle
        i32,
        i32, // x, y
        i32,
        i32,                    // width, height
        HWND,                   // hWndParent
        HMENU,                  // hMenu
        HINSTANCE,              // hInstance
        *mut core::ffi::c_void, // lpParam
    ) -> HWND,
    pub DestroyWindow: unsafe extern "system" fn(HWND) -> BOOL,
    pub ShowWindow: unsafe extern "system" fn(HWND, i32) -> BOOL,
    pub UpdateWindow: unsafe extern "system" fn(HWND) -> BOOL,
    pub SetWindowPos: unsafe extern "system" fn(HWND, HWND, i32, i32, i32, i32, u32) -> BOOL,
    pub GetClientRect: unsafe extern "system" fn(HWND, *mut RECT) -> BOOL,
    pub GetWindowRect: unsafe extern "system" fn(HWND, *mut RECT) -> BOOL,
    pub InvalidateRect: unsafe extern "system" fn(HWND, *const RECT, BOOL) -> BOOL,

    // Monitors
    pub MonitorFromWindow: unsafe extern "system" fn(HWND, u32) -> HMONITOR,
    pub GetMonitorInfoW: unsafe extern "system" fn(HMONITOR, *mut MONITORINFOEXW) -> BOOL,
    pub EnumDisplayMonitors: unsafe extern "system" fn(
        HDC,
        *const RECT,
        Option<unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL>,
        LPARAM,
    ) -> BOOL,
    /// `lpDevMode` is a `DEVMODEW`.
    pub EnumDisplaySettingsW: unsafe extern "system" fn(*const u16, u32, *mut core::ffi::c_void) -> BOOL,
    pub SystemParametersInfoW: unsafe extern "system" fn(u32, u32, *mut core::ffi::c_void, u32) -> BOOL,
    pub PrintWindow: unsafe extern "system" fn(HWND, HDC, u32) -> BOOL,
    pub GetWindowDC: unsafe extern "system" fn(HWND) -> HDC,
    pub IsIconic: unsafe extern "system" fn(HWND) -> BOOL,
    pub IsWindow: unsafe extern "system" fn(HWND) -> BOOL,
    pub EnumWindows:
        unsafe extern "system" fn(Option<unsafe extern "system" fn(HWND, LPARAM) -> BOOL>, LPARAM) -> BOOL,
    pub GetWindowThreadProcessId: unsafe extern "system" fn(HWND, *mut u32) -> u32,
    /// Windows 7+; `WDA_EXCLUDEFROMCAPTURE` needs Windows 10 2004.
    pub SetWindowDisplayAffinity: Option<unsafe extern "system" fn(HWND, u32) -> BOOL>,
    /// Windows 7+: the affinity a window has now (a capture gives back only what it changed itself).
    pub GetWindowDisplayAffinity: Option<unsafe extern "system" fn(HWND, *mut u32) -> BOOL>,
    pub GetForegroundWindow: unsafe extern "system" fn() -> HWND,
    /// Vista+.
    pub IsProcessDPIAware: Option<unsafe extern "system" fn() -> BOOL>,

    // Window properties
    pub SetWindowLongPtrW: unsafe extern "system" fn(HWND, i32, isize) -> isize,
    pub GetWindowLongPtrW: unsafe extern "system" fn(HWND, i32) -> isize,
    pub SetWindowTextW: unsafe extern "system" fn(HWND, *const u16) -> BOOL,

    // Window class registration
    pub RegisterClassW: unsafe extern "system" fn(*const WNDCLASSW) -> ATOM,
    pub DefWindowProcW: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,

    // Device context
    pub GetDC: unsafe extern "system" fn(HWND) -> HDC,
    pub ReleaseDC: unsafe extern "system" fn(HWND, HDC) -> i32,

    // Cursor and position
    pub GetCursorPos: unsafe extern "system" fn(*mut POINT) -> BOOL,
    /// Screen metrics (`SM_CXSCREEN` / `SM_CYSCREEN` for the eyedropper's
    /// screenshot of the primary monitor).
    pub GetSystemMetrics: unsafe extern "system" fn(i32) -> i32,
    /// The window's region (its input + visual shape) for a transparent
    /// window shaped by its alpha. Takes ownership of the region.
    pub SetWindowRgn: unsafe extern "system" fn(HWND, HRGN, BOOL) -> i32,
    pub ScreenToClient: unsafe extern "system" fn(HWND, *mut POINT) -> BOOL,
    pub ClientToScreen: unsafe extern "system" fn(HWND, *mut POINT) -> BOOL,

    // Button state outside the message stream. After a native caption drag
    // (`WM_NCLBUTTONDOWN`/`HTCAPTION`) USER32's modal move loop swallows the
    // `WM_LBUTTONUP`, so the only way to learn the button came up is to ask.
    pub GetKeyState: unsafe extern "system" fn(i32) -> i16,

    // Needed for WM_NCCALCSIZE on maximized frameless windows to clamp client rects inside the monitor work area.
    pub IsZoomed: unsafe extern "system" fn(HWND) -> BOOL,
    pub SetCapture: unsafe extern "system" fn(HWND) -> HWND,
    pub ReleaseCapture: unsafe extern "system" fn() -> BOOL,
    /// Window owning mouse capture (`NULL` if none), used to ignore `WM_MOUSELEAVE` during captured drags.
    pub GetCapture: unsafe extern "system" fn() -> HWND,
    pub LoadCursorW: unsafe extern "system" fn(HINSTANCE, *const u16) -> HCURSOR,
    pub SetCursor: unsafe extern "system" fn(HCURSOR) -> HCURSOR,
    /// Confine the cursor to a screen rectangle; `null` releases it.
    pub ClipCursor: unsafe extern "system" fn(*const RECT) -> BOOL,
    /// Extra injector info for the current message (distinguishes pen/touch from mouse).
    pub GetMessageExtraInfo: unsafe extern "system" fn() -> isize,
    pub RegisterRawInputDevices: unsafe extern "system" fn(*const RAWINPUTDEVICE, u32, u32) -> BOOL,
    /// Returns bytes written, or `u32::MAX` on error (not a `BOOL`).
    pub GetRawInputData:
        unsafe extern "system" fn(isize, u32, *mut core::ffi::c_void, *mut u32, u32) -> u32,
    /// Enumerate every raw-input device. `None` buffer = "how many?".
    pub GetRawInputDeviceList:
        unsafe extern "system" fn(*mut RAWINPUTDEVICELIST, *mut u32, u32) -> u32,
    /// Per-device info: `RIDI_DEVICEINFO` gives vid/pid/usage,
    /// `RIDI_DEVICENAME` the interface path.
    pub GetRawInputDeviceInfoW:
        unsafe extern "system" fn(isize, u32, *mut core::ffi::c_void, *mut u32) -> u32,
    /// Adjusts the process-wide cursor visibility counter; every hide must be paired with a show.
    pub ShowCursor: unsafe extern "system" fn(BOOL) -> i32,
    pub TrackMouseEvent: unsafe extern "system" fn(*mut TRACKMOUSEEVENT) -> BOOL,

    // Keyboard
    /// Reads all 256 virtual-key states (high bit = down) to resync pressed keys after focus changes (e.g., Alt+Tab).
    pub GetKeyboardState: unsafe extern "system" fn(*mut u8) -> BOOL,

    // Pointer input (touch + pen, Windows 8+). Optional — None on older Windows.
    pub GetPointerType: Option<unsafe extern "system" fn(u32, *mut u32) -> BOOL>,
    /// Touch gestures (Windows 7+). Optional for the same reason the pointer
    /// functions are: the symbol is absent on older Windows and resolving it
    /// eagerly would fail the whole user32 load.
    pub GetGestureInfo: Option<unsafe extern "system" fn(isize, *mut GESTUREINFO) -> BOOL>,
    pub CloseGestureInfoHandle: Option<unsafe extern "system" fn(isize) -> BOOL>,
    pub GetPointerPenInfo:
        Option<unsafe extern "system" fn(u32, *mut winapi::um::winuser::POINTER_PEN_INFO) -> BOOL>,
    pub GetPointerTouchInfo: Option<
        unsafe extern "system" fn(u32, *mut winapi::um::winuser::POINTER_TOUCH_INFO) -> BOOL,
    >,

    /// The opacity of a `WS_EX_LAYERED` window (`LWA_ALPHA`).
    pub SetLayeredWindowAttributes: unsafe extern "system" fn(HWND, u32, u8, u32) -> BOOL,

    // Messages
    pub SendMessageW: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    /// Creates an `HICON` from `ICONINFO` (expects straight-alpha 32bpp color bitmap, unlike `AlphaBlend`).
    pub CreateIconIndirect: unsafe extern "system" fn(*const IconInfo) -> HICON,
    /// Destroys an `HICON`; callers must destroy both the previous icon returned by `WM_SETICON` and their own on teardown.
    pub DestroyIcon: unsafe extern "system" fn(HICON) -> BOOL,
    pub PostMessageW: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> BOOL,
    pub GetMessageW: unsafe extern "system" fn(*mut MSG, HWND, u32, u32) -> BOOL,
    pub PeekMessageW: unsafe extern "system" fn(*mut MSG, HWND, u32, u32, u32) -> BOOL,
    pub TranslateMessage: unsafe extern "system" fn(*const MSG) -> BOOL,
    pub DispatchMessageW: unsafe extern "system" fn(*const MSG) -> LRESULT,
    pub WaitMessage: unsafe extern "system" fn() -> BOOL,

    // Timers
    pub SetTimer: unsafe extern "system" fn(HWND, usize, u32, *const core::ffi::c_void) -> usize,
    pub KillTimer: unsafe extern "system" fn(HWND, usize) -> BOOL,
}

/// `ICONINFO` (`fIcon = TRUE` for icons, `FALSE` for cursors); caller retains ownership of both bitmaps since `CreateIconIndirect` copies them.
#[repr(C)]
pub struct IconInfo {
    pub fIcon: BOOL,
    pub xHotspot: u32,
    pub yHotspot: u32,
    pub hbmMask: *mut core::ffi::c_void,
    pub hbmColor: *mut core::ffi::c_void,
}

/// Win32 gdi32.dll function pointers for brushes, regions, and pixel blitting
#[derive(Copy, Clone)]
pub struct Gdi32Functions {
    pub CreateSolidBrush: unsafe extern "system" fn(u32) -> HBRUSH,
    /// Creates a bitmap (used for the 1bpp `ICONINFO` AND mask, supplied zeroed for 32bpp color icons).
    pub CreateBitmap: unsafe extern "system" fn(
        i32,
        i32,
        u32,
        u32,
        *const core::ffi::c_void,
    ) -> *mut core::ffi::c_void,
    pub DeleteObject: unsafe extern "system" fn(*mut core::ffi::c_void) -> BOOL,
    pub CreateCompatibleBitmap: unsafe extern "system" fn(HDC, i32, i32) -> *mut core::ffi::c_void,
    /// `lpbmi` is a `BITMAPINFO`.
    pub GetDIBits: unsafe extern "system" fn(
        HDC,
        *mut core::ffi::c_void,
        u32,
        u32,
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        u32,
    ) -> i32,
    /// Create a rectangular region - used for DwmEnableBlurBehindWindow
    /// CreateRectRgn(0, 0, -1, -1) creates a minimal region for transparent backgrounds
    pub CreateRectRgn: unsafe extern "system" fn(i32, i32, i32, i32) -> HRGN,
    /// (dest, src1, src2, mode) - `RGN_OR` unions the alpha-shape rects.
    pub CombineRgn: unsafe extern "system" fn(HRGN, HRGN, HRGN, i32) -> i32,
    /// StretchDIBits - blit pixel data from memory to device context (for CPU rendering)
    /// (hdc, xDest, yDest, wDest, hDest, xSrc, ySrc, wSrc, hSrc, lpBits, lpBmi, iUsage, dwRop)
    pub StretchDIBits: unsafe extern "system" fn(
        HDC,
        i32,
        i32,
        i32,
        i32,
        i32,
        i32,
        i32,
        i32,
        *const core::ffi::c_void,
        *const BitmapInfoHeader,
        u32,
        u32,
    ) -> i32,
    /// Creates a persistent DIB section backbuffer (`lpbmi` points to `BitmapInfoBitfields` cast as `BitmapInfoHeader`).
    pub CreateDIBSection: unsafe extern "system" fn(
        HDC,
        *const BitmapInfoHeader,
        u32,
        *mut *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        u32,
    ) -> *mut core::ffi::c_void,
    pub CreateCompatibleDC: unsafe extern "system" fn(HDC) -> HDC,
    pub SelectObject:
        unsafe extern "system" fn(HDC, *mut core::ffi::c_void) -> *mut core::ffi::c_void,
    /// (dst, x, y, w, h, src, xSrc, ySrc, rop)
    pub BitBlt: unsafe extern "system" fn(HDC, i32, i32, i32, i32, HDC, i32, i32, u32) -> BOOL,
    pub DeleteDC: unsafe extern "system" fn(HDC) -> BOOL,
    /// Reads one pixel as `COLORREF` (`0x00BBGGRR`) to verify RGBA-mask DIB section ordering.
    pub GetPixel: unsafe extern "system" fn(HDC, i32, i32) -> u32,
    pub GetDeviceCaps: unsafe extern "system" fn(HDC, i32) -> i32,
    pub ChoosePixelFormat: unsafe extern "system" fn(HDC, *const PIXELFORMATDESCRIPTOR) -> i32,
    pub DescribePixelFormat:
        unsafe extern "system" fn(HDC, i32, u32, *mut PIXELFORMATDESCRIPTOR) -> i32,
    pub SetPixelFormat: unsafe extern "system" fn(HDC, i32, *const PIXELFORMATDESCRIPTOR) -> BOOL,
    pub SwapBuffers: unsafe extern "system" fn(HDC) -> BOOL,
}

/// `biCompression` value indicating channel masks follow the `BITMAPINFOHEADER`.
pub const BI_BITFIELDS: u32 = 3;

/// `BITMAPINFO` with the three BI_BITFIELDS channel masks (#27). GDI reads
/// the masks from the bytes immediately after the header, which is exactly
/// this layout.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct BitmapInfoBitfields {
    pub header: BitmapInfoHeader,
    /// red, green, blue masks (alpha is implied by the remaining byte).
    pub masks: [u32; 3],
}

/// `BITMAPINFOHEADER` describing source pixel format for `StretchDIBits`.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct BitmapInfoHeader {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32, // negative = top-down DIB
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32, // BI_RGB = 0
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}

/// DIB_RGB_COLORS - color table contains literal RGB values
pub const DIB_RGB_COLORS: u32 = 0;
/// `SRCCOPY` raster operation (copy source to destination).
pub const SRCCOPY: u32 = 0x00CC0020;

/// `HRGN` region handle.
pub type HRGN = *mut core::ffi::c_void;

/// Win32 imm32.dll function pointers for IME (Input Method Editor)
#[derive(Copy, Clone)]
pub struct Imm32Functions {
    pub ImmGetContext: unsafe extern "system" fn(HWND) -> HIMC,
    pub ImmReleaseContext: unsafe extern "system" fn(HWND, HIMC) -> BOOL,
    pub ImmGetCompositionStringW:
        unsafe extern "system" fn(HIMC, u32, *mut core::ffi::c_void, u32) -> i32,
    pub ImmSetCompositionWindow: unsafe extern "system" fn(HIMC, *const COMPOSITIONFORM) -> BOOL,
    /// Positions the IME candidate list (`ImmSetCompositionWindow` moves only the preedit window).
    pub ImmSetCandidateWindow: unsafe extern "system" fn(HIMC, *const CANDIDATEFORM) -> BOOL,
    /// Associates or dissociates an IME context (`NULL` disables IME for the window), returning the previous context.
    pub ImmAssociateContext: unsafe extern "system" fn(HWND, HIMC) -> HIMC,
}

/// Win32 shell32.dll function pointers for drag-and-drop
#[derive(Copy, Clone)]
pub struct Shell32Functions {
    pub DragAcceptFiles: unsafe extern "system" fn(HWND, BOOL),
    pub DragQueryFileW: unsafe extern "system" fn(HDROP, UINT, *mut u16, UINT) -> UINT,
    pub DragQueryPoint: unsafe extern "system" fn(HDROP, *mut POINT) -> BOOL,
    pub DragFinish: unsafe extern "system" fn(HDROP),
}

/// Win32 kernel32.dll function pointers for power management and module handles
#[derive(Copy, Clone)]
pub struct Kernel32Functions {
    pub SetThreadExecutionState: unsafe extern "system" fn(u32) -> u32,
    pub GetModuleHandleW: unsafe extern "system" fn(*const u16) -> HINSTANCE,
}

// DWM (Desktop Window Manager) API for Windows 11 transparency effects

/// DWM_SYSTEMBACKDROP_TYPE enum (Windows 11 22H2+)
/// Used with DWMWA_SYSTEMBACKDROP_TYPE to set Mica/Acrylic effects
#[repr(i32)]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum DWM_SYSTEMBACKDROP_TYPE {
    /// Let DWM automatically decide the system backdrop
    DWMSBT_AUTO = 0,
    /// No system backdrop (use for transparent windows)
    DWMSBT_NONE = 1,
    /// Mica effect (main window material)
    DWMSBT_MAINWINDOW = 2,
    /// Acrylic effect (transient/popup material)
    DWMSBT_TRANSIENTWINDOW = 3,
    /// Mica Alt effect (tabbed window material)
    DWMSBT_TABBEDWINDOW = 4,
}

/// `DWMWINDOWATTRIBUTE` constants for `DwmSetWindowAttribute`.
pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
/// Windows 11: how the corners of a window are drawn.
pub const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
/// Its value for the small radius of a tooltip.
pub const DWMWCP_ROUNDSMALL: i32 = 3;
/// Windows 11: the colour (`COLORREF`) of the line around a window.
pub const DWMWA_BORDER_COLOR: u32 = 34;

/// `MARGINS` structure for `DwmExtendFrameIntoClientArea`.
#[repr(C)]
#[derive(Debug, Copy, Clone, Default)]
pub struct MARGINS {
    pub cxLeftWidth: i32,
    pub cxRightWidth: i32,
    pub cyTopHeight: i32,
    pub cyBottomHeight: i32,
}

impl MARGINS {
    /// Create margins that extend the frame into the entire client area
    /// This is required for Mica/Acrylic effects to work
    pub const fn full_window() -> Self {
        Self {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        }
    }
}

/// `DWM_BLURBEHIND` structure for `DwmEnableBlurBehindWindow` (OpenGL transparent backgrounds).
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct DWM_BLURBEHIND {
    pub dwFlags: u32,
    pub fEnable: i32,                     // BOOL
    pub hRgnBlur: *mut core::ffi::c_void, // HRGN
    pub fTransitionOnMaximized: i32,      // BOOL
}

impl Default for DWM_BLURBEHIND {
    fn default() -> Self {
        Self {
            dwFlags: 0,
            fEnable: 0,
            hRgnBlur: std::ptr::null_mut(),
            fTransitionOnMaximized: 0,
        }
    }
}

/// DWM_BB flags for DWM_BLURBEHIND.dwFlags
pub const DWM_BB_ENABLE: u32 = 0x00000001;
pub const DWM_BB_BLURREGION: u32 = 0x00000002;
pub const DWM_BB_TRANSITIONONMAXIMIZED: u32 = 0x00000004;

/// Dwmapi.dll function pointers for Desktop Window Manager effects
#[derive(Copy, Clone)]
pub struct DwmapiFunctions {
    /// Set window attributes (backdrop type, dark mode, etc.)
    pub DwmSetWindowAttribute: unsafe extern "system" fn(
        hwnd: HWND,
        dwAttribute: u32,
        pvAttribute: *const core::ffi::c_void,
        cbAttribute: u32,
    ) -> HRESULT,
    /// Extend the window frame into the client area (required for Mica/Acrylic)
    pub DwmExtendFrameIntoClientArea:
        unsafe extern "system" fn(hwnd: HWND, pMarInset: *const MARGINS) -> HRESULT,
    /// Enable blur-behind effect for transparent backgrounds
    /// This is the key function for making OpenGL windows transparent
    pub DwmEnableBlurBehindWindow:
        unsafe extern "system" fn(hwnd: HWND, pBlurBehind: *const DWM_BLURBEHIND) -> HRESULT,
    /// Flush the DWM compositor - blocks until the current frame is presented
    /// Critical for avoiding black flash when showing window after first render
    pub DwmFlush: unsafe extern "system" fn() -> HRESULT,
    pub DwmGetWindowAttribute: unsafe extern "system" fn(
        hwnd: HWND,
        dwAttribute: u32,
        pvAttribute: *mut core::ffi::c_void,
        cbAttribute: u32,
    ) -> HRESULT,
}

/// shcore.dll (Windows 8.1+).
#[derive(Copy, Clone)]
pub struct ShcoreFunctions {
    pub GetDpiForMonitor: unsafe extern "system" fn(HMONITOR, u32, *mut u32, *mut u32) -> HRESULT,
}

/// advapi32.dll.
#[derive(Copy, Clone)]
pub struct Advapi32Functions {
    /// `hkey` is an `HKEY`; returns an `LSTATUS`.
    pub RegGetValueW: unsafe extern "system" fn(
        isize,
        *const u16,
        *const u16,
        u32,
        *mut u32,
        *mut core::ffi::c_void,
        *mut u32,
    ) -> i32,
    pub CredWriteW: unsafe extern "system" fn(*mut CREDENTIALW, u32) -> BOOL,
    pub CredReadW: unsafe extern "system" fn(*const u16, u32, u32, *mut *mut CREDENTIALW) -> BOOL,
    pub CredDeleteW: unsafe extern "system" fn(*const u16, u32, u32) -> BOOL,
    /// The filter, the flags, and where the count and the list go; the list is freed with `CredFree`.
    pub CredEnumerateW: unsafe extern "system" fn(*const u16, u32, *mut u32, *mut *mut *mut CREDENTIALW) -> BOOL,
    pub CredFree: unsafe extern "system" fn(*mut core::ffi::c_void),
}

/// opengl32.dll. Without it only the CPU renderer is available.
#[derive(Copy, Clone)]
pub struct Opengl32Functions {
    pub wglCreateContext: unsafe extern "system" fn(HDC) -> HGLRC,
    pub wglDeleteContext: unsafe extern "system" fn(HGLRC) -> BOOL,
    pub wglMakeCurrent: unsafe extern "system" fn(HDC, HGLRC) -> BOOL,
    pub wglGetProcAddress: unsafe extern "system" fn(*const i8) -> *mut core::ffi::c_void,
    /// The context current on the calling thread (null: none), and the DC it
    /// is bound to: what a window's teardown gives back once its own GL
    /// work is done.
    pub wglGetCurrentContext: unsafe extern "system" fn() -> HGLRC,
    pub wglGetCurrentDC: unsafe extern "system" fn() -> HDC,
}

/// Dynamically loaded Win32 DLLs and function tables (`Arc`-wrapped so clones keep handles alive until all holders drop).
#[derive(Clone)]
pub struct Win32Libraries {
    pub user32_dll: Option<Arc<DynamicLibrary>>,
    pub user32: User32Functions,
    pub gdi32_dll: Option<Arc<DynamicLibrary>>,
    pub gdi32: Gdi32Functions,
    pub imm32_dll: Option<Arc<DynamicLibrary>>,
    pub imm32: Option<Imm32Functions>,
    pub shell32_dll: Option<Arc<DynamicLibrary>>,
    pub shell32: Option<Shell32Functions>,
    pub kernel32_dll: Option<Arc<DynamicLibrary>>,
    pub kernel32: Option<Kernel32Functions>,
    pub dwmapi: Option<Arc<DynamicLibrary>>,
    /// DWM functions for Windows 11 transparency effects (Mica, Acrylic)
    pub dwmapi_funcs: Option<DwmapiFunctions>,
    pub shcore_dll: Option<Arc<DynamicLibrary>>,
    pub shcore: Option<ShcoreFunctions>,
    pub advapi32_dll: Option<Arc<DynamicLibrary>>,
    pub advapi32: Option<Advapi32Functions>,
    pub opengl32_dll: Option<Arc<DynamicLibrary>>,
    pub opengl32: Option<Opengl32Functions>,
}

struct SharedWin32Libraries(Win32Libraries);
// Function pointers and module handles stay valid for the process lifetime and
// the Win32 functions behind them may be called from any thread.
unsafe impl Send for SharedWin32Libraries {}
unsafe impl Sync for SharedWin32Libraries {}

impl Win32Libraries {
    /// A process-wide instance for code that runs without a window (monitor
    /// enumeration, screenshots). `None` if user32/gdi32 cannot be loaded.
    pub fn shared() -> Option<&'static Win32Libraries> {
        static SHARED: std::sync::OnceLock<Option<SharedWin32Libraries>> = std::sync::OnceLock::new();
        SHARED
            .get_or_init(|| Win32Libraries::load().ok().map(SharedWin32Libraries))
            .as_ref()
            .map(|s| &s.0)
    }

    pub fn load() -> Result<Self, DlError> {
        let user32_dll = DynamicLibrary::load("user32.dll")?;
        let gdi32_dll = DynamicLibrary::load("gdi32.dll")?;

        // Load function pointers from user32.dll
        let user32 = unsafe {
            User32Functions {
                // Menu functions
                CreateMenu: user32_dll.get_symbol("CreateMenu")?,
                CreatePopupMenu: user32_dll.get_symbol("CreatePopupMenu")?,
                AppendMenuW: user32_dll.get_symbol("AppendMenuW")?,
                SetMenu: user32_dll.get_symbol("SetMenu")?,
                DrawMenuBar: user32_dll.get_symbol("DrawMenuBar")?,
                DestroyMenu: user32_dll.get_symbol("DestroyMenu")?,
                GetSystemMenu: user32_dll.get_symbol("GetSystemMenu")?,
                TrackPopupMenu: user32_dll.get_symbol("TrackPopupMenu")?,
                SetForegroundWindow: user32_dll.get_symbol("SetForegroundWindow")?,

                // Window creation
                CreateWindowExW: user32_dll.get_symbol("CreateWindowExW")?,
                DestroyWindow: user32_dll.get_symbol("DestroyWindow")?,
                ShowWindow: user32_dll.get_symbol("ShowWindow")?,
                UpdateWindow: user32_dll.get_symbol("UpdateWindow")?,
                SetWindowPos: user32_dll.get_symbol("SetWindowPos")?,
                GetClientRect: user32_dll.get_symbol("GetClientRect")?,
                GetWindowRect: user32_dll.get_symbol("GetWindowRect")?,
                InvalidateRect: user32_dll.get_symbol("InvalidateRect")?,

                // Monitors
                MonitorFromWindow: user32_dll.get_symbol("MonitorFromWindow")?,
                GetMonitorInfoW: user32_dll.get_symbol("GetMonitorInfoW")?,
                EnumDisplayMonitors: user32_dll.get_symbol("EnumDisplayMonitors")?,
                EnumDisplaySettingsW: user32_dll.get_symbol("EnumDisplaySettingsW")?,
                SystemParametersInfoW: user32_dll.get_symbol("SystemParametersInfoW")?,
                PrintWindow: user32_dll.get_symbol("PrintWindow")?,
                GetWindowDC: user32_dll.get_symbol("GetWindowDC")?,
                IsIconic: user32_dll.get_symbol("IsIconic")?,
                IsWindow: user32_dll.get_symbol("IsWindow")?,
                EnumWindows: user32_dll.get_symbol("EnumWindows")?,
                GetWindowThreadProcessId: user32_dll.get_symbol("GetWindowThreadProcessId")?,
                SetWindowDisplayAffinity: user32_dll.get_symbol("SetWindowDisplayAffinity").ok(),
                GetWindowDisplayAffinity: user32_dll.get_symbol("GetWindowDisplayAffinity").ok(),
                GetForegroundWindow: user32_dll.get_symbol("GetForegroundWindow")?,
                IsProcessDPIAware: user32_dll.get_symbol("IsProcessDPIAware").ok(),

                // Fall back to SetWindowLongW/GetWindowLongW on 32-bit Windows where *PtrW may not be exported.
                SetWindowLongPtrW: user32_dll
                    .get_symbol("SetWindowLongPtrW")
                    .or_else(|_| user32_dll.get_symbol("SetWindowLongW"))?,
                GetWindowLongPtrW: user32_dll
                    .get_symbol("GetWindowLongPtrW")
                    .or_else(|_| user32_dll.get_symbol("GetWindowLongW"))?,
                SetWindowTextW: user32_dll.get_symbol("SetWindowTextW")?,

                // Window class
                RegisterClassW: user32_dll.get_symbol("RegisterClassW")?,
                DefWindowProcW: user32_dll.get_symbol("DefWindowProcW")?,

                // Device context
                GetDC: user32_dll.get_symbol("GetDC")?,
                ReleaseDC: user32_dll.get_symbol("ReleaseDC")?,

                // Cursor
                GetCursorPos: user32_dll.get_symbol("GetCursorPos")?,
                GetSystemMetrics: user32_dll.get_symbol("GetSystemMetrics")?,
                SetWindowRgn: user32_dll.get_symbol("SetWindowRgn")?,
                ScreenToClient: user32_dll.get_symbol("ScreenToClient")?,
                ClientToScreen: user32_dll.get_symbol("ClientToScreen")?,

                // Button state + frameless geometry (both since XP).
                GetKeyState: user32_dll.get_symbol("GetKeyState")?,
                IsZoomed: user32_dll.get_symbol("IsZoomed")?,
                SetCapture: user32_dll.get_symbol("SetCapture")?,
                ReleaseCapture: user32_dll.get_symbol("ReleaseCapture")?,
                GetCapture: user32_dll.get_symbol("GetCapture")?,
                LoadCursorW: user32_dll.get_symbol("LoadCursorW")?,
                SetCursor: user32_dll.get_symbol("SetCursor")?,
                ClipCursor: user32_dll.get_symbol("ClipCursor")?,
                GetMessageExtraInfo: user32_dll.get_symbol("GetMessageExtraInfo")?,
                RegisterRawInputDevices: user32_dll.get_symbol("RegisterRawInputDevices")?,
                GetRawInputData: user32_dll.get_symbol("GetRawInputData")?,
                GetRawInputDeviceList: user32_dll.get_symbol("GetRawInputDeviceList")?,
                GetRawInputDeviceInfoW: user32_dll.get_symbol("GetRawInputDeviceInfoW")?,
                ShowCursor: user32_dll.get_symbol("ShowCursor")?,
                TrackMouseEvent: user32_dll.get_symbol("TrackMouseEvent")?,

                // Keyboard
                GetKeyboardState: user32_dll.get_symbol("GetKeyboardState")?,

                // Pointer input (optional)
                GetPointerType: user32_dll.get_symbol("GetPointerType").ok(),
                GetGestureInfo: user32_dll.get_symbol("GetGestureInfo").ok(),
                CloseGestureInfoHandle: user32_dll.get_symbol("CloseGestureInfoHandle").ok(),
                GetPointerPenInfo: user32_dll.get_symbol("GetPointerPenInfo").ok(),
                GetPointerTouchInfo: user32_dll.get_symbol("GetPointerTouchInfo").ok(),

                // Messages
                SetLayeredWindowAttributes: user32_dll.get_symbol("SetLayeredWindowAttributes")?,
                SendMessageW: user32_dll.get_symbol("SendMessageW")?,
                CreateIconIndirect: user32_dll.get_symbol("CreateIconIndirect")?,
                DestroyIcon: user32_dll.get_symbol("DestroyIcon")?,
                PostMessageW: user32_dll.get_symbol("PostMessageW")?,
                GetMessageW: user32_dll.get_symbol("GetMessageW")?,
                PeekMessageW: user32_dll.get_symbol("PeekMessageW")?,
                TranslateMessage: user32_dll.get_symbol("TranslateMessage")?,
                DispatchMessageW: user32_dll.get_symbol("DispatchMessageW")?,
                WaitMessage: user32_dll.get_symbol("WaitMessage")?,

                // Timers
                SetTimer: user32_dll.get_symbol("SetTimer")?,
                KillTimer: user32_dll.get_symbol("KillTimer")?,
            }
        };

        // Load function pointers from gdi32.dll
        let gdi32 = unsafe {
            Gdi32Functions {
                CreateSolidBrush: gdi32_dll.get_symbol("CreateSolidBrush")?,
                CreateBitmap: gdi32_dll.get_symbol("CreateBitmap")?,
                DeleteObject: gdi32_dll.get_symbol("DeleteObject")?,
                CreateCompatibleBitmap: gdi32_dll.get_symbol("CreateCompatibleBitmap")?,
                GetDIBits: gdi32_dll.get_symbol("GetDIBits")?,
                CreateRectRgn: gdi32_dll.get_symbol("CreateRectRgn")?,
                CombineRgn: gdi32_dll.get_symbol("CombineRgn")?,
                StretchDIBits: gdi32_dll.get_symbol("StretchDIBits")?,
                CreateDIBSection: gdi32_dll.get_symbol("CreateDIBSection")?,
                CreateCompatibleDC: gdi32_dll.get_symbol("CreateCompatibleDC")?,
                SelectObject: gdi32_dll.get_symbol("SelectObject")?,
                BitBlt: gdi32_dll.get_symbol("BitBlt")?,
                DeleteDC: gdi32_dll.get_symbol("DeleteDC")?,
                GetPixel: gdi32_dll.get_symbol("GetPixel")?,
                GetDeviceCaps: gdi32_dll.get_symbol("GetDeviceCaps")?,
                ChoosePixelFormat: gdi32_dll.get_symbol("ChoosePixelFormat")?,
                DescribePixelFormat: gdi32_dll.get_symbol("DescribePixelFormat")?,
                SetPixelFormat: gdi32_dll.get_symbol("SetPixelFormat")?,
                SwapBuffers: gdi32_dll.get_symbol("SwapBuffers")?,
            }
        };

        // Try to load function pointers from shell32.dll (optional - for drag-and-drop)
        let shell32_dll = DynamicLibrary::load("shell32.dll").ok();
        let shell32 = shell32_dll.as_ref().and_then(|dll| unsafe {
            Some(Shell32Functions {
                DragAcceptFiles: dll.get_symbol("DragAcceptFiles").ok()?,
                DragQueryFileW: dll.get_symbol("DragQueryFileW").ok()?,
                DragQueryPoint: dll.get_symbol("DragQueryPoint").ok()?,
                DragFinish: dll.get_symbol("DragFinish").ok()?,
            })
        });

        // Try to load function pointers from imm32.dll (optional - for IME)
        let imm32_dll = DynamicLibrary::load("imm32.dll").ok();
        let imm32 = imm32_dll.as_ref().and_then(|dll| unsafe {
            Some(Imm32Functions {
                ImmGetContext: dll.get_symbol("ImmGetContext").ok()?,
                ImmReleaseContext: dll.get_symbol("ImmReleaseContext").ok()?,
                ImmGetCompositionStringW: dll.get_symbol("ImmGetCompositionStringW").ok()?,
                ImmSetCompositionWindow: dll.get_symbol("ImmSetCompositionWindow").ok()?,
                ImmSetCandidateWindow: dll.get_symbol("ImmSetCandidateWindow").ok()?,
                ImmAssociateContext: dll.get_symbol("ImmAssociateContext").ok()?,
            })
        });

        // Try to load function pointers from kernel32.dll (optional - for power management)
        let kernel32_dll = DynamicLibrary::load("kernel32.dll").ok();
        let kernel32 = kernel32_dll.as_ref().and_then(|dll| unsafe {
            Some(Kernel32Functions {
                SetThreadExecutionState: dll.get_symbol("SetThreadExecutionState").ok()?,
                GetModuleHandleW: dll.get_symbol("GetModuleHandleW").ok()?,
            })
        });

        // Each optional group above silently disables a whole user-visible
        // capability when absent (the call sites just `return` on None). Say
        // which capability is gone, once per process — load() runs per window.
        {
            static ANNOUNCE_OPTIONAL: std::sync::Once = std::sync::Once::new();
            let pointer_missing = user32.GetPointerType.is_none()
                || user32.GetPointerPenInfo.is_none()
                || user32.GetPointerTouchInfo.is_none();
            let shell32_missing = shell32.is_none();
            let imm32_missing = imm32.is_none();
            let kernel32_missing = kernel32.is_none();
            ANNOUNCE_OPTIONAL.call_once(|| {
                if pointer_missing {
                    crate::plog_warn!(
                        "[Win32] GetPointer* APIs unavailable (pre-Windows 8 user32?) — pen/touch \
                         input will NOT work (mouse unaffected)"
                    );
                }
                if shell32_missing {
                    crate::plog_warn!(
                        "[Win32] shell32.dll drag-and-drop symbols unavailable — file \
                         drag-and-drop onto windows is disabled"
                    );
                }
                if imm32_missing {
                    crate::plog_warn!(
                        "[Win32] imm32.dll IME symbols unavailable — input-method composition \
                         (CJK text entry) is disabled"
                    );
                }
                if kernel32_missing {
                    crate::plog_warn!(
                        "[Win32] kernel32 SetThreadExecutionState unavailable — screensaver/sleep \
                         suppression is disabled"
                    );
                }
            });
        }

        // Try to load function pointers from dwmapi.dll (optional - for Windows 11 transparency)
        let dwmapi = DynamicLibrary::load("dwmapi.dll").ok();
        let dwmapi_funcs = if let Some(ref dll) = dwmapi {
            unsafe {
                let funcs = (|| -> Option<DwmapiFunctions> {
                    Some(DwmapiFunctions {
                        DwmSetWindowAttribute: dll.get_symbol("DwmSetWindowAttribute").ok()?,
                        DwmExtendFrameIntoClientArea: dll
                            .get_symbol("DwmExtendFrameIntoClientArea")
                            .ok()?,
                        DwmEnableBlurBehindWindow: dll
                            .get_symbol("DwmEnableBlurBehindWindow")
                            .ok()?,
                        DwmFlush: dll.get_symbol("DwmFlush").ok()?,
                        DwmGetWindowAttribute: dll.get_symbol("DwmGetWindowAttribute").ok()?,
                    })
                })();
                if funcs.is_some() {
                    log_debug!(
                        LogCategory::Platform,
                        "Loaded dwmapi.dll - DWM transparency effects available"
                    );
                } else {
                    log_debug!(
                        LogCategory::Platform,
                        "dwmapi.dll loaded but DWM functions not found"
                    );
                }
                funcs
            }
        } else {
            None
        };

        let shcore_dll = DynamicLibrary::load("shcore.dll").ok();
        let shcore = shcore_dll.as_ref().and_then(|dll| unsafe {
            Some(ShcoreFunctions {
                GetDpiForMonitor: dll.get_symbol("GetDpiForMonitor").ok()?,
            })
        });
        let advapi32_dll = DynamicLibrary::load("advapi32.dll").ok();
        let advapi32 = advapi32_dll.as_ref().and_then(|dll| unsafe {
            Some(Advapi32Functions {
                RegGetValueW: dll.get_symbol("RegGetValueW").ok()?,
                CredWriteW: dll.get_symbol("CredWriteW").ok()?,
                CredReadW: dll.get_symbol("CredReadW").ok()?,
                CredDeleteW: dll.get_symbol("CredDeleteW").ok()?,
                CredEnumerateW: dll.get_symbol("CredEnumerateW").ok()?,
                CredFree: dll.get_symbol("CredFree").ok()?,
            })
        });
        let opengl32_dll = DynamicLibrary::load("opengl32.dll").ok();
        let opengl32 = opengl32_dll.as_ref().and_then(|dll| unsafe {
            Some(Opengl32Functions {
                wglCreateContext: dll.get_symbol("wglCreateContext").ok()?,
                wglDeleteContext: dll.get_symbol("wglDeleteContext").ok()?,
                wglMakeCurrent: dll.get_symbol("wglMakeCurrent").ok()?,
                wglGetProcAddress: dll.get_symbol("wglGetProcAddress").ok()?,
                wglGetCurrentContext: dll.get_symbol("wglGetCurrentContext").ok()?,
                wglGetCurrentDC: dll.get_symbol("wglGetCurrentDC").ok()?,
            })
        });

        Ok(Self {
            user32_dll: Some(Arc::new(user32_dll)),
            user32,
            gdi32_dll: Some(Arc::new(gdi32_dll)),
            gdi32,
            imm32_dll: imm32_dll.map(Arc::new),
            imm32,
            shell32_dll: shell32_dll.map(Arc::new),
            shell32,
            kernel32_dll: kernel32_dll.map(Arc::new),
            kernel32,
            dwmapi: dwmapi.map(Arc::new),
            dwmapi_funcs,
            shcore_dll: shcore_dll.map(Arc::new),
            shcore,
            advapi32_dll: advapi32_dll.map(Arc::new),
            advapi32,
            opengl32_dll: opengl32_dll.map(Arc::new),
            opengl32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "windows")]
    #[cfg_attr(miri, ignore = "Miri does not load libraries")]
    fn test_load_user32() {
        let lib = DynamicLibrary::load("user32.dll").unwrap();
        assert!(lib.handle().is_some());
    }
}

/// `GESTUREINFO` (`winuser.h`) carrying gesture ID, screen anchor point, and ID-specific 64-bit argument.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct GESTUREINFO {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub dwID: u32,
    pub hwndTarget: HWND,
    pub ptsLocation_x: i16,
    pub ptsLocation_y: i16,
    pub dwInstanceID: u32,
    pub dwSequenceID: u32,
    pub ullArguments: u64,
    pub cbExtraArgs: u32,
}

/// `WM_GESTURE` ids.
pub const GID_BEGIN: u32 = 1;
pub const GID_END: u32 = 2;
pub const GID_ZOOM: u32 = 3;
pub const GID_PAN: u32 = 4;
pub const GID_ROTATE: u32 = 5;
pub const GID_TWOFINGERTAP: u32 = 6;
pub const GID_PRESSANDTAP: u32 = 7;

/// `GESTUREINFO.dwFlags`: first message of the gesture.
pub const GF_BEGIN: u32 = 0x0000_0001;
/// `GESTUREINFO.dwFlags`: last message of the gesture.
pub const GF_END: u32 = 0x0000_0004;
