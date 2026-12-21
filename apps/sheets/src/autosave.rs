//! When the open workbooks are written without being asked: a crash or an empty battery then costs seconds of work and not all of it.
//!
//! What is written is the workbook in the data folder. The file a workbook was opened from (`Sidecar::origin`) is the person's: only Save
//! writes it, so such a workbook keeps its unsaved mark, and "Don't Save" leaves the file as it was.

/// The seconds between two writes.
pub const EVERY: u32 = 10;
/// The seconds the workbook rests before it is written.
pub const REST: u32 = 3;
/// A write takes at most this part of the time: a workbook that takes two seconds to write is written every 40.
const SHARE: u32 = 20;

/// The clock of the writes. It ticks once a second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Autosave {
    /// Seconds since the last write.
    since: u32,
    /// Seconds since the last change.
    quiet: u32,
    /// The number of the newest message that changed a workbook.
    seen: u64,
    /// Seconds since the oldest change that is not written (`None`: everything is).
    waiting: Option<u32>,
    /// How long the last write kept the engine busy, whole seconds.
    busy: u32,
}

impl Autosave {
    /// A second went by; `last_change` is the number of the newest message that changed a workbook. Whether the changes are written now:
    /// when the workbook rests, and at the latest after three times the interval.
    pub fn tick(&mut self, last_change: u64) -> bool {
        self.since = self.since.saturating_add(1);
        self.quiet = self.quiet.saturating_add(1);
        self.waiting = self.waiting.map(|age| age.saturating_add(1));
        if last_change != self.seen {
            self.seen = last_change;
            self.quiet = 0;
            self.waiting = self.waiting.or(Some(0));
        }
        let wait = EVERY.max(self.busy.saturating_mul(SHARE));
        let due = self.waiting.is_some_and(|age| (self.since >= wait && self.quiet >= REST) || age >= wait.saturating_mul(3));
        if due {
            self.since = 0;
            self.waiting = None;
        }
        due
    }

    /// The last write kept the engine busy for `ms` milliseconds.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn took(&mut self, ms: f64) {
        self.busy = (ms / 1000.0).clamp(0.0, 600.0) as u32;
    }
}

#[cfg(test)]
#[path = "autosave_test.rs"]
mod autosave_test;
