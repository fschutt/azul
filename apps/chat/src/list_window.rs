//! Which rows of the message list are built. A conversation can hold thousands of messages; the window holds some dozens of them,
//! one block of empty room over them and one under them, so the scroll bar is the whole list's and a scroll costs the same however
//! long the list is. Plain Rust, tested without a window.
//!
//! The heights of the rows that are not built are guesses. That is never seen: when rows are put in above, the room over the list
//! shrinks by what the new rows really measure, so what is on the screen stays where it is; when rows are let go above, the room grows
//! by what they took.

/// The rows a list holds when it is opened or jumps somewhere.
pub(crate) const BUILT: usize = 48;
/// The rows put in when the edge comes near.
pub(crate) const STEP: usize = 16;
/// The most rows a list holds: past it the far end is let go.
pub(crate) const MOST: usize = 72;

/// What a scroll asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Want {
    /// The rows from this one on are to be built too.
    Above(usize),
    /// The rows up to (not with) this one are to be built too.
    Below(usize),
}

/// The part of the list that is built.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ListWindow {
    /// The first row that is built, and one past the last.
    pub first: usize,
    pub end: usize,
    /// The room over the first row, px.
    pub top: f32,
    /// The list stands at its end and goes along with what arrives.
    pub follows: bool,
    /// The message of the first row: it keeps its row when older ones arrive.
    anchor: String,
    /// How long the list was.
    len: usize,
}

impl ListWindow {
    /// The end of a list, before its length is known.
    pub(crate) fn at_end() -> ListWindow {
        ListWindow { follows: true, ..ListWindow::default() }
    }

    /// Fits the window to the list as it is now: `id` names a row, `guess` how tall it may be.
    pub(crate) fn fit<'a>(&mut self, len: usize, id: impl Fn(usize) -> &'a str, guess: impl Fn(usize) -> f32) {
        let was_whole = self.end == self.len;
        self.len = len;
        let kept = (self.first < len && !self.anchor.is_empty())
            .then(|| if id(self.first) == self.anchor { Some(self.first) } else { (0..len).rev().find(|i| id(*i) == self.anchor) })
            .flatten();
        match kept {
            Some(first) => {
                if first != self.first {
                    let rows = self.end - self.first;
                    self.first = first;
                    self.end = first + rows;
                    self.top = (0..first).map(&guess).sum();
                }
                self.end = if was_whole { len } else { self.end.min(len) };
                if self.follows && self.end - self.first > MOST {
                    self.show(len - BUILT, len, &guess);
                }
            }
            None => self.show(len.saturating_sub(BUILT), len, &guess),
        }
        self.anchor = if self.first < len { id(self.first).to_string() } else { String::new() };
    }

    fn show(&mut self, first: usize, end: usize, guess: impl Fn(usize) -> f32) {
        self.first = first;
        self.end = end;
        self.top = (0..first).map(guess).sum();
    }

    /// Row `at` is to be seen: the window is built around it (a row that is built already changes nothing).
    pub(crate) fn go_to<'a>(&mut self, at: usize, len: usize, id: impl Fn(usize) -> &'a str, guess: impl Fn(usize) -> f32) {
        self.follows = false;
        if len == 0 || (self.first..self.end).contains(&at) && self.len == len {
            return;
        }
        let first = at.min(len - 1).saturating_sub(BUILT / 2);
        self.len = len;
        self.show(first, (first + BUILT).min(len), guess);
        self.anchor = id(first).to_string();
    }

    /// The first row to build so that the rows reach up to `seen` px, at least from `first` on.
    pub(crate) fn reach_above(&self, first: usize, seen: f32, guess: impl Fn(usize) -> f32) -> usize {
        let (mut at, mut y) = (self.first, self.top);
        while at > 0 && (at > first || y > seen) {
            at -= 1;
            y -= guess(at);
        }
        at
    }

    /// The end of the rows to build so that they reach down to `seen` px, at least up to `end`.
    pub(crate) fn reach_below(&self, end: usize, built: f32, seen: f32, guess: impl Fn(usize) -> f32) -> usize {
        let (mut at, mut y) = (self.end, self.top + built);
        while at < self.len && (at < end || y < seen) {
            y += guess(at);
            at += 1;
        }
        at
    }

    /// The list was thrown far away from the rows that are built (the scroll bar was dragged, the list was flung): the rows around
    /// `offset` are built instead, where the guesses put them. Whether that was so.
    pub(crate) fn catch_up<'a>(&mut self, offset: f32, view: f32, built: f32, id: impl Fn(usize) -> &'a str, guess: impl Fn(usize) -> f32) -> bool {
        // rows that are still near are gone on from (`want`): nothing is thrown away for a screen or two
        let far = view * 2.0;
        let row = if self.first > 0 && offset + view + far < self.top {
            // from the first built row up to the one that stands at the offset
            let (mut at, mut y) = (self.first, self.top);
            while at > 0 && y > offset {
                at -= 1;
                y -= guess(at);
            }
            at
        } else if self.end < self.len && offset > self.top + built + far {
            let (mut at, mut y) = (self.end, self.top + built);
            while at + 1 < self.len && y < offset {
                y += guess(at);
                at += 1;
            }
            at
        } else {
            return false;
        };
        let first = row.saturating_sub(BUILT / 2);
        self.first = first;
        self.end = (first + BUILT).min(self.len);
        self.top = if first == 0 { 0.0 } else { (offset - (first..row).map(guess).sum::<f32>()).max(0.0) };
        self.anchor = id(first).to_string();
        self.follows = false;
        true
    }

    /// What is to be built when the list is scrolled to `offset`: `view` is the height that is seen, `built` the height of the rows
    /// that are built. A screen is kept ready on either side.
    pub(crate) fn want(&self, offset: f32, view: f32, built: f32) -> Option<Want> {
        if self.first > 0 && offset < self.top + view {
            return Some(Want::Above(self.first.saturating_sub(STEP)));
        }
        if self.end < self.len && offset + view > self.top + built - view {
            return Some(Want::Below((self.end + STEP).min(self.len)));
        }
        None
    }

    /// Builds the rows from `first` on: they measure `height`. The rows at the far end are let go when there are too many. How far the
    /// list must be scrolled on so that nothing moves on the screen: 0 but at the very top, where a guess that was wrong comes out.
    pub(crate) fn extend_above<'a>(&mut self, first: usize, height: f32, id: impl Fn(usize) -> &'a str) -> f32 {
        self.first = first;
        self.top -= height;
        self.end = self.end.min(first + MOST);
        self.anchor = id(first).to_string();
        let wrong = if first == 0 || self.top < 0.0 { -self.top } else { 0.0 };
        self.top += wrong;
        wrong
    }

    /// Builds the rows up to `end`. `gone(first)` is what the rows before `first` take on the screen: they are let go when there are
    /// too many.
    pub(crate) fn extend_below<'a>(&mut self, end: usize, id: impl Fn(usize) -> &'a str, gone: impl Fn(usize) -> f32) {
        self.end = end;
        let first = end.saturating_sub(MOST).max(self.first);
        if first > self.first {
            self.top += gone(first);
            self.first = first;
            self.anchor = id(first).to_string();
        }
    }
}

#[cfg(test)]
#[path = "list_window_test.rs"]
mod list_window_test;
