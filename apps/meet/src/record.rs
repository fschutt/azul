//! Recording a call, on this device, with everybody's word.
//!
//! Nobody is recorded by surprise: who records says so to every participant ([`Word::Started`], also to one who joins later), every window
//! shows it for as long as it lasts, and only a voice whose owner answered yes on their own device goes into the file. No answer is no. A
//! yes can be taken back at any moment. The answer goes to the person who records and to nobody else, and it names the recording it is
//! about ([`Word::Yes`]): a yes to an earlier one says nothing about this one.
//!
//! This file is the state and the messages; `record_tape.rs` mixes and writes, `ui_record.rs` shows.

use std::collections::{BTreeMap, BTreeSet};

/// The first byte of a word from the person who records. The kinds 1 to 12 are other modules' (`audio.rs`).
const KIND_RECORDING: u8 = 13;
/// The first byte of an answer to that person.
const KIND_ANSWER: u8 = 14;

/// What two participants say to each other about a recording, by its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// I record from now on.
    Started(u32),
    /// The recording is over.
    Ended(u32),
    /// My voice may be in it.
    Yes(u32),
    /// My voice may not be in it (any more).
    No(u32),
}

#[must_use]
pub fn encode(word: Word) -> Vec<u8> {
    let (kind, flag, number) = match word {
        Word::Started(n) => (KIND_RECORDING, 1, n),
        Word::Ended(n) => (KIND_RECORDING, 0, n),
        Word::Yes(n) => (KIND_ANSWER, 1, n),
        Word::No(n) => (KIND_ANSWER, 0, n),
    };
    let mut out = vec![kind, flag];
    out.extend_from_slice(&number.to_le_bytes());
    out
}

/// Reads a word; `None` for another kind, a flag that is neither 0 nor 1, or a message of another length.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Word> {
    let [kind, flag, a, b, c, d] = *bytes else { return None };
    let number = u32::from_le_bytes([a, b, c, d]);
    match (kind, flag) {
        (KIND_RECORDING, 1) => Some(Word::Started(number)),
        (KIND_RECORDING, 0) => Some(Word::Ended(number)),
        (KIND_ANSWER, 1) => Some(Word::Yes(number)),
        (KIND_ANSWER, 0) => Some(Word::No(number)),
        _ => None,
    }
}

/// What a participant said to the recording of this device, and when (ms from its start).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub name: String,
    /// Connected now. A voice that is gone is not in the file, whatever it said.
    pub here: bool,
    /// The times at which the voice came in and went out.
    pub spans: Vec<(u64, Option<u64>)>,
    /// They answered at all: a person who did not is still asked.
    pub answered: bool,
}

impl Said {
    #[must_use]
    pub fn is_in(&self) -> bool {
        self.here && self.spans.last().is_some_and(|(_, end)| end.is_none())
    }

    fn come_in(&mut self, at: u64) {
        if !self.is_in() {
            self.spans.push((at, None));
        }
    }

    fn go_out(&mut self, at: u64) {
        if let Some((_, end @ None)) = self.spans.last_mut() {
            *end = Some(at);
        }
    }
}

/// The recording this device makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Own {
    pub number: u32,
    pub started_unix_ms: u64,
    /// By the key the call knows a participant by.
    pub people: BTreeMap<u64, Said>,
}

/// A recording somebody else makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theirs {
    pub number: u32,
    /// What the person here answered; `None`: not yet, which counts as no.
    pub answer: Option<bool>,
}

/// Every recording of a call, this device's and the others'.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recordings {
    own: Option<Own>,
    theirs: BTreeMap<u64, Theirs>,
}

impl Recordings {
    /// This device records from now on; `people` are asked. Nothing while it records already.
    pub fn start(&mut self, number: u32, now_unix_ms: u64, people: impl IntoIterator<Item = (u64, String)>) -> Option<Word> {
        if self.own.is_some() {
            return None;
        }
        let people = people.into_iter().map(|(key, name)| (key, Said { name, here: true, ..Said::default() })).collect();
        self.own = Some(Own { number, started_unix_ms: now_unix_ms, people });
        Some(Word::Started(number))
    }

    /// This device stops: what it recorded, for the file beside the sound, and the word for everybody.
    pub fn stop(&mut self, now_unix_ms: u64) -> Option<(Own, Word)> {
        let mut own = self.own.take()?;
        let at = now_unix_ms.saturating_sub(own.started_unix_ms);
        for said in own.people.values_mut() {
            said.go_out(at);
        }
        let word = Word::Ended(own.number);
        Some((own, word))
    }

    /// A participant is connected (again): what this device tells them. They are asked anew, since a yes of an earlier connection was given
    /// in another window.
    pub fn connected(&mut self, key: u64, name: &str) -> Option<Word> {
        let own = self.own.as_mut()?;
        let said = own.people.entry(key).or_default();
        said.name = name.to_string();
        said.here = true;
        said.answered = false;
        Some(Word::Started(own.number))
    }

    /// A participant is gone: their voice, and their own recording, are over.
    pub fn left(&mut self, key: u64, now_unix_ms: u64) {
        self.theirs.remove(&key);
        if let Some(own) = self.own.as_mut() {
            let at = now_unix_ms.saturating_sub(own.started_unix_ms);
            if let Some(said) = own.people.get_mut(&key) {
                said.go_out(at);
                said.here = false;
                said.answered = false;
            }
        }
    }

    /// A word of participant `key`. True when the window or the file changes by it.
    pub fn heard(&mut self, key: u64, word: Word, now_unix_ms: u64) -> bool {
        match word {
            Word::Started(number) => {
                if self.theirs.get(&key).is_some_and(|t| t.number == number) {
                    return false;
                }
                self.theirs.insert(key, Theirs { number, answer: None });
                true
            }
            Word::Ended(number) => {
                let over = self.theirs.get(&key).is_some_and(|t| t.number == number);
                if over {
                    self.theirs.remove(&key);
                }
                over
            }
            Word::Yes(number) | Word::No(number) => {
                let Some(own) = self.own.as_mut().filter(|own| own.number == number) else { return false };
                let at = now_unix_ms.saturating_sub(own.started_unix_ms);
                let Some(said) = own.people.get_mut(&key).filter(|said| said.here) else { return false };
                let before = (said.is_in(), said.answered);
                said.answered = true;
                if matches!(word, Word::Yes(_)) {
                    said.come_in(at);
                } else {
                    said.go_out(at);
                }
                before != (said.is_in(), true)
            }
        }
    }

    /// The person here answers the recording of `key`, or takes the answer back: the word for that participant alone.
    pub fn answer(&mut self, key: u64, yes: bool) -> Option<Word> {
        let theirs = self.theirs.get_mut(&key)?;
        theirs.answer = Some(yes);
        Some(if yes { Word::Yes(theirs.number) } else { Word::No(theirs.number) })
    }

    #[must_use]
    pub fn own(&self) -> Option<&Own> {
        self.own.as_ref()
    }

    /// Who records, besides this device.
    pub fn theirs(&self) -> impl Iterator<Item = (u64, Theirs)> + '_ {
        self.theirs.iter().map(|(key, theirs)| (*key, *theirs))
    }

    /// The voices that go into this device's file now. Empty while it does not record.
    #[must_use]
    pub fn voices(&self) -> BTreeSet<u64> {
        self.own.iter().flat_map(|own| own.people.iter()).filter(|(_, said)| said.is_in()).map(|(key, _)| *key).collect()
    }

    /// The call is over for this device.
    pub fn forget_theirs(&mut self) {
        self.theirs.clear();
    }
}

#[cfg(test)]
#[path = "record_test.rs"]
mod record_test;
