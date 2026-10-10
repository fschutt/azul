//! s3d's `/health` as init sees it: one poller (every 5 s, a capped answer) for the boot status
//! (`serving`), the promotion of an upgraded slot (upgrade.rs) and DNSNODE17's hung-s3d watchdog
//! (review D5), instead of one client each.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::status;

/// The health answer init reads from s3d's admin port.
const HEALTH_CAP: u64 = 4096;
/// /health failures in a row before a serving node counts as not serving any more.
const FAILS_TO_DROP: u32 = 3;

/// Since when /health has answered 200 without a failure (none: not now).
static HEALTHY_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// One `GET /health` on `127.0.0.1:<admin_port>` (3 s to connect, 5 s per read, 4 KiB at most).
pub fn health_ok(admin_port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], admin_port));
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)) else {
        return false;
    };
    if s.set_read_timeout(Some(Duration::from_secs(5))).is_err() {
        return false;
    }
    if s.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = Vec::new();
    // a short or cut answer is judged by what arrived (a timeout after the status line is fine)
    let _ = (&mut s).take(HEALTH_CAP).read_to_end(&mut buf);
    buf.starts_with(b"HTTP/1.1 200") || buf.starts_with(b"HTTP/1.0 200")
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
