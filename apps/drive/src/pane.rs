//! The pane beside the files while it comes and goes by itself ([`PaneWhen::Auto`]): it comes for one file that can be shown, and goes when
//! nothing, a folder or several items are selected.
//!
//! A pane that comes or goes moves the icons, so it waits. After a click it waits until no second click can follow: a double click hits the item
//! that the first click hit. After a key it waits until the walk through the files rests: a folder between two pictures makes no flicker. While
//! it waits to go, it keeps what it shows. A pane that is there shows the next file at once.
//!
//! These are the rules, without azul types; `ui_preview` runs them.

use crate::model::ViewLayout;

/// How long the arrow keys rest before the pane comes or goes, ms.
pub(crate) const KEYS_MS: u64 = 250;
/// The files keep this much of the window's width beside the pane, px.
const FILES_MIN_WIDTH: f32 = 340.0;
/// A phone's window is at least this high for a sheet, px: one that lies on its side keeps its few rows.
const SHEET_MIN_WINDOW: f32 = 460.0;

/// What selected the item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    Keys,
    /// A click; the pointer stays over the files, or the pane would come under it.
    Click(Under),
}

/// What lies under the pointer once the pane is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Under {
    Files,
    Pane,
}

/// How long the pane waits before it comes or goes, ms. `double_click` is the system's time for the second click.
pub(crate) fn wait_ms(layout: ViewLayout, phone: bool, by: By, double_click: u64) -> u64 {
    match by {
        By::Keys => KEYS_MS,
        By::Click(Under::Files) if !phone && stays_put(layout) => 0,
        By::Click(Under::Files | Under::Pane) => double_click,
    }
}

/// Whether a row stays where it is when the view gets narrower: icons and tiles flow into other rows.
const fn stays_put(layout: ViewLayout) -> bool {
    match layout {
        ViewLayout::Details | ViewLayout::Content => true,
        ViewLayout::ExtraLargeIcons | ViewLayout::LargeIcons | ViewLayout::MediumIcons | ViewLayout::SmallIcons | ViewLayout::List | ViewLayout::Tiles => false,
    }
}

/// Whether a window has room for the pane. A size of 0 is not known yet.
pub(crate) fn has_room(phone: bool, window: (f32, f32), sidebar: f32, pane: f32) -> bool {
    let (width, height) = window;
    if phone {
        height <= 0.0 || height >= SHEET_MIN_WINDOW
    } else {
        width <= 0.0 || width - sidebar - pane >= FILES_MIN_WIDTH
    }
}

/// What a change of the selection does to the pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Step {
    /// It stays as it is, there or away.
    Stays,
    /// It came or went at once.
    Changed,
    /// It comes or goes when the wait is over: [`Pane::waited`] with this number.
    Waits(u64),
}

/// The pane.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pane {
    /// The item it is there for; none while it is away.
    item: Option<String>,
    /// The item it was swiped away for: it does not come back for it by itself.
    put_away: Option<String>,
    /// The height before the swipe that goes on, for the next time the sheet comes.
    height_before: Option<f32>,
    /// What the selection wanted last.
    wanted: Option<String>,
    /// The changes so far: a wait that another change overtook does nothing.
    changes: u64,
}

impl Pane {
    pub(crate) fn is_there(&self) -> bool {
        self.item.is_some()
    }

    /// The item it is there for.
    pub(crate) fn item(&self) -> Option<&str> {
        self.item.as_deref()
    }

    /// Whether the selection wants something else than before.
    pub(crate) fn is_news(&self, wanted: Option<&str>) -> bool {
        self.wanted.as_deref() != wanted
    }

    /// The selection wants the pane for `wanted` (none: for nothing).
    pub(crate) fn wants(&mut self, wanted: Option<&str>, wait: u64) -> Step {
        if !self.is_news(wanted) {
            return Step::Stays;
        }
        self.wanted = wanted.map(str::to_string);
        self.changes += 1;
        let wanted = wanted.filter(|key| self.put_away.as_deref() != Some(*key));
        match (self.item.is_some(), wanted) {
            (false, None) => Step::Stays,
            (true, Some(key)) => {
                self.item = Some(key.to_string());
                Step::Stays
            }
            (true, None) | (false, Some(_)) if wait > 0 => Step::Waits(self.changes),
            (true, None) | (false, Some(_)) => {
                self.set(wanted);
                Step::Changed
            }
        }
    }

    /// The wait `number` is over. Whether the pane came or went.
    pub(crate) fn waited(&mut self, number: u64, wanted: Option<&str>) -> bool {
        if number != self.changes {
            return false;
        }
        let was_there = self.is_there();
        self.set(wanted);
        was_there != self.is_there()
    }

    /// The pane is there for `wanted`, or away, without a wait.
    pub(crate) fn set(&mut self, wanted: Option<&str>) {
        self.item = wanted.map(str::to_string);
        self.wanted.clone_from(&self.item);
    }

    /// The person chose an item: the one that was swiped away comes again.
    pub(crate) fn chosen(&mut self) {
        if self.put_away.take().is_some() {
            self.wanted = None;
        }
    }

    /// The sheet of a phone shows the item at the top edge of the list, while `wanted` is what the selection wants.
    pub(crate) fn moves_to(&mut self, key: &str, wanted: Option<&str>) {
        if self.item.is_some() {
            self.item = Some(key.to_string());
            self.wanted = wanted.map(str::to_string);
        }
    }

    /// Whether it was swiped away and the item is still selected.
    pub(crate) fn is_put_away(&self) -> bool {
        self.put_away.is_some()
    }

    /// Another folder: nothing of the last one is left.
    pub(crate) fn leave(&mut self) {
        self.changes += 1;
        self.item = None;
        self.wanted = None;
        self.put_away = None;
    }

    /// The sheet is dragged; `height` is what it had before.
    pub(crate) fn dragged(&mut self, height: f32) {
        self.height_before.get_or_insert(height);
    }

    /// The drag ended: the height before it.
    pub(crate) fn drag_ended(&mut self) -> Option<f32> {
        self.height_before.take()
    }

    /// The sheet was swiped away.
    pub(crate) fn put_away(&mut self) {
        self.changes += 1;
        self.put_away = self.item.take();
    }
}

#[cfg(test)]
#[path = "pane_test.rs"]
mod pane_test;
