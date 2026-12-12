//! How long a notice stays: the rules of the line a document app says what it just did on (the status bar of a desktop, the thin
//! message bar of a phone). Plain Rust, tested without a window.
//!
//! An app sets its notice where something happened ("Saved", "Imported 3 files") and nothing took it away again: it stood until the
//! next notice replaced it. A [`Watch`] looks at the text from time to time. A text it has just seen starts a clock, a text that has
//! stood for [`show_ms`] is to be cleared, and an empty text starts nothing. [`crate::notice`] (feature `azul`) runs the watch on a timer.

/// The time every notice has before its length counts, ms.
const BASE_MS: u64 = 3_000;

/// The time a longer sentence needs to be read, per character, ms.
const PER_CHAR_MS: u64 = 60;

/// The least time a notice stands, ms.
pub const MIN_SHOW_MS: u64 = 5_000;

/// The most time a notice stands, ms. A longer one is said again in a dialog or a page of its own, not in a bar.
pub const MAX_SHOW_MS: u64 = 15_000;

/// How long `text` stands: three seconds and a little for each character, between [`MIN_SHOW_MS`] and [`MAX_SHOW_MS`].
#[must_use]
pub fn show_ms(text: &str) -> u64 {
    let chars = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
    BASE_MS.saturating_add(chars.saturating_mul(PER_CHAR_MS)).clamp(MIN_SHOW_MS, MAX_SHOW_MS)
}

/// What a look at the notice found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// There is no notice.
    Nothing,
    /// There is a notice and it stands.
    Keep,
    /// The notice has stood long enough: the owner empties it.
    Clear,
}

/// What the watch remembers: the text it saw last and the time it saw it first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watch {
    shown: String,
    since_ms: u64,
}

impl Watch {
    /// Looks at the notice: `text` is what it says now, `now_ms` is the window's clock. A text other than the last starts the clock.
    /// A notice that was cleared is forgotten, so the same words said again stand for the whole time again.
    pub fn look(&mut self, text: &str, now_ms: u64) -> Verdict {
        if text.is_empty() {
            self.shown.clear();
            return Verdict::Nothing;
        }
        if self.shown != text {
            self.shown = text.to_string();
            self.since_ms = now_ms;
            return Verdict::Keep;
        }
        if now_ms.saturating_sub(self.since_ms) >= show_ms(text) {
            self.shown.clear();
            return Verdict::Clear;
        }
        Verdict::Keep
    }
}

#[cfg(test)]
#[path = "notice_rules_test.rs"]
mod notice_rules_test;
