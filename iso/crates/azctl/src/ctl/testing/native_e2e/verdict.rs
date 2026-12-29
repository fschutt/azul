//! What must be true after a crash of a node.
//!
//! The ledger holds what the client was told ([`Told`]). Afterwards a second client reads everything again, and
//! what it finds is compared:
//!
//! | the client was told | found afterwards | judgement |
//! |---|---|---|
//! | the pack is committed | every byte | right |
//! | the pack is committed | none, fewer, or other bytes | **lost** |
//! | nothing | every byte, or none | right: whole or not at all |
//! | nothing | fewer, or other bytes, or it cannot be read | **torn** |
//!
//! While one of three nodes is down, "it cannot be read now" is no loss: four of the six pieces of a chunk are
//! needed, and a write is confirmed with five. The node that is down may hold two of these five. "It is not
//! there" and other bytes are wrong at any time, and everything has to be read once all nodes are back.
//!
//! The head is the one that was confirmed last, or the one that was asked for and not confirmed. Whatever a
//! reader has seen once counts as confirmed from then on. An earlier one is no loss by itself: a node that
//! does not lead its group may be late, and says so. The reader has to look again, and in a few seconds the
//! right one has to be there.
//!
//! A head names an entry of the log, and the entry is stored in pieces like a pack. So while a node is down a
//! reader may see the number of the head and not get its entry. The number has to be right also then. Other bytes
//! than those of the entry are a loss at any time, also for an entry before the newest one.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::orders::{Head, Told};

/// What a reader found where a pack should be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    /// The same bytes that the client sent.
    Same,
    /// The first difference, and how long both are.
    Differs {
        at: u64,
        found: u64,
        sent: u64,
    },
    NotThere,
    /// The storage has it and cannot give it, or gave no answer.
    Unreadable(String),
}

impl Found {
    /// Compares two files byte by byte.
    ///
    /// # Errors
    /// One of them cannot be read: that is a fault of the test and says nothing about the storage.
    pub fn compare(sent: &Path, found: &Path) -> Result<Found, String> {
        let read =
            |path: &Path| std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
        let (sent, found) = (read(sent)?, read(found)?);
        if sent == found {
            return Ok(Found::Same);
        }
        let same = sent.iter().zip(&found).take_while(|(a, b)| a == b).count();
        Ok(Found::Differs {
            at: length(&sent[..same]),
            found: length(&found),
            sent: length(&sent),
        })
    }
}

fn length(part: &[u8]) -> u64 {
    u64::try_from(part.len()).unwrap_or(u64::MAX)
}

/// Which nodes run while a reader looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Up {
    All,
    AllButOne,
}

/// What the client was told about a pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
    /// It was sealed, and no answer came yet.
    Nothing,
    /// The storage has its bytes, and it is not committed.
    Stored,
    /// It is committed, or a reader has seen it.
    Committed,
}

/// A pack that a client has sealed.
#[derive(Debug, Clone)]
struct Pack {
    id: String,
    kept: PathBuf,
    word: Word,
}

/// What was found to be wrong. One sentence each, for the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrong {
    /// The client was told that it is there, and it is not.
    Lost(String),
    /// The client was told nothing, and a part is there.
    Torn(String),
    /// The head is none of those it may be.
    Head(String),
    /// The client said something that the ledger cannot place: a fault of the test.
    Story(String),
}

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, text) = match self {
            Wrong::Lost(text) => ("LOST", text),
            Wrong::Torn(text) => ("TORN", text),
            Wrong::Head(text) => ("HEAD", text),
            Wrong::Story(text) => ("STORY", text),
        };
        write!(f, "{kind}: {text}")
    }
}

/// How a pack that is as it should be stands to what the client was told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It was confirmed, and it is there.
    Kept,
    /// It was not confirmed, and it is there: the node was killed between the commit and its answer.
    ThereUnconfirmed,
    /// It was not confirmed, and nothing of it is there.
    NotThere,
    /// It cannot be read while a node is down. It has to be, once the node is back.
    WaitsForItsNode,
}

/// How a head that a reader found stands to the confirmed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadIs {
    /// The one that has to be there.
    Right,
    /// One that was there before it.
    Late,
}

/// What a reader saw of the head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown<'a> {
    /// The head with its entry; none: the space has no head.
    Read(Option<&'a Head>),
    /// The number only: the storage cannot give the entry now.
    Unread { number: u64 },
}

impl<'a> Shown<'a> {
    /// What this line says about the head; none when it is about something else.
    pub fn of(told: &'a Told) -> Option<Shown<'a>> {
        match told {
            Told::HeadIs { head } => Some(Shown::Read(head.as_ref())),
            Told::HeadUnread { number } => Some(Shown::Unread { number: *number }),
            _ => None,
        }
    }
}

/// Everything that clients were told in one run.
#[derive(Debug, Default)]
pub struct Ledger {
    packs: BTreeMap<u32, Pack>,
    /// The head that was confirmed last; none: the space had no head.
    head: Option<Head>,
    /// Those that were confirmed before it.
    earlier: Vec<Head>,
    /// The head that was asked for and not confirmed.
    asked: Option<Head>,
}

impl Ledger {
    /// How often the head has moved, by its own number: each move adds one.
    pub fn moves(&self) -> u64 {
        match &self.head {
            Some(head) => head.number,
            None => 0,
        }
    }

    /// Writes down one line of a client. `kept` is the folder with the copies of the sealed packs.
    ///
    /// # Errors
    /// [`Wrong::Story`]: a pack is confirmed that nobody sealed, or a head that nobody asked for.
    /// [`Wrong::Lost`]: the storage gave other bytes for an entry of the log.
    pub fn hear(&mut self, told: &Told, kept: &Path) -> Result<(), Wrong> {
        match told {
            Told::Sealed { pack, id, .. } => {
                let new = Pack {
                    id: id.clone(),
                    kept: kept_at(kept, *pack),
                    word: Word::Nothing,
                };
                let known = self.packs.entry(*pack).or_insert(new);
                if known.id != *id {
                    return Err(Wrong::Story(format!(
                        "pack {pack} was sealed twice with different bytes: {} and {id}",
                        known.id
                    )));
                }
            }
            Told::Stored { pack } => self.raise(*pack, Word::Stored)?,
            Told::Committed { pack } => self.raise(*pack, Word::Committed)?,
            Told::HeadAsked { head } => self.asked = Some(head.clone()),
            Told::HeadMoved { head } => {
                if self.asked.as_ref() != Some(head) && self.head.as_ref() != Some(head) {
                    return Err(Wrong::Story(format!("nobody asked for the head {head:?}")));
                }
                self.is_now(head.clone());
            }
            Told::EntryDamaged { number, why } => {
                return Err(Wrong::Lost(format!(
                    "the storage gives other bytes for the entry {number}: {why}"
                )));
            }
            // what a reader found is judged by `judge_head` and `judge_pack`; a failure is no promise
            Told::HeadIs { .. }
            | Told::HeadUnread { .. }
            | Told::Read { .. }
            | Told::NotThere { .. }
            | Told::TriesAgain { .. }
            | Told::GaveUp { .. } => {}
        }
        Ok(())
    }

    fn is_now(&mut self, head: Head) {
        self.asked = None;
        if self.head.as_ref() != Some(&head) {
            self.earlier.extend(self.head.replace(head));
        }
    }

    fn raise(&mut self, pack: u32, word: Word) -> Result<(), Wrong> {
        let Some(known) = self.packs.get_mut(&pack) else {
            return Err(Wrong::Story(format!(
                "pack {pack} is confirmed, and nobody sealed it"
            )));
        };
        // a second process hears "stored" again for a pack that is committed: the first word stays
        if known.word != Word::Committed {
            known.word = word;
        }
        Ok(())
    }

    /// The packs of the ledger: number, id and the copy of what was sent.
    pub fn packs(&self) -> Vec<(u32, String, PathBuf)> {
        self.packs
            .iter()
            .map(|(number, pack)| (*number, pack.id.clone(), pack.kept.clone()))
            .collect()
    }

    /// Compares what was found for a pack with what was told about it.
    ///
    /// # Errors
    /// [`Wrong::Lost`] or [`Wrong::Torn`].
    pub fn judge_pack(&mut self, pack: u32, found: &Found, up: Up) -> Result<Outcome, Wrong> {
        let Some(known) = self.packs.get_mut(&pack) else {
            return Err(Wrong::Story(format!(
                "pack {pack} was read, and nobody sealed it"
            )));
        };
        let name = format!("pack {pack} ({})", known.id);
        match (known.word, found) {
            (_, Found::Unreadable(_)) if up == Up::AllButOne => Ok(Outcome::WaitsForItsNode),
            (Word::Committed, Found::Same) => Ok(Outcome::Kept),
            (Word::Committed, other) => Err(Wrong::Lost(format!(
                "{name} was confirmed, and now: {other:?}"
            ))),
            (Word::Nothing | Word::Stored, Found::Same) => {
                known.word = Word::Committed;
                Ok(Outcome::ThereUnconfirmed)
            }
            (Word::Nothing | Word::Stored, Found::NotThere) => Ok(Outcome::NotThere),
            (Word::Nothing | Word::Stored, other) => Err(Wrong::Torn(format!(
                "{name} was not confirmed, and now: {other:?}"
            ))),
        }
    }

    /// Compares what a reader saw of the head with what it may be.
    ///
    /// # Errors
    /// [`Wrong::Head`]: it is none that ever was one. [`Wrong::Lost`]: all nodes run, and its entry cannot be
    /// read.
    pub fn judge_head(&mut self, shown: Shown<'_>, up: Up) -> Result<HeadIs, Wrong> {
        match (shown, up) {
            (Shown::Read(head), _) => self.judge_read(head),
            (Shown::Unread { number }, Up::AllButOne) => self.judge_number(number),
            (Shown::Unread { number }, Up::All) => Err(Wrong::Lost(format!(
                "the head {number} is there, and its entry cannot be read while all nodes run"
            ))),
        }
    }

    fn judge_number(&mut self, number: u64) -> Result<HeadIs, Wrong> {
        if let Some(asked) = self.asked.clone().filter(|asked| asked.number == number) {
            // only one writer works in a space of the test, so nobody else can have made it
            self.is_now(asked);
        }
        match number.cmp(&self.moves()) {
            Ordering::Equal => Ok(HeadIs::Right),
            Ordering::Less => Ok(HeadIs::Late),
            Ordering::Greater => Err(Wrong::Head(format!(
                "the storage names the head {number}, confirmed {:?}, asked for {:?}",
                self.head, self.asked
            ))),
        }
    }

    fn judge_read(&mut self, found: Option<&Head>) -> Result<HeadIs, Wrong> {
        if found == self.head.as_ref() {
            return Ok(HeadIs::Right);
        }
        let Some(head) = found else {
            // the space had none before its first one
            return Ok(HeadIs::Late);
        };
        if self.asked.as_ref() == Some(head) {
            self.is_now(head.clone());
            return Ok(HeadIs::Right);
        }
        if self.earlier.contains(head) {
            return Ok(HeadIs::Late);
        }
        Err(Wrong::Head(format!(
            "found {head:?}, confirmed {:?}, asked for {:?}",
            self.head, self.asked
        )))
    }
}

/// Where the copy of a sealed pack lies.
pub fn kept_at(folder: &Path, pack: u32) -> PathBuf {
    folder.join(format!("{pack}.pack"))
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
