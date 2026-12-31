//! The scripted database's faults: a statement that fails, a transport that fails, an answer
//! lost after the write landed - each at the n-th statement with a given start, so a route's
//! test can fail exactly the write it is about (the first statement after a payment, the insert
//! of a month, the new end of an account).

use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, Stmt};

use crate::tests::{ready, service_on, Fail, Scripted};

fn client(db: Scripted) -> Client<Scripted> {
    Client::new(db, "http://127.0.0.1:1", None)
}

#[test]
fn the_nth_statement_with_the_prefix_fails_and_the_others_go_through() {
    let db = Scripted::new(vec![]).fail_at("update checkouts", 2);
    let probe = db.probe();
    let c = client(db);
    assert!(ready(c.execute("update checkouts set a = 1", args![])).is_ok());
    assert!(ready(c.execute("select 1", args![])).is_ok());
    let failed = ready(c.execute("update checkouts set a = 2", args![]));
    assert!(matches!(failed, Err(HranaError::Stmt(..))), "{failed:?}");
    assert!(
        ready(c.execute("update checkouts set a = 3", args![])).is_ok(),
        "only the second"
    );
    assert_eq!(
        probe.applied(),
        vec![
            "update checkouts set a = 1",
            "select 1",
            "update checkouts set a = 3"
        ]
    );
}

#[test]
fn a_failing_step_of_a_transaction_applies_none_of_it_and_runs_no_step_after_it() {
    let db = Scripted::new(vec![]).fail_at("insert into issued_months", 1);
    let probe = db.probe();
    let c = client(db);
    let stmts = [
        Stmt::new("update checkouts set paid = paid + 1", args![]),
        Stmt::new("insert into issued_months(family) values(?)", args!["f_x"]),
        Stmt::new("insert into webhooks(id) values('claim')", args![]),
    ];
    let failed = ready(c.transaction(&stmts));
    assert!(
        matches!(&failed, Err(HranaError::Stmt(_, sql)) if sql.starts_with("insert into issued_months")),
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
            .any(|s| s.starts_with("insert into issued_months")),
        "{seen:?}"
    );
    assert!(
        !seen.iter().any(|s| s.starts_with("insert into webhooks")),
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
    let db = Scripted::new(vec![]).fail_at("insert into issued_months", 1);
    let probe = db.probe();
    let c = client(db);
    let stmts = [
        Stmt::new("update checkouts set paid = paid + 1", args![]),
        Stmt::new("insert into issued_months(family) values(?)", args!["f_x"]),
    ];
    assert!(ready(c.execute_many(&stmts)).is_err());
    assert_eq!(
        probe.applied(),
        vec!["update checkouts set paid = paid + 1"]
    );
}

#[test]
fn a_lost_answer_writes_and_the_caller_hears_a_transport_error() {
    let db = Scripted::new(vec![]).fail_with("update paid_accounts", 1, Fail::LostAnswer);
    let probe = db.probe();
    let c = client(db);
    let lost = ready(c.transaction(&[
        Stmt::new("update paid_accounts set statement = ?", args!["h1"]),
        Stmt::new("insert into webhooks(id) values('refresh')", args![]),
    ]));
    assert!(matches!(lost, Err(HranaError::Transport(_))), "{lost:?}");
    assert_eq!(
        probe.applied(),
        vec![
            "update paid_accounts set statement = ?",
            "insert into webhooks(id) values('refresh')"
        ],
        "the commit landed"
    );
    assert!(ready(c.execute("update paid_accounts set statement = ?", args!["h2"])).is_ok());
}

#[test]
fn a_transport_failure_writes_nothing_of_its_request() {
    let db = Scripted::new(vec![]).fail_with("update checkouts", 1, Fail::Transport);
    let probe = db.probe();
    let c = client(db);
    let failed = ready(c.execute_many(&[
        Stmt::new("select 1", args![]),
        Stmt::new("update checkouts set period_until = 1", args![]),
    ]));
    assert!(
        matches!(failed, Err(HranaError::Transport(_))),
        "{failed:?}"
    );
    assert!(probe.applied().is_empty(), "{:?}", probe.applied());
}

#[test]
fn a_server_on_the_scripted_database_meets_its_faults() {
    let svc = service_on(Scripted::new(vec![]).fail_at("update checkouts", 1));
    let failed = ready(svc.db.execute("update checkouts set a = 1", args![]));
    assert!(matches!(failed, Err(HranaError::Stmt(..))), "{failed:?}");
    assert!(ready(svc.db.execute("update checkouts set a = 1", args![])).is_ok());
}

/// K6 (TESTREVIEW27): a commit whose answer was lost landed, and the caller cannot tell it from
/// one never sent (both are transport errors). So both are an unknown outcome, never a refusal: a
/// compensation (a reserved number given back, a webhook forgotten) runs only after a refusal, which a
/// statement the database rejected is.
#[test]
fn a_lost_answer_is_an_unknown_outcome() {
    use azlin_proto::outcome::Outcome;
    let db = Scripted::new(vec![]).fail_with("update paid_accounts", 1, Fail::LostAnswer);
    let probe = db.probe();
    let c = client(db);
    let lost = Outcome::of(ready(c.transaction(&[Stmt::new(
        "update paid_accounts set statement = ?",
        args!["h1"],
    )])));
    assert_eq!(
        probe.applied(),
        vec!["update paid_accounts set statement = ?"],
        "setup: the commit landed (the fault fired)"
    );
    assert!(
        matches!(lost, Outcome::Unknown(HranaError::Transport(_))),
        "K6: a lost answer reads as {lost:?}"
    );
    assert!(!lost.may_compensate(), "K6: a landed commit may be undone");
    // a statement the database refused: surely nothing written, a compensation may run
    let db = Scripted::new(vec![]).fail_at("update paid_accounts", 1);
    let probe = db.probe();
    let c = client(db);
    let refused = Outcome::of(ready(c.transaction(&[Stmt::new(
        "update paid_accounts set statement = ?",
        args!["h1"],
    )])));
    assert!(probe.applied().is_empty(), "setup: nothing written");
    assert!(refused.may_compensate(), "{refused:?}");
}
