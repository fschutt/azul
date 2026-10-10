//! Brings up the network with nothing but libc: interfaces up, DHCP (a small client over a UDP
//! socket), static addresses with on-link gateways (Hetzner's point-to-point /32 setup), IPv6,
//! routes through `ioctl`, and `/etc/resolv.conf`. The image has no `ip` tool and no DHCP daemon.

#![allow(unsafe_code, clippy::unnecessary_cast)]

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use azlin_proto::node_toml::Net;

use super::parse;
use super::sys::{self, IoctlSock};
use crate::{initlog, initwarn};

pub use super::parse::Lease;

pub fn interfaces() -> Vec<String> {
    std::fs::read_dir("/sys/class/net")
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n != "lo" && !n.starts_with("sit") && !n.starts_with("dummy"))
                .collect()
        })
        .unwrap_or_default()
}

pub fn link_up(iface: &str) -> io::Result<()> {
    let s = IoctlSock::new(libc::AF_INET)?;
    let mut req = sys::ifreq(iface);
    s.call(libc::SIOCGIFFLAGS as _, &mut req)?;
    // ifr_ifru is a C union; SIOCGIFFLAGS just filled its flags member.
    unsafe {
        req.ifr_ifru.ifru_flags |= (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
    }
    s.call(libc::SIOCSIFFLAGS as _, &mut req)
}

/// The interface's MAC address, for DHCP. When it cannot be read, QEMU's default MAC stands in.
pub fn mac(iface: &str) -> [u8; 6] {
    std::fs::read_to_string(format!("/sys/class/net/{iface}/address"))
        .ok()
        .and_then(|s| {
            let v: Vec<u8> = s
                .trim()
                .split(':')
                .filter_map(|h| u8::from_str_radix(h, 16).ok())
                .collect();
            v.try_into().ok()
        })
        .unwrap_or([0x52, 0x54, 0, 0x12, 0x34, 0x56])
}

pub fn set_addr4(iface: &str, addr: Ipv4Addr, prefix: u8) -> io::Result<()> {
    let s = IoctlSock::new(libc::AF_INET)?;
    let mut req = sys::ifreq(iface);
    req.ifr_ifru.ifru_addr = sys::sockaddr_in(addr);
    s.call(libc::SIOCSIFADDR as _, &mut req)?;
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix.min(32))
    };
    let mut req = sys::ifreq(iface);
    req.ifr_ifru.ifru_netmask = sys::sockaddr_in(Ipv4Addr::from(mask));
    s.call(libc::SIOCSIFNETMASK as _, &mut req)
}

/// A `struct rtentry` for SIOCADDRT. `rt_dev` points into `iface`, which must outlive the ioctl.
fn rtentry(
    dst: Ipv4Addr,
    mask: Ipv4Addr,
    gw: Option<Ipv4Addr>,
    iface: Option<&std::ffi::CString>,
    flags: u16,
) -> libc::rtentry {
    let mut rt: libc::rtentry = unsafe { std::mem::zeroed() };
    rt.rt_dst = sys::sockaddr_in(dst);
    rt.rt_genmask = sys::sockaddr_in(mask);
    rt.rt_gateway = sys::sockaddr_in(gw.unwrap_or(Ipv4Addr::UNSPECIFIED));
    rt.rt_flags = flags;
    if let Some(i) = iface {
        rt.rt_dev = i.as_ptr() as *mut libc::c_char;
    }
    rt
}

/// Adds the default route via `gw`. With `onlink` it first adds a host route to the gateway through
/// the interface, because the gateway lies outside the node's /32. A route that exists is fine.
pub fn default_route4(iface: &str, gw: Ipv4Addr, onlink: bool) -> io::Result<()> {
    let s = IoctlSock::new(libc::AF_INET)?;
    let dev = std::ffi::CString::new(iface)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "iface"))?;
    if onlink {
        let mut host = rtentry(
            gw,
            Ipv4Addr::BROADCAST,
            None,
            Some(&dev),
            (libc::RTF_UP | libc::RTF_HOST) as u16,
        );
        match s.call(libc::SIOCADDRT as _, &mut host) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => {}
            Err(e) => return Err(e),
        }
    }
    let mut def = rtentry(
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::UNSPECIFIED,
        Some(gw),
        Some(&dev),
        (libc::RTF_UP | libc::RTF_GATEWAY) as u16,
    );
    match s.call(libc::SIOCADDRT as _, &mut def) {
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(()),
        r => r,
    }
}

/// The kernel's `struct in6_ifreq` (include/uapi/linux/ipv6.h), for SIOCSIFADDR on an AF_INET6
/// socket.
#[repr(C)]
struct In6Ifreq {
    /// The address to add.
    addr: libc::in6_addr,
    /// Its prefix length.
    prefixlen: u32,
    /// The interface's index ([`ifindex`]).
    ifindex: libc::c_int,
}

fn ifindex(iface: &str) -> io::Result<i32> {
    std::fs::read_to_string(format!("/sys/class/net/{iface}/ifindex"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ifindex"))
}

pub fn set_addr6(iface: &str, addr: Ipv6Addr, prefix: u8) -> io::Result<()> {
    let s = IoctlSock::new(libc::AF_INET6)?;
    let mut req = In6Ifreq {
        addr: libc::in6_addr {
            s6_addr: addr.octets(),
        },
        prefixlen: prefix as u32,
        ifindex: ifindex(iface)?,
    };
    s.call(libc::SIOCSIFADDR as _, &mut req)
}

/// The kernel's `struct in6_rtmsg` (include/uapi/linux/ipv6_route.h), field for field. libc has the
/// type but its fields are private, so it cannot be built; the test below holds the two together.
#[repr(C)]
struct In6Rtmsg {
    /// The destination prefix; all zero for the default route.
    dst: libc::in6_addr,
    /// The source prefix; all zero.
    src: libc::in6_addr,
    /// The next hop.
    gateway: libc::in6_addr,
    /// `rtmsg_type`: unused by the ioctl path (0).
    kind: u32,
    /// The destination prefix length; 0 for the default route.
    dst_len: u16,
    /// The source prefix length; 0.
    src_len: u16,
    /// The route's metric; 1024 is the kernel's default for IPv6.
    metric: u32,
    /// Unused here (0).
    info: libc::c_ulong,
    /// The `RTF_*` flags.
    flags: u32,
    /// The interface's index ([`ifindex`]).
    ifindex: libc::c_int,
}

/// Adds the IPv6 default route via `gw` (on Hetzner usually the link-local `fe80::1`).
pub fn default_route6(iface: &str, gw: Ipv6Addr) -> io::Result<()> {
    let s = IoctlSock::new(libc::AF_INET6)?;
    let zero = libc::in6_addr { s6_addr: [0; 16] };
    let mut rt = In6Rtmsg {
        dst: zero,
        src: zero,
        gateway: libc::in6_addr {
            s6_addr: gw.octets(),
        },
        kind: 0,
        dst_len: 0,
        src_len: 0,
        metric: 1024,
        info: 0,
        flags: (libc::RTF_UP | libc::RTF_GATEWAY) as u32,
        ifindex: ifindex(iface)?,
    };
    match s.call(libc::SIOCADDRT as _, &mut rt) {
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(()),
        r => r,
    }
}

#[cfg(test)]
mod route6_tests {
    use super::*;

    /// The request SIOCADDRT reads on an AF_INET6 socket is the kernel's `struct in6_rtmsg`
    /// (include/uapi/linux/ipv6_route.h; libc's `in6_rtmsg`): dst, src, gateway, type, dst_len,
    /// src_len, metric, info, flags, ifindex. Any other layout makes the kernel read the prefix
    /// length, the flags and the interface from the wrong bytes, and the route is refused.
    #[test]
    fn the_ipv6_route_request_has_the_kernels_layout() {
        assert_eq!(
            std::mem::size_of::<In6Rtmsg>(),
            std::mem::size_of::<libc::in6_rtmsg>()
        );
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(std::mem::size_of::<In6Rtmsg>(), 80);
            assert_eq!(std::mem::offset_of!(In6Rtmsg, dst_len), 52);
            assert_eq!(std::mem::offset_of!(In6Rtmsg, src_len), 54);
            assert_eq!(std::mem::offset_of!(In6Rtmsg, metric), 56);
            assert_eq!(std::mem::offset_of!(In6Rtmsg, info), 64);
            assert_eq!(std::mem::offset_of!(In6Rtmsg, flags), 72);
            assert_eq!(std::mem::offset_of!(In6Rtmsg, ifindex), 76);
        }
    }
}

// ---- DHCP (RFC 2131), the minimum a node needs: DISCOVER / REQUEST, options 1, 3, 6, 51, 54 ----------
// The packets are built and parsed in init/parse.rs (pure, property-tested, fuzzed).

/// Binds `sock` to `iface` (SO_BINDTODEVICE), so the broadcast goes out on that interface and only
/// its replies come back, even before it has an address.
fn bind_to_device(sock: &UdpSocket, iface: &str) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let name = std::ffi::CString::new(iface)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "iface"))?;
    let r = unsafe {
        libc::setsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            name.as_ptr() as *const libc::c_void,
            iface.len() as libc::socklen_t,
        )
    };
    if r != 0 {
        return Err(sys::errno());
    }
    Ok(())
}

/// Where a DHCP exchange sends and receives (a UDP socket on port 68; a fake in the tests).
pub trait DhcpLink {
    /// Broadcast to port 67.
    fn send(&mut self, pkt: &[u8]) -> io::Result<()>;
    /// To one server (`to`:67), not broadcast: a renewal (RFC 2131 §4.4.5 RENEWING).
    fn send_to(&mut self, pkt: &[u8], to: Ipv4Addr) -> io::Result<()>;
    /// One datagram, waiting at most `wait`; an error when none came.
    fn recv(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize>;
}

/// The real link: a UDP socket on port 68, bound to the interface.
struct Udp(UdpSocket);

impl DhcpLink for Udp {
    fn send(&mut self, pkt: &[u8]) -> io::Result<()> {
        self.0
            .send_to(pkt, SocketAddrV4::new(Ipv4Addr::BROADCAST, 67))
            .map(|_| ())
    }
    fn send_to(&mut self, pkt: &[u8], to: Ipv4Addr) -> io::Result<()> {
        self.0.send_to(pkt, SocketAddrV4::new(to, 67)).map(|_| ())
    }
    fn recv(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize> {
        self.0
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))?;
        self.0.recv_from(buf).map(|(n, _)| n)
    }
}

/// The first reply for `xid` of one of `kinds`, waiting at most 3 s and not past `deadline`, whatever
/// else arrives meanwhile.
fn wait_reply(
    link: &mut dyn DhcpLink,
    xid: u32,
    kinds: &[u8],
    deadline: Instant,
) -> Option<(u8, Lease)> {
    let until = (Instant::now() + Duration::from_secs(3)).min(deadline);
    let mut buf = [0u8; 1500];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        match link.recv(&mut buf, left) {
            Ok(n) => {
                if let Some((kind, lease)) = parse::dhcp_reply(buf.get(..n).unwrap_or(&[]), xid) {
                    if kinds.contains(&kind) {
                        return Some((kind, lease));
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// A pause between attempts (500 ms, 1 s, ... 3 s), not past `deadline`.
fn pause(attempt: u32, deadline: Instant) {
    let wait = Duration::from_millis(500 * u64::from(attempt.min(6)))
        .min(deadline.saturating_duration_since(Instant::now()));
    std::thread::sleep(wait);
}

/// DISCOVER, OFFER, REQUEST, ACK over `link` until `deadline`. Each wait for an answer ends after
/// 3 s or at the deadline, whatever else arrives meanwhile, and a failed send is tried again after
/// a pause instead of ending the exchange.
pub fn exchange(
    link: &mut dyn DhcpLink,
    mac: [u8; 6],
    xid_base: u32,
    deadline: Instant,
) -> io::Result<Lease> {
    // DHCP message types: 1 DISCOVER, 2 OFFER, 3 REQUEST, 5 ACK, 6 NAK.
    let mut attempt = 0u32;
    let mut last_error: Option<io::Error> = None;
    while Instant::now() < deadline {
        super::watchdog::alive();
        attempt = attempt.saturating_add(1);
        let xid = xid_base.wrapping_add(attempt);
        if let Err(e) = link.send(&parse::dhcp_request(xid, mac, 1, None, None)) {
            last_error = Some(e);
            pause(attempt, deadline);
            continue;
        }
        let Some((_, offer)) = wait_reply(link, xid, &[2], deadline) else {
            pause(attempt, deadline);
            continue;
        };
        let request = parse::dhcp_request(xid, mac, 3, Some(offer.addr), offer.server);
        if let Err(e) = link.send(&request) {
            last_error = Some(e);
            pause(attempt, deadline);
            continue;
        }
        match wait_reply(link, xid, &[5, 6], deadline) {
            Some((5, lease)) => return Ok(lease),
            _ => pause(attempt, deadline),
        }
    }
    let why = match last_error {
        Some(e) => format!("no DHCP lease (the last send failed: {e})"),
        None => "no DHCP lease".to_string(),
    };
    Err(io::Error::new(io::ErrorKind::TimedOut, why))
}

/// What the renewal thread does for a lease held `elapsed` seconds of `lease_secs` (RFC 2131
/// §4.4.5): wait until T1 (half the lease), then RENEW (a REQUEST to the lease's server; with no
/// server named, straight to rebinding), from T2 (7/8) REBIND (the REQUEST broadcast), once the
/// lease ran out DISCOVER again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewStep {
    /// Nothing to do for this many seconds.
    Wait(u64),
    /// Send a REQUEST to the lease's server (RENEWING).
    Renew,
    /// Broadcast the REQUEST (REBINDING).
    Rebind,
    /// The lease ran out: start over with DISCOVER.
    Discover,
}

/// The step for a lease held `elapsed` of `lease_secs` seconds.
pub fn renew_step(elapsed: u64, lease_secs: u32, has_server: bool) -> RenewStep {
    let lease = u64::from(lease_secs);
    if lease == 0 || elapsed >= lease {
        return RenewStep::Discover;
    }
    let t1 = lease / 2;
    let t2 = lease.saturating_mul(7) / 8;
    if elapsed < t1 {
        return RenewStep::Wait(t1 - elapsed);
    }
    if elapsed < t2 && has_server {
        return RenewStep::Renew;
    }
    RenewStep::Rebind
}

/// How long after a failed RENEW or REBIND the next one goes (RFC 2131 §4.4.5): half the time
/// left until T2 (renewing) or until the lease runs out (rebinding), 60 s at least.
pub fn renew_retry_secs(step: RenewStep, elapsed: u64, lease_secs: u32) -> u64 {
    let lease = u64::from(lease_secs);
    let until = match step {
        RenewStep::Renew => lease.saturating_mul(7) / 8,
        _ => lease,
    };
    (until.saturating_sub(elapsed) / 2).max(60)
}

/// What a renewal exchange got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renewed {
    /// DHCPACK: the lease, renewed (maybe with new options).
    Ack(Lease),
    /// DHCPNAK: the address is no longer ours; DISCOVER.
    Nak,
}

/// One RENEW (`to` the lease's server) or REBIND (`to` none: broadcast) of `lease` over `link`
/// until `deadline`; the REQUEST is sent again after each 3 s without an answer.
pub fn renew_exchange(
    link: &mut dyn DhcpLink,
    mac: [u8; 6],
    lease: &Lease,
    to: Option<Ipv4Addr>,
    xid_base: u32,
    deadline: Instant,
) -> io::Result<Renewed> {
    let mut attempt = 0u32;
    let mut last_error: Option<io::Error> = None;
    while Instant::now() < deadline {
        attempt = attempt.saturating_add(1);
        let xid = xid_base.wrapping_add(attempt);
        let req = parse::dhcp_renew_request(xid, mac, lease.addr);
        let sent = match to {
            Some(server) => link.send_to(&req, server),
            None => link.send(&req),
        };
        if let Err(e) = sent {
            last_error = Some(e);
            pause(attempt, deadline);
            continue;
        }
        match wait_reply(link, xid, &[5, 6], deadline) {
            Some((5, new)) => return Ok(Renewed::Ack(new)),
            Some((6, _)) => return Ok(Renewed::Nak),
            _ => pause(attempt, deadline),
        }
    }
    let why = match (to, last_error) {
        (_, Some(e)) => format!("no answer to the renewal (the last send failed: {e})"),
        (Some(s), None) => format!("no answer from the lease's server {s}"),
        (None, None) => "no server answered the rebinding request".to_string(),
    };
    Err(io::Error::new(io::ErrorKind::TimedOut, why))
}

/// A UDP socket on port 68 of `iface`, broadcast allowed.
fn dhcp_socket(iface: &str) -> io::Result<UdpSocket> {
    let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 68))?;
    sock.set_broadcast(true)?;
    bind_to_device(&sock, iface)?;
    Ok(sock)
}

/// One RENEW (`to`: the lease's server) or REBIND (`to`: none) of `lease` on `iface`, 20 s.
fn renew_on(iface: &str, lease: &Lease, to: Option<Ipv4Addr>) -> io::Result<Renewed> {
    let sock = dhcp_socket(iface)?;
    let xid = (crate::util::now() as u32).wrapping_mul(2_654_435_761);
    renew_exchange(
        &mut Udp(sock),
        mac(iface),
        lease,
        to,
        xid,
        Instant::now() + Duration::from_secs(20),
    )
}

/// One DHCP exchange with retries; the lease is applied by the caller.
pub fn dhcp(iface: &str, timeout: Duration) -> io::Result<Lease> {
    let mac = mac(iface);
    let deadline = Instant::now() + timeout;
    let sock = dhcp_socket(iface)?;
    let xid = (crate::util::now() as u32).wrapping_mul(2_654_435_761);
    exchange(&mut Udp(sock), mac, xid, deadline)
}

/// The interfaces DHCP is tried on when node.toml names none, in order: (name, physical, carrier).
pub fn dhcp_order(mut ifaces: Vec<(String, bool, bool)>) -> Vec<String> {
    ifaces.sort_by_key(|(name, physical, carrier)| (!*carrier, !*physical, name.clone()));
    ifaces.into_iter().map(|(n, _, _)| n).collect()
}

/// Whether `iface` is a device (not a bridge, veth or tunnel) and whether it has a carrier now.
fn physical_and_carrier(iface: &str) -> (bool, bool) {
    let base = format!("/sys/class/net/{iface}");
    let physical = std::path::Path::new(&base).join("device").exists();
    let carrier = std::fs::read_to_string(format!("{base}/carrier"))
        .map(|c| c.trim() == "1")
        .unwrap_or(false);
    (physical, carrier)
}

/// At most this many interfaces are tried with DHCP when node.toml names none.
const DHCP_TRIES: usize = 4;

#[cfg(test)]
mod dhcp_tests {
    use super::*;

    /// A fake link. It answers every packet it is sent, and fails its first `fail_sends` sends.
    struct Fake {
        /// Sends that still fail before one works.
        fail_sends: u32,
        /// Only other DHCP traffic arrives, all the time.
        noise: bool,
        /// Answers waiting to be received.
        pending: Vec<Vec<u8>>,
        /// Where unicast requests went.
        unicast: Vec<Ipv4Addr>,
        /// Answer REQUESTs with a NAK.
        nak: bool,
        /// Every packet sent.
        sent: Vec<Vec<u8>>,
    }

    fn answer(req: &[u8], kind: u8) -> Vec<u8> {
        let mut p = vec![0u8; 240];
        p[0] = 2;
        p[4..8].copy_from_slice(&req[4..8]);
        p[16..20].copy_from_slice(&[10, 0, 2, 15]);
        p[236..240].copy_from_slice(&parse::DHCP_MAGIC);
        p.extend_from_slice(&[53, 1, kind, 54, 4, 10, 0, 2, 2, 255]);
        p
    }

    impl DhcpLink for Fake {
        fn send_to(&mut self, pkt: &[u8], to: Ipv4Addr) -> io::Result<()> {
            self.unicast.push(to);
            self.send(pkt)
        }
        fn send(&mut self, pkt: &[u8]) -> io::Result<()> {
            if self.fail_sends > 0 {
                self.fail_sends -= 1;
                return Err(io::Error::from_raw_os_error(libc::ENETDOWN));
            }
            self.sent.push(pkt.to_vec());
            let kind = pkt.get(242).copied().unwrap_or(0);
            let reply = match kind {
                1 => 2,
                _ if self.nak => 6,
                _ => 5,
            };
            self.pending.push(answer(pkt, reply));
            Ok(())
        }
        fn recv(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize> {
            if self.noise {
                // Somebody else's DHCP traffic, all the time.
                std::thread::sleep(Duration::from_millis(5).min(wait));
                let other = vec![2u8; 300];
                buf[..300].copy_from_slice(&other);
                return Ok(300);
            }
            match self.pending.pop() {
                Some(p) => {
                    buf[..p.len()].copy_from_slice(&p);
                    Ok(p.len())
                }
                None => Err(io::Error::from(io::ErrorKind::WouldBlock)),
            }
        }
    }

    fn within(
        secs: u64,
        f: impl FnOnce() -> io::Result<Lease> + Send + 'static,
    ) -> Option<io::Result<Lease>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(Duration::from_secs(secs)).ok()
    }

    #[test]
    fn a_steady_stream_of_other_packets_does_not_hold_dhcp_past_its_deadline() {
        let r = within(10, || {
            let mut link = Fake {
                fail_sends: 0,
                noise: true,
                pending: vec![],
                unicast: vec![],
                nak: false,
                sent: vec![],
            };
            exchange(
                &mut link,
                [2, 0, 0, 0, 0, 1],
                7,
                Instant::now() + Duration::from_secs(2),
            )
        });
        let r = r.expect("DHCP ran past its deadline");
        assert!(r.is_err());
    }

    #[test]
    fn a_failed_send_is_tried_again_until_the_deadline() {
        let r = within(30, || {
            let mut link = Fake {
                fail_sends: 2,
                noise: false,
                pending: vec![],
                unicast: vec![],
                nak: false,
                sent: vec![],
            };
            exchange(
                &mut link,
                [2, 0, 0, 0, 0, 1],
                7,
                Instant::now() + Duration::from_secs(20),
            )
        })
        .expect("finished");
        assert_eq!(r.map(|l| l.addr).ok(), Some(Ipv4Addr::new(10, 0, 2, 15)));
    }

    #[test]
    fn a_lease_renews_at_t1_rebinds_at_t2_and_starts_over_when_it_ran_out() {
        // a day's lease: T1 at 12 h, T2 at 21 h
        assert_eq!(renew_step(0, 86_400, true), RenewStep::Wait(43_200));
        assert_eq!(renew_step(43_199, 86_400, true), RenewStep::Wait(1));
        assert_eq!(renew_step(43_200, 86_400, true), RenewStep::Renew);
        assert_eq!(renew_step(75_599, 86_400, true), RenewStep::Renew);
        assert_eq!(renew_step(75_600, 86_400, true), RenewStep::Rebind);
        assert_eq!(renew_step(86_400, 86_400, true), RenewStep::Discover);
        assert_eq!(
            renew_step(43_200, 86_400, false),
            RenewStep::Rebind,
            "no server named in the lease: nobody to ask directly"
        );
        assert_eq!(renew_step(0, 0, true), RenewStep::Discover, "a zero lease");
        assert_eq!(
            renew_step(0, 30, true),
            RenewStep::Wait(15),
            "short leases renew at their own T1"
        );
    }

    fn held() -> Lease {
        Lease {
            addr: Ipv4Addr::new(10, 0, 2, 15),
            mask: Ipv4Addr::new(255, 255, 255, 0),
            router: Some(Ipv4Addr::new(10, 0, 2, 2)),
            dns: vec![],
            server: Some(Ipv4Addr::new(10, 0, 2, 2)),
            lease_secs: 86_400,
        }
    }

    fn fake(nak: bool) -> Fake {
        Fake {
            fail_sends: 0,
            noise: false,
            pending: vec![],
            unicast: vec![],
            nak,
            sent: vec![],
        }
    }

    #[test]
    fn a_renewal_asks_the_lease_s_server_directly_with_the_held_address() {
        let mut link = fake(false);
        let deadline = Instant::now() + Duration::from_secs(10);
        let lease = held();
        let r = renew_exchange(&mut link, [2, 0, 0, 0, 0, 1], &lease, lease.server, 9, deadline);
        assert!(matches!(r, Ok(Renewed::Ack(l)) if l.addr == lease.addr), "{:?}", link.sent.len());
        assert_eq!(link.unicast, vec![Ipv4Addr::new(10, 0, 2, 2)], "unicast to the lease's server");
        let req = &link.sent[0];
        assert_eq!(&req[12..16], &[10, 0, 2, 15], "ciaddr: the address held");
        assert_eq!(req[10] & 0x80, 0, "no broadcast flag: the answer comes to ciaddr");
        let opts = &req[240..];
        assert!(!opts.windows(2).any(|w| w == [50, 4]), "no requested address while renewing");
        assert!(!opts.windows(2).any(|w| w == [54, 4]), "no server identifier while renewing");
        assert_eq!(&opts[..3], &[53, 1, 3], "a DHCPREQUEST");
        // rebinding: the same request, broadcast
        let mut link = fake(false);
        let r = renew_exchange(&mut link, [2, 0, 0, 0, 0, 1], &lease, None, 9, deadline);
        assert!(matches!(r, Ok(Renewed::Ack(_))));
        assert!(link.unicast.is_empty(), "rebinding broadcasts");
    }

    #[test]
    fn a_nak_while_renewing_sends_the_node_back_to_discover() {
        let mut link = fake(true);
        let lease = held();
        let deadline = Instant::now() + Duration::from_secs(10);
        let r = renew_exchange(&mut link, [2, 0, 0, 0, 0, 1], &lease, lease.server, 9, deadline);
        assert!(matches!(r, Ok(Renewed::Nak)), "{r:?}");
        let r = renew_exchange(
            &mut fake(false),
            [2, 0, 0, 0, 0, 1],
            &lease,
            lease.server,
            9,
            Instant::now(),
        );
        assert!(r.is_err(), "past the deadline nothing is asked");
    }

    #[test]
    fn dhcp_goes_to_physical_interfaces_with_a_carrier_first() {
        let order = dhcp_order(vec![
            ("eth1".into(), true, false),
            ("veth0".into(), false, true),
            ("eth0".into(), true, true),
            ("enp2s0".into(), true, false),
        ]);
        assert_eq!(order, vec!["eth0", "veth0", "enp2s0", "eth1"]);
    }
}

fn prefix_of_mask(mask: Ipv4Addr) -> u8 {
    u32::from(mask).count_ones() as u8
}

pub fn apply_lease(iface: &str, lease: &Lease) -> io::Result<()> {
    set_addr4(iface, lease.addr, prefix_of_mask(lease.mask))?;
    if let Some(gw) = lease.router {
        default_route4(iface, gw, false)?;
    }
    Ok(())
}

/// The resolver `/etc/resolv.conf` starts with when node.toml and the DHCP lease name none: Hetzner's
/// (it answers inside Hetzner's network only; Quad9 and Cloudflare follow it).
const DEFAULT_RESOLVER: Ipv4Addr = Ipv4Addr::new(185, 12, 64, 1);
/// The public resolvers after it: Quad9 and Cloudflare, as s3d's fallback (`util::dns`).
const PUBLIC_RESOLVERS: [Ipv4Addr; 2] = [Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(1, 1, 1, 1)];
/// musl reads at most three `nameserver` lines (MAXNS) and asks them in parallel.
const MAX_NAMESERVERS: usize = 3;

/// Who runs a resolver: the public ones by name, any other by its /24 (IPv6: its /48), so the
/// two addresses of one operator count once.
fn operator(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v)
            if [Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(149, 112, 112, 112)].contains(&v) =>
        {
            "quad9".into()
        }
        IpAddr::V4(v) if [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(1, 0, 0, 1)].contains(&v) => {
            "cloudflare".into()
        }
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            format!("{a}.{b}.{c}")
        }
        IpAddr::V6(v) => {
            let [a, b, c, ..] = v.segments();
            format!("{a:x}:{b:x}:{c:x}")
        }
    }
}

/// The three servers `/etc/resolv.conf` names for musl's `getaddrinfo` (init's own lookups: SNTP,
/// the metadata path): node.toml `dns` (or the DHCP lease's) first, then Quad9 and Cloudflare, one
/// server per operator, so one operator's outage leaves two. Entries musl cannot read (a port, a
/// scheme: s3d's own resolver reads those, `util::dns`) are left out.
pub fn resolv_conf_servers(dns: &[String]) -> Vec<String> {
    let named: Vec<IpAddr> = dns
        .iter()
        .filter_map(|d| d.trim().parse::<IpAddr>().ok())
        .collect();
    let first = named
        .first()
        .copied()
        .unwrap_or(IpAddr::V4(DEFAULT_RESOLVER));
    let mut out = vec![first];
    let mut operators = vec![operator(first)];
    let rest = named
        .iter()
        .skip(1)
        .copied()
        .chain(PUBLIC_RESOLVERS.iter().map(|p| IpAddr::V4(*p)));
    for ip in rest {
        if out.len() >= MAX_NAMESERVERS {
            break;
        }
        let op = operator(ip);
        if !operators.contains(&op) {
            operators.push(op);
            out.push(ip);
        }
    }
    out.iter().map(|ip| ip.to_string()).collect()
}

/// Writes `/etc/resolv.conf` with [`resolv_conf_servers`] of `dns`; returns the servers it names.
pub fn write_resolv_conf(dns: &[String]) -> Vec<String> {
    let servers = resolv_conf_servers(dns);
    let mut s = String::new();
    for d in &servers {
        s.push_str(&format!("nameserver {d}\n"));
    }
    s.push_str("options timeout:2 attempts:3\n");
    if let Err(e) =
        std::fs::create_dir_all("/etc").and_then(|()| std::fs::write("/etc/resolv.conf", s))
    {
        initwarn!("/etc/resolv.conf: {e}");
    } else {
        initlog!("resolv.conf: {}", servers.join(", "));
    }
    servers
}

/// A lease taken on `iface`: logged and applied, and its resolvers used when none are named.
fn take_lease(
    iface: &str,
    lease: Lease,
    resolvers: &mut Vec<String>,
    leases: &mut Vec<(String, Lease)>,
) {
    initlog!(
        "{iface}: dhcp {}/{} via {:?}",
        lease.addr,
        prefix_of_mask(lease.mask),
        lease.router
    );
    if let Err(e) = apply_lease(iface, &lease) {
        initwarn!("{iface}: apply lease: {e}");
    }
    if resolvers.is_empty() {
        *resolvers = lease.dns.iter().map(|d| d.to_string()).collect();
    }
    leases.push((iface.to_string(), lease));
}

/// Configures every `[[net]]` of node.toml. With none (Hetzner Cloud, QEMU), it tries DHCP on up to
/// [`DHCP_TRIES`] interfaces in [`dhcp_order`] until one answers. Returns the DNS servers in use and
/// the leases, for renewal.
pub fn configure(nets: &[Net], dns: &[String]) -> (Vec<String>, Vec<(String, Lease)>) {
    let mut resolvers: Vec<String> = dns.to_vec();
    let mut leases = Vec::new();
    if let Err(e) = link_up("lo") {
        initwarn!("lo: up: {e}");
    }
    if nets.is_empty() {
        // No [[net]] (Hetzner Cloud, QEMU): DHCP on the interfaces in order until one answers.
        let candidates = interfaces();
        for c in &candidates {
            if let Err(e) = link_up(c) {
                initwarn!("{c}: up: {e}");
            }
        }
        let order = dhcp_order(
            candidates
                .into_iter()
                .map(|i| {
                    let (physical, carrier) = physical_and_carrier(&i);
                    (i, physical, carrier)
                })
                .collect(),
        );
        if order.is_empty() {
            initwarn!("no network interface but lo: no network, no metadata service");
        }
        for (k, iface) in order.iter().take(DHCP_TRIES).enumerate() {
            let wait = Duration::from_secs(if k == 0 { 60 } else { 15 });
            match dhcp(iface, wait) {
                Ok(lease) => {
                    take_lease(iface, lease, &mut resolvers, &mut leases);
                    break;
                }
                Err(e) => initwarn!("{iface}: {e}"),
            }
        }
    }
    for n in nets {
        if let Err(e) = link_up(&n.iface) {
            initwarn!("{}: up: {e}", n.iface);
            continue;
        }
        if n.dhcp {
            match dhcp(&n.iface, Duration::from_secs(60)) {
                Ok(lease) => take_lease(&n.iface, lease, &mut resolvers, &mut leases),
                Err(e) => initwarn!("{}: {e}", n.iface),
            }
        }
        for a in &n.addr {
            let set = match parse::static_addr(a) {
                Ok((std::net::IpAddr::V4(v4), prefix)) => {
                    set_addr4(&n.iface, v4, prefix).map(|()| format!("{v4}/{prefix}"))
                }
                Ok((std::net::IpAddr::V6(v6), prefix)) => {
                    set_addr6(&n.iface, v6, prefix).map(|()| format!("{v6}/{prefix}"))
                }
                Err(why) => {
                    initwarn!("{}: node.toml addr {why}; skipped", n.iface);
                    continue;
                }
            };
            match set {
                Ok(what) => initlog!("{}: {what}", n.iface),
                Err(e) => initwarn!("{}: {a}: {e}", n.iface),
            }
        }
        for (what, g) in [("gateway4", &n.gateway4), ("gateway6", &n.gateway6)] {
            if let Some(g) = g
                .as_deref()
                .filter(|g| g.parse::<std::net::IpAddr>().is_err())
            {
                initwarn!(
                    "{}: node.toml {what} {g:?} is not an address; no default route",
                    n.iface
                );
            }
        }
        if let Some(gw) = n
            .gateway4
            .as_deref()
            .and_then(|g| g.parse::<Ipv4Addr>().ok())
        {
            if let Err(e) = default_route4(&n.iface, gw, true) {
                initwarn!("{}: default route via {gw}: {e}", n.iface);
            }
        }
        if let Some(gw) = n
            .gateway6
            .as_deref()
            .and_then(|g| g.parse::<Ipv6Addr>().ok())
        {
            if let Err(e) = default_route6(&n.iface, gw) {
                initwarn!("{}: default route via {gw}: {e}", n.iface);
            }
        }
    }
    let resolvers = write_resolv_conf(&resolvers);
    (resolvers, leases)
}

/// Takes a renewed lease. The address is applied when it changed (an error is logged), and
/// resolv.conf is rewritten when node.toml names no resolvers and the lease's changed.
fn take_renewal(iface: &str, held: &mut Lease, new: Lease, node_dns: &[String]) {
    if new.addr != held.addr || new.mask != held.mask {
        initlog!("{iface}: new address {} (was {})", new.addr, held.addr);
        if let Err(e) = apply_lease(iface, &new) {
            initwarn!("{iface}: apply the renewed lease: {e}");
        }
    }
    if node_dns.is_empty() && !new.dns.is_empty() && new.dns != held.dns {
        let servers: Vec<String> = new.dns.iter().map(|d| d.to_string()).collect();
        initlog!("{iface}: the lease names other resolvers now");
        write_resolv_conf(&servers);
    }
    *held = new;
}

/// Renews the leases as RFC 2131 §4.4.5 says: at T1 a REQUEST to the lease's server, from T2 the
/// REQUEST broadcast, and after the lease ran out (or a NAK) a new DISCOVER. A failed try is
/// repeated after half the time left (60 s at least). The current address stays while a renewal
/// fails. `node_dns` are node.toml's resolvers; when there are none, a new lease's resolvers are
/// written to resolv.conf.
pub fn renewal_thread(leases: Vec<(String, Lease)>, node_dns: Vec<String>) {
    if leases.is_empty() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("dhcp-renew".into())
        .spawn(move || {
            // (interface, lease, held since, no try before this)
            let mut held: Vec<(String, Lease, Instant, Option<Instant>)> = leases
                .into_iter()
                .map(|(i, l)| (i, l, Instant::now(), None))
                .collect();
            loop {
                let mut wait = 3_600u64;
                for (iface, lease, since, not_before) in held.iter_mut() {
                    if let Some(t) = *not_before {
                        let left = t.saturating_duration_since(Instant::now()).as_secs();
                        if left > 0 {
                            wait = wait.min(left);
                            continue;
                        }
                    }
                    let elapsed = since.elapsed().as_secs();
                    let step = renew_step(elapsed, lease.lease_secs, lease.server.is_some());
                    let result = match step {
                        RenewStep::Wait(secs) => {
                            wait = wait.min(secs);
                            continue;
                        }
                        RenewStep::Renew => renew_on(iface, lease, lease.server),
                        RenewStep::Rebind => renew_on(iface, lease, None),
                        RenewStep::Discover => dhcp(iface, Duration::from_secs(30)).map(Renewed::Ack),
                    };
                    let result = match result {
                        Ok(Renewed::Nak) => {
                            initwarn!("{iface}: the DHCP server took the lease back (NAK); asking for a new one");
                            dhcp(iface, Duration::from_secs(30)).map(Renewed::Ack)
                        }
                        other => other,
                    };
                    match result {
                        Ok(Renewed::Ack(new)) => {
                            take_renewal(iface, lease, new, &node_dns);
                            *since = Instant::now();
                            *not_before = None;
                            if let RenewStep::Wait(secs) =
                                renew_step(0, lease.lease_secs, lease.server.is_some())
                            {
                                wait = wait.min(secs);
                            }
                        }
                        Ok(Renewed::Nak) => {}
                        Err(e) => {
                            let retry = renew_retry_secs(step, elapsed, lease.lease_secs);
                            initwarn!("{iface}: dhcp renewal: {e}; the address stays, next try in {retry} s");
                            *not_before = Some(Instant::now() + Duration::from_secs(retry));
                            wait = wait.min(retry);
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(wait.clamp(10, 86_400)));
            }
        });
    if let Err(e) = spawned {
        initwarn!("dhcp-renew: no thread ({e}): the DHCP leases are not renewed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn resolv_conf_names_three_operators_so_one_outage_leaves_two() {
        let mixed = s(&["185.12.64.1", "9.9.9.9", "1.1.1.1"]);
        assert_eq!(
            resolv_conf_servers(&s(&["185.12.64.1", "185.12.64.2"])),
            mixed
        );
        assert_eq!(resolv_conf_servers(&mixed), mixed);
        assert_eq!(
            resolv_conf_servers(&[]),
            mixed,
            "nothing named: Hetzner's resolver first"
        );
        // a DHCP lease's resolver (QEMU's) first
        assert_eq!(
            resolv_conf_servers(&s(&["10.0.2.3"])),
            s(&["10.0.2.3", "9.9.9.9", "1.1.1.1"])
        );
        // one operator's three servers count as one operator
        assert_eq!(
            resolv_conf_servers(&s(&["10.1.1.1", "10.1.1.2", "10.1.1.3"])),
            s(&["10.1.1.1", "9.9.9.9", "1.1.1.1"])
        );
        // two operators named: both kept, Quad9 third
        assert_eq!(
            resolv_conf_servers(&s(&["185.12.64.1", "8.8.8.8"])),
            s(&["185.12.64.1", "8.8.8.8", "9.9.9.9"])
        );
    }

    #[test]
    fn resolv_conf_leaves_out_what_musl_cannot_read() {
        assert_eq!(
            resolv_conf_servers(&s(&[
                "127.0.0.1:5353",
                "tls://9.9.9.9#dns.quad9.net",
                "8.8.8.8"
            ])),
            s(&["8.8.8.8", "9.9.9.9", "1.1.1.1"])
        );
    }
}
