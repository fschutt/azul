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
//! While one of three nodes is down, "it cannot be read now" is no loss for what was written just before: four
//! of the six pieces of a chunk are needed, and a write is confirmed with five. The node that is down may hold
//! two of these five. What that is, the test finds out at the disks after each kill ([`MayWait`]). All the
//! rest has to be read with the two others. "It is not there" and other bytes are wrong at any time, and
//! everything has to be read once all nodes are back.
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
use std::collections::{BTreeMap, BTreeSet};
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

/// What a reader may miss while one node is down, because the two others have fewer than four of its pieces.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MayWait {
    pub packs: BTreeSet<u32>,
    /// The head, or the entry that it names. The reader has to hear that it is not there now. An older head
    /// would tell an app that nothing has happened since.
    pub head: bool,
}

/// Something that a client was told is there, by the name that the storage has for it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Thing {
    Pack {
        number: u32,
        id: String,
    },
    /// An entry of the log, by the name of its object.
    Entry {
        number: u64,
        object: String,
    },
    Head,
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
    /// It cannot be read now, although the nodes that run have enough of it.
    Waits(String),
    /// A question that only reads was answered as if it had been a write.
    Unclear(String),
    /// The client said something that the ledger cannot place: a fault of the test.
    Story(String),
}

impl std::fmt::Display for Wrong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, text) = match self {
            Wrong::Lost(text) => ("LOST", text),
            Wrong::Torn(text) => ("TORN", text),
            Wrong::Head(text) => ("HEAD", text),
            Wrong::Waits(text) => ("WAITS", text),
            Wrong::Unclear(text) => ("UNCLEAR", text),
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
    /// Nobody can say it while a node is down.
    Waits,
}

/// What a reader saw of the head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown<'a> {
    /// The head with its entry; none: the space has no head.
    Read(Option<&'a Head>),
    /// The number only: the storage cannot give the entry now.
    Unread { number: u64 },
    /// Nothing: the storage cannot say now what the head is.
    NotNow,
}

impl<'a> Shown<'a> {
    /// What this line says about the head; none when it is about something else.
    pub fn of(told: &'a Told) -> Option<Shown<'a>> {
        match told {
            Told::HeadIs { head } => Some(Shown::Read(head.as_ref())),
            Told::HeadUnread { number } => Some(Shown::Unread { number: *number }),
            Told::HeadNotNow { .. } => Some(Shown::NotNow),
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
    may_wait: MayWait,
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
    /// [`Wrong::Lost`]: the storage gave other bytes for an entry of the log. [`Wrong::Unclear`]: a read was
    /// answered as if it had been a write.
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
            Told::ReadUnclear { why } => {
                return Err(Wrong::Unclear(format!("a read was answered with: {why}")));
            }
            // what a reader found is judged by `judge_head` and `judge_pack`; a failure is no promise
            Told::HeadIs { .. }
            | Told::HeadUnread { .. }
            | Told::HeadNotNow { .. }
            | Told::Read { .. }
            | Told::NotThere { .. }
            | Told::NotNow { .. }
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

    /// Everything that has to be there, by the names of the storage.
    pub fn confirmed(&self) -> Vec<Thing> {
        let packs = self.packs.iter();
        let packs = packs.filter(|(_, pack)| pack.word == Word::Committed);
        let packs = packs.map(|(number, pack)| Thing::Pack {
            number: *number,
            id: pack.id.clone(),
        });
        let entries = self.earlier.iter().chain(&self.head);
        let entries = entries.map(|head| Thing::Entry {
            number: head.number,
            object: head.object.clone(),
        });
        let head = self.head.iter().map(|_| Thing::Head);
        packs.chain(entries).chain(head).collect()
    }

    /// The packs that were sealed, and of which nobody knows yet whether they are there.
    pub fn open(&self) -> Vec<Thing> {
        let packs = self.packs.iter();
        let packs = packs.filter(|(_, pack)| pack.word != Word::Committed);
        packs
            .map(|(number, pack)| Thing::Pack {
                number: *number,
                id: pack.id.clone(),
            })
            .collect()
    }

    /// Writes down what may wait from now on, while one node is down.
    pub fn one_is_down(&mut self, may_wait: MayWait) {
        self.may_wait = may_wait;
    }

    /// Compares what was found for a pack with what was told about it.
    ///
    /// # Errors
    /// [`Wrong::Lost`], [`Wrong::Torn`] or [`Wrong::Waits`].
    pub fn judge_pack(&mut self, pack: u32, found: &Found, up: Up) -> Result<Outcome, Wrong> {
        let Some(known) = self.packs.get_mut(&pack) else {
            return Err(Wrong::Story(format!(
                "pack {pack} was read, and nobody sealed it"
            )));
        };
        let name = format!("pack {pack} ({})", known.id);
        match (known.word, found) {
            (_, Found::Unreadable(why)) if up == Up::AllButOne => {
                if self.may_wait.packs.contains(&pack) {
                    return Ok(Outcome::WaitsForItsNode);
                }
                Err(Wrong::Waits(format!(
                    "{name} cannot be read with one node down, and the others have enough of it: {why}"
                )))
            }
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
    /// [`Wrong::Head`]: it is none that ever was one, or an earlier one while the newest cannot be read.
    /// [`Wrong::Lost`]: all nodes run, and it cannot be read. [`Wrong::Waits`]: one is down, and the others have
    /// enough of it.
    pub fn judge_head(&mut self, shown: Shown<'_>, up: Up) -> Result<HeadIs, Wrong> {
        let is = match (shown, up) {
            (Shown::Read(head), _) => self.judge_read(head)?,
            (Shown::Unread { number }, Up::AllButOne) => {
                let is = self.judge_number(number)?;
                if is == HeadIs::Right && !self.may_wait.head {
                    return Err(Wrong::Waits(format!(
                        "the entry of the head {number} cannot be read with one node down, and the others have enough of it"
                    )));
                }
                is
            }
            (Shown::Unread { number }, Up::All) => {
                return Err(Wrong::Lost(format!(
                    "the head {number} is there, and its entry cannot be read while all nodes run"
                )));
            }
            (Shown::NotNow, Up::AllButOne) if self.may_wait.head => HeadIs::Waits,
            (Shown::NotNow, Up::AllButOne) => {
                return Err(Wrong::Waits(format!(
                    "nobody says what the head is with one node down, and the others have enough of it: {:?}",
                    self.head
                )));
            }
            (Shown::NotNow, Up::All) => {
                return Err(Wrong::Lost(format!(
                    "nobody says what the head is while all nodes run: {:?}",
                    self.head
                )));
            }
        };
        if is == HeadIs::Late && up == Up::AllButOne && self.may_wait.head {
            return Err(Wrong::Head(format!(
                "a reader is shown {shown:?} as the newest, while {:?} cannot be read",
                self.head
            )));
        }
        Ok(is)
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
