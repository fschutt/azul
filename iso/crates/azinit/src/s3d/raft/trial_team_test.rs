//! A team that is read during a trial stays in the memory of the server when the rows are taken back. It may answer about the
//! log it was read from, and about no other one.

use azlin_metasafety::dryrun::Scratch;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::{LogIndex, MemberId};
use azlin_registry::RegistryStore;

use super::{outcome_of, Numbered, Trial};
use crate::s3d::meta::db::MetaDb;
use crate::s3d::meta::registry::bed_tests::{opened_by, Opened, NOW};
use crate::s3d::meta::registry::SqlRegistry;

const LEADER: u64 = 1;
const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);
const BOB: MemberId = MemberId::from_bytes([0xb; 16]);

/// The owner writes the file `key`. Whether he may is looked up in the team when the request applies.
fn writes(opened: &Opened, key: &str) -> RaftRequest {
    opened.writes(key, NOW)
}

/// The rows of `opened` and a file of the owner go through a trial, which is taken back.
fn tried_and_taken_back(db: &MetaDb, opened: &Opened) {
    let mut trial = Trial {
        tx: db.conn.unchecked_transaction().unwrap(),
        applied: LogIndex::new(0),
        leader: LEADER,
        checker: &db.checker,
    };
    trial.savepoint().unwrap();
    SqlRegistry::new(&trial.tx).commit(&opened.rows).unwrap();
    let request = writes(opened, "in the trial");
    let said = trial.try_apply(&Numbered { index: 1, request }).unwrap();
    assert_ne!(said, outcome_of(&RaftResponse::RightGone), "he may");
    trial.rollback_to_savepoint().unwrap();
    drop(trial);
    assert!(!is_there(db, "in the trial"));
    let kept = db.checker.teams().at(&opened.mark);
    assert!(kept.is_some(), "the team of the trial is in the memory");
}

fn applies(db: &MetaDb, index: u64, request: &RaftRequest) -> RaftResponse {
    let tx = db.conn.unchecked_transaction().unwrap();
    let answer = MetaDb::apply_logged(&tx, index, Some(LEADER), request, &db.checker).unwrap();
    tx.commit().unwrap();
    answer
}

fn is_there(db: &MetaDb, key: &str) -> bool {
    db.object("b", key, false).unwrap().is_some()
}

/// Anna's account was tried and never written. Then she has none, although the server still has her team in memory. When Bob
/// opens the account, he is its owner and she is a stranger.
#[test]
fn a_team_of_a_trial_answers_about_no_other_log() {
    let db = MetaDb::open_memory().unwrap();
    let (anna, bob) = (opened_by(ANNA), opened_by(BOB));
    assert_eq!(anna.owner.who.account, bob.owner.who.account);
    tried_and_taken_back(&db, &anna);

    let hers = applies(&db, 2, &writes(&anna, "before"));
    assert_eq!(hers, RaftResponse::RightGone);

    SqlRegistry::new(&db.conn).commit(&bob.rows).unwrap();
    let his = applies(&db, 3, &writes(&bob, "his"));
    assert_ne!(his, RaftResponse::RightGone);
    assert!(is_there(&db, "his"), "{his:?}");
    let hers = applies(&db, 4, &writes(&anna, "hers"));
    assert_eq!(hers, RaftResponse::RightGone);
    assert!(!is_there(&db, "before") && !is_there(&db, "hers"));
}

/// The entry comes into the log after its trial, as nearly every one does. The team in memory is the right one then.
#[test]
fn a_team_of_a_trial_is_used_again_for_the_same_log() {
    let db = MetaDb::open_memory().unwrap();
    let anna = opened_by(ANNA);
    tried_and_taken_back(&db, &anna);
    let of_the_trial = db.checker.teams().at(&anna.mark).unwrap();

    SqlRegistry::new(&db.conn).commit(&anna.rows).unwrap();
    applies(&db, 2, &writes(&anna, "hers"));
    assert!(is_there(&db, "hers"));
    let now = db.checker.teams().at(&anna.mark).unwrap();
    assert!(std::sync::Arc::ptr_eq(&of_the_trial, &now));
}
