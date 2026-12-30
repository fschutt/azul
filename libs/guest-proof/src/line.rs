//! One thing in the log of another account, as far as entries and rows have shown it.
//!
//! The entries say from which place on something held, and the row says that it still held at the newest one. An
//! entry can be missing, because the server leaves it out or because the answer had no room. So a value holds at
//! a place only when the newest entry that was shown and the row say the same.

use std::collections::BTreeMap;

use azlin_seams::ChainSeq;

/// What a thing was at one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held<'a, T> {
    /// This.
    Was(&'a T),
    /// It was made later.
    NotYet,
    /// Nobody has shown it.
    NotKnown,
}

/// The newest row of a thing.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row<T> {
    says: T,
    /// The place of the signed head that it was shown under.
    head: ChainSeq,
    /// The place of the last change, when the row says one.
    since: Option<ChainSeq>,
}

/// See the module documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line<T> {
    /// The place of the entry that made it, when that was shown.
    made: Option<ChainSeq>,
    entries: BTreeMap<ChainSeq, T>,
    row: Option<Row<T>>,
}

impl<T> Default for Line<T> {
    fn default() -> Line<T> {
        Line {
            made: None,
            entries: BTreeMap::new(),
            row: None,
        }
    }
}

impl<T: PartialEq> Line<T> {
    /// The entry at `place` made it.
    pub(crate) fn made(&mut self, place: ChainSeq, says: T) {
        self.made = Some(place);
        self.changed(place, says);
    }

    /// The entry at `place` changed it to this.
    pub(crate) fn changed(&mut self, place: ChainSeq, says: T) {
        self.entries.insert(place, says);
    }

    /// The entry at `place` ended it. That is known without a row: at this place it was over, and before it the
    /// entries say how it was.
    pub(crate) fn ended(&mut self, place: ChainSeq, says: T)
    where
        T: Clone,
    {
        self.changed(place, says.clone());
        self.row(place, says, Some(place));
    }

    /// The row under the head at `head` says this, and that it was changed last at `since`.
    pub(crate) fn row(&mut self, head: ChainSeq, says: T, since: Option<ChainSeq>) {
        let is_newer = self.row.as_ref().is_none_or(|row| row.head <= head);
        if is_newer {
            self.row = Some(Row { says, head, since });
        }
    }

    /// What the newest entry says, whatever the row says.
    pub(crate) fn newest(&self) -> Option<&T> {
        self.entries.last_key_value().map(|(_, says)| says)
    }

    /// What the newest entry before `place` says, whatever the row says.
    pub(crate) fn before(&self, place: ChainSeq) -> Option<&T> {
        self.entries
            .range(..place)
            .next_back()
            .map(|(_, says)| says)
    }

    fn by_the_entries(&self, place: ChainSeq) -> Held<'_, T> {
        match self.entries.range(..=place).next_back() {
            Some((_, says)) => Held::Was(says),
            None if self.made.is_some() => Held::NotYet,
            None => Held::NotKnown,
        }
    }

    /// What it was after the entry at `place`.
    ///
    /// `until` is a place from which on it does not matter any more, although no entry about it says so. Example:
    /// Anna was in a group until she was taken out of the account. Her row in the group is gone, and no entry
    /// has taken her out of the group.
    pub(crate) fn at(&self, place: ChainSeq, until: Option<ChainSeq>) -> Held<'_, T> {
        if until.is_some_and(|until| place < until) {
            return self.by_the_entries(place);
        }
        let Some(row) = &self.row else {
            return Held::NotKnown;
        };
        if place > row.head {
            return Held::NotKnown;
        }
        if place == row.head || row.since.is_some_and(|since| place >= since) {
            return Held::Was(&row.says);
        }
        match self.entries.last_key_value() {
            Some((_, says)) if *says == row.says => self.by_the_entries(place),
            // The entry that made it what the row says is missing. Up to the newest one that was shown the
            // entries still say what held.
            Some((newest, _)) if place <= *newest => self.by_the_entries(place),
            Some(_) | None => Held::NotKnown,
        }
    }
}

#[cfg(test)]
#[path = "line_test.rs"]
mod line_test;
