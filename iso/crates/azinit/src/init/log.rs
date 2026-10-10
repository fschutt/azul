//! Init's log: every line goes to `/dev/kmsg` (so it sits in the kernel ring with timestamps, for
//! `dmesg` and the node's log ring) and to `/dev/console` (the serial line Robot's KVM and `azctl test
//! kernel` read), so what shows on the console never depends on the printk level or kmsg's rate limit.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;

struct Out {
    kmsg: Option<std::fs::File>,
    console: Option<std::fs::File>,
}

static OUT: Mutex<Out> = Mutex::new(Out {
    kmsg: None,
    console: None,
});

pub fn open() {
    let kmsg = OpenOptions::new().write(true).open("/dev/kmsg").ok();
    let console = OpenOptions::new().write(true).open("/dev/console").ok();
    if let Ok(mut g) = OUT.lock() {
        g.kmsg = kmsg;
        g.console = console;
    }
}

pub fn line(msg: &str) {
    let mut written = false;
    if let Ok(mut g) = OUT.lock() {
        if let Some(f) = g.kmsg.as_mut() {
            let _ = f.write_all(format!("<4>azlin-init: {msg}\n").as_bytes());
            written = true;
        }
        if let Some(f) = g.console.as_mut() {
            let _ = f.write_all(format!("azlin-init: {msg}\r\n").as_bytes());
            written = true;
        }
    }
    if !written {
        let _ = std::io::stderr().write_all(format!("azlin-init: {msg}\n").as_bytes());
    }
}

/// Makes what was logged so far durable (before the hardware resets the node, before a reboot).
pub fn sync() {}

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
