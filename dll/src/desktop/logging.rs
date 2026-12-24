//! Logging initialization (via `fern`) and panic hook setup with backtrace formatting.

use core::sync::atomic::{AtomicBool, Ordering};

use azul_core::{log_filter, rust_log::RustLog};
use log::LevelFilter;

use super::panic_hooks::Report;

/// Whether to show a message box to the user when a panic occurs.
pub(super) static SHOULD_ENABLE_PANIC_HOOK: AtomicBool = AtomicBool::new(false);

/// Set while [`set_up_panic_hooks`]'s hook runs, so a panic raised inside it (the modal pumps
/// messages, which re-enters application code) only logs.
static HOOK_RUNNING: AtomicBool = AtomicBool::new(false);

struct ResetOnDrop;

impl Drop for ResetOnDrop {
    fn drop(&mut self) {
        HOOK_RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Escape `<` and `>` so the panic dialog text renders as literal characters
/// in `tinyfiledialogs` on Linux, which interprets the body as Pango markup.
/// `&` is intentionally not escaped: doing so would double-escape any entity
/// references that are already present in the input.
#[cfg(any(target_os = "linux", test))]
fn escape_dialog_html(s: &str) -> String {
    s.replace('<', "&lt;").replace('>', "&gt;")
}

/// Most lines the fatal-error dialog shows before it summarises the rest.
#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
const DIALOG_MAX_LINES: usize = 30;
/// Longest line the fatal-error dialog shows; longer ones are cut.
#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
const DIALOG_MAX_LINE_CHARS: usize = 160;

/// Truncates a fatal-error report so the non-scrolling error dialog fits on screen
/// (the full report is still written to the log).
#[cfg(any(not(any(target_os = "android", target_os = "ios")), test))]
fn bounded_dialog_text(report: &str) -> String {
    let lines: Vec<&str> = report.lines().collect();
    let mut out: Vec<String> = lines
        .iter()
        .take(DIALOG_MAX_LINES)
        .map(|line| {
            if line.chars().count() > DIALOG_MAX_LINE_CHARS {
                let cut: String = line.chars().take(DIALOG_MAX_LINE_CHARS).collect();
                format!("{cut}…")
            } else {
                (*line).to_string()
            }
        })
        .collect();
    if lines.len() > DIALOG_MAX_LINES {
        out.push(String::new());
        out.push(format!(
            "… {} more line(s). The complete report was written to the log (stderr, or the \
             file named by AZ_LOG_FILE).",
            lines.len() - DIALOG_MAX_LINES
        ));
    }
    out.join("\r\n")
}

/// Configures the global logger using `fern` to write to stdout at the given level.
#[cfg(all(feature = "fern_logger", not(feature = "pyo3_logger")))]
pub fn set_up_logging(log_level: LevelFilter) {
    use std::error::Error;

    use fern::InitError;

    /// Sets up the global logger
    fn set_up_logging_internal(log_level: LevelFilter) -> Result<(), InitError> {
        fern::Dispatch::new()
            .format(|out, message, record| {
                out.finish(format_args!(
                    "[{}][{}] {}",
                    record.level(),
                    record.target(),
                    message
                ))
            })
            .level(log_level)
            .chain(::std::io::stdout())
            .apply()?;
        Ok(())
    }

    match set_up_logging_internal(log_level) {
        Ok(_) => {}
        Err(e) => match e {
            InitError::Io(e) => {
                println!(
                    "[WARN] Logging IO init error: \r\nkind: \
                     {:?}\r\n\r\ndescription:\r\n{}\r\n\r\ncause:\r\n{:?}\r\n",
                    e.kind(),
                    e,
                    e.source()
                );
            }
            InitError::SetLoggerError(_) => {}
        },
    }
}

/// Installs the panic hook that prints to stdout, logs to file and shows an error dialog, as far as the
/// app asked for it (`panic_hooks::Report`). Called by `panic_hooks::stand` alone.
pub(super) fn set_up_panic_hooks() {
    use std::panic::{self, PanicInfo};

    use backtrace::{Backtrace, BacktraceFrame};

    fn panic_fn(panic_info: &PanicInfo, unattended: bool) {
        use std::thread;

        let payload = panic_info.payload();
        let location = panic_info.location();

        let payload_str = format!("{:?}", payload);
        let panic_str = payload
            .downcast_ref::<String>()
            .map(|s| s.as_ref())
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or(payload_str.as_str());

        let location_str = location.map(|loc| format!("{} at line {}", loc.file(), loc.line()));
        let backtrace_str_old = format_backtrace(&Backtrace::new());
        let backtrace_str = backtrace_str_old
            .lines()
            .filter(|l| !l.is_empty())
            .collect::<Vec<&str>>()
            .join("\r\n");
        // let backtrace_str = "";
        let thread = thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed thread>");

        let error_str = format!(
            "An unexpected panic occurred, the program has to exit.\r\nPlease report this error \
             and attach the log file found in the directory of the executable.\r\n\r\nThe error \
             occurred in: {} in thread {}\r\n\r\nError \
             information:\r\n{}\r\n\r\nBacktrace:\r\n\r\n{}\r\n",
            location_str.clone().unwrap_or("<unknown location>".to_string()),
            thread_name,
            panic_str,
            backtrace_str
        );

        // Skip recoverable panics and re-entrant panics (the modal pumps the message loop and could re-enter).
        let recovered = crate::desktop::recoverable_panic::in_progress();
        let nested = HOOK_RUNNING.swap(true, Ordering::SeqCst);
        let _reset = ResetOnDrop;
        if recovered || nested {
            log::error!(
                "A panic in {} in thread {} was {}: {}",
                location_str.unwrap_or("<unknown location>".to_string()),
                thread_name,
                if recovered {
                    "caught by the caller, which carries on"
                } else {
                    "raised while reporting another panic and is only logged"
                },
                panic_str
            );
            return;
        }

        // TODO: invoke external app crash handler with the location to the log file
        log::error!("{}", error_str);
        // Mirror to iOS system log because stderr is hidden outside attached debuggers / `simctl launch --console`.
        #[cfg(target_os = "ios")]
        crate::desktop::shell2::ios::system_log(&error_str);

        // Show the error dialog before `panic = "abort"` terminates the process, unless
        // telemetry owns crash reporting or the run is unattended.
        #[cfg(feature = "telemetry")]
        let telemetry_owns_crash = azul_layout::telemetry::crash_reporting_owned_by_telemetry();
        #[cfg(not(feature = "telemetry"))]
        let telemetry_owns_crash = false;
        if SHOULD_ENABLE_PANIC_HOOK.load(Ordering::SeqCst)
            && !telemetry_owns_crash
            && !unattended
        {
            // tfd (tinyfiledialogs) is desktop-only; Android/iOS have no
            // equivalent modal API from a Rust dep. Log to stderr instead;
            // logcat/console will pick it up.
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                let bounded = bounded_dialog_text(&error_str);

                #[cfg(not(target_os = "linux"))]
                let dialog_str = &bounded;

                #[cfg(target_os = "linux")]
                let dialog_str = escape_dialog_html(&bounded);

                tfd::MessageBox::new("Unexpected fatal error", &dialog_str)
                    .with_icon(tfd::MessageBoxIcon::Info)
                    .run_modal();
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            {
                eprintln!("[FATAL] {}", error_str);
            }
        }
    }

    fn format_backtrace(backtrace: &Backtrace) -> String {
        fn format_frame(frame: &BacktraceFrame) -> String {
            use std::ffi::OsStr;

            let ip = frame.ip();
            let symbols = frame.symbols();

            const UNRESOLVED_FN_STR: &str = "unresolved function";

            if symbols.is_empty() {
                return format!("{} @ {:?}", UNRESOLVED_FN_STR, ip);
            }

            symbols
                .iter()
                .map(|symbol| {
                    let mut nice_string = String::new();

                    if let Some(name) = symbol.name() {
                        let name_demangled = format!("{}", name);
                        let name_demangled_new = name_demangled
                            .rsplit("::")
                            .skip(1)
                            .map(|e| e.to_string())
                            .collect::<Vec<String>>();
                        let name_demangled = name_demangled_new
                            .into_iter()
                            .rev()
                            .collect::<Vec<String>>()
                            .join("::");
                        nice_string.push_str(&name_demangled);
                    } else {
                        nice_string.push_str(UNRESOLVED_FN_STR);
                    }

                    let mut file_string = String::new();
                    if let Some(file) = symbol.filename() {
                        let origin_file_name = file
                            .file_name()
                            .unwrap_or(OsStr::new("unresolved file name"))
                            .to_string_lossy();
                        file_string.push_str(&origin_file_name);
                    }

                    if let Some(line) = symbol.lineno() {
                        file_string.push_str(&format!(":{}", line));
                    }

                    if !file_string.is_empty() {
                        nice_string.push_str(" @ ");
                        nice_string.push_str(&file_string);
                        if !nice_string.ends_with("\n") {
                            nice_string.push('\n');
                        }
                    }

                    nice_string
                })
                .collect::<Vec<String>>()
                .join("")
        }

        backtrace
            .frames()
            .iter()
            .map(format_frame)
            .collect::<Vec<String>>()
            .join("\r\n")
    }

    let before = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| match Report::asked() {
        Report::NotAsked => before(panic_info),
        Report::LogOnly => panic_fn(panic_info, true),
        Report::LogAndDialog => panic_fn(panic_info, false),
    }));
}

// Built-in default stderr logger (dependency-free for lean `build-dll` builds without `fern_logger`).
//
// Controlled by `AZ_LOG`, else by `RUST_LOG` with its targets (`azul_core::rust_log`), defaulting to Error
// when neither is set so errors are never silent:
// - unset                                        -> Error
// - `1` / `true` / `on` / `yes` / empty          -> Debug
// - `trace` | `debug` | `info` | `warn` | `error` -> that level
// - `0` / `off` / `false` / `none` / `no`        -> disabled
// Preserves any logger already installed by the host (e.g., pyo3-log, android_logger, env_logger).

/// Returns the built-in logger's maximum level from `azul_core::log_filter::configured_level`
/// (`None` when disabled), matching the shell log gate.
pub(super) fn az_log_level() -> Option<LevelFilter> {
    azul_core::log_filter::configured_level().map(filter_of)
}

const fn filter_of(level: azul_core::log_filter::Level) -> LevelFilter {
    use azul_core::log_filter::Level;
    match level {
        Level::Trace => LevelFilter::Trace,
        Level::Debug => LevelFilter::Debug,
        Level::Info => LevelFilter::Info,
        Level::Warn => LevelFilter::Warn,
        Level::Error => LevelFilter::Error,
    }
}

/// Whether the built-in logger prints a record: with a `RUST_LOG` by the level of its target, without
/// one by the level of the process.
fn prints(rust_log: Option<&RustLog>, max: LevelFilter, metadata: &log::Metadata<'_>) -> bool {
    metadata.level() <= max
        && rust_log.is_none_or(|filter| {
            filter
                .level_of(metadata.target())
                .is_some_and(|level| metadata.level() <= filter_of(level))
        })
}

// Zero-field static logger (`log` builds with default-features off, so `set_boxed_logger` is unavailable).
// Configuration lives in statics and `log::max_level()` handles filtering.
static LOG_COLOR: AtomicBool = AtomicBool::new(false);
static LOG_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
static LOG_TARGETS: std::sync::OnceLock<RustLog> = std::sync::OnceLock::new();
/// True once [`StderrLogger`] is the active `log` sink for this process.
///
/// Tracks specifically whether our own logger is installed (rather than any host logger like
/// `android_logger` or `pyo3-log`) so `log_gate::emit_at` does not duplicate lines to stderr.
static BUILTIN_LOGGER_INSTALLED: AtomicBool =
    AtomicBool::new(false);

struct StderrLogger;
static STDERR_LOGGER: StderrLogger = StderrLogger;

/// Formats a `log::Record` into a log line with optional ANSI color codes, timestamp, target, and location.
fn format_record(record: &log::Record<'_>) -> String {
    let us = LOG_START
        .get()
        .map(|s| s.elapsed().as_micros())
        .unwrap_or(0);
    let color = LOG_COLOR.load(Ordering::Relaxed);
    let lvl = record.level();
    let (col, reset) = if color {
        let c = match lvl {
            log::Level::Error => "\x1b[31m", // red
            log::Level::Warn => "\x1b[33m",  // yellow
            log::Level::Info => "\x1b[32m",  // green
            log::Level::Debug => "\x1b[36m", // cyan
            log::Level::Trace => "\x1b[90m", // bright black
        };
        (c, "\x1b[0m")
    } else {
        ("", "")
    };
    let loc = match (record.file(), record.line()) {
        (Some(f), Some(l)) => {
            // Trim workspace-absolute paths to the file name for readability.
            let short = f.rsplit('/').next().unwrap_or(f);
            format!("  ({}:{})", short, l)
        }
        _ => String::new(),
    };
    format!(
        "{col}[{us:>10}us] [{lvl:<5}] [{target}] {args}{loc}{reset}\n",
        col = col,
        us = us,
        lvl = lvl,
        target = record.target(),
        args = record.args(),
        loc = loc,
        reset = reset,
    )
}

/// Formats and writes one log record in a single `write_all` call under `log_gate::write_stderr_line`
/// to avoid interleaving and per-fragment `write(2)` syscalls (1.5 us vs. 19 us unbuffered).
fn write_record(record: &log::Record<'_>) {
    crate::desktop::shell2::common::log_gate::write_stderr_line(&format_record(record));
}

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        prints(LOG_TARGETS.get(), log::max_level(), metadata)
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        write_record(record);
    }

    fn flush(&self) {
        use std::io::Write;
        let _ = std::io::stderr().flush();
    }
}

/// Installs the built-in stderr logger unless disabled via `AZ_LOG` (idempotent; skips if a
/// host logger is already installed). Disables ANSI colors when `no_color` (`NO_COLOR`) is set.
/// `rust_log` is the `RUST_LOG` of a run without `AZ_LOG`: it chooses the targets.
pub(super) fn init_default_logger(no_color: bool, rust_log: Option<&RustLog>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    // Only attempt the install once per process.
    static TRIED: AtomicBool = AtomicBool::new(false);
    if TRIED.swap(true, Ordering::SeqCst) {
        return;
    }
    let level = match rust_log {
        Some(filter) => filter.max_level().map(filter_of),
        None => az_log_level(),
    };
    let Some(level) = level else {
        // AZ_LOG=off, RUST_LOG=off: stay silent.
        if let Some(filter) = rust_log {
            log_filter::set_min_level(filter.gate_level(log_filter::min_level()));
        }
        return;
    };
    let color = {
        use std::io::IsTerminal;
        // Honor NO_COLOR (https://no-color.org/) and only colorize a real TTY.
        !no_color && std::io::stderr().is_terminal()
    };
    // Stash install-time state for the zero-field static logger.
    let _ = LOG_START.set(std::time::Instant::now());
    LOG_COLOR.store(color, core::sync::atomic::Ordering::Relaxed);
    if let Some(filter) = rust_log {
        let _ = LOG_TARGETS.set(filter.clone());
    }
    // `set_logger` (not the std-only `set_boxed_logger`) takes a &'static dyn Log
    // and works with `log`'s default-features-off build. It fails if the host
    // already installed a logger -- that's fine, theirs wins.
    if log::set_logger(&STDERR_LOGGER).is_ok() {
        BUILTIN_LOGGER_INSTALLED.store(true, core::sync::atomic::Ordering::SeqCst);
        // RUST_LOG opens the engine's gate only now: with a logger of the host nothing changes. The echo is
        // for the records that do not take the `log` facade (a build with the debug server).
        if let Some(filter) = rust_log {
            log_filter::set_min_level(filter.gate_level(log_filter::min_level()));
            if !crate::desktop::shell2::common::log_gate::stderr_explicitly_disabled() {
                log_filter::set_stderr_echo(true);
            }
        }
        log::set_max_level(level);
        log::info!(
            target: "azul",
            "logging enabled at {:?} (AZ_LOG=off to silence, AZ_LOG=trace for everything)",
            level
        );
    }
}

/// Returns true if [`StderrLogger`] will print records at `level` to stderr, allowing
/// `log_gate::emit_at` to avoid duplicate output when our logger is installed (false for host
/// loggers, `AZ_LOG=off`, or filtered levels).
#[must_use]
pub(super) fn builtin_stderr_logger_prints(level: log::Level) -> bool {
    BUILTIN_LOGGER_INSTALLED.load(Ordering::SeqCst) && level <= log::max_level()
}

#[cfg(test)]
mod tests {
    use super::{
        bounded_dialog_text, escape_dialog_html, write_record, DIALOG_MAX_LINES,
        DIALOG_MAX_LINE_CHARS,
    };
    use crate::desktop::shell2::common::log_gate::stderr_capture::Capture;

    /// Verifies each log record is emitted to stderr as a single `write(2)` call.
    #[test]
    fn a_facade_record_is_written_as_one_line_with_one_write() {
        let capture = Capture::start();
        write_record(
            &log::Record::builder()
                .args(format_args!("hello {}", 42))
                .level(log::Level::Warn)
                .target("azul::probe")
                .file(Some("/some/where/file.rs"))
                .line(Some(7))
                .build(),
        );
        let (writes, text) = capture.seen();
        assert_eq!(writes, 1, "{text:?}");
        assert_eq!(text.matches('\n').count(), 1, "{text:?}");
        assert!(text.ends_with('\n'), "{text:?}");
        assert!(text.contains("[WARN ] [azul::probe] hello 42  (file.rs:7)"), "{text:?}");
    }

    /// `RUST_LOG=warn,turso=off,azul::window=debug`: the target decides, not the level of the process.
    #[test]
    fn a_rust_log_chooses_the_records_by_their_target() {
        use log::{Level, LevelFilter, Metadata};
        let filter = super::RustLog::parse("warn,turso=off,azul::window=debug");
        let max = LevelFilter::Debug;
        let says = |filter, target, level| {
            super::prints(filter, max, &Metadata::builder().target(target).level(level).build())
        };
        let filter = filter.as_ref();
        assert!(says(filter, "azul::window", Level::Debug));
        assert!(!says(filter, "azul::window", Level::Trace));
        assert!(!says(filter, "azul::layout", Level::Info));
        assert!(says(filter, "azul::layout", Level::Warn));
        assert!(!says(filter, "turso::vdbe", Level::Error));
        assert!(says(None, "turso::vdbe", Level::Debug), "without a filter the level decides");
    }

    #[test]
    fn a_short_report_reaches_the_dialog_unchanged() {
        let report = "An unexpected panic occurred\r\n\r\nat file.rs line 42";
        assert_eq!(bounded_dialog_text(report), report);
    }

    /// A patch-verify dump plus a backtrace ran the dialog off a 1080p screen.
    #[test]
    fn a_long_report_is_cut_to_a_dialog_that_fits_on_screen() {
        let long_line = "x".repeat(600);
        let report = (0..90)
            .map(|i| if i % 3 == 0 { long_line.clone() } else { format!("frame {i}") })
            .collect::<Vec<_>>()
            .join("\r\n");
        let text = bounded_dialog_text(&report);
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert!(lines.len() <= DIALOG_MAX_LINES + 2, "{} lines", lines.len());
        assert!(lines
            .iter()
            .all(|l| l.chars().count() <= DIALOG_MAX_LINE_CHARS + 1));
        assert!(text.contains("60 more line(s)"), "{text}");
    }

    #[test]
    fn escapes_lt() {
        assert_eq!(escape_dialog_html("<"), "&lt;");
    }

    #[test]
    fn escapes_gt() {
        assert_eq!(escape_dialog_html(">"), "&gt;");
    }

    #[test]
    fn escapes_mixed_tag() {
        assert_eq!(escape_dialog_html("<a>"), "&lt;a&gt;");
    }

    #[test]
    fn leaves_plain_text_untouched() {
        let plain = "panic at file.rs line 42 in thread main";
        assert_eq!(escape_dialog_html(plain), plain);
    }

    #[test]
    fn does_not_escape_ampersand() {
        // Documents the intentional behavior: `&` is not escaped, so an input
        // that already contains `&lt;` is double-escaped to `&lt;` only on the
        // angle bracket, leaving the existing entity intact.
        assert_eq!(escape_dialog_html("&lt;"), "&lt;");
        assert_eq!(escape_dialog_html("a & b"), "a & b");
    }
}
