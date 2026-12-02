//! Linux generic-HID backend via `/dev/hidraw*`.
//!
//! Uses direct `open`/`read`/`ioctl` calls without linking or loading `libudev`
//! (re-enumeration is cheap). Inaccessible nodes (`EACCES` due to missing udev rules)
//! are skipped silently so unprivileged devices are simply omitted from the list.
//!
//! Ioctl request numbers are derived from the kernel `_IOC` macro and
//! `include/uapi/linux/hidraw.h` struct sizes (`hidraw_devinfo` = 8 bytes,
//! `hidraw_report_descriptor` = 4100 bytes), and verified by unit tests against
//! `HIDIOCGRAWINFO` because wrong ioctl numbers silently return `EINVAL`.

use azul_core::hid::{HidDevice, HidReport};

/// `_IOC` direction bits (asm-generic; every architecture azul targets).
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;
const IOC_NRBITS: u32 = 8;
const IOC_TYPEBITS: u32 = 8;
const IOC_SIZEBITS: u32 = 14;
const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = IOC_NRSHIFT + IOC_NRBITS;
const IOC_SIZESHIFT: u32 = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: u32 = IOC_SIZESHIFT + IOC_SIZEBITS;

/// The kernel's `_IOC(dir, type, nr, size)`.
const fn ioc(dir: u32, ty: u32, nr: u32, size: u32) -> u32 {
    (dir << IOC_DIRSHIFT) | (ty << IOC_TYPESHIFT) | (nr << IOC_NRSHIFT) | (size << IOC_SIZESHIFT)
}

const HID_TYPE: u32 = b'H' as u32;
/// `HIDIOCGRAWINFO` = `_IOR('H', 0x03, struct hidraw_devinfo)`.
const HIDIOCGRAWINFO: u32 = ioc(IOC_READ, HID_TYPE, 0x03, 8);
/// `HIDIOCGRDESCSIZE` = `_IOR('H', 0x01, int)`.
const HIDIOCGRDESCSIZE: u32 = ioc(IOC_READ, HID_TYPE, 0x01, 4);
/// `HIDIOCGRDESC` = `_IOR('H', 0x02, struct hidraw_report_descriptor)`.
const HIDIOCGRDESC: u32 = ioc(IOC_READ, HID_TYPE, 0x02, 4 + HID_MAX_DESCRIPTOR_SIZE as u32);
/// `HIDIOCGRAWNAME(len)` = `_IOC(_IOC_READ, 'H', 0x04, len)`.
const fn hidiocgrawname(len: u32) -> u32 {
    ioc(IOC_READ, HID_TYPE, 0x04, len)
}

const HID_MAX_DESCRIPTOR_SIZE: usize = 4096;
const NAME_BUF: usize = 256;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct HidrawDevinfo {
    bustype: u32,
    vendor: i16,
    product: i16,
}

#[repr(C)]
struct HidrawReportDescriptor {
    size: u32,
    value: [u8; HID_MAX_DESCRIPTOR_SIZE],
}

/// Extracts the first Usage Page (0x05) and Usage (0x09) from a report descriptor
/// for matching on `HidDevice` (e.g., joystick = page 0x01, usage 0x04).
fn top_level_usage(desc: &[u8]) -> (u16, u16) {
    let mut page = 0u16;
    let mut usage = 0u16;
    let mut i = 0usize;
    while i < desc.len() {
        let prefix = desc[i];
        // Long items (0xFE) carry their own size byte and never hold a usage.
        if prefix == 0xFE {
            if i + 1 >= desc.len() {
                break;
            }
            i += 3 + desc[i + 1] as usize;
            continue;
        }
        // Short item: bSize is the low 2 bits, where 3 means 4 bytes.
        let size = match prefix & 0x03 {
            3 => 4,
            n => n as usize,
        };
        let tag = prefix & 0xFC;
        let data_start = i + 1;
        if data_start + size > desc.len() {
            break;
        }
        let mut value = 0u32;
        for (k, b) in desc[data_start..data_start + size].iter().enumerate() {
            value |= u32::from(*b) << (8 * k);
        }
        match tag {
            // Usage Page (global, tag 0x04 | type 0x01 -> 0x05).
            0x04 => {
                if page == 0 {
                    page = value as u16;
                }
            }
            // Usage (local, tag 0x08 | type 0x02 -> 0x09).
            0x08 => {
                if usage == 0 {
                    usage = value as u16;
                }
            }
            _ => {}
        }
        if page != 0 && usage != 0 {
            break;
        }
        i = data_start + size;
    }
    (page, usage)
}

// Device access

/// One opened `/dev/hidrawN`.
struct OpenDevice {
    fd: i32,
    info: HidDevice,
}

impl Drop for OpenDevice {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
        }
    }
}

/// `HIDIOCGRAWUNIQ` = `_IOR('H', 0x08, len)`: unique device ID (USB serial or
/// Bluetooth address) on Linux 5.13+; returns an empty string on older kernels.
const fn hidiocgrawuniq(len: u32) -> u32 {
    ioc(IOC_READ, HID_TYPE, 0x08, len)
}

/// `HIDIOCGFEATURE(len)`: read a feature report, `buf[0]` = the report id.
const fn hidiocgfeature(len: u32) -> u32 {
    ioc(IOC_WRITE | IOC_READ, HID_TYPE, 0x07, len)
}

/// Reads a feature report from the open device matching `instance`
/// (hidraw does not require write access for feature report reads).
#[must_use]
pub fn feature_report(instance: u64, report_id: u8, len: usize) -> Option<Vec<u8>> {
    if len == 0 || len > 0x3fff {
        return None;
    }
    OPEN.with(|slot| {
        let devices = slot.borrow();
        let dev = devices.iter().find(|d| d.info.instance == instance)?;
        let mut buf = vec![0u8; len];
        buf[0] = report_id;
        let n = unsafe {
            libc::ioctl(
                dev.fd,
                hidiocgfeature(len as u32) as libc::Ioctl,
                buf.as_mut_ptr(),
            )
        };
        if n < 0 {
            return None;
        }
        buf.truncate((n as usize).min(len));
        Some(buf)
    })
}

fn open_device(path: &std::path::Path) -> Option<OpenDevice> {
    use std::os::unix::ffi::OsStrExt;

    let mut c_path = Vec::with_capacity(path.as_os_str().as_bytes().len() + 1);
    c_path.extend_from_slice(path.as_os_str().as_bytes());
    c_path.push(0);

    // `O_NONBLOCK` prevents an idle device from stalling the shared sweep in `poll`.
    let fd = unsafe { libc::open(c_path.as_ptr().cast(), libc::O_RDONLY | libc::O_NONBLOCK) };
    if fd < 0 {
        return None;
    }
    let dev = OpenDevice {
        fd,
        info: HidDevice {
            vendor_id: 0,
            product_id: 0,
            usage_page: 0,
            usage: 0,
            name: azul_css::AzString::from_const_str(""),
            serial: azul_css::AzString::from_const_str(""),
            instance: 0,
        },
    };

    let mut devinfo = HidrawDevinfo::default();
    if unsafe {
        libc::ioctl(
            fd,
            HIDIOCGRAWINFO as libc::Ioctl,
            std::ptr::addr_of_mut!(devinfo),
        )
    } < 0
    {
        return None;
    }

    let mut name_buf = [0u8; NAME_BUF];
    let name = if unsafe {
        libc::ioctl(
            fd,
            hidiocgrawname(NAME_BUF as u32) as libc::Ioctl,
            name_buf.as_mut_ptr(),
        )
    } >= 0
    {
        let end = name_buf.iter().position(|b| *b == 0).unwrap_or(NAME_BUF);
        String::from_utf8_lossy(&name_buf[..end]).into_owned()
    } else {
        // A device with no name string is still a usable device.
        String::new()
    };

    // The report descriptor gives the usage page/usage pair. Its absence is
    // not fatal - the vid/pid still identify the model.
    let (usage_page, usage) = read_top_level_usage(fd).unwrap_or((0, 0));

    // Serial from `HIDIOCGRAWUNIQ` (Linux 5.13+); older kernels fall back to the hidraw path.
    let mut uniq_buf = [0u8; NAME_BUF];
    let serial = if unsafe {
        libc::ioctl(
            fd,
            hidiocgrawuniq(NAME_BUF as u32) as libc::Ioctl,
            uniq_buf.as_mut_ptr(),
        )
    } >= 0
    {
        let end = uniq_buf.iter().position(|b| *b == 0).unwrap_or(NAME_BUF);
        String::from_utf8_lossy(&uniq_buf[..end]).trim().to_owned()
    } else {
        String::new()
    };
    // Kernel fields are signed 16-bit, so reinterpret as `u16` rather than widening
    // (USB IDs >= 0x8000 arrive negative).
    let vendor_id = devinfo.vendor as u16;
    let product_id = devinfo.product as u16;
    let instance =
        HidDevice::instance_for(vendor_id, product_id, &serial, path.as_os_str().as_bytes());

    let mut dev = dev;
    dev.info = HidDevice {
        vendor_id,
        product_id,
        usage_page,
        usage,
        name: name.into(),
        serial: serial.into(),
        instance,
    };
    Some(dev)
}

fn read_top_level_usage(fd: i32) -> Option<(u16, u16)> {
    let mut size: i32 = 0;
    if unsafe {
        libc::ioctl(
            fd,
            HIDIOCGRDESCSIZE as libc::Ioctl,
            std::ptr::addr_of_mut!(size),
        )
    } < 0
        || size <= 0
    {
        return None;
    }
    // Boxed: the struct is 4100 bytes and a stack copy per device on a
    // small-stack thread is asking for trouble.
    let mut desc = Box::new(HidrawReportDescriptor {
        size: size as u32,
        value: [0u8; HID_MAX_DESCRIPTOR_SIZE],
    });
    if unsafe {
        libc::ioctl(
            fd,
            HIDIOCGRDESC as libc::Ioctl,
            std::ptr::addr_of_mut!(*desc),
        )
    } < 0
    {
        return None;
    }
    let len = (desc.size as usize).min(HID_MAX_DESCRIPTOR_SIZE);
    Some(top_level_usage(&desc.value[..len]))
}

// Enumeration and polling

thread_local! {
    static OPEN: std::cell::RefCell<Vec<OpenDevice>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Re-enumerates `/dev/hidraw*` on startup and demand (hidraw has no hotplug without `libudev`).
pub fn enumerate(channel: &azul_layout::managers::hid::HidChannel) {
    let mut devices = Vec::new();
    let mut open = Vec::new();
    let Ok(entries) = std::fs::read_dir("/dev") else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with("hidraw") {
            continue;
        }
        if let Some(dev) = open_device(&entry.path()) {
            devices.push(dev.info.clone());
            open.push(dev);
        }
    }
    OPEN.with(|slot| *slot.borrow_mut() = open);
    channel.set_devices(devices);
}

/// Sweeps all open devices once per capability pump without blocking (avoids one thread per HID node).
pub fn poll(channel: &azul_layout::managers::hid::HidChannel) {
    OPEN.with(|slot| {
        let devices = slot.borrow();
        for dev in devices.iter() {
            // Bounded per device per pass: a device reporting faster than the
            // frame rate must not let one device starve the others, and the
            // channel drops the oldest anyway.
            for _ in 0..16 {
                let mut buf = [0u8; 64];
                let n = unsafe { libc::read(dev.fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    // `EAGAIN` on a non-blocking fd means the queue is empty, not an error.
                    break;
                }
                let n = n as usize;
                channel.push_report(HidReport {
                    device: dev.info.clone(),
                    // hidraw only prepends a report ID when the descriptor defines IDs;
                    // report `0` and forward raw bytes as received (matching WebHID and `HidReport::bytes`).
                    report_id: 0,
                    bytes: buf[..n].to_vec().into(),
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies ioctl encoding against kernel header constants (wrong request numbers fail
    /// silently with `EINVAL` and zero vendor IDs).
    #[test]
    fn the_ioctl_encoding_matches_the_kernel() {
        // _IOR('H', 0x03, struct hidraw_devinfo /* 8 bytes */)
        assert_eq!(HIDIOCGRAWINFO, 0x8008_4803);
        // _IOR('H', 0x01, int)
        assert_eq!(HIDIOCGRDESCSIZE, 0x8004_4801);
        // _IOC(_IOC_READ, 'H', 0x04, 256)
        assert_eq!(hidiocgrawname(256), 0x8100_4804);
    }

    /// The pair an app matches on. Page 0x01 usage 0x04 is "joystick".
    #[test]
    fn the_top_level_usage_is_read_from_the_descriptor_head() {
        // Usage Page (Generic Desktop) 0x05 0x01, Usage (Joystick) 0x09 0x04
        let desc = [0x05, 0x01, 0x09, 0x04, 0xA1, 0x01];
        assert_eq!(top_level_usage(&desc), (0x01, 0x04));
    }

    /// A two-byte usage page (vendor-defined, 0xFF00) must not be truncated
    /// to its first byte.
    #[test]
    fn a_two_byte_usage_page_is_read_whole() {
        // Usage Page 0x06 (size 2) 0x00 0xFF, Usage 0x09 0x01
        let desc = [0x06, 0x00, 0xFF, 0x09, 0x01];
        assert_eq!(top_level_usage(&desc), (0xFF00, 0x01));
    }

    /// A truncated descriptor must not read past its end.
    #[test]
    fn a_truncated_descriptor_does_not_overrun() {
        // Claims a 4-byte payload with only 1 byte present.
        let desc = [0x07, 0x01];
        assert_eq!(top_level_usage(&desc), (0, 0));
    }

    /// A long item (0xFE) is skipped by its own length rather than parsed.
    #[test]
    fn a_long_item_is_skipped_by_its_declared_size() {
        let mut desc = vec![0xFE, 0x02, 0x00, 0xAA, 0xBB];
        desc.extend_from_slice(&[0x05, 0x01, 0x09, 0x02]);
        assert_eq!(top_level_usage(&desc), (0x01, 0x02));
    }

    #[test]
    fn an_empty_descriptor_is_zero_not_a_panic() {
        assert_eq!(top_level_usage(&[]), (0, 0));
    }
}
