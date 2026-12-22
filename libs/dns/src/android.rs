//! `android_res_nquery` and `android_res_nresult` of libandroid.so, there since Android 10 (API level 29).
//!
//! <https://developer.android.com/ndk/reference/group/networking>. On an older system the names are not in the library:
//! no answer then. The answer is a DNS packet, read by [`crate::answer`].

use crate::{Answer, Kind, NoAnswer};

/// What an answer says. `length` is what `android_res_nresult` gave: the bytes it wrote, or an error below zero.
fn read(buffer: &[u8], length: i32, kind: Kind) -> Result<Answer, NoAnswer> {
    let packet = usize::try_from(length).ok().and_then(|length| buffer.get(..length)).ok_or(NoAnswer)?;
    crate::answer::read(packet, kind).map_err(|_| NoAnswer)
}

#[cfg(target_os = "android")]
pub(crate) use system::look_up;

#[cfg(target_os = "android")]
mod system {
    use std::{ffi::CString, time::Duration};

    use libc::{c_char, c_int};

    use crate::{Answer, Kind, Network, NoAnswer};

    /// `ns_c_in`.
    const INTERNET: c_int = 1;
    /// The longest answer that is taken.
    const LONGEST: usize = 16 * 1024;

    /// `int android_res_nquery(net_handle_t network, const char *dname, int ns_class, int ns_type, uint32_t flags)`
    type Query = unsafe extern "C" fn(u64, *const c_char, c_int, c_int, u32) -> c_int;
    /// `int android_res_nresult(int fd, int *rcode, uint8_t *answer, size_t anslen)`
    type Take = unsafe extern "C" fn(c_int, *mut c_int, *mut u8, usize) -> c_int;
    /// `void android_res_cancel(int nsend_fd)`
    type Cancel = unsafe extern "C" fn(c_int);

    pub(crate) fn look_up(name: &str, kind: Kind, network: Network, patience: Duration) -> Result<Answer, NoAnswer> {
        let name = CString::new(name).map_err(|_| NoAnswer)?;
        // SAFETY: a library of the system, which every app may load; its start code is that of the system.
        let library = unsafe { libloading::Library::new("libandroid.so") }.map_err(|_| NoAnswer)?;
        // SAFETY: the types are those of <android/multinetwork.h>; the library stays loaded until this function ends.
        let (query, take, cancel) = unsafe {
            (
                library.get::<Query>(b"android_res_nquery\0").map_err(|_| NoAnswer)?,
                library.get::<Take>(b"android_res_nresult\0").map_err(|_| NoAnswer)?,
                library.get::<Cancel>(b"android_res_cancel\0").map_err(|_| NoAnswer)?,
            )
        };
        // SAFETY: the name ends with a zero and lives for the call.
        let fd = unsafe { query(network.0, name.as_ptr(), INTERNET, c_int::from(kind.code()), 0) };
        if fd < 0 {
            return Err(NoAnswer);
        }
        let mut wait = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        let patience = c_int::try_from(patience.as_millis()).unwrap_or(c_int::MAX);
        // SAFETY: one entry, which lives for the call.
        if unsafe { libc::poll(&mut wait, 1, patience) } < 1 {
            // SAFETY: the question is still open; this ends it and closes its file.
            unsafe { cancel(fd) };
            return Err(NoAnswer);
        }
        let (mut code, mut answer) = (0, vec![0u8; LONGEST]);
        // SAFETY: both places are ours and as long as said; the call closes the file.
        let length = unsafe { take(fd, &mut code, answer.as_mut_ptr(), answer.len()) };
        super::read(&answer, length, kind)
    }
}

#[cfg(test)]
#[path = "android_test.rs"]
mod android_test;
