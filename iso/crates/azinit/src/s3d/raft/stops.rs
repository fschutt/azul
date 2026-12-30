//! An entry that stops this server again and again is left alone, and passed over when the operator says so.
//!
//! The trial of the leader ([`super::trial`]) keeps most of them out of the log. One can still get in, for example when a
//! server runs another release than the leader. Then this server stops at it, starts again, and stops at it again. After the
//! third time it leaves the entry alone: it applies neither that one nor a later one, and its status names the entry.
//!
//! Two ways lead on. A release that can apply the entry tries it again by itself. Or the operator signs that this one entry
//! is passed over: every server of the group writes that down in its meta.db and goes on behind it.
//!
//! [`azlin_metasafety`] has the rules. This file keeps its two notes on the disk, beside meta.db, and asks it before each entry.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use azlin_metasafety::crashloop::Stuck;
use azlin_metasafety::guard::{PassOver, Retry, Taken};
use azlin_metasafety::skip::{SkipFault, SkipStore, Waiting};
use azlin_metasafety::status::StuckLine;
use azlin_metasafety::{
    EntryHash, Guard, GuardError, LastApply, LeftAlone, Marker, MarkerFault, MarkerStore, SignedSkip,
    SkipPlace, Step,
};
use azlin_proto::placement::sign::MapTrust;
use azlin_proto::raft::RaftResponse;
use azlin_regbase::{LeaderTime, LogIndex, SmallText};
use rusqlite::{params, Connection};

use super::trial::{failure_of, last_applied};
use super::TypeConfig;
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::util::durable::DurableFile;

type Entry = openraft::Entry<TypeConfig>;

/// The note about the entry that is being applied.
const NOTE: &str = "apply-note";

/// The signed words of the operator that wait for their entry.
const SKIPS: &str = "apply-skips";

/// Why an entry did not apply.
#[derive(Debug, thiserror::Error)]
pub enum Halt {
    /// The database did not take it, or could not be read or written.
    #[error(transparent)]
    Failed(#[from] MetaError),
    /// It stopped this server three times, or the operator's word to pass it over does not count any more.
    #[error("{0}")]
    LeftAlone(StuckLine),
    /// Whether it may be applied is not known: the note about it cannot be read or written.
    #[error("it was not tried: {0}")]
    NotKnown(#[from] GuardError),
}

/// What this server knows about entries that stopped it. The state machine asks it before each entry ([`Stops::apply`]).
pub struct Stops {
    /// It is held while an entry applies, which can take seconds.
    guard: Mutex<Guard<NoteFile, SkipFile>>,
    /// What the guard said last. The status page reads it and does not wait for an entry.
    stand: Mutex<Stand>,
}

/// How this server stands to the log of its metadata group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stand {
    /// The last entry that is in its meta.db.
    pub applied: LogIndex,
    /// The entry that it leaves alone, and why. It applies no later one.
    pub stuck: Option<LeftAlone>,
    /// The entries for which the operator's word lies here.
    pub waiting: Vec<Stuck>,
}

impl Stand {
    fn of(guard: &Guard<NoteFile, SkipFile>) -> Stand {
        Stand {
            applied: guard.applied(),
            stuck: guard.stuck(),
            waiting: guard.waiting().collect(),
        }
    }
}

impl Stops {
    /// Reads the two notes in `dir`, the directory of the open meta.db `db`. `release` is the release of this program: the
    /// stops of another release do not count for it.
    ///
    /// # Errors
    /// One of the notes cannot be read. The server must apply no entry then: it would try an entry that the others have
    /// passed over.
    pub fn open(
        dir: &Path,
        place: SkipPlace,
        trust: &MapTrust,
        db: &MetaDb,
        release: SmallText,
    ) -> Result<Stops, Halt> {
        let applied = last_applied(db)?;
        let guard = Guard::start(
            NoteFile(DurableFile::new(dir.join(NOTE))),
            SkipFile(DurableFile::new(dir.join(SKIPS))),
            place,
            trust,
            LogIndex::new(applied),
            release,
        )?;
        if let Some(stuck) = guard.stuck() {
            log::error!(target: "azlin::raft", "{}", StuckLine(stuck));
        }
        Ok(Stops {
            stand: Mutex::new(Stand::of(&guard)),
            guard: Mutex::new(guard),
        })
    }

    /// Asks the guard, and keeps for the status page how the server stands afterwards.
    fn with_guard<T>(&self, ask: impl FnOnce(&mut Guard<NoteFile, SkipFile>) -> T) -> T {
        let mut guard = self.guard.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = ask(&mut guard);
        *self.kept() = Stand::of(&guard);
        answer
    }

    fn kept(&self) -> MutexGuard<'_, Stand> {
        self.stand.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies the next entry of the log with `apply`, or passes it over, or leaves it alone.
    ///
    /// `apply` commits the entry together with its number, or leaves no trace of it.
    ///
    /// # Errors
    /// The entry is not applied, and no later one may be applied.
    ///
    /// Caller: the state machine, for each entry.
    pub fn apply(
        &self,
        db: &MetaDb,
        entry: &Entry,
        apply: impl FnOnce(&MetaDb, &Entry) -> Result<RaftResponse, MetaError>,
    ) -> Result<RaftResponse, Halt> {
        // openraft gives the number 0 to the entry that a group begins with, the list of its servers. The guard counts from 1 on,
        // and 0 is its word for "no entry yet"
        if entry.log_id.index == 0 {
            return Ok(apply(db, entry)?);
        }
        let index = LogIndex::new(entry.log_id.index);
        let hash = hash_of(entry)?;
        self.with_guard(|guard| {
            let answer = match guard.before(index, hash)? {
                Step::Apply => match apply(db, entry) {
                    Ok(answer) => answer,
                    Err(why) => {
                        // a note that cannot be written is no reason to hide why the entry failed
                        if let Err(note) = guard.failed(index, hash, &failure_of(&why)) {
                            log::error!(target: "azlin::raft", "entry {index} stopped this server, and that could not be written down: {note}");
                        }
                        return Err(Halt::Failed(why));
                    }
                },
                Step::PassOver(skip) => {
                    pass_over(db, entry, &skip)?;
                    log::warn!(target: "azlin::raft", "entry {index} ({}) was passed over by the operator's word", hash.short());
                    RaftResponse::Error("the operator had this entry passed over".into())
                }
                Step::Stuck(stuck) => return Err(Halt::LeftAlone(StuckLine(stuck))),
            };
            // the entry is committed. If the note stays, the next start sees that the entry is in meta.db and takes the note away
            if let Err(note) = guard.done() {
                log::warn!(target: "azlin::raft", "the note about entry {index} is still there: {note}");
            }
            Ok(answer)
        })
    }

    /// A snapshot of another server took the place of meta.db, and goes up to the entry `applied`.
    ///
    /// # Errors
    /// The note could not be taken away. The snapshot counts all the same.
    pub fn snapshot(&self, applied: u64) -> Result<(), GuardError> {
        self.with_guard(|guard| guard.snapshot(LogIndex::new(applied)))
    }

    /// The entry that this server leaves alone, as a line for its status and for the notice to the operator.
    #[must_use]
    pub fn stuck(&self) -> Option<StuckLine> {
        self.kept().stuck.clone().map(StuckLine)
    }

    /// How this server stands to the log, for its status page.
    #[must_use]
    pub fn stand(&self) -> Stand {
        self.kept().clone()
    }

    /// Takes the operator's signed word that one entry is passed over, and keeps it until this server comes to that entry.
    /// `now` is this server's own clock, because the time of a group that is stuck stands still.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn take_skip(
        &self,
        signed: SignedSkip,
        trust: &MapTrust,
        now: LeaderTime,
    ) -> Result<Taken, GuardError> {
        self.with_guard(|guard| guard.take_skip(signed, trust, now))
    }

    /// The operator wants this server to try the entry `at` again, for example after the disk under meta.db was replaced.
    ///
    /// # Errors
    /// The note about the entry could not be taken away. The server goes on leaving the entry alone.
    pub fn retry(&self, at: Stuck) -> Result<Retry, GuardError> {
        self.with_guard(|guard| guard.retry(at))
    }
}

/// The hash that names an entry, over the bytes that the log of every server holds.
pub fn hash_of(entry: &Entry) -> Result<EntryHash, MetaError> {
    postcard::to_allocvec(entry)
        .map(|bytes| EntryHash::of(&bytes))
        .map_err(|why| MetaError::Encoding(why.to_string()))
}

/// What the name of a row about an entry that was passed over begins with.
const PASSED: &str = "passed_over ";

/// Writes down that `entry` was passed over, and its number, in one step. A server that gets a snapshot of this one later has
/// it as well, and one that applied the entry has another state than this one, which can be seen.
fn pass_over(db: &MetaDb, entry: &Entry, skip: &PassOver) -> Result<(), MetaError> {
    let number = postcard::to_allocvec(&Some(entry.log_id))
        .map_err(|why| MetaError::Encoding(why.to_string()))?;
    let tx = db.conn.unchecked_transaction()?;
    let mut put = tx.prepare("insert or replace into sm_meta(key, value) values(?1, ?2)")?;
    let name = format!("{PASSED}{}", skip.index());
    put.execute(params![name, skip.entry().to_string().into_bytes()])?;
    put.execute(params!["last_applied", number])?;
    drop(put);
    tx.commit()?;
    Ok(())
}

/// The entries that this server passed over, the newest first. They are few: the operator signed for each of them.
///
/// # Errors
/// meta.db does not answer, or a row in it is damaged.
pub fn passed_over(conn: &Connection) -> Result<Vec<Stuck>, MetaError> {
    let mut read =
        conn.prepare("select key, value from sm_meta where substr(key, 1, length(?1)) = ?1")?;
    let rows = read.query_map([PASSED], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
    })?;
    let mut passed = Vec::new();
    for row in rows {
        let (key, value) = row?;
        let index = key.strip_prefix(PASSED).and_then(|n| n.parse().ok());
        let entry = std::str::from_utf8(&value).ok().and_then(EntryHash::parse);
        let (Some(index), Some(entry)) = (index, entry) else {
            return Err(MetaError::Encoding(format!("the row {key:?}")));
        };
        let index = LogIndex::new(index);
        passed.push(Stuck { index, entry });
    }
    passed.sort_by(|one, other| other.index.cmp(&one.index));
    Ok(passed)
}

/// Reads a small file. None when it is not there.
fn read(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(why),
    }
}

/// The words of the system about a file, with its name.
fn about(path: &Path, why: impl std::fmt::Display) -> String {
    format!("{}: {why}", path.display())
}

/// The file of the note about the entry that is being applied.
struct NoteFile(DurableFile);

impl NoteFile {
    fn fault(&self, why: impl std::fmt::Display) -> MarkerFault {
        MarkerFault(about(self.0.path(), why))
    }
}

impl MarkerStore for NoteFile {
    fn load(&mut self) -> Result<LastApply, MarkerFault> {
        match read(self.0.path()).map_err(|why| self.fault(why))? {
            None => Ok(LastApply::Finished),
            Some(bytes) => Marker::from_bytes(&bytes)
                .map(LastApply::Begun)
                .map_err(|why| self.fault(why)),
        }
    }

    fn store(&mut self, marker: &Marker) -> Result<(), MarkerFault> {
        let kept = self.0.replace(&marker.to_bytes());
        kept.map_err(|why| self.fault(why))
    }

    fn clear(&mut self) -> Result<(), MarkerFault> {
        self.0.remove().map_err(|why| self.fault(why))
    }
}

/// The file of the operator's words that wait.
struct SkipFile(DurableFile);

/// What [`SkipFile`] begins with. A file of another kind does not read as an empty list.
const SKIPS_HEAD: &str = "azlin-apply-skips 1";

/// The file: its head, and for each word the second it was taken at and its bytes.
type Kept = (String, Vec<(u64, Vec<u8>)>);

impl SkipFile {
    fn fault(&self, why: impl std::fmt::Display) -> SkipFault {
        SkipFault(about(self.0.path(), why))
    }
}

impl SkipStore for SkipFile {
    fn load(&mut self) -> Result<Vec<Waiting>, SkipFault> {
        let Some(bytes) = read(self.0.path()).map_err(|why| self.fault(why))? else {
            return Ok(Vec::new());
        };
        let (head, kept): Kept = postcard::from_bytes(&bytes).map_err(|why| self.fault(why))?;
        if head != SKIPS_HEAD {
            return Err(self.fault("this is another file"));
        }
        kept.into_iter()
            .map(|(taken, bytes)| {
                Ok(Waiting {
                    signed: SignedSkip::from_bytes(&bytes).map_err(|why| self.fault(why))?,
                    taken: LeaderTime::from_secs(taken),
                })
            })
            .collect()
    }

    fn store(&mut self, waiting: &[Waiting]) -> Result<(), SkipFault> {
        let kept: Kept = (
            SKIPS_HEAD.into(),
            waiting
                .iter()
                .map(|one| (one.taken.as_secs(), one.signed.to_bytes()))
                .collect(),
        );
        let bytes = postcard::to_allocvec(&kept).map_err(|why| self.fault(why))?;
        self.0.replace(&bytes).map_err(|why| self.fault(why))
    }
}

/// The files that [`Stops`] keeps in the directory of meta.db.
#[must_use]
pub fn files(dir: &Path) -> [PathBuf; 2] {
    [dir.join(NOTE), dir.join(SKIPS)]
}

#[cfg(test)]
#[path = "stops_test.rs"]
mod tests;
