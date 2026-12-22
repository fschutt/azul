//! The scripted database's faults: a statement that fails, a transport that fails, an answer
//! lost after the write landed - each at the n-th statement with a given start, so a route's
//! test can fail exactly the write it is about (the first statement after a rotation, the
//! family insert of a claim, the period update of a redemption).

use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, Stmt};

use crate::tests::{ready, service_on, Fail, Scripted};

fn client(db: Scripted) -> Client<Scripted> {
    Client::new(db, "http://127.0.0.1:1", None)
}

#[test]
fn the_nth_statement_with_the_prefix_fails_and_the_others_go_through() {
    let db = Scripted::new(vec![]).fail_at("update drives", 2);
    let probe = db.probe();
    let c = client(db);
    assert!(ready(c.execute("update drives set a = 1", args![])).is_ok());
    assert!(ready(c.execute("select 1", args![])).is_ok());
    let failed = ready(c.execute("update drives set a = 2", args![]));
    assert!(matches!(failed, Err(HranaError::Stmt(..))), "{failed:?}");
    assert!(
        ready(c.execute("update drives set a = 3", args![])).is_ok(),
        "only the second"
    );
    assert_eq!(
        probe.applied(),
        vec![
            "update drives set a = 1",
            "select 1",
            "update drives set a = 3"
        ]
    );
}

#[test]
fn a_failing_step_of_a_transaction_applies_none_of_it_and_runs_no_step_after_it() {
    let db = Scripted::new(vec![]).fail_at("insert into drive_tokens", 1);
    let probe = db.probe();
    let c = client(db);
    let stmts = [
        Stmt::new("update drive_claims set claims = claims + 1", args![]),
        Stmt::new("insert into drive_tokens(family) values(?)", args!["f_x"]),
        Stmt::new("insert into drive_log(action) values('claim')", args![]),
    ];
    let failed = ready(c.transaction(&stmts));
    assert!(
        matches!(&failed, Err(HranaError::Stmt(_, sql)) if sql.starts_with("insert into drive_tokens")),
        "{failed:?}"
    );
    assert!(
        probe.applied().is_empty(),
        "rolled back: {:?}",
        probe.applied()
    );
    let seen = probe.seen();
    assert!(
        seen.iter()
            .any(|s| s.starts_with("insert into drive_tokens")),
        "{seen:?}"
    );
    assert!(
        !seen.iter().any(|s| s.starts_with("insert into drive_log")),
        "{seen:?}"
    );
    let sent = probe.sent();
    assert!(
        sent.iter().any(|s| s["args"][0]["value"] == "f_x"),
        "the refused statement was sent with its arguments: {sent:?}"
    );
}

#[test]
fn without_a_transaction_the_statements_before_the_failure_stay_written() {
    let db = Scripted::new(vec![]).fail_at("insert into drive_tokens", 1);
    let probe = db.probe();
    let c = client(db);
    let stmts = [
        Stmt::new("update drive_claims set claims = claims + 1", args![]),
        Stmt::new("insert into drive_tokens(family) values(?)", args!["f_x"]),
    ];
    assert!(ready(c.execute_many(&stmts)).is_err());
    assert_eq!(
        probe.applied(),
        vec!["update drive_claims set claims = claims + 1"]
    );
}

#[test]
fn a_lost_answer_writes_and_the_caller_hears_a_transport_error() {
    let db = Scripted::new(vec![]).fail_with("update drive_tokens", 1, Fail::LostAnswer);
    let probe = db.probe();
    let c = client(db);
    let lost = ready(c.transaction(&[
        Stmt::new("update drive_tokens set current_hash = ?", args!["h1"]),
        Stmt::new("insert into drive_log(action) values('refresh')", args![]),
    ]));
    assert!(matches!(lost, Err(HranaError::Transport(_))), "{lost:?}");
    assert_eq!(
        probe.applied(),
        vec![
            "update drive_tokens set current_hash = ?",
            "insert into drive_log(action) values('refresh')"
        ],
        "the commit landed"
    );
    assert!(ready(c.execute("update drive_tokens set current_hash = ?", args!["h2"])).is_ok());
}

#[test]
fn a_transport_failure_writes_nothing_of_its_request() {
    let db = Scripted::new(vec![]).fail_with("update drives", 1, Fail::Transport);
    let probe = db.probe();
    let c = client(db);
    let failed = ready(c.execute_many(&[
        Stmt::new("select 1", args![]),
        Stmt::new("update drives set period_until = 1", args![]),
    ]));
    assert!(
        matches!(failed, Err(HranaError::Transport(_))),
        "{failed:?}"
    );
    assert!(probe.applied().is_empty(), "{:?}", probe.applied());
}

#[test]
fn a_server_on_the_scripted_database_meets_its_faults() {
    let svc = service_on(Scripted::new(vec![]).fail_at("update drives", 1));
    let failed = ready(svc.db.execute("update drives set a = 1", args![]));
    assert!(matches!(failed, Err(HranaError::Stmt(..))), "{failed:?}");
    assert!(ready(svc.db.execute("update drives set a = 1", args![])).is_ok());
}

/// K6 (TESTREVIEW27): a commit whose answer was lost landed, and the caller cannot tell it from
/// one never sent (both are transport errors). So both are an unknown outcome, never a refusal: a
/// compensation (a pool drive given back, a webhook forgotten) runs only after a refusal, which a
/// statement the database rejected is.
#[test]
fn a_lost_answer_is_an_unknown_outcome() {
    use azlin_proto::outcome::Outcome;
    let db = Scripted::new(vec![]).fail_with("update drive_tokens", 1, Fail::LostAnswer);
    let probe = db.probe();
    let c = client(db);
    let lost = Outcome::of(ready(c.transaction(&[Stmt::new(
        "update drive_tokens set current_hash = ?",
        args!["h1"],
    )])));
    assert_eq!(
        probe.applied(),
        vec!["update drive_tokens set current_hash = ?"],
        "setup: the commit landed (the fault fired)"
    );
    assert!(
        matches!(lost, Outcome::Unknown(HranaError::Transport(_))),
        "K6: a lost answer reads as {lost:?}"
    );
    assert!(!lost.may_compensate(), "K6: a landed commit may be undone");
    // a statement the database refused: surely nothing written, a compensation may run
    let db = Scripted::new(vec![]).fail_at("update drive_tokens", 1);
    let probe = db.probe();
    let c = client(db);
    let refused = Outcome::of(ready(c.transaction(&[Stmt::new(
        "update drive_tokens set current_hash = ?",
        args!["h1"],
    )])));
    assert!(probe.applied().is_empty(), "setup: nothing written");
    assert!(refused.may_compensate(), "{refused:?}");
}
