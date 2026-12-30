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
use crate::skip::{verify_skip, SignedSkip, SkipError, SkipPlace, SkipStore, Waiting, MAX_SKIPS};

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

/// What the server does with the next entry.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Apply,
    PassOver(PassOver),
    /// It killed this server three times. The server applies neither this entry nor a later one.
    Stuck(Stuck),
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
    /// A skip for this entry lies here. The server passes it over and does not try it.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    /// Nothing was applied since the start or since a failure: the next entry is noted.
    First,
    /// The first entry went through.
    Going,
    Stuck(Stuck),
}

/// A skip that waits, with the entry it names.
#[derive(Debug, Clone)]
struct Pending {
    one: Waiting,
    index: LogIndex,
    entry: EntryHash,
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
    /// Reads the note and the skips at the start of the program. `applied` is the last entry that is committed on this server's disk. The
    /// signature of each skip is checked again: the disk alone is no proof.
    ///
    /// # Errors
    /// One of the two cannot be read, or a skip in the list does not hold.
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
            let skip = verify_skip(&one.signed, &place, trust, one.taken)?;
            let (index, entry) = (skip.record().index, skip.record().entry);
            if index > applied {
                waiting.push(Pending { one, index, entry });
            }
        }
        let run = match on_start(&mut notes, applied, &release)? {
            Start::Clean | Start::Again { .. } => Run::First,
            Start::Stuck(stuck) => Run::Stuck(stuck),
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
    pub const fn stuck(&self) -> Option<Stuck> {
        match self.run {
            Run::Stuck(stuck) => Some(stuck),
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
        // A skip that names another entry at this number is of another history and does not count for this one.
        let mut waiting = self.waiting.iter();
        if waiting.any(|skip| skip.index == index && skip.entry == entry) {
            return Ok(Step::PassOver(PassOver { index, entry }));
        }
        match self.run {
            Run::Stuck(stuck) if stuck == (Stuck { index, entry }) => Ok(Step::Stuck(stuck)),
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
        self.waiting.retain(|skip| skip.index > applied);
        let noted = self.run != Run::Going;
        self.run = Run::Going;
        if noted {
            self.notes.clear()?;
        }
        if self.waiting.len() != before {
            self.keep()?;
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
                    Start::Stuck(stuck) => Run::Stuck(stuck),
                    Start::Clean | Start::Again { .. } => Run::First,
                };
                Ok(start)
            }
        }
    }

    /// Takes a skip that AzCtl sent: checks it and writes it to the disk before it answers.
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
        if let Some(old) = self.waiting.iter().find(|skip| skip.index == index) {
            return if old.entry == entry {
                Ok(Taken::WaitedAlready)
            } else {
                Err(SkipError::AnotherForThisIndex(index).into())
            };
        }
        if self.waiting.len() >= MAX_SKIPS {
            return Err(SkipError::TooMany.into());
        }
        let one = Waiting { signed, taken: now };
        self.waiting.push(Pending { one, index, entry });
        if let Err(fault) = self.keep() {
            // not on the disk: it does not count, and the operator hears that
            self.waiting.pop();
            return Err(fault);
        }
        Ok(Taken::Waits)
    }

    /// Tries an entry again that this server leaves alone, for example after three losses of power in a row.
    ///
    /// # Errors
    /// The note could not be taken away. The server leaves the entry alone as before.
    pub fn retry(&mut self, at: Stuck) -> Result<Retry, GuardError> {
        if self.waiting().any(|skip| skip == at) {
            return Ok(Retry::SkipWaits);
        }
        match self.run {
            Run::Stuck(stuck) if stuck == at => {
                forget(&mut self.notes)?;
                self.run = Run::First;
                Ok(Retry::TriesAgain)
            }
            Run::First | Run::Going | Run::Stuck(_) => Ok(Retry::NotStuck {
                applied: self.applied,
            }),
        }
    }

    /// The entries for which a skip lies here, for the status.
    pub fn waiting(&self) -> impl Iterator<Item = Stuck> + '_ {
        self.waiting.iter().map(|skip| Stuck {
            index: skip.index,
            entry: skip.entry,
        })
    }

    fn keep(&mut self) -> Result<(), GuardError> {
        let list: Vec<Waiting> = self.waiting.iter().map(|skip| skip.one.clone()).collect();
        self.skips.store(&list).map_err(SkipError::Store)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "guard_test.rs"]
mod tests;
