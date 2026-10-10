//! A `log` implementation with a RAM ring (served at `/admin/logs`, §4.8) and an event tap for the
//! warnings and errors that go to Turso (`node_events`, §7.8). Lines go to stderr (the serial console).

use std::collections::VecDeque;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

use log::{Level, LevelFilter, Log, Metadata, Record};

/// 4 MiB of recent log lines (§4.8).
const RING_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Event {
    pub at: i64,
    pub level: Level,
    pub kind: String,
    pub message: String,
}

struct Logger {
    prefix: String,
    ring: Mutex<(VecDeque<String>, usize)>,
    events: Mutex<Vec<Event>>,
    to_stderr: bool,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = crate::util::now();
        let line = format!(
            "{} {:<5} {}{}\n",
            azlin_proto::time::rfc3339(now),
            record.level(),
            self.prefix,
            record.args()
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
        if record.level() <= Level::Warn {
            // `target` doubles as the event kind when it is one of ours (`azlin::<kind>`).
            let kind = record
                .target()
                .strip_prefix("azlin::")
                .unwrap_or("log")
                .to_string();
            if let Ok(mut ev) = self.events.lock() {
                if ev.len() < 10_000 {
                    ev.push(Event {
                        at: now,
                        level: record.level(),
                        kind,
                        message: record.args().to_string(),
                    });
                }
            }
        }
    }

    fn flush(&self) {}
}

/// Installs the logger once. `prefix` is printed before every line (`[n1] `).
pub fn init(prefix: &str, level: LevelFilter, to_stderr: bool) {
    let logger = Logger {
        prefix: prefix.to_string(),
        ring: Mutex::new((VecDeque::new(), 0)),
        events: Mutex::new(Vec::new()),
        to_stderr,
    };
    if LOGGER.set(logger).is_ok() {
        if let Some(l) = LOGGER.get() {
            let _ = log::set_logger(l);
            log::set_max_level(level);
        }
    }
}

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

/// On the image (s3d's parent is init), the kernel log joins the ring so `/admin/logs` shows disk and
/// network errors next to our own lines (§4.8); kernel warnings and errors also become `node_events`
/// of kind `kernel`. `/dev/kmsg` records read `<prio>,<seq>,<usec>,<flags>;<message>`.
pub fn tail_kmsg() {
    #[cfg(target_os = "linux")]
    tail_kmsg_linux();
}

/// [`tail_kmsg`] on Linux: one record parser, init's (`init::parse::kmsg_record`, RINIT17 O7).
#[cfg(target_os = "linux")]
fn tail_kmsg_linux() {
    if std::os::unix::process::parent_id() != 1 {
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
                if level <= Level::Warn && !msg.starts_with("azlin-init:") {
                    if let Some(l) = LOGGER.get() {
                        if let Ok(mut ev) = l.events.lock() {
                            if ev.len() < 10_000 {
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
            }
        });
    if let Err(e) = spawned {
        log::error!(target: "azlin::kmsg", "the kernel log reader did not start: {e}");
    }
}

/// The ring's contents, oldest first.
pub fn ring() -> String {
    LOGGER
        .get()
        .and_then(|l| l.ring.lock().ok().map(|r| r.0.iter().cloned().collect()))
        .unwrap_or_default()
}

/// Takes the pending warn/error events (for the Turso reporter).
pub fn take_events() -> Vec<Event> {
    LOGGER
        .get()
        .and_then(|l| l.events.lock().ok().map(|mut e| std::mem::take(&mut *e)))
        .unwrap_or_default()
}

/// Logs an event of `kind` at `level`; `kind` ends up in `node_events.kind`.
#[macro_export]
macro_rules! event {
    ($level:expr, $kind:literal, $($arg:tt)*) => {
        log::log!(target: concat!("azlin::", $kind), $level, $($arg)*)
    };
}

pub fn level_from_env() -> LevelFilter {
    match std::env::var("AZLIN_LOG").as_deref() {
        Ok("trace") => LevelFilter::Trace,
        Ok("debug") => LevelFilter::Debug,
        Ok("warn") => LevelFilter::Warn,
        Ok("error") => LevelFilter::Error,
        _ => LevelFilter::Info,
    }
}
