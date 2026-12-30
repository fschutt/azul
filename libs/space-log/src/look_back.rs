//! What a device reads that is new in a space, or has lost its note.
//!
//! Such a device has the newest entry and nothing before it. When the storage is set back to a copy after that, its history and that of the
//! storage would have nothing in common. So it reads back to the newest checkpoint once, and notes the entries on the way and those that the
//! checkpoint lists.

use azlin_known::Read;

use crate::body::Kind;
use crate::check::{check_named, Checked};
use crate::guests::GuestPlaces;
use crate::history::History;
use crate::names::EntryRef;
use crate::space::Space;
use crate::walk::{named_by, Facts, Link, Remembered, Step, MOST_OPENED};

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
    next: Option<(EntryRef, Link)>,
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
            next: None,
        };
        look.enter(newest.clone());
        look
    }

    /// What it needs next. Until [`LookBack::give`] is called the answer stays the same.
    pub fn step(&self) -> Step<()> {
        match self.next {
            Some((entry, _)) => Step::Open(entry),
            None => Step::Done(()),
        }
    }

    /// The entry that [`LookBack::step`] asked for, fetched and opened. Without a question before it nothing happens.
    pub fn give(&mut self, opened: Read<&[u8]>) {
        let Some((entry, link)) = self.next.take() else {
            return;
        };
        let Ok(entry) = check_named(opened, &self.space, &entry) else {
            return;
        };
        if link.fits(&Facts::of(entry.body())).is_ok() {
            self.enter(entry);
        }
    }

    /// The note as far as it goes by now.
    #[must_use]
    pub fn remember(&self) -> Remembered {
        let mut note = self.note.clone();
        note.go_on(self.way.iter().rev());
        note
    }

    fn enter(&mut self, entry: Checked) {
        self.next = match entry.body().kind {
            Kind::Checkpoint { .. } => None,
            Kind::Change { .. }
            | Kind::Compaction { .. }
            | Kind::SetBack { .. }
            | Kind::Yes { .. } => {
                // Where two entries can stand side by side nobody sets anything back.
                match named_by(entry.body(), &self.space).as_slice() {
                    [before] if self.way.len() < MOST_OPENED => Some(*before),
                    _ => None,
                }
            }
        };
        self.way.push(entry);
    }
}
