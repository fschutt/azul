//! The kernel calls rustix has no safe wrapper for. This is the only module of azinit with
//! `unsafe` code, so that the rest stays safe. Each function here pairs one raw call with the exact
//! argument the kernel reads for it, and says why that is sound:
//!
//! - the IPv4 and IPv6 interface and route ioctls of `init/net.rs`, on a socket of their family;
//! - the watchdog's timeout (`init/watchdog.rs`) and the SCSI pass-through of `s3d/smart.rs`;
//! - the signal handler that feeds init's self-pipe (`init/power.rs`);
//! - `SO_BINDTODEVICE`, `kexec_file_load`, `ioprio_set` and `execv`, which rustix does not offer;
//! - what a child of init gives up between fork and exec, and the handle it begins with
//!   (`init/supervisor.rs`, `init/locks.rs`).
//!
//! The structs are the kernel's own layouts for 64-bit Linux (x86_64 and aarch64). The tests at
//! the end check their sizes and field offsets against the values of the kernel headers, because
//! one wrong offset makes the kernel read the wrong bytes.

#![allow(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::ffi::{CStr, CString};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::OnceLock;

use rustix::ioctl::{Ioctl, IoctlOutput, Opcode};
use rustix::net::{AddressFamily, SocketFlags, SocketType};

// ---- ioctl ------------------------------------------------------------------------------------

/// An ioctl whose argument is a pointer to a `T` that the kernel reads and may write back. Its
/// output is the call's return value.
struct PtrIoctl<'a, T> {
    /// The request number.
    opcode: Opcode,
    /// The argument, borrowed exclusively for the call.
    arg: &'a mut T,
}

// SAFETY: `as_ptr` hands the kernel a pointer to a live `T` that nothing else uses during the call,
// and the output is the return value, not anything read through the pointer. That `T` is the
// kernel's struct for `opcode` is shown at each `rustix::ioctl::ioctl` call below.
unsafe impl<T> Ioctl for PtrIoctl<'_, T> {
    type Output = IoctlOutput;
    const IS_MUTATING: bool = true;

    fn opcode(&self) -> Opcode {
        self.opcode
    }

    fn as_ptr(&mut self) -> *mut core::ffi::c_void {
        (self.arg as *mut T).cast()
    }

    unsafe fn output_from_ptr(
        out: IoctlOutput,
        _ptr: *mut core::ffi::c_void,
    ) -> rustix::io::Result<IoctlOutput> {
        Ok(out)
    }
}

/// `WDIOC_SETTIMEOUT`, `_IOWR('W', 6, int)` (include/uapi/linux/watchdog.h), the same number on
/// x86_64 and aarch64.
const WDIOC_SETTIMEOUT: Opcode = 0xC004_5706;

/// Asks the watchdog behind `dev` (`/dev/watchdog`) for a timeout of `secs`; returns the one it
/// set.
pub fn watchdog_set_timeout(dev: &std::fs::File, secs: i32) -> io::Result<i32> {
    let mut v = secs;
    let arg = PtrIoctl {
        opcode: WDIOC_SETTIMEOUT,
        arg: &mut v,
    };
    // SAFETY: the request number carries its argument's size and direction: one 4-byte int, read
    // and written in place. `v` is that int.
    unsafe { rustix::ioctl::ioctl(dev, arg) }?;
    Ok(v)
}

// ---- IPv4 interfaces and routes -----------------------------------------------------------------

/// `IFNAMSIZ`: an interface name's buffer, its NUL included.
const IFNAMSIZ: usize = 16;
/// `AF_INET`, as the first field of a `struct sockaddr`.
const AF_INET: u16 = 2;

/// `SIOCADDRT` (include/uapi/linux/sockios.h): add a route.
const SIOCADDRT: Opcode = 0x890B;
/// `SIOCGIFFLAGS`: read an interface's flags.
const SIOCGIFFLAGS: Opcode = 0x8913;
/// `SIOCSIFFLAGS`: set an interface's flags.
const SIOCSIFFLAGS: Opcode = 0x8914;
/// `SIOCSIFADDR`: set an interface's address (IPv4: `struct ifreq`; IPv6: `struct in6_ifreq`).
const SIOCSIFADDR: Opcode = 0x8916;
/// `SIOCSIFNETMASK`: set an interface's IPv4 netmask.
const SIOCSIFNETMASK: Opcode = 0x891C;

/// `IFF_UP` (include/uapi/linux/if.h): the interface is up.
pub const IFF_UP: i16 = 0x1;
/// `IFF_RUNNING`: the interface's resources are allocated.
pub const IFF_RUNNING: i16 = 0x40;
/// `RTF_UP` (include/uapi/linux/route.h): the route is usable.
pub const RTF_UP: u16 = 0x1;
/// `RTF_GATEWAY`: the destination is behind a gateway.
pub const RTF_GATEWAY: u16 = 0x2;
/// `RTF_HOST`: the destination is one host, not a network.
pub const RTF_HOST: u16 = 0x4;

/// `addr` as a `struct sockaddr_in` with port 0, in the 16 bytes of a `struct sockaddr`: the
/// family in native byte order, the port and the address in network order, then 8 zero bytes.
fn sockaddr_in(addr: Ipv4Addr) -> [u8; 16] {
    let [f0, f1] = AF_INET.to_ne_bytes();
    let [a0, a1, a2, a3] = addr.octets();
    [f0, f1, 0, 0, a0, a1, a2, a3, 0, 0, 0, 0, 0, 0, 0, 0]
}

/// The kernel's `struct ifreq` (include/uapi/linux/if.h): the interface's name, then a union that
/// each request reads as something else (the flags, a `struct sockaddr`). Built and read only
/// through its methods.
#[repr(C, align(8))]
pub struct Ifreq {
    /// `ifr_name`: the interface name, NUL-terminated.
    name: [u8; IFNAMSIZ],
    /// `ifr_ifru`: the flags in its first two bytes (native byte order), or a `struct sockaddr`
    /// in its first 16. The union's largest member (`struct ifmap`) makes it 24 bytes.
    ifru: [u8; 24],
}

impl Ifreq {
    /// A request for interface `name`, everything else zero. The name is cut to IFNAMSIZ - 1
    /// bytes, so the last byte stays 0 and ends the string.
    pub fn new(name: &str) -> Ifreq {
        let mut req = Ifreq {
            name: [0; IFNAMSIZ],
            ifru: [0; 24],
        };
        for (dst, b) in req.name.iter_mut().zip(name.bytes().take(IFNAMSIZ - 1)) {
            *dst = b;
        }
        req
    }

    /// `ifr_flags`, as SIOCGIFFLAGS fills it in.
    pub fn flags(&self) -> i16 {
        let [b0, b1, ..] = self.ifru;
        i16::from_ne_bytes([b0, b1])
    }

    /// Sets `ifr_flags`, for SIOCSIFFLAGS; the rest of the union stays as it is.
    pub fn set_flags(&mut self, flags: i16) {
        if let Some(dst) = self.ifru.get_mut(..2) {
            dst.copy_from_slice(&flags.to_ne_bytes());
        }
    }

    /// Puts `addr` into the union as a `struct sockaddr_in`, for SIOCSIFADDR and SIOCSIFNETMASK.
    pub fn set_addr4(&mut self, addr: Ipv4Addr) {
        if let Some(dst) = self.ifru.get_mut(..16) {
            dst.copy_from_slice(&sockaddr_in(addr));
        }
    }
}

/// The `struct ifreq` requests of an AF_INET socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfreqOp {
    /// `SIOCGIFFLAGS`: the kernel writes the flags into the request.
    GetFlags,
    /// `SIOCSIFFLAGS`.
    SetFlags,
    /// `SIOCSIFADDR`, the address set with [`Ifreq::set_addr4`].
    SetAddr,
    /// `SIOCSIFNETMASK`, the mask set with [`Ifreq::set_addr4`].
    SetNetmask,
}

impl IfreqOp {
    fn opcode(self) -> Opcode {
        match self {
            IfreqOp::GetFlags => SIOCGIFFLAGS,
            IfreqOp::SetFlags => SIOCSIFFLAGS,
            IfreqOp::SetAddr => SIOCSIFADDR,
            IfreqOp::SetNetmask => SIOCSIFNETMASK,
        }
    }
}

/// The kernel's `struct rtentry` (include/uapi/linux/route.h), for SIOCADDRT on an AF_INET socket.
#[repr(C)]
struct Rtentry {
    /// `rt_pad1`, unused (0).
    pad1: core::ffi::c_ulong,
    /// The destination, a `struct sockaddr_in`.
    dst: [u8; 16],
    /// The next hop (with `RTF_GATEWAY`), a `struct sockaddr_in`.
    gateway: [u8; 16],
    /// The destination's netmask, a `struct sockaddr_in`.
    genmask: [u8; 16],
    /// The `RTF_*` flags.
    flags: u16,
    /// `rt_pad2`, unused (0).
    pad2: i16,
    /// `rt_pad3`, unused (0).
    pad3: core::ffi::c_ulong,
    /// `rt_pad4`, unused (null).
    pad4: *const core::ffi::c_void,
    /// The metric; 0 lets the kernel pick its default.
    metric: i16,
    /// The interface's name, NUL-terminated; the kernel reads it through this pointer.
    dev: *const core::ffi::c_char,
    /// `rt_mtu`, unused (0).
    mtu: core::ffi::c_ulong,
    /// `rt_window`, unused (0).
    window: core::ffi::c_ulong,
    /// `rt_irtt`, unused (0).
    irtt: u16,
}

/// An AF_INET datagram socket: the handle the IPv4 interface and route ioctls go through. The
/// socket's family decides which struct the kernel reads for a request, so these ioctls take only
/// this type. Closed on drop.
pub struct Inet4Ioctl(OwnedFd);

impl Inet4Ioctl {
    pub fn open() -> io::Result<Inet4Ioctl> {
        let fd = rustix::net::socket_with(
            AddressFamily::INET,
            SocketType::DGRAM,
            SocketFlags::CLOEXEC,
            None,
        )?;
        Ok(Inet4Ioctl(fd))
    }

    /// Runs `op` on `req`.
    pub fn ifreq(&self, op: IfreqOp, req: &mut Ifreq) -> io::Result<()> {
        let arg = PtrIoctl {
            opcode: op.opcode(),
            arg: req,
        };
        // SAFETY: on an AF_INET socket each `IfreqOp` request reads, and writes back, one
        // `struct ifreq` of 40 bytes, which `Ifreq` is (tested below).
        unsafe { rustix::ioctl::ioctl(&self.0, arg) }?;
        Ok(())
    }

    /// `SIOCADDRT`: adds the route to `dst`/`mask` via `gw` (none: 0.0.0.0) through interface
    /// `dev`, with the `RTF_*` `flags`.
    pub fn add_route(
        &self,
        dst: Ipv4Addr,
        mask: Ipv4Addr,
        gw: Option<Ipv4Addr>,
        dev: &CStr,
        flags: u16,
    ) -> io::Result<()> {
        let mut rt = Rtentry {
            pad1: 0,
            dst: sockaddr_in(dst),
            gateway: sockaddr_in(gw.unwrap_or(Ipv4Addr::UNSPECIFIED)),
            genmask: sockaddr_in(mask),
            flags,
            pad2: 0,
            pad3: 0,
            pad4: std::ptr::null(),
            metric: 0,
            dev: dev.as_ptr(),
            mtu: 0,
            window: 0,
            irtt: 0,
        };
        let arg = PtrIoctl {
            opcode: SIOCADDRT,
            arg: &mut rt,
        };
        // SAFETY: on an AF_INET socket SIOCADDRT reads one `struct rtentry` of 120 bytes, which
        // `Rtentry` is (tested below). The kernel reads the interface name through `rt.dev`, which
        // points into `dev`, borrowed until this function returns.
        unsafe { rustix::ioctl::ioctl(&self.0, arg) }?;
        Ok(())
    }
}

// ---- IPv6 addresses and routes --------------------------------------------------------------------

/// The kernel's `struct in6_ifreq` (include/uapi/linux/ipv6.h), for SIOCSIFADDR on an AF_INET6
/// socket.
#[repr(C)]
struct In6Ifreq {
    /// The address to add.
    addr: [u8; 16],
    /// Its prefix length.
    prefixlen: u32,
    /// The interface's index.
    ifindex: i32,
}

/// The kernel's `struct in6_rtmsg` (include/uapi/linux/ipv6_route.h), field for field, for
/// SIOCADDRT on an AF_INET6 socket.
#[repr(C)]
struct In6Rtmsg {
    /// The destination prefix; all zero for the default route.
    dst: [u8; 16],
    /// The source prefix; all zero.
    src: [u8; 16],
    /// The next hop.
    gateway: [u8; 16],
    /// `rtmsg_type`: unused by the ioctl path (0).
    kind: u32,
    /// The destination prefix length; 0 for the default route.
    dst_len: u16,
    /// The source prefix length; 0.
    src_len: u16,
    /// The route's metric.
    metric: u32,
    /// Unused here (0).
    info: core::ffi::c_ulong,
    /// The `RTF_*` flags.
    flags: u32,
    /// The interface's index.
    ifindex: i32,
}

/// An AF_INET6 datagram socket: the handle the IPv6 address and route ioctls go through (see
/// [`Inet4Ioctl`] for why it is a type of its own). Closed on drop.
pub struct Inet6Ioctl(OwnedFd);

impl Inet6Ioctl {
    pub fn open() -> io::Result<Inet6Ioctl> {
        let fd = rustix::net::socket_with(
            AddressFamily::INET6,
            SocketType::DGRAM,
            SocketFlags::CLOEXEC,
            None,
        )?;
        Ok(Inet6Ioctl(fd))
    }

    /// `SIOCSIFADDR`: adds `addr`/`prefix` to the interface with index `ifindex`.
    pub fn add_addr(&self, addr: Ipv6Addr, prefix: u8, ifindex: i32) -> io::Result<()> {
        let mut req = In6Ifreq {
            addr: addr.octets(),
            prefixlen: u32::from(prefix),
            ifindex,
        };
        let arg = PtrIoctl {
            opcode: SIOCSIFADDR,
            arg: &mut req,
        };
        // SAFETY: on an AF_INET6 socket SIOCSIFADDR reads one `struct in6_ifreq` of 24 bytes,
        // which `In6Ifreq` is (tested below).
        unsafe { rustix::ioctl::ioctl(&self.0, arg) }?;
        Ok(())
    }

    /// `SIOCADDRT`: adds the default route (`::/0`) via `gw` through the interface with index
    /// `ifindex`, with `metric` and the `RTF_*` `flags`.
    pub fn add_default_route(
        &self,
        gw: Ipv6Addr,
        metric: u32,
        flags: u32,
        ifindex: i32,
    ) -> io::Result<()> {
        let mut rt = In6Rtmsg {
            dst: [0; 16],
            src: [0; 16],
            gateway: gw.octets(),
            kind: 0,
            dst_len: 0,
            src_len: 0,
            metric,
            info: 0,
            flags,
            ifindex,
        };
        let arg = PtrIoctl {
            opcode: SIOCADDRT,
            arg: &mut rt,
        };
        // SAFETY: on an AF_INET6 socket SIOCADDRT reads one `struct in6_rtmsg` of 80 bytes, which
        // `In6Rtmsg` is (tested below).
        unsafe { rustix::ioctl::ioctl(&self.0, arg) }?;
        Ok(())
    }
}

/// `SO_BINDTODEVICE`: `sock` sends and receives only on interface `iface`, even before the
/// interface has an address. rustix has no wrapper for this option.
pub fn bind_to_device(sock: BorrowedFd<'_>, iface: &CStr) -> io::Result<()> {
    let name = iface.to_bytes();
    let len = libc::socklen_t::try_from(name.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "iface"))?;
    // SAFETY: the kernel reads `len` bytes from the pointer, and `name` has that many.
    let r = unsafe {
        libc::setsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            name.as_ptr().cast(),
            len,
        )
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// ---- SCSI pass-through ------------------------------------------------------------------------------

/// `SG_IO` (include/scsi/sg.h): send a SCSI command, wait for it.
const SG_IO: Opcode = 0x2285;
/// `SG_DXFER_FROM_DEV`: the command reads data from the device.
const SG_DXFER_FROM_DEV: i32 = -3;
/// `SG_DXFER_NONE`: the command moves no data.
const SG_DXFER_NONE: i32 = -1;

/// Linux's `sg_io_hdr_t` from include/scsi/sg.h (see `man 4 sg`). The fields keep the kernel's
/// order and types; [`sg_io`] fills in the request and reads back the statuses.
#[repr(C)]
struct SgIoHdr {
    /// Always `'S'`.
    interface_id: i32,
    /// [`SG_DXFER_FROM_DEV`] when data comes back, else [`SG_DXFER_NONE`].
    dxfer_direction: i32,
    /// The command's length (6 to 16 bytes).
    cmd_len: u8,
    /// The sense buffer's size.
    mx_sb_len: u8,
    /// 0: `dxferp` is one buffer, not a list.
    iovec_count: u16,
    /// The data buffer's size.
    dxfer_len: u32,
    /// The data buffer (null without data).
    dxferp: *mut core::ffi::c_void,
    /// The command; the kernel only reads it.
    cmdp: *const u8,
    /// The sense buffer.
    sbp: *mut u8,
    /// In milliseconds.
    timeout: u32,
    /// Unused here (0).
    flags: u32,
    /// Unused here (0).
    pack_id: i32,
    /// Unused here (null).
    usr_ptr: *mut core::ffi::c_void,
    /// The SCSI status (out).
    status: u8,
    /// Out, unused here (`status` holds the whole status byte).
    masked_status: u8,
    /// Out, unused here.
    msg_status: u8,
    /// How much sense data the kernel wrote (out).
    sb_len_wr: u8,
    /// Non-zero when the host adapter failed the command (out).
    host_status: u16,
    /// Non-zero when the driver failed the command; `DRIVER_SENSE` (8) only says sense came back
    /// (out).
    driver_status: u16,
    /// The bytes of `dxfer_len` the device did not transfer (out).
    resid: i32,
    /// Out, unused here.
    duration: u32,
    /// Out, unused here.
    info: u32,
}

/// What came back from one `SG_IO` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SgResult {
    /// The ioctl's return value (0).
    pub rc: i32,
    /// The SCSI status byte: 0 GOOD, 2 CHECK CONDITION (the sense buffer says why).
    pub status: u8,
    /// Non-zero when the host adapter failed the command.
    pub host_status: u16,
    /// The driver's status; `DRIVER_SENSE` (8) alone only says sense data came back.
    pub driver_status: u16,
    /// How many bytes of the data buffer were not filled.
    pub resid: i32,
}

impl SgResult {
    /// The command reached the device and the host adapter and driver report no failure (the
    /// device's own status is the caller's to read).
    pub fn delivered(&self) -> bool {
        self.rc == 0 && self.host_status == 0 && self.driver_status & !0x08 == 0
    }

    /// Delivered and answered GOOD.
    pub fn good(&self) -> bool {
        self.delivered() && self.status == 0
    }

    /// How many bytes of a 512-byte data buffer the device filled.
    pub fn filled(&self) -> usize {
        usize::try_from(512i32.saturating_sub(self.resid.max(0))).unwrap_or(0)
    }
}

/// Sends the SCSI command `cdb` (6 to 16 bytes) to the disk `dev` (`/dev/sda`) over `SG_IO`,
/// waiting at most `timeout_ms`. `data` (if any) is the 512-byte buffer the device fills; `sense`
/// gets the sense data. A CDB of another length is refused before the kernel sees it.
pub fn sg_io(
    dev: &std::fs::File,
    cdb: &[u8],
    data: Option<&mut [u8; 512]>,
    sense: &mut [u8; 32],
    timeout_ms: u32,
) -> io::Result<SgResult> {
    let cmd_len = match u8::try_from(cdb.len()) {
        Ok(n @ 6..=16) => n,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a SCSI command is 6 to 16 bytes",
            ))
        }
    };
    let has_data = data.is_some();
    let (dxferp, dxfer_len) = match data {
        Some(d) => (d.as_mut_ptr().cast::<core::ffi::c_void>(), 512u32),
        None => (std::ptr::null_mut(), 0),
    };
    let mut hdr = SgIoHdr {
        interface_id: i32::from(b'S'),
        dxfer_direction: if has_data {
            SG_DXFER_FROM_DEV
        } else {
            SG_DXFER_NONE
        },
        cmd_len,
        mx_sb_len: 32,
        iovec_count: 0,
        dxfer_len,
        dxferp,
        cmdp: cdb.as_ptr(),
        sbp: sense.as_mut_ptr(),
        timeout: timeout_ms,
        flags: 0,
        pack_id: 0,
        usr_ptr: std::ptr::null_mut(),
        status: 0,
        masked_status: 0,
        msg_status: 0,
        sb_len_wr: 0,
        host_status: 0,
        driver_status: 0,
        resid: 0,
        duration: 0,
        info: 0,
    };
    let arg = PtrIoctl {
        opcode: SG_IO,
        arg: &mut hdr,
    };
    // SAFETY: SG_IO reads and writes back one `sg_io_hdr_t` of 88 bytes, which `SgIoHdr` is
    // (tested below). The kernel reads `cmd_len` bytes of `cdb` (its length, checked above to be
    // 6 to 16), writes at most `dxfer_len` bytes into `data` (512, or none with a null pointer)
    // and at most `mx_sb_len` (32) into `sense`. All three are borrowed until this function
    // returns.
    let rc = unsafe { rustix::ioctl::ioctl(dev, arg) }?;
    Ok(SgResult {
        rc,
        status: hdr.status,
        host_status: hdr.host_status,
        driver_status: hdr.driver_status,
        resid: hdr.resid,
    })
}

// ---- signals ----------------------------------------------------------------------------------------

/// The write end of init's signal self-pipe, set once by [`forward_signals`].
static SIGNAL_PIPE: OnceLock<OwnedFd> = OnceLock::new();

/// The handler of every signal init takes. A handler may only make async-signal-safe calls. This
/// one loads the pipe (an atomic read once it is set) and writes the signal's number into it with
/// rustix's raw write(2), which does not touch errno.
extern "C" fn on_signal(sig: core::ffi::c_int) {
    if let Some(fd) = SIGNAL_PIPE.get() {
        // A full pipe drops the byte. For SIGCHLD that is fine, because the main loop reaps every
        // 5 s anyway.
        let _ = rustix::io::write(fd, &[sig as u8]);
    }
}

/// Makes each of `signals` write its number (one byte) into `pipe`, the non-blocking write end of
/// init's self-pipe, from a handler installed with `SA_RESTART`. Returns the signals whose handler
/// could not be installed, with the error. init calls it once; a second call keeps the first pipe
/// and is refused.
pub fn forward_signals(pipe: OwnedFd, signals: &[i32]) -> io::Result<Vec<(i32, io::Error)>> {
    if SIGNAL_PIPE.set(pipe).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the signal handlers are installed already",
        ));
    }
    // SAFETY: zero is a valid value for every field of `struct sigaction` (no handler, no flags,
    // no restorer, an empty mask), and `sigemptyset` only writes the mask it is given.
    let sa = unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_signal as extern "C" fn(core::ffi::c_int) as libc::sighandler_t;
        sa.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        sa
    };
    let mut failed = Vec::new();
    for &sig in signals {
        // SAFETY: `on_signal` makes only async-signal-safe calls (see there) and `sa` is a whole
        // `struct sigaction`; musl adds the restorer the kernel needs to return from the handler.
        let rc = unsafe { libc::sigaction(sig, &sa, std::ptr::null_mut()) };
        if rc != 0 {
            failed.push((sig, io::Error::last_os_error()));
        }
    }
    Ok(failed)
}

// ---- processes --------------------------------------------------------------------------------------

/// `kexec_file_load(2)`'s number. libc's aarch64 musl table stops short of it (its gnu table has
/// it), so there it is the kernel's generic number.
#[cfg(target_arch = "aarch64")]
const SYS_KEXEC_FILE_LOAD: libc::c_long = 294;
#[cfg(not(target_arch = "aarch64"))]
const SYS_KEXEC_FILE_LOAD: libc::c_long = libc::SYS_kexec_file_load;
/// The `kexec_file_load` flag for "no initramfs": the kernel image carries everything.
const KEXEC_FILE_NO_INITRAMFS: libc::c_ulong = 0x4;

/// `kexec_file_load(2)`: loads the kernel image in `kernel`, without an initramfs and with the
/// command line `cmdline`, for a later `reboot(LINUX_REBOOT_CMD_KEXEC)`. rustix has no wrapper.
pub fn kexec_file_load(kernel: BorrowedFd<'_>, cmdline: &CStr) -> io::Result<()> {
    let len = cmdline.to_bytes_with_nul().len();
    // SAFETY: the arguments are the kernel's fd, the initrd's fd (-1: none), the command line's
    // length with its NUL, the command line and the flags. The kernel reads `len` bytes of
    // `cmdline`, which has exactly that many; `kernel` and `cmdline` are borrowed for the call.
    let rc = unsafe {
        libc::syscall(
            SYS_KEXEC_FILE_LOAD,
            kernel.as_raw_fd() as libc::c_long,
            -1 as libc::c_long,
            len as libc::c_ulong,
            cmdline.as_ptr(),
            KEXEC_FILE_NO_INITRAMFS,
        )
    };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `ioprio_set`'s "who": a thread id, 0 for the calling thread.
const IOPRIO_WHO_PROCESS: libc::c_long = 1;
/// The best-effort I/O class; its levels run 0 (first) to 7 (last).
const IOPRIO_CLASS_BE: libc::c_long = 2;
const IOPRIO_CLASS_SHIFT: libc::c_long = 13;

/// Puts the calling thread at the lowest best-effort I/O priority (level 7): the burn-in of one
/// disk yields to the serving work on a live server. Not the idle class, which a busy disk would
/// starve for days. rustix has no wrapper.
pub fn lowest_io_priority() -> io::Result<()> {
    let prio = (IOPRIO_CLASS_BE << IOPRIO_CLASS_SHIFT) | 7;
    // SAFETY: ioprio_set takes three integers (which, who, ioprio) and reads no memory of ours.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_ioprio_set,
            IOPRIO_WHO_PROCESS,
            0 as libc::c_long,
            prio,
        )
    };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `execv(path, argv)`: replaces this process with `path`, which keeps its pid and environment.
/// Returns only the error. rustix has no wrapper.
pub fn execv(path: &CStr, argv: &[CString]) -> io::Error {
    let mut ptrs: Vec<*const core::ffi::c_char> = argv.iter().map(|a| a.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    // SAFETY: `path` is a C string and `ptrs` a null-terminated array of C strings, all alive for
    // the call.
    unsafe { libc::execv(path.as_ptr(), ptrs.as_ptr()) };
    io::Error::last_os_error()
}

/// As whom a child of init runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAs {
    /// As this user, with the group of the same number and no other.
    User(u32),
    /// As the user that starts it. A test that does not run as root has no other.
    WhoStartsIt,
}

/// The number of the line to init in a child: the first one after its standard input and outputs.
const LINE: RawFd = 3;

/// Makes the child of `cmd` begin with little: its standard input and outputs, `line` as handle 3, the
/// user `who`, no group and no capability, and no way to more. Drop `cmd` after the start: it holds
/// the child's end of the line, and init hears the end of the child only when nobody else has it.
pub fn begin_with(cmd: &mut std::process::Command, who: RunAs, line: OwnedFd) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs in the child between fork and exec, where only async-signal-safe
    // calls are sound. Both functions make system calls only (no allocation, no lock), and their
    // errors are `io::Error`s made from a raw errno, which do not allocate either.
    unsafe {
        cmd.pre_exec(move || {
            keep_only(&line)?;
            drop_privileges(who)
        });
    }
}

/// Puts `line` at handle 3 and marks every later handle to be closed at the exec, whoever opened it.
/// (The pipe on which the standard library reports a failed exec has a later number too: it asks for
/// it after init opened its log and `line`. Had it number 3, a failed exec would be written into the
/// line, and init ends a child that says something else than that its locks are closed.)
fn keep_only(line: &OwnedFd) -> io::Result<()> {
    if line.as_raw_fd() == LINE {
        rustix::io::fcntl_setfd(line, rustix::io::FdFlags::empty())?;
    } else {
        // SAFETY: two numbers of handles; the call reads no memory of ours.
        if unsafe { libc::dup2(line.as_raw_fd(), LINE) } != LINE {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: three numbers; the call reads no memory of ours.
    let marked = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            LINE.cast_unsigned() + 1,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if marked != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Drops to the user of `who` (and the group of the same number), with no supplementary group. A
/// process that was root has no capability after it: the kernel clears them with the last user id that
/// was 0. It always sets no-new-privileges. It must stay async-signal-safe (see [`begin_with`]): no
/// allocation, no lock, only rustix's system calls.
fn drop_privileges(who: RunAs) -> io::Result<()> {
    use rustix::thread::{self, Gid, Uid};
    match who {
        RunAs::User(uid) => {
            // The gid goes before the uid: once the uid is dropped, the gid can no longer change.
            // These calls change only the calling thread, which in the forked child is the only one.
            thread::set_thread_groups(&[])?;
            thread::set_thread_gid(Gid::from_raw_unchecked(uid))?;
            thread::set_thread_uid(Uid::from_raw_unchecked(uid))?;
        }
        RunAs::WhoStartsIt => {}
    }
    // Nothing the child executes can gain privileges (setuid binaries, file capabilities).
    thread::set_no_new_privs(true)?;
    Ok(())
}

/// The line to init that this process was started with ([`begin_with`]): handle 3.
///
/// # Errors
/// Handle 3 is no socket (somebody else than init started the program), or it was taken already.
pub fn line_to_init() -> io::Result<UnixStream> {
    /// A handle has one owner. This is a static because the number 3 belongs to the whole process.
    static TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // SAFETY: the borrow ends with the next line, and a number without a handle behind it is an
    // error of the call (EBADF) and nothing else.
    let there = unsafe { BorrowedFd::borrow_raw(LINE) };
    if rustix::net::sockopt::socket_domain(there)? != AddressFamily::UNIX {
        return Err(io::Error::other("it is no line between two processes"));
    }
    if TAKEN.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err(io::Error::other("it was taken already"));
    }
    // SAFETY: the handle is open, as the call above showed; the process was started with it and
    // nothing in it has it yet, since only this function takes number 3, and only once.
    let line = unsafe { OwnedFd::from_raw_fd(LINE) };
    rustix::io::fcntl_setfd(&line, rustix::io::FdFlags::CLOEXEC)?;
    Ok(UnixStream::from(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    /// SIOCGIFFLAGS and friends copy a whole `struct ifreq` in and out: 16 bytes of name, then the
    /// 24-byte union, 8-aligned on 64-bit Linux. A shorter struct would let the kernel write past it.
    #[test]
    fn the_interface_request_has_the_kernels_layout() {
        assert_eq!(size_of::<Ifreq>(), 40);
        assert_eq!(align_of::<Ifreq>(), 8);
        assert_eq!(offset_of!(Ifreq, name), 0);
        assert_eq!(offset_of!(Ifreq, ifru), 16);
        assert_eq!(size_of::<Ifreq>(), size_of::<libc::ifreq>());
    }

    /// `struct rtentry` on 64-bit Linux (include/uapi/linux/route.h): the three sockaddrs from
    /// byte 8, the flags at 56, the device pointer at 88, 120 bytes in all.
    #[test]
    fn the_ipv4_route_request_has_the_kernels_layout() {
        assert_eq!(size_of::<Rtentry>(), 120);
        assert_eq!(offset_of!(Rtentry, pad1), 0);
        assert_eq!(offset_of!(Rtentry, dst), 8);
        assert_eq!(offset_of!(Rtentry, gateway), 24);
        assert_eq!(offset_of!(Rtentry, genmask), 40);
        assert_eq!(offset_of!(Rtentry, flags), 56);
        assert_eq!(offset_of!(Rtentry, pad2), 58);
        assert_eq!(offset_of!(Rtentry, pad3), 64);
        assert_eq!(offset_of!(Rtentry, pad4), 72);
        assert_eq!(offset_of!(Rtentry, metric), 80);
        assert_eq!(offset_of!(Rtentry, dev), 88);
        assert_eq!(offset_of!(Rtentry, mtu), 96);
        assert_eq!(offset_of!(Rtentry, window), 104);
        assert_eq!(offset_of!(Rtentry, irtt), 112);
        // libc has `rtentry` only for musl among the Linux targets.
        #[cfg(target_env = "musl")]
        assert_eq!(size_of::<Rtentry>(), size_of::<libc::rtentry>());
    }

    /// `struct in6_ifreq` (include/uapi/linux/ipv6.h): the address, then the prefix length and
    /// the interface index.
    #[test]
    fn the_ipv6_address_request_has_the_kernels_layout() {
        assert_eq!(size_of::<In6Ifreq>(), 24);
        assert_eq!(offset_of!(In6Ifreq, addr), 0);
        assert_eq!(offset_of!(In6Ifreq, prefixlen), 16);
        assert_eq!(offset_of!(In6Ifreq, ifindex), 20);
    }

    /// The request SIOCADDRT reads on an AF_INET6 socket is the kernel's `struct in6_rtmsg`
    /// (include/uapi/linux/ipv6_route.h; libc's `in6_rtmsg`): dst, src, gateway, type, dst_len,
    /// src_len, metric, info, flags, ifindex. Any other layout makes the kernel read the prefix
    /// length, the flags and the interface from the wrong bytes, and the route is refused.
    #[test]
    fn the_ipv6_route_request_has_the_kernels_layout() {
        assert_eq!(size_of::<In6Rtmsg>(), size_of::<libc::in6_rtmsg>());
        assert_eq!(size_of::<In6Rtmsg>(), 80);
        assert_eq!(offset_of!(In6Rtmsg, dst), 0);
        assert_eq!(offset_of!(In6Rtmsg, src), 16);
        assert_eq!(offset_of!(In6Rtmsg, gateway), 32);
        assert_eq!(offset_of!(In6Rtmsg, kind), 48);
        assert_eq!(offset_of!(In6Rtmsg, dst_len), 52);
        assert_eq!(offset_of!(In6Rtmsg, src_len), 54);
        assert_eq!(offset_of!(In6Rtmsg, metric), 56);
        assert_eq!(offset_of!(In6Rtmsg, info), 64);
        assert_eq!(offset_of!(In6Rtmsg, flags), 72);
        assert_eq!(offset_of!(In6Rtmsg, ifindex), 76);
    }

    /// `sg_io_hdr_t` on 64-bit Linux (include/scsi/sg.h): the three pointers at 16, 24 and 32,
    /// `usr_ptr` at 56, `host_status` at 68, 88 bytes in all.
    #[test]
    fn the_scsi_pass_through_header_has_the_kernels_layout() {
        assert_eq!(size_of::<SgIoHdr>(), 88);
        assert_eq!(offset_of!(SgIoHdr, interface_id), 0);
        assert_eq!(offset_of!(SgIoHdr, dxfer_direction), 4);
        assert_eq!(offset_of!(SgIoHdr, cmd_len), 8);
        assert_eq!(offset_of!(SgIoHdr, mx_sb_len), 9);
        assert_eq!(offset_of!(SgIoHdr, iovec_count), 10);
        assert_eq!(offset_of!(SgIoHdr, dxfer_len), 12);
        assert_eq!(offset_of!(SgIoHdr, dxferp), 16);
        assert_eq!(offset_of!(SgIoHdr, cmdp), 24);
        assert_eq!(offset_of!(SgIoHdr, sbp), 32);
        assert_eq!(offset_of!(SgIoHdr, timeout), 40);
        assert_eq!(offset_of!(SgIoHdr, flags), 44);
        assert_eq!(offset_of!(SgIoHdr, pack_id), 48);
        assert_eq!(offset_of!(SgIoHdr, usr_ptr), 56);
        assert_eq!(offset_of!(SgIoHdr, status), 64);
        assert_eq!(offset_of!(SgIoHdr, masked_status), 65);
        assert_eq!(offset_of!(SgIoHdr, msg_status), 66);
        assert_eq!(offset_of!(SgIoHdr, sb_len_wr), 67);
        assert_eq!(offset_of!(SgIoHdr, host_status), 68);
        assert_eq!(offset_of!(SgIoHdr, driver_status), 70);
        assert_eq!(offset_of!(SgIoHdr, resid), 72);
        assert_eq!(offset_of!(SgIoHdr, duration), 76);
        assert_eq!(offset_of!(SgIoHdr, info), 80);
    }

    /// The request numbers and flags are the kernel's; libc carries the same values, from the
    /// kernel headers too.
    #[test]
    fn the_request_numbers_and_flags_are_the_kernels() {
        assert_eq!(
            WDIOC_SETTIMEOUT,
            rustix::ioctl::opcode::read_write::<i32>(b'W', 6)
        );
        assert_eq!(u64::from(SIOCADDRT), libc::SIOCADDRT);
        assert_eq!(u64::from(SIOCGIFFLAGS), libc::SIOCGIFFLAGS);
        assert_eq!(u64::from(SIOCSIFFLAGS), libc::SIOCSIFFLAGS);
        assert_eq!(u64::from(SIOCSIFADDR), libc::SIOCSIFADDR);
        assert_eq!(u64::from(SIOCSIFNETMASK), libc::SIOCSIFNETMASK);
        assert_eq!(i32::from(IFF_UP), libc::IFF_UP);
        assert_eq!(i32::from(IFF_RUNNING), libc::IFF_RUNNING);
        assert_eq!(RTF_UP, libc::RTF_UP);
        assert_eq!(RTF_GATEWAY, libc::RTF_GATEWAY);
        assert_eq!(RTF_HOST, libc::RTF_HOST);
        assert_eq!(i32::from(AF_INET), libc::AF_INET);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(SYS_KEXEC_FILE_LOAD, 320);
        #[cfg(target_arch = "aarch64")]
        assert_eq!(SYS_KEXEC_FILE_LOAD, 294);
    }

    /// The kernel reads a `struct sockaddr_in` as: family (native order), port, address (network
    /// order), 8 zero bytes. Both targets are little-endian.
    #[test]
    fn an_ipv4_address_becomes_the_kernels_sockaddr_in() {
        assert_eq!(
            sockaddr_in(Ipv4Addr::new(10, 0, 2, 15)),
            [2, 0, 0, 0, 10, 0, 2, 15, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        let mut req = Ifreq::new("eth0");
        req.set_addr4(Ipv4Addr::new(192, 168, 1, 2));
        assert_eq!(&req.name[..5], b"eth0\0");
        assert_eq!(&req.ifru[..8], &[2, 0, 0, 0, 192, 168, 1, 2]);
        assert_eq!(&req.ifru[16..], &[0; 8], "the rest of the union stays zero");
    }

    #[test]
    fn an_interface_name_is_cut_so_it_stays_nul_terminated_and_the_flags_round_trip() {
        let mut req = Ifreq::new("a-very-long-interface-name");
        assert_eq!(req.name[IFNAMSIZ - 1], 0);
        assert_eq!(&req.name[..15], b"a-very-long-int");
        req.set_flags(IFF_UP | IFF_RUNNING);
        assert_eq!(req.flags(), 0x41);
        assert_eq!(&req.ifru[..2], &0x41i16.to_ne_bytes());
    }
}
