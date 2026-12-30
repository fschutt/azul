//! macOS generic HID backend via `dlopen`-loaded `IOHIDManager` and CoreFoundation.
//!
//! `IOHIDManagerOpen` requires macOS Input Monitoring TCC permission for all HID devices;
//! `IOHIDCheckAccess` (10.15+) is checked before opening so denied hosts report no devices
//! quietly instead of failing. `IOHIDRequestAccess` is never triggered implicitly here and
//! runs only via [`request_input_monitoring`] when the app subscribes to `Capability::InputMonitoring`.

use std::{ffi::c_void, sync::OnceLock};

use azul_core::hid::{HidDevice, HidReport};

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type IOReturn = i32;
type IOOptionBits = u32;

/// `kIOHIDRequestTypeListenEvent` - the one that gates `IOHIDManagerOpen`.
const REQUEST_TYPE_LISTEN_EVENT: u32 = 1;
/// `kIOHIDAccessTypeGranted`.
const ACCESS_TYPE_GRANTED: u32 = 0;
/// `kIOHIDAccessTypeDenied`. `kIOHIDAccessTypeUnknown` is 2 and is the
/// fallthrough - a machine that has never been asked.
const ACCESS_TYPE_DENIED: u32 = 1;
const KERN_SUCCESS: IOReturn = 0;

struct IoKit {
    lib: libloading::Library,
    cf: libloading::Library,
}

static IOKIT: OnceLock<Option<IoKit>> = OnceLock::new();

fn iokit() -> Option<&'static IoKit> {
    IOKIT
        .get_or_init(|| {
            let lib = unsafe {
                libloading::Library::new("/System/Library/Frameworks/IOKit.framework/IOKit")
            }
            .ok()?;
            let cf = unsafe {
                libloading::Library::new(
                    "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
                )
            }
            .ok()?;
            Some(IoKit { lib, cf })
        })
        .as_ref()
}

/// macOS Input Monitoring TCC permission state (`kIOHIDAccessType`).
///
/// `Unknown` indicates the app has never prompted and may request access; `Denied` must not re-prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMonitoringAccess {
    Granted,
    Denied,
    Unknown,
}

/// Checks Input Monitoring permission via `IOHIDCheckAccess` without prompting; returns `Granted` on pre-10.15 systems.
#[must_use]
pub fn input_monitoring_access() -> InputMonitoringAccess {
    let Some(k) = iokit() else {
        return InputMonitoringAccess::Unknown;
    };
    unsafe {
        let Ok(check) = k
            .lib
            .get::<unsafe extern "C" fn(u32) -> u32>(b"IOHIDCheckAccess\0")
        else {
            return InputMonitoringAccess::Granted;
        };
        match check(REQUEST_TYPE_LISTEN_EVENT) {
            ACCESS_TYPE_GRANTED => InputMonitoringAccess::Granted,
            ACCESS_TYPE_DENIED => InputMonitoringAccess::Denied,
            _ => InputMonitoringAccess::Unknown,
        }
    }
}

/// Triggers the system Input Monitoring prompt (`IOHIDRequestAccess`) when explicitly requested by the app.
///
/// Returns immediately; the prompt is shown at most once per app, so subsequent calls on a denied host are silent.
pub fn request_input_monitoring() -> bool {
    let Some(k) = iokit() else {
        return false;
    };
    unsafe {
        let Ok(request) = k
            .lib
            .get::<unsafe extern "C" fn(u32) -> bool>(b"IOHIDRequestAccess\0")
        else {
            // Pre-10.15 has no Input Monitoring gate.
            return true;
        };
        request(REQUEST_TYPE_LISTEN_EVENT)
    }
}

/// Whether Input Monitoring is granted.
fn access_granted(k: &IoKit) -> bool {
    let _ = k;
    input_monitoring_access() != InputMonitoringAccess::Denied
}

/// Read an integer device property, or `0` when absent.
unsafe fn int_property(k: &IoKit, device: CFTypeRef, key: &[u8]) -> i64 { unsafe {
    let Ok(get_property) = k
        .lib
        .get::<unsafe extern "C" fn(CFTypeRef, CFTypeRef) -> CFTypeRef>(
            b"IOHIDDeviceGetProperty\0",
        )
    else {
        return 0;
    };
    let Some(cfkey) = cfstring(k, key) else {
        return 0;
    };
    let value = get_property(device, cfkey);
    release(k, cfkey);
    if value.is_null() {
        return 0;
    }
    let Ok(number_get) =
        k.cf.get::<unsafe extern "C" fn(CFTypeRef, i64, *mut i64) -> bool>(b"CFNumberGetValue\0")
    else {
        return 0;
    };
    let mut out: i64 = 0;
    // kCFNumberSInt64Type = 4.
    if number_get(value, 4, &mut out) {
        out
    } else {
        0
    }
}}

unsafe fn string_property(k: &IoKit, device: CFTypeRef, key: &[u8]) -> String { unsafe {
    let Ok(get_property) = k
        .lib
        .get::<unsafe extern "C" fn(CFTypeRef, CFTypeRef) -> CFTypeRef>(
            b"IOHIDDeviceGetProperty\0",
        )
    else {
        return String::new();
    };
    let Some(cfkey) = cfstring(k, key) else {
        return String::new();
    };
    let value = get_property(device, cfkey);
    release(k, cfkey);
    if value.is_null() {
        return String::new();
    }
    let Ok(get_cstring) =
        k.cf.get::<unsafe extern "C" fn(CFTypeRef, *mut u8, isize, u32) -> bool>(
            b"CFStringGetCString\0",
        )
    else {
        return String::new();
    };
    let mut buf = [0u8; 256];
    // kCFStringEncodingUTF8 = 0x0800_0100.
    if get_cstring(value, buf.as_mut_ptr(), buf.len() as isize, 0x0800_0100) {
        let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    } else {
        String::new()
    }
}}

unsafe fn cfstring(k: &IoKit, bytes: &[u8]) -> Option<CFTypeRef> { unsafe {
    let create =
        k.cf.get::<unsafe extern "C" fn(CFAllocatorRef, *const u8, u32) -> CFTypeRef>(
            b"CFStringCreateWithCString\0",
        )
        .ok()?;
    let mut owned = bytes.to_vec();
    if owned.last() != Some(&0) {
        owned.push(0);
    }
    let s = create(core::ptr::null(), owned.as_ptr(), 0x0800_0100);
    if s.is_null() {
        None
    } else {
        Some(s)
    }
}}

unsafe fn release(k: &IoKit, obj: CFTypeRef) { unsafe {
    if obj.is_null() {
        return;
    }
    if let Ok(f) = k.cf.get::<unsafe extern "C" fn(CFTypeRef)>(b"CFRelease\0") {
        f(obj);
    }
}}

/// `obj`, kept until it is released; `None` if the system gives no `CFRetain`.
unsafe fn retain(k: &IoKit, obj: CFTypeRef) -> Option<CFTypeRef> {
    unsafe {
        let f =
            k.cf.get::<unsafe extern "C" fn(CFTypeRef) -> CFTypeRef>(b"CFRetain\0")
                .ok()?;
        Some(f(obj))
    }
}

/// An object that stays until this value ends. Example: a program asks a tablet for its settings while the tablet is pulled out and
/// another thread makes the list of devices anew. The list lets go of the tablet, the question still holds it.
struct Kept {
    k: &'static IoKit,
    obj: CFTypeRef,
}

impl Kept {
    /// # Safety
    ///
    /// `obj` is a live object for as long as this call runs.
    unsafe fn new(k: &'static IoKit, obj: CFTypeRef) -> Option<Self> {
        let obj = unsafe { retain(k, obj) }?;
        Some(Self { k, obj })
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        // SAFETY: `new` retained the object once, and this is the one release that belongs to it.
        unsafe { release(self.k, self.obj) }
    }
}

// Manager and device cache

/// Resident `IOHIDManagerRef` scheduled on the main run loop (stored behind a `Mutex` for `Sync`; only accessed on the main thread).
static MANAGER: std::sync::Mutex<usize> = std::sync::Mutex::new(0);

/// Cached `HidDevice` metadata keyed by `IOHIDDeviceRef` to avoid per-report CF property lookups.
///
/// Each reference is retained: a device that is pulled out stays an object, and the system answers a question about it with an error.
/// Without that its address was handed to the system after the memory was freed.
static DEVICE_BY_REF: std::sync::Mutex<Vec<(usize, HidDevice)>> = std::sync::Mutex::new(Vec::new());

/// `IOHIDReportCallback` running on the main run loop and forwarding reports to the `HidChannel` context.
extern "C" fn input_report_callback(
    context: *mut c_void,
    result: IOReturn,
    sender: *mut c_void,
    _report_type: u32,
    report_id: u32,
    report: *mut u8,
    report_length: isize,
) {
    if result != KERN_SUCCESS || report.is_null() || report_length <= 0 {
        return;
    }
    let bytes = unsafe { core::slice::from_raw_parts(report, report_length as usize) }.to_vec();
    let device = {
        let map = DEVICE_BY_REF
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.iter()
            .find(|(r, _)| *r == sender as usize)
            .map(|(_, d)| d.clone())
    };
    // A report from a device we never resolved is still a report; naming it
    // with an empty device is more useful than dropping the bytes.
    let device = device.unwrap_or(HidDevice {
        vendor_id: 0,
        product_id: 0,
        usage_page: 0,
        usage: 0,
        name: azul_css::AzString::from_const_str(""),
        serial: azul_css::AzString::from_const_str(""),
        instance: 0,
    });
    if context.is_null() {
        return;
    }
    // SAFETY: `enumerate` registered a leaked `Arc<HidChannel>` as the context of this manager's
    // only callback; it is never freed, so the pointer is valid for the life of the process.
    let channel = unsafe { &*context.cast::<azul_layout::managers::hid::HidChannel>() };
    channel.push_report(HidReport {
        device,
        report_id: u8::try_from(report_id).unwrap_or(0),
        bytes: bytes.into(),
    });
}

/// Create the manager, open it, enumerate, and schedule the report callback.
///
/// Idempotent: a second call is a no-op while a manager is alive. The report callback is given
/// the app's `channel` as its context.
pub fn enumerate(channel: &std::sync::Arc<azul_layout::managers::hid::HidChannel>) {
    let Some(k) = iokit() else {
        return;
    };
    let mut slot = MANAGER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *slot != 0 {
        return;
    }

    if !access_granted(k) {
        // Publish an empty list when Input Monitoring is denied so `get_hid_devices()` settles cleanly.
        crate::plog_info!(
            "[hid] Input Monitoring not granted - no HID devices will be reported. Grant it in \
             System Settings > Privacy & Security > Input Monitoring."
        );
        channel.set_devices(Vec::new());
        return;
    }

    unsafe {
        let Ok(create) = k
            .lib
            .get::<unsafe extern "C" fn(CFAllocatorRef, IOOptionBits) -> CFTypeRef>(
                b"IOHIDManagerCreate\0",
            )
        else {
            return;
        };
        let manager = create(core::ptr::null(), 0);
        if manager.is_null() {
            return;
        }

        // NULL matching dictionary captures all HID devices.
        if let Ok(set_matching) = k
            .lib
            .get::<unsafe extern "C" fn(CFTypeRef, CFTypeRef)>(b"IOHIDManagerSetDeviceMatching\0")
        {
            set_matching(manager, core::ptr::null());
        }

        let Ok(open) = k
            .lib
            .get::<unsafe extern "C" fn(CFTypeRef, IOOptionBits) -> IOReturn>(
                b"IOHIDManagerOpen\0",
            )
        else {
            release(k, manager);
            return;
        };
        if open(manager, 0) != KERN_SUCCESS {
            // kIOReturnNotPermitted, usually - the TCC check above can pass
            // and the open still fail if the grant was revoked in between.
            crate::plog_info!("[hid] IOHIDManagerOpen refused - Input Monitoring likely denied");
            release(k, manager);
            channel.set_devices(Vec::new());
            return;
        }

        // Cache resolved device metadata once so the report callback skips CF lookups at 1000 Hz.
        let mut devices = Vec::new();
        let mut by_ref = Vec::new();
        if let (Ok(copy_devices), Ok(set_get_count), Ok(set_get_values)) = (
            k.lib
                .get::<unsafe extern "C" fn(CFTypeRef) -> CFTypeRef>(b"IOHIDManagerCopyDevices\0"),
            k.cf.get::<unsafe extern "C" fn(CFTypeRef) -> isize>(b"CFSetGetCount\0"),
            k.cf.get::<unsafe extern "C" fn(CFTypeRef, *mut CFTypeRef)>(b"CFSetGetValues\0"),
        ) {
            let set = copy_devices(manager);
            if !set.is_null() {
                let count = set_get_count(set);
                if count > 0 {
                    let mut refs: Vec<CFTypeRef> = vec![core::ptr::null(); count as usize];
                    set_get_values(set, refs.as_mut_ptr());
                    for dref in refs {
                        if dref.is_null() {
                            continue;
                        }
                        let vendor_id = int_property(k, dref, b"VendorID") as u16;
                        let product_id = int_property(k, dref, b"ProductID") as u16;
                        // Fall back to the unique `IOHIDDeviceRef` pointer when `SerialNumber` is absent.
                        let serial = string_property(k, dref, b"SerialNumber");
                        let instance = HidDevice::instance_for(
                            vendor_id,
                            product_id,
                            &serial,
                            &(dref as usize).to_le_bytes(),
                        );
                        let dev = HidDevice {
                            vendor_id,
                            product_id,
                            usage_page: int_property(k, dref, b"PrimaryUsagePage") as u16,
                            usage: int_property(k, dref, b"PrimaryUsage") as u16,
                            name: string_property(k, dref, b"Product").into(),
                            serial: serial.into(),
                            instance,
                        };
                        // A device that cannot be kept is listed, but not asked by its address.
                        if let Some(kept) = retain(k, dref) {
                            by_ref.push((kept as usize, dev.clone()));
                        }
                        devices.push(dev);
                    }
                }
                release(k, set);
            }
        }
        {
            let mut map = DEVICE_BY_REF
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (old, _) in core::mem::replace(&mut *map, by_ref) {
                release(k, old as CFTypeRef);
            }
        }
        channel.set_devices(devices);

        // Reports arrive asynchronously via the main run loop callback (`poll()` is a no-op on macOS).
        if let (Ok(register), Ok(schedule), Ok(current_loop), Ok(default_mode)) = (
            k.lib.get::<unsafe extern "C" fn(
                CFTypeRef,
                extern "C" fn(*mut c_void, IOReturn, *mut c_void, u32, u32, *mut u8, isize),
                *mut c_void,
            )>(b"IOHIDManagerRegisterInputReportCallback\0"),
            k.lib
                .get::<unsafe extern "C" fn(CFTypeRef, CFTypeRef, CFTypeRef)>(
                    b"IOHIDManagerScheduleWithRunLoop\0",
                ),
            k.cf.get::<unsafe extern "C" fn() -> CFTypeRef>(b"CFRunLoopGetCurrent\0"),
            k.cf.get::<*const CFTypeRef>(b"kCFRunLoopDefaultMode\0"),
        ) {
            // The callback's context is the app's channel: a clone leaked on purpose, because
            // the manager (and so the callback) lives for the whole process.
            let context = std::sync::Arc::into_raw(std::sync::Arc::clone(channel))
                .cast_mut()
                .cast::<c_void>();
            register(manager, input_report_callback, context);
            schedule(manager, current_loop(), **default_mode);
        }

        *slot = manager as usize;
        crate::plog_info!("[hid] IOHIDManager scheduled");
    }
}

/// No-op on macOS; input reports are delivered by the main run loop callback.
pub fn poll() {}

/// `kIOHIDReportTypeFeature`
const IOHID_REPORT_TYPE_FEATURE: u32 = 2;

/// Reads a feature report (`kIOHIDReportTypeFeature`) for the device matching `instance`.
#[must_use]
pub fn feature_report(instance: u64, report_id: u8, len: usize) -> Option<Vec<u8>> {
    if len == 0 {
        return None;
    }
    let k = iokit()?;
    let device = {
        let map = DEVICE_BY_REF
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (address, _) = map.iter().find(|(_, d)| d.instance == instance)?;
        // SAFETY: the list holds a reference to each of its devices, and nobody changes the list before the lock is let go.
        unsafe { Kept::new(k, *address as CFTypeRef) }?
    };
    unsafe {
        let get_report = k
            .lib
            .get::<unsafe extern "C" fn(CFTypeRef, u32, isize, *mut u8, *mut isize) -> IOReturn>(
                b"IOHIDDeviceGetReport\0",
            )
            .ok()?;
        let mut buf = vec![0u8; len];
        buf[0] = report_id;
        let mut n: isize = len as isize;
        let rc = get_report(
            device.obj,
            IOHID_REPORT_TYPE_FEATURE,
            isize::from(report_id),
            buf.as_mut_ptr(),
            &mut n,
        );
        if rc != KERN_SUCCESS || n <= 0 {
            return None;
        }
        buf.truncate((n as usize).min(len));
        Some(buf)
    }
}
