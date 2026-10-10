//! Network setup without a userspace stack beyond libc: interfaces up, DHCP (a small client over a UDP
//! socket), static addresses with on-link gateways (Hetzner's point-to-point /32 setup), IPv6, routes
//! through `ioctl`, and `/etc/resolv.conf`.

#![allow(unsafe_code, clippy::unnecessary_cast)]

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use azlin_proto::node_toml::Net;

use super::sys::{self, IoctlSock};
use crate::{initlog, initwarn};

pub struct Lease {
    pub addr: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub router: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub server: Option<Ipv4Addr>,
    pub lease_secs: u32,
}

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
    unsafe {
        req.ifr_ifru.ifru_flags |= (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
    }
    s.call(libc::SIOCSIFFLAGS as _, &mut req)
}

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

/// The default route; with `onlink`, a host route to the gateway through the interface first (the
/// gateway is outside the /32).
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

#[repr(C)]
struct In6Ifreq {
    addr: libc::in6_addr,
    prefixlen: u32,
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

#[repr(C)]
struct In6Rtmsg {
    dst: libc::in6_addr,
    src: libc::in6_addr,
    gateway: libc::in6_addr,
    flags: u32,
    metric: u32,
    info: libc::c_ulong,
    dst_len: u16,
    src_len: u16,
    ifindex: libc::c_int,
    window: libc::c_ulong,
    irtt: libc::c_ulong,
}

pub fn default_route6(iface: &str, gw: Ipv6Addr) -> io::Result<()> {
    let s = IoctlSock::new(libc::AF_INET6)?;
    let zero = libc::in6_addr { s6_addr: [0; 16] };
    let mut rt = In6Rtmsg {
        dst: zero,
        src: zero,
        gateway: libc::in6_addr {
            s6_addr: gw.octets(),
        },
        flags: (libc::RTF_UP | libc::RTF_GATEWAY) as u32,
        metric: 1024,
        info: 0,
        dst_len: 0,
        src_len: 0,
        ifindex: ifindex(iface)?,
        window: 0,
        irtt: 0,
    };
    match s.call(libc::SIOCADDRT as _, &mut rt) {
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => Ok(()),
        r => r,
    }
}

// ---- DHCP (RFC 2131), the minimum a server needs: DISCOVER / REQUEST, options 1, 3, 6, 51, 54 --------

const MAGIC: [u8; 4] = [99, 130, 83, 99];

fn dhcp_packet(
    xid: u32,
    mac: [u8; 6],
    kind: u8,
    requested: Option<Ipv4Addr>,
    server: Option<Ipv4Addr>,
) -> Vec<u8> {
    let mut p = vec![0u8; 240];
    p[0] = 1; // BOOTREQUEST
    p[1] = 1; // ethernet
    p[2] = 6;
    p[4..8].copy_from_slice(&xid.to_be_bytes());
    p[10] = 0x80; // broadcast flag
    p[28..34].copy_from_slice(&mac);
    p[236..240].copy_from_slice(&MAGIC);
    p.extend_from_slice(&[53, 1, kind]);
    if let Some(r) = requested {
        p.extend_from_slice(&[50, 4]);
        p.extend_from_slice(&r.octets());
    }
    if let Some(s) = server {
        p.extend_from_slice(&[54, 4]);
        p.extend_from_slice(&s.octets());
    }
    p.extend_from_slice(&[55, 4, 1, 3, 6, 51]);
    p.extend_from_slice(&[12, 5, b'a', b'z', b'l', b'i', b'n']);
    p.push(255);
    p
}

fn parse_reply(buf: &[u8], xid: u32) -> Option<(u8, Lease)> {
    if buf.len() < 240 || buf[0] != 2 || buf[4..8] != xid.to_be_bytes() || buf[236..240] != MAGIC {
        return None;
    }
    let addr = Ipv4Addr::new(buf[16], buf[17], buf[18], buf[19]);
    let mut lease = Lease {
        addr,
        mask: Ipv4Addr::new(255, 255, 255, 0),
        router: None,
        dns: vec![],
        server: None,
        lease_secs: 3600,
    };
    let mut kind = 0;
    let mut i = 240;
    while i + 1 < buf.len() {
        let (code, len) = (buf[i], buf[i + 1] as usize);
        if code == 255 {
            break;
        }
        if code == 0 {
            i += 1;
            continue;
        }
        let v = buf.get(i + 2..i + 2 + len)?;
        let ip = |b: &[u8]| Ipv4Addr::new(b[0], b[1], b[2], b[3]);
        match code {
            53 if len >= 1 => kind = v[0],
            1 if len >= 4 => lease.mask = ip(v),
            3 if len >= 4 => lease.router = Some(ip(v)),
            6 => lease.dns = v.chunks(4).filter(|c| c.len() == 4).map(ip).collect(),
            51 if len >= 4 => lease.lease_secs = u32::from_be_bytes([v[0], v[1], v[2], v[3]]),
            54 if len >= 4 => lease.server = Some(ip(v)),
            _ => {}
        }
        i += 2 + len;
    }
    Some((kind, lease))
}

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

/// One DHCP exchange with retries; the lease is applied by the caller.
pub fn dhcp(iface: &str, timeout: Duration) -> io::Result<Lease> {
    let mac = mac(iface);
    let deadline = Instant::now() + timeout;
    let mut attempt = 0u32;
    while Instant::now() < deadline {
        attempt += 1;
        let xid = (sys::now() as u32)
            .wrapping_mul(2_654_435_761)
            .wrapping_add(attempt);
        let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 68))?;
        sock.set_broadcast(true)?;
        bind_to_device(&sock, iface)?;
        sock.set_read_timeout(Some(Duration::from_secs(3)))?;
        let bcast = SocketAddrV4::new(Ipv4Addr::BROADCAST, 67);
        sock.send_to(&dhcp_packet(xid, mac, 1, None, None), bcast)?;
        let mut buf = [0u8; 1500];
        let offer = loop {
            match sock.recv_from(&mut buf) {
                Ok((n, _)) => {
                    if let Some((2, lease)) = parse_reply(&buf[..n], xid) {
                        break Some(lease);
                    }
                }
                Err(_) => break None,
            }
        };
        let Some(offer) = offer else {
            std::thread::sleep(Duration::from_millis(500 * attempt.min(6) as u64));
            continue;
        };
        sock.send_to(
            &dhcp_packet(xid, mac, 3, Some(offer.addr), offer.server),
            bcast,
        )?;
        let ack = loop {
            match sock.recv_from(&mut buf) {
                Ok((n, _)) => match parse_reply(&buf[..n], xid) {
                    Some((5, lease)) => break Some(lease),
                    Some((6, _)) => break None,
                    _ => {}
                },
                Err(_) => break None,
            }
        };
        if let Some(lease) = ack {
            return Ok(lease);
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "no DHCP lease"))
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

/// Configures every `[[net]]` of node.toml; with none, DHCP on the first interface (Hetzner Cloud, QEMU).
/// Returns the DNS servers in use and the leases (for renewal).
pub fn configure(nets: &[Net], dns: &[String]) -> (Vec<String>, Vec<(String, Lease)>) {
    let mut resolvers: Vec<String> = dns.to_vec();
    let mut leases = Vec::new();
    let nets: Vec<Net> = if nets.is_empty() {
        interfaces()
            .into_iter()
            .take(1)
            .map(|iface| Net {
                iface,
                dhcp: true,
                ..Default::default()
            })
            .collect()
    } else {
        nets.to_vec()
    };
    let _ = link_up("lo");
    for n in &nets {
        if let Err(e) = link_up(&n.iface) {
            initwarn!("{}: up: {e}", n.iface);
            continue;
        }
        if n.dhcp {
            match dhcp(&n.iface, Duration::from_secs(60)) {
                Ok(lease) => {
                    initlog!(
                        "{}: dhcp {}/{} via {:?}",
                        n.iface,
                        lease.addr,
                        prefix_of_mask(lease.mask),
                        lease.router
                    );
                    if let Err(e) = apply_lease(&n.iface, &lease) {
                        initwarn!("{}: apply lease: {e}", n.iface);
                    }
                    if resolvers.is_empty() {
                        resolvers = lease.dns.iter().map(|d| d.to_string()).collect();
                    }
                    leases.push((n.iface.clone(), lease));
                }
                Err(e) => initwarn!("{}: {e}", n.iface),
            }
        }
        for a in &n.addr {
            let (ip, prefix) = match a.split_once('/') {
                Some((ip, p)) => (ip, p.parse::<u8>().unwrap_or(32)),
                None => (a.as_str(), 32),
            };
            if let Ok(v4) = ip.parse::<Ipv4Addr>() {
                match set_addr4(&n.iface, v4, prefix) {
                    Ok(()) => initlog!("{}: {v4}/{prefix}", n.iface),
                    Err(e) => initwarn!("{}: {v4}/{prefix}: {e}", n.iface),
                }
            } else if let Ok(v6) = ip.parse::<Ipv6Addr>() {
                match set_addr6(&n.iface, v6, if prefix == 32 { 64 } else { prefix }) {
                    Ok(()) => initlog!("{}: {v6}/{prefix}", n.iface),
                    Err(e) => initwarn!("{}: {v6}/{prefix}: {e}", n.iface),
                }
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

/// Renews leases at half their time; failures keep the current address (the next renewal retries).
pub fn renewal_thread(leases: Vec<(String, Lease)>) {
    if leases.is_empty() {
        return;
    }
    std::thread::Builder::new()
        .name("dhcp-renew".into())
        .spawn(move || {
            let mut leases = leases;
            loop {
                let wait = leases
                    .iter()
                    .map(|(_, l)| l.lease_secs / 2)
                    .min()
                    .unwrap_or(1800)
                    .clamp(60, 86_400);
                std::thread::sleep(Duration::from_secs(wait as u64));
                for (iface, lease) in leases.iter_mut() {
                    match dhcp(iface, Duration::from_secs(30)) {
                        Ok(new) => {
                            if new.addr != lease.addr {
                                initlog!("{iface}: new address {} (was {})", new.addr, lease.addr);
                                let _ = apply_lease(iface, &new);
                            }
                            *lease = new;
                        }
                        Err(e) => initwarn!("{iface}: dhcp renewal: {e}"),
                    }
                }
            }
        })
        .ok();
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
