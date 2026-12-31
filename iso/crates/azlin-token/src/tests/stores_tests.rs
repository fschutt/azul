//! The token server's three handles (ARCH29 9.12.3, unit U3a): a list of statements of different tables goes each to the handle of its table, in the order given and
//! independently; a deployment that names the databases is complete or says which one is missing.

use super::sqlite_db::sqlite_service;
use super::*;
use crate::tests::ready;
use azlin_proto::dbs::{Dbs, Handle, Mode};
use azlin_proto::hrana::Stmt;
use azlin_proto::q::Db;

/// `Stores::execute_routed` sends each statement to the handle of its table: none is foreign anywhere, and the answers come back in the order of the statements.
#[test]
fn arch31_4p_a_mixed_list_goes_each_statement_to_its_own_handle_in_order() {
    let (svc, db) = sqlite_service();
    db.exec("insert into pages(id, block_id, kind, message, sent_at) values(1, 1, 'k', 'm', 1)");
    db.exec("insert into checkouts(id, tier, method, months, amount_cents, created_at) values('c1', 't', 'm', 1, 1, 1)");
    let list = [
        Stmt::new("delete from checkouts where id = 'c1'", vec![]),
        Stmt::new("delete from paid_accounts where period_until = -1", vec![]),
        Stmt::new("delete from pages where id = 1", vec![]),
    ];
    let answers = ready(svc.dbs.execute_routed(&list)).expect("each group runs");
    let changed: Vec<u64> = answers.iter().map(|r| r.affected_rows).collect();
    assert_eq!(
        changed,
        [1, 0, 1],
        "the answers are in the order of the statements"
    );
    for h in svc.dbs.all() {
        let counts = h.counts();
        assert_eq!(
            counts.foreign,
            0,
            "{}: a statement went to the wrong handle: {:?}",
            h.db().name(),
            counts.first
        );
        assert_eq!(
            counts.seen,
            1,
            "{}: one statement of the three is its own",
            h.db().name()
        );
    }
}

/// A statement that fails does not stop the statements of another database (`execute_many` runs each independently): the failing group's error is the answer, and the
/// others ran.
#[test]
fn arch31_4p_a_failing_group_does_not_stop_the_other_databases() {
    let (svc, db) = sqlite_service();
    db.exec("insert into checkouts(id, tier, method, months, amount_cents, created_at) values('c1', 't', 'm', 1, 1, 1)");
    let list = [
        Stmt::new(
            "delete from pages where id = 1 and no_such_column = 1",
            vec![],
        ),
        Stmt::new("delete from checkouts where id = 'c1'", vec![]),
    ];
    let failed =
        ready(svc.dbs.execute_routed(&list)).expect_err("the control database's statement fails");
    assert!(
        failed.is_schema_gap(),
        "a column the table lacks is a schema gap: {failed}"
    );
    assert_eq!(
        db.count("from checkouts where id = 'c1'"),
        0,
        "the biz statement ran all the same"
    );
}

/// The three from a set of handles: all of them, or the first that is missing.
#[test]
fn arch31_4p_stores_from_a_set_name_the_database_that_is_missing() {
    let (svc, _db) = sqlite_service();
    let client = svc.dbs.ctl.client().clone();
    let complete = Dbs::new()
        .with(Handle::new(Db::Ctl, client.clone(), Mode::Refuse))
        .with(Handle::new(Db::Accounts, client.clone(), Mode::Refuse))
        .with(Handle::new(Db::Biz, client.clone(), Mode::Refuse));
    let stores = Stores::from_dbs(&complete).expect("the token server's three");
    assert_eq!(stores.biz.mode(), Mode::Refuse);
    let without_biz = Dbs::new()
        .with(Handle::new(Db::Ctl, client.clone(), Mode::Refuse))
        .with(Handle::new(Db::Accounts, client, Mode::Refuse));
    assert_eq!(Stores::from_dbs(&without_biz).err(), Some(Db::Biz));
    // `ops` is nobody's here: a set that holds it too is no better a token server
    let with_ops = complete.clone().with(Handle::new(
        Db::Ops,
        svc.dbs.ctl.client().clone(),
        Mode::Refuse,
    ));
    assert_eq!(
        Stores::from_dbs(&with_ops).map(|s| s.all().len()).ok(),
        Some(3)
    );
}
