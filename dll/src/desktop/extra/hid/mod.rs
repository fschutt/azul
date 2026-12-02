//! Generic HID report producer for devices outside standard gamepad layouts.
//!
//! Exposes raw HID descriptors and reports to `HidManager` (`azul_core::hid`). Enumeration
//! starts lazily on first HID use because probing all HID devices takes ~146 ms on macOS.
//!
//! - Linux: `/dev/hidraw*` (polled per pump pass).
//! - macOS: `IOHIDManager` (`dlopen`'d, requires Input Monitoring).
//! - Windows: `RIM_TYPEHID` via `WM_INPUT`, loading `hid.dll` lazily only for serial
//!   strings and feature reports.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

/// Enumerate HID devices and publish the list on the app's `channel`. Idempotent.
pub fn enumerate(channel: &std::sync::Arc<azul_layout::managers::hid::HidChannel>) {
    #[cfg(target_os = "linux")]
    linux::enumerate(channel);
    #[cfg(target_os = "macos")]
    macos::enumerate(channel);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = channel;
    // Windows enumerates during window creation where `User32Functions` is available
    // and raw-input registration happens.
}

/// Poll every open device for queued reports into the app's `channel`. Called once per pump
/// pass.
pub fn poll(channel: &azul_layout::managers::hid::HidChannel) {
    #[cfg(target_os = "linux")]
    linux::poll(channel);
    #[cfg(target_os = "macos")]
    macos::poll();
    #[cfg(not(target_os = "linux"))]
    let _ = channel;
    // Windows delivers through `WM_INPUT`, like macOS delivers through the
    // run loop. Only Linux sweeps, because hidraw has no callback.
}

/// Reads a feature report from `device` (`report_id` in `buf[0]`, up to `len` bytes).
///
/// Returns `None` if the device is closed, unsupported, or the platform call (`HIDIOCGFEATURE`,
/// `IOHIDDeviceGetReport`, or `HidD_GetFeature`) fails.
#[must_use]
#[allow(unused_variables)]
pub fn feature_report(
    device: &azul_core::hid::HidDevice,
    report_id: u8,
    len: usize,
) -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    {
        return linux::feature_report(device.instance, report_id, len);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::feature_report(device.instance, report_id, len);
    }
    #[cfg(target_os = "windows")]
    {
        return windows::feature_report(device.name.as_str(), report_id, len);
    }
    #[allow(unreachable_code)]
    None
}
