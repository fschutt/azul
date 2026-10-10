//! A minimal netlink client for PID 1. It carries the nf_tables batches of the optional node
//! firewall (`NETLINK_NETFILTER`, [`super::firewall`]) and sets up the vSwitch's VLAN link
//! (`NETLINK_ROUTE`, [`super::vlan`]). [`Msg`] builds the messages as bytes (pure, tested). They go
//! out on one socket with a receive timeout, and [`Socket::transact`] waits until every message
//! that asked for an acknowledgement has one, or returns the first error. Nothing here panics or
//! blocks past its deadline.

#![allow(unsafe_code)]

use std::io;
use std::time::{Duration, Instant};

/// `NLM_F_REQUEST`.
pub const F_REQUEST: u16 = 0x1;
/// `NLM_F_ACK`.
pub const F_ACK: u16 = 0x4;
/// `NLM_F_EXCL`.
pub const F_EXCL: u16 = 0x200;
/// `NLM_F_CREATE`.
pub const F_CREATE: u16 = 0x400;
/// `NLM_F_APPEND`.
pub const F_APPEND: u16 = 0x800;
/// `NLA_F_NESTED`: the attribute holds attributes.
pub const NLA_F_NESTED: u16 = 0x8000;
/// `NLMSG_ERROR`: an error, or with errno 0 an acknowledgement.
pub const NLMSG_ERROR: u16 = 2;
/// `NLMSG_DONE`.
pub const NLMSG_DONE: u16 = 3;

/// The netlink header's size (`struct nlmsghdr`).
pub const HDR: usize = 16;
/// The most bytes one transaction sends (a full firewall ruleset is about 4 KiB).
pub const MAX_SEND: usize = 256 * 1024;
/// How long one transaction may wait for its acknowledgements.
pub const DEADLINE: Duration = Duration::from_secs(5);

/// `n` rounded up to netlink's 4-byte alignment.
pub fn align(n: usize) -> usize {
    n.saturating_add(3) & !3
}

/// One netlink message being built: the header, a family header, attributes.
#[derive(Debug, Clone)]
pub struct Msg {
    /// The message so far, its header first.
    buf: Vec<u8>,
    /// Open nested attributes: where their headers start.
    open: Vec<usize>,
}

impl Msg {
    /// A message of `typ` with `flags` and sequence number `seq`; the length is set by
    /// [`Msg::finish`].
    pub fn new(typ: u16, flags: u16, seq: u32) -> Msg {
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(&0u32.to_ne_bytes()); // nlmsg_len, patched in finish
        buf.extend_from_slice(&typ.to_ne_bytes());
        buf.extend_from_slice(&flags.to_ne_bytes());
        buf.extend_from_slice(&seq.to_ne_bytes());
        buf.extend_from_slice(&0u32.to_ne_bytes()); // nlmsg_pid: the kernel
        Msg {
            buf,
            open: Vec::new(),
        }
    }

    /// Raw bytes (a family header: `nfgenmsg`, `ifinfomsg`), padded to 4.
    pub fn raw(mut self, bytes: &[u8]) -> Msg {
        self.buf.extend_from_slice(bytes);
        self.pad();
        self
    }

    fn pad(&mut self) {
        let want = align(self.buf.len());
        self.buf.resize(want, 0);
    }

    /// An attribute `typ` holding `payload`.
    pub fn attr(mut self, typ: u16, payload: &[u8]) -> Msg {
        let len = u16::try_from(payload.len().saturating_add(4)).unwrap_or(u16::MAX);
        self.buf.extend_from_slice(&len.to_ne_bytes());
        self.buf.extend_from_slice(&typ.to_ne_bytes());
        self.buf.extend_from_slice(payload);
        self.pad();
        self
    }

    /// A NUL-terminated string attribute.
    pub fn str(self, typ: u16, s: &str) -> Msg {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        self.attr(typ, &v)
    }

    /// A big-endian u32 attribute (nf_tables).
    pub fn be32(self, typ: u16, v: u32) -> Msg {
        self.attr(typ, &v.to_be_bytes())
    }

    /// A native-endian u32 attribute (rtnetlink).
    pub fn ne32(self, typ: u16, v: u32) -> Msg {
        self.attr(typ, &v.to_ne_bytes())
    }

    /// A native-endian u16 attribute (rtnetlink).
    pub fn ne16(self, typ: u16, v: u16) -> Msg {
        self.attr(typ, &v.to_ne_bytes())
    }

    /// Opens a nested attribute `typ`; [`Msg::end`] closes it.
    pub fn begin(mut self, typ: u16) -> Msg {
        self.open.push(self.buf.len());
        self.buf.extend_from_slice(&0u16.to_ne_bytes());
        self.buf.extend_from_slice(&(typ | NLA_F_NESTED).to_ne_bytes());
        self
    }

    /// Closes the innermost nested attribute: its length covers everything since [`Msg::begin`].
    pub fn end(mut self) -> Msg {
        if let Some(start) = self.open.pop() {
            let len = u16::try_from(self.buf.len().saturating_sub(start)).unwrap_or(u16::MAX);
            if let Some(slot) = self.buf.get_mut(start..start.saturating_add(2)) {
                slot.copy_from_slice(&len.to_ne_bytes());
            }
        }
        self
    }

    /// The message's bytes with its length set (open nests are closed).
    pub fn finish(mut self) -> Vec<u8> {
        while !self.open.is_empty() {
            self = self.end();
        }
        self.pad();
        let len = u32::try_from(self.buf.len()).unwrap_or(u32::MAX);
        if let Some(slot) = self.buf.get_mut(0..4) {
            slot.copy_from_slice(&len.to_ne_bytes());
        }
        self.buf
    }
}

/// One parsed netlink attribute: its type (without the flag bits) and payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr<'a> {
    /// The attribute type, the nested and byte-order flags removed.
    pub typ: u16,
    /// The attribute holds attributes (NLA_F_NESTED).
    pub nested: bool,
    /// The payload without its padding.
    pub payload: &'a [u8],
}

/// The attributes in `b` (a message's attribute area or a nested attribute's payload); stops at
/// the first malformed one.
pub fn attrs(b: &[u8]) -> Vec<Attr<'_>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(&[l0, l1, t0, t1]) = b.get(at..at.saturating_add(4)) {
        let len = usize::from(u16::from_ne_bytes([l0, l1]));
        let typ = u16::from_ne_bytes([t0, t1]);
        if len < 4 {
            break;
        }
        let Some(payload) = b.get(at.saturating_add(4)..at.saturating_add(len)) else {
            break;
        };
        out.push(Attr {
            typ: typ & !(NLA_F_NESTED | 0x4000),
            nested: typ & NLA_F_NESTED != 0,
            payload,
        });
        at = at.saturating_add(align(len));
    }
    out
}

/// One parsed netlink message: `(type, flags, seq, body after the header)`.
pub fn messages(b: &[u8]) -> Vec<(u16, u16, u32, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(&[l0, l1, l2, l3, t0, t1, f0, f1, s0, s1, s2, s3, ..]) =
        b.get(at..at.saturating_add(HDR))
    {
        let len = usize::try_from(u32::from_ne_bytes([l0, l1, l2, l3])).unwrap_or(usize::MAX);
        let typ = u16::from_ne_bytes([t0, t1]);
        let flags = u16::from_ne_bytes([f0, f1]);
        let seq = u32::from_ne_bytes([s0, s1, s2, s3]);
        if len < HDR {
            break;
        }
        let Some(body) = b.get(at.saturating_add(HDR)..at.saturating_add(len)) else {
            break;
        };
        out.push((typ, flags, seq, body));
        at = at.saturating_add(align(len));
    }
    out
}

/// What the kernel said to a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// Every acknowledgement came.
    Acked,
    /// The kernel refused message `seq` with errno `errno` (positive).
    Refused { seq: u32, errno: i32 },
}

/// Removes the sequence numbers that `b` acknowledges from `pending` (the ones still waited for),
/// and returns the first refusal, if any.
pub fn read_acks(b: &[u8], pending: &mut Vec<u32>) -> Option<Reply> {
    for (typ, _, seq, body) in messages(b) {
        if typ != NLMSG_ERROR {
            continue;
        }
        let errno = body
            .get(0..4)
            .and_then(|e| <[u8; 4]>::try_from(e).ok())
            .map(i32::from_ne_bytes)
            .unwrap_or(0);
        if errno != 0 {
            return Some(Reply::Refused {
                seq,
                errno: errno.saturating_neg(),
            });
        }
        pending.retain(|s| *s != seq);
    }
    None
}

/// A netlink socket of one protocol (`libc::NETLINK_NETFILTER`, `libc::NETLINK_ROUTE`).
pub struct Socket {
    /// The netlink socket; closed on drop.
    fd: libc::c_int,
}

impl Drop for Socket {
    fn drop(&mut self) {
        // SAFETY: fd is a socket this struct opened and nobody else closes.
        unsafe {
            libc::close(self.fd);
        }
    }
}

impl Socket {
    /// A socket of `protocol` with a one-second receive timeout. A kernel without the protocol
    /// (`CONFIG_NETFILTER_NETLINK` missing) answers `EPROTONOSUPPORT` here.
    pub fn open(protocol: libc::c_int) -> io::Result<Socket> {
        // SAFETY: plain socket(2); the result is checked.
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                protocol,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let sock = Socket { fd };
        // SAFETY: a zeroed sockaddr_nl is a valid "any" address; the sizes are the struct's.
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        let rc = unsafe {
            libc::bind(
                fd,
                (&addr as *const libc::sockaddr_nl).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        let tv = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        // SAFETY: setsockopt with a timeval of its own size.
        let rc = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&tv as *const libc::timeval).cast(),
                std::mem::size_of::<libc::timeval>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(sock)
    }

    /// Sends `bytes` (one or more messages, e.g. a batch) and waits up to [`DEADLINE`] for an
    /// acknowledgement of every sequence number in `acks`.
    pub fn transact(&self, bytes: &[u8], acks: &[u32]) -> io::Result<Reply> {
        if bytes.len() > MAX_SEND {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} bytes is more than one transaction sends", bytes.len()),
            ));
        }
        // SAFETY: a zeroed sockaddr_nl addresses the kernel (pid 0).
        let mut dst: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        dst.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        // SAFETY: bytes is a live slice; dst is a sockaddr_nl of its own size.
        let sent = unsafe {
            libc::sendto(
                self.fd,
                bytes.as_ptr().cast(),
                bytes.len(),
                0,
                (&dst as *const libc::sockaddr_nl).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
            )
        };
        if sent < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut pending = acks.to_vec();
        let until = Instant::now() + DEADLINE;
        let mut buf = vec![0u8; 64 * 1024];
        while !pending.is_empty() {
            if Instant::now() >= until {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("no acknowledgement for {} message(s)", pending.len()),
                ));
            }
            // SAFETY: buf is a live, writable buffer of buf.len() bytes.
            let n = unsafe { libc::recv(self.fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
            if n < 0 {
                let e = io::Error::last_os_error();
                match e.kind() {
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted => continue,
                    _ => return Err(e),
                }
            }
            let got = buf.get(..usize::try_from(n).unwrap_or(0)).unwrap_or(&[]);
            if let Some(refused) = read_acks(got, &mut pending) {
                return Ok(refused);
            }
        }
        Ok(Reply::Acked)
    }
}

/// `errno` as words (`EOPNOTSUPP` and friends name what the kernel lacks).
pub fn errno_words(errno: i32) -> String {
    let e = io::Error::from_raw_os_error(errno);
    match errno {
        libc::EOPNOTSUPP | libc::EPROTONOSUPPORT | libc::ENOENT => {
            format!("{e} (the kernel may lack nf_tables or the expression)")
        }
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_carries_its_length_and_aligned_attributes_and_nests_close_around_their_children() {
        let b = Msg::new(0x0a06, F_REQUEST | F_ACK, 7)
            .raw(&[1, 0, 0, 0])
            .str(1, "azlin")
            .begin(4)
            .be32(2, 0x0102_0304)
            .attr(3, &[0xaa])
            .end()
            .finish();
        assert_eq!(b.len() % 4, 0);
        let msgs = messages(&b);
        assert_eq!(msgs.len(), 1);
        let (typ, flags, seq, body) = msgs[0];
        assert_eq!((typ, flags, seq), (0x0a06, F_REQUEST | F_ACK, 7));
        assert_eq!(u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) as usize, b.len());
        assert_eq!(&body[..4], &[1, 0, 0, 0], "the family header");
        let a = attrs(&body[4..]);
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].typ, a[0].payload), (1, &b"azlin\0"[..]));
        assert!(a[1].nested && a[1].typ == 4);
        let inner = attrs(a[1].payload);
        assert_eq!(inner.len(), 2, "both children inside the nest");
        assert_eq!(inner[0].payload, &[1, 2, 3, 4], "big-endian");
        assert_eq!(inner[1].payload, &[0xaa], "the length excludes the padding");
    }

    #[test]
    fn acknowledgements_are_counted_and_the_first_refusal_wins() {
        let ack = |seq: u32, errno: i32| {
            let mut body = errno.to_ne_bytes().to_vec();
            body.extend_from_slice(&[0u8; 16]);
            Msg::new(NLMSG_ERROR, 0, seq).raw(&body).finish()
        };
        let mut pending = vec![1, 2, 3];
        let mut b = ack(1, 0);
        b.extend(ack(2, 0));
        assert_eq!(read_acks(&b, &mut pending), None);
        assert_eq!(pending, vec![3]);
        assert_eq!(
            read_acks(&ack(3, -95), &mut pending),
            Some(Reply::Refused { seq: 3, errno: 95 })
        );
        assert!(messages(&[1, 2, 3]).is_empty(), "a short buffer is no message");
        assert!(attrs(&[0, 0, 1, 0]).is_empty(), "a zero length stops the walk");
    }
}
