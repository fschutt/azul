//! The trial says what an entry will come to, and leaves no trace of itself.

use azlin_metasafety::dryrun::{ApplyFailure, Contain, Panicked};
use azlin_metasafety::DryRunError;
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};

use super::{failure_of, outcome_of, try_entries, Fate, OnThisThread, Tried};
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::raft::ProposeError;

const LEADER: u64 = 1;

fn put(key: &str) -> RaftRequest {
    RaftRequest::Put {
        bucket: "b".into(),
        key: key.into(),
        meta: ObjectMeta {
            etag: key.into(),
            created_at: 100,
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    }
}

fn delete(key: &str) -> RaftRequest {
    RaftRequest::Delete {
        bucket: "b".into(),
        key: key.into(),
        at: 200,
        if_match: None,
    }
}

fn tried(db: &MetaDb, entries: Vec<Vec<RaftRequest>>) -> Vec<Tried> {
    try_entries(db, LEADER, 0, entries).unwrap()
}

/// Which requests of an entry passed.
fn passes(entry: &Tried) -> Vec<bool> {
    let passes = |fate: &Fate| match fate {
        Fate::Passed(_) => true,
        Fate::Refused(_) => false,
    };
    entry.fates.0.iter().map(passes).collect()
}

fn etag(db: &MetaDb, key: &str) -> Option<String> {
    db.object("b", key, false).unwrap().map(|meta| meta.etag)
}

/// The database is after a trial what it was before, and takes the next transaction.
#[test]
fn a_trial_leaves_the_database_as_it_was() {
    let db = MetaDb::open_memory().unwrap();
    let entries = tried(&db, vec![vec![put("a"), put("b")], vec![delete("a")]]);
    assert_eq!(entries.len(), 2);
    assert_eq!(etag(&db, "a"), None);
    assert_eq!(etag(&db, "b"), None);
    assert!(db.conn.is_autocommit(), "the transaction is over");
    assert_eq!(db.leader_time().unwrap(), 0);
}

/// Two writes of one object in one entry would have the same version. The database takes the first, so the second is not
/// logged, and what stands behind it is.
#[test]
fn what_the_database_does_not_take_is_not_logged() {
    let db = MetaDb::open_memory().unwrap();
    let mut entries = tried(&db, vec![vec![put("a"), put("a"), put("c")]]);
    let entry = entries.pop().unwrap();
    assert_eq!(passes(&entry), [true, false, true]);
    assert_eq!(entry.passed, [put("a"), put("c")]);

    let written = |key: &str| RaftResponse::Written {
        version: 1,
        etag: key.into(),
        last_modified: 100,
        size: 0,
    };
    let answers = entry
        .fates
        .answers(vec![Ok(written("a")), Ok(written("c"))]);
    assert_eq!(answers.len(), 3);
    assert_eq!(answers[0].as_ref().unwrap(), &written("a"));
    assert!(matches!(answers[1], Ok(RaftResponse::Error(_))));
    assert_eq!(answers[2].as_ref().unwrap(), &written("c"));
}

/// An entry of which each request is refused is no entry, and each of them has an answer. A request that was logged and got
/// no answer never reads as refused.
#[test]
fn every_request_of_an_entry_has_an_answer() {
    let db = MetaDb::open_memory().unwrap();
    let mut entries = tried(&db, vec![vec![put("a"), put("b")]]);
    let fates = entries.pop().unwrap().fates;
    let answers = fates.answers(vec![Err(ProposeError::NotLeader(None))]);
    assert!(matches!(answers[0], Err(ProposeError::NotLeader(None))));
    assert!(answers[1].as_ref().unwrap_err().may_have_applied());
}

/// The entries are tried one behind the other, and come to the same when they apply.
#[test]
fn an_entry_comes_to_what_its_trial_said() {
    let db = MetaDb::open_memory().unwrap();
    let entries = vec![
        vec![put("a"), delete("b")],
        // it deletes what the entry before it wrote
        vec![delete("a"), put("b")],
        vec![delete("a")],
    ];
    let trial = tried(&db, entries.clone());
    for ((requests, entry), index) in entries.iter().zip(&trial).zip(1..) {
        for (request, fate) in requests.iter().zip(&entry.fates.0) {
            let tx = db.conn.unchecked_transaction().unwrap();
            let answer =
                MetaDb::apply_logged(&tx, index, Some(LEADER), request, &db.checker).unwrap();
            tx.commit().unwrap();
            match fate {
                Fate::Passed(outcome) => assert_eq!(*outcome, outcome_of(&answer), "{answer:?}"),
                Fate::Refused(why) => panic!("{request:?} was refused: {why:?}"),
            }
        }
    }
    assert_eq!(etag(&db, "a"), None);
    assert_eq!(etag(&db, "b").as_deref(), Some("b"));
}

/// What a request came to does not depend on the number of its entry, and on everything else.
#[test]
fn an_outcome_is_the_same_in_the_next_entry() {
    let written = |version, etag: &str| RaftResponse::Written {
        version,
        etag: etag.into(),
        last_modified: 1,
        size: 2,
    };
    assert_eq!(outcome_of(&written(7, "a")), outcome_of(&written(8, "a")));
    let others = [
        written(7, "b"),
        RaftResponse::PreconditionFailed,
        RaftResponse::Deleted { existed: true },
        RaftResponse::Deleted { existed: false },
    ];
    let mut outcomes: Vec<_> = others.iter().map(outcome_of).collect();
    outcomes.push(outcome_of(&written(7, "a")));
    outcomes.sort_unstable();
    outcomes.dedup();
    assert_eq!(outcomes.len(), 5);
}

/// The log has five entries, and the leader's copy none of them. What passes on an old state may fail on the real one, so
/// there is no trial.
#[test]
fn a_copy_that_is_behind_the_log_tries_no_entry() {
    let db = MetaDb::open_memory().unwrap();
    let behind = try_entries(&db, LEADER, 5, vec![vec![put("a")]]);
    assert!(matches!(
        behind.map(|entries| entries.len()),
        Err(DryRunError::CopyIsBehind { .. })
    ));
}

/// A rule of the database is the fault of the request. A full disk or a file that cannot be read is not, so no request is
/// refused for it.
#[test]
fn a_broken_disk_is_not_the_fault_of_a_request() {
    let sqlite = |code: i32| {
        MetaError::Sql(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(code),
            None,
        ))
    };
    use rusqlite::ffi::{
        SQLITE_BUSY, SQLITE_CONSTRAINT_PRIMARYKEY, SQLITE_CONSTRAINT_TRIGGER, SQLITE_CORRUPT,
        SQLITE_ERROR, SQLITE_FULL, SQLITE_IOERR, SQLITE_MISMATCH, SQLITE_NOMEM, SQLITE_TOOBIG,
    };
    let of_the_request = [
        sqlite(SQLITE_CONSTRAINT_PRIMARYKEY),
        sqlite(SQLITE_CONSTRAINT_TRIGGER),
        sqlite(SQLITE_MISMATCH),
        sqlite(SQLITE_TOOBIG),
        sqlite(SQLITE_ERROR),
        MetaError::Sql(rusqlite::Error::QueryReturnedNoRows),
        MetaError::Encoding("a row".into()),
    ];
    for why in &of_the_request {
        assert!(
            matches!(failure_of(why), ApplyFailure::Rule(_)),
            "{why:?} is refused"
        );
    }
    let of_the_server = [
        sqlite(SQLITE_FULL),
        sqlite(SQLITE_IOERR),
        sqlite(SQLITE_CORRUPT),
        sqlite(SQLITE_NOMEM),
        sqlite(SQLITE_BUSY),
        MetaError::Unread("no connection".into()),
    ];
    for why in &of_the_server {
        assert!(
            matches!(failure_of(why), ApplyFailure::Store(_)),
            "{why:?} is the server's"
        );
    }
}

/// A trial that panics comes back, and the thread goes on.
#[test]
fn a_panic_ends_the_trial_and_not_the_process() {
    let over = OnThisThread.contain(|| -> u8 { panic!("a trial (test)") });
    assert_eq!(over, Err(Panicked));
    assert_eq!(OnThisThread.contain(|| 7), Ok(7));
}
