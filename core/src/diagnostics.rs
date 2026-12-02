//! In-process framework diagnostics ring buffer and configurable output sink.
//!
//! Diagnostic messages (such as DOM lints) are routed through an installable [`DiagnosticSink`]
//! (defaulting to stderr) and recorded into a bounded process-wide ring buffer so integration
//! tests can assert on emitted or suppressed warnings via [`recorded`] and [`test_lock`].

#[cfg(feature = "std")]
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Mutex, OnceLock},
};

use crate::settings::DiagSettings;

/// Default diagnostic settings used before [`install_settings`] is called.
static NO_SETTINGS: DiagSettings = DiagSettings::new();

/// Most diagnostics retained. Older ones are dropped.
#[cfg(feature = "std")]
const CAPACITY: usize = 256;

/// Sink callback invoked for each emitted diagnostic alongside ring-buffer recording.
///
/// Defaults to stderr; call [`set_sink`] to route diagnostics to a custom logger.
#[cfg(feature = "std")]
pub type DiagnosticSink = fn(&str);

/// Writes a diagnostic line, ignoring I/O errors such as a closed stderr pipe (`EPIPE`)
/// because `eprintln!` panics when writing fails.
#[cfg(feature = "std")]
fn write_diagnostic(mut out: impl std::io::Write, message: &str) {
    use std::io::Write as _;
    // Use `drop` rather than `let _ =` (denied by lint) to explicitly discard `io::Result`.
    drop(writeln!(out, "{message}"));
}

#[cfg(feature = "std")]
fn default_sink(message: &str) {
    write_diagnostic(std::io::stderr().lock(), message);
}

/// Maximum distinct [`Diagnostics::emit_once`] keys remembered before suppressing further notices.
#[cfg(feature = "std")]
const MAX_ONCE_KEYS: usize = 1024;

/// The [`Diagnostics::emit_once`] keys emitted so far, and whether the cap was reached.
#[cfg(feature = "std")]
#[derive(Debug, Default)]
struct OnceKeys {
    keys: BTreeSet<u64>,
    capped: bool,
}

/// Recorder for framework diagnostics holding a bounded message ring, output sink,
/// scenario tag, and deduplicated `emit_once` keys.
///
/// Free functions in this module target a process-wide instance; tests can create
/// isolated instances via [`Diagnostics::new`].
#[cfg(feature = "std")]
#[derive(Debug)]
pub struct Diagnostics {
    /// The last [`CAPACITY`] diagnostics, oldest first.
    ring: Mutex<VecDeque<String>>,
    /// Where a diagnostic goes besides the ring.
    sink: Mutex<DiagnosticSink>,
    /// Active test scenario label attached to emitted diagnostics (`[test=<name>]`).
    ///
    /// Stored as a single string rather than a stack because e2e scenarios execute serially.
    scope: Mutex<Option<String>>,
    /// The findings said once ([`Self::emit_once`]).
    once: Mutex<OnceKeys>,
    /// What the tests that share this recorder take ([`Self::test_lock`]).
    test_lock: Mutex<()>,
    /// Process environment diagnostic settings, installed once via [`Self::install_settings`].
    settings: OnceLock<DiagSettings>,
}

#[cfg(feature = "std")]
impl Default for Diagnostics {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "std")]
impl Diagnostics {
    /// Creates a recorder with an empty ring, stderr sink, no scope, and no recorded findings.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ring: Mutex::new(VecDeque::new()),
            sink: Mutex::new(default_sink),
            scope: Mutex::new(None),
            once: Mutex::new(OnceKeys {
                keys: BTreeSet::new(),
                capped: false,
            }),
            test_lock: Mutex::new(()),
            settings: OnceLock::new(),
        }
    }

    /// Installs the dials of the environment; the first install wins, so what is silenced never
    /// changes while a process runs.
    pub fn install_settings(&self, settings: DiagSettings) {
        drop(self.settings.set(settings));
    }

    /// Returns the installed [`DiagSettings`], or default settings (none silenced, no trace) if unset.
    #[must_use]
    pub fn settings(&self) -> &DiagSettings {
        self.settings.get().unwrap_or(&NO_SETTINGS)
    }

    /// Replaces the diagnostic output sink (defaults to stderr).
    ///
    /// Passing a no-op sink silences output while still recording into the ring buffer.
    pub fn set_sink(&self, new_sink: DiagnosticSink) {
        if let Ok(mut s) = self.sink.lock() {
            *s = new_sink;
        }
    }

    /// Name the scenario now running. Pass `None` when it ends.
    pub fn set_scope(&self, name: Option<String>) {
        if let Ok(mut sc) = self.scope.lock() {
            *sc = name;
        }
    }

    /// The scenario now running, if any.
    #[must_use]
    pub fn current_scope(&self) -> Option<String> {
        self.scope.lock().ok().and_then(|sc| sc.clone())
    }

    /// Emits a pre-formatted diagnostic to the active sink and records it in the ring buffer.
    pub fn emit(&self, message: String) {
        // Tag with the running scenario so a Grafana query can follow ONE test.
        let tagged = match self.current_scope() {
            Some(test) => format!("[test={test}] {message}"),
            None => message,
        };
        let f = self.sink.lock().map(|s| *s).unwrap_or(default_sink);
        f(&tagged);
        self.record(tagged);
    }

    /// Calls [`Self::emit`] at most once per `key`, returning `true` if emitted.
    ///
    /// Keys identify a distinct finding; `message` is only evaluated on first emission, and
    /// [`Self::clear`] resets the seen key set along with the ring buffer.
    pub fn emit_once(&self, key: u64, message: impl FnOnce() -> String) -> bool {
        let newly_capped = {
            let Ok(mut once) = self.once.lock() else {
                return false; // a poisoned set must never take the app down
            };
            if once.capped || once.keys.contains(&key) {
                return false;
            }
            if once.keys.len() >= MAX_ONCE_KEYS {
                once.capped = true;
                true
            } else {
                once.keys.insert(key);
                false
            }
        };
        if newly_capped {
            self.emit(format!(
                "[azul][diagnostics] {MAX_ONCE_KEYS} distinct findings reported - further \
                 findings are not printed"
            ));
            return false;
        }
        self.emit(message());
        true
    }

    /// Records a diagnostic in the ring buffer without invoking the output sink.
    pub fn record(&self, message: String) {
        let Ok(mut r) = self.ring.lock() else {
            return; // a poisoned diagnostics ring must never take the app down
        };
        if r.len() == CAPACITY {
            r.pop_front();
        }
        r.push_back(message);
    }

    /// Every diagnostic recorded so far, oldest first.
    #[must_use]
    pub fn recorded(&self) -> Vec<String> {
        self.ring
            .lock()
            .map(|r| r.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Does any recorded diagnostic contain `needle`?
    #[must_use]
    pub fn any_contains(&self, needle: &str) -> bool {
        self.ring
            .lock()
            .map(|r| r.iter().any(|m| m.contains(needle)))
            .unwrap_or(false)
    }

    /// Clears the ring buffer and resets `emit_once` keys so later steps can re-observe findings.
    pub fn clear(&self) {
        if let Ok(mut r) = self.ring.lock() {
            r.clear();
        }
        // The once-only findings with it: a step that clears to observe a lint
        // must see it fire again (`emit_once`).
        if let Ok(mut once) = self.once.lock() {
            once.keys.clear();
            once.capped = false;
        }
    }

    /// Mutex serializing tests that read or clear this recorder's shared ring buffer.
    #[must_use]
    pub const fn test_lock(&self) -> &Mutex<()> {
        &self.test_lock
    }
}

// Process-wide recorder shared by the free functions below because core/layout lint emitters
// do not carry a window or app handle.
#[cfg(feature = "std")]
static PROCESS: Diagnostics = Diagnostics::new();

/// Routes process diagnostics to `new_sink` instead of stderr while still recording to the ring.
#[cfg(feature = "std")]
pub fn set_sink(new_sink: DiagnosticSink) {
    PROCESS.set_sink(new_sink);
}

/// Name the scenario now running. Pass `None` when it ends.
#[cfg(feature = "std")]
pub fn set_scope(name: Option<String>) {
    PROCESS.set_scope(name);
}

/// The scenario now running, if any.
#[cfg(feature = "std")]
#[must_use]
pub fn current_scope() -> Option<String> {
    PROCESS.current_scope()
}

/// Emits a pre-formatted diagnostic to the process sink and records it in the ring buffer.
#[cfg(feature = "std")]
pub fn emit(message: String) {
    PROCESS.emit(message);
}

/// Calls [`emit`] at most once per `key`, returning `true` if emitted.
///
/// Keys identify a distinct finding; `message` is only evaluated on first emission, and
/// [`clear`] resets the seen key set along with the ring buffer.
#[cfg(feature = "std")]
pub fn emit_once(key: u64, message: impl FnOnce() -> String) -> bool {
    PROCESS.emit_once(key, message)
}

/// Records a diagnostic in the process ring buffer without invoking the output sink.
#[cfg(feature = "std")]
pub fn record(message: String) {
    PROCESS.record(message);
}

/// Every diagnostic recorded so far, oldest first.
#[cfg(feature = "std")]
#[must_use]
pub fn recorded() -> Vec<String> {
    PROCESS.recorded()
}

/// Does any recorded diagnostic contain `needle`?
#[cfg(feature = "std")]
#[must_use]
pub fn any_contains(needle: &str) -> bool {
    PROCESS.any_contains(needle)
}

/// Shared mutex for tests across the workspace that inspect or clear the process ring buffer.
#[cfg(feature = "std")]
#[must_use]
pub fn test_lock() -> &'static Mutex<()> {
    PROCESS.test_lock()
}

/// Clears the process ring buffer and resets `emit_once` keys.
#[cfg(feature = "std")]
pub fn clear() {
    PROCESS.clear();
}

/// Installs the diagnostic dials of the process's environment, once at the start.
///
/// That is [`DiagSettings::from_lookup`]; the first install wins.
#[cfg(feature = "std")]
pub fn install_settings(settings: DiagSettings) {
    PROCESS.install_settings(settings);
}

/// Returns the process [`DiagSettings`] installed via [`install_settings`], or defaults if unset.
#[cfg(feature = "std")]
#[must_use]
pub fn settings() -> &'static DiagSettings {
    PROCESS.settings()
}

/// `no_std` builds have no environment: the dials of an empty one.
#[cfg(not(feature = "std"))]
pub fn install_settings(_settings: DiagSettings) {}

/// `no_std` builds have no environment: the dials of an empty one.
#[cfg(not(feature = "std"))]
#[must_use]
pub fn settings() -> &'static DiagSettings {
    &NO_SETTINGS
}

#[cfg(not(feature = "std"))]
pub fn emit(_message: alloc::string::String) {}
#[cfg(not(feature = "std"))]
pub fn record(_message: alloc::string::String) {}
#[cfg(not(feature = "std"))]
pub fn emit_once(_key: u64, _message: impl FnOnce() -> alloc::string::String) -> bool {
    false
}
#[cfg(not(feature = "std"))]
#[must_use]
pub fn recorded() -> alloc::vec::Vec<alloc::string::String> {
    alloc::vec::Vec::new()
}
#[cfg(not(feature = "std"))]
#[must_use]
pub fn any_contains(_needle: &str) -> bool {
    false
}
#[cfg(not(feature = "std"))]
pub fn clear() {}

#[cfg(test)]
#[path = "diagnostics_test.rs"]
mod diagnostics_test;
