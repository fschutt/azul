//! init's logging. Every line ends up in the durable log ring (`ring.rs`), which `azinit logship`
//! sends to Turso: init's own lines, the kernel's from `/dev/kmsg`, and what s3d and logship print
//! on stdout and stderr. Each line is scrubbed of secrets and customer data first (`scrub.rs`).
//!
//! init's and the children's lines also go to every console the kernel uses: the screen and the serial
//! ports (`consoles.rs`). init's own lines go to `/dev/kmsg` too, so they show in dmesg and in s3d's
//! `/admin/logs`. They use kmsg levels 5 and 6, below the console level (`loglevel=5`), so the
//! kernel does not print them on the consoles a second time.
//!
//! Nothing here may block init. A line that a console cannot take waits at most 50 ms, once; while that
//! console stays full, lines are dropped from it and from no other. The ring still has them.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::IpAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Mutex;

use rustix::fs::OFlags;

use super::consoles::{self, Consoles};
use super::page::Facts;
use super::ring::{self, Level, Source};
use crate::util::safe_fs::open_flags;

/// Where init's lines go besides the ring.
struct Out {
    /// `/dev/kmsg`, opened by [`open`]. None before that, or when it cannot be opened. init's lines
    /// go here so they show in dmesg and in s3d's `/admin/logs`.
    kmsg: Option<std::fs::File>,
    /// The screen and the serial ports, opened by [`open`] and looked after by [`follow_consoles`].
    consoles: Consoles,
}

static OUT: Mutex<Out> = Mutex::new(Out {
    kmsg: None,
    consoles: Consoles::none(),
});

fn out() -> std::sync::MutexGuard<'static, Out> {
    OUT.lock().unwrap_or_else(|p| p.into_inner())
}

/// init's scrubber. The addresses it leaves readable are the node's own, its gateways and
/// resolvers, and the other nodes of its block; every other public address becomes a tag.
static SCRUB: crate::util::logging::Scrubber = crate::util::logging::Scrubber::new();

pub fn keep_addresses(addrs: &[IpAddr]) {
    SCRUB.keep_addresses(addrs);
}

/// Adds the addresses in logship's list of the block's nodes (see [`Scrubber::keep_allow_file`]).
///
/// [`Scrubber::keep_allow_file`]: crate::util::logging::Scrubber::keep_allow_file
pub fn keep_allow_file(path: &std::path::Path) {
    SCRUB.keep_allow_file(path);
}

/// Cuts `msg` to the length of a ring line and scrubs it. A cut line ends in ` [cut]`.
pub fn clean(msg: &str) -> String {
    let mut cut = msg.len().min(ring::LINE_BYTES.to_usize());
    while !msg.is_char_boundary(cut) {
        cut -= 1;
    }
    let short = msg.get(..cut).unwrap_or("");
    let mut s = SCRUB.scrub(short.trim_end_matches(['\r', '\n'].as_slice()));
    if cut < msg.len() {
        s.push_str(" [cut]");
    }
    s
}

/// The lines of code that s3d runs too, for example `s3d/admin.rs`, which changes node.toml for init. That
/// code speaks through the crate `log`. In init its lines go where init's own go.
struct Shared;

impl ::log::Log for Shared {
    fn enabled(&self, about: &::log::Metadata<'_>) -> bool {
        about.level() <= ::log::Level::Info
    }

    fn log(&self, record: &::log::Record<'_>) {
        match record.level() {
            ::log::Level::Error | ::log::Level::Warn => warn(&record.args().to_string()),
            ::log::Level::Info => line(&record.args().to_string()),
            ::log::Level::Debug | ::log::Level::Trace => {}
        }
    }

    fn flush(&self) {}
}

/// Opens `/dev/kmsg` and the consoles, and takes the lines of the crate `log`.
pub fn open() {
    if ::log::set_logger(&Shared).is_ok() {
        ::log::set_max_level(::log::LevelFilter::Info);
    }
    let kmsg = OpenOptions::new()
        .write(true)
        .custom_flags(open_flags(OFlags::NONBLOCK))
        .open("/dev/kmsg")
        .ok();
    let no_kmsg = kmsg.is_none();
    out().kmsg = kmsg;
    follow_consoles();
    if no_kmsg {
        warn("/dev/kmsg cannot be written: init's lines are not in dmesg (the ring has them)");
    }
}

/// Opens the consoles that the kernel has taken since the last look, and gives up those it has no more.
/// A port can come late (a USB serial adapter), or go away and come back, so `screen.rs` calls this
/// every few seconds.
pub fn follow_consoles() {
    let listed = consoles::listed(std::path::Path::new(consoles::ACTIVE));
    let missing = out().consoles.missing(&listed);
    let opened = consoles::open_in(std::path::Path::new(consoles::DEV), missing);
    let changed = out().consoles.follow(&listed, opened);
    if !changed.closed.is_empty() {
        // On a thread of its own, as closing a port can take half a minute. Without one it is closed
        // here, when the closure is dropped.
        let closed = changed.closed;
        let _ = std::thread::Builder::new()
            .name("console-close".into())
            .spawn(move || drop(closed));
    }
    for warning in changed.warnings {
        warn(&warning);
    }
}

/// Shows the page of `facts` on every screen, above init's lines.
pub fn show_page(facts: &Facts) {
    out().consoles.page(facts);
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
    o.consoles.line(&format!("azlin-init: {prefix}{clean}"));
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

/// Stores one line a child printed, in the ring and on the consoles. The level is read from the
/// child's own log format.
fn child_line(source: Source, bytes: &[u8], cut: bool) {
    let text = String::from_utf8_lossy(bytes);
    let level = Level::parse(super::parse::s3d_level(&text)).unwrap_or(Level::Info);
    let mut clean = clean(&text);
    if cut {
        clean.push_str(" [cut]");
    }
    ring::push(source, level, clean.clone(), None);
    out().consoles.line(&clean);
}

/// Reads a child's stdout or stderr line by line into the ring and onto the consoles. It runs on a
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
                        if line.len() < ring::LINE_BYTES.to_usize() {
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

/// Starts a thread that copies `/dev/kmsg`, from the start of the boot, into the ring. Lines
/// written from userspace (init's own) are skipped, because the ring has them already.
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
                        if !r.from_kernel() {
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
                    Err(e) if e.raw_os_error() == Some(rustix::io::Errno::PIPE.raw_os_error()) => {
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

    /// `s3d/admin.rs` warns which names of a change the release in the other slot does not get. It runs in
    /// init on a server, and there the line reached nobody.
    #[test]
    fn a_line_of_shared_code_is_a_line_of_init() {
        use super::super::ring::{queued, Level, Source};
        for (level, text) in [
            (::log::Level::Warn, "shared-marker-a"),
            (::log::Level::Info, "shared-marker-b"),
            (::log::Level::Debug, "shared-marker-c"),
        ] {
            ::log::Log::log(
                &Shared,
                &::log::Record::builder()
                    .level(level)
                    .target("azlin::persist")
                    .args(format_args!("{text}"))
                    .build(),
            );
        }
        let seen: Vec<(Source, Level, String)> = queued()
            .into_iter()
            .filter(|(_, _, line)| line.contains("shared-marker"))
            .collect();
        assert_eq!(
            seen,
            [
                (Source::Init, Level::Warn, "shared-marker-a".to_string()),
                (Source::Init, Level::Info, "shared-marker-b".to_string()),
            ]
        );
    }

    #[test]
    fn s3ds_lines_reach_the_ring_with_their_level_and_long_ones_are_cut() {
        let long = "L".repeat(super::super::ring::LINE_BYTES.to_usize() * 3);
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
        assert!(
            d.2 <= super::super::ring::LINE_BYTES.to_usize() + 16,
            "{} bytes",
            d.2
        );
    }
}
