//! Brings up the network with nothing but system calls: interfaces up, DHCP (a small client over a
//! UDP socket), static addresses with on-link gateways (a dedicated server's point-to-point /32 setup), IPv6,
//! routes through `ioctl`, and `/etc/resolv.conf`. The image has no `ip` tool and no DHCP daemon.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use azlin_proto::node_json::{Dhcp, Mac, NodeJson};
use azlin_proto::node_toml::Net;
use rustix::io::Errno;

use super::parse;
use crate::util::sys_raw::{self, Ifreq, IfreqOp, Inet4Ioctl, Inet6Ioctl};
use crate::{initlog, initwarn};

pub use super::parse::Lease;

/// The kernel's list of network interfaces: a directory per interface.
pub(crate) const NET_CLASS: &str = "/sys/class/net";

pub fn interfaces() -> Vec<String> {
    std::fs::read_dir(NET_CLASS)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n != "lo" && !n.starts_with("sit") && !n.starts_with("dummy"))
                .collect()
        })
        .unwrap_or_default()
}

/// The interfaces of `nets` (node.toml's `[[net]]`) that get a static IPv6 address: they take
/// their IPv6 from node.toml and not from a router advertisement, which is switched off on them
/// (REVIEW28 B7-13, X-DELTA-NODE-DATA-26). An interface without one - a virtual server's, whose IPv6
/// comes from the advertisement alone - keeps it.
pub fn static_ipv6_interfaces(nets: &[Net]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in nets {
        let v6 = n
            .addr
            .iter()
            .any(|a| matches!(parse::static_addr(a), Ok((IpAddr::V6(_), _))));
        if v6 && !out.contains(&n.iface) {
            out.push(n.iface.clone());
        }
    }
    out
}

pub fn link_up(iface: &str) -> io::Result<()> {
    let s = Inet4Ioctl::open()?;
    let mut req = Ifreq::new(iface);
    s.ifreq(IfreqOp::GetFlags, &mut req)?;
    req.set_flags(req.flags() | sys_raw::IFF_UP | sys_raw::IFF_RUNNING);
    s.ifreq(IfreqOp::SetFlags, &mut req)
}

/// Whether `iface` is known to be down: its flags read and IFF_UP is not among them. A flags file
/// that does not read says nothing, and a link that may be up is taken for up (X-DELTA-NODE-INIT-23:
/// a link that is up has heard router advertisements already).
pub fn link_known_down(iface: &str) -> bool {
    link_known_down_in(std::path::Path::new(NET_CLASS), iface)
}

/// [`link_known_down`] from the net class `class` (a fake tree in the tests). The sysfs file holds
/// the flags as hex with a `0x`, one line (`0x1003`), and is read by its line, not its size.
pub(crate) fn link_known_down_in(class: &std::path::Path, iface: &str) -> bool {
    let Ok(line) =
        crate::util::safe_fs::read_attr_line(&class.join(iface).join("flags"), IFINDEX_LINE_MAX)
    else {
        return false;
    };
    i64::from_str_radix(line.trim().trim_start_matches("0x"), 16)
        .is_ok_and(|flags| flags & i64::from(sys_raw::IFF_UP) == 0)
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
    let s = Inet4Ioctl::open()?;
    let mut req = Ifreq::new(iface);
    req.set_addr4(addr);
    s.ifreq(IfreqOp::SetAddr, &mut req)?;
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix.min(32))
    };
    let mut req = Ifreq::new(iface);
    req.set_addr4(Ipv4Addr::from(mask));
    s.ifreq(IfreqOp::SetNetmask, &mut req)
}

/// Adds the default route via `gw`. With `onlink` it first adds a host route to the gateway through
/// the interface, because the gateway lies outside the node's /32. A route that exists is fine.
pub fn default_route4(iface: &str, gw: Ipv4Addr, onlink: bool) -> io::Result<()> {
    let s = Inet4Ioctl::open()?;
    let dev = std::ffi::CString::new(iface)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "iface"))?;
    if onlink {
        let host = s.add_route(
            gw,
            Ipv4Addr::BROADCAST,
            None,
            &dev,
            sys_raw::RTF_UP | sys_raw::RTF_HOST,
        );
        match host {
            Ok(()) => {}
            Err(e) if exists(&e) => {}
            Err(e) => return Err(e),
        }
    }
    let def = s.add_route(
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::UNSPECIFIED,
        Some(gw),
        &dev,
        sys_raw::RTF_UP | sys_raw::RTF_GATEWAY,
    );
    match def {
        Err(e) if exists(&e) => Ok(()),
        r => r,
    }
}

/// EEXIST: the route is there already, which is what the caller wanted.
fn exists(e: &io::Error) -> bool {
    Errno::from_io_error(e) == Some(Errno::EXIST)
}

/// The most a one-line attribute of an interface is read for (its `ifindex`, its `flags`): its
/// digits and the newline.
const IFINDEX_LINE_MAX: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::new(32);

/// The index of the interface `iface`.
pub(crate) fn ifindex(iface: &str) -> io::Result<i32> {
    ifindex_in(std::path::Path::new(NET_CLASS), iface)
}

/// [`ifindex`] from the net class `class` (a fake tree in the tests). The file is read by its line
/// and not by its size: sysfs says every text attribute is a page (4096 bytes) long, and a reader
/// that refused a file over its cap refused every `ifindex` there is (X-DELTA-NODE-INIT-1's
/// sibling: the VLAN's bring-up could never find its uplink). A file that is missing is `NotFound`.
pub(crate) fn ifindex_in(class: &std::path::Path, iface: &str) -> io::Result<i32> {
    let path = class.join(iface).join("ifindex");
    let line = crate::util::safe_fs::read_attr_line(&path, IFINDEX_LINE_MAX)?;
    line.trim().parse().map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {line:?} is no index ({e})", path.display()),
        )
    })
}

pub fn set_addr6(iface: &str, addr: Ipv6Addr, prefix: u8) -> io::Result<()> {
    let s = Inet6Ioctl::open()?;
    s.add_addr(addr, prefix, ifindex(iface)?)
}

/// Adds the IPv6 default route via `gw` (on a dedicated server usually the link-local `fe80::1`), with
/// metric 1024, the kernel's default for IPv6.
pub fn default_route6(iface: &str, gw: Ipv6Addr) -> io::Result<()> {
    let s = Inet6Ioctl::open()?;
    let flags = u32::from(sys_raw::RTF_UP | sys_raw::RTF_GATEWAY);
    match s.add_default_route(gw, 1024, flags, ifindex(iface)?) {
        Err(e) if exists(&e) => Ok(()),
        r => r,
    }
}

// ---- DHCP (RFC 2131), the minimum a node needs: DISCOVER / REQUEST, options 1, 3, 6, 51, 54 -----
// The packets are built and parsed in init/parse.rs (pure, property-tested, fuzzed).

/// Binds `sock` to `iface` (SO_BINDTODEVICE), so the broadcast goes out on that interface and only
/// its replies come back, even before it has an address.
fn bind_to_device(sock: &UdpSocket, iface: &str) -> io::Result<()> {
    use std::os::fd::AsFd;
    let name = std::ffi::CString::new(iface)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "iface"))?;
    sys_raw::bind_to_device(sock.as_fd(), &name)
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
pub(crate) struct Udp {
    sock: UdpSocket,
    /// Where a broadcast goes: `255.255.255.255:67`.
    broadcast: SocketAddrV4,
    /// The port of a server a request is sent to: 67.
    server_port: u16,
}

impl Udp {
    /// The link on `sock`, the socket of port 68: the broadcast goes to port 67.
    fn on(sock: UdpSocket) -> Udp {
        Udp {
            sock,
            broadcast: SocketAddrV4::new(Ipv4Addr::BROADCAST, 67),
            server_port: 67,
        }
    }

    /// The link on `sock` to a server at `server`, which stands for the broadcast address as well
    /// (a test's socket pair; the server is at its own port, so a request to the server named in
    /// the lease goes to that port too).
    #[cfg(test)]
    pub(crate) fn toward(sock: UdpSocket, server: SocketAddrV4) -> Udp {
        Udp {
            sock,
            broadcast: server,
            server_port: server.port(),
        }
    }
}

impl DhcpLink for Udp {
    fn send(&mut self, pkt: &[u8]) -> io::Result<()> {
        self.sock.send_to(pkt, self.broadcast).map(|_| ())
    }
    fn send_to(&mut self, pkt: &[u8], to: Ipv4Addr) -> io::Result<()> {
        self.sock
            .send_to(pkt, SocketAddrV4::new(to, self.server_port))
            .map(|_| ())
    }
    fn recv(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize> {
        self.sock
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))?;
        self.sock.recv_from(buf).map(|(n, _)| n)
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

/// What the renewal thread does for a lease held `elapsed` seconds of `lease` (RFC 2131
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

/// The step for a lease held `elapsed` seconds of `lease`.
pub fn renew_step(elapsed: u64, lease: azlin_proto::units::Secs, has_server: bool) -> RenewStep {
    let lease = lease.get();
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
pub fn renew_retry_secs(
    step: RenewStep,
    elapsed: u64,
    lease: azlin_proto::units::Secs,
) -> azlin_proto::units::Secs {
    let lease = lease.get();
    let until = match step {
        RenewStep::Renew => lease.saturating_mul(7) / 8,
        _ => lease,
    };
    azlin_proto::units::Secs::new((until.saturating_sub(elapsed) / 2).max(60))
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
        &mut Udp::on(sock),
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
    exchange(&mut Udp::on(sock), mac, xid, deadline)
}

/// The interfaces DHCP is tried on when node.toml names none, in order: (name, physical, carrier).
pub fn dhcp_order(mut ifaces: Vec<(String, bool, bool)>) -> Vec<String> {
    ifaces.sort_by_key(|(name, physical, carrier)| (!*carrier, !*physical, name.clone()));
    ifaces.into_iter().map(|(n, _, _)| n).collect()
}

/// Whether `iface` is a device (not a bridge, veth or tunnel) and whether it has a carrier now.
fn physical_and_carrier(iface: &str) -> (bool, bool) {
    physical_and_carrier_in(std::path::Path::new("/sys/class/net"), iface)
}

/// [`physical_and_carrier`] over the interface class directory `class` (`/sys/class/net`).
fn physical_and_carrier_in(class: &std::path::Path, iface: &str) -> (bool, bool) {
    let base = class.join(iface);
    // A stat that FAILS is no "virtual": only DHCP_TRIES interfaces are tried, in this order, and a physical NIC read as virtual
    // and pushed past them would leave the node without a network at boot (X-ARCH30-3A-17).
    // policy: an interface that could not be looked at stays among the first tries (a wrong guess costs a DHCP wait on a bridge)
    let physical = crate::util::present::present(&base.join("device")).unwrap_or(true);
    let carrier = std::fs::read_to_string(base.join("carrier"))
        .map(|c| c.trim() == "1")
        .unwrap_or(false);
    (physical, carrier)
}

/// At most this many interfaces are tried with DHCP when node.toml names none.
const DHCP_TRIES: usize = 4;

#[cfg(test)]
mod dhcp_tests {
    use super::*;
    use azlin_proto::units::Secs;

    /// X-DELTA-NODE-INIT-22: an interface that got no lease asked once, for 60 s, and nothing asked
    /// again (the renewal thread returned at once for an empty list of leases): a DHCP server or a
    /// switch port that was ready after the first try left the node dark for good. The renewal
    /// thread asks each such interface again every [`DHCP_RETRY`], one at a time; the one that gets a
    /// lease asks no more, and a try that fails waits another minute.
    #[test]
    fn x_delta_node_init_22_an_interface_without_a_lease_asks_again_every_minute() {
        let t0 = Instant::now();
        let mut w = Wanting::new(vec!["eth0".into(), "eth1".into()], t0);
        assert!(!w.is_empty());
        assert_eq!(w.due(t0), None, "the first retry is a minute away");
        assert_eq!(w.due(t0 + DHCP_RETRY - Duration::from_secs(1)), None);
        assert_eq!(w.next_in(t0), Some(DHCP_RETRY));
        let at = t0 + DHCP_RETRY;
        assert_eq!(
            w.due(at).as_deref(),
            Some("eth0"),
            "in the order they were tried"
        );
        // the try fails: eth0 waits another minute, eth1 is due now
        assert_eq!(w.failed("eth0", at), 1);
        assert_eq!(w.due(at).as_deref(), Some("eth1"));
        assert_eq!(w.failed("eth1", at), 1);
        assert_eq!(w.due(at), None);
        assert_eq!(w.next_in(at), Some(DHCP_RETRY));
        assert_eq!(
            w.failed("eth0", at + DHCP_RETRY),
            2,
            "the tries are counted"
        );
        // eth1 got its lease: it asks no more, and eth0 still does
        w.got("eth1");
        assert_eq!(w.due(at + 2 * DHCP_RETRY).as_deref(), Some("eth0"));
        w.got("eth0");
        assert!(w.is_empty());
        assert_eq!(w.next_in(at), None);
        assert_eq!(w.due(at + 10 * DHCP_RETRY), None);
        assert_eq!(
            w.failed("eth9", at),
            0,
            "an interface that was never wanted"
        );
        // nobody wanting a lease and no lease held: the thread has nothing to do
        assert!(Wanting::default().is_empty());
    }

    /// REVIEW28 X-DELTA-NODE-DATA-26: the interfaces that take their IPv6 from node.toml are the ones
    /// with a static IPv6 address; a DHCP interface, one with IPv4 addresses only, and a virtual
    /// server's whose IPv6 is the advertisement alone are not (router advertisements stay on them).
    #[test]
    fn x_delta_node_data_26_only_an_interface_with_a_static_ipv6_address_loses_router_advertisements(
    ) {
        let net = |iface: &str, dhcp: bool, addr: &[&str]| Net {
            iface: iface.to_string(),
            dhcp,
            addr: addr.iter().map(|a| a.to_string()).collect(),
            gateway4: None,
            gateway6: None,
        };
        let nets = [
            net("eth0", false, &["203.0.113.10/32", "2a01:4f8::2/64"]),
            net("eth1", true, &[]),
            net("eth2", false, &["203.0.113.11/32"]),
            net("eth0", false, &["2a01:4f8::3/64"]),
            net("eth3", false, &["not an address", "fe80::1/64"]),
        ];
        assert_eq!(static_ipv6_interfaces(&nets), ["eth0", "eth3"]);
        assert!(static_ipv6_interfaces(&[]).is_empty());
    }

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
                return Err(Errno::NETDOWN.into());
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
        assert_eq!(
            renew_step(0, Secs::new(86_400), true),
            RenewStep::Wait(43_200)
        );
        assert_eq!(
            renew_step(43_199, Secs::new(86_400), true),
            RenewStep::Wait(1)
        );
        assert_eq!(
            renew_step(43_200, Secs::new(86_400), true),
            RenewStep::Renew
        );
        assert_eq!(
            renew_step(75_599, Secs::new(86_400), true),
            RenewStep::Renew
        );
        assert_eq!(
            renew_step(75_600, Secs::new(86_400), true),
            RenewStep::Rebind
        );
        assert_eq!(
            renew_step(86_400, Secs::new(86_400), true),
            RenewStep::Discover
        );
        assert_eq!(
            renew_step(43_200, Secs::new(86_400), false),
            RenewStep::Rebind,
            "no server named in the lease: nobody to ask directly"
        );
        assert_eq!(
            renew_step(0, Secs::new(0), true),
            RenewStep::Discover,
            "a zero lease"
        );
        assert_eq!(
            renew_step(0, Secs::new(30), true),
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
            lease: azlin_proto::units::Secs::new(86_400),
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
        let r = renew_exchange(
            &mut link,
            [2, 0, 0, 0, 0, 1],
            &lease,
            lease.server,
            9,
            deadline,
        );
        assert!(
            matches!(r, Ok(Renewed::Ack(l)) if l.addr == lease.addr),
            "{:?}",
            link.sent.len()
        );
        assert_eq!(
            link.unicast,
            vec![Ipv4Addr::new(10, 0, 2, 2)],
            "unicast to the lease's server"
        );
        let req = &link.sent[0];
        assert_eq!(&req[12..16], &[10, 0, 2, 15], "ciaddr: the address held");
        assert_eq!(
            req[10] & 0x80,
            0,
            "no broadcast flag: the answer comes to ciaddr"
        );
        let opts = &req[240..];
        assert!(
            !opts.windows(2).any(|w| w == [50, 4]),
            "no requested address while renewing"
        );
        assert!(
            !opts.windows(2).any(|w| w == [54, 4]),
            "no server identifier while renewing"
        );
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
        let r = renew_exchange(
            &mut link,
            [2, 0, 0, 0, 0, 1],
            &lease,
            lease.server,
            9,
            deadline,
        );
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

/// Whether the route through the lease's router `gw` needs a route to the router itself first: the
/// router lies outside the subnet the lease's mask gives the node's address. That is the shape of a
/// cloud server's lease - a /32 (mask 255.255.255.255) with a router in the provider's own network -
/// and the kernel refuses a default route through a gateway that no connected route covers
/// (`fib_check_nh_v4_gw`: ENETUNREACH, "Nexthop has invalid gateway"), so the node had an address and
/// no way out (X-DELTA-NODE-INIT-4). The static path always adds the host route
/// ([`default_route4`] with `onlink`); a lease whose router the mask covers needs none.
pub fn needs_host_route(lease: &Lease, gw: Ipv4Addr) -> bool {
    let mask = u32::from(lease.mask);
    (u32::from(lease.addr) & mask) != (u32::from(gw) & mask)
}

/// What applying a lease asks of the kernel: the real one ([`KernelStack`]), a recorder in the tests.
trait LeaseTarget {
    fn set_addr4(&mut self, iface: &str, addr: Ipv4Addr, prefix: u8) -> io::Result<()>;
    fn default_route4(&mut self, iface: &str, gw: Ipv4Addr, onlink: bool) -> io::Result<()>;
}

/// The kernel's interface ioctls ([`set_addr4`], [`default_route4`]).
struct KernelStack;

impl LeaseTarget for KernelStack {
    fn set_addr4(&mut self, iface: &str, addr: Ipv4Addr, prefix: u8) -> io::Result<()> {
        set_addr4(iface, addr, prefix)
    }
    fn default_route4(&mut self, iface: &str, gw: Ipv4Addr, onlink: bool) -> io::Result<()> {
        default_route4(iface, gw, onlink)
    }
}

pub fn apply_lease(iface: &str, lease: &Lease) -> io::Result<()> {
    apply_lease_to(&mut KernelStack, iface, lease)
}

/// [`apply_lease`] on `target`: the address with the lease's mask, then the default route via the
/// router, with the route to the router first where the lease's subnet does not cover it
/// ([`needs_host_route`]).
fn apply_lease_to(target: &mut dyn LeaseTarget, iface: &str, lease: &Lease) -> io::Result<()> {
    target.set_addr4(iface, lease.addr, prefix_of_mask(lease.mask))?;
    if let Some(gw) = lease.router {
        target.default_route4(iface, gw, needs_host_route(lease, gw))?;
    }
    Ok(())
}

/// The resolver `/etc/resolv.conf` starts with when node.toml and the DHCP lease name none:
/// Google's public one (Quad9 and Cloudflare follow it; a provider's own resolver goes in
/// node.toml's `dns`).
const DEFAULT_RESOLVER: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);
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
    // replaced whole: the resolver reads it at any moment
    if let Err(e) = crate::util::durable::DurableFile::new("/etc/resolv.conf")
        .replace_creating_dirs(s.as_bytes())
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

/// What configuring the interfaces came to.
#[derive(Debug, Default, Clone)]
pub struct Configured {
    /// The DNS servers in use.
    pub resolvers: Vec<String>,
    /// The leases taken, for renewal.
    pub leases: Vec<(String, Lease)>,
    /// The interfaces that wanted a DHCP lease and got none: the renewal thread asks them again
    /// ([`Wanting`]). A DHCP server or a switch port that was ready only after the first try left a
    /// node dark for good: the one try was 60 s, and nothing asked again (X-DELTA-NODE-INIT-22).
    pub wanting: Vec<String>,
}

/// Configures every `[[net]]` of node.toml. With none (a cloud's virtual server, QEMU), it tries DHCP on up to
/// [`DHCP_TRIES`] interfaces in [`dhcp_order`] until one answers. Returns the DNS servers in use,
/// the leases, for renewal, and the interfaces that got none.
pub fn configure(nets: &[Net], dns: &[String]) -> Configured {
    let mut resolvers: Vec<String> = dns.to_vec();
    let mut leases = Vec::new();
    let mut wanting = Vec::new();
    if let Err(e) = link_up("lo") {
        initwarn!("lo: up: {e}");
    }
    if nets.is_empty() {
        // No [[net]] (a cloud's virtual server, QEMU): DHCP on the interfaces in order until one answers.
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
        // none answered: every one tried asks again later
        if leases.is_empty() {
            wanting.extend(order.iter().take(DHCP_TRIES).cloned());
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
                Err(e) => {
                    initwarn!("{}: {e}", n.iface);
                    wanting.push(n.iface.clone());
                }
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
    Configured {
        resolvers,
        leases,
        wanting,
    }
}

/// Configures the network of a server that has only its first settings ([`NodeJson`]). They name a card by the number
/// that is built into it, and [`configure`] wants the name that the kernel gave it.
///
/// When none of the cards is in the server, it asks the network for an address, like settings without cards: a server
/// that nobody reaches cannot say what is wrong with it.
pub fn configure_given(node: &NodeJson) -> Configured {
    let here: Vec<(Mac, String)> = interfaces()
        .into_iter()
        .filter_map(|name| {
            let path = std::path::Path::new(NET_CLASS).join(&name).join("address");
            let number = std::fs::read_to_string(path).ok()?;
            Some((Mac::try_from(number.trim().to_string()).ok()?, name))
        })
        .collect();
    let dns: Vec<String> = node.dns.iter().map(ToString::to_string).collect();
    configure(&nets_given(node, &here), &dns)
}

/// The cards of the settings, by the names of the cards that are `here`.
fn nets_given(node: &NodeJson, here: &[(Mac, String)]) -> Vec<Net> {
    let mut nets = Vec::new();
    for card in &node.net {
        let Some((_, name)) = here.iter().find(|(number, _)| *number == card.card) else {
            initwarn!(
                "the network card {} of the settings is not in this server",
                card.card
            );
            continue;
        };
        let router = |is_v4: bool| {
            let mut routers = card.fixed.iter().filter_map(|fixed| fixed.gw);
            routers
                .find(|gw| gw.is_ipv4() == is_v4)
                .map(|gw| gw.to_string())
        };
        nets.push(Net {
            iface: name.clone(),
            dhcp: card.dhcp == Dhcp::On,
            addr: card
                .fixed
                .iter()
                .map(|fixed| String::from(fixed.addr))
                .collect(),
            gateway4: router(true),
            gateway6: router(false),
        });
    }
    nets
}

/// How long an interface that has no lease waits after a failed try before it asks again.
pub const DHCP_RETRY: Duration = Duration::from_secs(60);

/// The interfaces that want a DHCP lease and have none, each with when it asks next: one at a time,
/// every [`DHCP_RETRY`] after a try that failed (the renewal thread's loop asks [`Wanting::due`]).
#[derive(Debug, Default)]
pub struct Wanting {
    /// (interface, no try before this, the tries that failed so far)
    ifaces: Vec<(String, Instant, u32)>,
}

impl Wanting {
    /// `ifaces` asked for a lease at `now` and got none: the first retry is [`DHCP_RETRY`] away.
    pub fn new(ifaces: Vec<String>, now: Instant) -> Wanting {
        Wanting {
            ifaces: ifaces
                .into_iter()
                .map(|i| (i, now + DHCP_RETRY, 0))
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ifaces.is_empty()
    }

    /// An interface that is due for a try at `now`.
    pub fn due(&self, now: Instant) -> Option<String> {
        self.ifaces
            .iter()
            .find(|(_, at, _)| now >= *at)
            .map(|(i, _, _)| i.clone())
    }

    /// The try on `iface` failed at `now`: how many have failed on it.
    pub fn failed(&mut self, iface: &str, now: Instant) -> u32 {
        match self.ifaces.iter_mut().find(|(i, _, _)| i == iface) {
            Some((_, at, tries)) => {
                *at = now + DHCP_RETRY;
                *tries = tries.saturating_add(1);
                *tries
            }
            None => 0,
        }
    }

    /// `iface` has a lease: it asks no more.
    pub fn got(&mut self, iface: &str) {
        self.ifaces.retain(|(i, _, _)| i != iface);
    }

    /// How long until the next try is due; none when nobody wants a lease.
    pub fn next_in(&self, now: Instant) -> Option<Duration> {
        self.ifaces
            .iter()
            .map(|(_, at, _)| at.saturating_duration_since(now))
            .min()
    }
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
///
/// The interfaces in `wanting` (they asked for a lease at boot and got none) ask again every
/// [`DHCP_RETRY`]; the first lease one of them gets is applied like any other, and `after_lease`
/// is called once then (the settings that need an address, which the boot did not make while none
/// existed - X-DELTA-NODE-INIT-22).
pub fn renewal_thread(
    leases: Vec<(String, Lease)>,
    wanting: Vec<String>,
    node_dns: Vec<String>,
    after_lease: fn(),
) {
    if leases.is_empty() && wanting.is_empty() {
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
            let mut wanting = Wanting::new(wanting, Instant::now());
            let mut first_lease_pending = held.is_empty();
            loop {
                let mut wait = 3_600u64;
                // an interface without a lease asks again, one at a time
                if let Some(iface) = wanting.due(Instant::now()) {
                    match dhcp(&iface, Duration::from_secs(20)) {
                        Ok(lease) => {
                            wanting.got(&iface);
                            let mut resolvers = node_dns.clone();
                            let mut taken = Vec::new();
                            take_lease(&iface, lease, &mut resolvers, &mut taken);
                            if node_dns.is_empty() && !resolvers.is_empty() {
                                write_resolv_conf(&resolvers);
                            }
                            held.extend(taken.into_iter().map(|(i, l)| (i, l, Instant::now(), None)));
                            if std::mem::take(&mut first_lease_pending) {
                                after_lease();
                            }
                        }
                        Err(e) => {
                            let tries = wanting.failed(&iface, Instant::now());
                            // said at the first and then every tenth, not at every minute
                            if tries == 1 || tries.is_multiple_of(10) {
                                initwarn!(
                                    "{iface}: dhcp (try {tries} since the boot's): {e}; asked again every {} s",
                                    DHCP_RETRY.as_secs()
                                );
                            }
                        }
                    }
                }
                if let Some(next) = wanting.next_in(Instant::now()) {
                    wait = wait.min(next.as_secs());
                }
                for (iface, lease, since, not_before) in held.iter_mut() {
                    if let Some(t) = *not_before {
                        let left = t.saturating_duration_since(Instant::now()).as_secs();
                        if left > 0 {
                            wait = wait.min(left);
                            continue;
                        }
                    }
                    let elapsed = since.elapsed().as_secs();
                    let step = renew_step(elapsed, lease.lease, lease.server.is_some());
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
                                renew_step(0, lease.lease, lease.server.is_some())
                            {
                                wait = wait.min(secs);
                            }
                        }
                        Ok(Renewed::Nak) => {}
                        Err(e) => {
                            let retry = renew_retry_secs(step, elapsed, lease.lease).get();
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
            s(&["8.8.8.8", "9.9.9.9", "1.1.1.1"]),
            "nothing named: three public operators"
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

    /// X-DELTA-NODE-INIT-1 (the sibling in the VLAN code, and the IPv6 address path): the `ifindex` file
    /// of an interface is a sysfs text attribute, 4096 bytes long to `stat` and two bytes of text. The
    /// reader that refused a file over 32 bytes refused it. Through `ifindex_in`, which `ifindex` (and
    /// with it the VLAN's `Kernel::index` and `set_addr6`) calls, on a file of that shape.
    /// X-DELTA-NODE-INIT-23: the interfaces a static IPv6 address sits on that are up already have
    /// heard advertisements, and their learned state is dropped; the flags say which. Read from a
    /// fake net class as sysfs shows it (`0x1003` is UP, BROADCAST and RUNNING: UP is bit 0), by the
    /// line and not the size. A link that is down is known down; a flags file that is missing or
    /// holds no number says nothing and the link is taken for up.
    #[test]
    fn x_delta_node_init_23_a_link_that_is_up_is_told_from_one_that_is_down() {
        let class = tempfile::tempdir().unwrap();
        for (iface, flags) in [
            ("eth0", Some("0x1003\n")),
            ("eth1", Some("0x1002\n")),
            ("eth2", Some("0x0\n")),
            ("eth3", Some("not a number\n")),
            ("eth4", None),
        ] {
            std::fs::create_dir_all(class.path().join(iface)).unwrap();
            if let Some(flags) = flags {
                std::fs::write(class.path().join(iface).join("flags"), flags).unwrap();
            }
        }
        let down = |i: &str| link_known_down_in(class.path(), i);
        assert!(!down("eth0"), "UP is set");
        assert!(down("eth1"), "BROADCAST and RUNNING but not UP");
        assert!(down("eth2"), "no flags at all");
        assert!(!down("eth3"), "no number: unknown, taken for up");
        assert!(!down("eth4"), "no flags file: unknown, taken for up");
        assert!(
            !down("nonesuch"),
            "no such interface: unknown, taken for up"
        );
    }

    #[test]
    fn x_delta_node_init_1_the_ifindex_of_an_interface_is_read_though_stat_says_a_page() {
        let class = tempfile::tempdir().unwrap();
        let dir = class.path().join("eth0");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("ifindex");
        std::fs::write(&file, "2\n").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_len(4096)
            .unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().len(), 4096, "the premise");
        assert_eq!(ifindex_in(class.path(), "eth0").unwrap(), 2);
        let missing = ifindex_in(class.path(), "eth9").unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        std::fs::write(&file, "two\n").unwrap();
        let bad = ifindex_in(class.path(), "eth0").unwrap_err();
        assert_eq!(bad.kind(), io::ErrorKind::InvalidData, "{bad}");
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

    /// A lease for the tests: `addr`/`mask` with `router`.
    fn lease_of(addr: [u8; 4], mask: [u8; 4], router: Option<[u8; 4]>) -> Lease {
        Lease {
            addr: Ipv4Addr::from(addr),
            mask: Ipv4Addr::from(mask),
            router: router.map(Ipv4Addr::from),
            dns: vec![],
            server: router.map(Ipv4Addr::from),
            lease: azlin_proto::units::Secs::new(86_400),
        }
    }

    /// What `apply_lease_to` asked of the kernel, in order.
    #[derive(Default)]
    struct Recorded {
        calls: Vec<String>,
        /// The address ioctl fails.
        refuse_addr: bool,
    }

    impl LeaseTarget for Recorded {
        fn set_addr4(&mut self, iface: &str, addr: Ipv4Addr, prefix: u8) -> io::Result<()> {
            self.calls.push(format!("addr {iface} {addr}/{prefix}"));
            if self.refuse_addr {
                return Err(io::Error::other("refused"));
            }
            Ok(())
        }
        fn default_route4(&mut self, iface: &str, gw: Ipv4Addr, onlink: bool) -> io::Result<()> {
            self.calls
                .push(format!("default {iface} via {gw} onlink={onlink}"));
            Ok(())
        }
    }

    /// X-DELTA-NODE-INIT-4: a cloud server's lease is a /32 with a router in the provider's network.
    /// The default route through it is refused by the kernel unless a route to the router itself
    /// comes first (the static path always adds one); a lease whose subnet covers the router needs
    /// none. The decision, on the shapes there are.
    #[test]
    fn x_delta_node_init_4_a_router_outside_the_leased_subnet_needs_a_route_to_it_first() {
        let host = |l: &Lease, gw: [u8; 4]| needs_host_route(l, Ipv4Addr::from(gw));
        // the usual /24 with its router inside: none (QEMU's, a home network's)
        let lan = lease_of([10, 0, 2, 15], [255, 255, 255, 0], Some([10, 0, 2, 2]));
        assert!(!host(&lan, [10, 0, 2, 2]));
        // a /32 (the cloud server's lease) with the router elsewhere: the route to it first
        let cloud = lease_of(
            [65, 109, 7, 20],
            [255, 255, 255, 255],
            Some([172, 31, 1, 1]),
        );
        assert!(host(&cloud, [172, 31, 1, 1]));
        // a /30 with its router inside, and with a router outside it
        let p2p = lease_of([192, 0, 2, 5], [255, 255, 255, 252], Some([192, 0, 2, 6]));
        assert!(!host(&p2p, [192, 0, 2, 6]));
        assert!(host(&p2p, [192, 0, 2, 9]));
        // a /16 covers a router a /24 would not
        let wide = lease_of([10, 1, 2, 3], [255, 255, 0, 0], Some([10, 1, 200, 1]));
        assert!(!host(&wide, [10, 1, 200, 1]));
        assert!(host(&wide, [10, 2, 0, 1]));
    }

    /// X-DELTA-NODE-INIT-4, through `apply_lease_to`, the function `apply_lease` (init's DHCP path and
    /// the renewal) runs on the kernel: the lease of a cloud server gets the host route to its router
    /// before the default route through it; a lease with its router inside gets the plain route as
    /// before; no router, no route; and a refused address ends it before any route is tried.
    #[test]
    fn x_delta_node_init_4_a_32_lease_with_an_off_subnet_router_gets_its_host_route_first() {
        let mut k = Recorded::default();
        let cloud = lease_of(
            [65, 109, 7, 20],
            [255, 255, 255, 255],
            Some([172, 31, 1, 1]),
        );
        apply_lease_to(&mut k, "eth0", &cloud).unwrap();
        assert_eq!(
            k.calls,
            [
                "addr eth0 65.109.7.20/32",
                "default eth0 via 172.31.1.1 onlink=true"
            ]
        );
        let mut k = Recorded::default();
        let lan = lease_of([10, 0, 2, 15], [255, 255, 255, 0], Some([10, 0, 2, 2]));
        apply_lease_to(&mut k, "eth0", &lan).unwrap();
        assert_eq!(
            k.calls,
            [
                "addr eth0 10.0.2.15/24",
                "default eth0 via 10.0.2.2 onlink=false"
            ]
        );
        let mut k = Recorded::default();
        apply_lease_to(
            &mut k,
            "eth1",
            &lease_of([10, 0, 2, 15], [255, 255, 255, 0], None),
        )
        .unwrap();
        assert_eq!(k.calls, ["addr eth1 10.0.2.15/24"], "no router, no route");
        let mut k = Recorded {
            refuse_addr: true,
            ..Recorded::default()
        };
        assert!(apply_lease_to(&mut k, "eth0", &cloud).is_err());
        assert_eq!(k.calls.len(), 1, "no route after a refused address");
    }

    /// X-ARCH30-3A-17 (net.rs `physical_and_carrier`; Linux-only like `init/`): `device` was looked at with `Path::exists`, which
    /// reads a stat that FAILS as "virtual". With no `[[net]]` only `DHCP_TRIES` interfaces are asked, in the order this sorts
    /// them, so a physical NIC read as virtual could be pushed past them and the node left without a network at boot. An
    /// interface that could not be looked at now stays among the first tries (it reads as a device); one that has no `device`
    /// is virtual as before. `eth1` is a regular file here, so the stat of `eth1/device` fails with ENOTDIR (as root too). RED
    /// by reasoning: the old look answered `false` for it.
    #[test]
    fn x_arch30_3a_17_an_interface_whose_device_cannot_be_looked_at_is_kept_among_the_first_tries()
    {
        let class = tempfile::tempdir().unwrap();
        let eth0 = class.path().join("eth0");
        std::fs::create_dir_all(eth0.join("device")).unwrap();
        std::fs::write(eth0.join("carrier"), "1\n").unwrap();
        std::fs::create_dir(class.path().join("br0")).unwrap();
        std::fs::write(class.path().join("eth1"), b"x").unwrap();
        assert_eq!(physical_and_carrier_in(class.path(), "eth0"), (true, true));
        assert_eq!(physical_and_carrier_in(class.path(), "br0"), (false, false));
        assert_eq!(
            physical_and_carrier_in(class.path(), "eth1"),
            (true, false),
            "a stat that fails was read as 'virtual'"
        );
        assert_eq!(
            physical_and_carrier_in(class.path(), "gone0"),
            (false, false),
            "an interface that is not there is not a device"
        );
        // the order DHCP is asked in: a device with a carrier first, then the one that could not be looked at, then the bridge
        let order = dhcp_order(vec![
            ("br0".into(), false, false),
            ("eth1".into(), true, false),
            ("eth0".into(), true, true),
        ]);
        assert_eq!(order, ["eth0", "eth1", "br0"]);
    }
}

#[cfg(test)]
#[path = "net_given_test.rs"]
mod given_test;
