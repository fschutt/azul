//! What a server asks before each entry of the log: apply it, pass it over, or leave it alone.
//!
//! ```text
//! start -> for each entry: before() -> Apply     -> the server applies it, commits -> done()
//!                                                                  or it fails     -> failed()
//!                                   -> PassOver  -> the server commits "passed over" -> done()
//!                                   -> Stuck     -> the server applies no more and says so
//! ```
//!
//! The guard is the only one that reads the note of [`crate::crashloop`] and the list of [`crate::skip`], so no caller can ask one of them
//! and forget the other.

use azlin_proto::placement::sign::MapTrust;
use azlin_regbase::{LeaderTime, LogIndex, SmallText};

use crate::crashloop::{
    before_apply, count_stop, forget, on_start, MarkerFault, MarkerStore, Start, Stuck,
};
use crate::dryrun::ApplyFailure;
use crate::entry::EntryHash;
use crate::skip::{
    verify_skip, NotASkip, SignedSkip, SkipError, SkipPlace, SkipRecord, SkipStore, Waiting,
    MAX_SKIPS,
};

/// This entry is passed over by the operator's word. Only [`Guard::before`] makes one. The server writes its number and its hash into the
/// state in the transaction that also moves the number of the last entry.
#[derive(Debug, PartialEq, Eq)]
pub struct PassOver {
    index: LogIndex,
    entry: EntryHash,
}

azlin_proto::witness!(PassOver);

impl PassOver {
    #[must_use]
    pub const fn index(&self) -> LogIndex {
        self.index
    }

    #[must_use]
    pub const fn entry(&self) -> EntryHash {
        self.entry
    }
}

/// An entry that a server leaves alone, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftAlone {
    /// It stopped this server three times.
    Stops(Stuck),
    /// The operator's word to pass it over lies here and does not count any more, for example because the map key was ended since then. The
    /// other servers may have passed the entry over, so this one does not try it. It waits for a word that counts, or for a snapshot.
    SkipDoesNotHold { at: Stuck, why: SkipError },
}

impl LeftAlone {
    /// The entry.
    #[must_use]
    pub const fn at(&self) -> Stuck {
        match self {
            LeftAlone::Stops(at) | LeftAlone::SkipDoesNotHold { at, .. } => *at,
        }
    }
}

/// What the server does with the next entry.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Apply,
    PassOver(PassOver),
    /// The server applies neither this entry nor a later one.
    Stuck(LeftAlone),
}

/// What became of a skip that AzCtl sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// It is on the disk, and the server passes the entry over when it comes to it.
    Waits,
    /// The same one lies here already.
    WaitedAlready,
    /// The state of this server goes past this entry. Whether it applied it or passed it over stands in the state; when it applied it, it
    /// needs a snapshot of a server that did not.
    BehindUs { applied: LogIndex },
}

/// What became of the operator's word that an entry is to be tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// The note is off the disk. The server tries the entry again, as often as the first time.
    TriesAgain,
    /// A skip for this entry lies here. The server does not try it, also when the skip does not count any more: the other servers may
    /// have passed the entry over.
    SkipWaits,
    /// This server does not leave this entry alone: it has it behind it, comes to it later, or is stuck at another one.
    NotStuck { applied: LogIndex },
}

/// Why the guard gives no answer. The server applies no entry then.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuardError {
    #[error(transparent)]
    Note(#[from] MarkerFault),
    #[error(transparent)]
    Skip(#[from] SkipError),
    #[error("entry {asked} was asked for, and this server stands at {applied}")]
    NotTheNext { asked: LogIndex, applied: LogIndex },
}

/// Whether the entry that comes next needs a note.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Run {
    /// Nothing was applied since the start or since a failure: the next entry is noted.
    First,
    /// The first entry went through.
    Going,
    Stuck(LeftAlone),
}

/// Whether a skip that lies here counts.
#[derive(Debug, Clone)]
enum Word {
    Counts,
    /// It counted when this server took it, and does not any more.
    DoesNot(SkipError),
}

/// A skip that waits, with the entry it names.
#[derive(Debug, Clone)]
struct Pending {
    one: Waiting,
    at: Stuck,
    word: Word,
}

/// The guard of one group on one server.
#[derive(Debug)]
pub struct Guard<N, K> {
    notes: N,
    skips: K,
    waiting: Vec<Pending>,
    place: SkipPlace,
    release: SmallText,
    applied: LogIndex,
    run: Run,
}

impl<N: MarkerStore, K: SkipStore> Guard<N, K> {
    /// Reads the note and the skips at the start of the program. `applied` is the last entry that is committed on this server's disk.
    ///
    /// A skip for an entry that is behind this server is dropped, whoever signed it. The signature of each other one is checked again: the
    /// disk alone is no proof. One that does not count any more does not keep the server from starting. The server goes on up to that
    /// entry, stands still there and says which one it is ([`LeftAlone::SkipDoesNotHold`]), so a new skip can come.
    ///
    /// # Errors
    /// One of the two cannot be read, or what lies there is no skip: then it is not known which entry is to be passed over.
    pub fn start(
        mut notes: N,
        mut skips: K,
        place: SkipPlace,
        trust: &MapTrust,
        applied: LogIndex,
        release: SmallText,
    ) -> Result<Guard<N, K>, GuardError> {
        let mut waiting = Vec::new();
        for one in skips.load().map_err(SkipError::Store)? {
            let at = named_in(&one.signed).map_err(SkipError::from)?;
            if at.index <= applied {
                continue;
            }
            let word = match verify_skip(&one.signed, &place, trust, one.taken) {
                Ok(_) => Word::Counts,
                Err(why) => Word::DoesNot(why),
            };
            waiting.push(Pending { one, at, word });
        }
        let run = match on_start(&mut notes, applied, &release)? {
            Start::Clean | Start::Again { .. } => Run::First,
            Start::Stuck(stuck) => Run::Stuck(LeftAlone::Stops(stuck)),
        };
        Ok(Guard {
            notes,
            skips,
            waiting,
            place,
            release,
            applied,
            run,
        })
    }

    /// The last entry that this server has behind it.
    #[must_use]
    pub const fn applied(&self) -> LogIndex {
        self.applied
    }

    /// The entry that this server leaves alone, for its line in the status and for the notice to the operator.
    #[must_use]
    pub fn stuck(&self) -> Option<LeftAlone> {
        match &self.run {
            Run::Stuck(left) => Some(left.clone()),
            Run::First | Run::Going => None,
        }
    }

    /// Whether this server applies the entry `entry` with the number `index`, which has to be the next one.
    ///
    /// # Errors
    /// It is not the next one, or the note is not on the disk. The entry must not be applied then.
    pub fn before(&mut self, index: LogIndex, entry: EntryHash) -> Result<Step, GuardError> {
        if self.applied.next() != Some(index) {
            return Err(GuardError::NotTheNext {
                asked: index,
                applied: self.applied,
            });
        }
        let at = Stuck { index, entry };
        // A skip that names another entry at this number is of another history and does not count for this one.
        if let Some(skip) = self.waiting.iter().find(|skip| skip.at == at) {
            return Ok(match &skip.word {
                Word::Counts => Step::PassOver(PassOver { index, entry }),
                Word::DoesNot(why) => {
                    let why = why.clone();
                    let left = LeftAlone::SkipDoesNotHold { at, why };
                    self.run = Run::Stuck(left.clone());
                    Step::Stuck(left)
                }
            });
        }
        match &self.run {
            Run::Stuck(left) if left.at() == at => Ok(Step::Stuck(left.clone())),
            Run::Going => Ok(Step::Apply),
            Run::First | Run::Stuck(_) => {
                before_apply(&mut self.notes, index, entry, &self.release)?;
                self.run = Run::First;
                Ok(Step::Apply)
            }
        }
    }

    /// The next entry is committed, applied or passed over.
    ///
    /// # Errors
    /// The note or the used skip could not be taken away. The entry counts all the same, and the next start clears up.
    pub fn done(&mut self) -> Result<(), GuardError> {
        if let Some(next) = self.applied.next() {
            self.moved_to(next)?;
        }
        Ok(())
    }

    /// A snapshot of another server was put in the place of this one's state; it goes up to `applied`.
    ///
    /// # Errors
    /// As for [`Guard::done`].
    pub fn snapshot(&mut self, applied: LogIndex) -> Result<(), GuardError> {
        self.run = Run::First;
        self.moved_to(applied)
    }

    fn moved_to(&mut self, applied: LogIndex) -> Result<(), GuardError> {
        self.applied = applied;
        let before = self.waiting.len();
        self.waiting.retain(|skip| skip.at.index > applied);
        let noted = self.run != Run::Going;
        self.run = Run::Going;
        if noted {
            self.notes.clear()?;
        }
        if self.waiting.len() != before {
            let waiting = self.waiting.clone();
            self.keep(&waiting)?;
        }
        Ok(())
    }

    /// The apply of the next entry came back with an error and was rolled back. A rule that broke counts as a stop at this entry. A store
    /// that failed (a full disk) is not the fault of the entry and does not count.
    ///
    /// # Errors
    /// The note is not on the disk.
    pub fn failed(
        &mut self,
        index: LogIndex,
        entry: EntryHash,
        why: &ApplyFailure,
    ) -> Result<Start, GuardError> {
        match why {
            ApplyFailure::Store(_) => {
                // else three restarts in front of a full disk would count as three stops at this entry
                self.notes.clear()?;
                self.run = Run::First;
                Ok(Start::Clean)
            }
            ApplyFailure::Rule(_) => {
                let start = count_stop(&mut self.notes, index, entry, &self.release)?;
                self.run = match start {
                    Start::Stuck(stuck) => Run::Stuck(LeftAlone::Stops(stuck)),
                    Start::Clean | Start::Again { .. } => Run::First,
                };
                Ok(start)
            }
        }
    }

    /// Takes a skip that AzCtl sent: checks it and writes it to the disk before it answers. It takes the place of one for the same number
    /// that does not count any more.
    ///
    /// # Errors
    /// Why it is not taken.
    pub fn take_skip(
        &mut self,
        signed: SignedSkip,
        trust: &MapTrust,
        now: LeaderTime,
    ) -> Result<Taken, GuardError> {
        let skip = verify_skip(&signed, &self.place, trust, now)?;
        let (index, entry) = (skip.record().index, skip.record().entry);
        if index <= self.applied {
            return Ok(Taken::BehindUs {
                applied: self.applied,
            });
        }
        let mut waiting = Vec::with_capacity(self.waiting.len() + 1);
        for old in &self.waiting {
            match &old.word {
                Word::Counts if old.at == (Stuck { index, entry }) => {
                    return Ok(Taken::WaitedAlready);
                }
                Word::Counts if old.at.index == index => {
                    return Err(SkipError::AnotherForThisIndex(index).into());
                }
                Word::DoesNot(_) if old.at.index == index => {}
                Word::Counts | Word::DoesNot(_) => waiting.push(old.clone()),
            }
        }
        if waiting.len() >= MAX_SKIPS {
            return Err(SkipError::TooMany.into());
        }
        waiting.push(Pending {
            one: Waiting { signed, taken: now },
            at: Stuck { index, entry },
            word: Word::Counts,
        });
        // what is not on the disk does not count, and the operator hears that
        self.keep(&waiting)?;
        self.waiting = waiting;
        Ok(Taken::Waits)
    }

    /// Tries an entry again that this server leaves alone, for example after three losses of power in a row.
    ///
    /// # Errors
    /// The note could not be taken away. The server leaves the entry alone as before.
    pub fn retry(&mut self, at: Stuck) -> Result<Retry, GuardError> {
        if self.waiting.iter().any(|skip| skip.at == at) {
            return Ok(Retry::SkipWaits);
        }
        match &self.run {
            Run::Stuck(left) if left.at() == at => {
                forget(&mut self.notes)?;
                self.run = Run::First;
                Ok(Retry::TriesAgain)
            }
            Run::First | Run::Going | Run::Stuck(_) => Ok(Retry::NotStuck {
                applied: self.applied,
            }),
        }
    }

    /// The entries that this server passes over when it comes to them, for the status. One whose skip does not count any more is not among
    /// them: AzCtl would take it for done.
    pub fn waiting(&self) -> impl Iterator<Item = Stuck> + '_ {
        self.waiting.iter().filter_map(|skip| match skip.word {
            Word::Counts => Some(skip.at),
            Word::DoesNot(_) => None,
        })
    }

    fn keep(&mut self, waiting: &[Pending]) -> Result<(), GuardError> {
        let list: Vec<Waiting> = waiting.iter().map(|skip| skip.one.clone()).collect();
        self.skips.store(&list).map_err(SkipError::Store)?;
        Ok(())
    }
}

/// The entry that a skip names. This is no proof that the operator signed it.
fn named_in(signed: &SignedSkip) -> Result<Stuck, NotASkip> {
    let SkipRecord { index, entry, .. } = SkipRecord::from_bytes(&signed.record)?;
    Ok(Stuck { index, entry })
}

#[cfg(test)]
#[path = "guard_test.rs"]
mod tests;
