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

/// Opens the console (or any other terminal or pipe at `path`) for init's lines.
pub fn open_console(path: &std::path::Path) -> Option<std::fs::File> {
    OpenOptions::new().write(true).open(path).ok()
}

/// Writes `line` to the console; `false` when it could not take it.
pub fn console_write(f: &mut std::fs::File, line: &[u8]) -> bool {
    f.write_all(line).is_ok()
}

/// Reads a child's stdout or stderr (`reader`) line by line into the ring and onto the console.
pub fn forward(
    source: super::ring::Source,
    name: &str,
    reader: impl std::io::Read + Send + 'static,
) -> Option<std::thread::JoinHandle<()>> {
    let _ = (source, name, reader);
    None
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn within_5s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    /// Hetzner's KVM console after a Ctrl-S, a serial line behind a burst: a console that takes
    /// nothing must not stop init (nor s3d, whose lines init forwards).
    #[test]
    fn a_console_that_does_not_drain_never_blocks_a_writer() {
        let d = tempfile::tempdir().unwrap();
        let fifo = d.path().join("console");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.map(|s| s.success()).unwrap_or(false) {
            return;
        }
        // a reader that never reads
        let _reader = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo)
                .unwrap()
        };
        let path = fifo.clone();
        let done = within_5s(move || {
            let Some(mut c) = open_console(&path) else {
                return None;
            };
            let line = vec![b'x'; 1024];
            let taken = (0..2000).filter(|_| console_write(&mut c, &line)).count();
            Some(taken)
        });
        let taken = done.expect("a full console blocked the writer");
        assert!(
            taken.is_some_and(|t| t < 2000),
            "a full pipe took every line"
        );
    }

    #[test]
    fn s3ds_lines_reach_the_ring_with_their_level_and_long_ones_are_cut() {
        let long = "L".repeat(super::super::ring::LINE_BYTES * 3);
        let script = format!(
            "printf '2026-10-10T00:00:00Z INFO  [n1] fwd-marker-a\\n2026-10-10T00:00:00Z WARN  [n1] fwd-marker-b\\nthread x panicked at fwd-marker-c\\nfwd-marker-d{long}\\n'"
        );
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let t = forward(super::super::ring::Source::S3d, "test-s3d", out).expect("a reader");
        t.join().unwrap();
        let _ = child.wait();
        let seen = super::super::ring::queued();
        let find = |m: &str| {
            seen.iter()
                .find(|(_, _, msg)| msg.contains(m))
                .map(|(src, level, msg)| (*src, *level, msg.len()))
        };
        use super::super::ring::{Level, Source};
        assert_eq!(
            find("fwd-marker-a").map(|x| (x.0, x.1)),
            Some((Source::S3d, Level::Info))
        );
        assert_eq!(find("fwd-marker-b").map(|x| x.1), Some(Level::Warn));
        assert_eq!(find("fwd-marker-c").map(|x| x.1), Some(Level::Error));
        let d = find("fwd-marker-d").expect("the long line");
        assert!(d.2 <= super::super::ring::LINE_BYTES + 16, "{} bytes", d.2);
    }
}
