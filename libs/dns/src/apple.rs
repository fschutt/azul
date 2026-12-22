//! `res_query` of libresolv (`res_9_query` in the library): the servers of the device as the system knows them, those of a
//! VPN for its names too. An app on iOS cannot rely on reading `/etc/resolv.conf`.
//!
//! `man 3 resolver`. The answer is a DNS packet, read by [`crate::answer`]. The system has its own patience.

use std::ffi::{c_char, c_int, CString};

use crate::{answer, Answer, Kind, NoAnswer};

/// `ns_c_in`.
const INTERNET: c_int = 1;
/// The longest answer that is taken.
const LONGEST: usize = 16 * 1024;

#[link(name = "resolv")]
extern "C" {
    fn res_9_query(name: *const c_char, class: c_int, kind: c_int, answer: *mut u8, length: c_int) -> c_int;
}

pub(crate) fn look_up(name: &str, kind: Kind) -> Result<Answer, NoAnswer> {
    let name = CString::new(name).map_err(|_| NoAnswer)?;
    let mut packet = vec![0u8; LONGEST];
    let longest = c_int::try_from(packet.len()).unwrap_or(c_int::MAX);
    // SAFETY: the name ends with a zero, the place for the answer is as long as said, and both live for the call.
    let length = unsafe { res_9_query(name.as_ptr(), INTERNET, c_int::from(kind.code()), packet.as_mut_ptr(), longest) };
    said(&packet, length, kind)
}

/// What the packet says. For "no such name" and "no such record" the call gives -1 and leaves the answer that said so; it
/// leaves nothing when nobody answered.
fn said(packet: &[u8], length: c_int, kind: Kind) -> Result<Answer, NoAnswer> {
    let is_answer = packet.get(2).is_some_and(|flags| flags & 0x80 != 0);
    let whole = usize::try_from(length).unwrap_or(packet.len()).min(packet.len());
    if !is_answer {
        return Err(NoAnswer);
    }
    answer::read(&packet[..whole], kind).map_err(|_| NoAnswer)
}

#[cfg(test)]
#[path = "apple_test.rs"]
mod apple_test;
