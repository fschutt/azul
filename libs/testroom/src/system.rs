//! Calls of the system in place of the programs `mkfifo`, `kill` and `ps`. The standard library has none of them, and this crate takes no other one.

use std::{
    ffi::CString,
    io,
    os::{
        raw::{c_char, c_int},
        unix::ffi::OsStrExt,
    },
    path::Path,
};

/// `mode_t` of the system.
#[cfg(any(target_os = "linux", target_os = "android"))]
type Mode = u32;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
type Mode = u16;

extern "C" {
    fn mkfifo(path: *const c_char, mode: Mode) -> c_int;
    fn kill(process: c_int, signal: c_int) -> c_int;
}

/// Makes a named pipe, as `mkfifo` does. Whoever opens it for reading waits until somebody opens it for writing.
///
/// # Panics
///
/// When it cannot be made.
pub fn named_pipe(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a zero byte");
    // SAFETY: the name lives until the call returns.
    let made = unsafe { mkfifo(name.as_ptr(), 0o600) };
    assert!(made == 0, "{}: {}", path.display(), io::Error::last_os_error());
}

/// Sends a signal to one process, as `kill -NUMBER` does. The answer is whether the system took it.
///
/// # Panics
///
/// When `process` is 0 or 1, or no number of a process: the system reads such numbers as groups of processes.
pub fn signal(process: u32, number: i32) -> bool {
    let process = c_int::try_from(process).ok().filter(|process| *process > 1).expect("the number of one process");
    // SAFETY: two numbers go in. The number is above 1, so the signal goes to one process and not to a group.
    unsafe { kill(process, number) == 0 }
}

/// Whether a process runs. One that has ended, and whose parent has not asked for its end yet, does not.
#[must_use]
pub fn runs(process: u32) -> bool {
    signal(process, 0) && !has_ended(process)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn has_ended(process: u32) -> bool {
    // `4711 (name) S 4700 ...`: the name can hold anything, so the state is what stands behind the last bracket
    let Ok(about) = std::fs::read(format!("/proc/{process}/stat")) else { return true };
    let state = about.iter().rposition(|byte| *byte == b')').and_then(|at| about.get(at + 2));
    matches!(state, None | Some(b'Z' | b'X'))
}

#[cfg(target_os = "macos")]
fn has_ended(process: u32) -> bool {
    extern "C" {
        fn proc_pidpath(process: c_int, path: *mut u8, room: u32) -> c_int;
    }
    let mut path = [0u8; 4096];
    let Ok(process) = c_int::try_from(process) else { return true };
    // SAFETY: the system writes at most as many bytes as it is told, and the array lives until the call returns. A process that has ended has no program.
    unsafe { proc_pidpath(process, path.as_mut_ptr(), 4096) <= 0 }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn has_ended(_: u32) -> bool {
    false
}
