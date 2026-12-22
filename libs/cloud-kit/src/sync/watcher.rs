//! The watcher that wakes a pass soon after something in the folder changed: azlin-storage's
//! ([`azul_storage::watcher`], which the apps that keep files in a synced folder use too), and what
//! a folder it cannot watch is for the sync's problem list.

pub use azul_storage::watcher::*;

use super::problems;

/// The problem a partly watched folder is for the problem list, once per pass: a warning (the
/// folder syncs, later).
#[must_use]
pub fn coverage_problem(coverage: &Coverage) -> Option<problems::Problem> {
    coverage.sentence().map(|sentence| {
        problems::Problem::new(problems::Code::WatchLimited, "", sentence)
    })
}

/// The problem of a folder no watcher could be started on (`inotify_init1` refused: the user's limit of
/// watch instances is used up): the same warning, with the system's own words. `None` for a folder
/// that is not there - the pass reports that itself.
#[must_use]
pub fn unwatchable_problem(error: &std::io::Error) -> Option<problems::Problem> {
    if error.kind() == std::io::ErrorKind::NotFound {
        return None;
    }
    Some(problems::Problem::new(
        problems::Code::WatchLimited,
        "",
        format!(
            "the folder cannot be watched ({error}): a change in it is found by a pass within {} \
             seconds, not at once",
            PARTIAL_RESCAN.as_secs()
        ),
    ))
}
