//! When a process started, and its end, by the means of each system.

use std::io;

#[cfg(target_os = "linux")]
use std::{fs, path::Path};

use crate::process::{Ended, Process, Runs, What};

/// When the process with this number started: the clock ticks since the boot, and the id of the boot.
#[cfg(target_os = "linux")]
pub fn moment(number: u32) -> io::Result<String> {
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH);
    let stat = match fs::read(format!("/proc/{number}/stat")) {
        Ok(stat) => String::from_utf8_lossy(&stat).into_owned(),
        // without /proc no number is there, and that says nothing of the process
        Err(e) if gone(&e) && Path::new("/proc/self/stat").exists() => return Err(io::ErrorKind::NotFound.into()),
        Err(e) if gone(&e) => return Err(io::ErrorKind::Unsupported.into()),
        Err(e) => return Err(e),
    };
    // a missing id of the boot is no missing process
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").map_err(|e| if gone(&e) { io::ErrorKind::Unsupported.into() } else { e })?;
    // the name in brackets may hold spaces and brackets: the numbers follow the last one, the start time is the 20th of them
    let ticks = stat.rsplit_once(')').and_then(|(_, numbers)| numbers.split_whitespace().nth(19)).ok_or(io::ErrorKind::InvalidData)?;
    Ok(format!("{ticks}-{}", boot.trim()))
}

/// What the kernel has of a process. The 1 asks also for one that has ended and that its parent has not waited for: without it a program that ends at once
/// would have no moment.
#[cfg(target_os = "macos")]
fn about(number: u32) -> io::Result<libc::proc_bsdinfo> {
    let pid = libc::c_int::try_from(number).map_err(|_| io::ErrorKind::NotFound)?;
    // SAFETY: the struct holds numbers and byte arrays only, all zero is a value of it.
    let mut about: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the call writes at most `size` bytes into `about`, which lives until it returns.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 1, (&raw mut about).cast(), size) };
    if written != size {
        let error = io::Error::last_os_error();
        return Err(if error.raw_os_error() == Some(libc::ESRCH) { io::ErrorKind::NotFound.into() } else { error });
    }
    Ok(about)
}

/// When the process with this number started: seconds and microseconds of the clock, and the id of the boot.
#[cfg(target_os = "macos")]
pub fn moment(number: u32) -> io::Result<String> {
    let about = about(number)?;
    let mut boot = [0u8; 64];
    let mut length = boot.len();
    // SAFETY: the name ends with a zero, the call writes at most `length` bytes into `boot`.
    if unsafe { libc::sysctlbyname(c"kern.bootsessionuuid".as_ptr(), boot.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) } != 0 {
        // whatever it says, it is not about the process
        return Err(io::ErrorKind::Unsupported.into());
    }
    let boot = String::from_utf8_lossy(&boot[..length.min(boot.len())]).trim_end_matches('\0').to_string();
    Ok(format!("{}.{:06}-{boot}", about.pbi_start_tvsec, about.pbi_start_tvusec))
}

#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{GetProcessTimes, OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE},
};

/// A handle of the process that has this number now. Nobody else gets the number while the handle is open.
#[cfg(windows)]
fn opened(number: u32, rights: u32) -> io::Result<OwnedHandle> {
    if number == 0 {
        return Err(io::ErrorKind::NotFound.into());
    }
    // SAFETY: the call takes numbers only.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | rights, 0, number) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return Err(if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) { io::ErrorKind::NotFound.into() } else { error });
    }
    // SAFETY: the handle was just opened, and nobody else closes it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// When a process started: the clock of the system in steps of 100 ns. That time goes on over a restart, so it names the boot as well.
#[cfg(windows)]
fn moment_of(handle: &OwnedHandle) -> io::Result<String> {
    // a process that has ended keeps its number while somebody holds a handle of it
    // SAFETY: the handle is open.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
        WAIT_TIMEOUT => {}
        WAIT_OBJECT_0 => return Err(io::ErrorKind::NotFound.into()),
        _ => return Err(io::Error::last_os_error()),
    }
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut start, mut end, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is open, and the four times live until the call returns.
    if unsafe { GetProcessTimes(handle.as_raw_handle(), &raw mut start, &raw mut end, &raw mut kernel, &raw mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(format!("{}", (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime)))
}

/// The name of the program that runs in the process with this number.
#[cfg(target_os = "linux")]
pub fn name(number: u32) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&fs::read(format!("/proc/{number}/comm"))?).trim_end().to_string())
}

#[cfg(target_os = "macos")]
pub fn name(number: u32) -> io::Result<String> {
    let name: Vec<u8> = about(number)?.pbi_name.iter().map(|letter| letter.to_ne_bytes()[0]).take_while(|letter| *letter != 0).collect();
    Ok(String::from_utf8_lossy(&name).into_owned())
}

#[cfg(windows)]
pub fn name(number: u32) -> io::Result<String> {
    use windows_sys::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
    let process = opened(number, 0)?;
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    // SAFETY: the handle is open, and the call writes at most `length` letters into `path`, which lives until it returns.
    if unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), PROCESS_NAME_WIN32, path.as_mut_ptr(), &raw mut length) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let path = String::from_utf16_lossy(path.get(..length as usize).unwrap_or_default());
    Ok(path.rsplit('\\').next().unwrap_or_default().to_string())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn name(_number: u32) -> io::Result<String> {
    Err(io::ErrorKind::Unsupported.into())
}

/// When the process with this number started.
#[cfg(windows)]
pub fn moment(number: u32) -> io::Result<String> {
    moment_of(&opened(number, 0)?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn moment(_number: u32) -> io::Result<String> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The error of the system for an answer that is not 0.
#[cfg(unix)]
fn told(answer: libc::c_long) -> Ended {
    if answer == 0 {
        return Ended::Told;
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) { Ended::Gone } else { Ended::Failed(error.kind()) }
}

#[cfg(unix)]
fn signalled(number: i32) -> Ended {
    // SAFETY: a signal to a process with a number above 1, or to a group with one.
    told(libc::c_long::from(unsafe { libc::kill(number, libc::SIGKILL) }))
}

/// The processes of a group.
#[cfg(target_os = "linux")]
fn members(group: i32) -> io::Result<Vec<u32>> {
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let Some(number) = entry?.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else { continue };
        // one that ends while we look is in no group any more
        let Ok(stat) = fs::read(format!("/proc/{number}/stat")) else { continue };
        let stat = String::from_utf8_lossy(&stat);
        // after the name: the state, the parent, the group
        if stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(2)?.parse::<i32>().ok()) == Some(group) {
            found.push(number);
        }
    }
    Ok(found)
}

/// The user who started a process.
#[cfg(target_os = "linux")]
fn user_of(number: u32) -> io::Result<u32> {
    // it can end between the opening and the reading
    let ended = |e: io::Error| if e.raw_os_error() == Some(libc::ESRCH) { io::ErrorKind::NotFound.into() } else { e };
    let status = fs::read_to_string(format!("/proc/{number}/status")).map_err(ended)?;
    let real = status.lines().find_map(|line| line.strip_prefix("Uid:")?.split_whitespace().next()?.parse().ok());
    real.ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// The processes of a group.
#[cfg(target_os = "macos")]
fn members(group: i32) -> io::Result<Vec<u32>> {
    let mut found = vec![0 as libc::pid_t; 4096];
    let room = libc::c_int::try_from(std::mem::size_of_val(found.as_slice())).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: the call writes at most `room` bytes into `found`, which lives until it returns; the number of the last error belongs to this thread.
    let count = unsafe {
        *libc::__error() = 0;
        libc::proc_listpgrppids(group, found.as_mut_ptr().cast(), room)
    };
    let error = io::Error::last_os_error();
    let count = usize::try_from(count).unwrap_or(0);
    // it says 0 for a failure too
    if count == 0 && error.raw_os_error() != Some(0) {
        return Err(error);
    }
    Ok(found.into_iter().take(count).filter_map(|number| u32::try_from(number).ok()).filter(|number| *number > 0).collect())
}

/// The user who started a process.
#[cfg(target_os = "macos")]
fn user_of(number: u32) -> io::Result<u32> {
    about(number).map(|about| about.pbi_ruid)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn members(_group: i32) -> io::Result<Vec<u32>> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn user_of(_number: u32) -> io::Result<u32> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Ends the group of a process that has ended. Nobody else gets its number while anybody is in that group. After that somebody can, so the processes in
/// it are looked at first; what this look cannot tell stands at [`What::ItsGroup`].
#[cfg(unix)]
fn end_what_it_left(process: &Process, number: i32) -> Ended {
    match Process::of(process.number()) {
        Ok(_) => return Ended::Gone,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Ended::Failed(error.kind()),
    }
    match Process::of(std::process::id()) {
        Ok(us) if us.same_start(process) => {}
        Ok(_) => return Ended::Gone,
        Err(error) => return Ended::Failed(error.kind()),
    }
    // a file with these words can be damaged: without a moment nobody can say who came first
    let Some(began) = process.began() else { return Ended::Failed(io::ErrorKind::InvalidData) };
    let members = match members(number) {
        Ok(members) if members.is_empty() => return Ended::Gone,
        Ok(members) => members,
        Err(error) => return Ended::Failed(error.kind()),
    };
    // SAFETY: a plain number.
    let us = unsafe { libc::getuid() };
    for member in members {
        match Process::of(member).and_then(|member| Ok((member.began().is_some_and(|moment| moment >= began), user_of(member.number())? == us))) {
            Ok((true, true)) => {}
            Ok((false, _) | (_, false)) => return Ended::NotItsGroup,
            // it has ended since
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Ended::Failed(error.kind()),
        }
    }
    signalled(-number)
}

#[cfg(unix)]
fn end_its_group(number: i32) -> Ended {
    // SAFETY: the call only reads.
    match (group_of(number), unsafe { libc::getpgrp() }) {
        (Ok(group), own) if group == number && own != number => signalled(-number),
        (Ok(_), _) => Ended::NoGroup,
        (Err(error), _) if error.kind() == io::ErrorKind::NotFound => Ended::Gone,
        (Err(error), _) => Ended::Failed(error.kind()),
    }
}

/// The group of a process.
#[cfg(all(unix, not(target_os = "macos")))]
fn group_of(number: i32) -> io::Result<i32> {
    // SAFETY: the call only reads.
    match unsafe { libc::getpgid(number) } {
        group @ 0.. => Ok(group),
        _ => Err(match io::Error::last_os_error() {
            error if error.raw_os_error() == Some(libc::ESRCH) => io::ErrorKind::NotFound.into(),
            error => error,
        }),
    }
}

/// The group of a process, also of one that has ended and that nobody has waited for: `getpgid` of macOS does not find that one.
#[cfg(target_os = "macos")]
fn group_of(number: i32) -> io::Result<i32> {
    let about = about(u32::try_from(number).map_err(|_| io::ErrorKind::NotFound)?)?;
    i32::try_from(about.pbi_pgid).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// The handle is taken first and the process looked at after it: a handle never leads to a later process with the same number.
#[cfg(target_os = "linux")]
fn end_it(process: &Process, number: i32) -> Ended {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: the call takes two numbers.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, number, 0u32) };
    let Some(raw) = i32::try_from(raw).ok().filter(|raw| *raw >= 0) else {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ESRCH) { Ended::Gone } else { Ended::Failed(error.kind()) };
    };
    // SAFETY: the handle is new, and nobody else has it.
    let handle = unsafe { OwnedFd::from_raw_fd(raw) };
    match process.runs() {
        // SAFETY: the handle is open until the call returns; no information goes with the signal.
        Runs::Yes => told(unsafe { libc::syscall(libc::SYS_pidfd_send_signal, handle.as_raw_fd(), libc::SIGKILL, std::ptr::null::<libc::siginfo_t>(), 0u32) }),
        Runs::No => Ended::Gone,
        Runs::NotKnown(error) => Ended::Failed(error),
    }
}

/// macOS has no handle for a process. Between the look and the signal the number could pass to another one: only when the process ends in that moment,
/// its parent waits for it, and the numbers have gone round once.
#[cfg(all(unix, not(target_os = "linux")))]
fn end_it(_process: &Process, number: i32) -> Ended {
    signalled(number)
}

#[cfg(unix)]
pub fn ended(process: &Process, what: What) -> Ended {
    let Ok(number) = i32::try_from(process.number()) else { return Ended::Gone };
    match (process.runs(), what) {
        (Runs::NotKnown(error), _) => Ended::Failed(error),
        (Runs::Yes, What::TheProcess) => end_it(process, number),
        (Runs::Yes, What::ItsGroup) => end_its_group(number),
        (Runs::No, What::TheProcess) => Ended::Gone,
        (Runs::No, What::ItsGroup) => end_what_it_left(process, number),
    }
}

/// Windows has no groups. A process and all that it started end with a job object, and a number does not lead to one: whoever started it has it
/// (`Child::end`). The process that the handle leads to is looked at once more, and keeps its number until the handle closes.
#[cfg(windows)]
pub fn ended(process: &Process, what: What) -> Ended {
    match what {
        What::ItsGroup => match process.runs() {
            Runs::Yes => return Ended::NoGroup,
            Runs::No => return Ended::Gone,
            Runs::NotKnown(error) => return Ended::Failed(error),
        },
        What::TheProcess => {}
    }
    let handle = match opened(process.number(), PROCESS_TERMINATE) {
        Ok(handle) => handle,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ended::Gone,
        Err(error) => return Ended::Failed(error.kind()),
    };
    match process.against(moment_of(&handle)) {
        Runs::Yes => {}
        Runs::No => return Ended::Gone,
        Runs::NotKnown(error) => return Ended::Failed(error),
    }
    // SAFETY: the handle is open and may end the process.
    if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } != 0 {
        return Ended::Told;
    }
    // read before the next call to the system
    let error = io::Error::last_os_error();
    // one that ended since the look cannot be ended again
    if process.against(moment_of(&handle)) == Runs::No { Ended::Gone } else { Ended::Failed(error.kind()) }
}

#[cfg(not(any(unix, windows)))]
pub fn ended(process: &Process, _what: What) -> Ended {
    match process.runs() {
        Runs::No => Ended::Gone,
        Runs::NotKnown(error) => Ended::Failed(error),
        Runs::Yes => Ended::Failed(io::ErrorKind::Unsupported),
    }
}
