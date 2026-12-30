//! The time that a thread has computed, which the system counts. The standard library has only the time on the wall.

use std::time::Duration;

/// How long this thread has computed since it began. Time in which it waited, or in which another program had the processor, does not count, so
/// that a test of speed has the same answer on a busy computer.
///
/// ```
/// let before = azul_testroom::thread_time();
/// std::thread::sleep(std::time::Duration::from_millis(200));
/// assert!(azul_testroom::thread_time() - before < std::time::Duration::from_millis(100), "to sleep is not to compute");
/// ```
///
/// # Panics
///
/// When the system does not say it.
#[must_use]
pub fn thread_time() -> Duration {
    counted()
}

#[cfg(unix)]
fn counted() -> Duration {
    use std::os::raw::{c_int, c_long};

    #[repr(C)]
    struct Time {
        seconds: c_long,
        nanoseconds: c_long,
    }
    extern "C" {
        fn clock_gettime(clock: c_int, time: *mut Time) -> c_int;
    }
    /// CLOCK_THREAD_CPUTIME_ID.
    const OF_THIS_THREAD: c_int = if cfg!(any(target_os = "macos", target_os = "ios")) { 16 } else { 3 };

    let mut time = Time { seconds: 0, nanoseconds: 0 };
    // SAFETY: the system writes the two numbers of the struct, which lives until the call returns.
    let said = unsafe { clock_gettime(OF_THIS_THREAD, &mut time) };
    assert!(said == 0, "{}", std::io::Error::last_os_error());
    Duration::new(time.seconds.unsigned_abs().into(), u32::try_from(time.nanoseconds).expect("less than a second"))
}

#[cfg(windows)]
fn counted() -> Duration {
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn GetThreadTimes(thread: *mut std::ffi::c_void, began: *mut u64, ended: *mut u64, system: *mut u64, own: *mut u64) -> i32;
    }
    // FILETIME: two halves of a number of 64 bits, the low one first
    let (mut began, mut ended, mut system, mut own) = (0, 0, 0, 0);
    // SAFETY: the system writes four numbers, which live until the call returns. The handle of the own thread needs no closing.
    let said = unsafe { GetThreadTimes(GetCurrentThread(), &mut began, &mut ended, &mut system, &mut own) };
    assert!(said != 0, "{}", std::io::Error::last_os_error());
    Duration::from_nanos((system + own) * 100)
}

#[cfg(not(any(unix, windows)))]
fn counted() -> Duration {
    panic!("this system does not say how long a thread has computed")
}
