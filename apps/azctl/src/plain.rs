//! The words azctl's documents use for a state (`green`, `drain-advised`, `stop_placing`,
//! `tofu`) as a person reads them, in the window's language: what the badges and state cells
//! show. A word azctl starts to use later stays as it is until it has its message here.

/// `word` as it is.
fn said(word: &str) -> String {
    word.to_string()
}

/// A check row's verdict: `green`, `amber`, `red`.
#[must_use]
pub fn check_level(level: &str) -> String {
    said(level)
}

/// A disk's state in the cluster map: `new`, `burn-in`, `in`, `draining`, `out`.
#[must_use]
pub fn map_disk_state(state: &str) -> String {
    said(state)
}

/// Where a disk is in its life, as its node says: `untested`, `burn-in`, `burn-in-failed`,
/// `ready`, `serving`, `suspect`, `drain-advised`, `draining`, `drained`, `out`,
/// `safe-to-remove`, `unknown` (a row that did not verify).
#[must_use]
pub fn lifecycle(word: &str) -> String {
    said(word)
}

/// The node's verdict on a disk's health: `ok`, `suspect`, `drain`, `out-now`.
#[must_use]
pub fn disk_health(level: &str) -> String {
    said(level)
}

/// A disk's own SMART verdict: `ok`, `unhealthy`, `failed`.
#[must_use]
pub fn smart_state(state: &str) -> String {
    said(state)
}

/// A disk as the repair engine sees it: `in`, `failed`, `missing`, `compacting`.
#[must_use]
pub fn disk_condition(condition: &str) -> String {
    said(condition)
}

/// A block's fill level: `ok`, `warn`, `order`, `stop_placing`.
#[must_use]
pub fn capacity_level(level: &str) -> String {
    said(level)
}

/// An alert's severity: `critical`, `warning`, `info`.
#[must_use]
pub fn severity(severity: &str) -> String {
    said(severity)
}

/// How a server trusts the master key: `anchored`, `pinned`, `tofu`, `legacy`.
#[must_use]
pub fn trust_mode(mode: &str) -> String {
    said(mode)
}

/// A release image's state: `uploaded`, `verified`, `active`, `retired`.
#[must_use]
pub fn image_state(state: &str) -> String {
    said(state)
}

/// The step a disk test is at: `prepare`, `short-test`, `write`, `read`, `long-test`,
/// `compare`, `done`.
#[must_use]
pub fn burnin_phase(phase: &str) -> String {
    said(phase)
}

/// How a disk test ended: `passed`, `failed`, `aborted`.
#[must_use]
pub fn burnin_result(result: &str) -> String {
    said(result)
}

#[cfg(test)]
#[path = "tests/plain_tests.rs"]
mod tests;
