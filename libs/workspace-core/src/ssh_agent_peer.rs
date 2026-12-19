//! Which program is at the other end of the agent's socket: its process id from the kernel
//! (`LOCAL_PEERPID` on macOS, `SO_PEERCRED` on Linux), its program file, and the names of its
//! parent programs ("zsh", "Terminal"). What the system does not tell stays empty: the agent then
//! shows "unknown program" and asks.

use std::os::fd::AsRawFd;

use crate::ssh_agent_policy::{Peer, MAX_PARENTS};

/// The program behind a connected Unix socket.
#[must_use]
pub fn peer_of(stream: &impl AsRawFd) -> Peer {
    let Some(pid) = peer_pid(stream.as_raw_fd()) else { return Peer::default() };
    let program = program_of(pid).unwrap_or_default();
    let mut parents = Vec::new();
    let mut at = pid;
    while parents.len() < MAX_PARENTS {
        let Some(parent) = parent_of(at) else { break };
        if parent <= 1 || parent == at {
            break;
        }
        let path = program_of(parent).unwrap_or_default();
        parents.push(path.rsplit('/').next().unwrap_or_default().to_string());
        at = parent;
    }
    Peer { pid: Some(pid), program, parents }
}

#[cfg(target_os = "macos")]
fn peer_pid(fd: std::os::fd::RawFd) -> Option<u32> {
    let mut pid: libc::pid_t = 0;
    let mut len = libc::socklen_t::try_from(std::mem::size_of::<libc::pid_t>()).ok()?;
    // SAFETY: `pid` and `len` are valid for writes of the sizes given; `fd` is an open socket of
    // the caller.
    let rc = unsafe { libc::getsockopt(fd, libc::SOL_LOCAL, libc::LOCAL_PEERPID, std::ptr::addr_of_mut!(pid).cast(), &mut len) };
    if rc != 0 {
        return None;
    }
    u32::try_from(pid).ok().filter(|p| *p > 0)
}

#[cfg(target_os = "macos")]
fn program_of(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; usize::try_from(libc::PROC_PIDPATHINFO_MAXSIZE).ok()?];
    let size = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is valid for writes of `size` bytes.
    let n = unsafe { libc::proc_pidpath(libc::c_int::try_from(pid).ok()?, buf.as_mut_ptr().cast(), size) };
    let n = usize::try_from(n).ok().filter(|n| *n > 0)?;
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    // SAFETY: `proc_bsdinfo` is plain data; all zero bytes is a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: `info` is valid for writes of `size` bytes.
    let n = unsafe { libc::proc_pidinfo(libc::c_int::try_from(pid).ok()?, libc::PROC_PIDTBSDINFO, 0, std::ptr::addr_of_mut!(info).cast(), size) };
    (n == size).then_some(info.pbi_ppid)
}

#[cfg(target_os = "linux")]
fn peer_pid(fd: std::os::fd::RawFd) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = libc::socklen_t::try_from(std::mem::size_of::<libc::ucred>()).ok()?;
    // SAFETY: `cred` and `len` are valid for writes of the sizes given; `fd` is an open socket of
    // the caller.
    let rc = unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, std::ptr::addr_of_mut!(cred).cast(), &mut len) };
    if rc != 0 {
        return None;
    }
    u32::try_from(cred.pid).ok().filter(|p| *p > 0)
}

#[cfg(target_os = "linux")]
fn program_of(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(target_os = "linux")]
fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (name) state ppid ...`: the name may hold spaces and parentheses, so read after the last `)`
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn peer_pid(_fd: std::os::fd::RawFd) -> Option<u32> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn program_of(_pid: u32) -> Option<String> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn parent_of(_pid: u32) -> Option<u32> {
    None
}
