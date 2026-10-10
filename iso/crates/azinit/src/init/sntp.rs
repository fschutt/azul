//! SNTP (RFC 4330): one UDP exchange per server, the first good answer sets the clock. TLS to Turso and
//! the peers needs a sane clock before anything else; the node's own SNTP loop keeps it from drifting.
//!
//! An answer counts only from the server asked (a connected socket) and only when it echoes the
//! random transmit timestamp of our request (`parse::sntp_reply` checks that and the rest).

use std::net::{ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use super::parse;
use crate::{initlog, initwarn};

/// 64 unpredictable bits for the request's transmit timestamp (the answer must echo them).
fn cookie() -> u64 {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_ok() {
        return u64::from_ne_bytes(b);
    }
    // no getrandom: std's per-process random hash keys, mixed with the time
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(crate::util::now());
    h.finish()
}

fn query(server: &str) -> Result<i64, String> {
    let addr = (server, 123u16)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("no address")?;
    let local = if addr.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(local).map_err(|e| e.to_string())?;
    sock.connect(addr).map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    let sent = cookie();
    sock.send(&parse::sntp_request(sent))
        .map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64];
    let n = sock.recv(&mut buf).map_err(|e| e.to_string())?;
    parse::sntp_reply(buf.get(..n).unwrap_or(&[]), sent, crate::util::now()).map_err(String::from)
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
        // a heartbeat at boot; the periodic thread's call does not count (watchdog.rs)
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

/// Keeps the clock within a second of the servers, every 30 minutes.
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
