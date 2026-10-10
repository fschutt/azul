//! init's logging. Every line ends up in the durable log ring (`ring.rs`), which `azinit logship`
//! sends to Turso: init's own lines, the kernel's from `/dev/kmsg`, and what s3d and logship print
//! on stdout and stderr. Each line is scrubbed of secrets and customer data first (`scrub.rs`).
//!
//! init's and the children's lines also go to the console (the serial line, or Hetzner's KVM
//! console). init's own lines go to `/dev/kmsg` too, so they show in dmesg and in s3d's
//! `/admin/logs`. They use kmsg levels 5 and 6, below the console level (`loglevel=5`), so the
//! kernel does not print them on the console a second time.
//!
//! Nothing here may block init. The console is opened non-blocking with XON/XOFF off. A line the
//! console cannot take waits at most 50 ms, once; while the console stays full, lines are dropped
//! from the console only. The ring still has them.

use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Mutex, OnceLock, RwLock};

use super::ring::{self, Level, Source};

/// Where init's lines go besides the ring.
struct Out {
    /// `/dev/kmsg`, opened by [`open`]. None before that, or when it cannot be opened. init's lines
    /// go here so they show in dmesg and in s3d's `/admin/logs`.
    kmsg: Option<std::fs::File>,
    /// `/dev/console`, opened non-blocking by [`open`]. None before that, or when it cannot be
    /// opened. [`to_console`] writes init's and the children's lines here.
    console: Option<std::fs::File>,
    /// Set when the last console write was dropped. The next write then does not wait, so a stuck
    /// console costs at most one 50 ms wait.
    console_full: bool,
    /// How many lines the console dropped. Only [`console_dropped`] reads it.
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

/// IP addresses the scrubber leaves readable: the node's own, its gateways and resolvers, and the
/// other nodes of its block. Every other public address becomes a tag.
static KEEP: RwLock<Vec<IpAddr>> = RwLock::new(Vec::new());
/// The key for the IP tags. It is random per process, so nobody can work out which address a tag
/// stands for by hashing every address. A re-executed init gets a new key.
static TAG_KEY: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
/// The allow file comes from logship, which init does not trust, so the list is capped.
const KEEP_MAX: usize = 1024;

pub fn keep_addresses(addrs: &[IpAddr]) {
    let mut k = KEEP.write().unwrap_or_else(|p| p.into_inner());
    for a in addrs {
        if k.len() < KEEP_MAX && !k.contains(a) {
            k.push(*a);
        }
    }
}

/// Adds the addresses in `path`, one per line: logship's list of the block's nodes. logship runs
/// as s3d's user, so the file is read with a size cap and lines that are not addresses are ignored.
pub fn keep_allow_file(path: &std::path::Path) {
    let Ok(text) = crate::util::safe_fs::read_regular_string(path, 64 * 1024) else {
        return; // Not there yet: logship writes it once it has reached Turso.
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

/// Cuts `msg` to the length of a ring line and scrubs it. A cut line ends in ` [cut]`.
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

/// Opens the console, or another terminal or pipe at `path`, for writing. It is opened non-blocking
/// and does not become init's controlling terminal. XON/XOFF is turned off, so a Ctrl-S on the
/// console cannot stop init.
pub fn open_console(path: &std::path::Path) -> Option<std::fs::File> {
    let f = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    // A pipe or a file is not a terminal (ENOTTY) and has no flow control to turn off.
    let _ = super::sys::console_no_flow_control(&f);
    Some(f)
}

/// Writes `line` to the console without blocking. When the console is full it waits at most 50 ms,
/// once, or not at all with `hurry`. Returns false if the console did not take the whole line.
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

/// Writes a line to the console. After a dropped line the next one does not wait (see
/// `Out::console_full`).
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
        // When the kernel rate-limits kmsg, the line is lost there only. The ring has it.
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

/// Writes what was logged so far to disk. Called before the watchdog resets the node and before a
/// reboot.
pub fn sync() {
    ring::sync();
}

/// Stores one line a child printed, in the ring and on the console. The level is read from the
/// child's own log format.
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

/// Reads a child's stdout or stderr line by line into the ring and onto the console. It runs on a
/// thread of its own that ends with the stream. A line longer than a ring line is cut, and the rest
/// of it is skipped.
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

/// Maps a kernel log level (0 emergency ... 7 debug) to the ring's levels.
fn kernel_level(level: u8) -> Level {
    match level {
        0..=3 => Level::Error,
        4 => Level::Warn,
        5 | 6 => Level::Info,
        _ => Level::Debug,
    }
}

/// Starts a thread that copies `/dev/kmsg`, from the start of the boot, into the ring. init's own
/// lines there are skipped, because the ring has them already.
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
                    // EPIPE: the kernel overwrote records before we read them. The next read goes
                    // on with the oldest record left.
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

    /// A console that takes nothing, like Hetzner's KVM console after a Ctrl-S or a slow serial
    /// line after a burst, must not stop init, nor s3d, whose lines init forwards.
    #[test]
    fn a_console_that_does_not_drain_never_blocks_a_writer() {
        let d = tempfile::tempdir().unwrap();
        let fifo = d.path().join("console");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.map(|s| s.success()).unwrap_or(false) {
            return;
        }
        // A reader that never reads.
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
