//! The messages of this device that the log does not have yet.
//!
//! A message that a person writes is not lost while the network is away, when the program ends, or when the storage was set back to an old copy. It
//! waits here until this device reads it in the log itself: that a server has said "it is there" is not enough.
//!
//! Example: Anna writes "I come at eight" in the train. The laptop sends it, and the answer does not come. It sends the same bytes again an hour later.
//! The storage has them already and says so, the laptop reads its message in the log, and only now it is taken out here. When the space got a new key in
//! that hour, the message is sealed again. It keeps its [`MessageId`], so nobody sees it twice.

use azlin_sync_node::SignedRecord;

use super::{
    lines::{By, Line, Row, Says},
    text::MessageId,
};

/// A message of this device that is not in the log yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub id: MessageId,
    /// When it was written, in seconds since 1970.
    pub at: u64,
    pub text: String,
    pub state: OwnState,
}

/// How far a message has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnState {
    /// It is sent with the next look.
    Waits,
    /// It was sent, and this device has not read it in the log yet.
    Sent,
    /// It is not sent any more, because its author may not write here now. The text stays until the person has seen it ("not sent, you left").
    NotSent,
}

/// A message in the queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) id: MessageId,
    pub(crate) at: u64,
    pub(crate) text: String,
    pub(crate) step: Step,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Waits,
    /// These bytes may be in the storage. They are sent again as they are, because the storage takes the same bytes only once.
    Sent(Box<SignedRecord>),
    NotSent,
}

/// What became of an attempt to take a message back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakenBack {
    /// It is not sent. This is its text.
    Text(String),
    /// It was sent before, so the others may read it already.
    MayBeThere,
    /// There is no such message here. It is in the log, or it was taken back before.
    NotHere,
}

impl Entry {
    pub(crate) fn shown(&self) -> Own {
        let state = match self.step {
            Step::Waits => OwnState::Waits,
            Step::Sent(_) => OwnState::Sent,
            Step::NotSent => OwnState::NotSent,
        };
        Own { id: self.id, at: self.at, text: self.text.clone(), state }
    }
}

/// The messages in the order in which they were written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Queue {
    entries: Vec<Entry>,
}

impl Queue {
    pub(crate) const fn of(entries: Vec<Entry>) -> Queue {
        Queue { entries }
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub(crate) fn shown(&self) -> Vec<Own> {
        self.entries.iter().map(Entry::shown).collect()
    }

    /// Puts messages in front that were in the log once: they are older than what waits. One that is here already stays as it is.
    pub(crate) fn put_before(&mut self, older: Vec<(MessageId, u64, String)>) {
        let mut entries = Queue::default();
        older.into_iter().for_each(|(id, at, text)| entries.push(id, at, text));
        entries.entries.retain(|entry| self.entries.iter().all(|here| here.id != entry.id));
        entries.entries.append(&mut self.entries);
        *self = entries;
    }

    /// Puts a message at the end. One that is here already stays as it is.
    pub(crate) fn push(&mut self, id: MessageId, at: u64, text: String) {
        if self.entries.iter().all(|entry| entry.id != id) {
            self.entries.push(Entry { id, at, text, step: Step::Waits });
        }
    }

    pub(crate) fn step(&mut self, id: MessageId, step: Step) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.step = step;
        }
    }

    pub(crate) fn take_back(&mut self, id: MessageId) -> TakenBack {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return TakenBack::NotHere;
        };
        match self.entries.get(index).map(|entry| &entry.step) {
            Some(Step::Sent(_)) => TakenBack::MayBeThere,
            Some(Step::Waits | Step::NotSent) => TakenBack::Text(self.entries.remove(index).text),
            None => TakenBack::NotHere,
        }
    }

    /// Compares the queue with the log that was read to its end. A message that is there and counts goes out of the queue. One that is there and counts for
    /// nobody stays here with its text.
    pub(crate) fn settle(&mut self, own: &By, lines: &[Line], rows: &[Row]) -> Changed {
        let before = self.entries.len();
        let mut changed = Changed::No;
        self.entries.retain(|entry| {
            let is_this = |line: &Line| match line.says {
                Says::Text { id, .. } => id == entry.id && line.by == *own,
                Says::Twice { .. }
                | Says::TooLate
                | Says::TidyUp
                | Says::KeyIsMissing { .. }
                | Says::CannotBeRead(_)
                | Says::DoesNotCount(_)
                | Says::NotYet(_) => false,
            };
            !lines.iter().any(is_this)
        });
        if self.entries.len() != before {
            changed = Changed::Yes;
        }
        for entry in &mut self.entries {
            let Step::Sent(record) = &entry.step else {
                continue;
            };
            let there = rows.iter().zip(lines).find(|(row, _)| row.record.text_bytes() == record.text_bytes());
            match there.map(|(_, line)| &line.says) {
                Some(Says::DoesNotCount(_) | Says::CannotBeRead(_)) => {
                    entry.step = Step::NotSent;
                    changed = Changed::Yes;
                }
                Some(Says::Text { .. } | Says::Twice { .. } | Says::TooLate | Says::TidyUp | Says::KeyIsMissing { .. } | Says::NotYet(_)) | None => {}
            }
        }
        changed
    }

    /// The messages that go out now: those that wait, and those that were sent and are not in the log. The log was read to its end before.
    pub(crate) fn to_send(&self, rows: &[Row]) -> Vec<Entry> {
        let is_there = |record: &SignedRecord| rows.iter().any(|row| row.record.text_bytes() == record.text_bytes());
        let goes = |entry: &&Entry| match &entry.step {
            Step::Waits => true,
            Step::Sent(record) => !is_there(record),
            Step::NotSent => false,
        };
        self.entries.iter().filter(goes).cloned().collect()
    }
}

/// Whether the queue is another one now, so that it has to be written to the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Changed {
    Yes,
    No,
}
