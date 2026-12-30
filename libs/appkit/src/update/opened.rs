//! Did the new version of an app open? The app says it, and AzWorkspace shows it.
//!
//! The app writes `start.json` when it starts, and again when its first window was drawn. When no window came, AzWorkspace says "0.3.1 did
//! not open" beside the app and offers "Go back to 0.3.0". The person decides.
//!
//! **Nothing is started, ended or put back because of the file**: any program of the person can write it. It is shown, and it decides one thing:
//! when 0.3.2 is installed over a 0.3.1 that did not open, 0.3.0 stays the version to go back to ([`install::place`]). A file that is missing or
//! cannot be read, for example of an app without the update kit, says nothing: no line is shown, and 0.3.1 is kept.
//!
//! No azul types here: tested without a window.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{
    install, read_json,
    seen::{self, Hole},
    write_json, AppPaths, Release, RELEASE_FILE,
};

/// How long a window may take, in seconds.
const WAITS: u64 = 60;

/// `start.json`: how far `version` came at its last start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Start {
    version: String,
    pid: u32,
    window: Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Window {
    /// The app was started at this time, in seconds since 1970.
    NotYet {
        since_unix: u64,
    },
    Drawn,
}

/// Whether the app has to say when its window is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Report {
    Due,
    /// It has said it, now or at an earlier start, or nobody asks.
    Done,
}

/// The record of the app's last start. An uninstall takes it along.
#[must_use]
pub fn file(paths: &AppPaths) -> PathBuf {
    paths.registry.join("start.json")
}

/// Removes the record: another version is put in place, or it cannot be kept right.
pub(super) fn forget(paths: &AppPaths) {
    if let Err(e) = std::fs::remove_file(file(paths)) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("[update] {}: {e}", file(paths).display());
        }
    }
}

fn write(paths: &AppPaths, version: &str, window: Window) -> Report {
    let start = Start {
        version: version.to_string(),
        pid: std::process::id(),
        window,
    };
    if let Err(e) = write_json(&file(paths), &start) {
        eprintln!("[update] {}: {e}", file(paths).display());
        // An old record would say something wrong about this start.
        forget(paths);
        return Report::Done;
    }
    match window {
        Window::NotYet { .. } => Report::Due,
        Window::Drawn => Report::Done,
    }
}

/// The running `version` was started. It is only written down until this version has shown a window once, and when there is a version to go back to.
#[must_use]
pub fn started(paths: &AppPaths, version: &str, now_unix: u64) -> Report {
    let has_opened = read_json::<Start>(&file(paths))
        .is_some_and(|start| start.version == version && start.window == Window::Drawn);
    if has_opened || install::previous_release(paths).is_none() {
        return Report::Done;
    }
    write(
        paths,
        version,
        Window::NotYet {
            since_unix: now_unix,
        },
    )
}

/// The first window of the running `version` was drawn.
pub fn drawn(paths: &AppPaths, version: &str) {
    write(paths, version, Window::Drawn);
}

/// A version that was started and did not open, for the line in AzWorkspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DidNotOpen {
    pub version: String,
    /// The version to go back to.
    pub back: String,
    /// Whether that one has a security hole.
    pub hole: Hole,
}

/// The version in place, when its last start showed no window: 60 seconds have passed since then, or the program has ended. A person who closed it before
/// its window came sees the line as well, and the next update then keeps the version before this one, not this one. `is_running` says whether a process is still there.
#[must_use]
pub fn did_not_open(
    paths: &AppPaths,
    now_unix: u64,
    is_running: impl FnOnce(u32) -> bool,
) -> Option<DidNotOpen> {
    let start: Start = read_json(&file(paths))?;
    let there: Release = read_json(&paths.current().join(RELEASE_FILE))?;
    let back = install::previous_release(paths)?;
    let is_late = match start.window {
        Window::Drawn => false,
        Window::NotYet { since_unix } => {
            now_unix.saturating_sub(since_unix) > WAITS || !is_running(start.pid)
        }
    };
    (is_late && start.version == there.version).then(|| DidNotOpen {
        hole: seen::hole_of(paths, &back),
        version: start.version,
        back: back.version,
    })
}

#[cfg(test)]
#[path = "opened_test.rs"]
mod tests;
