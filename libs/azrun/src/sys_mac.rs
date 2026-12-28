//! What a Mac says about a process: who is at the other end of a unix socket, and who started a process.

#![allow(unsafe_code)]

use std::os::{fd::AsRawFd, unix::net::UnixStream};

/// The process at the other end of a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer {
    pub user: u32,
    pub number: u32,
}

/// `None` when the system does not say it.
pub fn peer(stream: &UnixStream) -> Option<Peer> {
    let (mut user, mut group, mut number): (libc::uid_t, libc::gid_t, libc::pid_t) = (0, 0, 0);
    let mut length = libc::socklen_t::try_from(size_of::<libc::pid_t>()).ok()?;
    // SAFETY: the descriptor is open while `stream` lives; each call writes into local values, the second one at most `length` bytes.
    let told = unsafe {
        libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) == 0
            && libc::getsockopt(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&raw mut number).cast(), &mut length) == 0
    };
    let number = u32::try_from(number).ok().filter(|number| told && *number > 0)?;
    Some(Peer { user, number })
}

/// `PROC_PIDT_SHORTBSDINFO` of sys/proc_info.h: what every user may ask about every process.
const SHORT: libc::c_int = 13;

/// `struct proc_bsdshortinfo` of the same file.
#[repr(C)]
#[derive(Default)]
struct Short {
    number: u32,
    parent: u32,
    group: u32,
    status: u32,
    name: [u8; 16],
    flags: u32,
    users_and_groups: [u32; 6],
    reserved: u32,
}

/// The process that started `number`, or 1 when that one has ended; `None` for a process that is gone.
pub fn parent(number: u32) -> Option<u32> {
    let mut about = Short::default();
    let size = libc::c_int::try_from(size_of::<Short>()).ok()?;
    // SAFETY: the call writes at most `size` bytes into `about`, whose layout is the one of the system.
    let wrote = unsafe { libc::proc_pidinfo(libc::pid_t::try_from(number).ok()?, SHORT, 0, (&raw mut about).cast(), size) };
    (wrote == size && about.number == number).then_some(about.parent)
}

/// The most bytes of a line and an environment (`ARG_MAX`).
const MOST_WORDS: usize = 1024 * 1024;

/// The words of the line of a process and its environment, as the system gives them out; `None` for one that is gone or belongs to another user.
pub fn words_of(number: u32) -> Option<Vec<u8>> {
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, libc::c_int::try_from(number).ok()?];
    let mut words = vec![0u8; MOST_WORDS];
    let mut length = words.len();
    // SAFETY: the name has three numbers, and the call writes at most `length` bytes into `words`, and the count into `length`.
    let code = unsafe { libc::sysctl(name.as_mut_ptr(), 3, words.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) };
    words.truncate(length);
    (code == 0).then_some(words)
}

unsafe extern "C" {
    /// The state of a code signature (sys/codesign.h), which the libc crate has no name for.
    fn csops(number: libc::pid_t, what: libc::c_uint, to: *mut libc::c_void, size: libc::size_t) -> libc::c_int;
}
/// `CS_OPS_STATUS`: the flags of the signature.
const STATUS: libc::c_uint = 0;
/// `CS_RESTRICT`: macOS keeps the environment of such a program to itself, and the loader takes no `DYLD_` variable from it.
const RESTRICT: u32 = 0x0800;

/// Whether this program was signed with the flag `restrict`; `None` when the system does not say.
pub fn restricted() -> Option<bool> {
    let mut flags = 0u32;
    // SAFETY: 0 stands for this process, and the call writes the four bytes of `flags`.
    let code = unsafe { csops(0, STATUS, (&raw mut flags).cast(), size_of::<u32>()) };
    (code == 0).then_some(flags & RESTRICT != 0)
}

#[cfg(test)]
#[path = "sys_mac_test.rs"]
mod tests;
