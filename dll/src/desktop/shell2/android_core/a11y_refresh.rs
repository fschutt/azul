//! Debounces accessibility snapshot rebuilds after repaint-only frames (e.g., scrolling) that
//! move on-screen node bounds without running layout.
//!
//! Avoids walking the accessibility tree at 60 Hz during active flings by rebuilding once
//! repaints go quiet for [`QUIET_MS`] or at least every [`MAX_STALE_MS`] during continuous scrolls.
//! Callers pass monotonic millisecond timestamps directly.

/// How long the repaints must have stopped before the snapshot is rebuilt.
pub const QUIET_MS: u64 = 120;

/// The longest the published snapshot stays behind a scroll that goes on.
pub const MAX_STALE_MS: u64 = 500;

/// What the published snapshot has not seen: the repaints since the last time it was built.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScrollRefresh {
    /// When the first repaint the snapshot has not seen happened, `None` when it has seen them all.
    stale_since: Option<u64>,
    /// When the last repaint happened.
    last_repaint: u64,
}

impl ScrollRefresh {
    /// A snapshot that has seen everything.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            stale_since: None,
            last_repaint: 0,
        }
    }

    /// A frame was repainted from the existing layout (a scroll offset, an animation, a hover style): the bounds the
    /// snapshot carries may be out of date.
    pub fn note_repaint(&mut self, now_ms: u64) {
        if self.stale_since.is_none() {
            self.stale_since = Some(now_ms);
        }
        self.last_repaint = now_ms;
    }

    /// A snapshot was published (by a layout regeneration or by the rebuild this asked for): what came before it is seen.
    pub fn note_rebuilt(&mut self) {
        self.stale_since = None;
    }

    /// Whether the snapshot should be rebuilt now: something is unseen and the repaints have been quiet for
    /// [`QUIET_MS`] or the snapshot has been behind for [`MAX_STALE_MS`].
    #[must_use]
    pub fn is_due(&self, now_ms: u64) -> bool {
        let Some(since) = self.stale_since else {
            return false;
        };
        let quiet = now_ms >= self.last_repaint && now_ms - self.last_repaint >= QUIET_MS;
        let behind = now_ms.saturating_sub(since) >= MAX_STALE_MS;
        quiet || behind
    }
}

#[cfg(test)]
#[path = "a11y_refresh_test.rs"]
mod tests;
