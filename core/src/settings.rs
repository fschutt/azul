//! Environment-driven settings for `azul-core`, parsed from an [`EnvSource`] (`azul_css::env`).
//!
//! Constructors read only the supplied `&dyn EnvSource` (never process globals), with `Default`
//! matching an empty environment. [`CoreSettings::install`] registers process-wide log, profile,
//! diagnostic, and test-hook settings; text anti-aliasing and debug overlays travel on app/window state.

use alloc::{string::String, vec::Vec};

use azul_css::env::EnvSource;

use crate::{
    log_filter::{Level, LogSettings},
    profile::{ProfileFlags, ProfileSettings},
    resources::{TextAntialiasMode, TextAntialiasing},
    rust_log::RustLog,
    window::DebugState,
};

/// The variables that ask for logs: setting one of them is a request to see more than errors.
///
/// `AZ_LOG` itself, a file or stderr to write to, a debug server, a scripted run, a recording.
pub static LOG_REQUEST_VARS: [&str; 6] = [
    "AZ_LOG",
    "AZ_LOG_FILE",
    "AZ_LOG_STDERR",
    "AZ_DEBUG",
    "AZ_E2E",
    "AZ_RECORD",
];

/// The filter string of the `log` crates, read when `AZ_LOG` is unset ([`crate::rust_log`]).
const RUST_LOG_VAR: &str = "RUST_LOG";

/// One-shot diagnostic tags silenced via `AZ_SUPPRESS` (or its `AZ_SUPRESS` alias),
/// case-insensitive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuppressSet {
    tags: Vec<String>,
}

impl SuppressSet {
    /// Creates an empty suppress set.
    #[must_use]
    pub const fn new() -> Self {
        Self { tags: Vec::new() }
    }

    /// The set a comma-separated list names; blanks are dropped.
    #[must_use]
    pub fn from_list(list: &str) -> Self {
        Self {
            tags: list
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_ascii_lowercase)
                .collect(),
        }
    }

    /// Whether the tag is in the list.
    #[must_use]
    pub fn contains(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
    }

    /// Whether the tag, or `all`, is in the list.
    #[must_use]
    pub fn contains_or_all(&self, tag: &str) -> bool {
        self.contains(tag) || self.contains("all")
    }
}

/// The diagnostic dials: which one-shot findings are silenced, the cascade trace, and the widget
/// build that goes through `DomBuilder`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiagSettings {
    /// `AZ_SUPPRESS` (`AZ_SUPRESS`): the findings that are not said.
    pub suppress: SuppressSet,
    /// `AZ_CASCADE_TRACE` is set: trace the cascade passes.
    pub cascade_trace: bool,
    /// `AZ_FLAT_WIDGETS` is set, not empty and not `0`: a widget that has both builds makes its DOM
    /// through `DomBuilder`. Off (the tree of `Dom`s) is the default.
    pub flat_widgets: bool,
}

impl DiagSettings {
    /// Creates default diagnostic settings (no suppressed tags, tracing off, tree DOM build).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            suppress: SuppressSet::new(),
            cascade_trace: false,
            flat_widgets: false,
        }
    }

    /// What the environment `env` asks for.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let list = env
            .var("AZ_SUPPRESS")
            .or_else(|| env.var("AZ_SUPRESS"))
            .unwrap_or_default();
        Self {
            suppress: SuppressSet::from_list(&list),
            cascade_trace: env.var("AZ_CASCADE_TRACE").is_some(),
            flat_widgets: env
                .var("AZ_FLAT_WIDGETS")
                .is_some_and(|value| !value.is_empty() && value != "0"),
        }
    }
}

impl RustLog {
    /// The filter `RUST_LOG` asks for: `None` when it is unset or says nothing, and when `AZ_LOG` is
    /// set, which decides alone.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Option<Self> {
        if env.is_set("AZ_LOG") {
            return None;
        }
        Self::parse(&env.var(RUST_LOG_VAR)?)
    }
}

impl LogSettings {
    /// Whether the environment asks for logs: one of [`LOG_REQUEST_VARS`] is set (to anything, an
    /// empty or a non-UTF-8 value included).
    #[must_use]
    pub fn asked(env: &dyn EnvSource) -> bool {
        LOG_REQUEST_VARS.iter().any(|name| env.is_set(name))
    }

    /// Parses log filter settings (`AZ_LOG`, else `RUST_LOG`; `AZ_LOG_STDERR` and [`LOG_REQUEST_VARS`]) from `env`.
    ///
    /// An empty environment defaults to errors only ([`crate::log_filter::LEVEL_WHEN_NOT_ASKED`]) with echo disabled.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let raw = env.var("AZ_LOG").unwrap_or_default();
        // Setting `AZ_LOG` requests logs and enables stderr echo; leaving it unset keeps runs quiet.
        // (`log_gate` separately enables echo when an active debug server is present.)
        let mut stderr_echo = (!raw.trim().is_empty()).then_some(true);
        let (parsed, overrides) = crate::log_filter::parse(&raw);
        let mut level = crate::log_filter::level_for(Self::asked(env), parsed);
        if let Some(rust_log) = RustLog::from_lookup(env) {
            // No echo here: with a logger of the host (`env_logger`) the records go there, once.
            level = rust_log.engine_level();
        }
        // Explicit override only; stderr echo defaults to enabled (see `LogFilter::stderr_echo`).
        if let Some(value) = env.var("AZ_LOG_STDERR") {
            let value = value.trim().to_ascii_lowercase();
            let off = matches!(value.as_str(), "0" | "off" | "false" | "no" | "none");
            stderr_echo = Some(!off);
        }
        // AZ_LOG=off means off, including the echo.
        if level.is_none() {
            stderr_echo = Some(false);
        }
        Self {
            level,
            overrides,
            stderr_echo,
        }
    }
}

impl Default for LogSettings {
    /// The empty environment's: errors only, every category on, the echo left as it is.
    fn default() -> Self {
        Self {
            level: Some(Level::Error),
            overrides: Vec::new(),
            stderr_echo: None,
        }
    }
}

impl ProfileSettings {
    /// Parses profiling settings (`AZ_PROFILE`, `AZ_PROFILE_OUT`) from `env`, collecting any
    /// startup warnings (unknown tokens or non-emitting modes) in [`ProfileSettings::warnings`].
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let raw = env.var("AZ_PROFILE");
        let flags = raw.as_deref().map_or_default(ProfileFlags::parse);
        let out_path = env.var("AZ_PROFILE_OUT");
        let mut warnings = Vec::new();
        // Warn on unrecognized tokens so typos like `AZ_PROFILE=phases` are not silently ignored.
        if let Some(raw) = &raw {
            let known = |t: &str| {
                matches!(
                    t.to_ascii_lowercase().as_str(),
                    "memory"
                        | "mem"
                        | "cpu"
                        | "perf"
                        | "cascade"
                        | "css"
                        | "heap"
                        | "jsonl"
                        | "detail"
                        | ""
                )
            };
            let mut unknown: Vec<&str> = raw
                .split(',')
                .map(str::trim)
                .filter(|t| !known(t))
                .collect();
            unknown.truncate(8); // a garbage value must not flood stderr
            if !unknown.is_empty() {
                warnings.push(alloc::format!(
                    "[azul][profile] AZ_PROFILE={raw:?}: unknown token(s) {unknown:?} ignored - \
                     valid values are cpu (perf), memory (mem), cascade (css), heap, jsonl, \
                     detail; combine with commas, e.g. AZ_PROFILE=cpu,memory"
                ));
            }
        }
        // Emit a single diagnostic warning when a profile combination produces no output.
        if flags.heap && !flags.jsonl {
            warnings.push(String::from(
                "[azul][profile] AZ_PROFILE=heap alone emits nothing: use \
                 AZ_PROFILE=heap,jsonl with AZ_PROFILE_OUT=<file> for the \
                 per-phase heap table (and note builds without the `probe` \
                 feature report heap as 0).",
            ));
        }
        if flags.heap && flags.jsonl && out_path.is_none() {
            warnings.push(String::from(
                "[azul][profile] AZ_PROFILE=heap,jsonl is set but \
                 AZ_PROFILE_OUT is not - no destination, nothing will be \
                 written.",
            ));
        }
        Self {
            flags,
            out_path,
            warnings,
        }
    }
}

impl TextAntialiasing {
    /// Parses text anti-aliasing settings from `env`, falling back to defaults for unset values.
    ///
    /// - `AZ_TEXT_AA`: `lcd` | `legacy` | `grayscale` | `none`
    /// - `AZ_LCD_BLEND=legacy`: legacy alias for `AZ_TEXT_AA=legacy` when `AZ_TEXT_AA` is unset or `lcd`
    /// - `AZ_LCD_CONTRAST`, `AZ_LCD_CHROMA_LIMIT`, `AZ_LCD_COVERAGE_GAMMA`: `0..=255`
    /// - `AZ_LCD_PRETILE=0` or `AZ_NO_LCD_PRETILE`: disables pre-blended tiles
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        let default = Self::default();
        let asked = env.var("AZ_TEXT_AA");
        let mut mode = match asked.as_deref() {
            Some(s) if s.eq_ignore_ascii_case("none") || s == "0" => TextAntialiasMode::Aliased,
            Some(s)
                if s.eq_ignore_ascii_case("grayscale") || s.eq_ignore_ascii_case("greyscale") =>
            {
                TextAntialiasMode::Grayscale
            }
            Some(s) if s.eq_ignore_ascii_case("legacy") => TextAntialiasMode::LcdLegacy,
            Some(s) if s.eq_ignore_ascii_case("lcd") => TextAntialiasMode::Lcd,
            _ => TextAntialiasMode::PlatformDefault,
        };
        if matches!(
            mode,
            TextAntialiasMode::PlatformDefault | TextAntialiasMode::Lcd
        ) && env
            .var("AZ_LCD_BLEND")
            .is_some_and(|v| v.eq_ignore_ascii_case("legacy"))
        {
            mode = TextAntialiasMode::LcdLegacy;
        }
        let level = |name: &str, default: u8| {
            env.var(name)
                .and_then(|v| v.parse::<u8>().ok())
                .unwrap_or(default)
        };
        Self {
            mode,
            lcd_contrast: level("AZ_LCD_CONTRAST", default.lcd_contrast),
            lcd_chroma_limit: level("AZ_LCD_CHROMA_LIMIT", default.lcd_chroma_limit),
            lcd_coverage_gamma: level("AZ_LCD_COVERAGE_GAMMA", default.lcd_coverage_gamma),
            lcd_pretile: env.var("AZ_LCD_PRETILE").is_none_or(|v| v.trim() != "0")
                && env.var("AZ_NO_LCD_PRETILE").is_none(),
        }
    }
}

impl DebugState {
    /// Parses debug overlays from `AZ_OVERLAY` via [`DebugState::from_overlay_spec`]; enabled in
    /// release builds as well so overlays can be inspected on user builds.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        env.var("AZ_OVERLAY")
            .map_or_else(Self::default, |v| Self::from_overlay_spec(v.as_str()))
    }
}

/// Everything azul-core asks of the environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoreSettings {
    /// The log filter.
    pub log: LogSettings,
    /// The profiling gate.
    pub profile: ProfileSettings,
    /// The diagnostic dials.
    pub diag: DiagSettings,
    /// The default of `AppConfig::text_antialiasing`.
    pub text_antialiasing: TextAntialiasing,
    /// The test stand-ins. [`crate::run_mode::TestHooks::NONE`] in a build without the cargo
    /// feature `test-hooks`: those variables are not even looked at.
    #[cfg(feature = "std")]
    pub test_hooks: crate::run_mode::TestHooks,
}

impl CoreSettings {
    /// Parses all [`CoreSettings`] fields from `env`, using defaults for unset variables.
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        Self {
            log: LogSettings::from_lookup(env),
            profile: ProfileSettings::from_lookup(env),
            diag: DiagSettings::from_lookup(env),
            text_antialiasing: TextAntialiasing::from_lookup(env),
            // A build without the cargo feature `test-hooks` does not even look at the switches.
            #[cfg(feature = "std")]
            test_hooks: if crate::run_mode::AVAILABLE {
                crate::run_mode::TestHooks::from_lookup(env)
            } else {
                crate::run_mode::TestHooks::NONE
            },
        }
    }

    /// Installs log filter, profiling, diagnostics, and (when `std` is enabled) test hooks globally.
    ///
    /// Must be called once at startup before logging begins; diagnostics, profiling, and test hooks
    /// are install-once. `text_antialiasing` is not installed globally and travels on `AppConfig`.
    pub fn install(&self) {
        crate::log_filter::install(&self.log);
        crate::profile::install(self.profile.clone());
        crate::diagnostics::install_settings(self.diag.clone());
        #[cfg(feature = "std")]
        crate::run_mode::install(self.test_hooks.clone());
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;
