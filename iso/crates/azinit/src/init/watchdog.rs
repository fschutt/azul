//! The hardware watchdog (`sp5100_tco` on the SX65, `i6300esb` in QEMU): opened if present and kicked
//! every 10 s while the supervisor runs. A hung init means a reset, which is the point.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::initlog;

pub struct Watchdog {
    file: Option<std::fs::File>,
}

pub fn start(stop: Arc<AtomicBool>) -> Option<std::thread::JoinHandle<()>> {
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
                if let Some(f) = wd.file.as_mut() {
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
