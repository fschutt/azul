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

#[cfg(test)]
#[path = "sys_mac_test.rs"]
mod tests;
