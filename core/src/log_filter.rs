//! Runtime log filtering controlled by atomics rather than compile-time `#[cfg]` flags.
//!
//! `azul-dll` parses `AZ_LOG` once at startup via [`install`] (`LogSettings::from_lookup`),
//! supporting global levels (`off`, `error`, `warn`, `info`, `debug`, `trace`) and per-category
//! overrides (`+platform`, `-layout`). A process-wide [`LogFilter`] backs the free functions;
//! tests construct isolated [`LogFilter`] instances directly.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};

/// Severity, ordered so `level as u8 >= threshold` is the enabled test.
/// Mirrors `LogLevel` in the shell without depending on it.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace = 0,
    Debug = 1,
    Info = 2,
    Warn = 3,
    Error = 4,
}

/// Log categories, in the order the shell's `LogCategory` declares them. The
/// discriminants are the bit positions of a [`LogFilter`]'s category mask.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    General = 0,
    Window = 1,
    EventLoop = 2,
    Input = 3,
    Layout = 4,
    Text = 5,
    DisplayList = 6,
    Rendering = 7,
    Resources = 8,
    Callbacks = 9,
    Timer = 10,
    DebugServer = 11,
    Platform = 12,
}

/// Number of [`Category`] variants.
pub const CATEGORY_COUNT: usize = 13;

/// What passes: the lowest severity, the categories that are on, and whether a passing record is
/// echoed to stderr.
///
/// The process has one (the free functions of this module read and write it); a test makes its
/// own with [`LogFilter::new`] and configures it with [`LogFilter::set_min_level`],
/// [`LogFilter::set_category`] or [`LogFilter::apply`].
#[derive(Debug)]
pub struct LogFilter {
    /// Minimum severity that passes. `u8::MAX` means "logging off entirely".
    min_level: AtomicU8,
    /// One enable bit per [`Category`]; bit N corresponds to discriminant N.
    category_mask: AtomicU32,
    /// Mirror of `min_level != u8::MAX`, so the hot path is a single bool load.
    any_enabled: AtomicBool,
    /// Whether the filter has been configured: by [`LogFilter::install`] (the process's, from the
    /// environment the dll read), by [`LogFilter::apply`] or by a level set at run time. The first
    /// configuration wins.
    initialised: AtomicBool,
    /// Whether a question came before anything configured the filter, so it answers as an empty
    /// environment would. That is no configuration: a later install still takes effect.
    defaulted: AtomicBool,
    /// Echo passing records to stderr in addition to any other sink.
    ///
    /// Defaults to enabled only when logging is requested (`AZ_LOG`, `AZ_DEBUG`, `AZ_E2E`) and
    /// disabled for plain runs to avoid high-volume debug output. Override with `AZ_LOG_STDERR=1`
    /// or `AZ_LOG_STDERR=0`.
    stderr_echo: AtomicBool,
}

impl Default for LogFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl LogFilter {
    /// Creates a filter with logging disabled (`min_level = u8::MAX`), all categories enabled, and stderr echo off.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            min_level: AtomicU8::new(u8::MAX),
            category_mask: AtomicU32::new(u32::MAX),
            any_enabled: AtomicBool::new(false),
            initialised: AtomicBool::new(false),
            defaulted: AtomicBool::new(false),
            stderr_echo: AtomicBool::new(false),
        }
    }

    /// Set the minimum level at runtime. `None` disables logging entirely.
    pub fn set_min_level(&self, level: Option<Level>) {
        let min = level.map_or(u8::MAX, |l| l as u8);
        self.min_level.store(min, Ordering::Relaxed);
        self.any_enabled.store(min != u8::MAX, Ordering::Relaxed);
        self.initialised.store(true, Ordering::Relaxed);
    }

    /// Current minimum level, or `None` when logging is off.
    #[must_use]
    pub fn min_level(&self) -> Option<Level> {
        match self.min_level.load(Ordering::Relaxed) {
            0 => Some(Level::Trace),
            1 => Some(Level::Debug),
            2 => Some(Level::Info),
            3 => Some(Level::Warn),
            4 => Some(Level::Error),
            _ => None,
        }
    }

    /// Enable or silence one category at runtime, independently of the level.
    pub fn set_category(&self, category: Category, enabled: bool) {
        let bit = 1u32 << (category as u8);
        let mut cur = self.category_mask.load(Ordering::Relaxed);
        loop {
            let next = if enabled { cur | bit } else { cur & !bit };
            match self.category_mask.compare_exchange_weak(
                cur,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(actual) => cur = actual,
            }
        }
    }

    /// Whether `category` is currently enabled, ignoring the level.
    #[must_use]
    pub fn category_enabled(&self, category: Category) -> bool {
        self.category_mask.load(Ordering::Relaxed) & (1u32 << (category as u8)) != 0
    }

    /// Returns `true` if records at `level` in `category` pass the filter.
    ///
    /// Hot path invoked before formatting at log sites; keep lock-free and allocation-free.
    #[must_use]
    pub fn enabled(&self, category: Category, level: Level) -> bool {
        if !self.any_enabled.load(Ordering::Relaxed) {
            return false;
        }
        (level as u8) >= self.min_level.load(Ordering::Relaxed) && self.category_enabled(category)
    }

    /// Level-only test, for call sites that have no category.
    #[must_use]
    pub fn level_enabled(&self, level: Level) -> bool {
        self.any_enabled.load(Ordering::Relaxed)
            && (level as u8) >= self.min_level.load(Ordering::Relaxed)
    }

    /// Whether passing records should also be echoed to stderr.
    #[must_use]
    pub fn stderr_echo(&self) -> bool {
        self.stderr_echo.load(Ordering::Relaxed)
    }

    /// Turn the stderr echo on or off at runtime.
    pub fn set_stderr_echo(&self, on: bool) {
        self.stderr_echo.store(on, Ordering::Relaxed);
    }

    /// Configure the filter as `settings` say, and count it configured (so the process's is not
    /// configured from the environment again).
    pub fn apply(&self, settings: &LogSettings) {
        self.configure(settings);
        self.initialised.store(true, Ordering::Relaxed);
    }

    /// Configures the filter once: the first configuration wins, so a level set at run time
    /// before it (or an earlier install) is not clobbered, and a second `App::create` of a
    /// process does not undo a change made while it ran.
    pub fn install(&self, settings: &LogSettings) {
        if self.initialised.load(Ordering::SeqCst) {
            return;
        }
        self.apply(settings);
    }

    /// Puts `settings` on the filter without counting it configured.
    fn configure(&self, settings: &LogSettings) {
        let min = settings.level.map_or(u8::MAX, |l| l as u8);
        self.min_level.store(min, Ordering::Relaxed);
        self.any_enabled.store(min != u8::MAX, Ordering::Relaxed);
        for &(category, enabled) in &settings.overrides {
            self.set_category(category, enabled);
        }
        if let Some(echo) = settings.stderr_echo {
            self.stderr_echo.store(echo, Ordering::Relaxed);
        }
    }

    /// Applies default configuration on first query if neither [`Self::install`] nor lazy
    /// initialization has run (`Error` with `std`, `Debug` in `no_std`).
    #[inline]
    fn ensure_configured(&self) {
        if !self.initialised.load(Ordering::Relaxed) && !self.defaulted.load(Ordering::Relaxed) {
            self.configure_default();
        }
    }

    fn configure_default(&self) {
        if self.defaulted.swap(true, Ordering::SeqCst) || self.initialised.load(Ordering::SeqCst) {
            return;
        }
        #[cfg(feature = "std")]
        self.configure(&LogSettings::default());
        #[cfg(not(feature = "std"))]
        self.configure(&LogSettings::without_environment());
    }
}

/// Parsed log configuration produced by `LogSettings::from_lookup` and applied with [`LogFilter::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogSettings {
    /// The minimum level; `None` is "off".
    pub level: Option<Level>,
    /// The categories the environment turned on (`+name`) or off (`-name`), in order.
    pub overrides: Vec<(Category, bool)>,
    /// Whether to echo passing records to stderr; `None` leaves the filter's echo as it is.
    pub stderr_echo: Option<bool>,
}

impl LogSettings {
    /// The settings of a build with no environment to read: Debug, so an embedder that installs a
    /// sink still gets records, matching the `std` default for a run that asked for logs.
    #[must_use]
    pub const fn without_environment() -> Self {
        Self {
            level: Some(Level::Debug),
            overrides: Vec::new(),
            stderr_echo: None,
        }
    }
}

// Process-wide filter queried by `log_*!` macros and shell `log_gate`, which have no window context.
static PROCESS: LogFilter = LogFilter::new();

/// Set the global minimum level at runtime. `None` disables logging entirely.
pub fn set_min_level(level: Option<Level>) {
    PROCESS.set_min_level(level);
}

/// Current global minimum level, or `None` when logging is off.
#[must_use]
pub fn min_level() -> Option<Level> {
    PROCESS.min_level()
}

/// Enable or silence one category at runtime, independently of the level.
pub fn set_category(category: Category, enabled: bool) {
    PROCESS.set_category(category, enabled);
}

/// Whether `category` is currently enabled, ignoring the level.
#[must_use]
pub fn category_enabled(category: Category) -> bool {
    PROCESS.category_enabled(category)
}

/// Returns `true` if records at `level` in `category` pass the process-wide filter.
///
/// Hot path invoked before formatting at log sites; keep lock-free and allocation-free.
#[must_use]
pub fn enabled(category: Category, level: Level) -> bool {
    PROCESS.ensure_configured();
    PROCESS.enabled(category, level)
}

/// Level-only test, for call sites that have no category.
#[must_use]
pub fn level_enabled(level: Level) -> bool {
    PROCESS.ensure_configured();
    PROCESS.level_enabled(level)
}

/// Returns `true` if passing records should be echoed to stderr.
///
/// Runs [`LogFilter::ensure_configured`] first so direct `log_gate::emit` callers observe the
/// same lazy defaults as `log_*!` macro call sites.
#[must_use]
pub fn stderr_echo() -> bool {
    PROCESS.ensure_configured();
    PROCESS.stderr_echo()
}

/// Turn the stderr echo on or off at runtime.
pub fn set_stderr_echo(on: bool) {
    PROCESS.set_stderr_echo(on);
}

/// Maps a lowercase `AZ_LOG` category name (such as `eventloop` or `displaylist`) to [`Category`].
#[must_use]
pub fn category_from_name(name: &str) -> Option<Category> {
    Some(match name {
        "general" => Category::General,
        "window" => Category::Window,
        "eventloop" | "event_loop" => Category::EventLoop,
        "input" => Category::Input,
        "layout" => Category::Layout,
        "text" => Category::Text,
        "displaylist" | "display_list" => Category::DisplayList,
        "rendering" | "render" => Category::Rendering,
        "resources" => Category::Resources,
        "callbacks" => Category::Callbacks,
        "timer" => Category::Timer,
        "debugserver" | "debug_server" | "debug" => Category::DebugServer,
        "platform" => Category::Platform,
        _ => return None,
    })
}

/// Parse one `AZ_LOG` value into (min level, category overrides).
///
/// Split out from [`LogSettings::from_lookup`] so it is testable without touching the
/// process environment.
#[must_use]
pub fn parse(raw: &str) -> (Option<Level>, Vec<(Category, bool)>) {
    // An `AZ_LOG` that is set but empty or unrecognized defaults to Debug.
    // Unset variables are handled by `level_for`.
    let mut level = Some(Level::Debug);
    let mut overrides: Vec<(Category, bool)> = Vec::new();
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return (level, overrides);
    }
    for token in lower.split([',', ';', ' ']).filter(|t| !t.is_empty()) {
        // +name / -name enable or silence a single category.
        if let Some(name) = token.strip_prefix('+') {
            if let Some(cat) = category_from_name(name) {
                overrides.push((cat, true));
            }
            continue;
        }
        if let Some(name) = token.strip_prefix('-') {
            if let Some(cat) = category_from_name(name) {
                overrides.push((cat, false));
            }
            continue;
        }
        level = match token {
            "0" | "off" | "false" | "none" | "no" | "disable" | "disabled" => None,
            "error" => Some(Level::Error),
            "warn" | "warning" => Some(Level::Warn),
            "info" => Some(Level::Info),
            "trace" | "all" => Some(Level::Trace),
            // "1"/"true"/"on"/"yes"/"debug"/anything unknown -> Debug.
            _ => Some(Level::Debug),
        };
    }
    (level, overrides)
}

/// Default minimum log level when none of [`LOG_REQUEST_VARS`] are set.
///
/// Defaults to `Level::Error` so unconfigured runs avoid high-volume debug output on stderr.
pub const LEVEL_WHEN_NOT_ASKED: Level = Level::Error;

/// The level to use for what `AZ_LOG` parsed to: the parsed one when logs were
/// asked for, [`LEVEL_WHEN_NOT_ASKED`] when none of the [`LOG_REQUEST_VARS`] is set.
///
/// Split out from [`LogSettings::from_lookup`] so it is testable without an environment.
#[must_use]
pub const fn level_for(asked: bool, parsed: Option<Level>) -> Option<Level> {
    if asked {
        parsed
    } else {
        Some(LEVEL_WHEN_NOT_ASKED)
    }
}

pub use crate::settings::LOG_REQUEST_VARS;

/// Returns the effective minimum log level for the process (`None` when off).
///
/// Shared by both the shell log gate and the `log` facade stderr sink so they never diverge.
#[must_use]
pub fn configured_level() -> Option<Level> {
    PROCESS.ensure_configured();
    PROCESS.min_level()
}

/// Configure the process's filter as `settings` say.
///
/// The dll builds them from the environment, once, at the start (`LogSettings::from_lookup`). The
/// first configuration of a process wins ([`LogFilter::install`]); log records asked for before
/// it were answered as an empty environment would.
pub fn install(settings: &LogSettings) {
    PROCESS.install(settings);
}

#[cfg(test)]
#[path = "log_filter_test.rs"]
mod log_filter_test;
