//! What the system knows, read with a call of the system and not with a program: the size and free space of a disk, the name of
//! the machine, its memory, the end of a process group, a command that is stopped after a time. No `df`, `hostname`, `kill`,
//! `timeout` or `sysctl` is asked.

use std::path::Path;

/// How many times `when_free` starts again, and how long it waits between two starts.
const MOST_BUSY_TRIES: u32 = 40;
const BUSY_WAIT_MS: u64 = 25;

/// Starts a program with `start`, and again while the system answers "Text file busy". A program that was written a moment ago
/// stays busy until the thread of another test or task that forked in that moment has started its own program, which takes a few
/// milliseconds.
pub fn when_free<T>(mut start: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut tries = 0;
    loop {
        match start() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < MOST_BUSY_TRIES => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(BUSY_WAIT_MS));
            }
            other => return other,
        }
    }
}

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

/// The inodes of the disk that holds `folder`: all of them and the free ones. `None` for a file system that reports zero inodes.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub fn inodes(folder: &Path) -> Option<(u64, u64)> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut st = MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path ends with a zero byte, the call writes one statvfs into the buffer.
    if unsafe { libc::statvfs(path.as_ptr(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call wrote the struct.
    let st = unsafe { st.assume_init() };
    (st.f_files as u64 > 0).then(|| (st.f_files as u64, st.f_ffree as u64))
}

/// The inodes of the disk that holds `folder`.
#[cfg(not(unix))]
pub fn inodes(_folder: &Path) -> Option<(u64, u64)> {
    None
}

/// The load of the last minute, as the system counts it.
#[cfg(all(unix, not(target_os = "android")))]
pub fn load_average() -> Option<f64> {
    let mut loads = [0f64; 3];
    // SAFETY: the call writes at most three numbers into the array.
    let got = unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) };
    (got >= 1).then_some(loads[0])
}

/// The load of the last minute, as the system counts it. Android tells it to no app.
#[cfg(any(not(unix), target_os = "android"))]
pub fn load_average() -> Option<f64> {
    None
}

/// How many ticks of the clock a second of processor time has (`getconf CLK_TCK`).
#[cfg(unix)]
pub fn clock_ticks() -> Option<u64> {
    // SAFETY: the call reads a constant of the system.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    u64::try_from(ticks).ok().filter(|n| *n > 0)
}

/// How many ticks of the clock a second of processor time has.
#[cfg(not(unix))]
pub fn clock_ticks() -> Option<u64> {
    None
}

/// The name and the release of the kernel: `Linux 6.8.0-1` or `Darwin 24.5.0` (`uname -sr`).
#[cfg(unix)]
pub fn kernel() -> Option<String> {
    let mut name = std::mem::MaybeUninit::<libc::utsname>::zeroed();
    // SAFETY: the call writes one utsname into the buffer.
    if unsafe { libc::uname(name.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call wrote the struct.
    let name = unsafe { name.assume_init() };
    let text = |field: &[libc::c_char]| -> String {
        let bytes: Vec<u8> = field.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Some(format!("{} {}", text(&name.sysname), text(&name.release)))
}

/// The name and the release of the kernel.
#[cfg(not(unix))]
pub fn kernel() -> Option<String> {
    None
}

/// A text value of `sysctl` by its name, on macOS: `machdep.cpu.brand_string`.
#[cfg(target_os = "macos")]
pub fn sysctl_text(name: &str) -> Option<String> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut size = 0usize;
    // SAFETY: the name ends with a zero; the first call asks for the size and writes only that.
    if unsafe { libc::sysctlbyname(name.as_ptr(), std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: the call writes at most `size` bytes into the buffer.
    if unsafe { libc::sysctlbyname(name.as_ptr(), buffer.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    buffer.truncate(size);
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    let text = String::from_utf8_lossy(&buffer[..end]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// A text value of `sysctl` by its name, on macOS.
#[cfg(not(target_os = "macos"))]
pub fn sysctl_text(_name: &str) -> Option<String> {
    None
}

/// A number value of `sysctl` by its name, on macOS: `hw.physicalcpu`.
#[cfg(target_os = "macos")]
pub fn sysctl_number(name: &str) -> Option<u64> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut value = 0u64;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: the name ends with a zero, the call writes at most `size` bytes into `value`.
    let done = unsafe { libc::sysctlbyname(name.as_ptr(), (&mut value as *mut u64).cast(), &mut size, std::ptr::null_mut(), 0) };
    match (done, size) {
        (0, 8) => Some(value),
        (0, 4) => Some(value & 0xFFFF_FFFF),
        _ => None,
    }
}

/// A number value of `sysctl` by its name, on macOS.
#[cfg(not(target_os = "macos"))]
pub fn sysctl_number(_name: &str) -> Option<u64> {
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

/// When the process `pid` started, as a word that is the same for every question about one process and differs for a later process with
/// the same number: the start time of `/proc`, elsewhere the one that `ps` prints. `None` when there is no such process.
pub fn started(pid: u32) -> Option<String> {
    if cfg!(target_os = "linux") {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // the name in brackets may hold spaces and brackets: the numbers follow the last one, the start time is the 20th of them
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        let ticks = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
        return Some(format!("{ticks}-{}", boot.trim()));
    }
    let out = std::process::Command::new("ps").args(["-o", "lstart=", "-p", &pid.to_string()]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).split_whitespace().collect::<Vec<_>>().join("-");
    (!text.is_empty()).then_some(text)
}

/// The program that `command` starts ends when the thread that starts it ends, so also when this process is killed. A guest that turns for ever
/// would go on with nobody left to stop it. Only Linux has this; elsewhere the program goes on. Start it from the thread that waits for it.
#[cfg(target_os = "linux")]
pub fn ends_with_us(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    let us = std::process::id();
    // SAFETY: between fork and exec only system calls are made.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // this process went before the call: nobody would send the signal
            if libc::getppid() as u32 != us {
                return Err(std::io::Error::other("the process that starts it has ended"));
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub fn ends_with_us(_command: &mut std::process::Command) {}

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

/// Ends the process group that azci made for its child `pid` (`process_group(0)` gives the group the number of its leader), with `SIGKILL`.
/// The call fits before and after the leader was reaped: a group keeps its number while one of its members lives, so the number
/// cannot belong to another group. Whether a group was signalled. A pid of 0 or 1 and the group of azci itself are left alone.
#[cfg(unix)]
pub fn kill_own_group(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: getpgrp only reads.
    if pid <= 1 || unsafe { libc::getpgrp() } == pid {
        return false;
    }
    // SAFETY: a signal to the process group that azci made for its child.
    unsafe { libc::kill(-pid, libc::SIGKILL) == 0 }
}

/// Ends the process tree of the child `pid` that azci started.
#[cfg(not(unix))]
pub fn kill_own_group(pid: u32) -> bool {
    kill_group(pid)
}

/// The build of this Windows, which tells one Windows Server from another (20348 is 2022, 26100 is 2025). `None` on every other system.
#[cfg(windows)]
pub fn windows_build() -> Option<u32> {
    let mut about = windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: the struct says its own size and lives until the call returns. This call tells the truth to a program without a manifest too.
    let status = unsafe { windows_sys::Wdk::System::SystemServices::RtlGetVersion(&raw mut about) };
    (status == 0).then_some(about.dwBuildNumber)
}

#[cfg(not(windows))]
pub fn windows_build() -> Option<u32> {
    None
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

/// A handle that says which file or folder `path` is, and reads nothing: it needs no right on the thing itself, and a link in the last place is not
/// followed. `also`: `O_DIRECTORY`, or 0. The library is not asked: in a program for musl it drops `O_PATH` from `custom_flags` without a word, because
/// `O_ACCMODE` holds that bit there.
#[cfg(target_os = "linux")]
pub fn place_of(path: &Path, also: libc::c_int) -> std::io::Result<std::fs::File> {
    use std::os::{fd::FromRawFd, unix::ffi::OsStrExt};
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: the name lives until the call returns.
    let raw = unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC | also) };
    // SAFETY: the kernel has just made this handle, and nobody else has it.
    if raw < 0 { Err(std::io::Error::last_os_error()) } else { Ok(unsafe { std::fs::File::from_raw_fd(raw) }) }
}

/// How many files this program may have open.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub fn open_files() -> Option<u64> {
    let mut now = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the call writes the struct, which lives until it returns.
    let done = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut now) };
    (done == 0).then_some(now.rlim_cur as u64)
}

/// Windows has no such number, and its library does not keep the folders open on the way down.
#[cfg(not(unix))]
pub fn open_files() -> Option<u64> {
    Some(0)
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

pub use azlin_service_parent::signal_text;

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
    watched(command, limit, grace, &mut |_| {}, &|| false)
}

/// [`run_limited_how`] for a command that somebody may stop: `started` gets the number of its process group, `stop` is asked while it runs and
/// ends it as the limit does, and what the command leaves running ends with it.
#[cfg(unix)]
pub fn run_watched(command: &mut std::process::Command, limit: std::time::Duration, grace: std::time::Duration, started: &mut dyn FnMut(u32), stop: &dyn Fn() -> bool) -> std::io::Result<Ended> {
    let mut group = None;
    let ended = watched(
        command,
        limit,
        grace,
        &mut |pid| {
            group = i32::try_from(pid).ok();
            started(pid);
        },
        stop,
    );
    if let Some(group) = group.filter(|group| *group > 1) {
        // SAFETY: a signal to the process group that was just started here; its number is free only when no process is left in it, and then
        // the call finds none.
        let _ = unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    ended
}

#[cfg(unix)]
fn watched(command: &mut std::process::Command, limit: std::time::Duration, grace: std::time::Duration, started: &mut dyn FnMut(u32), stop: &dyn Fn() -> bool) -> std::io::Result<Ended> {
    use std::{os::unix::process::CommandExt, time::Instant};
    let mut child = when_free(|| command.process_group(0).spawn())?;
    let group = i32::try_from(child.id()).ok();
    started(child.id());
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
            None if began.elapsed() >= limit || stop() => {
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
pub fn run_limited_how(command: &mut std::process::Command, limit: std::time::Duration, grace: std::time::Duration) -> std::io::Result<Ended> {
    run_watched(command, limit, grace, &mut |_| {}, &|| false)
}

/// [`run_limited_how`] for a command that somebody may stop: `started` gets the number of its process, and `stop` is asked while it runs.
#[cfg(not(unix))]
pub fn run_watched(command: &mut std::process::Command, limit: std::time::Duration, _grace: std::time::Duration, started: &mut dyn FnMut(u32), stop: &dyn Fn() -> bool) -> std::io::Result<Ended> {
    let mut child = command.spawn()?;
    started(child.id());
    let began = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(match (status.code(), signal_of(&status)) {
                (Some(code), _) => Ended::Code(code),
                (None, Some(signal)) => Ended::Signal(signal),
                (None, None) => Ended::Unknown,
            });
        }
        if began.elapsed() >= limit || stop() {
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
