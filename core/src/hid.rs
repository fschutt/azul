//! Generic HID device and raw input report types (`HidDevice`, `HidReport`, `HidManager`).
//!
//! Exposes unmodeled hardware (flight sticks, racing wheels, 6-DOF controllers, pedals)
//! as window-scoped raw reports for the application to decode.

use alloc::vec::Vec;

use azul_css::{
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_partialeq,
    AzString,
};

use crate::{
    dom::DomNodeId,
    events::{EventData, EventProvider, EventSource, EventType, SyntheticEvent},
    task::Instant,
};

/// Identity descriptor for a connected HID device using USB/HID descriptor identifiers.
///
/// - `usage_page` and `usage` classify the device role (for example page `0x01`: usage `0x04` = joystick, `0x05` = gamepad, `0x08` = multi-axis controller), while `vendor_id` and `product_id` identify the specific hardware model.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct HidDevice {
    /// USB vendor id.
    pub vendor_id: u16,
    /// USB product id.
    pub product_id: u16,
    /// HID usage page of the device's top-level collection.
    pub usage_page: u16,
    /// HID usage within that page.
    pub usage: u16,
    /// Human-readable product string, empty when the device reports none.
    pub name: AzString,
    /// Device-reported serial string (USB `iSerial`, or Bluetooth address for DualSense), or empty if absent or unexposed by the OS (such as on Windows).
    pub serial: AzString,
    /// Non-zero per-instance identifier distinguishing identical controllers connected simultaneously.
    ///
    /// - Remains stable for the device's connected lifetime and is carried by every `HidReport`.
    /// - Derived from `vendor_id`, `product_id`, and `serial` when a serial is available (surviving reconnects), or from the OS device handle otherwise (unique while connected, may change on replug).
    pub instance: u64,
}

impl HidDevice {
    /// The reconnect-stable instance id of a device with a serial number:
    /// an FNV-1a hash over vendor, product and serial. `None` when the
    /// device reports no serial - the caller falls back to its platform
    /// handle through [`Self::handle_instance`].
    #[must_use]
    pub fn serial_instance(vendor_id: u16, product_id: u16, serial: &str) -> Option<u64> {
        if serial.is_empty() {
            return None;
        }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in vendor_id
            .to_le_bytes()
            .iter()
            .chain(product_id.to_le_bytes().iter())
            .chain(serial.as_bytes())
        {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        Some(h | 1)
    }

    /// An instance id from a platform handle (a device path, a kernel
    /// object address, a hidraw number) for a device with no serial. Never
    /// `0`, so "no identity" stays distinguishable from a real one.
    #[must_use]
    pub fn handle_instance(handle: &[u8]) -> u64 {
        let mut h: u64 = 0x8422_2325_cbf2_9ce4;
        for b in handle {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h | 1
    }

    /// The instance id for this device's identity: the serial-derived one
    /// when a serial is present, else the handle-derived one.
    #[must_use]
    pub fn instance_for(vendor_id: u16, product_id: u16, serial: &str, handle: &[u8]) -> u64 {
        Self::serial_instance(vendor_id, product_id, serial)
            .unwrap_or_else(|| Self::handle_instance(handle))
    }
}

/// Raw input report payload from a HID device; bytes are passed verbatim because report layout depends on the device-specific HID descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct HidReport {
    /// Which device sent it.
    pub device: HidDevice,
    /// Report id, or `0` for a device whose descriptor uses no ids.
    pub report_id: u8,
    /// The report payload.
    pub bytes: azul_css::U8Vec,
}

// FFI-compatible owned vecs returned by `CallbackInfo::get_hid_devices`/`get_hid_reports`.
impl_option!(
    HidDevice,
    OptionHidDevice,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);
impl_vec!(
    HidDevice,
    HidDeviceVec,
    HidDeviceVecDestructor,
    HidDeviceVecDestructorType,
    HidDeviceVecSlice,
    OptionHidDevice
);
impl_vec_debug!(HidDevice, HidDeviceVec);
impl_vec_clone!(HidDevice, HidDeviceVec, HidDeviceVecDestructor);
impl_vec_partialeq!(HidDevice, HidDeviceVec);

impl_option!(
    HidReport,
    OptionHidReport,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);
impl_vec!(
    HidReport,
    HidReportVec,
    HidReportVecDestructor,
    HidReportVecDestructorType,
    HidReportVecSlice,
    OptionHidReport
);
impl_vec_debug!(HidReport, HidReportVec);
impl_vec_clone!(HidReport, HidReportVec, HidReportVecDestructor);
impl_vec_partialeq!(HidReport, HidReportVec);

/// Collects HID reports from platform backends via frame-rate poll-and-drain batching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HidManager {
    devices: Vec<HidDevice>,
    pending: Vec<HidReport>,
    has_listeners: bool,
    /// A report came that no event has told of yet.
    pending_event: bool,
}

impl HidManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The relayout walk reports whether any node of the window listens for `HidReport`.
    pub const fn set_has_listeners(&mut self, has: bool) {
        self.has_listeners = has;
    }

    /// `true` while a node listens for `HidReport`: the first use of the HID devices, which the capability pump
    /// enumerates for (and polls) only once something uses them.
    #[must_use]
    pub const fn has_listeners(&self) -> bool {
        self.has_listeners
    }

    /// Replace the enumerated device list. Called by the backend at startup
    /// and on hotplug.
    pub fn set_devices(&mut self, devices: Vec<HidDevice>) {
        self.devices = devices;
    }

    /// The devices the platform found.
    #[must_use]
    pub fn devices(&self) -> &[HidDevice] {
        &self.devices
    }

    /// Queue an input report.
    pub fn push_report(&mut self, report: HidReport) {
        self.pending.push(report);
        self.pending_event = true;
    }

    /// The pass has made its `HidReport` event: a second run of the same pass (a callback rebuilt the page) makes no
    /// other one. The reports stay readable.
    pub const fn clear_pending_event(&mut self) {
        self.pending_event = false;
    }

    /// Read queued reports without consuming them (used during event dispatch).
    #[must_use]
    pub fn reports(&self) -> &[HidReport] {
        &self.pending
    }

    /// Drain the queue.
    pub fn take_reports(&mut self) -> Vec<HidReport> {
        core::mem::take(&mut self.pending)
    }
}

impl EventProvider for HidManager {
    /// One `HidReport` for the window however many reports came since the last pass. The callback reads all of them
    /// with `CallbackInfo::get_hid_reports`.
    fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
        if self.pending_event {
            alloc::vec![SyntheticEvent::new(
                EventType::HidReport,
                EventSource::User,
                DomNodeId::ROOT,
                timestamp,
                EventData::None,
            )]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod instance_tests {
    use super::*;

    /// Verifies that the manager tracks listener interest across relayout walks without discarding devices or reports.
    #[test]
    fn a_manager_listens_for_what_the_relayout_walk_says() {
        let mut m = HidManager::new();
        assert!(!m.has_listeners(), "nothing listens in a new window");
        m.set_has_listeners(true);
        assert!(m.has_listeners());
        m.set_has_listeners(false);
        assert!(!m.has_listeners(), "told again, it follows");
        assert!(m.devices().is_empty() && m.reports().is_empty());
    }

    /// Two identical pads (same vendor and product) with different serials
    /// get different, reconnect-stable ids; the same pad gets the same id
    /// every time.
    #[test]
    fn identical_pads_with_different_serials_stay_distinct() {
        let a = HidDevice::serial_instance(0x054c, 0x0ce6, "AA:BB:CC:DD:EE:01").unwrap();
        let b = HidDevice::serial_instance(0x054c, 0x0ce6, "AA:BB:CC:DD:EE:02").unwrap();
        assert_ne!(a, b);
        assert_eq!(
            a,
            HidDevice::serial_instance(0x054c, 0x0ce6, "AA:BB:CC:DD:EE:01").unwrap(),
            "stable across reconnects"
        );
        assert_ne!(a, 0);
    }

    /// No serial: the platform handle decides, and it is never zero.
    #[test]
    fn a_device_without_a_serial_falls_back_to_its_handle() {
        assert_eq!(HidDevice::serial_instance(1, 2, ""), None);
        let x = HidDevice::instance_for(1, 2, "", b"/dev/hidraw3");
        let y = HidDevice::instance_for(1, 2, "", b"/dev/hidraw4");
        assert_ne!(x, y);
        assert_ne!(x, 0);
        assert_eq!(x, HidDevice::handle_instance(b"/dev/hidraw3"));
        // A serial outranks the handle.
        assert_eq!(
            HidDevice::instance_for(1, 2, "S1", b"/dev/hidraw3"),
            HidDevice::serial_instance(1, 2, "S1").unwrap()
        );
    }
}
