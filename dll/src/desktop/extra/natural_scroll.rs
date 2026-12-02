//! Platform natural-scrolling preference read at startup for `AppConfig::natural_scroll = System`.
//!
//! Desktop platforms already apply this preference to scroll deltas, so this only queries the OS setting:
//! - macOS: `NSUserDefaults` `com.apple.swipescrolldirection` (absent key defaults to `true`).
//! - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad\ScrollDirection` (`0` = natural, `0x100` = reversed).
//! - Wayland: reported per pointer via `wl_pointer.axis_relative_direction` in the Wayland backend.
//! - Other platforms (X11, Android, iOS): returns `None`.

/// The platform's preference: `Some(true)` natural, `Some(false)` classic,
/// `None` unknown.
#[must_use]
pub fn read_system_preference() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        return macos();
    }
    #[cfg(target_os = "windows")]
    {
        return windows();
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(target_os = "macos")]
fn macos() -> Option<bool> {
    use objc::{class, msg_send, runtime::Object, sel, sel_impl};
    unsafe {
        let defaults: *mut Object = msg_send![class!(NSUserDefaults), standardUserDefaults];
        if defaults.is_null() {
            return None;
        }
        let key: *mut Object = msg_send![
            class!(NSString),
            stringWithUTF8String: b"com.apple.swipescrolldirection\0".as_ptr()
        ];
        if key.is_null() {
            return None;
        }
        // Absent key = the system default, which is natural scrolling ON.
        let present: *mut Object = msg_send![defaults, objectForKey: key];
        if present.is_null() {
            return Some(true);
        }
        let natural: bool = msg_send![defaults, boolForKey: key];
        Some(natural)
    }
}

#[cfg(target_os = "windows")]
fn windows() -> Option<bool> {
    const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    let advapi32 = crate::desktop::shell2::windows::dlopen::Win32Libraries::shared()?.advapi32?;
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\PrecisionTouchPad"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let name: Vec<u16> = "ScrollDirection".encode_utf16().chain(Some(0)).collect();
    let mut value: u32 = 0;
    let mut size: u32 = core::mem::size_of::<u32>() as u32;
    let status = unsafe {
        (advapi32.RegGetValueW)(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            core::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    if status == 0 {
        // 0 = downwards motion scrolls down (natural); 0x100 = reversed.
        Some(value == 0)
    } else {
        // No precision touchpad key: the default is natural.
        None
    }
}
