//! How long the person has been at something else than the app: another program is in front, or the
//! windows of the app are hidden or minimised.
//!
//! This is no suspension ([`super::suspend`]): the app runs on, and nobody is told. An app that must
//! not stay open behind another one asks for the time (`CallbackInfo::get_away_ms`).
//!
//! What belongs to the app is not something else: its other windows, its popups and menus, a file
//! dialog, and the question the system asks for it (a fingerprint, the password of the computer, the
//! keyring). The last two can be windows of another program; the shell says that one is open.

use std::time::Duration;

use super::suspend::Moment;

/// The longest a question or a dialog keeps an absence from beginning. Nobody sits before one that is open for longer.
pub const MOST_HELD: Duration = Duration::from_secs(120);

/// Which program the person is at, as far as the system says it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InFront {
    /// This one: a window of it is on the screen and in use, or a dialog or a menu of it.
    ThisProgram,
    /// Another one, or this one shows no window.
    AnotherProgram,
    /// The system does not say it: the focus of the app's own windows does.
    #[default]
    NotSaid,
}

/// Whether a dialog that belongs to the app is a window of another program, and open now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ForeignDialog {
    Open,
    #[default]
    None,
}

/// What one window of the app sees when it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    /// The window that looks: a number of its own in the app.
    pub window: u64,
    /// The window has the focus of the keyboard.
    pub has_focus: bool,
    pub in_front: InFront,
    pub dialog: ForeignDialog,
}

/// The absence of the person from one app. One per app: every window of it looks.
#[derive(Debug, Default)]
pub struct AwayWatch {
    /// The window that has the focus.
    focused: Option<u64>,
    in_front: InFront,
    dialog: ForeignDialog,
    /// The questions of the system for this app that nobody answered yet.
    questions: u32,
    /// The person was at the app at least once. A program that starts behind another one is not left.
    was_here: bool,
    /// Since when he is at something else.
    since: Option<Moment>,
    /// Since when he would be, without the question or the dialog that is open.
    held: Option<Moment>,
    /// The length of the last absence, once it is over. None is left when the focus goes the next time.
    last: Duration,
}

impl AwayWatch {
    /// A window looks: on every pass of its events and before its timers run.
    pub fn look(&mut self, look: Look, now: Moment) {
        let had = self.focused;
        if look.has_focus {
            self.focused = Some(look.window);
        } else if had == Some(look.window) {
            self.focused = None;
        }
        self.in_front = look.in_front;
        self.dialog = look.dialog;
        if had.is_some() && self.focused.is_none() && self.since.is_none() {
            // The focus goes: what is measured from here on is a new absence, or none.
            self.last = Duration::ZERO;
        }
        self.settle(now);
    }

    /// The window is gone. It may have had the focus, and then nobody says that it lost it.
    pub fn window_closed(&mut self, window: u64, now: Moment) {
        if self.focused == Some(window) {
            self.focused = None;
            self.settle(now);
        }
    }

    /// The system is about to ask the person something for this app.
    pub fn question_opens(&mut self) {
        self.questions = self.questions.saturating_add(1);
    }

    /// The question was answered or taken back. The focus comes back a moment later: an absence would
    /// be counted from here.
    pub fn question_closes(&mut self, now: Moment) {
        self.questions = self.questions.saturating_sub(1);
        self.settle(now);
    }

    fn is_at_the_app(&self) -> bool {
        match self.in_front {
            InFront::ThisProgram => true,
            InFront::AnotherProgram => false,
            InFront::NotSaid => self.focused.is_some(),
        }
    }

    /// A question or a dialog keeps an absence from beginning, for [`MOST_HELD`]: then it counts from
    /// where it would have begun. It does not end one: who left before it opened is still away.
    fn settle(&mut self, now: Moment) {
        if self.is_at_the_app() {
            self.was_here = true;
            self.held = None;
            if let Some(since) = self.since.take() {
                self.last = since.until(&now);
            }
            return;
        }
        let is_held = self.questions > 0 || self.dialog == ForeignDialog::Open;
        if !self.was_here || self.since.is_some() {
            return;
        }
        let began = if is_held {
            let held = *self.held.get_or_insert(now);
            if held.until(&now) <= MOST_HELD {
                return;
            }
            held
        } else {
            now
        };
        self.held = None;
        self.since = Some(began);
        self.last = Duration::ZERO;
    }

    /// How long the person has been away by now; when he is back, how long he was the last time.
    #[must_use]
    pub fn length(&self, now: Moment) -> Duration {
        self.since.map_or(self.last, |since| since.until(&now))
    }
}

#[cfg(test)]
#[path = "away_test.rs"]
mod away_test;
