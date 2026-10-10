//! Thin, checked wrappers over the system calls init needs (mount, reboot, ioctl, sysctl). They
//! report errors instead of panicking, because a panic in PID 1 brings the node down.

#![allow(unsafe_code)]

use std::ffi::CString;
use std::io;

pub fn errno() -> io::Error {
    io::Error::last_os_error()
}

fn cstr(s: &str) -> io::Result<CString> {
    CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in string"))
}

pub fn mount(
    src: &str,
    target: &str,
    fstype: &str,
    flags: libc::c_ulong,
    data: &str,
) -> io::Result<()> {
    let (s, t, f, d) = (cstr(src)?, cstr(target)?, cstr(fstype)?, cstr(data)?);
    let r = unsafe {
        libc::mount(
            s.as_ptr(),
            t.as_ptr(),
            f.as_ptr(),
            flags,
            d.as_ptr() as *const libc::c_void,
        )
    };
    if r != 0 {
        return Err(errno());
    }
    Ok(())
}

/// Unmounts lazily (`MNT_DETACH`): the mount disappears at once, and the kernel lets go of the file
/// system when its last user is gone. A file still open somewhere cannot make the call fail.
pub fn umount(target: &str) -> io::Result<()> {
    let t = cstr(target)?;
    let r = unsafe { libc::umount2(t.as_ptr(), libc::MNT_DETACH) };
    if r != 0 {
        return Err(errno());
    }
    Ok(())
}

pub fn sync() {
    unsafe { libc::sync() };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    /// Power the machine off.
    Off,
    /// Restart through the firmware.
    Reboot,
    /// Start the kernel loaded with `kexec_file_load`, without going through the firmware.
    Kexec,
}

/// Never returns on success. The caller syncs first, with a time limit (`run_bounded`), because a
/// `sync` here could wait for a dead disk forever.
pub fn reboot(what: Power) -> io::Result<()> {
    let cmd = match what {
        Power::Off => libc::LINUX_REBOOT_CMD_POWER_OFF,
        Power::Reboot => libc::LINUX_REBOOT_CMD_RESTART,
        Power::Kexec => libc::LINUX_REBOOT_CMD_KEXEC,
    };
    let r = unsafe { libc::reboot(cmd) };
    if r != 0 {
        return Err(errno());
    }
    Ok(())
}

/// `echo value > /proc/sys/<key with dots as slashes>`.
pub fn sysctl(key: &str, value: &str) -> io::Result<()> {
    std::fs::write(format!("/proc/sys/{}", key.replace('.', "/")), value)
}

pub fn write_file(path: &str, value: &str) -> io::Result<()> {
    std::fs::write(path, value)
}

pub fn set_hostname(name: &str) -> io::Result<()> {
    let r = unsafe { libc::sethostname(name.as_ptr() as *const libc::c_char, name.len()) };
    if r != 0 {
        return Err(errno());
    }
    Ok(())
}

pub fn chown(path: &str, uid: u32, gid: u32) -> io::Result<()> {
    let p = cstr(path)?;
    let r = unsafe { libc::chown(p.as_ptr(), uid, gid) };
    if r != 0 {
        return Err(errno());
    }
    Ok(())
}

pub fn set_time(unix: i64) -> io::Result<()> {
    let ts = libc::timespec {
        tv_sec: unix as _,
        tv_nsec: 0,
    };
    let r = unsafe { libc::clock_settime(libc::CLOCK_REALTIME, &ts) };
    if r != 0 {
        return Err(errno());
    }
    Ok(())
}

/// Microseconds since the kernel started (`CLOCK_BOOTTIME`, the clock of the kernel's own lines).
pub fn boottime_us() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let r = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
    if r != 0 {
        return 0;
    }
    (ts.tv_sec.max(0) as u64)
        .saturating_mul(1_000_000)
        .saturating_add((ts.tv_nsec.max(0) as u64) / 1000)
}

/// Reaps every exited child without blocking; returns the (pid, status) pairs.
pub fn reap() -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    loop {
        let mut status: libc::c_int = 0;
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        if pid <= 0 {
            break;
        }
        out.push((pid, status));
    }
    out
}

pub fn kill(pid: i32, sig: libc::c_int) -> io::Result<()> {
    if unsafe { libc::kill(pid, sig) } != 0 {
        return Err(errno());
    }
    Ok(())
}

/// Runs `f` on a thread of its own and waits at most `limit` for it. A call into a dying disk (a
/// superblock read, a mount, `sync`) can sleep in the kernel forever. Then PID 1 goes on without it
/// and gets None, which the caller logs. Such a thread stays stuck, so at most 8 of these calls may
/// run at once; more are refused right away.
pub fn run_bounded<T: Send + 'static>(
    name: &str,
    limit: std::time::Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    if RUNNING.fetch_add(1, Ordering::SeqCst) >= 8 {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let r = f();
            RUNNING.fetch_sub(1, Ordering::SeqCst);
            let _ = tx.send(r); // the caller may have given up waiting
        });
    if spawned.is_err() {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    rx.recv_timeout(limit).ok()
}

/// `WDIOC_SETTIMEOUT` (`_IOWR('W', 6, int)`, the same number on x86-64 and arm64): asks the watchdog
/// behind `f` for a timeout of `secs`; returns the one it set.
pub fn watchdog_set_timeout(f: &std::fs::File, secs: i32) -> io::Result<i32> {
    use std::os::unix::io::AsRawFd;
    const WDIOC_SETTIMEOUT: libc::c_ulong = 0xC004_5706;
    let mut v: libc::c_int = secs;
    let r = unsafe {
        libc::ioctl(
            f.as_raw_fd(),
            WDIOC_SETTIMEOUT as _,
            &mut v as *mut libc::c_int,
        )
    };
    if r < 0 {
        return Err(errno());
    }
    Ok(v)
}

/// Turns XON/XOFF flow control off on a terminal (`IXON`), so a Ctrl-S on the console cannot stop
/// init's writes. Anything that is not a terminal answers ENOTTY.
pub fn console_no_flow_control(f: &std::fs::File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let fd = f.as_raw_fd();
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut t) } != 0 {
        return Err(errno());
    }
    t.c_iflag &= !libc::IXON;
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &t) } != 0 {
        return Err(errno());
    }
    Ok(())
}

/// Waits at most `ms` milliseconds for `f` to take a write.
pub fn wait_writable(f: &std::fs::File, ms: i32) -> bool {
    use std::os::unix::io::AsRawFd;
    let mut p = libc::pollfd {
        fd: f.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    let r = unsafe { libc::poll(&mut p, 1, ms) };
    r > 0 && (p.revents & libc::POLLOUT) != 0
}

/// A datagram socket of some address family, used only as a handle for interface ioctls. The
/// file descriptor is closed on drop.
pub struct IoctlSock(pub libc::c_int);

impl IoctlSock {
    pub fn new(family: libc::c_int) -> io::Result<IoctlSock> {
        let fd = unsafe { libc::socket(family, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(errno());
        }
        Ok(IoctlSock(fd))
    }
    /// Runs ioctl `req` with `arg`. `T` must be the type the kernel expects for `req`.
    pub fn call<T>(&self, req: libc::c_ulong, arg: &mut T) -> io::Result<()> {
        let r = unsafe { libc::ioctl(self.0, req as _, arg as *mut T) };
        if r < 0 {
            return Err(errno());
        }
        Ok(())
    }
}

impl Drop for IoctlSock {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.0);
        }
    }
}

/// An `ifreq` for interface `name`, everything else zero.
pub fn ifreq(name: &str) -> libc::ifreq {
    let mut req: libc::ifreq = unsafe { std::mem::zeroed() };
    // The name is cut to IFNAMSIZ - 1 bytes, so the last byte stays 0 and ends the string.
    for (dst, b) in req
        .ifr_name
        .iter_mut()
        .zip(name.bytes().take(libc::IFNAMSIZ - 1))
    {
        *dst = b as libc::c_char;
    }
    req
}

/// `addr` as a `sockaddr` for the interface ioctls. sockaddr_in and sockaddr are both 16 bytes on
/// Linux, so the transmute below is sound.
pub fn sockaddr_in(addr: std::net::Ipv4Addr) -> libc::sockaddr {
    let mut sin: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sin.sin_family = libc::AF_INET as libc::sa_family_t;
    sin.sin_addr = libc::in_addr {
        s_addr: u32::from(addr).to_be(),
    };
    unsafe { std::mem::transmute::<libc::sockaddr_in, libc::sockaddr>(sin) }
}

/// `execv(path, argv)`: replaces this process; returns only the error.
pub fn execv(path: &std::ffi::CStr, argv: &[std::ffi::CString]) -> io::Error {
    let mut ptrs: Vec<*const libc::c_char> = argv.iter().map(|a| a.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    unsafe { libc::execv(path.as_ptr(), ptrs.as_ptr()) };
    errno()
}

/// Sleeps forever. PID 1 must never exit, or the kernel panics, so this is the last resort when
/// nothing else can run.
pub fn sleep_forever() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
