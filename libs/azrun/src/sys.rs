//! The signals. This is the only file of the crate with unsafe code, and each block says why it is sound.
//!
//! A process that starts an engine puts it in a process group of its own, so that one signal ends the engine and everything the
//! engine started. The runner itself waits for TERM and INT on a thread of its own (the signals are blocked on every other
//! thread), so that no handler and no global flag is needed.

#![allow(unsafe_code)]

use std::process::Command;

/// Sends TERM (`kill = false`) or KILL (`kill = true`) to the process group `pid` leads. A pid below 2 is no group of ours (0 and 1
/// would reach every process of this one's group, or init), so it is ignored.
#[cfg(unix)]
pub fn signal_group(pid: u32, kill: bool) {
    let Ok(pid) = i32::try_from(pid) else { return };
    if pid < 2 {
        return;
    }
    let signal = if kill { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: kill(2) with a negative pid signals the process group with that number; a group that is gone is an error code we
    // ignore, and no memory is touched.
    let _ = unsafe { libc::kill(-pid, signal) };
}

#[cfg(not(unix))]
pub fn signal_group(_pid: u32, _kill: bool) {}

/// Whether a process with this pid exists (signal 0).
#[cfg(unix)]
#[must_use]
pub fn alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid < 2 {
        return false;
    }
    // SAFETY: kill(2) with signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(not(unix))]
#[must_use]
pub fn alive(_pid: u32) -> bool {
    false
}

/// Blocks TERM, INT and HUP for the calling thread and every thread it starts afterwards. Called first thing in `main`, before any
/// thread exists.
#[cfg(unix)]
pub fn block_shutdown_signals() {
    // SAFETY: the set is initialised by sigemptyset before it is used; pthread_sigmask only changes the mask of this thread.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGHUP);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

#[cfg(not(unix))]
pub fn block_shutdown_signals() {}

/// Waits until TERM, INT or HUP arrives, and returns its number. The signals must be blocked ([`block_shutdown_signals`]) on every
/// thread, or a thread that has them unblocked takes them.
#[cfg(unix)]
#[must_use]
pub fn wait_shutdown_signal() -> i32 {
    // SAFETY: the set is initialised by sigemptyset; sigwait writes one int into `got`.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGHUP);
        let mut got: libc::c_int = 0;
        libc::sigwait(&set, &mut got);
        got
    }
}

#[cfg(not(unix))]
#[must_use]
pub fn wait_shutdown_signal() -> i32 {
    std::thread::park();
    0
}

/// Whether the process group that `pid` leads, or led, has a process.
#[cfg(unix)]
#[must_use]
pub fn group_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid < 2 {
        return false;
    }
    // SAFETY: kill(2) with signal 0 only checks that the group exists.
    unsafe { libc::kill(-pid, 0) == 0 }
}

#[cfg(not(unix))]
#[must_use]
pub fn group_alive(_pid: u32) -> bool {
    false
}

/// Leaves a file open for the programs that are started: what a shell does with `exec 9> FILE`.
#[cfg(all(test, unix))]
pub fn keep_open(fd: i32) {
    // SAFETY: fcntl(2) with F_SETFD changes one flag of a descriptor that the caller has open.
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, 0);
    }
}

/// Marks every descriptor from 3 up as closed for the next program. Runs between fork and exec, so it calls the system and nothing else.
#[cfg(unix)]
fn close_the_rest_at_exec() {
    // SAFETY: close_range(2) with CLOSE_RANGE_CLOEXEC and fcntl(2) with F_SETFD only set a flag of descriptors; a number that is not open
    // is an error that is ignored. Both, and getrlimit(2), are plain calls of the system.
    unsafe {
        #[cfg(target_os = "linux")]
        if libc::syscall(libc::SYS_close_range, 3 as libc::c_uint, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC) == 0 {
            return;
        }
        let mut limit: libc::rlimit = std::mem::zeroed();
        let most = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 { limit.rlim_cur.min(65_536) } else { 65_536 };
        for fd in 3..i32::try_from(most).unwrap_or(65_536) {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

/// Makes the child that `command` starts begin with an empty signal mask and in a process group of its own: the engine then gets
/// TERM and KILL like any process, although the runner blocks them. It gets no file that this process was started with, and on Linux the
/// system ends it when the thread that started it is gone (the thread that owns a process waits for it, so that is the end of the runner).
#[cfg(unix)]
pub fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    #[cfg(target_os = "linux")]
    let parent = i32::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: the closure runs between fork and exec and calls only pthread_sigmask, sigemptyset, prctl, getppid and the calls of
    // `close_the_rest_at_exec`, which are async-signal-safe; it takes no lock and allocates nothing.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "linux")]
            {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
                // The parent may have gone before the line above: then nobody would send the signal.
                if libc::getppid() != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
            }
            close_the_rest_at_exec();
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
}

#[cfg(not(unix))]
pub fn own_group(_command: &mut Command) {}
