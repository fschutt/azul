//! Init's log (REVIEW-INIT-2026-10.md I5, I6). Every line - init's own, the kernel's from
//! `/dev/kmsg`, s3d's and logship's stdout and stderr - is scrubbed (`scrub.rs`) and pushed into the
//! durable ring (`ring.rs`), which `azinit logship` ships to Turso. init's and the children's lines
//! also go to the console (the serial line or Hetzner's KVM, what `azctl test kernel` reads), and
//! init's to `/dev/kmsg` (dmesg, s3d's `/admin/logs`).
//!
//! Nothing here blocks: the console is opened `O_NONBLOCK` with XON/XOFF off; a line it cannot take
//! waits at most 50 ms once, and while it stays full lines are dropped from the console only (the
//! ring has them). init's lines go to kmsg at levels 6 and 5, under the console level, so the kernel
//! does not print them a second time.

use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Mutex, OnceLock, RwLock};

use super::ring::{self, Level, Source};

struct Out {
    kmsg: Option<std::fs::File>,
    console: Option<std::fs::File>,
    /// The last console write was dropped: the next one does not wait.
    console_full: bool,
    console_dropped: u64,
}

static OUT: Mutex<Out> = Mutex::new(Out {
    kmsg: None,
    console: None,
    console_full: false,
    console_dropped: 0,
});

fn out() -> std::sync::MutexGuard<'static, Out> {
    OUT.lock().unwrap_or_else(|p| p.into_inner())
}

/// Addresses the scrubber keeps (the node's own, its gateways and resolvers, the block's nodes).
static KEEP: RwLock<Vec<IpAddr>> = RwLock::new(Vec::new());
/// The key of the IP tags: random per boot (per process: a re-executed init gets a new one).
static TAG_KEY: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
/// At most this many kept addresses (logship's allow file is untrusted input).
const KEEP_MAX: usize = 1024;

/// Adds addresses the scrubber keeps.
pub fn keep_addresses(addrs: &[IpAddr]) {
    let mut k = KEEP.write().unwrap_or_else(|p| p.into_inner());
    for a in addrs {
        if k.len() < KEEP_MAX && !k.contains(a) {
            k.push(*a);
        }
    }
}

/// Keeps the addresses listed in `path` (one a line: logship's list of the block's nodes; s3d's
/// uid writes it, so it is read capped and only addresses count).
pub fn keep_allow_file(path: &std::path::Path) {
    let Ok(text) = crate::util::safe_fs::read_regular_string(path, 64 * 1024) else {
        return; // not there yet: logship writes it once it reached Turso
    };
    let addrs: Vec<IpAddr> = text.lines().filter_map(|l| l.trim().parse().ok()).collect();
    keep_addresses(&addrs);
}

fn keep(ip: IpAddr) -> bool {
    KEEP.read().map(|k| k.contains(&ip)).unwrap_or(false)
}

fn tag(bytes: &[u8]) -> String {
    let mut h = TAG_KEY
        .get_or_init(std::collections::hash_map::RandomState::new)
        .build_hasher();
    h.write(bytes);
    format!("{:06x}", h.finish() & 0xff_ffff)
}

/// `msg` cut to a ring line and scrubbed.
pub fn clean(msg: &str) -> String {
    let mut cut = msg.len().min(ring::LINE_BYTES);
    while !msg.is_char_boundary(cut) {
        cut -= 1;
    }
    let short = msg.get(..cut).unwrap_or("");
    let mut s = super::scrub::scrub(short.trim_end_matches(['\r', '\n'].as_slice()), &keep, &tag);
    if cut < msg.len() {
        s.push_str(" [cut]");
    }
    s
}

/// Opens the console (or any other terminal or pipe at `path`) for init's lines: without blocking
/// and without becoming init's controlling terminal, XON/XOFF off where it is a terminal.
pub fn open_console(path: &std::path::Path) -> Option<std::fs::File> {
    let f = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    // a pipe or a file is not a terminal (ENOTTY): nothing to turn off there
    let _ = super::sys::console_no_flow_control(&f);
    Some(f)
}

/// Writes `line` to the console without blocking; when it is full, waits at most 50 ms once (not
/// at all with `hurry`). `false`: the console did not take all of it.
pub fn console_write_hurry(f: &mut std::fs::File, line: &[u8], hurry: bool) -> bool {
    let mut rest = line;
    let mut waited = hurry;
    while !rest.is_empty() {
        match f.write(rest) {
            Ok(0) => return false,
            Ok(n) => rest = rest.get(n..).unwrap_or(&[]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && !waited => {
                waited = true;
                if !super::sys::wait_writable(f, 50) {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    true
}

/// [`console_write_hurry`] without any wait.
pub fn console_write(f: &mut std::fs::File, line: &[u8]) -> bool {
    console_write_hurry(f, line, true)
}

/// A line for the console, counted when the console could not take it.
fn to_console(o: &mut Out, line: &str) {
    let hurry = o.console_full;
    let Some(c) = o.console.as_mut() else {
        return;
    };
    let ok = console_write_hurry(c, line.as_bytes(), hurry);
    o.console_full = !ok;
    if !ok {
        o.console_dropped += 1;
    }
}

/// Lines the console could not take so far.
pub fn console_dropped() -> u64 {
    out().console_dropped
}

pub fn open() {
    let kmsg = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/kmsg")
        .ok();
    let console = open_console(std::path::Path::new("/dev/console"));
    let (no_kmsg, no_console) = (kmsg.is_none(), console.is_none());
    {
        let mut o = out();
        o.kmsg = kmsg;
        o.console = console;
    }
    if no_kmsg {
        warn("/dev/kmsg cannot be written: init's lines are not in dmesg (the ring has them)");
    }
    if no_console {
        warn("/dev/console cannot be opened: init's lines are not on the console (the ring has them)");
    }
}

fn init_line(level: Level, msg: &str) {
    let clean = clean(msg);
    let warn = level <= Level::Warn;
    if warn {
        super::status::note_error(&clean);
    }
    let prefix = if warn { "WARN " } else { "" };
    ring::push(Source::Init, level, clean.clone(), None);
    let mut o = out();
    if let Some(k) = o.kmsg.as_mut() {
        // a full kmsg (the kernel's rate limit) drops the line there: the ring has it
        let kmsg_level = if warn { 5 } else { 6 };
        let _ = k.write_all(format!("<{kmsg_level}>azlin-init: {prefix}{clean}\n").as_bytes());
    }
    to_console(&mut o, &format!("azlin-init: {prefix}{clean}\r\n"));
}

pub fn line(msg: &str) {
    init_line(Level::Info, msg);
}

pub fn warn(msg: &str) {
    init_line(Level::Warn, msg);
}

/// Makes what was logged so far durable (before the hardware resets the node, before a reboot).
pub fn sync() {
    ring::sync();
}

/// One line of a child (`source`): its level from its own format, into the ring, onto the console.
fn child_line(source: Source, bytes: &[u8], cut: bool) {
    let text = String::from_utf8_lossy(bytes);
    let level = Level::parse(super::parse::s3d_level(&text)).unwrap_or(Level::Info);
    let mut clean = clean(&text);
    if cut {
        clean.push_str(" [cut]");
    }
    ring::push(source, level, clean.clone(), None);
    to_console(&mut out(), &format!("{clean}\r\n"));
}

/// Reads a child's stdout or stderr (`reader`) line by line into the ring and onto the console,
/// on a thread of its own that ends with the stream. A line longer than a ring line is cut and the
/// rest of it skipped.
pub fn forward(
    source: Source,
    name: &str,
    reader: impl Read + Send + 'static,
) -> Option<std::thread::JoinHandle<()>> {
    let spawned = std::thread::Builder::new()
        .name(format!("{name}-out"))
        .spawn(move || {
            let mut r = reader;
            let mut buf = [0u8; 8192];
            let mut line: Vec<u8> = Vec::with_capacity(256);
            let mut skipping = false;
            loop {
                let n = match r.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                for &b in buf.get(..n).unwrap_or(&[]) {
                    if b == b'\n' {
                        if !skipping {
                            child_line(source, &line, false);
                        }
                        line.clear();
                        skipping = false;
                    } else if !skipping {
                        if line.len() < ring::LINE_BYTES {
                            line.push(b);
                        } else {
                            child_line(source, &line, true);
                            line.clear();
                            skipping = true;
                        }
                    }
                }
            }
            if !line.is_empty() && !skipping {
                child_line(source, &line, false);
            }
        });
    match spawned {
        Ok(h) => Some(h),
        Err(e) => {
            warn(&format!(
                "{name}: no thread for its output ({e}): its lines are lost"
            ));
            None
        }
    }
}

/// The kernel's level as the ring's.
fn kernel_level(level: u8) -> Level {
    match level {
        0..=3 => Level::Error,
        4 => Level::Warn,
        5 | 6 => Level::Info,
        _ => Level::Debug,
    }
}

/// Reads `/dev/kmsg` from the start of the boot into the ring (init's own lines there skipped: the
/// ring has them already).
pub fn start_kmsg_reader() {
    let f = match std::fs::File::open("/dev/kmsg") {
        Ok(f) => f,
        Err(e) => {
            warn(&format!(
                "/dev/kmsg: {e}: the kernel's lines are not in the ring"
            ));
            return;
        }
    };
    let spawned = std::thread::Builder::new()
        .name("kmsg".into())
        .spawn(move || {
            let mut f = f;
            let mut buf = vec![0u8; 8192];
            let mut overwritten = 0u64;
            let mut errors = 0u32;
            loop {
                match f.read(&mut buf) {
                    Ok(0) => std::thread::sleep(std::time::Duration::from_secs(1)),
                    Ok(n) => {
                        errors = 0;
                        let text = String::from_utf8_lossy(buf.get(..n).unwrap_or(&[]));
                        let Some(r) = super::parse::kmsg_record(&text) else {
                            continue;
                        };
                        if r.message.starts_with("azlin-init: ") {
                            continue;
                        }
                        ring::push(
                            Source::Kernel,
                            kernel_level(r.level),
                            clean(r.message),
                            Some(r.usec),
                        );
                    }
                    // the kernel's ring overwrote records before we read them; the next read goes on
                    Err(e) if e.raw_os_error() == Some(libc::EPIPE) => {
                        overwritten += 1;
                        if overwritten.is_power_of_two() {
                            warn(&format!(
                                "/dev/kmsg: the kernel overwrote lines before init read them ({overwritten} time(s))"
                            ));
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        errors += 1;
                        if errors == 1 {
                            warn(&format!("/dev/kmsg: {e}; retrying"));
                        }
                        std::thread::sleep(std::time::Duration::from_secs(errors.min(30) as u64));
                    }
                }
            }
        });
    if let Err(e) = spawned {
        warn(&format!(
            "/dev/kmsg: no reader thread ({e}): the kernel's lines are not in the ring"
        ));
    }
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
