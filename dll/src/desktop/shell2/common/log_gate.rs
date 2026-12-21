//! Runtime logging gate for `log_*!` macros and RAII spans ([`LogSpan`] / [`crate::log_span!`]).
//!
//! Records format only when both a sink is active (`log_active()`, `AZ_LOG_STDERR=1`, `AZ_LOG_FILE`,
//! or default Error-level stderr output) and [`azul_core::log_filter`] enables the level/category.
//!
//! Logging is never gated behind a Cargo feature so diagnostics remain available in production builds.
//! By default, `azul_core::log_filter` starts at `Error` unless `AZ_LOG`, `AZ_LOG_FILE`,
//! `AZ_LOG_STDERR`, `AZ_DEBUG`, `AZ_E2E`, or `AZ_RECORD` is set.
//!
//! [`LogSpan`] emits streaming `-> name` / `<- name (ms)` lines at `Debug` on entry/drop,
//! unlike `azul_layout::probe::Probe::span` which buffers events until frame end.

/// Re-exported so `log_*!` macros can name a level via `$crate::...` without requiring `azul_core` in scope.
pub use azul_core::log_filter::Level;
use azul_core::log_filter::{self};

use super::debug_server::{LogCategory, LogLevel};

/// Maps shell `LogCategory` onto `log_filter::Category` (exhaustive across both crate definitions).
#[must_use]
pub fn category_of(category: LogCategory) -> log_filter::Category {
    match category {
        LogCategory::General => log_filter::Category::General,
        LogCategory::Window => log_filter::Category::Window,
        LogCategory::EventLoop => log_filter::Category::EventLoop,
        LogCategory::Input => log_filter::Category::Input,
        LogCategory::Layout => log_filter::Category::Layout,
        LogCategory::Text => log_filter::Category::Text,
        LogCategory::DisplayList => log_filter::Category::DisplayList,
        LogCategory::Rendering => log_filter::Category::Rendering,
        LogCategory::Resources => log_filter::Category::Resources,
        LogCategory::Callbacks => log_filter::Category::Callbacks,
        LogCategory::Timer => log_filter::Category::Timer,
        LogCategory::DebugServer => log_filter::Category::DebugServer,
        LogCategory::Platform => log_filter::Category::Platform,
    }
}

/// Map the shell's `LogLevel` onto the filter's level enum.
#[must_use]
pub fn level_of(level: LogLevel) -> Level {
    match level {
        LogLevel::Trace => Level::Trace,
        LogLevel::Debug => Level::Debug,
        LogLevel::Info => Level::Info,
        LogLevel::Warn => Level::Warn,
        LogLevel::Error => Level::Error,
    }
}

/// Returns `true` when unconfigured runs should print `Error` records to stderr (required when the `debug-server`/`e2e-scripting` gate owns stderr).
fn quiet_run_prints_errors() -> bool {
    log_filter::min_level() == Some(Level::Error) && !stderr_explicitly_disabled()
}

/// Whether a sink is listening at all. Checked before the filter because it is
/// the cheaper of the two and the more often false.
#[must_use]
pub fn sink_available() -> bool {
    super::debug_server::log_active()
        || log_filter::stderr_echo()
        || log_file().is_some()
        || quiet_run_prints_errors()
}

/// Returns `true` if passing records should echo to stderr (from `AZ_LOG` or an active debug server unless `AZ_LOG_STDERR=0`).
fn echo_to_stderr() -> bool {
    if log_filter::stderr_echo() {
        return true;
    }
    // Not explicitly on: a debug server that is collecting means someone asked.
    super::debug_server::log_active() && !stderr_explicitly_disabled()
}

/// Returns `true` when `debug_server::log` forwards to the `log` facade's `StderrLogger` (lean builds), so `emit_at` avoids duplicate stderr writes.
#[cfg(all(
    feature = "std",
    feature = "logging",
    not(any(feature = "debug-server", feature = "e2e-scripting"))
))]
fn facade_writes_stderr(level: LogLevel) -> bool {
    super::debug_server::log_active()
        && crate::desktop::logging::builtin_stderr_logger_prints(match level {
            LogLevel::Trace => log::Level::Trace,
            LogLevel::Debug => log::Level::Debug,
            LogLevel::Info => log::Level::Info,
            LogLevel::Warn => log::Level::Warn,
            LogLevel::Error => log::Level::Error,
        })
}

/// No second stderr writer: either the debug-server build (whose `log` does not
/// reach the `log` facade) or a build with no `log` facade at all.
#[cfg(not(all(
    feature = "std",
    feature = "logging",
    not(any(feature = "debug-server", feature = "e2e-scripting"))
)))]
const fn facade_writes_stderr(_level: LogLevel) -> bool {
    false
}

/// Returns `true` when this gate owns writing the record to stderr directly (false when the `log` facade handles it).
fn gate_writes_stderr(level: LogLevel) -> bool {
    (echo_to_stderr() || (matches!(level, LogLevel::Error) && quiet_run_prints_errors()))
        && !facade_writes_stderr(level)
}

/// Returns the number of stderr writers (`0` or `1`; >1 indicates duplicate logging) for regression tests.
#[must_use]
pub fn stderr_writer_count(level: LogLevel) -> u8 {
    u8::from(gate_writes_stderr(level)) + u8::from(facade_writes_stderr(level))
}

/// `AZ_LOG_STDERR=0`-style opt-out, as the app's settings said ([`install`]).
pub(crate) fn stderr_explicitly_disabled() -> bool {
    #[cfg(feature = "std")]
    {
        return STDERR_OFF.get().copied().unwrap_or(false);
    }
    #[cfg(not(feature = "std"))]
    false
}

/// Whether the app asked to switch the stderr copy off (`ShellSettings::log_stderr_off`). Set by
/// [`install`]; a process that never installed has not asked.
#[cfg(feature = "std")]
static STDERR_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// The log file ([`log_file`]), opened by [`install`] when the app asked for one.
#[cfg(feature = "std")]
static FILE: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> =
    std::sync::OnceLock::new();

/// Initializes process-wide log settings (`AZ_LOG_STDERR`, `AZ_LOG_FILE`) once from `App::create`.
#[cfg(feature = "std")]
pub fn install(shell: &crate::desktop::shell_settings::ShellSettings) {
    // Use get_or_init so a second App in the process does not reopen or truncate the log file.
    let _ = STDERR_OFF.get_or_init(|| shell.log_stderr_off);
    let _ = FILE.get_or_init(|| shell.log_file.as_deref().and_then(open_log_file));
}

/// No-op without `std`.
#[cfg(not(feature = "std"))]
pub fn install(_shell: &crate::desktop::shell_settings::ShellSettings) {}

/// Creates the log file `path` names; says so on stderr, or why not.
#[cfg(feature = "std")]
fn open_log_file(path: &str) -> Option<std::sync::Mutex<std::fs::File>> {
    match std::fs::File::create(path) {
        Ok(f) => {
            // Announced on stderr, because a log file you cannot find is
            // indistinguishable from logging being broken.
            eprintln!("[azul] logging to {path}");
            Some(std::sync::Mutex::new(f))
        }
        Err(e) => {
            eprintln!("[azul] AZ_LOG_FILE={path} could not be opened: {e} — stderr only");
            None
        }
    }
}

/// THE gate. Runs before the `format!` at every `log_*!` call site, so it stays
/// branch-and-atomic-loads only.
#[must_use]
pub fn should_log(category: LogCategory, level: Level) -> bool {
    sink_available() && log_filter::enabled(category_of(category), level)
}

#[cfg(feature = "std")]
thread_local! {
    /// Nesting depth for span indentation, per thread.
    static SPAN_DEPTH: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Current span nesting depth on this thread.
#[cfg(feature = "std")]
#[must_use]
pub fn span_depth() -> usize {
    SPAN_DEPTH.with(core::cell::Cell::get)
}

#[cfg(not(feature = "std"))]
#[must_use]
pub fn span_depth() -> usize {
    0
}

/// Two spaces per nesting level, capped so a runaway recursion cannot produce
/// megabyte-wide lines.
#[must_use]
pub fn span_indent() -> &'static str {
    const PAD: &str = "                                ";
    let n = (span_depth() * 2).min(PAD.len());
    &PAD[..n]
}

/// RAII enter/exit log span created via [`crate::log_span!`]; bind to a named local (`let _s = ...`) rather than `_` so it does not drop immediately.
#[must_use = "a span that is not bound to a local drops immediately and measures nothing"]
pub struct LogSpan {
    name: &'static str,
    category: LogCategory,
    #[cfg(feature = "std")]
    start: std::time::Instant,
    /// False when filtered out at entry (making `drop` a no-op).
    active: bool,
}

impl LogSpan {
    /// Enters a `Debug` span, logging `-> name` and increasing thread-local indentation until dropped.
    pub fn enter(category: LogCategory, name: &'static str) -> Self {
        let active = should_log(category, Level::Debug);
        if active {
            let indent = span_indent();
            emit(LogLevel::Debug, category, format!("{indent}→ {name}"));
            #[cfg(feature = "std")]
            SPAN_DEPTH.with(|d| d.set(d.get().saturating_add(1)));
        }
        Self {
            name,
            category,
            #[cfg(feature = "std")]
            start: std::time::Instant::now(),
            active,
        }
    }

    /// Add a note inside the span, at the span's indentation.
    pub fn note(&self, message: impl core::fmt::Display) {
        if !self.active {
            return;
        }
        let indent = span_indent();
        emit(
            LogLevel::Debug,
            self.category,
            format!("{indent}· {message}"),
        );
    }
}

impl Drop for LogSpan {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        #[cfg(feature = "std")]
        {
            SPAN_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
            let ms = self.start.elapsed().as_secs_f64() * 1000.0;
            let indent = span_indent();
            emit(
                LogLevel::Debug,
                self.category,
                format!("{indent}← {} ({ms:.3}ms)", self.name),
            );
        }
        #[cfg(not(feature = "std"))]
        {
            emit(LogLevel::Debug, self.category, format!("← {}", self.name));
        }
    }
}

/// Emits a pre-formatted record directly to active sinks without re-evaluating the gate.
pub fn emit(level: LogLevel, category: LogCategory, message: String) {
    emit_at(level, category, message, None);
}

/// Total records passed to [`emit_at`] since process start (used by tests without capturing file descriptors).
static RECORDS_EMITTED: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// How many records [`emit_at`] has been handed so far ([`RECORDS_EMITTED`]).
#[must_use]
pub fn records_emitted() -> usize {
    RECORDS_EMITTED.load(core::sync::atomic::Ordering::Relaxed)
}

/// One record as its line: the clock, the level and category, the message and
/// the newline, in ONE string - what [`write_line`] and [`write_stderr_line`]
/// then write with ONE `write_all`.
#[must_use]
pub fn format_record(us: u128, level: LogLevel, category: LogCategory, message: &str) -> String {
    format!("[{us:>12}us][{level:?}][{category:?}] {message}\n")
}

/// Writes `line` with a single `write_all` call (avoiding ~9 `write(2)` calls per line from `writeln!`: ~1.5 us vs. ~19 us) and ignores write errors so broken pipes never panic.
pub fn write_line<W: std::io::Write>(sink: &mut W, line: &str) {
    drop(sink.write_all(line.as_bytes()));
}

/// The one way a record reaches stderr, for the gate's own writer and the `log`
/// facade's `StderrLogger` alike: the finished line, written once under the
/// stderr lock (so lines of concurrent threads do not interleave).
pub fn write_stderr_line(line: &str) {
    #[cfg(test)]
    if stderr_capture::offer(line) {
        return;
    }
    write_line(&mut std::io::stderr().lock(), line);
}

/// Emits a startup timeline line (`AZ_STARTUP=1`) to the log file and stderr (unless `AZ_LOG_STDERR=0`) regardless of log level.
pub fn startup_line(line: &str) {
    let mut text = String::with_capacity(line.len() + 1);
    text.push_str(line);
    text.push('\n');
    if let Some(file) = log_file() {
        if let Ok(mut f) = file.lock() {
            write_line(&mut *f, &text);
        }
    }
    if !stderr_explicitly_disabled() {
        write_stderr_line(&text);
    }
}

/// Formats and writes a passing log record to stderr/log file (at most once) and forwards it to the debug server queue.
pub fn emit_at(level: LogLevel, category: LogCategory, message: String, window_id: Option<&str>) {
    RECORDS_EMITTED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    // Capture timestamp first so durations can be computed across consecutive lines.
    let us = micros_since_start();
    // Ensure at most one stderr writer; lean builds forward through debug_server::log -> log facade.
    let to_stderr = gate_writes_stderr(level);
    let file = log_file();
    if to_stderr || file.is_some() {
        // Format once and emit with one write_all per sink.
        let line = format_record(us, level, category, &message);
        if let Some(file) = file {
            if let Ok(mut f) = file.lock() {
                write_line(&mut *f, &line);
            }
        }
        if to_stderr {
            write_stderr_line(&line);
        }
    }
    super::debug_server::log(level, category, message, window_id);
}

/// What the tests see of stderr: a thread-local sink that takes the place of the
/// real one while a [`stderr_capture::Capture`] is alive, counting the writes.
#[cfg(test)]
pub(crate) mod stderr_capture {
    use std::{cell::RefCell, rc::Rc};

    /// The writes one capture saw.
    #[derive(Default)]
    pub(crate) struct Seen {
        /// How many times a line was handed to stderr.
        pub(crate) writes: usize,
        /// What was handed over, in order.
        pub(crate) text: String,
    }

    thread_local! {
        static SINK: RefCell<Option<Rc<RefCell<Seen>>>> = const { RefCell::new(None) };
    }

    /// Whether a capture took `line` (it did not reach the real stderr).
    pub(crate) fn offer(line: &str) -> bool {
        SINK.with(|sink| match &*sink.borrow() {
            Some(seen) => {
                let mut seen = seen.borrow_mut();
                seen.writes += 1;
                seen.text.push_str(line);
                true
            }
            None => false,
        })
    }

    /// Captures this thread's stderr until it is dropped.
    pub(crate) struct Capture(Rc<RefCell<Seen>>);

    impl Capture {
        pub(crate) fn start() -> Self {
            let seen = Rc::new(RefCell::new(Seen::default()));
            SINK.with(|sink| *sink.borrow_mut() = Some(Rc::clone(&seen)));
            Self(seen)
        }

        /// The writes so far, and what they wrote.
        pub(crate) fn seen(&self) -> (usize, String) {
            let seen = self.0.borrow();
            (seen.writes, seen.text.clone())
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            SINK.with(|sink| *sink.borrow_mut() = None);
        }
    }
}

/// Microseconds since the first log record. Monotonic, cheap, and stable across
/// threads, which is what makes gaps between lines comparable.
#[cfg(feature = "std")]
pub fn micros_since_start() -> u128 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_micros()
}

#[cfg(not(feature = "std"))]
pub fn micros_since_start() -> u128 {
    0
}

/// Returns the `AZ_LOG_FILE` handle initialized by [`install`] (does not disable stderr echo unless `AZ_LOG_STDERR=0`).
#[cfg(feature = "std")]
pub fn log_file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    FILE.get().and_then(Option::as_ref)
}

#[cfg(not(feature = "std"))]
pub fn log_file() -> Option<&'static core::marker::PhantomData<()>> {
    None
}

/// Open a [`LogSpan`]. Bind the result: `let _span = log_span!(cat, "name");`.
#[macro_export]
macro_rules! log_span {
    ($cat:expr, $name:literal $(,)?) => {
        $crate::desktop::shell2::common::log_gate::LogSpan::enter($cat, $name)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes tests that mutate process-wide filter/echo/span state; ignores mutex poisoning.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn every_category_maps_to_a_distinct_filter_category() {
        let all = [
            LogCategory::General,
            LogCategory::Window,
            LogCategory::EventLoop,
            LogCategory::Input,
            LogCategory::Layout,
            LogCategory::Text,
            LogCategory::DisplayList,
            LogCategory::Rendering,
            LogCategory::Resources,
            LogCategory::Callbacks,
            LogCategory::Timer,
            LogCategory::DebugServer,
            LogCategory::Platform,
        ];
        assert_eq!(all.len(), log_filter::CATEGORY_COUNT);
        let mut seen = 0u32;
        for c in all {
            let bit = 1u32 << (category_of(c) as u8);
            assert_eq!(
                seen & bit,
                0,
                "two LogCategory values map to one filter category: {c:?}"
            );
            seen |= bit;
        }
    }

    #[test]
    fn levels_map_in_order() {
        assert!(level_of(LogLevel::Error) > level_of(LogLevel::Warn));
        assert!(level_of(LogLevel::Warn) > level_of(LogLevel::Info));
        assert!(level_of(LogLevel::Info) > level_of(LogLevel::Debug));
        assert!(level_of(LogLevel::Debug) > level_of(LogLevel::Trace));
    }

    /// Verifies `should_log` returns `false` when no sink is active, even at `Trace` level.
    #[test]
    fn no_sink_means_no_logging_however_open_the_filter() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        log_filter::set_min_level(Some(Level::Trace));
        log_filter::set_stderr_echo(false);
        if !super::super::debug_server::log_active() {
            assert!(!should_log(LogCategory::Platform, Level::Error));
        }
        // Turning the echo on is enough of a sink on its own.
        log_filter::set_stderr_echo(true);
        assert!(should_log(LogCategory::Platform, Level::Error));
        log_filter::set_stderr_echo(false);
    }

    /// Verifies default quiet runs emit `Error` records once via a single sink unless `AZ_LOG=off` or `AZ_LOG_STDERR=0`.
    #[test]
    fn a_quiet_run_has_a_sink_for_its_errors_and_for_nothing_else() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        log_filter::set_stderr_echo(false);
        log_filter::set_min_level(Some(Level::Error));
        assert!(quiet_run_prints_errors());
        assert!(sink_available(), "the errors of a quiet run have a sink");
        assert!(should_log(LogCategory::Platform, Level::Error));
        assert!(!should_log(LogCategory::Platform, Level::Debug), "a quiet run is at Error");
        assert_eq!(
            stderr_writer_count(LogLevel::Error),
            1,
            "one writer for an error of a quiet run: the gate or the facade, not both, not neither"
        );
        // Asked for more than errors: the echo is the filter's, not this rule's.
        log_filter::set_min_level(Some(Level::Warn));
        assert!(!quiet_run_prints_errors());
        // AZ_LOG=off leaves no level at all.
        log_filter::set_min_level(None);
        assert!(!quiet_run_prints_errors());
        log_filter::set_min_level(Some(Level::Debug));
    }

    #[test]
    fn a_silenced_category_is_gated_even_at_error() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        log_filter::set_stderr_echo(true);
        log_filter::set_min_level(Some(Level::Trace));
        log_filter::set_category(log_filter::Category::Layout, false);
        assert!(!should_log(LogCategory::Layout, Level::Error));
        assert!(should_log(LogCategory::Platform, Level::Error));
        log_filter::set_category(log_filter::Category::Layout, true);
        log_filter::set_stderr_echo(false);
    }

    #[test]
    fn a_filtered_span_is_inert_and_does_not_move_the_depth() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        log_filter::set_stderr_echo(false);
        log_filter::set_min_level(None);
        let before = span_depth();
        {
            let _s = LogSpan::enter(LogCategory::Platform, "inert");
            assert_eq!(span_depth(), before, "a filtered span must not indent");
        }
        assert_eq!(span_depth(), before);
        log_filter::set_min_level(Some(Level::Debug));
    }

    #[test]
    fn an_active_span_indents_and_restores_depth() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        log_filter::set_stderr_echo(true);
        log_filter::set_min_level(Some(Level::Debug));
        let before = span_depth();
        {
            let _outer = LogSpan::enter(LogCategory::Platform, "outer");
            assert_eq!(span_depth(), before + 1);
            {
                let _inner = LogSpan::enter(LogCategory::Platform, "inner");
                assert_eq!(span_depth(), before + 2);
            }
            assert_eq!(span_depth(), before + 1);
        }
        assert_eq!(
            span_depth(),
            before,
            "depth must return to where it started"
        );
        log_filter::set_stderr_echo(false);
    }

    // Regression: every log record is printed to stderr at most once

    /// Mirrors `App::create` logging initialization from child-process environment variables.
    fn start_like_an_app() {
        let settings = crate::desktop::app_settings::AppSettings::from_lookup(
            &crate::env::ProcessEnv::new(),
        );
        settings.install_libraries();
        install(&settings.shell);
        crate::desktop::logging::init_default_logger(
            settings.shell.no_color,
            settings.shell.rust_log.as_ref(),
        );
    }

    /// Unique needle so the parent can count the child's lines without being
    /// confused by libtest's own output.
    const DUP_PROBE: &str = "AZ-DUP-LOG-PROBE-a7f3";

    /// Test path passed to `--exact` in the child probe.
    const DUP_TEST_PATH: &str =
        "desktop::shell2::common::log_gate::tests::a_record_reaches_stderr_exactly_once";

    /// Regression test verifying a single `emit` writes exactly one line to child-process stderr.
    #[test]
    fn a_record_reaches_stderr_exactly_once() {
        // --- child half: install the logger, emit one record, exit ---
        if std::env::var_os("AZ_DUP_LOG_PROBE_CHILD").is_some() {
            start_like_an_app();
            emit(
                LogLevel::Debug,
                LogCategory::Input,
                format!("{DUP_PROBE} [Event] Focus check: focus_changed=false"),
            );
            return;
        }

        // --- parent half: run the child and count ---
        let exe = std::env::current_exe().expect("the test binary must have a path");
        let out = std::process::Command::new(exe)
            .args([DUP_TEST_PATH, "--exact", "--nocapture", "--test-threads=1"])
            .env("AZ_DUP_LOG_PROBE_CHILD", "1")
            .env("AZ_LOG", "debug")
            .env("AZ_LOG_STDERR", "1")
            .env("NO_COLOR", "1")
            .env_remove("AZ_DEBUG")
            .env_remove("AZ_E2E")
            .output()
            .expect("re-running the test binary must succeed");
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("1 passed"),
            "the child did not run the probe test (filter `{DUP_TEST_PATH}` stale?)\n--- child \
             stdout ---\n{stdout}\n--- child stderr ---\n{stderr}"
        );
        let hits = stderr.lines().filter(|l| l.contains(DUP_PROBE)).count();
        assert_eq!(
            hits, 1,
            "one `emit` must produce exactly one stderr line, got {hits}\n--- child stderr \
             ---\n{stderr}"
        );
    }

    /// The bookkeeping behind the test above: at most one stderr writer may
    /// claim a record. `emit_at` is implemented in terms of the same
    /// predicates, so this is the count of lines a user sees.
    #[test]
    fn at_most_one_stderr_writer_claims_a_record() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::desktop::logging::init_default_logger(false, None);
        log_filter::set_stderr_echo(true);
        for level in [
            LogLevel::Trace,
            LogLevel::Debug,
            LogLevel::Info,
            LogLevel::Warn,
            LogLevel::Error,
        ] {
            assert!(
                stderr_writer_count(level) <= 1,
                "{level:?} would be written to stderr {} times",
                stderr_writer_count(level)
            );
        }
        log_filter::set_stderr_echo(false);
    }

    // Regression: one write per record and quiet defaults when AZ_LOG is unset

    /// A sink that counts the `write` calls it gets, as the unbuffered stderr
    /// and a `File` turn each of them into a `write(2)`.
    #[derive(Default)]
    struct CountingSink {
        calls: usize,
        bytes: Vec<u8>,
    }

    impl std::io::Write for CountingSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.calls += 1;
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Verifies `write_line` emits an entire formatted record in a single `write` call.
    #[test]
    fn a_line_is_written_with_one_write() {
        for message in ["short", &"x".repeat(5_000), "two\nlines"] {
            let line = format_record(
                1_234_567,
                LogLevel::Debug,
                LogCategory::DisplayList,
                message,
            );
            let mut sink = CountingSink::default();
            write_line(&mut sink, &line);
            assert_eq!(sink.calls, 1, "a record of {} bytes", line.len());
            assert_eq!(sink.bytes, line.as_bytes());
            assert!(line.starts_with("[     1234567us][Debug][DisplayList] "), "{line}");
            assert!(line.ends_with('\n'));
        }
    }

    /// Verifies `emit_at` hands each record to stderr once as a complete single-write line.
    #[test]
    fn a_record_is_handed_to_stderr_as_one_line() {
        let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        crate::desktop::logging::init_default_logger(false, None);
        log_filter::set_min_level(Some(Level::Trace));
        log_filter::set_stderr_echo(true);
        let capture = stderr_capture::Capture::start();
        let before = records_emitted();
        for level in [
            LogLevel::Trace,
            LogLevel::Debug,
            LogLevel::Info,
            LogLevel::Warn,
            LogLevel::Error,
        ] {
            emit(level, LogCategory::Layout, format!("one record at {level:?}"));
        }
        let (writes, text) = capture.seen();
        drop(capture);
        log_filter::set_stderr_echo(false);
        assert_eq!(records_emitted() - before, 5);
        // The facade prints only what its level lets through (Error unless the
        // run asked for more), the gate prints the rest: five records, ONE
        // write each, each its own complete line.
        assert_eq!(writes, text.lines().count(), "one write per line:\n{text}");
        assert_eq!(writes, 5, "five records, five writes:\n{text}");
        for level in ["Trace", "Debug", "Info", "Warn", "Error"] {
            let needle = format!("one record at {level}");
            assert_eq!(
                text.lines().filter(|l| l.contains(&needle)).count(),
                1,
                "{level} must reach stderr exactly once:\n{text}"
            );
        }
    }

    /// The child of [`a_run_that_asked_for_nothing_prints_its_errors_and_no_more`]:
    /// installs the logger as `App::create` does and logs one record per level.
    const QUIET_PROBE: &str = "AZ-QUIET-LOG-PROBE-5b1c";
    const QUIET_TEST_PATH: &str = "desktop::shell2::common::log_gate::tests::\
         a_run_that_asked_for_nothing_prints_its_errors_and_no_more";

    /// Regression test verifying unset `AZ_LOG` prints only `Error` records in child stderr, while explicit `AZ_LOG`/`AZ_LOG_STDERR` overrides work.
    #[test]
    fn a_run_that_asked_for_nothing_prints_its_errors_and_no_more() {
        // --- child half: the logger as App::create installs it, one record per level ---
        if std::env::var_os("AZ_QUIET_PROBE_CHILD").is_some() {
            start_like_an_app();
            crate::log_trace!(LogCategory::Layout, "{QUIET_PROBE} trace");
            crate::log_debug!(LogCategory::Layout, "{QUIET_PROBE} debug");
            crate::log_info!(LogCategory::Layout, "{QUIET_PROBE} info");
            crate::log_warn!(LogCategory::Layout, "{QUIET_PROBE} warn");
            crate::log_error!(LogCategory::Layout, "{QUIET_PROBE} error");
            return;
        }

        // --- parent half: run the child under each environment and read its stderr ---
        let run = |env: &[(&str, &str)]| -> String {
            let out = std::process::Command::new(
                std::env::current_exe().expect("the test binary must have a path"),
            )
            .args([QUIET_TEST_PATH, "--exact", "--nocapture", "--test-threads=1"])
            .env_clear()
            .env("AZ_QUIET_PROBE_CHILD", "1")
            .env("NO_COLOR", "1")
            .envs(env.iter().copied())
            .output()
            .expect("re-running the test binary must succeed");
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("1 passed"),
                "the child did not run the probe test (filter `{QUIET_TEST_PATH}` stale?)\n--- \
                 child stdout ---\n{stdout}\n--- child stderr ---\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stderr).into_owned()
        };
        let levels = |stderr: &str| -> Vec<&'static str> {
            ["trace", "debug", "info", "warn", "error"]
                .into_iter()
                .filter(|level| {
                    let needle = format!("{QUIET_PROBE} {level}");
                    let hits = stderr.lines().filter(|l| l.contains(&needle)).count();
                    assert!(hits <= 1, "{level} printed {hits} times:\n{stderr}");
                    hits == 1
                })
                .collect()
        };

        let cases: &[(&[(&str, &str)], &[&str])] = &[
            // Default quiet configuration: errors only.
            (&[], &["error"]),
            (&[("AZ_PROFILE", "cpu")], &["error"]),
            // AZ_LOG at a level: that level and above.
            (&[("AZ_LOG", "error")], &["error"]),
            (&[("AZ_LOG", "warn")], &["warn", "error"]),
            (&[("AZ_LOG", "debug")], &["debug", "info", "warn", "error"]),
            (&[("AZ_LOG", "1")], &["debug", "info", "warn", "error"]),
            (&[("AZ_LOG", "trace")], &["trace", "debug", "info", "warn", "error"]),
            // AZ_LOG_STDERR asks for logs too.
            (&[("AZ_LOG_STDERR", "1")], &["debug", "info", "warn", "error"]),
            // Off is off.
            (&[("AZ_LOG", "off")], &[]),
            // RUST_LOG where AZ_LOG says nothing, by target: the probe's is `azul::..`.
            (&[("RUST_LOG", "warn")], &["warn", "error"]),
            (&[("RUST_LOG", "turso=trace,azul=info")], &["info", "warn", "error"]),
            (&[("RUST_LOG", "turso=trace")], &["error"]),
            (&[("RUST_LOG", "off")], &[]),
            (&[("RUST_LOG", "trace"), ("AZ_LOG", "warn")], &["warn", "error"]),
        ];
        for (env, want) in cases {
            let stderr = run(env);
            assert_eq!(
                levels(&stderr),
                *want,
                "environment {env:?}; the child's stderr:\n{stderr}"
            );
        }
    }

    const HOST_PROBE: &str = "AZ-HOST-LOG-PROBE-91d4";
    const HOST_TEST_PATH: &str =
        "desktop::shell2::common::log_gate::tests::rust_log_leaves_a_run_with_a_logger_of_the_host_alone";

    /// A logger as `env_logger` is one: installed by the host before the app, it takes every record.
    struct HostLogger;

    impl log::Log for HostLogger {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            eprintln!("host {} {}", record.level(), record.args());
        }
        fn flush(&self) {}
    }

    /// With a logger of the host `RUST_LOG` is that logger's: the engine prints and forwards what it does
    /// without the variable, no record twice as often and no error lost.
    #[test]
    fn rust_log_leaves_a_run_with_a_logger_of_the_host_alone() {
        if std::env::var_os("AZ_HOST_PROBE_CHILD").is_some() {
            static HOST: HostLogger = HostLogger;
            log::set_logger(&HOST).expect("the first logger of this process");
            log::set_max_level(log::LevelFilter::Trace);
            start_like_an_app();
            crate::log_debug!(LogCategory::Layout, "{HOST_PROBE} debug");
            crate::log_warn!(LogCategory::Layout, "{HOST_PROBE} warn");
            crate::log_error!(LogCategory::Layout, "{HOST_PROBE} error");
            return;
        }
        let lines = |rust_log: Option<&str>| -> Vec<String> {
            let mut child = std::process::Command::new(
                std::env::current_exe().expect("the test binary must have a path"),
            );
            child
                .args([HOST_TEST_PATH, "--exact", "--nocapture", "--test-threads=1"])
                .env_clear()
                .env("AZ_HOST_PROBE_CHILD", "1")
                .env("NO_COLOR", "1");
            if let Some(filter) = rust_log {
                child.env("RUST_LOG", filter);
            }
            let out = child.output().expect("re-running the test binary must succeed");
            assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"), "the child did not run");
            // a line of the gate starts with its time
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .filter(|line| line.contains(HOST_PROBE))
                .map(|line| line.split_once("us]").map_or(line, |(_, rest)| rest).to_owned())
                .collect()
        };
        let without = lines(None);
        assert!(without.iter().any(|line| line.contains("error")), "{without:?}");
        for filter in ["debug", "warn", "wgpu=trace"] {
            assert_eq!(lines(Some(filter)), without, "RUST_LOG={filter}");
        }
    }
}
