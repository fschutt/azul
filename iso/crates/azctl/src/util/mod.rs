//! Small shared helpers: time, logging, the HTTP transport for Hrana, hashing.

pub mod http;
pub mod logging;

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds added to the wall clock (chaos: clock skew), set once at startup from `node.toml`.
static CLOCK_OFFSET: AtomicI64 = AtomicI64::new(0);

pub fn set_clock_offset(secs: i64) {
    CLOCK_OFFSET.store(secs, Ordering::Relaxed);
}

/// Unix seconds, with the dev clock offset applied.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + CLOCK_OFFSET.load(Ordering::Relaxed)
}

/// Unix milliseconds (monotonic enough for latency samples).
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn install_crypto_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

pub fn sha256_hex(data: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::sha256(data))
}

pub fn md5_hex(data: &[u8]) -> String {
    use md5::Digest;
    azlin_proto::hex(&md5::Md5::digest(data))
}

/// Incremental MD5 for streamed bodies.
pub struct Md5 {
    inner: md5::Md5,
}

impl Default for Md5 {
    fn default() -> Self {
        use md5::Digest;
        Md5 {
            inner: md5::Md5::new(),
        }
    }
}

impl Md5 {
    pub fn update(&mut self, data: &[u8]) {
        use md5::Digest;
        self.inner.update(data);
    }
    pub fn finish(self) -> [u8; 16] {
        use md5::Digest;
        self.inner.finalize().into()
    }
}

/// Human-readable bytes (`1.5 GiB`).
pub fn human_bytes(b: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// `1h 2m` style durations.
pub fn human_secs(s: i64) -> String {
    let s = s.max(0);
    if s < 60 {
        return format!("{s}s");
    }
    if s < 3600 {
        return format!("{}m {}s", s / 60, s % 60);
    }
    if s < 86_400 {
        return format!("{}h {}m", s / 3600, (s % 3600) / 60);
    }
    format!("{}d {}h", s / 86_400, (s % 86_400) / 3600)
}

pub fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_string())
}
