//! When an app looks at a folder other devices write into, and when it tries failed writes again: the
//! folder's [`Watcher`] heard something, the window got the focus, or (where nothing watches) now and
//! then. A look ([`crate::shared_files::scan`]) and a batch of writes never run at once, so that a look
//! cannot bring back what a write just replaced.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use azul_storage::watcher::Watcher;

/// How often a folder is looked at that nothing watches.
pub const LOOK_EVERY: Duration = Duration::from_secs(30);
/// The least time between two looks a timer starts: a sync tool that writes a thousand files is one or
/// two looks, not a thousand.
pub const LOOK_GAP: Duration = Duration::from_secs(2);
/// How long after a failed write it is tried again.
pub const RETRY_AFTER: Duration = Duration::from_secs(10);

/// One folder's looks. The app asks [`Lookout::due`] from a timer, starts the scan on a thread when
/// [`Lookout::begin`] says so, and hands the answer to [`Lookout::done`].
#[derive(Default)]
pub struct Lookout {
    watcher: Option<Watcher>,
    looking: bool,
    wanted: bool,
    last: Option<Instant>,
    retry_at: Option<Instant>,
}

/// Watches `folder` (made when it is not there). Blocks a moment: the thread of the first look calls it.
#[must_use]
pub fn watch(folder: &Path) -> Option<Watcher> {
    std::fs::create_dir_all(folder).ok()?;
    match Watcher::start(folder) {
        Ok(watcher) => Some(watcher),
        Err(e) => {
            eprintln!("{} is not watched: {e}", folder.display());
            None
        }
    }
}

impl Lookout {
    #[must_use]
    pub fn new() -> Lookout {
        Lookout::default()
    }

    /// A look is on its way: no batch of writes starts.
    #[must_use]
    pub fn is_looking(&self) -> bool {
        self.looking
    }

    /// The folder has no watcher yet: the next look starts one ([`watch`]).
    #[must_use]
    pub fn needs_watcher(&self) -> bool {
        self.watcher.is_none()
    }

    /// Something may have changed: the next [`Lookout::due`] says so.
    pub fn want(&mut self) {
        self.wanted = true;
    }

    /// Whether a look starts now; `writing`: a batch is on its way, and the look waits for it.
    pub fn begin(&mut self, writing: bool) -> bool {
        if self.looking || writing {
            self.wanted = true;
            return false;
        }
        self.wanted = false;
        self.looking = true;
        self.last = Some(Instant::now());
        true
    }

    /// The look is done; `watcher` is the one it started.
    pub fn done(&mut self, watcher: Option<Watcher>) {
        self.looking = false;
        if watcher.is_some() {
            self.watcher = watcher;
        }
    }

    /// Whether a look is due (from the app's timer); `again`: the last one asked for another.
    pub fn due(&mut self, again: bool) -> bool {
        self.wanted |= again;
        if let Some(watcher) = &self.watcher {
            self.wanted |= watcher.wait(Duration::ZERO, Duration::ZERO).is_some();
        }
        let watched = self.watcher.as_ref().is_some_and(|w| w.coverage().is_complete());
        let rested = |gap| self.last.is_none_or(|at| at.elapsed() >= gap);
        (self.wanted && rested(LOOK_GAP)) || (!watched && rested(LOOK_EVERY))
    }

    /// Whether the writes that failed (`any`) are tried again now.
    pub fn retry_due(&mut self, any: bool) -> bool {
        if !any {
            self.retry_at = None;
            return false;
        }
        let now = Instant::now();
        match self.retry_at {
            // The first time they are seen: a moment later.
            None => {
                self.retry_at = Some(now + RETRY_AFTER);
                false
            }
            Some(at) if now >= at => {
                self.retry_at = Some(now + RETRY_AFTER);
                true
            }
            Some(_) => false,
        }
    }
}

#[cfg(test)]
#[path = "lookout_test.rs"]
mod lookout_test;
