//! Recording a call, on this device, with everybody's word.
//!
//! Nobody is recorded by surprise: who records says so to every participant ([`Word::Started`], also to one who joins later), every window
//! shows it for as long as it lasts, and only a voice whose owner answered yes on their own device goes into the file. No answer is no. A
//! yes can be taken back at any moment. The answer goes to the person who records and to nobody else, and it names the recording it is
//! about ([`Word::Yes`]): a yes to an earlier one says nothing about this one. Who records says back whether the voice is in it
//! ([`Word::In`], [`Word::Out`]); until then the window does not claim that a voice is out ([`Theirs::is_leaving`]). What was said until then
//! stays in the file, and the window says that too. A window that shows the mark says so by itself ([`Word::Seen`]): who records is told
//! which ones did not.
//!
//! This file is the state and the messages; `record_tape.rs` mixes and writes, `ui_record.rs` shows.

use std::collections::{BTreeMap, BTreeSet};

use crate::record_tape::LeftOut;

/// The first byte of a word from the person who records. The kinds 1 to 14 are other modules' (`audio.rs`, azlin-room-core's `delivery.rs` and
/// `duty.rs`).
const KIND_RECORDING: u8 = 15;
/// The first byte of an answer to that person.
const KIND_ANSWER: u8 = 16;

/// How long after a yes the voice comes in, ms: what the network and the jitter buffer still had when the yes came was said before it.
pub const AFTER_A_YES_MS: u64 = 1_000;
/// How long a window has to say that it shows the mark, ms.
const SEEN_WITHIN_MS: u64 = 3_000;
/// How often one voice comes in at most, so that nobody fills the memory with yes and no.
const MOST_SPANS: usize = 500;

/// Whether something of a voice that is out stays in the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stays {
    /// The voice was never in it.
    #[default]
    Nothing,
    /// What was said before stays in it.
    WhatWasSaid,
}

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
    /// My window shows that it runs: said by the program, not by the person.
    Seen(u32),
    /// The person who records: your voice is in it.
    In(u32),
    /// The person who records: your voice is not in it (any more), and whether something of it stays.
    Out(u32, Stays),
}

#[must_use]
pub fn encode(word: Word) -> Vec<u8> {
    let (kind, flag, number) = match word {
        Word::Started(n) => (KIND_RECORDING, 1, n),
        Word::Ended(n) => (KIND_RECORDING, 0, n),
        Word::In(n) => (KIND_RECORDING, 2, n),
        Word::Out(n, Stays::Nothing) => (KIND_RECORDING, 3, n),
        Word::Out(n, Stays::WhatWasSaid) => (KIND_RECORDING, 4, n),
        Word::Yes(n) => (KIND_ANSWER, 1, n),
        Word::No(n) => (KIND_ANSWER, 0, n),
        Word::Seen(n) => (KIND_ANSWER, 2, n),
    };
    let mut out = vec![kind, flag];
    out.extend_from_slice(&number.to_le_bytes());
    out
}

/// Reads a word; `None` for another kind, a flag of none, or a message of another length.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Word> {
    let [kind, flag, a, b, c, d] = *bytes else { return None };
    let number = u32::from_le_bytes([a, b, c, d]);
    match (kind, flag) {
        (KIND_RECORDING, 1) => Some(Word::Started(number)),
        (KIND_RECORDING, 0) => Some(Word::Ended(number)),
        (KIND_RECORDING, 2) => Some(Word::In(number)),
        (KIND_RECORDING, 3) => Some(Word::Out(number, Stays::Nothing)),
        (KIND_RECORDING, 4) => Some(Word::Out(number, Stays::WhatWasSaid)),
        (KIND_ANSWER, 1) => Some(Word::Yes(number)),
        (KIND_ANSWER, 0) => Some(Word::No(number)),
        (KIND_ANSWER, 2) => Some(Word::Seen(number)),
        _ => None,
    }
}

/// What a participant said to the recording of this device, and when (ms of its sound).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub name: String,
    /// Connected now. A voice that is gone is not in the file, whatever it said.
    pub here: bool,
    /// The times at which the voice came in and went out.
    pub spans: Vec<(u64, Option<u64>)>,
    /// They answered at all: a person who did not is still asked.
    pub answered: bool,
    /// Their window shows that the recording runs.
    pub seen: bool,
    /// When they were told of it (ms of the sound).
    pub told_at: u64,
}

impl Said {
    #[must_use]
    pub fn is_in(&self) -> bool {
        self.here && self.spans.last().is_some_and(|(_, end)| end.is_none())
    }

    fn come_in(&mut self, at: u64) {
        if !self.is_in() && self.spans.len() < MOST_SPANS {
            self.spans.push((at, None));
        }
    }

    fn go_out(&mut self, at: u64) {
        match self.spans.last_mut() {
            // taken back before the voice came in
            Some((from, None)) if at <= *from => {
                self.spans.pop();
            }
            Some((_, end @ None)) => *end = Some(at),
            _ => {}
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

/// What the person here said to somebody else's recording.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Answer {
    /// Nothing, which counts as no.
    #[default]
    NotYet,
    Yes,
    No,
}

/// A recording somebody else makes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Theirs {
    pub number: u32,
    pub answer: Answer,
    /// A yes went out, and the person who records has not said since that the voice is out.
    maybe_in: bool,
    /// What stays in the file when the voice is out: as the person who records said it last, and everything since the voice came in.
    stays: Stays,
    /// Its place in the order in which the recordings were heard of.
    pub turn: u64,
}

impl Theirs {
    /// The person took their yes back, and who records has not said yet that it counts.
    #[must_use]
    pub fn is_leaving(&self) -> bool {
        self.maybe_in && self.answer == Answer::No
    }

    /// The voice is out of it now, and what was said before is in it.
    #[must_use]
    pub const fn keeps_some(&self) -> bool {
        matches!(self.stays, Stays::WhatWasSaid) && !self.maybe_in
    }
}

/// Every recording of a call, this device's and the others'.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recordings {
    own: Option<Own>,
    theirs: BTreeMap<u64, Theirs>,
    /// How many recordings of others were heard of.
    heard_of: u64,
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

    /// This device stops at `at` (ms of its sound): what it recorded, for the file beside the sound, and the word for everybody.
    pub fn stop(&mut self, at: u64) -> Option<(Own, Word)> {
        let mut own = self.own.take()?;
        for said in own.people.values_mut() {
            said.go_out(at);
        }
        let word = Word::Ended(own.number);
        Some((own, word))
    }

    /// A participant is connected (again), at `at` (ms of the sound): what this device tells them. They are asked anew, since a yes of an
    /// earlier connection was given in another window, and that connection may not have ended yet.
    pub fn connected(&mut self, key: u64, name: &str, at: u64) -> Option<Word> {
        let own = self.own.as_mut()?;
        let said = own.people.entry(key).or_default();
        said.go_out(at);
        said.name = name.to_string();
        said.here = true;
        said.answered = false;
        said.seen = false;
        said.told_at = at;
        Some(Word::Started(own.number))
    }

    /// A participant is gone: their voice, and their own recording, are over.
    pub fn left(&mut self, key: u64, at: u64) {
        self.theirs.remove(&key);
        if let Some(own) = self.own.as_mut() {
            if let Some(said) = own.people.get_mut(&key) {
                said.go_out(at);
                said.here = false;
                said.answered = false;
            }
        }
    }

    /// A word of participant `key`, at `at` (ms of this device's own recording). True when the window or the file changes by it.
    pub fn heard(&mut self, key: u64, word: Word, at: u64) -> bool {
        match word {
            Word::Started(number) => {
                // (said again with an answer here: they lost this side for a moment, and ask anew)
                let before = self.theirs.get(&key).copied().filter(|t| t.number == number);
                if before.is_none() {
                    self.heard_of += 1;
                }
                let (turn, stays) = before.map_or((self.heard_of, Stays::Nothing), |t| (t.turn, t.stays));
                let asked = Theirs { number, stays, turn, ..Theirs::default() };
                self.theirs.insert(key, asked);
                before != Some(asked)
            }
            Word::In(number) => self.said_of_this_voice(key, number, true, Stays::WhatWasSaid),
            // (an In can answer the yes before the no that is still on its way: only Out ends it)
            Word::Out(number, stays) => self.said_of_this_voice(key, number, false, stays),
            // (whatever number it has: one person records one thing, and the beginning of this one may have been lost)
            Word::Ended(_) => self.theirs.remove(&key).is_some(),
            Word::Seen(number) => {
                let Some(own) = self.own.as_mut().filter(|own| own.number == number) else { return false };
                own.people.get_mut(&key).is_some_and(|said| !std::mem::replace(&mut said.seen, true))
            }
            Word::Yes(number) | Word::No(number) => {
                let Some(own) = self.own.as_mut().filter(|own| own.number == number) else { return false };
                let Some(said) = own.people.get_mut(&key).filter(|said| said.here) else { return false };
                let before = (said.is_in(), said.answered);
                said.answered = true;
                said.seen = true;
                if matches!(word, Word::Yes(_)) {
                    said.come_in(at + AFTER_A_YES_MS);
                } else {
                    said.go_out(at);
                }
                before != (said.is_in(), true)
            }
        }
    }

    /// The person who records with `number` said whether the voice of the person here is in it. True when the window changes by it.
    fn said_of_this_voice(&mut self, key: u64, number: u32, maybe_in: bool, stays: Stays) -> bool {
        let Some(theirs) = self.theirs.get_mut(&key).filter(|t| t.number == number) else { return false };
        let before = *theirs;
        *theirs = Theirs { maybe_in, stays, ..before };
        before != *theirs
    }

    /// The person here answers the recording of `key`, or takes the answer back: the word for that participant alone.
    pub fn answer(&mut self, key: u64, answer: Answer) -> Option<Word> {
        let theirs = self.theirs.get_mut(&key)?;
        theirs.answer = answer;
        match answer {
            Answer::Yes => {
                theirs.maybe_in = true;
                Some(Word::Yes(theirs.number))
            }
            Answer::No | Answer::NotYet => Some(Word::No(theirs.number)),
        }
    }

    /// What this device says back to an answer of `key`: whether their voice is in its recording.
    #[must_use]
    pub fn reply(&self, key: u64) -> Option<Word> {
        let own = self.own.as_ref()?;
        Some(match own.people.get(&key) {
            Some(said) if said.is_in() => Word::In(own.number),
            Some(said) if !said.spans.is_empty() => Word::Out(own.number, Stays::WhatWasSaid),
            Some(_) | None => Word::Out(own.number, Stays::Nothing),
        })
    }

    #[must_use]
    pub fn own(&self) -> Option<&Own> {
        self.own.as_ref()
    }

    /// The people here whose window has not said at `at` (ms of the sound) that it shows the mark: a program that knows nothing of
    /// recordings, or one that hangs.
    pub fn unaware(&self, at: u64) -> impl Iterator<Item = &Said> {
        self.own.iter().flat_map(|own| own.people.values()).filter(move |said| said.here && !said.seen && at >= said.told_at + SEEN_WITHIN_MS)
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

    /// Whether somebody is in the call whose voice does not go into this device's file now.
    #[must_use]
    pub fn left_out(&self) -> LeftOut {
        let mut people = self.own.iter().flat_map(|own| own.people.values());
        if people.any(|said| said.here && !said.is_in()) { LeftOut::Somebody } else { LeftOut::Nobody }
    }

    /// The call is over for this device.
    pub fn forget_theirs(&mut self) {
        self.theirs.clear();
    }
}

#[cfg(test)]
#[path = "record_test.rs"]
mod record_test;
