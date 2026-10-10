//! Sets the clock with SNTP (RFC 4330): one UDP exchange per server address, and the first good
//! answer sets the clock. TLS to Turso and to the other nodes needs a correct clock before anything
//! else, and [`thread`] keeps it from drifting afterwards.
//!
//! A server name can resolve to many addresses (a pool), so at most [`MAX_ADDRS`] of them are asked
//! in turn. An answer counts only if it comes from the address we asked (the socket is connected)
//! and echoes the random transmit timestamp of our request, which makes a spoofed answer hard.
//! `parse::sntp_reply` checks that and the rest of the packet.

use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use super::parse;
use crate::{initlog, initwarn};

/// The most addresses of one server name that are asked.
const MAX_ADDRS: usize = 4;

/// 64 unpredictable bits for the request's transmit timestamp (the answer must echo them).
fn cookie() -> u64 {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_ok() {
        return u64::from_ne_bytes(b);
    }
    // No getrandom: use std's per-process random hash keys, mixed with the time.
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(crate::util::now());
    h.finish()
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
    let local = if addr.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(local).map_err(|e| e.to_string())?;
    sock.connect(addr).map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let sent = cookie();
    sock.send(&parse::sntp_request(sent))
        .map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64];
    let n = sock.recv(&mut buf).map_err(|e| e.to_string())?;
    parse::sntp_reply(buf.get(..n).unwrap_or(&[]), sent, crate::util::now()).map_err(String::from)
}

fn query(server: &str) -> Result<i64, String> {
    let addrs: Vec<SocketAddr> = (server, 123u16)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .take(MAX_ADDRS)
        .collect();
    query_addrs(&addrs, Duration::from_secs(3))
}

/// Sets the clock from the first server that answers, retrying for `timeout`, and says whether it
/// did. `servers` comes from `azlin_proto::node_toml::ntp_servers`; empty means nothing to ask.
pub fn sync(servers: &[String], timeout: Duration) -> bool {
    if servers.is_empty() {
        return false;
    }
    let deadline = Instant::now() + timeout;
    let mut round = 0;
    while Instant::now() < deadline {
        // A heartbeat while the boot waits for SNTP. From the periodic thread it does nothing,
        // because only the main thread's heartbeats count.
        super::watchdog::alive();
        for s in servers {
            match query(s) {
                Ok(t) => {
                    let before = crate::util::now();
                    if let Err(e) = super::sys::set_time(t) {
                        initwarn!("sntp: set time: {e}");
                        return false;
                    }
                    initlog!(
                        "sntp: {s}: {t} (was {before}, {:+} s)",
                        t.saturating_sub(before)
                    );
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

/// Syncs the clock again every 30 minutes, so it does not drift.
pub fn thread(servers: Vec<String>) {
    let spawned = std::thread::Builder::new()
        .name("sntp".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1800));
            if !sync(&servers, Duration::from_secs(30)) {
                initwarn!("sntp: no server answered the periodic sync; the clock runs free");
            }
        });
    if let Err(e) = spawned {
        initwarn!("sntp: no periodic sync thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server answer to `request`: mode 4, stratum 2, `unix` as the transmit time, the request's
    /// transmit timestamp echoed as the originate.
    fn reply(request: &[u8], unix: i64) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0] = 0x24;
        b[1] = 2;
        b[24..32].copy_from_slice(&request[40..48]);
        let ntp = ((unix + parse::NTP_UNIX_OFFSET) as u64 & 0xffff_ffff) << 32;
        b[40..48].copy_from_slice(&ntp.to_be_bytes());
        b
    }

    #[test]
    fn every_address_of_a_server_is_asked_until_one_answers() {
        // The first address never answers (a bound socket that keeps quiet), the second does.
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let t = crate::util::now() + 60;
        let h = std::thread::spawn(move || {
            let mut buf = [0u8; 48];
            let (_, from) = server.recv_from(&mut buf).unwrap();
            server.send_to(&reply(&buf, t), from).unwrap();
        });
        let addrs = [silent.local_addr().unwrap(), at];
        assert_eq!(query_addrs(&addrs, Duration::from_millis(300)), Ok(t));
        h.join().unwrap();
    }

    #[test]
    fn an_answer_that_does_not_echo_our_request_is_refused() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let t = crate::util::now() + 60;
        let h = std::thread::spawn(move || {
            let mut buf = [0u8; 48];
            let (_, from) = server.recv_from(&mut buf).unwrap();
            let mut other = buf;
            other[40] ^= 0xff; // A spoofer that guessed the port, but not the cookie.
            server.send_to(&reply(&other, t), from).unwrap();
        });
        assert!(query_addrs(&[at], Duration::from_millis(500)).is_err());
        h.join().unwrap();
    }
}
