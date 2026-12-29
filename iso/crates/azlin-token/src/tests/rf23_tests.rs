//! The building blocks of RF23 (one transaction per fact, ARCH28-AR1-2): `Tx::merge`,
//! `update_node_with` and the transaction prefix of `Once::commit`, on the SQLite stand-in that
//! runs Turso's SQL. The conversions that use them have their own tests beside the code.

use azlin_contract::IdempotentScope;
use azlin_proto::args;
use azlin_proto::control::rows;
use azlin_proto::hrana::{Check, Stmt, Tx};
use azlin_proto::rowsig::{self, NodeWrite};
use serde_json::json;

use crate::drives::pending_tests::T;
use crate::grant_tests::{keyed, KEY};
use crate::idempotent::{Committed, Guard, Kept, Once};
use crate::races_sqlite_tests::{master, one};
use crate::sqlite_db::{sqlite_service, Sqlite};
use crate::tests::{post, ready};

/// Who signs the rows here, and whose signature they carry.
fn signer(master: &azlin_proto::master::MasterKey) -> rowsig::Signer<'_> {
    rowsig::Signer {
        master,
        counts: std::slice::from_ref(master),
    }
}

/// Node 1 of block 1, at version 5, signed.
fn node_one(db: &Sqlite) {
    db.exec("insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9000', 'bk', 2, 1, 'local', 1)");
    db.exec("insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at, version) values(1, 1, 0, 'n1', 'sign1', 'box1', '10.0.0.1:7000', 'http://10.0.0.1:9000', 100, 5)");
    db.sign_rows();
}

fn desired(db: &Sqlite) -> Option<String> {
    one(db, "select desired_release from nodes where id = 1")
}

/// `update_node_with` signs the row at the next version and writes it together with the
/// transaction it is given - and with nothing of it when a check of that transaction does not
/// hold, which it says (the conditional clear of a rollout, the lease of a node replace).
#[test]
fn rf23_update_node_with_writes_the_node_with_its_transaction_or_nothing() {
    let (svc, db) = sqlite_service();
    node_one(&db);
    let m = master();
    // alone: signed at max(now, version + 1)
    let set = |n: &mut azlin_proto::control::Node| n.desired_release = Some("v2".into());
    let w = ready(rowsig::update_node_with(
        &svc.db,
        signer(&m),
        1,
        T,
        &Tx::new(),
        set,
    ))
    .expect("written");
    let NodeWrite::Written(n) = w else {
        panic!("written, not {w:?}")
    };
    assert_eq!(n.desired_release.as_deref(), Some("v2"));
    assert_eq!(desired(&db), Some("v2".into()));
    assert_eq!(
        one(&db, "select version from nodes where id = 1"),
        Some(T.to_string())
    );
    let read = ready(svc.db.query("select * from nodes where id = 1", vec![])).expect("the row");
    let row = read.first().expect("a row");
    assert!(
        rowsig::node_signed(
            std::slice::from_ref(&m),
            &rows::row_node(row),
            &rows::row_sig(row)
        ),
        "the row verifies at its new version"
    );
    // a check of the transaction that does not hold: nothing written, and the reason said
    let mut with = Tx::new();
    with.push(Stmt::new(
        "insert into lockdown_log(drive, at, action, authorized_by) values('d_x', 1, 'cleared', 'ctl')",
        vec![],
    ))
    .check(
        Check::Exists(
            "select 1 from nodes where id = 1 and desired_release = ?".into(),
            args!["v9"],
        ),
        "the row no longer names v9",
    );
    let clear = |n: &mut azlin_proto::control::Node| n.desired_release = None;
    let refused = ready(rowsig::update_node_with(
        &svc.db,
        signer(&m),
        1,
        T + 10,
        &with,
        clear,
    ))
    .unwrap();
    assert!(
        matches!(&refused, NodeWrite::Refused(why) if why == "the row no longer names v9"),
        "{refused:?}"
    );
    assert_eq!(desired(&db), Some("v2".into()), "the row stays as it was");
    assert_eq!(
        db.count("from lockdown_log"),
        0,
        "and so does the transaction's write"
    );
    // the same transaction while the check holds: both written
    let mut with = Tx::new();
    with.push(Stmt::new(
        "insert into lockdown_log(drive, at, action, authorized_by) values('d_x', 1, 'cleared', 'ctl')",
        vec![],
    ))
    .check(
        Check::Exists(
            "select 1 from nodes where id = 1 and desired_release = ?".into(),
            args!["v2"],
        ),
        "the row no longer names v2",
    );
    let done = ready(rowsig::update_node_with(
        &svc.db,
        signer(&m),
        1,
        T + 10,
        &with,
        clear,
    ))
    .unwrap();
    assert!(matches!(done, NodeWrite::Written(_)), "{done:?}");
    assert_eq!(desired(&db), None);
    assert_eq!(db.count("from lockdown_log"), 1);
    // no such node
    let none = ready(rowsig::update_node_with(
        &svc.db,
        signer(&m),
        99,
        T,
        &Tx::new(),
        clear,
    ))
    .unwrap();
    assert!(matches!(none, NodeWrite::NoNode), "{none:?}");
}

/// A writer that changes the node between the read and the write makes the compare-and-swap
/// lose: the row is read again and changed again, at the version after the other writer's.
#[test]
fn rf23_update_node_with_reads_again_when_another_writer_came_between() {
    let (svc, db) = sqlite_service();
    node_one(&db);
    let m = master();
    // the other writer is one of ours: its row carries our signature too
    let rows = ready(svc.db.query("select * from nodes where id = 1", vec![])).unwrap();
    let mut other = azlin_proto::control::rows::row_node(rows.first().unwrap());
    other.name = "renamed".into();
    let sig = m.sign_row(&rowsig::node_msg(&other, 6));
    db.interleave(
        "update nodes set block_id",
        &format!("update nodes set version = 6, name = 'renamed', sig = '{sig}' where id = 1"),
    );
    let set = |n: &mut azlin_proto::control::Node| n.desired_release = Some("v3".into());
    let w = ready(rowsig::update_node_with(
        &svc.db,
        signer(&m),
        1,
        1,
        &Tx::new(),
        set,
    ))
    .unwrap();
    db.assert_spent();
    let NodeWrite::Written(n) = w else {
        panic!("written, not {w:?}")
    };
    assert_eq!(
        n.name, "renamed",
        "the retry changed the row the other writer left"
    );
    assert_eq!(
        one(&db, "select version from nodes where id = 1"),
        Some("7".into())
    );
    assert_eq!(desired(&db), Some("v3".into()));
}

/// `Once::commit` takes a transaction as its prefix: a check of it that does not hold writes
/// nothing - not its statements, not the request's kept answer - and says so; one that holds is
/// written with the answer, and the rows given back are those of the prefix's writes.
#[test]
fn rf23_once_commit_takes_a_transaction_prefix_whose_check_refuses_it_whole() {
    let (svc, db) = sqlite_service();
    db.exec("create table claimed(id integer primary key)");
    let kept = Kept::Answer {
        status: 201,
        body: json!({"ok": true}),
    };
    let once = |caller: &str| {
        let req = keyed(post("/v1/x", "{}"), KEY);
        Once::of(&req, IdempotentScope::AddMember, caller).expect("a key")
    };
    let prefix = || {
        let mut before = Tx::new();
        before
            .check(
                Check::Exists("select 1 from claimed where id = 1".into(), vec![]),
                "nothing to claim",
            )
            .push(Stmt::new("insert into claimed(id) values(2)", vec![]));
        before
    };
    // the claim is not there: refused whole
    let refused = ready(once("family:f_1").commit(&svc, prefix(), Guard::Always, vec![], &kept, T));
    assert!(matches!(refused, Ok(Committed::GuardFailed)), "refused");
    assert_eq!(db.count("from claimed"), 0, "the prefix wrote nothing");
    assert_eq!(db.count("from idempotent_answers"), 0, "no answer was kept");
    // the claim is there: the prefix and the answer together
    db.exec("insert into claimed(id) values(1)");
    let written = ready(once("family:f_1").commit(&svc, prefix(), Guard::Always, vec![], &kept, T));
    match written {
        Ok(Committed::Written(rows)) => assert_eq!(rows.len(), 1, "one row set per write"),
        _ => panic!("written"),
    }
    assert_eq!(db.count("from claimed"), 2);
    assert_eq!(db.count("from idempotent_answers"), 1);
    // a list of statements is a prefix with no check, as before
    let listed = vec![Stmt::new("insert into claimed(id) values(3)", vec![])];
    let written = ready(once("family:f_2").commit(&svc, listed, Guard::Always, vec![], &kept, T));
    assert!(matches!(written, Ok(Committed::Written(_))));
    assert_eq!(db.count("from claimed"), 3);
}
