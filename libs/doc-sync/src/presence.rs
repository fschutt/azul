//! Who is in the document and where: cursors and selections. Sent to the peers only, never stored; a
//! message that is lost is made good by the next one.

use std::collections::BTreeMap;

use crate::{
    id::{Actor, Id, Person},
    op::{get_owner, get_place, put_owner, put_place, Change, Owner, Place, LINE_MAX},
    replica::Replica,
    state::State,
    wire::{Bad, Reader, Writer},
};

/// Somebody who was not heard for so long is gone, in milliseconds.
pub const GONE_AFTER: u64 = 15_000;
/// The most people that are kept.
const PEOPLE_MAX: usize = 256;

/// Where somebody is, by ids, so that it is right on every copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Spot {
    #[default]
    Nowhere,
    /// Behind this element of a text (`None`: at its start), and where the selection began.
    Text { place: Place, caret: Option<Id>, anchor: Option<Id> },
    /// On an object or a cell.
    Owner(Owner),
}

/// Where somebody is, for the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cursor {
    Nowhere,
    Text { place: Place, caret: u64, anchor: u64 },
    Owner(Owner),
}

/// What the peers of a document send each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Steps that are not in the log yet.
    Change(Change),
    /// `count` goes up with every message of the session; `next` is the id of the next step it makes, so
    /// that the others see whether they miss some.
    Here { actor: Actor, count: u64, next: u64, spot: Spot },
    /// Asks the session `actor` for its steps from `from` on.
    Ask { actor: Actor, from: u64 },
}

impl Message {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Message::Change(change) => {
                w.num(1);
                w.raw(&change.encode());
            }
            Message::Here { actor, count, next, spot } => {
                w.num(2);
                w.id(Id { actor: *actor, n: *next });
                w.num(*count);
                match spot {
                    Spot::Nowhere => w.num(0),
                    Spot::Text { place, caret, anchor } => {
                        w.num(1);
                        put_place(&mut w, place);
                        for id in [caret, anchor] {
                            w.num(u64::from(id.is_some()));
                            if let Some(id) = id {
                                w.id(*id);
                            }
                        }
                    }
                    Spot::Owner(owner) => {
                        w.num(2);
                        put_owner(&mut w, owner);
                    }
                }
            }
            Message::Ask { actor, from } => {
                w.num(3);
                w.id(Id { actor: *actor, n: *from });
            }
        }
        w.done()
    }

    /// # Errors
    ///
    /// The bytes are no message of this version.
    pub fn decode(bytes: &[u8]) -> Result<Message, Bad> {
        if bytes.len() > LINE_MAX + 16 {
            return Err(Bad::Length);
        }
        let mut r = Reader::new(bytes);
        let message = match r.num()? {
            1 => return Ok(Message::Change(Change::decode(r.raw(r.left())?)?)),
            2 => {
                let id = r.id()?;
                let count = r.small()?;
                let maybe = |r: &mut Reader<'_>| match r.num()? {
                    0 => Ok(None),
                    1 => Ok(Some(r.id()?)),
                    _ => Err(Bad::Form),
                };
                let spot = match r.num()? {
                    0 => Spot::Nowhere,
                    1 => Spot::Text { place: get_place(&mut r)?, caret: maybe(&mut r)?, anchor: maybe(&mut r)? },
                    2 => Spot::Owner(get_owner(&mut r)?),
                    _ => return Err(Bad::Form),
                };
                Message::Here { actor: id.actor, count, next: id.n, spot }
            }
            3 => {
                let id = r.id()?;
                Message::Ask { actor: id.actor, from: id.n }
            }
            other => return Err(Bad::Unknown(other)),
        };
        r.end()?;
        Ok(message)
    }
}

/// Who is here.
#[derive(Clone, Debug, Default)]
pub struct Roster {
    people: BTreeMap<Actor, (u64, u64, Spot)>,
}

impl Roster {
    /// Takes what somebody said; an older message than the last one is left out.
    pub fn heard(&mut self, actor: Actor, count: u64, spot: Spot, now: u64) {
        let known = self.people.get(&actor);
        if known.is_some_and(|k| k.0 >= count) || (known.is_none() && self.people.len() >= PEOPLE_MAX) {
            return;
        }
        self.people.insert(actor, (count, now, spot));
    }

    pub(crate) fn forget(&mut self, person: Person) {
        self.people.retain(|actor, _| actor.person != person);
    }

    /// Lets those go who were not heard. Returns whether somebody went.
    pub fn tidy(&mut self, now: u64) -> bool {
        let before = self.people.len();
        self.people.retain(|_, (_, at, _)| now.saturating_sub(*at) < GONE_AFTER);
        self.people.len() != before
    }

    /// Everybody and where they are. Somebody whose place did not arrive yet is nowhere.
    #[must_use]
    pub fn cursors(&self, replica: &Replica) -> Vec<(Actor, Cursor)> {
        self.people.iter().map(|(actor, (_, _, spot))| (*actor, cursor(replica.state(), spot))).collect()
    }
}

fn cursor(state: &State, spot: &Spot) -> Cursor {
    let there = |owner: Owner| state.ancestors(owner).into_iter().all(|i| state.shows(i));
    match spot {
        Spot::Text { place, caret, anchor } if there(place.owner) => {
            let seq = state.places.get(place);
            let index = |id: &Option<Id>| match id {
                None => Some(0),
                Some(id) => seq?.index_of(*id).map(|(at, shown)| at + u64::from(shown)),
            };
            match (index(caret), index(anchor)) {
                (Some(caret), Some(anchor)) => Cursor::Text { place: place.clone(), caret, anchor },
                _ => Cursor::Nowhere,
            }
        }
        Spot::Owner(owner) if there(*owner) => Cursor::Owner(*owner),
        _ => Cursor::Nowhere,
    }
}

impl Replica {
    /// The place between the elements `caret - 1` and `caret` of a text, to send to the others.
    #[must_use]
    pub fn spot(&self, place: &Place, caret: u64, anchor: u64) -> Spot {
        let seq = self.state().places.get(place);
        let id = |index: u64| index.checked_sub(1).and_then(|i| seq?.id_at(i));
        Spot::Text { place: place.clone(), caret: id(caret), anchor: id(anchor) }
    }

    /// Where a spot is now, the person's own one too: it stays at its character whatever others change.
    #[must_use]
    pub fn find(&self, spot: &Spot) -> Cursor {
        cursor(self.state(), spot)
    }
}

#[cfg(test)]
#[path = "presence_test.rs"]
mod presence_test;
