//! SNTP (RFC 4330): one UDP exchange per server, the first good answer sets the clock. TLS to Turso and
//! the peers needs a sane clock before anything else; the node's own SNTP loop keeps it from drifting.

use std::net::{ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use crate::{initlog, initwarn};

const NTP_EPOCH_OFFSET: u64 = 2_208_988_800;

fn query(server: &str) -> Result<i64, String> {
    let addr = format!("{server}:123")
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("no address")?;
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    let mut pkt = [0u8; 48];
    pkt[0] = 0x23; // LI 0, version 4, client
    sock.send_to(&pkt, addr).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 48];
    let (n, _) = sock.recv_from(&mut buf).map_err(|e| e.to_string())?;
    if n < 48 {
        return Err("short reply".into());
    }
    let secs = u32::from_be_bytes([buf[40], buf[41], buf[42], buf[43]]) as u64;
    if secs == 0 {
        return Err("kiss-of-death".into());
    }
    Ok((secs - NTP_EPOCH_OFFSET) as i64)
}

/// Sets the clock from the first server that answers; retries for `timeout`.
pub fn sync(servers: &[String], timeout: Duration) -> bool {
    let servers: Vec<String> = if servers.is_empty() {
        vec![
            "ntp1.hetzner.de".into(),
            "ntp2.hetzner.com".into(),
            "ntp3.hetzner.net".into(),
            "pool.ntp.org".into(),
        ]
    } else {
        servers.to_vec()
    };
    let deadline = Instant::now() + timeout;
    let mut round = 0;
    while Instant::now() < deadline {
        for s in &servers {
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
