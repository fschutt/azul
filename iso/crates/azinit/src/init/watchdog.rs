//! The hardware watchdog (`sp5100_tco` on the SX65, `i6300esb` in QEMU): opened if present and kicked
//! every 10 s while the supervisor runs. A hung init means a reset, which is the point; so does an
//! s3d stuck in the kernel (`liveness`: killed, and still there two minutes later).

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::initlog;

pub struct Watchdog {
    file: Option<std::fs::File>,
}

/// Kicks every 10 s until `stop` (then the magic close disarms it); while `hold` is set (the
/// liveness probe: a killed s3d that does not go) it kicks no more and the hardware resets.
pub fn start(stop: Arc<AtomicBool>, hold: Arc<AtomicBool>) -> Option<std::thread::JoinHandle<()>> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/watchdog")
        .ok()?;
    initlog!("watchdog: /dev/watchdog open");
    let mut wd = Watchdog { file: Some(file) };
    std::thread::Builder::new()
        .name("watchdog".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let (false, Some(f)) = (hold.load(Ordering::Relaxed), wd.file.as_mut()) {
                    // a failed kick is retried in 10 s; the watchdog's timeout is longer
                    let _ = f.write_all(b"\n");
                }
                std::thread::sleep(Duration::from_secs(10));
            }
            // the magic close disarms the watchdog for a clean shutdown
            if let Some(mut f) = wd.file.take() {
                let _ = f.write_all(b"V");
            }
        })
        .ok()
}
