//! Init's log: every line goes to `/dev/kmsg` (so it sits in the kernel ring with timestamps and on the
//! serial console through `printk`) and, when kmsg is unavailable, to `/dev/console`.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;

static OUT: Mutex<Option<std::fs::File>> = Mutex::new(None);

pub fn open() {
    let f = OpenOptions::new()
        .write(true)
        .open("/dev/kmsg")
        .or_else(|_| OpenOptions::new().write(true).open("/dev/console"))
        .ok();
    if let Ok(mut g) = OUT.lock() {
        *g = f;
    }
}

pub fn line(msg: &str) {
    let text = format!("<6>azlin-init: {msg}\n");
    if let Ok(mut g) = OUT.lock() {
        if let Some(f) = g.as_mut() {
            let _ = f.write_all(text.as_bytes());
            return;
        }
    }
    let _ = std::io::stderr().write_all(text.as_bytes());
}

pub fn warn(msg: &str) {
    line(&format!("WARN {msg}"));
}

#[macro_export]
macro_rules! initlog {
    ($($arg:tt)*) => { $crate::init::log::line(&format!($($arg)*)) };
}

#[macro_export]
macro_rules! initwarn {
    ($($arg:tt)*) => { $crate::init::log::warn(&format!($($arg)*)) };
}
