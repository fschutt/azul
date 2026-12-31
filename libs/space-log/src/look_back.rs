//! What a device reads that is new in a space, or has lost its note.
//!
//! Such a device has the newest entry and nothing before it. When the storage is set back to a copy after that, its history and that of the
//! storage would have nothing in common. So it reads back to the newest checkpoint once, and notes the entries on the way and those that the
//! checkpoint lists.

use std::collections::{BTreeMap, BTreeSet};

use azlin_known::Read;

use crate::body::Kind;
use crate::check::Checked;
use crate::guests::GuestPlaces;
use crate::history::History;
use crate::links::{all_aside, named_by, one_more, read_named, Link, OnTheWay};
use crate::names::{EntryRef, LogPoint};
use crate::space::Space;
use crate::walk::{Remembered, Step, MOST_OPENED};

/// The way back from the entry that a device has just taken to the newest checkpoint. It asks for entries as [`crate::Walk`] does.
///
/// It is no check of the storage: an entry that cannot be read, or that is wrong, ends it, and the note is shorter then. So the program can
/// stop at any time, for example when a person waits, and take the note as it is.
pub struct LookBack<'a> {
    space: Space<'a>,
    /// The note about the newest entry, without a history.
    note: Remembered,
    /// Every entry that was read, the newest first.
    way: Vec<Checked>,
    /// Those of them that somebody has set the files back over.
    aside: BTreeSet<LogPoint>,
    /// What is still to be read, and what the later ones say about it. The highest number comes first. It is one entry, or some more where
    /// the files were set back.
    open: BTreeMap<LogPoint, (EntryRef, Vec<Link>)>,
}

impl<'a> LookBack<'a> {
    /// The way back from this entry.
    #[must_use]
    pub fn new(space: Space<'a>, newest: &Checked) -> LookBack<'a> {
        let mut note = newest.remember();
        note.guests = GuestPlaces::default();
        note.history = History::default();
        let mut look = LookBack {
            space,
            note,
            way: Vec::new(),
            aside: BTreeSet::new(),
            open: BTreeMap::new(),
        };
        look.enter(newest.clone(), &[]);
        look
    }

    /// What it needs next. Until [`LookBack::give`] is called the answer stays the same.
    pub fn step(&self) -> Step<()> {
        match self.open.last_key_value() {
            Some((_, (entry, _))) => Step::Open(*entry),
            None => Step::Done(()),
        }
    }

    /// The entry that [`LookBack::step`] asked for, fetched and opened. Without a question before it nothing happens.
    pub fn give(&mut self, opened: Read<&[u8]>) {
        let Some((_, (entry, links))) = self.open.pop_last() else {
            return;
        };
        match read_named(opened, &self.space, &entry, &links) {
            Ok(OnTheWay::Taken(entry)) => self.enter(entry, &links),
            Ok(OnTheWay::LeftOut(_)) => {}
            Err(_) => self.open.clear(),
        }
    }

    /// The note as far as it goes by now.
    #[must_use]
    pub fn remember(&self) -> Remembered {
        let mut note = self.note.clone();
        note.go_on(self.way.iter().rev(), &self.aside, &self.space);
        note
    }

    fn enter(&mut self, entry: Checked, links: &[Link]) {
        let is_the_end = matches!(entry.body().kind, Kind::Checkpoint { .. });
        // Where two entries can stand side by side nobody sets anything back.
        let is_merged = entry.body().before.entries().count() > 1;
        if is_the_end || is_merged || self.way.len() >= MOST_OPENED {
            self.open.clear();
        } else {
            for (earlier, link) in named_by(&entry, &self.space, links) {
                let open = self.open.entry(earlier.point);
                let (earlier, links) = open.or_insert_with(|| (earlier, Vec::new()));
                one_more(earlier, links, link);
            }
        }
        if all_aside(links) {
            self.aside.insert(entry.entry().point);
        }
        self.way.push(entry);
    }
}
