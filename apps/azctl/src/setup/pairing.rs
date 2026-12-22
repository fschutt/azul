//! The pairing a window runs: one at a time, its session kept here between the calls that start
//! it, wait for the phone and finish it. Each of those calls runs on a job thread of its own;
//! the session (the computer's pairing endpoint on a runtime of its own) outlives them all.

use std::sync::{Arc, Mutex, MutexGuard};

use azctl::api::{self, Failure, PairCode, PairOptions, PairSession, PairStart, PairedView};

/// The pairing in progress, if one is.
static SESSION: Mutex<Option<Arc<PairSession>>> = Mutex::new(None);

fn session() -> MutexGuard<'static, Option<Arc<PairSession>>> {
    SESSION.lock().unwrap_or_else(|p| p.into_inner())
}

fn none_running() -> Failure {
    Failure {
        kind: azctl::api::kinds::USAGE.to_string(),
        message: "no pairing is running: start one".to_string(),
        ..Failure::default()
    }
}

/// Whether a pairing is running.
#[must_use]
pub fn running() -> bool {
    session().is_some()
}

/// Starts a pairing in which this computer is named `name`, in place of one still running.
///
/// # Errors
/// The library's failure (a name it refuses, no network address, the keychain).
pub fn start(io: azctl::Io, name: &str) -> Result<PairStart, Failure> {
    cancel();
    let s = api::pair_start(io, &PairOptions { name: name.to_string() })?;
    let start = s.start.clone();
    *session() = Some(Arc::new(s));
    Ok(start)
}

/// Waits for the phone that scans the code: the digits to compare.
///
/// # Errors
/// No pairing, or it ended without a phone (expired, cancelled, three wrong codes).
pub fn wait() -> Result<PairCode, Failure> {
    let s = session().clone().ok_or_else(none_running)?;
    api::pair_wait(&s)
}

/// The owner compared the digits; the pairing ends either way.
///
/// # Errors
/// No pairing, the digits refused on either side, the phone's acceptance.
pub fn confirm(io: azctl::Io, same: bool) -> Result<PairedView, Failure> {
    let s = session().take().ok_or_else(none_running)?;
    api::pair_confirm(io, &s, same)
}

/// Stops the pairing that runs: a wait for its phone returns.
pub fn cancel() {
    let s = session().take();
    if let Some(s) = s {
        s.cancel();
    }
}
