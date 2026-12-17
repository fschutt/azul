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

/// Makes the child that `command` starts begin with an empty signal mask and in a process group of its own: the engine then gets
/// TERM and KILL like any process, although the runner blocks them.
#[cfg(unix)]
pub fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    // SAFETY: the closure runs between fork and exec and calls only pthread_sigmask and sigemptyset, which are async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
}

#[cfg(not(unix))]
pub fn own_group(_command: &mut Command) {}
