//! Comments: threads on a stretch of text, a cell or an object.
//!
//! They are part of the document (the list `@comments`), so they travel and merge like the rest. A thread
//! names the first and the last character it is about: it moves with them, grows with what is typed
//! between them, and stays where they were when they are deleted.

use crate::{
    edit::{Edit, Refused},
    id::{Id, Person},
    op::{Kind, Owner, Place, Value},
    replica::Replica,
    state::{State, COMMENTS, NOTES},
};

const ON: &str = "on";
const QUOTE: &str = "quote";
const DONE: &str = "done";
const TEXT: &str = "text";
const AT: &str = "time";
/// The most characters of the text it is about a thread remembers.
const QUOTE_MAX: usize = 200;

/// What a thread is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum On {
    /// The elements `from..to` of a text. When the text was deleted, `from == to` is where it was.
    Text { place: Place, from: u64, to: u64 },
    /// An object or a cell.
    Owner(Owner),
    /// It was in something that is gone.
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub id: Id,
    pub on: On,
    /// The text it was about when it was begun.
    pub quote: String,
    pub done: bool,
    /// What was said, the oldest first.
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: Id,
    pub by: Person,
    /// Milliseconds since 1970, by the author's clock.
    pub at: u64,
    pub text: String,
}

fn threads_place() -> Place {
    Place::new(Owner::Root, Kind::List, COMMENTS)
}

fn notes_place(thread: Id) -> Place {
    Place::new(Owner::Item(thread), Kind::List, NOTES)
}

fn items(state: &State, place: &Place) -> Vec<Id> {
    state.segments(place).into_iter().flat_map(|s| (0..s.len).map(move |k| s.item.plus(k))).collect()
}

impl Edit<'_> {
    /// Begins a thread.
    ///
    /// # Errors
    ///
    /// What it is about is not there, or the text is too long.
    pub fn comment(&mut self, on: &On, text: &str) -> Result<Id, Refused> {
        let mut quote = String::new();
        let value = match on {
            On::Text { place, from, to } if from < to => {
                let seq = self.state.places.get(place).ok_or(Refused::NotThere)?;
                let (Some(first), Some(last)) = (seq.id_at(*from), seq.id_at(*to - 1)) else {
                    return Err(Refused::NotThere);
                };
                let mut at = 0;
                for seg in self.state.segments(place) {
                    let (a, b) = (from.saturating_sub(at), to.saturating_sub(at).min(seg.len));
                    if let (true, Some(t)) = (a < b, seg.text) {
                        let part = t.chars().skip(usize::try_from(a).unwrap_or(0)).take(usize::try_from(b - a).unwrap_or(0));
                        quote.extend(part.take(QUOTE_MAX - quote.chars().count().min(QUOTE_MAX)));
                    } else if a < b && !quote.is_empty() {
                        quote.push(' ');
                    }
                    at += seg.len;
                }
                Value::Range(place.clone(), first, last)
            }
            On::Owner(owner) => Value::Owner(*owner),
            _ => return Err(Refused::NotThere),
        };
        let place = threads_place();
        let id = self.items(&place, self.count(&place), 1)?;
        self.set(Owner::Item(id), ON, value)?;
        if !quote.is_empty() {
            self.set(Owner::Item(id), QUOTE, Value::text(&quote))?;
        }
        self.reply(id, text)?;
        Ok(id)
    }

    /// Adds to a thread.
    ///
    /// # Errors
    ///
    /// The thread is gone, or the text is too long.
    pub fn reply(&mut self, thread: Id, text: &str) -> Result<Id, Refused> {
        if !self.state.shows(thread) {
            return Err(Refused::NotThere);
        }
        let place = notes_place(thread);
        let id = self.items(&place, self.count(&place), 1)?;
        let now = i64::try_from(self.now).unwrap_or(i64::MAX);
        self.set(Owner::Item(id), AT, Value::Int(now))?;
        self.set(Owner::Item(id), TEXT, Value::text(text))?;
        Ok(id)
    }

    /// Changes what the person said.
    ///
    /// # Errors
    ///
    /// It is somebody else's, or gone.
    pub fn change_note(&mut self, note: Id, text: &str) -> Result<(), Refused> {
        self.set(Owner::Item(note), TEXT, Value::text(text))
    }

    /// Closes a thread or opens it again.
    ///
    /// # Errors
    ///
    /// The thread is gone.
    pub fn resolve(&mut self, thread: Id, done: bool) -> Result<(), Refused> {
        self.set_light(Owner::Item(thread), DONE, Value::Bool(done))
    }

    /// Deletes a thread. An answer somebody writes at the same time brings it back.
    ///
    /// # Errors
    ///
    /// The thread is gone.
    pub fn delete_thread(&mut self, thread: Id) -> Result<(), Refused> {
        let place = threads_place();
        let index = self.index_of_item(&place, thread).ok_or(Refused::NotThere)?;
        self.delete(&place, index, 1)
    }
}

impl Replica {
    /// The threads of the document in the order they were begun, with where they are now.
    #[must_use]
    pub fn threads(&self) -> Vec<Thread> {
        let state = self.state();
        items(state, &threads_place())
            .into_iter()
            .map(|id| {
                let field = |owner: Id, name: &str| state.field(Owner::Item(owner), name).shown;
                let notes = items(state, &notes_place(id)).into_iter().map(|note| Note {
                    id: note,
                    by: note.actor.person,
                    at: if let Value::Int(at) = field(note, AT) { u64::try_from(at).unwrap_or(0) } else { 0 },
                    text: field(note, TEXT).as_text().unwrap_or_default().to_string(),
                });
                Thread {
                    id,
                    on: place_of(state, &field(id, ON)),
                    quote: field(id, QUOTE).as_text().unwrap_or_default().to_string(),
                    done: field(id, DONE) == Value::Bool(true),
                    notes: notes.collect(),
                }
            })
            .collect()
    }
}

fn place_of(state: &State, on: &Value) -> On {
    let there = |owner: Owner| state.ancestors(owner).into_iter().all(|i| state.shows(i));
    match on {
        Value::Range(place, from, to) if there(place.owner) => {
            let seq = state.places.get(place);
            match (seq.and_then(|s| s.index_of(*from)), seq.and_then(|s| s.index_of(*to))) {
                (Some((from, _)), Some((to, shown))) => {
                    On::Text { place: place.clone(), from, to: (to + u64::from(shown)).max(from) }
                }
                _ => On::Gone,
            }
        }
        Value::Owner(owner) if there(*owner) => On::Owner(*owner),
        _ => On::Gone,
    }
}

#[cfg(test)]
#[path = "comments_test.rs"]
mod comments_test;
