//! The leader tries an entry before it logs it.
//!
//! Every server of the group applies the same entries. A request that trips a rule of the database does so on each of them, and
//! again after every restart, so one bad request could stop the writes of everybody. So the leader first applies what it is
//! about to log to its own meta.db, in a transaction that it takes back at the end.
//!
//! One example: forty requests wait, and the ninth trips a rule of a table. Whoever sent it hears that it was refused, the
//! entry that is logged holds the other thirty-nine, and no other server ever sees the ninth.
//!
//! [`azlin_metasafety::dryrun`] has the rules of the trial, and this file gives it meta.db.

use azlin_metasafety::dryrun::{
    compare_outcomes, ApplyFailure, Contain, OutcomeHash, Panicked, RefusedWhy, ScratchFault,
};
use azlin_metasafety::{dry_run_batch, DryRunError, Scratch};
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::LogIndex;
use openraft::LogId;
use rusqlite::{ErrorCode, Transaction};

use super::batch::Answer;
use super::ProposeError;
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::meta::registry::checks::Checker;

/// An entry after its trial.
#[derive(Default)]
pub(super) struct Tried {
    /// The requests that passed, in their order. They are what is logged.
    pub(super) passed: Vec<RaftRequest>,
    pub(super) fates: Fates,
}

/// What became of each request of an entry, in their order.
#[derive(Default)]
pub(super) struct Fates(Vec<Fate>);

enum Fate {
    /// It is logged, and has to come to this again when it applies.
    Passed(OutcomeHash),
    /// It is not logged.
    Refused(RefusedWhy),
}

impl Fates {
    /// The answers to all requests of the entry. `said` has the answers to those that were logged, in their order.
    pub(super) fn answers(self, said: Vec<Answer>) -> Vec<Answer> {
        self.compare(&said);
        let mut said = said.into_iter();
        let answer = |fate: Fate| match fate {
            Fate::Refused(why) => Ok(RaftResponse::Error(refusal(why).into())),
            Fate::Passed(_) => said
                .next()
                .unwrap_or_else(|| Err(super::batch::no_answer())),
        };
        self.0.into_iter().map(answer).collect()
    }

    /// Says so when the requests came to something else than in the trial. Then the apply depends on more than the entry, for
    /// example on a clock, and two servers can come to hold different things.
    fn compare(&self, said: &[Answer]) {
        // one without an answer may still apply later: there is no outcome to compare
        let Ok(applied) = said
            .iter()
            .map(|answer| answer.as_ref().map(outcome_of))
            .collect::<Result<Vec<_>, _>>()
        else {
            return;
        };
        let tried: Vec<OutcomeHash> = self
            .0
            .iter()
            .filter_map(|fate| match fate {
                Fate::Passed(outcome) => Some(*outcome),
                Fate::Refused(_) => None,
            })
            .collect();
        if let Err(why) = compare_outcomes(&tried, &applied) {
            log::error!(target: "azlin::raft", "an entry applied differently than in its trial ({why}): the servers of this group may hold different metadata, and this has to be looked at");
        }
    }
}

/// What the sender of a request hears that does not pass. Sent again it would be refused again.
fn refusal(why: RefusedWhy) -> &'static str {
    match why {
        RefusedWhy::Rule(_) => "the metadata cannot take this request",
        RefusedWhy::Panicked => "the program cannot apply this request",
    }
}

/// Tries `entries`, which are to be logged one behind the other by the server `leader`, after the entry `log_end`. Each request
/// is tried on what the ones before it left.
///
/// An error says that no request was tried to its end, for example because the disk is full. Then none of them is logged and
/// none is to blame.
pub(super) fn try_entries(
    db: &MetaDb,
    leader: u64,
    log_end: u64,
    entries: Vec<Vec<RaftRequest>>,
) -> Result<Vec<Tried>, DryRunError> {
    let tx = db.conn.unchecked_transaction().map_err(fault)?;
    let applied = last_applied(db).map_err(fault)?;
    // the word about the end of the log comes a moment after the entry itself
    let log_end = log_end.max(applied);
    let mut trial = Trial {
        tx,
        applied: LogIndex::new(applied),
        leader,
        checker: &db.checker,
    };
    let sizes: Vec<usize> = entries.iter().map(Vec::len).collect();
    let numbered = entries
        .into_iter()
        .zip(log_end.saturating_add(1)..)
        .flat_map(|(requests, index)| {
            requests
                .into_iter()
                .map(move |request| Numbered { index, request })
        })
        .collect();
    let run = dry_run_batch(&mut trial, numbered, LogIndex::new(log_end), &OnThisThread)?;
    let mut accepted = run.accepted.into_iter().peekable();
    let mut refused = run.refused.into_iter();
    let mut places = 0..;
    let mut tried = Vec::with_capacity(sizes.len());
    for size in sizes {
        let mut entry = Tried::default();
        for place in places.by_ref().take(size) {
            let fate = match accepted.next_if(|one| one.place == place) {
                Some(one) => {
                    entry.passed.push(one.request.request);
                    Fate::Passed(one.outcome)
                }
                None => {
                    let why = refused
                        .next()
                        .map_or(RefusedWhy::Rule("not tried"), |r| r.why);
                    log::error!(target: "azlin::raft", "a request was refused ({why:?}): every server of the group would stop at it. The others beside it go on");
                    Fate::Refused(why)
                }
            };
            entry.fates.0.push(fate);
        }
        tried.push(entry);
    }
    Ok(tried)
}

/// The number of the last entry that this copy has applied. 0 before the first.
pub(super) fn last_applied(db: &MetaDb) -> Result<u64, MetaError> {
    let applied: Option<LogId<u64>> = match db.meta_get("last_applied")? {
        Some(bytes) => {
            postcard::from_bytes(&bytes).map_err(|why| MetaError::Encoding(why.to_string()))?
        }
        None => None,
    };
    Ok(applied.map_or(0, |id| id.index))
}

/// A request with the number that its entry will have.
struct Numbered {
    index: u64,
    request: RaftRequest,
}

/// The transaction on meta.db that is taken back.
struct Trial<'a> {
    tx: Transaction<'a>,
    applied: LogIndex,
    leader: u64,
    /// The checks of this server's copy, with the teams that it has in memory. A team that is read during a trial stays
    /// there when the rows are taken back. It is found by the hash of its whole log, so it is used again only when the
    /// same log is really written.
    checker: &'a Checker,
}

impl Trial<'_> {
    fn run(&self, sql: &str) -> Result<(), ScratchFault> {
        self.tx.execute_batch(sql).map_err(fault)
    }
}

impl Scratch for Trial<'_> {
    type Request = Numbered;

    fn applied(&mut self) -> Result<LogIndex, ScratchFault> {
        Ok(self.applied)
    }

    fn savepoint(&mut self) -> Result<(), ScratchFault> {
        self.run("savepoint one_request")
    }

    fn try_apply(&mut self, one: &Numbered) -> Result<OutcomeHash, ApplyFailure> {
        let leader = Some(self.leader);
        MetaDb::apply_logged(&self.tx, one.index, leader, &one.request, self.checker)
            .map(|answer| outcome_of(&answer))
            .map_err(|why| failure_of(&why))
    }

    fn rollback_to_savepoint(&mut self) -> Result<(), ScratchFault> {
        self.run("rollback to one_request; release one_request")
    }

    fn release_savepoint(&mut self) -> Result<(), ScratchFault> {
        self.run("release one_request")
    }

    fn rollback_all(&mut self) -> Result<(), ScratchFault> {
        // SQLite takes the transaction back by itself when the disk is full
        if self.tx.is_autocommit() {
            Ok(())
        } else {
            self.run("rollback")
        }
    }
}

fn fault(why: impl std::fmt::Display) -> ScratchFault {
    ScratchFault(why.to_string())
}

/// A panic of a trial ends that trial and not the process: the hook of the process waits while [`crate::util::panics`] holds it.
struct OnThisThread;

impl Contain for OnThisThread {
    fn contain<T>(&self, run: impl FnOnce() -> T) -> Result<T, Panicked> {
        crate::util::panics::guard_sync(run).map_err(|why| {
            log::error!(target: "azlin::raft", "the trial of a request panicked: {}", why.0);
            Panicked
        })
    }
}

/// Whose fault it is that an entry does not apply: the entry's, which then fails on every server, or this server's.
pub(super) fn failure_of(why: &MetaError) -> ApplyFailure {
    let store = || ApplyFailure::Store(fault(why));
    match why {
        MetaError::Unread(_) => store(),
        MetaError::Encoding(_) => ApplyFailure::Rule("encoding"),
        MetaError::Sql(sql) => match sql.sqlite_error_code() {
            // SQLite did not fail: a value has another type than its column, or a row that has to be there is not
            None => ApplyFailure::Rule("value"),
            Some(ErrorCode::ConstraintViolation) => ApplyFailure::Rule("constraint"),
            Some(ErrorCode::TypeMismatch | ErrorCode::TooBig | ErrorCode::ParameterOutOfRange) => {
                ApplyFailure::Rule("value")
            }
            // the statement itself is wrong
            Some(ErrorCode::Unknown) => ApplyFailure::Rule("statement"),
            // a full or broken disk, no memory
            Some(_) => store(),
        },
    }
}

/// What a request came to, without the number of its entry: a change of the voters may be logged between the trial and the
/// entry, and then the entry has the next number.
fn outcome_of(answer: &RaftResponse) -> OutcomeHash {
    let text = match answer {
        RaftResponse::Written {
            version: _,
            etag,
            last_modified,
            size,
        } => format!("written {etag} {last_modified} {size}"),
        other => format!("{other:?}"),
    };
    OutcomeHash::of(text.as_bytes())
}

#[cfg(test)]
#[path = "trial_team_test.rs"]
mod team_tests;
#[cfg(test)]
#[path = "trial_test.rs"]
mod tests;
