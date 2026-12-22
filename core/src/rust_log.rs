//! `RUST_LOG`, the filter string of the `log` crates (`warn`, `azul=debug`, `info,turso=off`), for a
//! run that sets no `AZ_LOG`.
//!
//! The rules are those of `env_logger`: directives are separated by commas, a directive without a
//! target counts for every target, the longest target that is a prefix of a record's target wins.
//! A target no directive names keeps its errors, as a run without either variable does.
//!
//! It is the filter of the engine's built-in stderr logger. Where the host installed a logger
//! (`env_logger`), that one reads `RUST_LOG` and the engine leaves its own levels alone.

use alloc::{string::String, vec::Vec};

use crate::log_filter::{Level, LEVEL_WHEN_NOT_ASKED};

/// The target of the engine's own records.
const ENGINE_TARGET: &str = "azul";

/// How many directives of a filter string are read; the rest is ignored.
const MAX_DIRECTIVES: usize = 64;

/// A parsed `RUST_LOG`: the targets it names, each with its level (`None` is off).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustLog {
    /// `("", level)` is the directive for every target.
    directives: Vec<(String, Option<Level>)>,
}

impl RustLog {
    /// Parses a filter string. A directive with an unknown level is skipped; `None` when no directive
    /// is left. The regular expression `env_logger` takes after a `/` is ignored.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let directives: Vec<_> = raw
            .split('/')
            .next()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|directive| !directive.is_empty())
            .take(MAX_DIRECTIVES)
            .filter_map(|directive| match directive.split_once('=') {
                Some((target, "")) => Some((target.trim(), Some(Level::Trace))),
                Some((target, level)) => level_from(level).map(|level| (target.trim(), level)),
                None => Some(level_from(directive).map_or((directive, Some(Level::Trace)), |l| ("", l))),
            })
            .map(|(target, level)| (String::from(target), level))
            .collect();
        (!directives.is_empty()).then_some(Self { directives })
    }

    /// The least severe level that passes for `target`, `None` when it is off.
    #[must_use]
    pub fn level_of(&self, target: &str) -> Option<Level> {
        self.directives
            .iter()
            .filter(|(name, _)| target.starts_with(name.as_str()))
            // the last of two equally long names wins
            .max_by_key(|(name, _)| name.len())
            .map_or(Some(LEVEL_WHEN_NOT_ASKED), |(_, level)| *level)
    }

    /// The level of the engine as a whole: the most talkative of its own target and of the targets
    /// below it (`azul::window=debug`).
    #[must_use]
    pub fn engine_level(&self) -> Option<Level> {
        self.directives
            .iter()
            .filter(|(name, _)| name.starts_with(ENGINE_TARGET))
            .filter_map(|(_, level)| *level)
            .chain(self.level_of(ENGINE_TARGET))
            .min()
    }

    /// The level of the engine's log gate under this filter, for a run whose gate stands at `current`.
    ///
    /// A run that asked for nothing (it stands at [`LEVEL_WHEN_NOT_ASKED`]) gets the level of the
    /// filter. A run that asked for logs (`AZ_DEBUG`, `AZ_RECORD`, `AZ_LOG_FILE`) keeps at least
    /// what it asked for: a `RUST_LOG` meant for another program never shortens its records.
    #[must_use]
    pub fn gate_level(&self, current: Option<Level>) -> Option<Level> {
        if current == Some(LEVEL_WHEN_NOT_ASKED) {
            self.engine_level()
        } else {
            current.into_iter().chain(self.engine_level()).min()
        }
    }

    /// The most talkative level of any target; `None` when everything is off.
    #[must_use]
    pub fn max_level(&self) -> Option<Level> {
        if self.directives.iter().any(|(name, _)| name.is_empty()) {
            self.directives.iter().filter_map(|(_, level)| *level).min()
        } else {
            self.directives
                .iter()
                .filter_map(|(_, level)| *level)
                .chain(Some(LEVEL_WHEN_NOT_ASKED))
                .min()
        }
    }
}

/// `off`, `error`, `warn`, `info`, `debug` or `trace` in any case; the outer `None` is "no level".
fn level_from(word: &str) -> Option<Option<Level>> {
    match word.trim().to_ascii_lowercase().as_str() {
        "off" => Some(None),
        "error" => Some(Some(Level::Error)),
        "warn" => Some(Some(Level::Warn)),
        "info" => Some(Some(Level::Info)),
        "debug" => Some(Some(Level::Debug)),
        "trace" => Some(Some(Level::Trace)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "rust_log_test.rs"]
mod tests;
