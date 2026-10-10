//! s3d's `/health` as init sees it: one poller (every 5 s, a capped answer) for the boot status
//! (`serving`), the promotion of an upgraded slot (upgrade.rs) and DNSNODE17's hung-s3d watchdog
//! (review D5), instead of one client each.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::status;

/// What init reads of s3d's health answer: its status line.
const STATUS_LINE_CAP: usize = 64;
/// /health failures in a row before a serving node counts as not serving any more.
const FAILS_TO_DROP: u32 = 3;

/// Since when /health has answered 200 without a failure (none: not now).
static HEALTHY_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// The status of one `GET /health` on `127.0.0.1:<admin_port>` (none: no HTTP answer: 3 s to
/// connect, 5 s per read); only the status line is read (at most 64 bytes). The liveness probe
/// (any answer: alive) and the health poller (200: serving) both ask through this.
pub fn http_status(admin_port: u16) -> Option<u16> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], admin_port));
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .ok()?;
    let mut buf = [0u8; STATUS_LINE_CAP];
    let mut got = 0;
    while got < 12 {
        match s.read(buf.get_mut(got..)?) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    let line = String::from_utf8_lossy(buf.get(..got)?).to_string();
    let mut parts = line.split_whitespace();
    if !parts.next()?.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse().ok()
}

/// Whether s3d answers /health with 200.
pub fn health_ok(admin_port: u16) -> bool {
    http_status(admin_port) == Some(200)
}

/// How long s3d has been healthy without a break (none: it is not healthy now).
pub fn healthy_for() -> Option<Duration> {
    HEALTHY_SINCE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .map(|t| t.elapsed())
}

/// Polls `/health` every 5 s from now on.
pub fn start(admin_port: u16) {
    let spawned = std::thread::Builder::new()
        .name("health".into())
        .spawn(move || {
            let mut fails = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let ok = health_ok(admin_port);
                let mut since = HEALTHY_SINCE.lock().unwrap_or_else(|p| p.into_inner());
                if ok {
                    fails = 0;
                    if since.is_none() {
                        *since = Some(Instant::now());
                    }
                    drop(since);
                    if status::phase() == status::S3D_STARTED {
                        status::set_phase(status::SERVING);
                        crate::initlog!("s3d is serving (/health 200)");
                    }
                } else {
                    *since = None;
                    drop(since);
                    fails = fails.saturating_add(1);
                    if fails == FAILS_TO_DROP && status::phase() == status::SERVING {
                        status::set_phase(status::S3D_STARTED);
                        crate::initwarn!("s3d stopped answering /health ({fails} checks in a row)");
                    }
                }
            }
        });
    if let Err(e) = spawned {
        crate::initwarn!("health: no poller thread ({e}): the status never says serving");
    }
}
