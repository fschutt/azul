//! Watches s3d's `/health` endpoint. One background thread asks every 5 s. Its answers move the
//! boot status between "s3d started" and "serving", and the upgrade code uses [`healthy_for`] to
//! decide when a new release has run well long enough to keep. The liveness probe, which restarts a
//! hung s3d, sends its requests through [`http_status`] too.

use std::io::{Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::status;

/// init reads only the status line of the answer, at most this many bytes.
const STATUS_LINE_CAP: usize = 64;
/// /health failures in a row before a serving node counts as not serving any more. One slow answer
/// should not flip the status.
const FAILS_TO_DROP: u32 = 3;

/// When /health started answering 200 without a failure since. None while s3d is not healthy.
static HEALTHY_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// Sends one `GET /health` to s3d's admin port on 127.0.0.1 and returns the HTTP status. None when
/// there is no HTTP answer (3 s to connect, 5 s per read). The liveness probe counts any answer as
/// alive; the health poller needs a 200.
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

pub fn health_ok(admin_port: u16) -> bool {
    http_status(admin_port) == Some(200)
}

/// How long s3d has answered 200 without a break. None when it is not healthy now.
pub fn healthy_for() -> Option<Duration> {
    HEALTHY_SINCE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .map(|t| t.elapsed())
}

/// Starts the poller thread: it checks `/health` every 5 s and moves the boot status to serving and
/// back.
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
