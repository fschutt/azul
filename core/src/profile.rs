//! Unified profiling gate configured via `AZ_PROFILE` and `AZ_PROFILE_OUT`.
//!
//! `ProfileSettings::from_lookup` parses `AZ_PROFILE` once at startup and installs it via
//! [`install`]. Supported independent tokens: `memory`, `cpu`, `cascade`, `heap`, `jsonl`, and
//! `detail`. `AZ_PROFILE_OUT=<path>` selects the JSONL heap-probe file (unset suppresses output;
//! `no_std` and WASM builds treat profiling as a no-op).

use alloc::{string::String, vec::Vec};

/// Set of active `AZ_PROFILE` tokens. Parsed once from the env var.
// independent profile toggles parsed from the env var; a bitflags type would
// not improve this flat set of named booleans.
#[allow(clippy::struct_excessive_bools)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileFlags {
    pub memory: bool,
    pub cpu: bool,
    pub cascade: bool,
    pub heap: bool,
    pub jsonl: bool,
    pub detail: bool,
}

impl ProfileFlags {
    pub(crate) fn parse(value: &str) -> Self {
        let mut f = Self::default();
        for tok in value.split(',') {
            let t = tok.trim();
            if t.eq_ignore_ascii_case("memory") || t.eq_ignore_ascii_case("mem") {
                f.memory = true;
            } else if t.eq_ignore_ascii_case("cpu") || t.eq_ignore_ascii_case("perf") {
                f.cpu = true;
            } else if t.eq_ignore_ascii_case("cascade") || t.eq_ignore_ascii_case("css") {
                f.cascade = true;
            } else if t.eq_ignore_ascii_case("heap") {
                f.heap = true;
            } else if t.eq_ignore_ascii_case("jsonl") {
                f.jsonl = true;
            } else if t.eq_ignore_ascii_case("detail") {
                f.detail = true;
            }
        }
        f
    }
}

/// Parsed `AZ_PROFILE` and `AZ_PROFILE_OUT` configuration installed via [`install`].
///
/// `Default` disables all profiling flags and leaves `out_path` unset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileSettings {
    /// The active modes.
    pub flags: ProfileFlags,
    /// `AZ_PROFILE_OUT` path for JSONL heap probes, or `None` when disabled.
    pub out_path: Option<String>,
    /// Startup warnings printed once to stderr by [`install`] (e.g. unknown tokens or no-op combinations).
    pub warnings: Vec<String>,
}

// Process-wide profiling gate, installed once at startup and read-only afterward.
// Stored globally rather than per-window because per-property lookups (`prop_cache::get_property`)
// carry no window handle.
#[cfg(feature = "std")]
use std::sync::OnceLock;

#[cfg(feature = "std")]
static SETTINGS: OnceLock<ProfileSettings> = OnceLock::new();

/// Installs process-wide profiling settings and logs any startup warnings to stderr.
///
/// Only the first call takes effect; without `std`, profiling stays disabled and `settings` is dropped.
pub fn install(settings: ProfileSettings) {
    #[cfg(feature = "std")]
    {
        for line in &settings.warnings {
            eprintln!("{line}");
        }
        drop(SETTINGS.set(settings));
    }
    #[cfg(not(feature = "std"))]
    {
        drop(settings);
    }
}

#[cfg(feature = "std")]
#[inline]
#[must_use]
pub fn flags() -> ProfileFlags {
    SETTINGS.get().map_or_else(ProfileFlags::default, |s| s.flags)
}

/// `no_std` builds have no environment; profiling is always off.
#[cfg(not(feature = "std"))]
#[inline]
#[must_use]
pub fn flags() -> ProfileFlags {
    ProfileFlags::default()
}

/// Returns the configured `AZ_PROFILE_OUT=<path>` destination for JSONL heap probes, or `None` if unset.
#[cfg(feature = "std")]
#[inline]
#[must_use]
pub fn out_path() -> Option<&'static str> {
    SETTINGS.get().and_then(|s| s.out_path.as_deref())
}

/// `no_std` builds have no environment; no output path.
#[cfg(not(feature = "std"))]
#[inline]
#[must_use]
pub fn out_path() -> Option<&'static str> {
    None
}

#[inline]
#[must_use]
pub fn memory_enabled() -> bool {
    flags().memory
}

#[inline]
#[must_use]
pub fn cpu_enabled() -> bool {
    flags().cpu
}

#[inline]
#[must_use]
pub fn cascade_enabled() -> bool {
    flags().cascade
}

#[inline]
#[must_use]
pub fn heap_enabled() -> bool {
    flags().heap
}

#[inline]
#[must_use]
pub fn jsonl_enabled() -> bool {
    flags().jsonl
}

#[inline]
#[must_use]
pub fn detail_enabled() -> bool {
    flags().detail
}

#[cfg(test)]
#[path = "profile_test.rs"]
mod profile_test;
