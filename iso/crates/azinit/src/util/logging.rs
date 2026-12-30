//! The logger of s3d and of azctl's long-running services, for the `log` crate. Every line goes
//! into a RAM ring, which s3d serves at `/admin/logs`, and to stderr when asked. On the image,
//! s3d's stderr is a pipe that init copies into its log ring and onto the console. Warnings and
//! errors are also kept as events, which s3d reports to Turso's `node_events` table after
//! [`EVENT_SCRUB`] took out what belongs to a customer.

use std::collections::hash_map::RandomState;
use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock, RwLock};

use log::{Level, LevelFilter, Log, Metadata, Record};

/// The RAM ring keeps the most recent 4 MiB of log lines.
const RING_BYTES: usize = 4 * 1024 * 1024;

/// What the default panic hook prints in the middle of a line (`thread 'x' panicked at
/// src/a.rs:1:5:`): the mark of a panic in s3d's stderr. init classifies such a line as an error
/// (`init::parse::s3d_level`), and the chaos harness scans the nodes' logs for it (REVIEW28
/// C3-TS11: a node that panicked and was started again by init hid its crash from every scenario).
pub const PANIC_MARK: &str = " panicked at ";

/// A warning or an error, waiting to be reported to `node_events`.
#[derive(Debug, Clone)]
pub struct Event {
    /// Unix seconds, with the dev clock offset.
    pub at: i64,
    /// Warn or Error.
    pub level: Level,
    /// The `node_events.kind` column: the `<kind>` of an `azlin::<kind>` log target, `kernel` for
    /// kernel lines, or `log` for any other target.
    pub kind: String,
    /// The log line's text.
    pub message: String,
}

struct Logger {
    /// Printed before every line, like `[n1] `, so the lines of several processes in one terminal
    /// can be told apart.
    prefix: String,
    /// The recent lines and their total bytes, at most [`RING_BYTES`]. Read by [`ring`].
    ring: Mutex<(VecDeque<String>, usize)>,
    /// Warnings and errors not yet taken by [`take_events`], at most [`EVENTS_MAX`].
    events: Mutex<EventBuf>,
    /// Whether lines also go to stderr.
    to_stderr: bool,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// The most warnings and errors waiting for [`take_events`], so a flood while Turso is unreachable
/// cannot grow the buffer without bound.
pub const EVENTS_MAX: usize = 10_000;

/// The warnings and errors waiting for the Turso reporter, and how many did not fit.
#[derive(Debug, Default)]
pub struct EventBuf {
    items: Vec<Event>,
    /// Events past [`EVENTS_MAX`] since the last [`EventBuf::take`] (LEDGER ST-17).
    dropped: u64,
}

impl EventBuf {
    /// Keeps `e` while fewer than [`EVENTS_MAX`] wait; counts it otherwise.
    pub fn push(&mut self, e: Event) {
        if self.items.len() < EVENTS_MAX {
            self.items.push(e);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// The waiting events as they stand, none taken and no `events_dropped` summary made: what a
    /// reader that only looks (`GET /admin/events`) sees. A GET that took them emptied the buffer
    /// the heartbeat reports from (REVIEW28 B2-5).
    pub fn peek(&self) -> Vec<Event> {
        self.items.clone()
    }

    /// Takes every waiting event, and one `events_dropped` warning when some did not fit.
    pub fn take(&mut self) -> Vec<Event> {
        let mut v = std::mem::take(&mut self.items);
        let dropped = std::mem::take(&mut self.dropped);
        if dropped > 0 {
            v.push(Event {
                at: crate::util::now(),
                level: Level::Warn,
                kind: "events_dropped".into(),
                message: format!(
                    "{dropped} log event(s) dropped: the buffer holds {EVENTS_MAX} while Turso does not take them"
                ),
            });
        }
        v
    }
}

/// Whether a line of `target` at `level` is logged under the level filter `max`. Our own lines
/// (`azlin::<kind>` and the crates `azinit`, `azctl`, `azlin_*`) at the filter's level; every
/// other crate's (a dependency: iroh's and quinn's spans, hyper, rustls, openraft) its warnings
/// and errors only, unless the operator asks for debug (node.toml `log_level`, LEDGER ST-07).
pub fn keeps(target: &str, level: Level, max: LevelFilter) -> bool {
    if level > max {
        return false;
    }
    let krate = target.split("::").next().unwrap_or(target);
    let own = krate.starts_with("azlin") || krate == "azinit" || krate == "azctl";
    own || level <= Level::Warn || max >= LevelFilter::Debug
}

/// Crates whose warnings and errors are each about one client's request (s3s writes a line for
/// every request it answers with an error): kept in the log, never a `node_events` row. The
/// request counters say how many failed (`block_stats`, the watcher's error-rate page); as
/// events, a drive over its share flooded the queue with a row per refusal and pushed out what
/// the operator needs (CHAOSSTORE28: about 4 000 SlowDown answers became 8 000 `log` errors).
const PER_REQUEST_CRATES: &[&str] = &["s3s"];

/// Whether a warning or error logged under `target` becomes a `node_events` row.
pub fn reports_event(target: &str) -> bool {
    let krate = target.split("::").next().unwrap_or(target);
    !PER_REQUEST_CRATES.contains(&krate)
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        keeps(m.target(), m.level(), log::max_level())
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = crate::util::now();
        let line = format_line(
            azlin_proto::units::UnixSecs::new(now),
            record.level(),
            &self.prefix,
            record.args(),
        );
        if self.to_stderr {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        if let Ok(mut ring) = self.ring.lock() {
            ring.1 += line.len();
            ring.0.push_back(line);
            while ring.1 > RING_BYTES {
                if let Some(old) = ring.0.pop_front() {
                    ring.1 -= old.len();
                }
            }
        }
        if record.level() <= Level::Warn && reports_event(record.target()) {
            // `target` doubles as the event kind when it is one of ours (`azlin::<kind>`).
            let kind = record
                .target()
                .strip_prefix("azlin::")
                .unwrap_or("log")
                .to_string();
            let e = Event {
                at: now,
                level: record.level(),
                kind,
                message: record.args().to_string(),
            };
            #[cfg(test)]
            {
                TAP.with(|t| {
                    if let Some(v) = t.borrow_mut().as_mut() {
                        v.push(e.clone());
                    }
                });
                watched(&e);
            }
            if let Ok(mut ev) = self.events.lock() {
                ev.push(e);
            }
        }
    }

    fn flush(&self) {}
}

/// A process's log scrubber ([`super::scrub`]) with its state: the public addresses it leaves
/// readable and the key of its address tags. init has one for its log ring, s3d one for the
/// events it reports to `node_events` ([`EVENT_SCRUB`]).
pub struct Scrubber {
    /// The public addresses kept readable: the node's own and the other nodes of its block. Every
    /// other public address becomes a tag. At most [`KEEP_MAX`].
    keep: RwLock<Vec<IpAddr>>,
    /// The key of the address tags, random per process, so nobody can work out which address a
    /// tag stands for by hashing every address. One client's lines still share a tag.
    tag_key: OnceLock<RandomState>,
}

/// The allow file comes from logship, which runs as s3d's user, so the kept list is capped.
const KEEP_MAX: usize = 1024;

/// logship's list of the block's node addresses, one per line, for the scrubbers to keep.
pub const LOGSHIP_ALLOW_FILE: &str = crate::contract::files::LOGSHIP_ALLOW;

impl Scrubber {
    pub const fn new() -> Scrubber {
        Scrubber {
            keep: RwLock::new(Vec::new()),
            tag_key: OnceLock::new(),
        }
    }

    pub fn keep_addresses(&self, addrs: &[IpAddr]) {
        let mut k = self.keep.write().unwrap_or_else(|p| p.into_inner());
        for a in addrs {
            if k.len() < KEEP_MAX && !k.contains(a) {
                k.push(*a);
            }
        }
    }

    /// Adds the addresses in `path`, one per line ([`LOGSHIP_ALLOW_FILE`]). logship runs as s3d's
    /// user, so the file is read with a size cap and lines that are not addresses are ignored.
    pub fn keep_allow_file(&self, path: &std::path::Path) {
        let Ok(text) = crate::util::safe_fs::read_regular_string(path, 64 * 1024) else {
            return; // Not there yet: logship writes it once it has reached Turso.
        };
        let addrs: Vec<IpAddr> = text.lines().filter_map(|l| l.trim().parse().ok()).collect();
        self.keep_addresses(&addrs);
    }

    /// `line` with secrets, object keys, e-mail addresses and customer addresses replaced.
    pub fn scrub(&self, line: &str) -> String {
        let keep = |ip: IpAddr| self.keep.read().map(|k| k.contains(&ip)).unwrap_or(false);
        let tag = |bytes: &[u8]| {
            let mut h = self.tag_key.get_or_init(RandomState::new).build_hasher();
            h.write(bytes);
            format!("{:06x}", h.finish() & 0xff_ffff)
        };
        super::scrub::scrub(line, &keep, &tag)
    }
}

impl Default for Scrubber {
    fn default() -> Scrubber {
        Scrubber::new()
    }
}

/// s3d's scrubber for `node_events`: every event passes it before it is queued for Turso.
pub static EVENT_SCRUB: Scrubber = Scrubber::new();

#[cfg(test)]
thread_local! {
    /// The events this thread logged since [`tap`], for its test.
    static TAP: std::cell::RefCell<Option<Vec<Event>>> = const { std::cell::RefCell::new(None) };
}

/// Test seam: installs the logger (once per process) and from now on keeps the events this
/// thread logs for [`tapped`]. The buffer [`take_events`] drains is shared by every test of the
/// process; this one is the thread's own.
#[cfg(test)]
pub fn tap() {
    init("", LevelFilter::Info, false);
    TAP.with(|t| *t.borrow_mut() = Some(Vec::new()));
}

/// The open [`Watch`]es: what each one waits for, and what came.
#[cfg(test)]
static WATCHES: Mutex<Vec<(std::sync::Arc<str>, Vec<Event>)>> = Mutex::new(Vec::new());

/// The events whose message begins with a certain text, from every thread, while this lives. For a test whose event is logged on
/// another thread, e.g. by the writer of a disk, where [`tap`] does not hear it. No other test can take them away, as it can
/// with [`take_events`], which empties one list for the whole process.
#[cfg(test)]
pub struct Watch(std::sync::Arc<str>);

#[cfg(test)]
impl Watch {
    /// `start` must be a text that only this test's events begin with, e.g. the name of a disk that no other test opens.
    pub fn new(start: &str) -> Watch {
        init("", LevelFilter::Info, false);
        let start: std::sync::Arc<str> = start.into();
        let mut all = WATCHES.lock().unwrap_or_else(|p| p.into_inner());
        assert!(
            all.iter().all(|(other, _)| *other != start),
            "two tests watch for {start}"
        );
        all.push((start.clone(), Vec::new()));
        Watch(start)
    }

    /// What has come so far.
    pub fn events(&self) -> Vec<Event> {
        let all = WATCHES.lock().unwrap_or_else(|p| p.into_inner());
        let mine = all.iter().find(|(start, _)| *start == self.0);
        mine.map(|(_, events)| events.clone()).unwrap_or_default()
    }
}

#[cfg(test)]
impl Drop for Watch {
    fn drop(&mut self) {
        let mut all = WATCHES.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|(start, _)| *start != self.0);
    }
}

#[cfg(test)]
fn watched(e: &Event) {
    let mut all = WATCHES.lock().unwrap_or_else(|p| p.into_inner());
    for (start, events) in all.iter_mut() {
        if e.message.starts_with(&**start) {
            events.push(e.clone());
        }
    }
}

/// The events [`tap`] kept on this thread; the tap is off again.
#[cfg(test)]
pub fn tapped() -> Vec<Event> {
    TAP.with(|t| t.borrow_mut().take().unwrap_or_default())
}

/// Installs the logger once. `prefix` is printed before every line (`[n1] `).
pub fn init(prefix: &str, level: LevelFilter, to_stderr: bool) {
    let logger = Logger {
        prefix: prefix.to_string(),
        ring: Mutex::new((VecDeque::new(), 0)),
        events: Mutex::new(EventBuf::default()),
        to_stderr,
    };
    if LOGGER.set(logger).is_ok() {
        if let Some(l) = LOGGER.get() {
            let _ = log::set_logger(l);
            log::set_max_level(level);
        }
    }
}

#[cfg(target_os = "linux")]
fn push_ring(line: String) {
    let Some(l) = LOGGER.get() else { return };
    if let Ok(mut ring) = l.ring.lock() {
        ring.1 += line.len();
        ring.0.push_back(line);
        while ring.1 > RING_BYTES {
            if let Some(old) = ring.0.pop_front() {
                ring.1 -= old.len();
            }
        }
    }
}

/// On the image, where s3d's parent is init, the kernel log joins the ring, so `/admin/logs` shows
/// disk and network errors next to s3d's own lines. Kernel warnings and errors also become
/// `node_events` of kind `kernel`. `/dev/kmsg` records look like
/// `<prio>,<seq>,<usec>,<flags>;<message>`.
pub fn tail_kmsg() {
    #[cfg(target_os = "linux")]
    tail_kmsg_linux();
}

/// [`tail_kmsg`] on Linux. It uses init's record parser (`init::parse::kmsg_record`), so there is
/// only one.
#[cfg(target_os = "linux")]
fn tail_kmsg_linux() {
    // under the image's init only, as the platform was decided at start (ARCH27 RF7)
    if !crate::s3d::platform::Platform::current().under_init() {
        return;
    }
    let Ok(f) = std::fs::File::open("/dev/kmsg") else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("kmsg".into())
        .spawn(move || {
            use std::io::BufRead;
            let mut r = std::io::BufReader::new(f);
            let mut buf = String::new();
            loop {
                buf.clear();
                match r.read_line(&mut buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    // EPIPE: the ring overran us; the next read continues from the oldest line
                    Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => continue,
                    Err(_) => break,
                }
                let Some(rec) = crate::init::parse::kmsg_record(buf.trim_end()) else {
                    continue;
                };
                let msg = rec.message;
                let level = match rec.level {
                    0..=3 => Level::Error,
                    4 => Level::Warn,
                    _ => Level::Info,
                };
                push_ring(format!(
                    "[{:>8.3}] {:<5} kernel: {msg}\n",
                    rec.usec as f64 / 1e6,
                    level
                ));
                if level <= Level::Warn && rec.from_kernel() {
                    if let Some(l) = LOGGER.get() {
                        if let Ok(mut ev) = l.events.lock() {
                            ev.push(Event {
                                at: crate::util::now(),
                                level,
                                kind: "kernel".into(),
                                message: msg.to_string(),
                            });
                        }
                    }
                }
            }
        });
    if let Err(e) = spawned {
        log::error!(target: "azlin::kmsg", "the kernel log reader did not start: {e}");
    }
}

/// The ring's contents, oldest first, for `/admin/logs`: each line through [`EVENT_SCRUB`], as
/// the events and init's shipped lines, because it leaves the node (ENTERPRISE27 M27). The ring
/// itself keeps the lines whole: customer addresses stay in RAM.
pub fn ring() -> String {
    let lines: Vec<String> = LOGGER
        .get()
        .and_then(|l| l.ring.lock().ok().map(|r| r.0.iter().cloned().collect()))
        .unwrap_or_default();
    lines.iter().map(|l| EVENT_SCRUB.scrub(l)).collect()
}

/// The pending warn/error events as they stand, none taken: the reporter's buffer is read, not
/// emptied ([`EventBuf::peek`]).
pub fn peek_events() -> Vec<Event> {
    LOGGER
        .get()
        .and_then(|l| l.events.lock().ok().map(|e| e.peek()))
        .unwrap_or_default()
}

/// Takes the pending warn/error events (for the Turso reporter). Not for a test: it takes the events of all others too ([`tap`] and
/// [`Watch`] hear only the test's own).
pub fn take_events() -> Vec<Event> {
    LOGGER
        .get()
        .and_then(|l| l.events.lock().ok().map(|mut e| e.take()))
        .unwrap_or_default()
}

/// Logs an event of `kind` at `level`; `kind` ends up in `node_events.kind`.
#[macro_export]
macro_rules! event {
    ($level:expr, $kind:literal, $($arg:tt)*) => {
        log::log!(target: concat!("azlin::", $kind), $level, $($arg)*)
    };
}

/// The environment variable that sets the log level of azctl's own programs. A node reads it from
/// its node.toml ([`level_for`]).
pub const LOG_ENV: &str = "AZLIN_LOG";

/// The level a node logs with: node.toml's `log_level`.
pub fn level_for(level: azlin_proto::node_toml::LogLevel) -> LevelFilter {
    use azlin_proto::node_toml::LogLevel;
    match level {
        LogLevel::Error => LevelFilter::Error,
        LogLevel::Warn => LevelFilter::Warn,
        LogLevel::Info => LevelFilter::Info,
        LogLevel::Debug => LevelFilter::Debug,
        LogLevel::Trace => LevelFilter::Trace,
    }
}

/// The level from `AZLIN_LOG` (`trace`, `debug`, `warn`, `error`); info when unset or unknown.
pub fn level_from_env() -> LevelFilter {
    level_of(std::env::var(LOG_ENV).ok().as_deref())
}

/// The level `value` of [`LOG_ENV`] names (`trace`, `debug`, `warn`, `error`); info when it is
/// unset or unknown.
pub fn level_of(value: Option<&str>) -> LevelFilter {
    match value {
        Some("trace") => LevelFilter::Trace,
        Some("debug") => LevelFilter::Debug,
        Some("warn") => LevelFilter::Warn,
        Some("error") => LevelFilter::Error,
        _ => LevelFilter::Info,
    }
}

/// One line of the log as the process prints it on stderr (init copies the lines of its children
/// into the log ring and reads the level from the second word, [`crate::init::parse::s3d_level`]):
/// the time, the level in five columns, the process's prefix, the text, a newline.
pub fn format_line(
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
    level: Level,
    prefix: &str,
    args: &std::fmt::Arguments<'_>,
) -> String {
    format!(
        "{} {:<5} {}{}\n",
        azlin_proto::time::rfc3339(now.get()),
        level,
        prefix,
        args
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The literal `"kind"` right after `rest` (spaces and line breaks skipped).
    fn literal(rest: &str) -> Option<String> {
        let rest = rest.trim_start().strip_prefix('"')?;
        let k = &rest[..rest.find('"')?];
        (!k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
            .then(|| k.to_string())
    }

    /// The event kinds a source file writes: `azlin::<kind>` log targets, `event!(level,
    /// "<kind>", ..)`, an `EventKind::<Kind>` (`status_event` takes one) and `kind:
    /// "<kind>".into()` events.
    fn kinds_in(src: &str) -> Vec<String> {
        // the code as the shared source gates read it: test items and comments blanked wherever they
        // stand, so the code below a test module is read (X-DELTA-OPS-CMD-10)
        let code = azlin_proto::pins::gate::code(src);
        let code = code.as_str();
        let mut out = Vec::new();
        for (i, _) in code.match_indices("target: \"azlin::") {
            let rest = &code[i + "target: \"azlin::".len()..];
            let k: String = rest
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            if !k.is_empty() {
                out.push(k);
            }
        }
        for (i, _) in code.match_indices("EventKind::") {
            let ident: String = code[i + "EventKind::".len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            if let Some(k) = azlin_proto::events::EventKind::ALL
                .iter()
                .find(|k| format!("{k:?}") == ident)
            {
                out.push(k.as_str().to_string());
            }
        }
        for (i, _) in code.match_indices("event!(") {
            let rest = &code[i + "event!(".len()..];
            if let Some(comma) = rest.find(',') {
                out.extend(literal(&rest[comma + 1..]));
            }
        }
        for (i, _) in code.match_indices("kind: \"") {
            let rest = &code[i + "kind: ".len()..];
            if let Some(k) = literal(rest) {
                if rest[k.len() + 2..].starts_with(".into()") {
                    out.push(k);
                }
            }
        }
        out
    }

    /// ARCH27 RF1 (K9-8, K9-10): a kind the node writes is an [`EventKind`], so the watcher's
    /// rules and the harness name only kinds that exist, and every node kind of the enum is
    /// written somewhere (the harness waited for `pg_degraded` and `disk_refused`, which nothing
    /// emitted).
    #[test]
    fn every_event_kind_the_node_writes_is_an_event_kind() {
        use azlin_proto::events::{EventKind, Origin};
        use std::path::Path;
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        walk(&root, &mut files);
        let mut written = std::collections::BTreeSet::new();
        for f in &files {
            let name = f.to_string_lossy();
            if name.ends_with("_tests.rs")
                || name.contains("/tests/")
                || name.contains("/review27/")
            {
                continue;
            }
            written.extend(kinds_in(&std::fs::read_to_string(f).unwrap()));
        }
        // a warning of another target is an event of kind `log` (the logger's fallback: the test
        // `chaosstore28_a_failed_request_is_logged_but_no_event` logs one and reads the kind from the
        // tap; a text check of this file's own source stood for it here)
        written.insert("log".to_string());
        let unknown: Vec<&String> = written
            .iter()
            .filter(|k| EventKind::parse(k).is_none())
            .collect();
        assert!(
            unknown.is_empty(),
            "kinds the node writes that are no EventKind: {unknown:?}"
        );
        let silent: Vec<&str> = EventKind::ALL
            .iter()
            .filter(|k| k.origin() == Origin::Node && !written.contains(k.as_str()))
            .map(|k| k.as_str())
            .collect();
        assert!(
            silent.is_empty(),
            "EventKinds no node code writes: {silent:?}"
        );
    }

    /// X-DELTA-OPS-CMD-10: the scan reads the code below a test module and what stands between two,
    /// takes a crate attribute that names `test` for no test module, and leaves out a test module's
    /// own kinds and a comment. The cut it replaced ended a file at its first inline `#[cfg(test)] mod`
    /// (`init/net.rs` has one at line 488 and production code for 800 lines below it), so a kind
    /// written below one (the planted violation) was never seen.
    #[test]
    fn x_delta_ops_cmd_10_the_event_kind_scan_reads_past_a_test_module_and_not_into_one() {
        let below = "#[cfg(test)]\nmod tests {\n    fn t() {}\n}\nfn later() {\n    log::warn!(target: \"azlin::bogus_kind\", \"x\");\n    let k = EventKind::Disk;\n    event!(Level::Warn, \"gc\", \"y\");\n    let e = Event { kind: \"log\".into(), ..d };\n}\n";
        assert_eq!(kinds_in(below), ["bogus_kind", "disk", "gc", "log"]);
        let declared = "#[cfg(test)]\nmod tests;\nfn later() { log::warn!(target: \"azlin::bogus_kind\", \"x\"); }\n";
        assert_eq!(kinds_in(declared), ["bogus_kind"]);
        let inside = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() { log::warn!(target: \"azlin::in_a_test\", \"x\"); }\n}\n// log::warn!(target: \"azlin::in_a_comment\", \"x\");\n";
        assert!(kinds_in(inside).is_empty(), "{:?}", kinds_in(inside));
        let between = "#![cfg_attr(test, allow(dead_code))]\n#[cfg(test)]\nmod a {}\nfn f() { log::warn!(target: \"azlin::first\", \"x\"); }\n#[cfg(test)]\nmod b { fn t() { log::warn!(target: \"azlin::second\", \"x\"); } }\nfn g() { log::warn!(target: \"azlin::third\", \"x\"); }\n";
        assert_eq!(kinds_in(between), ["first", "third"]);
        // the real file: production code (`apply_lease`, `configure`) stands below its first test module
        let net = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/init/net.rs"),
        )
        .unwrap();
        let read = azlin_proto::pins::gate::code(&net);
        assert!(
            read.contains("pub fn apply_lease(") && read.contains("pub fn configure("),
            "the code below init/net.rs's first test module is read"
        );
    }

    #[test]
    fn a_scrubber_keeps_the_block_s_addresses_and_tags_every_other_public_one() {
        let s = Scrubber::new();
        let dir = tempfile::tempdir().unwrap();
        let allow = dir.path().join("allow");
        std::fs::write(&allow, "94.130.10.1\nnot an address\n").unwrap();
        s.keep_allow_file(&allow);
        let out = s.scrub("from 94.130.10.1 and 93.184.216.34 and 93.184.216.34");
        assert!(out.contains("94.130.10.1"), "{out}");
        assert!(!out.contains("93.184.216.34"), "{out}");
        let tags: Vec<&str> = out
            .split_whitespace()
            .filter(|w| w.starts_with("ip:"))
            .collect();
        assert_eq!(tags.len(), 2, "{out}");
        assert_eq!(tags[0], tags[1], "one client, one tag within a process");
    }

    /// `/admin/logs` serves the ring: it leaves the node, so it carries no customer address, object
    /// key or secret, as `node_events` and init's shipped lines do not (ENTERPRISE27 M27).
    #[test]
    fn the_ring_admin_logs_serves_is_scrubbed() {
        init("", LevelFilter::Info, false);
        log::warn!(target: "azlin::m27", "m27-marker GET d-7f3a/holiday/passport.jpg from 93.184.216.34 authorization: Bearer abcdefghij0123");
        let ring = ring();
        let line = ring
            .lines()
            .find(|l| l.contains("m27-marker"))
            .expect("the line is in the ring");
        assert!(!line.contains("93.184.216.34"), "{line}");
        assert!(!line.contains("passport.jpg"), "{line}");
        assert!(!line.contains("abcdefghij0123"), "{line}");
    }

    /// REVIEW28 B2-5: `GET /admin/events` took the buffer the heartbeat reports from, so a person
    /// looking at the node within the 10 to 30 s before a beat emptied it, and the events never
    /// reached Turso. A look is a copy: every look sees the same events, and the reporter still
    /// takes them afterwards; nothing is counted as dropped by looking.
    #[test]
    fn reading_the_pending_events_takes_none() {
        let mut b = EventBuf::default();
        let ev = |msg: &str| Event {
            at: 1,
            level: Level::Warn,
            kind: "probe".into(),
            message: msg.into(),
        };
        b.push(ev("first"));
        b.push(ev("second"));
        for look in 0..3 {
            let seen: Vec<String> = b.peek().into_iter().map(|e| e.message).collect();
            assert_eq!(seen, ["first", "second"], "look {look}");
        }
        let taken = b.take();
        assert_eq!(taken.len(), 2, "the reporter still takes them");
        assert!(b.peek().is_empty(), "and then there is nothing to look at");
        // a flood past the bound is not a thing a look reports
        let mut full = EventBuf::default();
        for i in 0..EVENTS_MAX + 3 {
            full.push(ev(&format!("m{i}")));
        }
        assert_eq!(full.peek().len(), EVENTS_MAX, "no summary row from a look");
        assert!(full.take().iter().any(|e| e.kind == "events_dropped"));
    }

    /// A flood past the buffer's bound is counted, and the count reaches Turso with the next
    /// events, as the status events' does (LEDGER ST-17).
    #[test]
    fn events_past_the_bound_are_counted_and_reported() {
        let mut b = EventBuf::default();
        let ev = |i: usize| Event {
            at: 1,
            level: Level::Warn,
            kind: "log".into(),
            message: format!("w{i}"),
        };
        for i in 0..EVENTS_MAX + 7 {
            b.push(ev(i));
        }
        let taken = b.take();
        assert_eq!(taken.len(), EVENTS_MAX + 1, "the events and one count");
        let last = taken.last().unwrap();
        assert_eq!(last.kind, "events_dropped");
        assert!(last.message.starts_with("7 "), "{}", last.message);
        assert!(b.take().is_empty(), "the count is reported once");
    }

    /// A dependency's info lines (iroh's and quinn's spans) stay out of the ring and the log
    /// unless the operator asks for debug; its warnings and errors still count (LEDGER ST-07).
    #[test]
    fn a_dependency_logs_warnings_only_unless_debug_is_asked_for() {
        let info = LevelFilter::Info;
        assert!(keeps("azlin::upgrade", Level::Info, info));
        assert!(keeps("azinit::s3d::raft", Level::Info, info));
        assert!(keeps("azctl::lb", Level::Info, info));
        assert!(keeps("azlin_token::upkeep", Level::Info, info));
        assert!(!keeps("iroh::magicsock", Level::Info, info));
        assert!(!keeps("quinn_proto::connection", Level::Info, info));
        assert!(keeps("quinn_proto::connection", Level::Warn, info));
        assert!(keeps("openraft::core", Level::Error, info));
        assert!(keeps("iroh::magicsock", Level::Debug, LevelFilter::Debug));
        assert!(!keeps("azlin::upgrade", Level::Debug, info));
    }

    /// CHAOSSTORE28: every request s3s answered with an error (a drive over its share: about
    /// 4 000 SlowDown answers) became a `log` error event, and the flood pushed the operator's
    /// events out. s3s's lines stay in the log only; ours and other crates' warnings still report.
    #[test]
    fn chaosstore28_a_failed_request_is_logged_but_no_event() {
        tap();
        log::error!(target: "s3s::ops", "failed to prepare err=SlowDown");
        log::error!(target: "azlin::disk_attention", "azlin-data9: should drain");
        log::warn!(target: "openraft::core", "a vote timed out");
        let kinds: Vec<String> = tapped().into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["disk_attention", "log"], "{kinds:?}");
        assert!(!reports_event("s3s::service"));
        assert!(reports_event("azlin::repair_finished"));
    }

    /// init's logship writes the allow file where s3d's event scrubber reads it.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_event_scrubber_reads_the_allow_file_logship_writes() {
        assert_eq!(
            std::path::Path::new(crate::init::LOGSHIP_DIR).join(crate::init::logship::ALLOW_FILE),
            std::path::Path::new(LOGSHIP_ALLOW_FILE)
        );
    }
}
