//! SNTP (RFC 4330): one UDP exchange per server, the first good answer sets the clock. TLS to Turso and
//! the peers needs a sane clock before anything else; the node's own SNTP loop keeps it from drifting.

use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use crate::{initlog, initwarn};

const NTP_EPOCH_OFFSET: u64 = 2_208_988_800;

/// The most addresses of one server name that are asked (a pool name resolves to many).
const MAX_ADDRS: usize = 4;

/// The unix time in an SNTP reply (its transmit timestamp).
fn parse_reply(buf: &[u8]) -> Result<i64, String> {
    if buf.len() < 48 {
        return Err("short reply".into());
    }
    let (Some(&flags), Some(&stratum), Some(ts)) = (buf.first(), buf.get(1), buf.get(40..44))
    else {
        return Err("short reply".into());
    };
    // mode 4 (server) or 5 (broadcast); stratum 0 is a kiss-of-death
    if !matches!(flags & 0x07, 4 | 5) {
        return Err(format!("not a server reply (mode {})", flags & 0x07));
    }
    if stratum == 0 {
        return Err("kiss-of-death".into());
    }
    let word: [u8; 4] = ts.try_into().map_err(|_| "short reply".to_string())?;
    let secs = u32::from_be_bytes(word) as u64;
    if secs == 0 {
        return Err("kiss-of-death".into());
    }
    secs.checked_sub(NTP_EPOCH_OFFSET)
        .map(|s| s as i64)
        .ok_or_else(|| format!("a time before 1970 ({secs})"))
}

/// The time from the first of `addrs` that answers within `timeout` each.
fn query_addrs(addrs: &[SocketAddr], timeout: Duration) -> Result<i64, String> {
    let mut errors = Vec::new();
    for addr in addrs {
        match query_addr(*addr, timeout) {
            Ok(t) => return Ok(t),
            Err(e) => errors.push(format!("{addr}: {e}")),
        }
    }
    if errors.is_empty() {
        return Err("no address".into());
    }
    Err(errors.join("; "))
}

fn query_addr(addr: SocketAddr, timeout: Duration) -> Result<i64, String> {
    let bind = if addr.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(bind).map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let mut pkt = [0u8; 48];
    pkt[0] = 0x23; // LI 0, version 4, client
    sock.send_to(&pkt, addr).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 48];
    let (n, from) = sock.recv_from(&mut buf).map_err(|e| e.to_string())?;
    if from != addr {
        return Err(format!("an answer from {from}"));
    }
    parse_reply(buf.get(..n).unwrap_or(&[]))
}

fn query(server: &str) -> Result<i64, String> {
    let addrs: Vec<SocketAddr> = format!("{server}:123")
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .take(MAX_ADDRS)
        .collect();
    query_addrs(&addrs, Duration::from_secs(3))
}

/// Sets the clock from the first server that answers; retries for `timeout`. `servers` is what
/// `azlin_proto::node_toml::ntp_servers` made of node.toml (none: nothing to ask).
pub fn sync(servers: &[String], timeout: Duration) -> bool {
    if servers.is_empty() {
        return false;
    }
    let deadline = Instant::now() + timeout;
    let mut round = 0;
    while Instant::now() < deadline {
        for s in servers {
            match query(s) {
                Ok(t) => {
                    let before = super::sys::now();
                    if let Err(e) = super::sys::set_time(t) {
                        initwarn!("sntp: set time: {e}");
                        return false;
                    }
                    initlog!("sntp: {s}: {t} (was {before}, {:+} s)", t - before);
                    return true;
                }
                Err(e) => {
                    if round == 0 {
                        initwarn!("sntp: {s}: {e}");
                    }
                }
            }
        }
        round += 1;
        std::thread::sleep(Duration::from_secs(2));
    }
    false
}

/// Keeps the clock within a second of the servers, every 30 minutes.
pub fn thread(servers: Vec<String>) {
    std::thread::Builder::new()
        .name("sntp".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1800));
            let _ = sync(&servers, Duration::from_secs(30));
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An SNTP server reply with `secs` in the transmit timestamp.
    fn reply(secs: u32, mode: u8) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0] = 0x20 | mode; // version 4
        b[1] = 2; // stratum
        b[40..44].copy_from_slice(&secs.to_be_bytes());
        b
    }

    #[test]
    fn a_reply_is_read_and_a_broken_one_is_refused_without_a_panic() {
        let t = 1_800_000_000u32 as u64 + NTP_EPOCH_OFFSET;
        assert_eq!(parse_reply(&reply(t as u32, 4)), Ok(1_800_000_000));
        assert!(parse_reply(&reply(t as u32, 4)[..47]).is_err(), "short");
        assert!(parse_reply(&reply(0, 4)).is_err(), "kiss-of-death");
        assert!(
            parse_reply(&reply(1, 4)).is_err(),
            "a time before 1970 is refused, not an overflow"
        );
        assert!(
            parse_reply(&reply(t as u32, 3)).is_err(),
            "a client packet (mode 3) is no server reply"
        );
        let mut kod = reply(t as u32, 4);
        kod[1] = 0;
        assert!(parse_reply(&kod).is_err(), "stratum 0 is a kiss-of-death");
    }

    #[test]
    fn every_address_of_a_server_is_asked_until_one_answers() {
        // the first address never answers (a bound socket that keeps quiet), the second does
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let t = 1_800_000_000u64 + NTP_EPOCH_OFFSET;
        let h = std::thread::spawn(move || {
            let mut buf = [0u8; 48];
            let (_, from) = server.recv_from(&mut buf).unwrap();
            server.send_to(&reply(t as u32, 4), from).unwrap();
        });
        let addrs = [silent.local_addr().unwrap(), at];
        assert_eq!(
            query_addrs(&addrs, Duration::from_millis(300)),
            Ok(1_800_000_000)
        );
        h.join().unwrap();
    }
}
