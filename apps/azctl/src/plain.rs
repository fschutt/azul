//! The words azctl's documents use for a state (`green`, `drain-advised`, `stop_placing`,
//! `tofu`) as a person reads them, in the window's language: what the badges and state cells
//! show. A word azctl starts to use later stays as it is until it has its message here.

use crate::l10n::t;

/// The words of `key`, or `word` as it is when it has none.
fn said(word: &str, key: Option<&'static str>) -> String {
    key.map_or_else(|| word.to_string(), t)
}

/// A check row's verdict: `green`, `amber`, `red`.
#[must_use]
pub fn check_level(level: &str) -> String {
    said(
        level,
        match level {
            "green" => Some("azctl-state-check-green"),
            "amber" => Some("azctl-state-check-amber"),
            "red" => Some("azctl-state-check-red"),
            _ => None,
        },
    )
}

/// A disk's state in the cluster map: `new`, `burn-in`, `in`, `draining`, `out`.
#[must_use]
pub fn map_disk_state(state: &str) -> String {
    said(
        state,
        match state {
            "new" => Some("azctl-state-map-disk-new"),
            "burn-in" => Some("azctl-state-map-disk-burn-in"),
            "in" => Some("azctl-state-map-disk-in"),
            "draining" => Some("azctl-state-map-disk-draining"),
            "out" => Some("azctl-state-map-disk-out"),
            _ => None,
        },
    )
}

/// Where a disk is in its life, as its node says: `untested`, `burn-in`, `burn-in-failed`,
/// `ready`, `serving`, `suspect`, `drain-advised`, `draining`, `drained`, `out`,
/// `safe-to-remove`, `unknown` (a row that did not verify).
#[must_use]
pub fn lifecycle(word: &str) -> String {
    said(
        word,
        match word {
            "untested" => Some("azctl-state-life-untested"),
            "burn-in" => Some("azctl-state-life-burn-in"),
            "burn-in-failed" => Some("azctl-state-life-burn-in-failed"),
            "ready" => Some("azctl-state-life-ready"),
            "serving" => Some("azctl-state-life-serving"),
            "suspect" => Some("azctl-state-life-suspect"),
            "drain-advised" => Some("azctl-state-life-drain-advised"),
            "draining" => Some("azctl-state-life-draining"),
            "drained" => Some("azctl-state-life-drained"),
            "out" => Some("azctl-state-life-out"),
            "safe-to-remove" => Some("azctl-state-life-safe-to-remove"),
            "unknown" => Some("azctl-state-life-unknown"),
            _ => None,
        },
    )
}

/// The node's verdict on a disk's health: `ok`, `suspect`, `drain`, `out-now`.
#[must_use]
pub fn disk_health(level: &str) -> String {
    said(
        level,
        match level {
            "ok" => Some("azctl-state-disk-health-ok"),
            "suspect" => Some("azctl-state-disk-health-suspect"),
            "drain" => Some("azctl-state-disk-health-drain"),
            "out-now" => Some("azctl-state-disk-health-out-now"),
            _ => None,
        },
    )
}

/// A disk's own SMART verdict: `ok`, `unhealthy`, `failed`.
#[must_use]
pub fn smart_state(state: &str) -> String {
    said(
        state,
        match state {
            "ok" => Some("azctl-state-smart-ok"),
            "unhealthy" => Some("azctl-state-smart-unhealthy"),
            "failed" => Some("azctl-state-smart-failed"),
            _ => None,
        },
    )
}

/// A disk as the repair engine sees it: `in`, `failed`, `missing`, `compacting`.
#[must_use]
pub fn disk_condition(condition: &str) -> String {
    said(
        condition,
        match condition {
            "in" => Some("azctl-state-condition-in"),
            "failed" => Some("azctl-state-condition-failed"),
            "missing" => Some("azctl-state-condition-missing"),
            "compacting" => Some("azctl-state-condition-compacting"),
            _ => None,
        },
    )
}

/// A block's fill level: `ok`, `warn`, `order`, `stop_placing`.
#[must_use]
pub fn capacity_level(level: &str) -> String {
    said(
        level,
        match level {
            "ok" => Some("azctl-state-capacity-ok"),
            "warn" => Some("azctl-state-capacity-warn"),
            "order" => Some("azctl-state-capacity-order"),
            "stop_placing" => Some("azctl-state-capacity-stop-placing"),
            _ => None,
        },
    )
}

/// An alert's severity: `critical`, `warning`, `info`.
#[must_use]
pub fn severity(severity: &str) -> String {
    said(
        severity,
        match severity {
            "critical" => Some("azctl-state-severity-critical"),
            "warning" => Some("azctl-state-severity-warning"),
            "info" => Some("azctl-state-severity-info"),
            _ => None,
        },
    )
}

/// How a server trusts the master key: `anchored`, `pinned`, `tofu`, `legacy`.
#[must_use]
pub fn trust_mode(mode: &str) -> String {
    said(
        mode,
        match mode {
            "anchored" => Some("azctl-state-trust-anchored"),
            "pinned" => Some("azctl-state-trust-pinned"),
            "tofu" => Some("azctl-state-trust-tofu"),
            "legacy" => Some("azctl-state-trust-legacy"),
            _ => None,
        },
    )
}

/// A release image's state: `uploaded`, `verified`, `active`, `retired`.
#[must_use]
pub fn image_state(state: &str) -> String {
    said(
        state,
        match state {
            "uploaded" => Some("azctl-state-image-uploaded"),
            "verified" => Some("azctl-state-image-verified"),
            "active" => Some("azctl-state-image-active"),
            "retired" => Some("azctl-state-image-retired"),
            _ => None,
        },
    )
}

/// The step a disk test is at: `prepare`, `short-test`, `write`, `read`, `long-test`,
/// `compare`, `done`.
#[must_use]
pub fn burnin_phase(phase: &str) -> String {
    said(
        phase,
        match phase {
            "prepare" => Some("azctl-state-burnin-phase-prepare"),
            "short-test" => Some("azctl-state-burnin-phase-short-test"),
            "write" => Some("azctl-state-burnin-phase-write"),
            "read" => Some("azctl-state-burnin-phase-read"),
            "long-test" => Some("azctl-state-burnin-phase-long-test"),
            "compare" => Some("azctl-state-burnin-phase-compare"),
            "done" => Some("azctl-state-burnin-phase-done"),
            _ => None,
        },
    )
}

/// How a disk test ended: `passed`, `failed`, `aborted`.
#[must_use]
pub fn burnin_result(result: &str) -> String {
    said(
        result,
        match result {
            "passed" => Some("azctl-state-burnin-result-passed"),
            "failed" => Some("azctl-state-burnin-result-failed"),
            "aborted" => Some("azctl-state-burnin-result-aborted"),
            _ => None,
        },
    )
}

#[cfg(test)]
#[path = "tests/plain_tests.rs"]
mod tests;
