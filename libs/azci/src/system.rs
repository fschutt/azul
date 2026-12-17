//! What the system knows, read with a call of the system and not with a program: the size and free space of a disk, the name of
//! the machine, its memory, the end of a process group, a command that is stopped after a time. No `df`, `hostname`, `kill`,
//! `timeout` or `sysctl` is asked.

use std::path::Path;

/// The size and the free space (what a user can still take) of the disk that holds `folder`, in kilobytes.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub fn disk_kb(folder: &Path) -> Option<(u64, u64)> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut st = MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path ends with a zero byte, the call writes one statvfs into the buffer.
    if unsafe { libc::statvfs(path.as_ptr(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call wrote the struct.
    let st = unsafe { st.assume_init() };
    let unit = (st.f_frsize as u64).max(1);
    Some(((st.f_blocks as u64).saturating_mul(unit) / 1024, (st.f_bavail as u64).saturating_mul(unit) / 1024))
}

/// The size and the free space (what a user can still take) of the disk that holds `folder`, in kilobytes.
#[cfg(windows)]
pub fn disk_kb(folder: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total, mut free_all) = (0u64, 0u64, 0u64);
    // SAFETY: the path ends with a zero, the call writes three numbers.
    let done = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut free_all) };
    (done != 0).then(|| (total / 1024, free / 1024))
}

#[cfg(not(any(unix, windows)))]
pub fn disk_kb(_folder: &Path) -> Option<(u64, u64)> {
    None
}

/// The name of this machine.
#[cfg(unix)]
pub fn host_name() -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: the call writes at most the length of the buffer, and ends the name with a zero when it fits.
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return None;
    }
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    let name = String::from_utf8_lossy(&buffer[..end]).trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// The name of this machine.
#[cfg(not(unix))]
pub fn host_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok().map(|name| name.trim().to_string()).filter(|name| !name.is_empty())
}

/// The memory of this machine in bytes, on macOS (`hw.memsize`); Linux reads `/proc/meminfo`.
#[cfg(target_os = "macos")]
pub fn memory_bytes() -> Option<u64> {
    let mut bytes = 0u64;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: the name ends with a zero, the call writes at most `size` bytes into `bytes`.
    let done = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&mut bytes as *mut u64).cast(), &mut size, std::ptr::null_mut(), 0) };
    (done == 0 && size == std::mem::size_of::<u64>()).then_some(bytes)
}

/// The memory of this machine in bytes, on macOS (`hw.memsize`); Linux reads `/proc/meminfo`.
#[cfg(not(target_os = "macos"))]
pub fn memory_bytes() -> Option<u64> {
    None
}

/// Ends the process group of `pid`, with `SIGKILL`: the process and the processes it started. Whether a group was signalled:
/// a pid of 0 or 1 (`kill(-1)` signals every process of the user, `kill(0)` the group of azci itself), the group of azci, a
/// process that sits in the group of another process and a process of another user are left alone, because a pid out of a pid file may
/// be stale or reused.
#[cfg(unix)]
pub fn kill_group(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid <= 1 {
        return false;
    }
    // SAFETY: getpgid and getpgrp only read; kill with signal 0 only asks whether the process may be signalled.
    let leads_its_group = unsafe { libc::getpgid(pid) } == pid;
    let ours = unsafe { libc::getpgrp() } != pid;
    let may_signal = unsafe { libc::kill(pid, 0) } == 0;
    if !(leads_its_group && ours && may_signal) {
        return false;
    }
    // SAFETY: a signal to a process group that was just seen to be led by `pid`.
    unsafe { libc::kill(-pid, libc::SIGKILL) == 0 }
}

/// Ends the process tree of `pid` with the `taskkill` that Windows brings. Whether it did.
#[cfg(windows)]
pub fn kill_group(pid: u32) -> bool {
    use std::process::{Command, Stdio};
    pid > 4 && Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}

#[cfg(not(any(unix, windows)))]
pub fn kill_group(_pid: u32) -> bool {
    false
}

/// The exit code of a command that its limit ended, as `timeout` says it.
pub const LIMIT_EXIT: i32 = 124;

/// How a command came to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The command gave this exit code.
    Code(i32),
    /// The limit ended the command (`SIGTERM`, and `SIGKILL` after the grace).
    Limit,
    /// A signal ended the command on its own.
    Signal(i32),
    /// The code and the signal are unknown.
    Unknown,
}

/// The number of the signal that ended a process, where the system tells it.
#[cfg(unix)]
pub fn signal_of(status: &std::process::ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(status)
}

/// The number of the signal that ended a process, where the system tells it.
#[cfg(not(unix))]
pub fn signal_of(_status: &std::process::ExitStatus) -> Option<i32> {
    None
}

/// The names of the signals that end a command, by number.
static SIGNAL_NAMES: [(i32, &str); 12] = [
    (1, "SIGHUP"),
    (2, "SIGINT"),
    (3, "SIGQUIT"),
    (4, "SIGILL"),
    (6, "SIGABRT"),
    (7, "SIGBUS"),
    (8, "SIGFPE"),
    (9, "SIGKILL"),
    (11, "SIGSEGV"),
    (13, "SIGPIPE"),
    (14, "SIGALRM"),
    (15, "SIGTERM"),
];

/// A signal as its number and its name: `9 SIGKILL`; the number alone for a number that the table lacks.
pub fn signal_text(number: i32) -> String {
    match SIGNAL_NAMES.iter().find(|(n, _)| *n == number) {
        Some((_, name)) => format!("{number} {name}"),
        None => number.to_string(),
    }
}

/// Runs `command` in a process group of its own, and ends the group when it takes longer than `limit`: `SIGTERM`, and `SIGKILL`
/// after `grace`. The exit code; `LIMIT_EXIT` when the limit ended it, and `None` when a signal ended it on its own.
pub fn run_limited(command: &mut std::process::Command, limit: std::time::Duration, grace: std::time::Duration) -> std::io::Result<Option<i32>> {
    Ok(match run_limited_how(command, limit, grace)? {
        Ended::Code(code) => Some(code),
        Ended::Limit => Some(LIMIT_EXIT),
        Ended::Signal(_) | Ended::Unknown => None,
    })
}

/// `run_limited`, telling how the command ended: its exit code, the limit, or the signal.
#[cfg(unix)]
pub fn run_limited_how(command: &mut std::process::Command, limit: std::time::Duration, grace: std::time::Duration) -> std::io::Result<Ended> {
    use std::{os::unix::process::CommandExt, time::Instant};
    let mut child = command.process_group(0).spawn()?;
    let group = i32::try_from(child.id()).ok();
    let began = Instant::now();
    let mut asked = None;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(match (asked, status.code(), signal_of(&status)) {
                (Some(_), _, _) => Ended::Limit,
                (None, Some(code), _) => Ended::Code(code),
                (None, None, Some(signal)) => Ended::Signal(signal),
                (None, None, None) => Ended::Unknown,
            });
        }
        match asked {
            None if began.elapsed() >= limit => {
                if let Some(group) = group {
                    // SAFETY: a signal to the process group of the child.
                    let _ = unsafe { libc::kill(-group, libc::SIGTERM) };
                }
                asked = Some(Instant::now());
            }
            Some(at) if at.elapsed() >= grace => {
                kill_group(child.id());
                let _ = child.wait();
                return Ok(Ended::Limit);
            }
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// `run_limited`, telling how the command ended: its exit code, the limit, or the signal. The tree of the command ends with
/// `taskkill /T /F` at the limit: Windows has no `SIGTERM` for a tree, so `grace` is unused.
#[cfg(not(unix))]
pub fn run_limited_how(command: &mut std::process::Command, limit: std::time::Duration, _grace: std::time::Duration) -> std::io::Result<Ended> {
    let mut child = command.spawn()?;
    let began = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(match (status.code(), signal_of(&status)) {
                (Some(code), _) => Ended::Code(code),
                (None, Some(signal)) => Ended::Signal(signal),
                (None, None) => Ended::Unknown,
            });
        }
        if began.elapsed() >= limit {
            kill_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Ended::Limit);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(test)]
#[path = "system_test.rs"]
mod tests;
