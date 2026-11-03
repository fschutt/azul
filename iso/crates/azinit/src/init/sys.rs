//! Thin, checked wrappers over the system calls init needs (mount, reboot, ioctl, sysctl). They
//! report errors instead of panicking, because a panic in PID 1 brings the node down.

use std::ffi::CString;
use std::io;

use rustix::event::{PollFd, PollFlags};
use rustix::io::Errno;
use rustix::mount::{MountFlags, UnmountFlags};
use rustix::process::{Gid, Pid, Signal, Uid, WaitOptions, WaitStatus};
use rustix::system::RebootCommand;
use rustix::termios::{InputModes, OptionalActions};
use rustix::time::{ClockId, DynamicClockId, Timespec};

pub use crate::util::sys_raw::{execv, watchdog_set_timeout};

fn cstr(s: &str) -> io::Result<CString> {
    CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in string"))
}

pub fn mount(
    src: &str,
    target: &str,
    fstype: &str,
    flags: MountFlags,
    data: &str,
) -> io::Result<()> {
    // The options go in as a C string even when empty, so the kernel gets "" and not a null
    // pointer, the same as for the other three strings.
    let d = cstr(data)?;
    rustix::mount::mount(src, target, fstype, flags, Some(d.as_c_str()))?;
    Ok(())
}

/// Mounts `target` again with `flags` (`MS_REMOUNT`), for example read-only or read-write.
pub fn remount(target: &str, flags: MountFlags, data: &str) -> io::Result<()> {
    rustix::mount::mount_remount(target, flags, data)?;
    Ok(())
}

/// Unmounts lazily (`MNT_DETACH`): the mount disappears at once, and the kernel lets go of the file
/// system when its last user is gone. A file still open somewhere cannot make the call fail.
pub fn umount(target: &str) -> io::Result<()> {
    rustix::mount::unmount(target, UnmountFlags::DETACH)?;
    Ok(())
}

pub fn sync() {
    rustix::fs::sync();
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
        Power::Off => RebootCommand::PowerOff,
        Power::Reboot => RebootCommand::Restart,
        Power::Kexec => RebootCommand::Kexec,
    };
    rustix::system::reboot(cmd)?;
    Ok(())
}

/// `echo value > /proc/sys/<key with dots as slashes>`.
pub fn sysctl(key: &str, value: &str) -> io::Result<()> {
    sysctl_at(std::path::Path::new("/proc/sys"), key, value)
}

/// [`sysctl`] under `root` (the tests use a temporary directory). The value goes in as one line,
/// newline included: most keys accept it either way, but some (kernel.printk_devkmsg) count the
/// newline and refuse a value without it.
fn sysctl_at(root: &std::path::Path, key: &str, value: &str) -> io::Result<()> {
    std::fs::write(root.join(key.replace('.', "/")), format!("{value}\n"))
}

pub fn write_file(path: &str, value: &str) -> io::Result<()> {
    std::fs::write(path, value)
}

pub fn set_hostname(name: &str) -> io::Result<()> {
    rustix::system::sethostname(name.as_bytes())?;
    Ok(())
}

pub fn chown(path: &str, uid: u32, gid: u32) -> io::Result<()> {
    // `from_raw_unchecked` passes any id through as the kernel reads it, like chown(2) does.
    let (u, g) = (Uid::from_raw_unchecked(uid), Gid::from_raw_unchecked(gid));
    rustix::fs::chown(path, Some(u), Some(g))?;
    Ok(())
}

pub fn set_time(unix_ns: i128) -> io::Result<()> {
    // to the nanosecond (ARCH27 K8-7: whole seconds left every node up to a second behind)
    let secs = i64::try_from(unix_ns.div_euclid(1_000_000_000))
        .map_err(|_| io::Error::other("a time past the clock's range"))?;
    let nanos = i64::try_from(unix_ns.rem_euclid(1_000_000_000)).unwrap_or(0);
    let ts = Timespec {
        tv_sec: secs,
        tv_nsec: nanos as _,
    };
    rustix::time::clock_settime(ClockId::Realtime, ts)?;
    Ok(())
}

/// Microseconds since the kernel started (`CLOCK_BOOTTIME`, the clock of the kernel's own lines).
pub fn boottime_us() -> u64 {
    let Ok(ts) = rustix::time::clock_gettime_dynamic(DynamicClockId::Known(ClockId::Boottime))
    else {
        return 0;
    };
    (ts.tv_sec.max(0) as u64)
        .saturating_mul(1_000_000)
        .saturating_add((ts.tv_nsec.max(0) as u64) / 1000)
}

/// Reaps every exited child without blocking; returns the (pid, status) pairs.
pub fn reap() -> Vec<(i32, WaitStatus)> {
    let mut out = Vec::new();
    // Ok(None) means no child has exited yet; an error (ECHILD: no children) ends it too.
    while let Ok(Some((pid, status))) = rustix::process::waitpid(None, WaitOptions::NOHANG) {
        out.push((pid.as_raw_nonzero().get(), status));
    }
    out
}

/// Sends `sig` to process `pid`. Pid 0 or below would mean a process group, which no caller
/// wants, so it is refused with EINVAL.
pub fn kill(pid: i32, sig: Signal) -> io::Result<()> {
    let pid = Pid::from_raw(pid).filter(|p| p.as_raw_nonzero().get() > 0);
    let Some(pid) = pid else {
        return Err(Errno::INVAL.into());
    };
    rustix::process::kill_process(pid, sig)?;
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

/// Turns XON/XOFF flow control off on a terminal (`IXON`), so a Ctrl-S on the console cannot stop
/// init's writes. Anything that is not a terminal answers ENOTTY.
pub fn console_no_flow_control(f: &std::fs::File) -> io::Result<()> {
    let mut t = rustix::termios::tcgetattr(f)?;
    t.input_modes.remove(InputModes::IXON);
    rustix::termios::tcsetattr(f, OptionalActions::Now, &t)?;
    Ok(())
}

/// Waits at most `limit` for `f` to take a write; none waits without a limit.
pub fn wait_writable(f: &std::fs::File, limit: Option<azlin_proto::units::Millis>) -> bool {
    let limit = limit.map(|ms| Timespec {
        tv_sec: i64::try_from(ms.get() / 1000).unwrap_or(i64::MAX),
        tv_nsec: i64::try_from(ms.get() % 1000).unwrap_or(0) * 1_000_000,
    });
    let mut fds = [PollFd::new(f, PollFlags::OUT)];
    let r = rustix::event::poll(&mut fds, limit.as_ref());
    matches!(r, Ok(n) if n > 0) && fds.iter().any(|p| p.revents().contains(PollFlags::OUT))
}

/// Sleeps forever. PID 1 must never exit, or the kernel panics, so this is the last resort when
/// nothing else can run.
pub fn sleep_forever() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sysctl_is_written_as_echo_writes_it_with_its_newline() {
        // kernel.printk_devkmsg takes only a whole line ("on\n"): the kernel compares the written
        // length with the word plus its newline and answers EINVAL to a bare "on"
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("kernel")).unwrap();
        sysctl_at(dir.path(), "kernel.printk_devkmsg", "on").unwrap();
        let written = std::fs::read_to_string(dir.path().join("kernel/printk_devkmsg")).unwrap();
        assert_eq!(written, "on\n");
    }
}
