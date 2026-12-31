//! Windows generic HID backend via Win32 Raw Input (`WM_INPUT` / `RIM_TYPEHID`).
//!
//! Uses `GetRawInputDeviceInfoW(RIDI_DEVICEINFO)` for vendor/product IDs and usage page/usage
//! without requiring `hid.dll` for enumeration. `RIM_TYPEHID` reports are variable-length
//! (`dwSizeHid * dwCount` trailing bytes), so `handle_wm_input` probes size via `GetRawInputData`
//! before allocating and splits coalesced reports.

use azul_core::hid::{HidDevice, HidReport};

use crate::desktop::shell2::windows::dlopen::{
    self, RAWINPUTDEVICELIST, RAWINPUTHEADER, RAWINPUTHID, RIDI_DEVICEINFO, RIDI_DEVICENAME,
    RID_DEVICE_INFO, RID_INPUT, RIM_TYPEHID,
};

/// Per-device identity cache keyed by `RAWINPUTHEADER::hDevice` to avoid calling
/// `GetRawInputDeviceInfoW` on every HID report (up to 1000 Hz).
static DEVICE_BY_HANDLE: std::sync::Mutex<Vec<(isize, HidDevice)>> =
    std::sync::Mutex::new(Vec::new());

/// Ask the OS what a device is.
fn describe(user32: &dlopen::User32Functions, handle: isize) -> Option<HidDevice> {
    unsafe {
        let mut info = RID_DEVICE_INFO {
            // OS validates `cbSize` strictly and fails silently if mismatched (guarded in dlopen.rs).
            cbSize: core::mem::size_of::<RID_DEVICE_INFO>() as u32,
            ..Default::default()
        };
        let mut size = info.cbSize;
        let rc = (user32.GetRawInputDeviceInfoW)(
            handle,
            RIDI_DEVICEINFO,
            core::ptr::addr_of_mut!(info).cast(),
            &mut size,
        );
        if rc == u32::MAX || rc == 0 {
            return None;
        }
        if info.dwType != RIM_TYPEHID {
            // Mice and keyboards also appear in the device list; they are
            // handled by their own arms and are not "generic HID".
            return None;
        }

        // Interface path is the stable unique identifier exposed by Raw Input without `hid.dll`.
        let mut chars: u32 = 0;
        (user32.GetRawInputDeviceInfoW)(handle, RIDI_DEVICENAME, core::ptr::null_mut(), &mut chars);
        let name = if chars > 0 && chars < 4096 {
            let mut buf = vec![0u16; chars as usize];
            // `RIDI_DEVICENAME` expects a character count rather than a byte count.
            let mut n = chars;
            let rc = (user32.GetRawInputDeviceInfoW)(
                handle,
                RIDI_DEVICENAME,
                buf.as_mut_ptr().cast(),
                &mut n,
            );
            if rc == u32::MAX {
                String::new()
            } else {
                let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                String::from_utf16_lossy(&buf[..end])
            }
        } else {
            String::new()
        };

        // Key device identity by USB serial (via lazily loaded `hid.dll` `HidD_GetSerialNumberString`,
        // matching other platforms for `HidDevice::instance_for`) or fall back to hashing the
        // Raw Input device interface path.
        let serial = hid_dll::serial_number(&name);
        let vendor_id = info.hid.dwVendorId as u16;
        let product_id = info.hid.dwProductId as u16;
        let instance = HidDevice::instance_for(vendor_id, product_id, &serial, name.as_bytes());
        Some(HidDevice {
            // The OS reports these as DWORDs but a USB id is 16-bit; the high
            // half is always zero and truncating is the correct narrowing.
            vendor_id,
            product_id,
            usage_page: info.hid.usUsagePage,
            usage: info.hid.usUsage,
            name: name.into(),
            serial: serial.into(),
            instance,
        })
    }
}

/// Enumerate every raw-input device and publish the HID ones.
pub fn enumerate(
    user32: &dlopen::User32Functions,
    channel: &azul_layout::managers::hid::HidChannel,
) {
    unsafe {
        let mut count: u32 = 0;
        let entry_size = core::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
        // A null buffer asks "how many?" - the documented probe.
        if (user32.GetRawInputDeviceList)(core::ptr::null_mut(), &mut count, entry_size) == u32::MAX
        {
            return;
        }
        if count == 0 {
            channel.set_devices(Vec::new());
            return;
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let got = (user32.GetRawInputDeviceList)(list.as_mut_ptr(), &mut count, entry_size);
        if got == u32::MAX {
            return;
        }
        list.truncate(got as usize);

        let mut devices = Vec::new();
        let mut by_handle = Vec::new();
        for entry in list {
            if entry.dwType != RIM_TYPEHID {
                continue;
            }
            if let Some(dev) = describe(user32, entry.hDevice) {
                by_handle.push((entry.hDevice, dev.clone()));
                devices.push(dev);
            }
        }
        {
            let mut map = DEVICE_BY_HANDLE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *map = by_handle;
        }
        channel.set_devices(devices);
    }
}

/// Decode one `WM_INPUT` whose type is `RIM_TYPEHID` and park its reports.
///
/// Called from the existing `WM_INPUT` arm after the mouse case declines it.
pub fn handle_wm_input(
    user32: &dlopen::User32Functions,
    channel: &azul_layout::managers::hid::HidChannel,
    lparam: isize,
) {
    unsafe {
        // Probe required buffer size first because `dwSizeHid * dwCount` variable report bytes
        // trail `RAWINPUTHID`.
        let mut size: u32 = 0;
        let header_size = core::mem::size_of::<RAWINPUTHEADER>() as u32;
        if (user32.GetRawInputData)(
            lparam,
            RID_INPUT,
            core::ptr::null_mut(),
            &mut size,
            header_size,
        ) == u32::MAX
            || size == 0
        {
            return;
        }
        // Guard against a bogus size before allocating from it.
        if size as usize > 64 * 1024 {
            return;
        }
        let mut buf = vec![0u8; size as usize];
        let got = (user32.GetRawInputData)(
            lparam,
            RID_INPUT,
            buf.as_mut_ptr().cast(),
            &mut size,
            header_size,
        );
        if got == u32::MAX || (got as usize) < core::mem::size_of::<RAWINPUTHID>() {
            return;
        }

        // A copy: the bytes of a `Vec<u8>` may begin at any address, a struct may not.
        let raw = core::ptr::read_unaligned(buf.as_ptr().cast::<RAWINPUTHID>());
        if raw.header.dwType != RIM_TYPEHID {
            return;
        }
        let size_hid = raw.hid.dwSizeHid as usize;
        let count = raw.hid.dwCount as usize;
        if size_hid == 0 || count == 0 {
            return;
        }

        let device = {
            let map = DEVICE_BY_HANDLE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.iter()
                .find(|(h, _)| *h == raw.header.hDevice)
                .map(|(_, d)| d.clone())
        };
        let device = device.unwrap_or(HidDevice {
            vendor_id: 0,
            product_id: 0,
            usage_page: 0,
            usage: 0,
            name: azul_css::AzString::from_const_str(""),
            serial: azul_css::AzString::from_const_str(""),
            instance: 0,
        });

        // `bRawData` holds `dwCount` back-to-back reports of `dwSizeHid` bytes; push each separately.
        let data_offset = core::mem::size_of::<RAWINPUTHEADER>() + core::mem::size_of::<u32>() * 2;
        for i in 0..count {
            let start = data_offset + i * size_hid;
            let end = start + size_hid;
            if end > buf.len() {
                break;
            }
            channel.push_report(HidReport {
                device: device.clone(),
                // Raw Input prepends the report ID as the first byte when descriptors use IDs;
                // like `hidraw`, pass bytes verbatim with `report_id: 0`.
                report_id: 0,
                bytes: buf[start..end].to_vec().into(),
            });
        }
    }
}

/// Reads a HID feature report from `name` via `HidD_GetFeature`; `report_id` is passed in
/// `buf[0]` and returns `None` if `hid.dll`, open, or the IOCTL fails.
#[must_use]
pub fn feature_report(name: &str, report_id: u8, len: usize) -> Option<Vec<u8>> {
    hid_dll::feature_report(name, report_id, len)
}

/// Lazily loaded `hid.dll` helpers for serial strings and feature reports (cross-compiled
/// against documented Win32 signatures; unverified on Windows hardware).
mod hid_dll {
    use std::sync::OnceLock;

    use winapi::{shared::minwindef::HINSTANCE, um::winnt::HANDLE};

    /// `BOOLEAN HidD_GetSerialNumberString(HANDLE, PVOID buffer, ULONG bytes)`
    type GetSerialNumberString =
        unsafe extern "system" fn(HANDLE, *mut core::ffi::c_void, u32) -> u8;
    /// `BOOLEAN HidD_GetFeature(HANDLE, PVOID report, ULONG bytes)`
    type GetFeature = unsafe extern "system" fn(HANDLE, *mut core::ffi::c_void, u32) -> u8;

    struct HidDll {
        _lib: HINSTANCE,
        get_serial_number_string: GetSerialNumberString,
        get_feature: GetFeature,
    }

    // SAFETY: a loaded module handle and two function pointers; hid.dll is
    // thread-agnostic for these calls.
    unsafe impl Send for HidDll {}
    unsafe impl Sync for HidDll {}

    static HID: OnceLock<Option<HidDll>> = OnceLock::new();

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(core::iter::once(0)).collect()
    }

    fn hid() -> Option<&'static HidDll> {
        HID.get_or_init(|| unsafe {
            use winapi::um::libloaderapi::GetProcAddress;
            let lib = azul_core::system_dll::load("hid.dll").ok()?.as_ptr().cast();
            let serial = GetProcAddress(lib, b"HidD_GetSerialNumberString\0".as_ptr().cast());
            let feature = GetProcAddress(lib, b"HidD_GetFeature\0".as_ptr().cast());
            if serial.is_null() || feature.is_null() {
                return None;
            }
            Some(HidDll {
                _lib: lib,
                get_serial_number_string: core::mem::transmute::<
                    *mut core::ffi::c_void,
                    GetSerialNumberString,
                >(serial.cast()),
                get_feature: core::mem::transmute::<*mut core::ffi::c_void, GetFeature>(
                    feature.cast(),
                ),
            })
        })
        .as_ref()
    }

    /// Opens the device interface path with `dwDesiredAccess = 0` so identity and feature-report
    /// queries succeed even when another process holds exclusive read/write access (mice/keyboards).
    unsafe fn open(name: &str) -> Option<HANDLE> {
        use winapi::um::{
            fileapi::{CreateFileW, OPEN_EXISTING},
            handleapi::INVALID_HANDLE_VALUE,
            winnt::{FILE_SHARE_READ, FILE_SHARE_WRITE},
        };
        let h = CreateFileW(
            wide(name).as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            core::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            core::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(h)
        }
    }

    unsafe fn close(h: HANDLE) {
        use winapi::um::handleapi::CloseHandle;
        CloseHandle(h);
    }

    /// The device's USB serial string, or empty.
    #[must_use]
    pub fn serial_number(name: &str) -> String {
        let Some(dll) = hid() else {
            return String::new();
        };
        unsafe {
            let Some(h) = open(name) else {
                return String::new();
            };
            // The documented maximum is 4093 bytes; 256 UTF-16 units is what
            // every reader asks for and a USB serial is far shorter.
            let mut buf = [0u16; 256];
            let ok = (dll.get_serial_number_string)(
                h,
                buf.as_mut_ptr().cast(),
                (buf.len() * core::mem::size_of::<u16>()) as u32,
            );
            close(h);
            if ok == 0 {
                return String::new();
            }
            let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..end])
        }
    }

    /// See the module-level `feature_report`.
    #[must_use]
    pub fn feature_report(name: &str, report_id: u8, len: usize) -> Option<Vec<u8>> {
        let dll = hid()?;
        if len == 0 {
            return None;
        }
        unsafe {
            let h = open(name)?;
            let mut buf = vec![0u8; len];
            buf[0] = report_id;
            let ok = (dll.get_feature)(h, buf.as_mut_ptr().cast(), len as u32);
            close(h);
            (ok != 0).then_some(buf)
        }
    }
}
