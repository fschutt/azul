//! How long the editor takes for what the user waits for: the start, the first look of a folder, a file read, a
//! search, a key typed. Plain Rust; the window prints the lines on stdout (`AZCODE_TIMING <what> <ms> ...`) for
//! the audit, and says nothing in the window. Every table is capped: it counts, it never grows.

use std::time::Instant;

/// The most reads timed at once (a read that is never answered is let go when this is passed).
pub const MAX_READS: usize = 16;
/// A line is said for every this many edits.
pub const EDIT_EVERY: u64 = 50;
/// An edit that takes this long (microseconds: a frame at 60 Hz) is said at once, with the file's lines.
pub const SLOW_EDIT_US: u64 = 16_000;

/// Count, sum and maximum of some microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stat {
    pub count: u64,
    pub total_us: u64,
    pub max_us: u64,
}

impl Stat {
    /// One more measurement.
    pub fn add(&mut self, us: u64) {
        self.count = self.count.saturating_add(1);
        self.total_us = self.total_us.saturating_add(us);
        self.max_us = self.max_us.max(us);
    }

    /// The mean, `0` before the first.
    #[must_use]
    pub fn avg_us(&self) -> u64 {
        self.total_us.checked_div(self.count).unwrap_or(0)
    }
}

/// The milliseconds since `since`, with a decimal.
#[must_use]
pub fn millis(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// What the app has timed so far.
#[derive(Debug)]
pub struct Timing {
    /// When the state was made: the start's clock.
    pub clock: Instant,
    /// The folder's open began.
    opened: Option<Instant>,
    /// The files asked for (their keys) and when.
    reads: Vec<(String, Instant)>,
    /// The search began.
    searching: Option<Instant>,
    /// `git status` was asked for.
    git_asked: Option<Instant>,
    /// The keys typed.
    pub edits: Stat,
    /// The first layout was said.
    laid_out: bool,
}

impl Default for Timing {
    fn default() -> Self {
        Timing::new()
    }
}

impl Timing {
    /// A clock that starts now.
    #[must_use]
    pub fn new() -> Timing {
        Timing { clock: Instant::now(), opened: None, reads: Vec::new(), searching: None, git_asked: None, edits: Stat::default(), laid_out: false }
    }

    /// The line for `what` with the milliseconds since the start.
    #[must_use]
    pub fn since_start(&self, what: &str) -> String {
        format!("AZCODE_TIMING {what} {:.1}", millis(self.clock))
    }

    /// The first layout of the window: its line, once.
    pub fn first_layout(&mut self) -> Option<String> {
        if self.laid_out {
            return None;
        }
        self.laid_out = true;
        Some(self.since_start("first_layout"))
    }

    /// A folder is being opened.
    pub fn begin_open(&mut self) {
        self.opened = Some(Instant::now());
    }

    /// The folder's first listing came: its line (`entries` in it), once per open.
    pub fn listed(&mut self, entries: usize) -> Option<String> {
        let began = self.opened.take()?;
        Some(format!("AZCODE_TIMING listed {:.1} entries={entries}", millis(began)))
    }

    /// A file is asked for.
    pub fn begin_read(&mut self, key: &str) {
        if self.reads.len() >= MAX_READS {
            self.reads.remove(0);
        }
        self.reads.retain(|(k, _)| k != key);
        self.reads.push((key.to_string(), Instant::now()));
    }

    /// The file `key` came (`bytes` of it): its line.
    pub fn read(&mut self, key: &str, bytes: usize) -> Option<String> {
        let at = self.reads.iter().position(|(k, _)| k == key)?;
        let (_, began) = self.reads.remove(at);
        Some(format!("AZCODE_TIMING read {:.1} key={key} bytes={bytes}", millis(began)))
    }

    /// A search over the folder began.
    pub fn begin_search(&mut self) {
        self.searching = Some(Instant::now());
    }

    /// The search ended: its line.
    pub fn searched(&mut self, hits: usize, files: usize, searched: usize) -> Option<String> {
        let began = self.searching.take()?;
        Some(format!("AZCODE_TIMING search {:.1} hits={hits} files={files} searched={searched}", millis(began)))
    }

    /// `git status` is asked for.
    pub fn begin_git(&mut self) {
        self.git_asked = Some(Instant::now());
    }

    /// The answer of `git status` came: its line.
    pub fn git(&mut self) -> Option<String> {
        let began = self.git_asked.take()?;
        Some(format!("AZCODE_TIMING git {:.1}", millis(began)))
    }

    /// A key's edit took `us` microseconds in a file of `lines` lines: a line for every [`EDIT_EVERY`] of them, and at
    /// once for one that took [`SLOW_EDIT_US`] or more.
    pub fn edit(&mut self, us: u64, lines: u32) -> Option<String> {
        self.edits.add(us);
        if us >= SLOW_EDIT_US {
            return Some(format!("AZCODE_TIMING slow_edit us={us} lines={lines}"));
        }
        self.edits.count.is_multiple_of(EDIT_EVERY).then(|| {
            format!("AZCODE_TIMING edit count={} avg_us={} max_us={}", self.edits.count, self.edits.avg_us(), self.edits.max_us)
        })
    }
}

#[cfg(test)]
#[path = "timing_test.rs"]
mod tests;
