//! The processes the local environment starts, by pid: whether one still runs, a signal to it or
//! to its whole process group, and this machine's memory. System calls, no `kill`, `ps` or
//! `sysctl` program: AzCtl started from Finder has a PATH of /usr/bin:/bin only, and a spawn per
//! look costs a fork while the GUI polls.

/// The signals the environment sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sig {
    /// Asks the process to end.
    Term,
    /// Ends it at once.
    Kill,
    /// Freezes it (a node that hangs, in a chaos test).
    Stop,
    /// Lets a frozen one go on.
    Cont,
}

impl Sig {
    /// The signal `name` names (`STOP`, `cont`, `SIGKILL`).
    pub fn parse(name: &str) -> Option<Sig> {
        let n = name.trim().to_ascii_uppercase();
        match n.strip_prefix("SIG").unwrap_or(&n) {
            "TERM" => Some(Sig::Term),
            "KILL" => Some(Sig::Kill),
            "STOP" => Some(Sig::Stop),
            "CONT" => Some(Sig::Cont),
            _ => None,
        }
    }
}

#[cfg(unix)]
fn pid_of(pid: u32) -> Option<rustix::process::Pid> {
    i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
}

#[cfg(unix)]
fn signal_of(s: Sig) -> rustix::process::Signal {
    use rustix::process::Signal;
    match s {
        Sig::Term => Signal::TERM,
        Sig::Kill => Signal::KILL,
        Sig::Stop => Signal::STOP,
        Sig::Cont => Signal::CONT,
    }
}

/// Whether `pid` runs (a frozen process runs too). A child of this process that ended and was
/// not reaped is a zombie, which `kill(pid, 0)` still answers for: it is reaped here and counts
/// as ended.
#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    use rustix::process::{test_kill_process, waitpid, WaitOptions};
    let Some(p) = pid_of(pid) else {
        return false;
    };
    match waitpid(Some(p), WaitOptions::NOHANG) {
        Ok(Some(_)) => return false,
        Ok(None) => return true,
        // not a child of this process: the kernel says whether it is there
        Err(_) => {}
    }
    match test_kill_process(p) {
        Ok(()) => true,
        // there, and another user's
        Err(e) => e == rustix::io::Errno::PERM,
    }
}

/// Sends `sig` to `pid`; whether it was sent.
#[cfg(unix)]
pub fn signal(pid: u32, sig: Sig) -> bool {
    pid_of(pid).is_some_and(|p| rustix::process::kill_process(p, signal_of(sig)).is_ok())
}

/// Sends `sig` to every process of the group `pgid` (a process started as its group's leader,
/// with what it started); whether it was sent.
#[cfg(unix)]
pub fn signal_group(pgid: u32, sig: Sig) -> bool {
    pid_of(pgid).is_some_and(|p| rustix::process::kill_process_group(p, signal_of(sig)).is_ok())
}

/// Whether `pid` runs: its handle opens and it has no exit code yet.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // what GetExitCodeProcess answers while the process runs (STILL_ACTIVE)
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: the handle opened here is checked and closed here; the exit code goes into a
    // local of the size the call writes
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let read = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        read && code == STILL_ACTIVE
    }
}

/// Ends `pid` (Windows has no other signal: a stop or a continue is not sent).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn signal(pid: u32, sig: Sig) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    if !matches!(sig, Sig::Term | Sig::Kill) {
        return false;
    }
    // SAFETY: the handle opened here is checked and closed here
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return false;
        }
        let ended = TerminateProcess(h, 1) != 0;
        CloseHandle(h);
        ended
    }
}

/// Windows keeps no process groups the way Unix does: the process itself.
#[cfg(windows)]
pub fn signal_group(pgid: u32, sig: Sig) -> bool {
    signal(pgid, sig)
}

#[cfg(not(any(unix, windows)))]
pub fn alive(_pid: u32) -> bool {
    false
}

#[cfg(not(any(unix, windows)))]
pub fn signal(_pid: u32, _sig: Sig) -> bool {
    false
}

#[cfg(not(any(unix, windows)))]
pub fn signal_group(_pgid: u32, _sig: Sig) -> bool {
    false
}

/// When this machine last started, unix seconds; none where it cannot be read. A pid file
/// written before it names a process of an earlier run, and the same number may name another
/// process now.
pub fn boot_time() -> Option<i64> {
    #[cfg(target_os = "macos")]
    {
        macos_boot_time()
    }
    #[cfg(target_os = "linux")]
    {
        btime_of(&std::fs::read_to_string("/proc/stat").ok()?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// The `btime` line of /proc/stat: the boot, unix seconds.
#[cfg(any(target_os = "linux", test))]
pub fn btime_of(stat: &str) -> Option<i64> {
    stat.lines()
        .find_map(|l| l.strip_prefix("btime "))
        .and_then(|v| v.trim().parse().ok())
}

/// `kern.boottime`, whole seconds.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn macos_boot_time() -> Option<i64> {
    let mut tv = libc::timeval {
        tv_sec: 0,
        tv_usec: 0,
    };
    let mut len: libc::size_t = std::mem::size_of::<libc::timeval>();
    // SAFETY: the name ends in NUL, the out pointer points at a timeval whose size `len` says,
    // and no value is set (null, 0)
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.boottime".as_ptr(),
            std::ptr::addr_of_mut!(tv).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0 && len == std::mem::size_of::<libc::timeval>() && tv.tv_sec > 0)
        .then_some(i64::from(tv.tv_sec))
}

/// This machine's memory, MB; none where it cannot be read.
pub fn host_memory_mb() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        macos_memsize().map(|b| b / (1024 * 1024))
    }
    #[cfg(target_os = "linux")]
    {
        super::devsim::meminfo_mb(&std::fs::read_to_string("/proc/meminfo").ok()?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// `hw.memsize`, in bytes.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn macos_memsize() -> Option<u64> {
    let mut size: u64 = 0;
    let mut len: libc::size_t = std::mem::size_of::<u64>();
    // SAFETY: the name ends in NUL, the out pointer points at a u64 whose size `len` says, and
    // no value is set (null, 0)
    let rc = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            std::ptr::addr_of_mut!(size).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0 && len == std::mem::size_of::<u64>()).then_some(size)
}

#[cfg(test)]
#[path = "procs_tests.rs"]
mod tests;
