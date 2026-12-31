//! ARCH27 RF5, Turso write discipline: a write that depends on what was read holds only together
//! with it. A compare-and-set and the checks of a transaction (`hrana::Tx`) run here against the
//! local stand-in's SQLite, which runs Hrana's batches as Turso does; two writers are interleaved
//! by hand between one's read and its write.

use azlin_proto::args;
use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::hrana::{Check, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::rowsig;

use super::super::operation::{OpKind, Operation};
use super::*;

fn master() -> MasterKey {
    MasterKey::new(0, [3; 32])
}

fn vars() -> [(&'static str, String); 1] {
    [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())]
}

/// `f` with a stand-in database (control.sql not applied) and a trial environment's keychain.
fn with_db<F, Fut>(f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars(), f);
}

async fn exec(ctl: &Ctl, sql: &str) {
    ctl.client.execute(sql, vec![]).await.unwrap();
}

async fn count(ctl: &Ctl, table: &str) -> i64 {
    let rows = ctl
        .client
        .query(&format!("select count(*) as n from {table}"), vec![])
        .await
        .unwrap();
    rows.first().map(|r| r.i64("n")).unwrap()
}

/// Writer A reads a row, writer B changes it, A writes what it planned from its read: A's
/// compare-and-set changes no row, and nothing else of A's transaction is written either (its
/// log line before the compare-and-set included). Planned again from the row as it is now, A's
/// transaction commits whole.
#[test]
fn rf5_a_cas_whose_row_changed_since_its_read_writes_nothing_of_its_transaction() {
    with_db(|ctl| async move {
        exec(
            &ctl,
            "create table t (id integer primary key, v integer not null, note text)",
        )
        .await;
        exec(&ctl, "create table log (what text not null)").await;
        exec(&ctl, "insert into t(id, v, note) values(1, 1, 'first')").await;
        let read = |ctl: &Ctl| {
            let c = ctl.client.clone();
            async move {
                let rows = c
                    .query("select v from t where id = 1", vec![])
                    .await
                    .unwrap();
                rows.first().unwrap().i64("v")
            }
        };
        let plan = |seen: i64| {
            let mut tx = Tx::new();
            tx.push(Stmt::new("insert into log(what) values('a')", vec![]));
            tx.cas(
                Stmt::new(
                    "update t set v = ?, note = 'a' where id = 1 and v = ?",
                    args![seen + 1, seen],
                ),
                "t changed",
            );
            tx
        };
        // A reads version 1
        let seen = read(&ctl).await;
        assert_eq!(seen, 1);
        // B changes the row meanwhile
        exec(
            &ctl,
            "update t set v = 2, note = 'b' where id = 1 and v = 1",
        )
        .await;
        // A's write from its read
        match ctl.client.commit(&plan(seen)).await {
            Err(TxError::Refused(why)) => assert_eq!(why, "t changed"),
            other => panic!("A's stale write must be refused: {other:?}"),
        }
        assert_eq!(count(&ctl, "log").await, 0, "nothing of A's transaction");
        let note = ctl
            .client
            .query("select note from t where id = 1", vec![])
            .await
            .unwrap();
        assert_eq!(note.first().unwrap().str("note"), "b", "B's change stands");
        // A again, from the row as it is now
        let seen = read(&ctl).await;
        let rows = ctl.client.commit(&plan(seen)).await.unwrap();
        assert_eq!(
            rows.len(),
            2,
            "the rows of its two statements, none of its check"
        );
        assert_eq!(rows[1].affected_rows, 1);
        assert_eq!(count(&ctl, "log").await, 1);
        let after = ctl
            .client
            .query("select v, note from t where id = 1", vec![])
            .await
            .unwrap();
        let after = after.first().unwrap();
        assert_eq!((after.i64("v"), after.str("note")), (3, "a".to_string()));
    });
}

/// A check that does not hold rolls back the writes before it in its transaction; one that holds
/// lets them through; a check whose query fails is the database's error, not a refusal.
#[test]
fn rf5_a_check_rolls_back_the_writes_before_it_and_a_failing_query_is_no_refusal() {
    with_db(|ctl| async move {
        exec(
            &ctl,
            "create table t (id integer primary key, state text not null)",
        )
        .await;
        exec(&ctl, "create table log (what text not null)").await;
        exec(&ctl, "insert into t(id, state) values(1, 'open')").await;
        let tx = |check: Check| {
            let mut tx = Tx::new();
            tx.push(Stmt::new("insert into log(what) values('x')", vec![]));
            tx.check(check, "the precondition");
            tx.push(Stmt::new(
                "update t set state = 'done' where id = 1",
                vec![],
            ));
            tx
        };
        let open = || {
            (
                "select 1 from t where id = ? and state = 'open'".to_string(),
                args![1i64],
            )
        };
        // absent while it is there: refused, nothing written
        let (q, a) = open();
        match ctl.client.commit(&tx(Check::Absent(q, a))).await {
            Err(TxError::Refused(why)) => assert_eq!(why, "the precondition"),
            other => panic!("{other:?}"),
        }
        assert_eq!(count(&ctl, "log").await, 0);
        // exists while it is there: written
        let (q, a) = open();
        ctl.client.commit(&tx(Check::Exists(q, a))).await.unwrap();
        assert_eq!(count(&ctl, "log").await, 1);
        // now it is gone: the same check refuses
        let (q, a) = open();
        let again = ctl.client.commit(&tx(Check::Exists(q, a))).await;
        assert!(matches!(again, Err(TxError::Refused(_))), "{again:?}");
        assert_eq!(count(&ctl, "log").await, 1);
        // a check whose query does not run is a failure the caller sees as such
        let broken = Check::Exists("select 1 from no_such_table".into(), vec![]);
        match ctl.client.commit(&tx(broken)).await {
            Err(e @ TxError::Failed(_)) => assert!(!e.may_have_applied(), "{e}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(count(&ctl, "log").await, 1);
    });
}

/// A compare-and-set's check reads the rows its own statement changed, not an earlier one's: an
/// update that matched nothing after one that changed a row is refused.
#[test]
fn rf5_the_changed_check_reads_the_statement_right_before_it() {
    with_db(|ctl| async move {
        exec(
            &ctl,
            "create table t (id integer primary key, v integer not null)",
        )
        .await;
        exec(&ctl, "insert into t(id, v) values(1, 1), (2, 1)").await;
        let mut tx = Tx::new();
        tx.cas(
            Stmt::new("update t set v = 2 where id = 1", vec![]),
            "first",
        );
        tx.cas(
            Stmt::new("update t set v = 2 where id = 2 and v = 9", vec![]),
            "second",
        );
        match ctl.client.commit(&tx).await {
            Err(TxError::Refused(why)) => assert_eq!(why, "second"),
            other => panic!("{other:?}"),
        }
        let v = ctl
            .client
            .query("select v from t where id = 1", vec![])
            .await
            .unwrap();
        assert_eq!(
            v.first().unwrap().i64("v"),
            1,
            "the first update rolled back too"
        );
    });
}

/// The bucket of drive `d-x` on block `b1`, in a database with control.sql applied.
async fn bucket(ctl: &Ctl) {
    ctl.apply_schema().await.unwrap();
    let (block, _) = ctl
        .block_create("b1", "http://b1.test", 2, 1, "local")
        .await
        .unwrap();
    ctl.bucket_create(
        "d-x",
        &block,
        azlin_proto::units::ByteSize::gib(1),
        false,
        azlin_proto::units::Days::new(14),
    )
    .await
    .unwrap();
}

/// ARCH27 K1-1: an operator's freeze (`bucket set --read-only true`) is lifted by the operator
/// alone. The token server's paid path lifts the unpaid hold only; before the holds, it wrote the
/// row writable and the frozen bucket took writes again. When the operator lifts the freeze, the
/// unpaid hold that is still there keeps the bucket read-only.
#[test]
fn k1_1_an_operators_freeze_survives_the_customers_payment() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let m = master();
        // the drive is unpaid: the token server's tick holds it
        rowsig::update_bucket(&ctl.client, &m, "d-x", |_, h| h.hold(ReadOnlyWhy::Unpaid))
            .await
            .unwrap();
        // the operator freezes it
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        // the customer pays: the paid path (blind.rs, payments.rs) lifts its own hold
        rowsig::update_bucket(&ctl.client, &m, "d-x", |_, h| h.lift(ReadOnlyWhy::Unpaid))
            .await
            .unwrap();
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert!(row.bucket.read_only, "the operator's freeze holds: {row:?}");
        assert_eq!(row.bucket.read_only_reason, ReadOnlyWhy::Operator);
        assert!(!row.holds.has(ReadOnlyWhy::Unpaid), "{row:?}");
        // the row the nodes verify says so, signed
        let found = ctl
            .client
            .query("select * from buckets where name = 'd-x'", vec![])
            .await
            .unwrap();
        let sig = azlin_proto::control::rows::row_sig(found.first().unwrap());
        let msg = rowsig::bucket_msg(&row.bucket, row.version);
        let held = std::slice::from_ref(&m);
        assert!(
            rowsig::signed_by_any(held, &msg, sig.sig.as_deref()),
            "{sig:?}"
        );
        // unpaid again, then the operator lifts the freeze: the unpaid hold keeps it read-only
        rowsig::update_bucket(&ctl.client, &m, "d-x", |_, h| h.hold(ReadOnlyWhy::Unpaid))
            .await
            .unwrap();
        ctl.bucket_set("d-x", Some(false), None, None, None)
            .await
            .unwrap();
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (row.bucket.read_only, row.bucket.read_only_reason),
            (true, ReadOnlyWhy::Unpaid),
            "{row:?}"
        );
    });
}

/// A bucket compare-and-set read before another writer's change is refused, re-read and
/// written over the other's change, which stays: neither change is lost.
#[test]
fn rf5_two_bucket_writers_at_once_keep_both_changes() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let m = master();
        // writer A has read the row and planned its change
        let seen = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        let (_, stale) = seen.change(&m, |b, _| b.lockdown_until = Some(99)).unwrap();
        // writer B changes the row meanwhile
        ctl.bucket_set(
            "d-x",
            None,
            None,
            Some(azlin_proto::units::ByteSize::gib(5)),
            None,
        )
        .await
        .unwrap();
        let mut tx = Tx::new();
        tx.cas(stale, "bucket changed");
        let refused = ctl.client.commit(&tx).await;
        assert!(matches!(refused, Err(TxError::Refused(_))), "{refused:?}");
        // A through update_bucket: read again, written over B's change
        let written =
            rowsig::update_bucket(&ctl.client, &m, "d-x", |b, _| b.lockdown_until = Some(99))
                .await
                .unwrap();
        assert!(written);
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.bucket.quota_bytes,
            azlin_proto::units::ByteSize::new(5 << 30),
            "B's change stands"
        );
        assert_eq!(row.bucket.lockdown_until, Some(99), "A's too");
        assert_eq!(row.version, seen.version + 2);
    });
}

/// `update_bucket_with`: the bucket changes only together with the transaction's own statements
/// and while its checks hold; a check that does not hold leaves both as they were.
#[test]
fn rf5_a_bucket_change_with_a_check_that_does_not_hold_writes_nothing() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let m = master();
        exec(&ctl, "create table side (what text not null)").await;
        let mut with = Tx::new();
        with.push(Stmt::new("insert into side(what) values('x')", vec![]));
        with.check(
            Check::Exists(
                "select 1 from buckets where name = ? and ban_until is not null".into(),
                args!["d-x"],
            ),
            "not banned",
        );
        let w = rowsig::update_bucket_with(&ctl.client, &m, "d-x", &with, |b, _| {
            b.deleted_at = Some(1)
        })
        .await
        .unwrap();
        assert!(
            matches!(w, rowsig::BucketWrite::Refused(ref why) if why == "not banned"),
            "{w:?}"
        );
        assert_eq!(count(&ctl, "side").await, 0);
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.bucket.deleted_at, None, "the bucket is as it was");
    });
}

/// Drive `d_x` of bucket `d-x` (made by [`bucket`]).
async fn drive(ctl: &Ctl) {
    exec(
        ctl,
        "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) values('d_x', 'd-x', 1, 'personal', 1, 1)",
    )
    .await;
}

/// ARCH27 K3-1, on Turso's SQL: an unban whose bucket row fails (a fault injected by a trigger)
/// writes nothing, so the drive is still banned, `azctl drives unban` runs again, and that run
/// brings the bucket the end of the grace marked deleted back. Before, the drive's ban was
/// cleared first; the run again was refused ("not banned") and the leader purged the bucket.
#[test]
fn k3_1_an_unban_that_failed_midway_runs_again_and_brings_the_bucket_back() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        drive(&ctl).await;
        let m = master();
        let until = 1_000;
        let ban = azlin_token::ban::ban_drive(
            &ctl.client,
            &m,
            "d_x",
            "d-x",
            "spam",
            until,
            "op",
            azlin_proto::units::UnixSecs::<azlin_proto::units::DbClock>::new(900),
            &[],
        );
        ban.await.unwrap();
        // the tick marked the bucket deleted at the grace's end
        rowsig::update_bucket(&ctl.client, &m, "d-x", |b, _| b.deleted_at = Some(until))
            .await
            .unwrap();
        exec(
            &ctl,
            "create trigger k3_1_fault before update on buckets begin select raise(abort, 'injected: the bucket write failed'); end",
        )
        .await;
        let failed = azlin_token::ban::unban_drive(&ctl.client, &m, "d_x", "d-x", "op", 1_100)
            .await
            .expect_err("the injected fault fires");
        assert!(failed.to_string().contains("injected"), "{failed}");
        let banned = ctl
            .client
            .query("select ban_until from drives where id = 'd_x'", vec![])
            .await
            .unwrap();
        assert_eq!(
            banned.first().unwrap().opt_i64("ban_until"),
            Some(until),
            "nothing of the unban was written: the drive is still banned"
        );
        exec(&ctl, "drop trigger k3_1_fault").await;
        azlin_token::ban::unban_drive(&ctl.client, &m, "d_x", "d-x", "op", 1_200)
            .await
            .unwrap();
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.bucket.deleted_at, None,
            "back before the leader purges it"
        );
        assert_eq!(row.bucket.ban_until, None);
        let lifted = ctl
            .client
            .query("select ban_until from drives where id = 'd_x'", vec![])
            .await
            .unwrap();
        assert_eq!(lifted.first().unwrap().opt_i64("ban_until"), None);
    });
}

/// ARCH27 K3-2, on Turso's SQL: a long-lived key made between the ban's read of the keys and its
/// transaction is revoked with the others - the ban is planned again - and a ban whose bucket row
/// fails writes nothing at all.
#[test]
fn k3_2_a_ban_is_whole_or_nothing_and_revokes_every_key() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        drive(&ctl).await;
        let m = master();
        exec(
            &ctl,
            "create trigger k3_2_fault before update on buckets begin select raise(abort, 'injected: the bucket write failed'); end",
        )
        .await;
        let failed = azlin_token::ban::ban_drive(
            &ctl.client,
            &m,
            "d_x",
            "d-x",
            "spam",
            5_000,
            "op",
            azlin_proto::units::UnixSecs::<azlin_proto::units::DbClock>::new(900),
            &[],
        )
        .await
        .expect_err("the injected fault fires");
        assert!(failed.to_string().contains("injected"), "{failed}");
        let drive_row = ctl
            .client
            .query("select ban_until from drives where id = 'd_x'", vec![])
            .await
            .unwrap();
        assert_eq!(
            drive_row.first().unwrap().opt_i64("ban_until"),
            None,
            "no half ban"
        );
        assert_eq!(count(&ctl, "revocations").await, 0);
        exec(&ctl, "drop trigger k3_2_fault").await;
        // the ban's revocations, planned from the keys as read; a key made after that read
        // refuses the transaction (the ban plans again), never outlives it
        exec(
            &ctl,
            "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AZKFIRST', 'd-x', 'S', 'rw', 1, 99999999999)",
        )
        .await;
        let mut tx = Tx::new();
        let planned = rowsig::revoke_keys_in(
            &ctl.client,
            &m,
            "bucket = ?",
            args!["d-x"],
            900,
            &mut tx,
            "keys changed",
        )
        .await
        .unwrap();
        assert_eq!(planned, 1);
        exec(
            &ctl,
            "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AZKLATE', 'd-x', 'S', 'rw', 1, 99999999999)",
        )
        .await;
        let late = ctl.client.commit(&tx).await;
        assert!(
            matches!(late, Err(TxError::Refused(ref why)) if why == "keys changed"),
            "{late:?}"
        );
        // the ban itself, run now: both keys revoked
        azlin_token::ban::ban_drive(
            &ctl.client,
            &m,
            "d_x",
            "d-x",
            "spam",
            5_000,
            "op",
            azlin_proto::units::UnixSecs::<azlin_proto::units::DbClock>::new(900),
            &[],
        )
        .await
        .unwrap();
        let left = ctl
            .client
            .query(
                "select id from access_keys where bucket = 'd-x' and revoked_at is null",
                vec![],
            )
            .await
            .unwrap();
        assert!(left.is_empty(), "every key revoked: {:?}", left.rows);
        assert_eq!(count(&ctl, "access_keys").await, 2);
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.bucket.ban_until, Some(5_000));
    });
}

/// RF5's leases: one holder at a time; a second run is refused while the first holds it, takes
/// it once the first released it, and takes a crashed run's once its time is up. The end of a
/// lease is the database's clock's (REVIEW28 P1-4): no instant is passed, and a run that
/// crashed is planted as it leaves its lease - ended by the database's own clock.
#[test]
fn rf5_a_lease_has_one_holder_until_it_is_released_or_ends() {
    use azlin_proto::lease::{self, Taken};
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let db = &ctl.client;
        let db_now = || async {
            let rows = db
                .query("select cast(strftime('%s','now') as integer) as t", vec![])
                .await
                .unwrap();
            rows.first().map(|r| r.i64("t")).unwrap()
        };
        let first = match lease::take(db, "bucket-move:d-x", "run-1", 600)
            .await
            .unwrap()
        {
            Taken::Ours(l) => l,
            other => panic!("{other:?}"),
        };
        // a second run is refused while the first holds it, and told until when - on the
        // database's clock, 600 s from the moment it was taken
        let before = db_now().await;
        match lease::take(db, "bucket-move:d-x", "run-2", 600)
            .await
            .unwrap()
        {
            Taken::Held { holder, until } => {
                assert_eq!(holder, "run-1");
                assert!(
                    (before + 590..=before + 610).contains(&until),
                    "until {until}, the database's clock {before}"
                );
            }
            other => panic!("{other:?}"),
        }
        // the holder renews and stays the holder; a check of its own holds, a stranger's not
        assert!(first.renew(db, 600).await.unwrap());
        let mut tx = Tx::new();
        tx.check(first.held(), "held");
        db.commit(&tx).await.unwrap();
        first.release(db).await.unwrap();
        let run2 = match lease::take(db, "bucket-move:d-x", "run-2", 600)
            .await
            .unwrap()
        {
            Taken::Ours(l) => l,
            other => panic!("{other:?}"),
        };
        // a taken lease is stamped by the database: taken now, 600 s long
        let stamps = db
            .query(
                "select taken_at, until from leases where name = 'bucket-move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        let (taken_at, until) = stamps
            .first()
            .map(|r| (r.i64("taken_at"), r.i64("until")))
            .unwrap();
        assert_eq!(until - taken_at, 600);
        assert!((taken_at - db_now().await).abs() <= 2, "{taken_at}");
        // TESTREVIEW27 rf5_tests.rs:583: the checks below are of run-2's lease, the one that
        // crashed (run-1's was released before, so its refusal proved nothing about an end)
        let commits = |check: azlin_proto::hrana::Check| async move {
            let mut tx = Tx::new();
            tx.check(check, "held");
            db.commit(&tx).await
        };
        // run-2 crashed with its lease running: it holds, and run-3 is refused
        assert!(commits(run2.held()).await.is_ok(), "held while it runs");
        let early = lease::take(db, "bucket-move:d-x", "run-3", 600)
            .await
            .unwrap();
        assert!(matches!(early, Taken::Held { .. }), "{early:?}");
        // its time is up on the database's clock: its writes are refused though no one took the
        // lease over yet
        db.execute(
            "update leases set until = cast(strftime('%s','now') as integer) - 1 where name = 'bucket-move:d-x'",
            vec![],
        )
        .await
        .unwrap();
        assert!(
            matches!(commits(run2.held()).await, Err(TxError::Refused(_))),
            "an ended lease no one took over yet still refuses its writes"
        );
        // run-3 takes it once it ended
        let late = lease::take(db, "bucket-move:d-x", "run-3", 600)
            .await
            .unwrap();
        assert!(matches!(late, Taken::Ours(_)), "{late:?}");
        // the crashed run's writes under its lease are refused now, and its renewal fails
        assert!(matches!(
            commits(run2.held()).await,
            Err(TxError::Refused(_))
        ));
        assert!(!run2.renew(db, 600).await.unwrap(), "run-2 renews no more");
    });
}

/// ARCH27 K2-8: a second `bucket move` of a bucket whose move another run holds is refused
/// before it reads or changes anything.
#[test]
fn k2_8_a_second_move_of_one_bucket_is_refused() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let held = Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .expect("the first run's lease");
        let second = super::super::fleet::bucket_move(&ctl, "d-x", "b2", false, true).await;
        let e = second.expect_err("refused");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        held.end().await;
    });
}

/// TESTREVIEW27 (guards_sqlite_tests.rs:420; the node-replace lease fleet.rs:1663 added had no
/// test): one replace per old node at a time. While another run holds `node-replace:<old>`, a
/// second replace is refused before it reads the provider, removes, rekeys or provisions
/// anything - the old node's row stays. Modelled on k2_8's bucket move.
#[test]
fn k2_8_a_second_replace_of_one_node_is_refused() {
    use azlin_proto::node_toml::{Dev, Ports};
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        ctl.node_add(
            &block,
            &key,
            0,
            "n1",
            "10.0.0.1:7000",
            "http://n1.test",
            None,
            None,
            Some("a token".into()),
            Ports::default(),
            Vec::new(),
            None,
            Dev::default(),
        )
        .await
        .unwrap();
        let held = Operation::begin(&ctl, OpKind::NodeReplace, "n1")
            .await
            .expect("the first run's lease");
        let cfg = super::super::config::CtlConfig::default();
        let api = super::super::providers::Api::new(cfg.clone(), "trial".into(), false);
        let second = super::super::fleet::replace(
            &cfg,
            "trial",
            &ctl,
            &api,
            "n1",
            "a-new-server",
            None,
            None,
            Vec::new(),
            None,
            false,
            false,
            false,
            true,
        )
        .await;
        let e = second.expect_err("refused");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        assert_eq!(count(&ctl, "nodes").await, 1, "the old node stays");
        held.end().await;
    });
}

/// TESTREVIEW27 (fleet.rs:3428): an operator's freeze set while a move ran survives the move's
/// switch - the switch re-reads the row and changes its block alone.
#[test]
fn an_operators_freeze_set_during_a_move_survives_its_switch() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let (b2, _) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        // the move read the row before the operator froze it: the switch is what the move writes
        // - fleet's own `switch_row` through `bucket_change_with`, as `bucket_move` calls it -
        // never the row the move read (TESTREVIEW27 rf5_tests.rs:687: the test wrote its own
        // closure, and the read before the freeze went unused)
        let before = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert!(!before.bucket.read_only);
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        let to = b2.id;
        let w = ctl
            .bucket_change_with("d-x", &Tx::new(), |b, _| {
                super::super::fleet::switch_row(b, to)
            })
            .await
            .unwrap();
        assert!(matches!(w, rowsig::BucketWrite::Written { .. }), "{w:?}");
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.bucket.block_id, b2.id, "switched");
        assert_eq!(
            (row.bucket.read_only, row.bucket.read_only_reason),
            (true, ReadOnlyWhy::Operator),
            "the freeze survives the switch"
        );
        // the row as the move read it, switched, would have undone the freeze: what the switch
        // must never write
        let mut stale = before.bucket.clone();
        super::super::fleet::switch_row(&mut stale, to);
        assert_ne!(
            (stale.read_only, stale.read_only_reason),
            (row.bucket.read_only, row.bucket.read_only_reason),
            "the read before the freeze differs from the row: the test proves the re-read"
        );
    });
}

/// TESTREVIEW27 control.rs:1351 (a_trimmed_lesser_hold_is_not_believed): the holds column is
/// unsigned bookkeeping. A database writer trims `operator,unpaid` to `operator` - the signed
/// state still adds up - and the operator's lift then signed an unpaid bucket writable. The lift
/// keeps the unpaid hold the drive's status calls for: the row stays read-only, for being unpaid.
/// A paid drive's bucket is lifted (the positive control).
#[test]
fn a_trimmed_lesser_hold_is_not_believed() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let master = master();
        drive_of(&ctl, &master, "d_x", "d-x", "read_only", 1).await;
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        // the token server's unpaid hold beside the operator's freeze
        rowsig::update_bucket(&ctl.client, &master, "d-x", |_, holds| {
            holds.hold(ReadOnlyWhy::Unpaid)
        })
        .await
        .unwrap();
        let row = || async {
            rowsig::read_bucket(&ctl.client, "d-x")
                .await
                .unwrap()
                .unwrap()
        };
        assert!(
            row().await.holds.has(ReadOnlyWhy::Unpaid),
            "setup: held unpaid"
        );
        // a database writer trims the lesser hold
        exec(
            &ctl,
            "update buckets set read_only_holds = 'operator' where name = 'd-x'",
        )
        .await;
        assert!(
            !row().await.holds.has(ReadOnlyWhy::Unpaid),
            "setup: trimmed"
        );
        ctl.bucket_set("d-x", Some(false), None, None, None)
            .await
            .unwrap();
        let after = row().await;
        assert_eq!(
            (after.bucket.read_only, after.bucket.read_only_reason),
            (true, ReadOnlyWhy::Unpaid),
            "the lift signed an unpaid bucket writable"
        );
        // paid: the operator's lift leaves nothing holding it
        exec(&ctl, "delete from drives where id = 'd_x'").await;
        drive_of(&ctl, &master, "d_x", "d-x", "active", 1).await;
        rowsig::update_bucket(&ctl.client, &master, "d-x", |_, holds| {
            holds.lift(ReadOnlyWhy::Unpaid)
        })
        .await
        .unwrap();
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        ctl.bucket_set("d-x", Some(false), None, None, None)
            .await
            .unwrap();
        assert!(
            !row().await.bucket.read_only,
            "a paid drive's bucket is lifted"
        );
    });
}

/// A drive row `id` on block 1 of the test database, raw (a row from before the MACs).
async fn raw_drive(ctl: &Ctl, id: &str, bucket: &str, status: &str, period_until: i64) {
    exec(
        ctl,
        &format!("insert into drives(id, bucket, block_id, tier, quota_bytes, created_at, status, period_until) values('{id}', '{bucket}', 1, '1TB', 1, 1, '{status}', {period_until})"),
    )
    .await;
}

/// The same row as the token server writes it: with the MAC of `master`, at version 1.
async fn drive_of(
    ctl: &Ctl,
    master: &MasterKey,
    id: &str,
    bucket: &str,
    status: &str,
    period_until: i64,
) {
    raw_drive(ctl, id, bucket, status, period_until).await;
    let rows = ctl
        .client
        .query(&format!("select * from drives where id = '{id}'"), vec![])
        .await
        .unwrap();
    let fields = rowsig::DriveRow::of(&rows.first().unwrap()).unwrap().fields;
    let mac = rowsig::row_mac(master, &rowsig::drive_msg(&fields, 1));
    exec(
        ctl,
        &format!("update drives set version = 1, mac = '{mac}' where id = '{id}'"),
    )
    .await;
}

/// Takes the knob away that requires the MACs, as a writer of the database can. The first cluster of
/// a new database sets it.
async fn delete_the_knob(ctl: &Ctl) {
    let key = rowsig::DRIVE_MAC_REQUIRED_KEY;
    exec(ctl, &format!("delete from node_config where key = '{key}'")).await;
}

/// `d_x`'s row as the database holds it.
async fn drive_row(ctl: &Ctl) -> rowsig::DriveRow {
    let rows = ctl
        .client
        .query("select * from drives where id = 'd_x'", vec![])
        .await
        .unwrap();
    rowsig::DriveRow::of(&rows.first().unwrap()).unwrap()
}

/// WO-1: `secrets anchor` (a signing run) checks the MACs of the drives' entitlement. A row
/// without one is somebody else's and stays as it is; once every drive row carries a valid MAC the
/// run sets the rollout's knob: from then on a drive row without one is refused by the token
/// server. A run that finds a row a writer changed after it was MAC'd leaves it as it is - never
/// MACs it again, which would make the forgery genuine - and does not set the knob.
#[test]
fn wo_1_signing_macs_the_drive_rows_and_then_requires_them() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        delete_the_knob(&ctl).await;
        let m = master();
        let held = vec![m.clone()];
        drive_of(&ctl, &m, "d_x", "d-x", "active", 9_000_000_000).await;
        raw_drive(&ctl, "d_y", "d-y", "read_only", 1).await;
        let required = || async {
            rowsig::drive_mac_required(&ctl.client, rowsig::DriveMacs::knob_only(&held))
                .await
                .unwrap()
        };
        assert!(!required().await, "not required before the run");
        // somebody wrote d_y without a MAC: no run vouches for it, and the knob waits
        let out = ctl.sign_rows(&held, &m).await.unwrap();
        assert_eq!(out.token_rows.adopted, 0, "{out:?}");
        assert!(!out.token_rows.drives_ready, "{out:?}");
        assert!(!required().await, "one row still carries no MAC");
        exec(&ctl, "delete from drives where id = 'd_y'").await;
        drive_of(&ctl, &m, "d_y", "d-y", "read_only", 1).await;
        let out = ctl.sign_rows(&held, &m).await.unwrap();
        assert!(out.token_rows.drives_ready, "{out:?}");
        assert!(
            required().await,
            "every drive row carries its MAC: required now"
        );
        let row = drive_row(&ctl).await;
        assert_eq!(
            (row.version, row.trust(&held)),
            (1, rowsig::DriveTrust::Signed)
        );
        // a writer changes the period after the MAC; the knob is taken off to see the next run set it (a writer deletes the
        // row as easily, which is why the token server holds its own requirement outside the database, `DriveMacs`,
        // X-DELTA-SCHEMA-MONEY2-1: azctl reads the knob's row alone and a deleted row is "not required" to it)
        exec(&ctl, "update drives set period_until = 1 where id = 'd_x'").await;
        delete_the_knob(&ctl).await;
        let out = ctl.sign_rows(&held, &m).await.unwrap();
        assert_eq!(
            (
                out.token_rows.drives,
                out.token_rows.drives_left,
                out.token_rows.drives_ready
            ),
            (1, 1, false),
            "{out:?}"
        );
        assert!(
            !required().await,
            "a run that finds a changed row requires nothing"
        );
        let row = drive_row(&ctl).await;
        assert_eq!(
            row.trust(&held),
            rowsig::DriveTrust::Forged,
            "the changed row is left as the writer left it"
        );
    });
}

/// WO-1: a new master (a rotation) MACs the drives again: every row that a held master vouched for
/// verifies under the new one alone afterwards.
#[test]
fn wo_1_a_rotation_macs_the_drive_rows_again() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let old = master();
        drive_of(&ctl, &old, "d_x", "d-x", "active", 9_000_000_000).await;
        let next = MasterKey::new(1, [4; 32]);
        let held = vec![next.clone(), old.clone()];
        let out = ctl.sign_rows(&held, &next).await.unwrap();
        assert_eq!(out.token_rows.drives, 1, "{out:?}");
        let row = drive_row(&ctl).await;
        assert_eq!(
            (row.version, row.trust(std::slice::from_ref(&next))),
            (1, rowsig::DriveTrust::Signed),
            "the new generation vouches for it, at the same version"
        );
    });
}

/// WO-1: the operator's lift of a bucket's freeze keeps the unpaid hold the drive's status calls
/// for - and the status is read as its MAC vouches for it. A writer who made an unpaid drive
/// `active` (with a far period) would have the lift sign its bucket writable; a record that does
/// not verify is no payment, so the bucket stays read-only for being unpaid. A drive paid as the
/// server writes it is lifted (the control).
#[test]
fn wo_1_the_operators_lift_keeps_the_unpaid_hold_when_the_drives_record_was_changed() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let m = master();
        drive_of(&ctl, &m, "d_x", "d-x", "read_only", 1).await;
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        rowsig::update_bucket(&ctl.client, &m, "d-x", |_, holds| {
            holds.hold(ReadOnlyWhy::Unpaid)
        })
        .await
        .unwrap();
        let row = || async {
            rowsig::read_bucket(&ctl.client, "d-x")
                .await
                .unwrap()
                .unwrap()
        };
        // a writer makes the drive look paid
        exec(
            &ctl,
            "update drives set status = 'active', period_until = 9000000000 where id = 'd_x'",
        )
        .await;
        ctl.bucket_set("d-x", Some(false), None, None, None)
            .await
            .unwrap();
        let after = row().await;
        assert_eq!(
            (after.bucket.read_only, after.bucket.read_only_reason),
            (true, ReadOnlyWhy::Unpaid),
            "a record nobody vouches for is no payment"
        );
        // paid as the server writes it: the drive's row MAC'd with the status and the period
        let mut paid = drive_row(&ctl).await.fields;
        paid.status = "active".into();
        paid.period_until = Some(azlin_proto::units::UnixSecs::new(9_000_000_000));
        let mac = rowsig::row_mac(&m, &rowsig::drive_msg(&paid, 2));
        exec(
            &ctl,
            &format!("update drives set version = 2, mac = '{mac}' where id = 'd_x'"),
        )
        .await;
        rowsig::update_bucket(&ctl.client, &m, "d-x", |_, holds| {
            holds.lift(ReadOnlyWhy::Unpaid)
        })
        .await
        .unwrap();
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        ctl.bucket_set("d-x", Some(false), None, None, None)
            .await
            .unwrap();
        assert!(
            !row().await.bucket.read_only,
            "a paid drive's bucket is lifted"
        );
    });
}

/// WO-1: the archive's steps (an export, a check, the release that drops the live copy, an import)
/// are decided from the drive's facts, and the facts are read as the MAC vouches for them: a
/// drive record a writer changed (a paid drive made `archived`, say) is refused, not acted on.
#[test]
fn wo_1_the_archive_s_facts_are_refused_for_a_record_a_writer_changed() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let m = master();
        drive_of(&ctl, &m, "d_x", "d-x", "active", 9_000_000_000).await;
        let facts = super::super::archive::facts(&ctl, "d_x").await.unwrap();
        assert_eq!(facts.status, "active", "the control");
        exec(
            &ctl,
            "update drives set status = 'archived' where id = 'd_x'",
        )
        .await;
        let refused = super::super::archive::facts(&ctl, "d_x")
            .await
            .expect_err("a changed record");
        assert!(
            refused.to_string().contains("does not verify"),
            "{refused:#}"
        );
    });
}

/// ARCH27 C04, ARCH28 Q38 (X-AR2-A3): does Turso refuse the verbs a token does not hold? The write
/// authority matrix grants the nodes all four verbs on `restore_requests` today because the node's
/// code only reads and updates it and nobody has seen a narrower grant ENFORCED; `authority::C04_RUN`
/// stays `false` until this has run against a trial database and said so. It needs the owner's
/// Turso account, so it is ignored (a row of iso/scripts/ignored-tests.tsv) and run by hand:
///
/// ```text
/// AZLIN_C04_TURSO_ORG=<org> AZLIN_C04_TURSO_DB=<trial database> \
/// AZLIN_C04_TURSO_URL=<its libsql/https url> AZLIN_C04_TURSO_API_TOKEN=<platform token> \
///   cargo test -p azctl --features dev --lib -- --ignored c04_ --nocapture
/// ```
///
/// It makes two tables, `c04_probe` and `c04_other`, mints tokens through the Platform API with the
/// body shape of `authority::node_permissions` (`fine_grained_permissions`), and asks: a token with
/// `data_read` and `data_update` on `c04_probe` reads and updates it and is REFUSED an insert, a delete,
/// an upsert (`insert .. on conflict do update` is an add and an update) and a read of `c04_other`; and
/// a token with all four verbs overwrites any row of `c04_probe` (the grant is per table and verb, never
/// per row or column, which is why a row a reader decides with is signed). When all of it holds, set
/// `authority::C04_RUN = true` with this output in the commit; when Turso lets the insert through, the
/// matrix is documentation, not protection, and the constant stays.
#[test]
#[ignore = "needs the owner's Turso trial database (AZLIN_C04_TURSO_ORG, _DB, _URL, _API_TOKEN)"]
fn c04_turso_refuses_the_verbs_a_token_does_not_hold() {
    use azlin_proto::authority::Verb;
    use serde_json::json;
    let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set: see the doc"));
    let (org, db, url, api) = (
        var("AZLIN_C04_TURSO_ORG"),
        var("AZLIN_C04_TURSO_DB"),
        var("AZLIN_C04_TURSO_URL"),
        var("AZLIN_C04_TURSO_API_TOKEN"),
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    rt.block_on(async {
        let http = azinit::util::http::build_client(std::time::Duration::from_secs(30));
        let mint = |body: serde_json::Value| {
            let (http, org, db, api) = (http.clone(), org.clone(), db.clone(), api.clone());
            async move {
                let u = format!("https://api.turso.tech/v1/organizations/{org}/databases/{db}/auth/tokens?expiration=1h");
                let r = http
                    .post(u)
                    .bearer_auth(api)
                    .json(&body)
                    .send()
                    .await
                    .expect("the Platform API answers");
                let v: serde_json::Value = azinit::util::http::json_capped(r, 1 << 20)
                    .await
                    .expect("a JSON answer");
                v["jwt"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| panic!("no jwt in {v}"))
            }
        };
        let perms = |verbs: Verb| {
            json!({"fine_grained_permissions": [{"t": ["c04_probe"], "a": verbs.actions()}]})
        };
        // the full token makes the tables
        let admin = control_client(&url, Some(mint(json!({})).await));
        for sql in [
            "drop table if exists c04_probe",
            "drop table if exists c04_other",
            "create table c04_probe(k integer primary key, v text)",
            "create table c04_other(k integer primary key, v text)",
            "insert into c04_probe values(1, 'a')",
            "insert into c04_other values(1, 'a')",
        ] {
            admin.execute(sql, vec![]).await.expect(sql);
        }
        // read and update: what the node role would hold on restore_requests once C04_RUN is set
        let narrow = control_client(
            &url,
            Some(mint(perms(Verb::READ.with(Verb::UPDATE))).await),
        );
        let seen = narrow
            .query("select v from c04_probe where k = 1", vec![])
            .await
            .expect("a token with data_read reads");
        assert_eq!(seen.first().map(|r| r.str("v")), Some("a".to_string()));
        narrow
            .execute("update c04_probe set v = 'b' where k = 1", vec![])
            .await
            .expect("a token with data_update updates");
        let added = narrow
            .execute("insert into c04_probe values(2, 'x')", vec![])
            .await;
        let deleted = narrow
            .execute("delete from c04_probe where k = 1", vec![])
            .await;
        let upserted = narrow
            .execute(
                "insert into c04_probe(k, v) values(1, 'c') on conflict(k) do update set v = excluded.v",
                vec![],
            )
            .await;
        let other = narrow.query("select v from c04_other", vec![]).await;
        println!("C04 insert with read+update: {added:?}");
        println!("C04 delete with read+update: {deleted:?}");
        println!("C04 upsert with read+update: {upserted:?}");
        println!("C04 read of another table:   {other:?}");
        assert!(added.is_err(), "Turso let a token without data_add insert: C04_RUN stays false");
        assert!(deleted.is_err(), "Turso let a token without data_delete delete: C04_RUN stays false");
        assert!(upserted.is_err(), "Turso let a token without data_add upsert: an upsert is ADD+UPDATE");
        assert!(other.is_err(), "Turso let a token read a table it holds no verb on");
        // all four verbs on a table is every row of it, never one row
        let wide = control_client(&url, Some(mint(perms(Verb::ALL)).await));
        wide.execute("update c04_probe set v = 'forged' where k = 1", vec![])
            .await
            .expect("a token with all four verbs overwrites any row of the table");
        for sql in ["drop table c04_probe", "drop table c04_other"] {
            admin.execute(sql, vec![]).await.expect(sql);
        }
    });
}

/// ARCH27 K2-9: a token-master generation is written once - a second writer of the same
/// generation (a second rotation) is refused, and no generation is changed or deleted.
#[test]
fn k2_9_a_master_generation_is_written_once() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let insert = "insert into master_generations(gen, pubkey, vouched_by, vouch, activated_at, created_at) values(1, 'A', 0, 'v', 1, 1)";
        exec(&ctl, insert).await;
        let again = ctl
            .client
            .execute(
                "insert into master_generations(gen, pubkey, vouched_by, vouch, activated_at, created_at) values(1, 'B', 0, 'v', 2, 2)",
                vec![],
            )
            .await;
        assert!(
            again.is_err(),
            "the second rotation's generation is refused"
        );
        for sql in [
            "update master_generations set pubkey = 'B' where gen = 1",
            "delete from master_generations where gen = 1",
        ] {
            let r = ctl.client.execute(sql, vec![]).await;
            assert!(r.is_err(), "{sql}: refused");
        }
        let kept = ctl
            .client
            .query(
                "select pubkey from master_generations where gen = 1",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(kept.first().unwrap().str("pubkey"), "A");
    });
}

/// TESTREVIEW27 (fleet.rs:2881): `bucket move --finish` deletes only an old copy on another block
/// than the one the bucket's row names: a knob whose "old" block is the row's own block (a move
/// that never switched, or a row moved back) finishes nothing and deletes nothing.
#[test]
fn finish_never_deletes_on_the_block_the_row_names() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        let (b2, _) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        let value = azlin_proto::control::bucket_move_value(row.bucket.block_id, 1, b2.id);
        ctl.node_config_set("bucket_move:d-x", &value)
            .await
            .unwrap();
        let finish = super::super::fleet::bucket_move(&ctl, "d-x", "b2", true, true).await;
        let e = finish.expect_err("nothing to finish");
        assert!(format!("{e:#}").contains("no finished move"), "{e:#}");
        let knob = ctl
            .client
            .query(
                "select value from node_config where key = 'bucket_move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(knob.len(), 1, "the knob stays: nothing was finished");
        let held = ctl
            .client
            .query(
                "select 1 from leases where name = 'bucket-move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert!(held.is_empty(), "the run gave its lease back");
    });
}

/// A stand-in S3 endpoint for a block: it records each request (method and path with its
/// query) and answers a listing with `keys` (at most `max-keys` of them), a DeleteObjects with a
/// `Deleted` entry per key it removed (or an `Error` per key, see [`Mock::refuse_deletes`]), an upload
/// that is started, asked for and ended, or 500 to every listing when `lists` is false and to
/// everything else.
struct MockS3 {
    url: String,
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    keys: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

type Hook = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// When a stand-in runs its [`Mock::hook`].
enum When {
    /// At the first request that is not a listing.
    FirstOther,
    /// At the first DeleteObjects.
    FirstDelete,
}

/// How a stand-in block behaves beyond the plain one.
#[derive(Default)]
struct Mock {
    /// DeleteObjects answers an `<Error>` for each key and deletes none, as the node does under
    /// its delete rate limit and a recovery lockdown's delete pause.
    refuse_deletes: bool,
    /// The bucket has moved away from here: a new upload is answered with the redirect.
    moved_away: bool,
    /// Runs once, to its end, before the stand-in answers the request it is tied to; every other
    /// request waits for it (a lease taken over by another run between two requests of this one).
    hook: Option<(When, Hook)>,
}

impl MockS3 {
    async fn start(keys: &[&str], lists: bool) -> MockS3 {
        MockS3::start_with(keys, lists, Mock::default()).await
    }

    /// The block that a bucket with `keys` has moved away from.
    async fn old_copy(keys: &[&str]) -> MockS3 {
        let mock = Mock {
            moved_away: true,
            ..Mock::default()
        };
        MockS3::start_with(keys, true, mock).await
    }

    async fn start_with(keys: &[&str], lists: bool, mock: Mock) -> MockS3 {
        use azlin_proto::s3req::{xml_all, xml_unescape};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let keys = std::sync::Arc::new(std::sync::Mutex::new(
            keys.iter().map(|k| k.to_string()).collect::<Vec<_>>(),
        ));
        let refuse = mock.refuse_deletes;
        let moved_away = mock.moved_away;
        let uploads = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let hook = std::sync::Arc::new(tokio::sync::Mutex::new(mock.hook));
        let log = seen.clone();
        let shared_keys = keys.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let (log, keys, hook) = (log.clone(), shared_keys.clone(), hook.clone());
                let uploads = uploads.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    let head_end = loop {
                        let Ok(n) = sock.read(&mut chunk).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let len: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse().ok())?
                        })
                        .unwrap_or(0);
                    while buf.len() < head_end + len {
                        let Ok(n) = sock.read(&mut chunk).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let body = String::from_utf8_lossy(&buf[head_end..]).to_string();
                    let line = head.lines().next().unwrap_or("").to_string();
                    let mut parts = line.split(' ');
                    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                    let ordinal = {
                        let mut seen = log.lock().unwrap();
                        seen.push(format!("{method} {path}"));
                        seen.len()
                    };
                    let is_list = method == "GET" && path.contains("list-type=2");
                    let is_delete = method == "POST" && path.contains("delete");
                    let upload = path.split_once("uploadId=").map(|(_, id)| id.to_string());
                    {
                        let mut slot = hook.lock().await;
                        let due = match &*slot {
                            Some((When::FirstOther, _)) => !is_list,
                            Some((When::FirstDelete, _)) => is_delete,
                            None => false,
                        };
                        if due {
                            if let Some((_, run)) = slot.take() {
                                run.await;
                            }
                        }
                    }
                    let (status, answer) = if is_list {
                        if lists {
                            let max: usize = path
                                .split(['?', '&'])
                                .find_map(|kv| kv.strip_prefix("max-keys="))
                                .and_then(|n| n.parse().ok())
                                .unwrap_or(1000);
                            let held: Vec<String> =
                                keys.lock().unwrap().iter().take(max).cloned().collect();
                            let contents: String = held
                                .iter()
                                .map(|k| format!("<Contents><Key>{k}</Key><ETag>\"e\"</ETag><Size>1</Size><LastModified>2026-01-01T00:00:00.000Z</LastModified></Contents>"))
                                .collect();
                            (200, format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult><KeyCount>{}</KeyCount><IsTruncated>false</IsTruncated>{contents}</ListBucketResult>", held.len()))
                        } else {
                            (500, "<Error><Code>InternalError</Code></Error>".to_string())
                        }
                    } else if method == "POST" && path.contains("uploads=") {
                        if moved_away {
                            let code = "<Error><Code>PermanentRedirect</Code></Error>";
                            (301, code.to_string())
                        } else {
                            let id = format!("u{ordinal}");
                            uploads.lock().unwrap().push(id.clone());
                            (200, format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>"))
                        }
                    } else if let Some(id) = upload {
                        let known = uploads.lock().unwrap().contains(&id);
                        match (method, known) {
                            ("GET", true) => (200, "<ListPartsResult/>".to_string()),
                            ("DELETE", true) => (204, String::new()),
                            _ => (404, "<Error><Code>NoSuchUpload</Code></Error>".to_string()),
                        }
                    } else if is_delete {
                        let asked: Vec<String> = xml_all(&body, "Key")
                            .into_iter()
                            .map(xml_unescape)
                            .collect();
                        if refuse {
                            let errors: String = asked
                                .iter()
                                .map(|k| format!("<Error><Key>{k}</Key><Code>SlowDown</Code><Message>slow down</Message></Error>"))
                                .collect();
                            (200, format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><DeleteResult>{errors}</DeleteResult>"))
                        } else {
                            keys.lock().unwrap().retain(|k| !asked.contains(k));
                            let done: String = asked
                                .iter()
                                .map(|k| format!("<Deleted><Key>{k}</Key></Deleted>"))
                                .collect();
                            (200, format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><DeleteResult>{done}</DeleteResult>"))
                        }
                    } else {
                        (500, "<Error><Code>InternalError</Code></Error>".to_string())
                    };
                    let reply = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/xml\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                    let _ = sock.write_all(reply.as_bytes()).await;
                });
            }
        });
        MockS3 { url, seen, keys }
    }

    /// The DeleteObjects calls it took.
    fn deletes(&self) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("POST") && r.contains("delete"))
            .count()
    }

    /// The keys it holds now.
    fn held(&self) -> Vec<String> {
        self.keys.lock().unwrap().clone()
    }

    /// The requests for an object of the bucket, without those for an upload.
    fn objects_asked(&self) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("GET") && !r.contains("list-type=2"))
            .filter(|r| !r.contains("uploadId="))
            .count()
    }
}

/// A block `name` whose address is the stand-in's, with one server that is alive.
async fn block_with_a_server(
    ctl: &Ctl,
    name: &str,
    s3: &MockS3,
) -> super::super::signed::Signed<azlin_proto::control::Block> {
    let block = ctl
        .block_create(name, &s3.url, 2, 1, "local")
        .await
        .unwrap();
    super::super::fleet::stop_tests::a_server(ctl, &block, &format!("{name}-n1"), &s3.url).await;
    block.0
}

/// TESTREVIEW27 fleet.rs:3065 (the 7-day/--yes rule untested), REVIEW28 C1-16: `bucket move
/// --finish` keeps the old copy after the switch for 7 days or the bucket's retention when that is
/// longer (14 days here: the move carries each key's current version only, the versions a restore
/// needs are on the old copy alone) unless `--yes`: three days and eight days after it, without
/// `--yes`, nothing is asked of the old block and the knob stays; with `--yes` at eight days, and
/// without it at fifteen, the old block's copy is deleted there (and only there) and the knob goes.
#[test]
fn c1_16_finish_keeps_the_old_copy_for_the_versions_retention_unless_yes() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let row_block = MockS3::start(&["a"], true).await;
        let old_block = MockS3::old_copy(&["a", "b"]).await;
        let b1 = block_with_a_server(&ctl, "b1", &row_block).await;
        let b2 = block_with_a_server(&ctl, "b2", &old_block).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let knob = || async {
            ctl.client
                .query(
                    "select value from node_config where key = 'bucket_move:d-x'",
                    vec![],
                )
                .await
                .unwrap()
                .len()
        };
        // moved from b2 to b1 some days ago
        let day = 86_400;
        let switched = |ago: i64| {
            azlin_proto::control::bucket_move_value(b2.id, azinit::util::now() - ago, b1.id)
        };
        for days in [3, 8] {
            ctl.node_config_set("bucket_move:d-x", &switched(days * day))
                .await
                .unwrap();
            let e = super::super::fleet::bucket_move(&ctl, "d-x", "b1", true, false)
                .await
                .expect_err("kept for the retention");
            let said = format!("{e:#}");
            assert!(said.contains("kept for 14 days"), "{days} days: {said}");
            assert!(said.contains("--yes"), "{said}");
            assert!(
                old_block.seen.lock().unwrap().is_empty(),
                "{days} days: the old block was asked"
            );
            assert_eq!(knob().await, 1, "{days} days: the knob stays");
        }
        // eight days after the switch with --yes: the operator knows what goes with the copy
        super::super::fleet::bucket_move(&ctl, "d-x", "b1", true, true)
            .await
            .expect("--yes deletes it now");
        assert_eq!(
            old_block.deletes(),
            1,
            "{:?}",
            old_block.seen.lock().unwrap()
        );
        assert_eq!(
            row_block.held(),
            ["a"],
            "the row's block: {:?}",
            row_block.seen.lock().unwrap()
        );
        assert_eq!(row_block.deletes(), 0);
        assert_eq!(knob().await, 0, "the knob goes with the old copy");
        // fifteen days after a switch, without --yes: the history has aged out, the copy goes
        let second = MockS3::old_copy(&["c"]).await;
        let b3 = block_with_a_server(&ctl, "b3", &second).await;
        ctl.node_config_set(
            "bucket_move:d-x",
            &azlin_proto::control::bucket_move_value(b3.id, azinit::util::now() - 15 * day, b1.id),
        )
        .await
        .unwrap();
        super::super::fleet::bucket_move(&ctl, "d-x", "b1", true, false)
            .await
            .expect("the old copy goes after its retention");
        assert_eq!(second.deletes(), 1);
    });
}

/// REVIEW28 C1-N1, X-AR1-5: two blocks that one published cluster map lists share a metadata
/// group (every server of the map fronts S3 for every bucket of the cluster). A move from one to
/// the other would copy the bucket onto itself and its cleanup would delete the only copy; it is
/// refused before the knob is written or a block is asked, and so is the `--finish` of such a move
/// (an old copy that is the live one).
#[test]
fn x_ar1_5_a_move_between_two_blocks_of_one_cluster_is_refused_before_anything_changes() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let on_b1 = MockS3::start(&["a"], true).await;
        let on_b2 = MockS3::start(&["a"], true).await;
        let (b1, k1) = ctl
            .block_create("b1", &on_b1.url, 2, 1, "local")
            .await
            .unwrap();
        let (b2, k2) = ctl
            .block_create("b2", &on_b2.url, 2, 1, "local")
            .await
            .unwrap();
        // one node in each block, the cluster map lists both
        let mut ids = Vec::new();
        for (block, key, name, ip) in [
            (&b1, &k1, "n1", "203.0.113.10"),
            (&b2, &k2, "n2", "203.0.113.11"),
        ] {
            let (node, _) = ctl
                .node_add(
                    block,
                    key,
                    0,
                    name,
                    &format!("{ip}:7000"),
                    &format!("http://{name}.test"),
                    Some(ip),
                    None,
                    Some("a token".into()),
                    azlin_proto::node_toml::Ports::default(),
                    Vec::new(),
                    None,
                    azlin_proto::node_toml::Dev::default(),
                )
                .await
                .unwrap();
            ids.push(u32::try_from(node.id).unwrap());
        }
        publish_map(&ctl, "eu1", &ids).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let e = super::super::fleet::bucket_move(&ctl, "d-x", "b2", false, true)
            .await
            .expect_err("one metadata group serves both");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::REFUSED,
            "{e:#}"
        );
        let said = format!("{e:#}");
        assert!(said.contains("one metadata group serves both"), "{said}");
        assert!(said.contains("eu1"), "{said}");
        for (name, block) in [("b1", &on_b1), ("b2", &on_b2)] {
            assert!(
                block.seen.lock().unwrap().is_empty(),
                "{name} was asked: {:?}",
                block.seen.lock().unwrap()
            );
        }
        let knob = ctl
            .client
            .query(
                "select 1 from node_config where key = 'bucket_move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert!(knob.is_empty(), "no knob was written");
        // a move that was begun before: the "old" copy on b2 is the live one, and is not deleted
        ctl.node_config_set(
            "bucket_move:d-x",
            &azlin_proto::control::bucket_move_value(
                b2.id,
                azinit::util::now() - 30 * 86_400,
                b1.id,
            ),
        )
        .await
        .unwrap();
        let e = super::super::fleet::bucket_move(&ctl, "d-x", "b1", true, true)
            .await
            .expect_err("the old copy is the live one");
        assert!(
            format!("{e:#}").contains("one metadata group serves both"),
            "{e:#}"
        );
        assert_eq!(on_b2.deletes(), 0, "{:?}", on_b2.seen.lock().unwrap());
        assert_eq!(on_b2.held(), ["a"]);
    });
}

/// Two blocks with a stand-in S3 each, a node in each, and bucket `d-x` on `b1`; with `one_cluster`
/// one published cluster map lists both nodes (the blocks then share a metadata group), else each
/// has a map of its own.
async fn two_blocks_with_a_bucket(
    ctl: &Ctl,
    one_cluster: bool,
) -> (
    super::super::signed::Signed<azlin_proto::control::Block>,
    super::super::signed::Signed<azlin_proto::control::Block>,
    MockS3,
    MockS3,
) {
    ctl.apply_schema().await.unwrap();
    let on_b1 = MockS3::start(&["a"], true).await;
    let on_b2 = MockS3::start(&["a"], true).await;
    let (b1, k1) = ctl
        .block_create("b1", &on_b1.url, 2, 1, "local")
        .await
        .unwrap();
    let (b2, k2) = ctl
        .block_create("b2", &on_b2.url, 2, 1, "local")
        .await
        .unwrap();
    let mut ids = Vec::new();
    for (block, key, name, ip) in [
        (&b1, &k1, "n1", "203.0.113.10"),
        (&b2, &k2, "n2", "203.0.113.11"),
    ] {
        let (node, _) = ctl
            .node_add(
                block,
                key,
                0,
                name,
                &format!("{ip}:7000"),
                &format!("http://{name}.test"),
                Some(ip),
                None,
                Some("a token".into()),
                azlin_proto::node_toml::Ports::default(),
                Vec::new(),
                None,
                azlin_proto::node_toml::Dev::default(),
            )
            .await
            .unwrap();
        ids.push(u32::try_from(node.id).unwrap());
    }
    if one_cluster {
        publish_map(ctl, "eu1", &ids).await;
    } else {
        publish_map(ctl, "eu1", &ids[..1]).await;
        publish_map(ctl, "eu2", &ids[1..]).await;
    }
    ctl.bucket_create(
        "d-x",
        &b1,
        azlin_proto::units::ByteSize::gib(1),
        false,
        azlin_proto::units::Days::new(14),
    )
    .await
    .unwrap();
    (b1, b2, on_b1, on_b2)
}

/// REVIEW28 WO-6 (M9): `bucket move --dry-run` answers with an action document and changes
/// nothing: it names the bucket and both blocks, lists the steps the run takes, writes no knob and
/// no lease, and asks neither block. Refusals are the plan's, found by the function the run asks:
/// a move onto the block the bucket is on, and a move between two blocks of one cluster, which the
/// run refuses with the same words.
#[test]
fn m9_bucket_move_plans_under_dry_run_and_names_what_the_run_refuses() {
    with_db(|ctl| async move {
        let (_b1, _b2, on_b1, on_b2) = two_blocks_with_a_bucket(&ctl, false).await;
        let fleet = super::super::fleet::bucket_move_plan;
        let plan = fleet(&ctl, "d-x", "b2", false, false)
            .await
            .expect("a plan");
        assert!(
            plan.dry_run && plan.is_destructive() && !plan.done,
            "{plan:?}"
        );
        assert_eq!(plan.action, "bucket move");
        assert_eq!(plan.targets().len(), 1);
        assert_eq!(
            plan.targets()[0].kind,
            super::super::target::TargetKind::Bucket
        );
        assert!(
            plan.targets()[0].words.contains("b1") && plan.targets()[0].words.contains("b2"),
            "{:?}",
            plan.targets()
        );
        assert_eq!(plan.steps.len(), 6, "{:?}", plan.steps);
        assert!(plan.steps.iter().any(|s| s.contains("pause writes")));
        assert_eq!(plan.details["from"], "b1");
        assert_eq!(plan.details["to"], "b2");
        assert_eq!(plan.details["old_copy_days"], 14);
        assert_eq!(plan.details["refuses"], serde_json::json!([]));
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        // nothing was asked, written or held
        for (name, block) in [("b1", &on_b1), ("b2", &on_b2)] {
            assert!(
                block.seen.lock().unwrap().is_empty(),
                "{name}: {:?}",
                block.seen.lock().unwrap()
            );
        }
        assert_eq!(count(&ctl, "leases").await, 0, "a plan holds no lease");
        let knob = ctl
            .client
            .query(
                "select 1 from node_config where key like 'bucket_move:%'",
                vec![],
            )
            .await
            .unwrap();
        assert!(knob.is_empty(), "no knob was written");
        // the bucket is on b1 already: the plan says what the run says
        let same = fleet(&ctl, "d-x", "b1", false, false).await.unwrap();
        let refuses = same.details["refuses"].to_string();
        assert!(refuses.contains("already on b1"), "{refuses}");
        assert!(
            same.warnings
                .iter()
                .any(|w| w.contains("already on b1") && w.ends_with("the run refuses")),
            "{:?}",
            same.warnings
        );
        let e = super::super::fleet::bucket_move_action(&ctl, "d-x", "b1", true)
            .await
            .expect_err("the run refuses it");
        assert!(format!("{e:#}").contains("already on b1"), "{e:#}");
        // a block that does not exist is an error, plan or run
        assert!(fleet(&ctl, "d-x", "b9", false, false).await.is_err());
    });
}

/// Two blocks of one cluster, and somebody deletes the rows of their servers from the control database.
/// Read as "no server, so no common cluster", the bucket was copied onto itself, and deleting the old
/// copy deleted the only one.
#[test]
fn a_move_whose_servers_somebody_deleted_is_refused() {
    with_db(|mut ctl| async move {
        let (_b1, _b2, _on_b1, _on_b2) = two_blocks_with_a_bucket(&ctl, true).await;
        exec(&ctl, "delete from nodes where name = 'n2'").await;
        let refused = |e: anyhow::Error| {
            assert_eq!(
                super::super::out::kind_of(&e),
                super::super::out::REFUSED,
                "{e:#}"
            );
            format!("{e:#}")
        };
        let e = super::super::fleet::bucket_move_action(&ctl, "d-x", "b2", true)
            .await
            .expect_err("this computer saw n2");
        assert!(refused(e).contains("is gone from the control database"));
        // a computer that never saw it
        ctl.seen = super::super::seen::Memory::this_run();
        let e = super::super::fleet::bucket_move_action(&ctl, "d-x", "b2", true)
            .await
            .expect_err("no server says which cluster b2 is in");
        assert!(refused(e).contains("names no server of block b2"));
    });
}

/// The one-cluster refusal (X-AR1-5) is the plan's `refuses` too, with the words the run raises,
/// and the plan of its `--finish` carries the refusal of an old copy that is the live one.
#[test]
fn m9_bucket_move_plan_carries_the_one_cluster_refusal_the_run_raises() {
    with_db(|ctl| async move {
        let (b1, b2, on_b1, on_b2) = two_blocks_with_a_bucket(&ctl, true).await;
        let plan = super::super::fleet::bucket_move_plan(&ctl, "d-x", "b2", false, false)
            .await
            .expect("a plan");
        let refuses = plan.details["refuses"].to_string();
        assert!(
            refuses.contains("one metadata group serves both"),
            "{refuses}"
        );
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("eu1") && w.ends_with("the run refuses")),
            "{:?}",
            plan.warnings
        );
        let e = super::super::fleet::bucket_move_action(&ctl, "d-x", "b2", true)
            .await
            .expect_err("the run refuses it");
        assert!(
            format!("{e:#}").contains("one metadata group serves both"),
            "{e:#}"
        );
        // a finished move whose old copy is the live one
        ctl.node_config_set(
            "bucket_move:d-x",
            &azlin_proto::control::bucket_move_value(
                b2.id,
                azinit::util::now() - 30 * 86_400,
                b1.id,
            ),
        )
        .await
        .unwrap();
        let finish = super::super::fleet::bucket_move_plan(&ctl, "d-x", "b1", true, true)
            .await
            .expect("a plan");
        assert!(finish.dry_run && finish.is_destructive());
        assert!(
            finish.details["refuses"]
                .to_string()
                .contains("one metadata group serves both"),
            "{}",
            finish.details["refuses"]
        );
        for (name, block) in [("b1", &on_b1), ("b2", &on_b2)] {
            assert!(
                block.seen.lock().unwrap().is_empty(),
                "{name}: {:?}",
                block.seen.lock().unwrap()
            );
        }
    });
}

/// The plan of a `--finish` before the old copy's time is over names the refusal (the retention of
/// the bucket's versions), and with `--yes` the plan has none; the run's document, for a finish
/// that deletes, names the old block and the objects that went.
#[test]
fn m9_bucket_move_finish_plans_the_refusal_and_names_the_deleted_copy() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let row_block = MockS3::start(&["a"], true).await;
        let old_block = MockS3::old_copy(&["a", "b"]).await;
        let b1 = block_with_a_server(&ctl, "b1", &row_block).await;
        let b2 = block_with_a_server(&ctl, "b2", &old_block).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        ctl.node_config_set(
            "bucket_move:d-x",
            &azlin_proto::control::bucket_move_value(
                b2.id,
                azinit::util::now() - 3 * 86_400,
                b1.id,
            ),
        )
        .await
        .unwrap();
        let plan = |yes: bool| {
            let ctl = &ctl;
            async move {
                super::super::fleet::bucket_move_plan(ctl, "d-x", "b1", true, yes)
                    .await
                    .unwrap()
            }
        };
        let refused = plan(false).await;
        assert!(
            refused.details["refuses"]
                .to_string()
                .contains("kept for 14 days"),
            "{}",
            refused.details["refuses"]
        );
        let forced = plan(true).await;
        assert_eq!(forced.details["refuses"], serde_json::json!([]));
        assert!(
            forced.targets()[0].words.contains("old copy")
                && forced.targets()[0].words.contains("b2")
        );
        assert!(
            old_block.seen.lock().unwrap().is_empty(),
            "the plan asked the old block"
        );
        // the run: the document names what went
        let ops = crate::ctl::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: crate::ctl::config::CtlConfig::default(),
            http: crate::ctl::http::client(std::time::Duration::from_secs(2)).unwrap(),
            down_secs: azlin_proto::units::Secs::new(30),
            orders: Default::default(),
        };
        let done = super::super::fleet::bucket_finish_action(&ops, "d-x", true)
            .await
            .expect("--yes deletes it now");
        assert!(done.done && done.is_destructive() && !done.dry_run);
        assert_eq!(done.result["bucket"], "d-x");
        assert_eq!(done.result["old_block"], "b2");
        assert_eq!(done.result["deleted_objects"], 2);
        assert_eq!(
            old_block.deletes(),
            1,
            "{:?}",
            old_block.seen.lock().unwrap()
        );
    });
}

/// A signed map of `cluster` that lists `ids` as its servers, published.
async fn publish_map(ctl: &Ctl, cluster: &str, ids: &[u32]) {
    use azlin_proto::keys::Seed;
    use azlin_proto::placement::fixture;
    use azlin_proto::placement::map::{Rule, Server};
    let root = fixture::root();
    let (key, _) =
        super::super::map::key_init_with(ctl, "trial", super::super::map::Root::Open(&root))
            .await
            .unwrap();
    let first = fixture::first(cluster, Rule::ONE_SERVER, 1_000);
    let mut draft = super::super::map::Draft::first(first);
    let dc = super::super::map::ensure_dc(&mut draft.map, "ams1", "ams");
    for id in ids {
        let seed = Seed([u8::try_from(*id).unwrap(); 32]);
        super::super::map::put_server(
            &mut draft.map,
            Server {
                id: *id,
                dc,
                name: format!("s{id}"),
                sign_pubkey: azlin_proto::b64(seed.identity().verifying_key().as_bytes()),
                cluster_addr: format!("10.0.0.{id}:9001"),
                ..fixture::server(*id, dc)
            },
        )
        .unwrap();
    }
    super::super::map::publish(ctl, &key.sign(&draft.map).unwrap())
        .await
        .unwrap();
}

/// REVIEW28 C1-4: a bucket's long-lived access keys are sealed to its block's box key. After the
/// switch no node of the destination opens them, and `block rekey` of the destination (so `node
/// replace` of any of its nodes) fails for good until they are revoked. A move of such a bucket is
/// refused before anything is asked or written, naming the keys; a revoked key is none.
#[test]
fn c1_4_a_move_of_a_bucket_with_long_lived_keys_is_refused_before_anything_changes() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let on_b1 = MockS3::start(&["a"], true).await;
        let on_b2 = MockS3::start(&[], true).await;
        let b1 = block_with_a_server(&ctl, "b1", &on_b1).await;
        block_with_a_server(&ctl, "b2", &on_b2).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        exec(
            &ctl,
            "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AKX', 'd-x', 'sealed', 'rw', 1, 4000000000), ('AKY', 'd-x', 'sealed', 'rw', 1, 4000000000)",
        )
        .await;
        exec(
            &ctl,
            "update access_keys set revoked_at = 2 where id = 'AKY'",
        )
        .await;
        let e = super::super::fleet::bucket_move(&ctl, "d-x", "b2", false, true)
            .await
            .expect_err("a long-lived key is sealed to the source block's key");
        let said = format!("{e:#}");
        assert!(said.contains("1 long-lived access key(s) (AKX)"), "{said}");
        assert!(said.contains("azctl key revoke"), "{said}");
        for (name, block) in [("b1", &on_b1), ("b2", &on_b2)] {
            assert!(
                block.seen.lock().unwrap().is_empty(),
                "{name} was asked: {:?}",
                block.seen.lock().unwrap()
            );
        }
        let knob = ctl
            .client
            .query(
                "select 1 from node_config where key = 'bucket_move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert!(knob.is_empty(), "no knob was written");
    });
}

/// TESTREVIEW27 fleet.rs:3065 (lane update: delete_all on the destination only when nothing
/// switched, untested): a move whose copy fails before the switch deletes the partial copy on the
/// destination - never anything on the source -, ends its knob, and leaves the bucket's row on
/// the source.
#[test]
fn a_move_that_fails_before_its_switch_deletes_only_the_destination_s_partial_copy() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        // the source LISTS its two keys, so a cleanup aimed at it would reach DeleteObjects and be
        // seen; its objects answer 500, so the first copy pass breaks off at them (TESTREVIEW27
        // WO-1: with a source that answered every listing 500, a `delete_all` on the source would
        // have listed first, got the 500 and never deleted - the assertions below held for the
        // broken code too)
        let src = MockS3::start(&["a", "b"], true).await;
        let dst = MockS3::start(&["a"], true).await;
        let b1 = block_with_a_server(&ctl, "b1", &src).await;
        block_with_a_server(&ctl, "b2", &dst).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let e = super::super::fleet::bucket_move(&ctl, "d-x", "b2", false, true)
            .await
            .expect_err("the copy broke off");
        assert!(format!("{e:#}").contains("nothing switched"), "{e:#}");
        // the copy broke at an object of the source, not before it: the source was listed and then
        // asked for a key, so it was a source a mistaken cleanup could have reached
        assert!(
            src.objects_asked() > 0,
            "the copy never reached an object of the source: {:?}",
            src.seen.lock().unwrap()
        );
        assert_eq!(
            dst.deletes(),
            1,
            "the partial copy: {:?}",
            dst.seen.lock().unwrap()
        );
        assert_eq!(src.held(), ["a", "b"], "the source still holds both keys");
        assert_eq!(
            src.deletes(),
            0,
            "the source: {:?}",
            src.seen.lock().unwrap()
        );
        assert!(
            !src.seen
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.starts_with("DELETE")),
            "{:?}",
            src.seen.lock().unwrap()
        );
        let row = rowsig::read_bucket(&ctl.client, "d-x")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.bucket.block_id, b1.id, "the row stays on the source");
        let knob = ctl
            .client
            .query(
                "select 1 from node_config where key = 'bucket_move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert!(knob.is_empty(), "the move's knob ends");
    });
}

/// REVIEW28 C1-1: a move that stalled, whose lease another run took over, must not clean up what
/// it started. When this run first asks the destination for anything but a listing, another run
/// takes the lease (it ended while this one slept); this run's pass then fails, and its cleanup -
/// which deleted every object of the destination, the live bucket of the run that switched - reads
/// the lease first and deletes nothing, on either block, and leaves the knob.
#[test]
fn c1_1_a_move_whose_lease_another_run_took_deletes_nothing_on_the_destination() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let src = MockS3::start(&["a"], true).await;
        let db = ctl.client.clone();
        let taken: Hook = Box::pin(async move {
            db.execute(
                "update leases set holder = 'run-2', until = cast(strftime('%s','now') as integer) + 900 where name = 'bucket-move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        });
        // the lease goes when the destination is asked whether it is another place than the source;
        // then the source does not give out "a", which fails the pass. "live" is only on the
        // destination
        let dst = MockS3::start_with(
            &["a", "live"],
            true,
            Mock {
                hook: Some((When::FirstOther, taken)),
                ..Mock::default()
            },
        )
        .await;
        let b1 = block_with_a_server(&ctl, "b1", &src).await;
        block_with_a_server(&ctl, "b2", &dst).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let e = super::super::fleet::bucket_move(&ctl, "d-x", "b2", false, true)
            .await
            .expect_err("the pass broke off");
        let said = format!("{e:#}");
        assert!(said.contains("nothing switched"), "{said}");
        assert!(said.contains("the destination was left alone"), "{said}");
        assert_eq!(
            dst.deletes(),
            0,
            "the live bucket: {:?}",
            dst.seen.lock().unwrap()
        );
        assert_eq!(src.deletes(), 0, "{:?}", src.seen.lock().unwrap());
        assert_eq!(dst.held(), ["a", "live"], "nothing was removed there");
        let knob = ctl
            .client
            .query(
                "select value from node_config where key = 'bucket_move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(knob.len(), 1, "the knob stays: it is the other run's now");
        let lease = ctl
            .client
            .query(
                "select holder from leases where name = 'bucket-move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            lease.first().map(|r| r.str("holder")).as_deref(),
            Some("run-2"),
            "the run that lost the lease gave back only its own"
        );
    });
}

/// REVIEW28 C1-5: a 200 answer to DeleteObjects is not "deleted": the node answers 200 with an
/// `Error` per key when it refuses them (its rate limit, a lockdown's delete pause). The old
/// `delete_all` counted the keys it sent and listed the same ones again for ever; now only the keys
/// the answer names count, ten batches in a row that delete nothing end the call with the first
/// refusal named, and the knob of the move stays.
#[test]
fn c1_5_a_finish_gives_up_on_a_node_that_refuses_every_key_and_keeps_the_knob() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let row_block = MockS3::start(&["a"], true).await;
        let old_block = MockS3::start_with(
            &["a", "b"],
            true,
            Mock {
                refuse_deletes: true,
                moved_away: true,
                ..Mock::default()
            },
        )
        .await;
        let b1 = block_with_a_server(&ctl, "b1", &row_block).await;
        let b2 = block_with_a_server(&ctl, "b2", &old_block).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        // a day past the old copy's hold: the bucket keeps 14 days of versions, so the copy is kept
        // for 14 days (`old_copy_kept`; it was 7 for every bucket when these two tests were written)
        let past_the_hold =
            super::super::fleet::old_copy_kept(azlin_proto::units::Days::new(14)).to_i64() + 86_400;
        let value = azlin_proto::control::bucket_move_value(
            b2.id,
            azinit::util::now() - past_the_hold,
            b1.id,
        );
        ctl.node_config_set("bucket_move:d-x", &value)
            .await
            .unwrap();
        let e = super::super::fleet::bucket_move(&ctl, "d-x", "b1", true, false)
            .await
            .expect_err("the node refuses every key");
        let said = format!("{e:#}");
        assert!(
            said.contains("10 batches in a row deleted nothing"),
            "{said}"
        );
        assert!(
            said.contains("SlowDown") && said.contains("\"a\""),
            "{said}"
        );
        assert_eq!(
            old_block.deletes(),
            10,
            "{:?}",
            old_block.seen.lock().unwrap()
        );
        assert_eq!(old_block.held(), ["a", "b"]);
        let knob = ctl
            .client
            .query(
                "select 1 from node_config where key = 'bucket_move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            knob.len(),
            1,
            "an old copy that is still there keeps its knob"
        );
        assert_eq!(row_block.deletes(), 0, "the row's block");
    });
}

/// REVIEW28 C1-1 (RF22): the proof of a destructive step is made again before each batch. A
/// finish with 150 keys on the old copy loses its lease while the first batch of 100 is in flight:
/// that batch is the most one request can add, and no second batch follows.
#[test]
fn c1_1_a_finish_that_loses_its_lease_between_two_batches_deletes_no_further_batch() {
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let keys: Vec<String> = (0..150).map(|i| format!("k{i:03}")).collect();
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        let db = ctl.client.clone();
        let taken: Hook = Box::pin(async move {
            db.execute(
                "update leases set holder = 'run-2', until = cast(strftime('%s','now') as integer) + 900 where name = 'bucket-move:d-x'",
                vec![],
            )
            .await
            .unwrap();
        });
        let row_block = MockS3::start(&["a"], true).await;
        // the lease goes while the first DeleteObjects is answered
        let old_block = MockS3::start_with(
            &refs,
            true,
            Mock {
                hook: Some((When::FirstDelete, taken)),
                moved_away: true,
                ..Mock::default()
            },
        )
        .await;
        let b1 = block_with_a_server(&ctl, "b1", &row_block).await;
        let b2 = block_with_a_server(&ctl, "b2", &old_block).await;
        ctl.bucket_create(
            "d-x",
            &b1,
            azlin_proto::units::ByteSize::gib(1),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        // a day past the old copy's hold: the bucket keeps 14 days of versions, so the copy is kept
        // for 14 days (`old_copy_kept`; it was 7 for every bucket when these two tests were written)
        let past_the_hold =
            super::super::fleet::old_copy_kept(azlin_proto::units::Days::new(14)).to_i64() + 86_400;
        let value = azlin_proto::control::bucket_move_value(
            b2.id,
            azinit::util::now() - past_the_hold,
            b1.id,
        );
        ctl.node_config_set("bucket_move:d-x", &value)
            .await
            .unwrap();
        let e = super::super::fleet::bucket_move(&ctl, "d-x", "b1", true, false)
            .await
            .expect_err("the lease went to another run");
        assert!(
            format!("{e:#}").contains("held by another run now"),
            "{e:#}"
        );
        assert_eq!(
            old_block.deletes(),
            1,
            "{:?}",
            old_block.seen.lock().unwrap()
        );
        assert_eq!(old_block.held().len(), 50, "the second batch was not sent");
    });
}

/// REVIEW28 X-AR1-15: the knob's time becomes the switch's in the switch's own transaction, with
/// the bucket's row and its drive. A switch that is refused (the lease went to another run) leaves
/// the row, the drive and the knob as they were - the old copy's 7 days never count from a switch
/// that did not happen - and the same transaction under the run's own lease writes all three.
#[test]
fn x_ar1_15_the_switch_writes_the_row_the_drive_and_the_knob_together_or_none() {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        drive(&ctl).await;
        let (b2, _) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        let start = azlin_proto::control::bucket_move_value(1, 1_000, b2.id);
        ctl.node_config_set("bucket_move:d-x", &start)
            .await
            .unwrap();
        let switched = azinit::util::now();
        let moved = azlin_proto::control::bucket_move_value(1, switched, b2.id);
        let state = |ctl: &Ctl| {
            let db = ctl.client.clone();
            async move {
                let row = rowsig::read_bucket(&db, "d-x").await.unwrap().unwrap();
                let drive = db
                    .query("select block_id from drives where id = 'd_x'", vec![])
                    .await
                    .unwrap();
                let knob = db
                    .query(
                        "select value, version from node_config where key = 'bucket_move:d-x'",
                        vec![],
                    )
                    .await
                    .unwrap();
                let k = knob.first().unwrap();
                (
                    row.bucket.block_id,
                    drive.first().unwrap().i64("block_id"),
                    k.str("value"),
                    k.i64("version"),
                )
            }
        };
        let b2_id = b2.id;
        let write = |op: Operation, version: i64| {
            let ctl_client = &ctl;
            let moved = moved.clone();
            async move {
                let tx = super::super::fleet::switch_tx(
                    &op,
                    "d-x",
                    b2_id,
                    rowsig::config_stmt(&master(), "bucket_move:d-x", &moved, version, switched),
                );
                let w = ctl_client
                    .bucket_change_with("d-x", &tx, |x, _| {
                        super::super::fleet::switch_row(x, b2_id)
                    })
                    .await
                    .unwrap();
                op.end().await;
                w
            }
        };
        let (_, _, _, version) = state(&ctl).await;
        // the lease belongs to another run: nothing of the transaction is written
        let op = Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .unwrap();
        exec(
            &ctl,
            "update leases set holder = 'run-2' where name = 'bucket-move:d-x'",
        )
        .await;
        let refused = write(op, version).await;
        assert!(
            matches!(refused, rowsig::BucketWrite::Refused(_)),
            "{refused:?}"
        );
        let (block, drive_block, knob, _) = state(&ctl).await;
        assert_eq!((block, drive_block), (1, 1), "row and drive stay");
        assert_eq!(knob, start, "the knob keeps the move's start");
        // the run's own lease: row, drive and knob move together
        exec(&ctl, "delete from leases where name = 'bucket-move:d-x'").await;
        let op = Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .unwrap();
        let written = write(op, version).await;
        assert!(
            matches!(written, rowsig::BucketWrite::Written { .. }),
            "{written:?}"
        );
        let (block, drive_block, knob, _) = state(&ctl).await;
        assert_eq!((block, drive_block), (b2.id, b2.id));
        assert_eq!(knob, moved, "the knob's time is the switch's");
    });
}

/// ARCH27 K3-5 (RF5 stash then publish, `node add`): a node's seed is kept before its row names
/// its public keys. A run that stopped after the row (its seed kept, no node.toml written) is
/// finished by `node add` run again - the same row, the kept seed in the node.toml it answers -
/// and a name taken by a row whose seed is not the kept one is refused.
#[test]
fn k3_5_a_node_add_that_stopped_after_its_row_is_finished_from_the_kept_seed() {
    use azlin_proto::keys::Seed;
    use azlin_proto::node_toml::{Dev, Ports};
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        // the stopped run: its seed kept, its row in, nothing after
        let seed = Seed::generate();
        let (sign_pub, box_pub) = seed.public_keys();
        let pending = super::super::config::secret_name("trial", "node/n1/seed-pending");
        super::super::keychain::set(&pending, &seed.to_b64()).unwrap();
        ctl.client
            .execute(
                "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(?, 0, 'n1', ?, ?, '10.0.0.1:7000', 'http://n1.test', 1)",
                args![block.id, sign_pub.clone(), box_pub],
            )
            .await
            .unwrap();
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
        let (node, toml) = ctl
            .node_add(
                &block,
                &key,
                0,
                "n1",
                "10.0.0.1:7000",
                "http://n1.test",
                None,
                None,
                Some("a token".into()),
                Ports::default(),
                Vec::new(),
                None,
                Dev::default(),
            )
            .await
            .expect("finished from the kept seed");
        assert_eq!(node.sign_pubkey, sign_pub, "the same row");
        assert_eq!(
            toml.seed.public_keys().0,
            sign_pub,
            "the kept seed in its node.toml"
        );
        assert!(
            super::super::keychain::get(&pending).is_some(),
            "kept until the caller wrote node.toml"
        );
        ctl.node_toml_written("n1");
        assert!(
            super::super::keychain::get(&pending).is_none(),
            "the kept seed is gone once node.toml holds it"
        );
        let n = ctl
            .client
            .query("select count(*) as n from nodes where name = 'n1'", vec![])
            .await
            .unwrap();
        assert_eq!(n.first().unwrap().i64("n"), 1, "one row");
        // run again with nothing kept: the name is taken
        let again = ctl
            .node_add(
                &block,
                &key,
                0,
                "n1",
                "10.0.0.1:7000",
                "http://n1.test",
                None,
                None,
                Some("a token".into()),
                Ports::default(),
                Vec::new(),
                None,
                Dev::default(),
            )
            .await;
        assert!(again.is_err(), "a node named n1 exists");
    });
}

/// ARCH27 K2-9, TESTREVIEW27 (keyrot_tests.rs:68), what the rotation does, not its plan's words:
/// a second rotation while another run holds the rotation's lease is refused and writes nothing;
/// a rotation whose hand-over of the new master to the token server fails activates nothing - no
/// generation row of the new master, the keychain's master unchanged - and frees its lease for
/// the run after it. Activating before the hand-over would leave a generation the token server
/// does not hold, and every credential it mints refused.
#[test]
fn rotate_pushes_before_activating_and_a_second_rotation_is_refused() {
    use azlin_proto::lease::{self, Taken};
    let dir = tempfile::tempdir().unwrap();
    // no secrets store to hand the master over from: a path that is no directory, so no store of
    // the machine running the test is ever touched
    let store = dir.path().join("no-secrets-store");
    let [master_var] = vars();
    let run_vars = [
        master_var,
        (super::super::secrets::REPO_ENV, store.display().to_string()),
    ];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &run_vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let cfg = super::super::config::CtlConfig::default();
        let rotate = || super::super::secrets::rotate_on(&cfg, "trial", &ctl, false, true, false);
        let new_rows = "master_generations where gen = 1";
        // another run holds the lease
        let other = match lease::take(&ctl.client, "token-master", "another-run", 600)
            .await
            .unwrap()
        {
            Taken::Ours(l) => l,
            held => panic!("{held:?}"),
        };
        let refused = rotate().await;
        let why = refused.err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(why.contains("held by another run"), "{why}");
        assert_eq!(
            count(&ctl, "master_generations").await,
            0,
            "nothing written"
        );
        other.release(&ctl.client).await.unwrap();
        // this run's hand-over to the token server fails: nothing trusts the new master
        let failed = rotate().await;
        assert!(failed.is_err(), "no store, no hand-over");
        assert_eq!(
            count(&ctl, new_rows).await,
            0,
            "generation 1 activated nowhere"
        );
        assert_eq!(
            ctl.token_master().unwrap().gen,
            0,
            "the keychain keeps generation 0"
        );
        // and its lease is free for the next run
        let next = lease::take(&ctl.client, "token-master", "next-run", 600)
            .await
            .unwrap();
        assert!(matches!(next, Taken::Ours(_)), "{next:?}");
    });
}

/// TESTREVIEW27 (rf5_tests.rs:718): `node add` keeps the node's seed until its node.toml is
/// written. Here the command fails after the row, at a site that does not exist - before the
/// node.toml: the seed stays kept, and the command run again (the site fixed) finishes it - the
/// same row, the kept seed in the node.toml it writes, the kept seed gone after. Before, `node_add`
/// dropped the seed before its callers' work: the row's seed existed nowhere and the run again
/// said "exists already".
#[test]
fn a_node_add_whose_caller_fails_before_node_toml_is_finished_from_the_kept_seed() {
    use super::super::{node_add_written, NodeAdd};
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node-n1.toml");
        let add = |site: Option<&'static str>| NodeAdd {
            block: "b1",
            slot: 0,
            name: "n1",
            cluster_addr: "10.0.0.1:7000",
            public_url: "http://n1.test",
            ipv4: None,
            ipv6: None,
            token: Some("a token".into()),
            data_dir: Vec::new(),
            control_url: None,
            site,
            profile: None,
        };
        let pending = super::super::config::secret_name("trial", "node/n1/seed-pending");
        let failed = node_add_written(&ctl, add(Some("no-such-site")), &path).await;
        assert!(failed.is_err(), "the site does not exist");
        let row = ctl.node_by_name("n1").await.expect("its row went in");
        assert!(!path.exists(), "no node.toml");
        let kept = super::super::keychain::get(&pending).expect("the seed is kept");
        let kept = azlin_proto::keys::Seed::from_b64(&kept).unwrap();
        assert_eq!(kept.public_keys().0, row.sign_pubkey, "the row's seed");
        // the command again: finished from the kept seed
        let node = node_add_written(&ctl, add(None), &path)
            .await
            .expect("finished");
        assert_eq!(node.id, row.id, "the same row");
        let toml =
            azlin_proto::node_toml::NodeToml::parse(&std::fs::read_to_string(&path).unwrap())
                .unwrap();
        assert_eq!(
            toml.seed.public_keys().0,
            row.sign_pubkey,
            "the kept seed in its node.toml"
        );
        assert!(
            super::super::keychain::get(&pending).is_none(),
            "gone once written"
        );
        let again = node_add_written(&ctl, add(None), &path).await;
        assert!(
            again.is_err(),
            "a node named n1 exists; no seed is kept for it now"
        );
    });
}

/// `f` with a stand-in database and a key store in memory whose writes of one name fail while
/// `refuse` names it (a keychain gone half way through), the token master in the environment.
fn with_flaky_db<F, Fut>(f: F)
where
    F: FnOnce(Ctl, std::sync::Arc<super::super::map_tests::Flaky>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    use std::sync::Arc;
    let store = Arc::new(super::super::map_tests::Flaky::default());
    let keys = Arc::new(super::super::keychain::Keyring::new(store.clone()));
    let dir = tempfile::tempdir().unwrap();
    let mut io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_keyring(keys)
        .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
        .with_var("AZLIN_DEV_STATE", dir.path());
    for (k, v) in vars() {
        io = io.with_var(k, v);
    }
    let (_run, _entered) = crate::ctx::begin(io);
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
        tokio::spawn(crate::localdb::serve(listener, db));
        let ctl = Ctl::with_token(&format!("libsql://{addr}?tls=0"), None, "trial");
        f(ctl, store).await;
    });
}

/// TESTREVIEW27 (rf5_tests.rs:868, P4): the order inside `node add` - the seed kept before the
/// row names its public keys - on a key store that refuses the pending seed: no row goes in, so
/// no row's seed exists nowhere; the run again (the store back) adds the node with the seed it
/// keeps. The test before built the stopped state by hand, so a keychain write moved after the
/// insert passed it.
#[test]
fn a_node_add_whose_keychain_refuses_the_pending_seed_writes_no_row() {
    use super::super::{node_add_written, NodeAdd};
    with_flaky_db(|ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        ctl.block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node-n1.toml");
        let add = || NodeAdd {
            block: "b1",
            slot: 0,
            name: "n1",
            cluster_addr: "10.0.0.1:7000",
            public_url: "http://n1.test",
            ipv4: None,
            ipv6: None,
            token: Some("a token".into()),
            data_dir: Vec::new(),
            control_url: None,
            site: None,
            profile: None,
        };
        let pending = super::super::config::secret_name("trial", "node/n1/seed-pending");
        *store.refuse.lock().unwrap() = Some(pending.clone());
        let refused = node_add_written(&ctl, add(), &path).await;
        assert!(refused.is_err(), "the key store refused the seed");
        assert_eq!(
            count(&ctl, "nodes").await,
            0,
            "no row without its kept seed"
        );
        assert!(!path.exists(), "no node.toml");
        *store.refuse.lock().unwrap() = None;
        let node = node_add_written(&ctl, add(), &path).await.expect("added");
        let toml =
            azlin_proto::node_toml::NodeToml::parse(&std::fs::read_to_string(&path).unwrap())
                .unwrap();
        assert_eq!(
            toml.seed.public_keys().0,
            node.sign_pubkey,
            "the row's seed in its node.toml"
        );
        assert_eq!(count(&ctl, "nodes").await, 1);
    });
}

/// TESTREVIEW27 (rf5_tests.rs:868, the callers' re-runs): the dev fleet's `register_node` (every
/// local node: `dev up`, an added block, a replaced node) fails after `node_add` - its node.toml
/// cannot be written, a directory stands in its place - and is run again: the same row, the kept
/// seed in the node.toml it writes, the kept seed gone after. Before ffdee747 `node_add` dropped
/// the seed before its callers' work, and the run again found a row whose seed existed nowhere.
#[test]
fn a_dev_node_whose_node_toml_failed_is_registered_again_from_the_kept_seed() {
    use super::super::dev::{register_node, state_dir, NodeSpec};
    with_flaky_db(|ctl, _store| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let spec = || NodeSpec {
            slot: 0,
            name: "n1".into(),
            idx: 0,
            proxy_port: None,
            release_override: None,
            disks: 1,
            vm: false,
            iroh_relay: None,
            beyond_layout: false,
        };
        let ndir = state_dir().join("nodes").join("n1");
        std::fs::create_dir_all(ndir.join("node.toml")).unwrap();
        let failed = register_node(&ctl, &block, &key, spec()).await;
        assert!(failed.is_err(), "node.toml is a directory");
        let row = ctl.node_by_name("n1").await.expect("its row went in");
        let pending = super::super::config::secret_name("trial", "node/n1/seed-pending");
        let kept = super::super::keychain::get(&pending).expect("the seed is kept");
        let kept = azlin_proto::keys::Seed::from_b64(&kept).unwrap();
        assert_eq!(kept.public_keys().0, row.sign_pubkey, "the row's seed");
        // the run again, the obstacle gone
        std::fs::remove_dir(ndir.join("node.toml")).unwrap();
        let node = register_node(&ctl, &block, &key, spec())
            .await
            .expect("registered again");
        assert_eq!(node.id, row.id, "the same row");
        let toml = azlin_proto::node_toml::NodeToml::parse(
            &std::fs::read_to_string(ndir.join("node.toml")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            toml.seed.public_keys().0,
            row.sign_pubkey,
            "the kept seed in its node.toml"
        );
        assert!(
            super::super::keychain::get(&pending).is_none(),
            "gone once node.toml holds it"
        );
        assert_eq!(count(&ctl, "nodes").await, 1, "one row");
    });
}

/// Whether block `id`'s row carries the test master's signature over what it says.
async fn block_signed(ctl: &Ctl, id: i64) -> bool {
    let rows = ctl
        .client
        .query("select * from blocks where id = ?", args![id])
        .await
        .unwrap();
    let r = rows.first().expect("the block row");
    let sig = azlin_proto::control::rows::row_sig(r);
    rowsig::block_signed(&[master()], &azlin_proto::control::rows::row_block(r), &sig)
}

/// TESTREVIEW27 (control.rs:399, 4780aa4a had no test): `block create` keeps the new block's
/// box secret (pending) before its row names the public half. A run whose keychain refuses the
/// box secret after the row went in keeps the pending secret; the run again finishes it - the
/// same block, the same key, the secret promoted. The row carries its signature from the start: one
/// statement writes both, so a stop leaves no row that every node refuses. A run again naming other
/// settings is refused and changes nothing.
#[test]
fn k3_5_a_block_create_stopped_after_its_row_is_finished_signed() {
    use azlin_proto::keys::BoxKey;
    with_flaky_db(|ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let secret = super::super::config::secret_name("trial", "block/b1/box-secret");
        let pending = super::super::config::secret_name("trial", "block/b1/box-secret-pending");
        *store.refuse.lock().unwrap() = Some(secret.clone());
        let stopped = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await;
        assert!(stopped.is_err(), "the keychain refused the box secret");
        let row = ctl
            .block_by_name("b1")
            .await
            .expect("the row went in first");
        let kept = store.items.lock().unwrap().get(&pending).cloned();
        let kept = BoxKey::from_b64(&kept.expect("the pending secret is kept")).unwrap();
        assert_eq!(
            kept.public_b64(),
            row.box_pubkey,
            "the row names the kept key"
        );
        assert!(
            block_signed(&ctl, row.id).await,
            "the row went in with its signature"
        );
        // a run again naming other settings: refused, nothing changed
        *store.refuse.lock().unwrap() = None;
        let other = ctl
            .block_create("b1", "http://elsewhere.test", 2, 1, "local")
            .await;
        assert!(other.is_err(), "another block's settings");
        let still = ctl.block_by_name("b1").await.expect("the row");
        assert_eq!(still, row, "changed nothing");
        // the run again: finished, signed
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .expect("finished");
        assert_eq!(block.id, row.id, "the same block");
        assert_eq!(key.public_b64(), row.box_pubkey, "the same key");
        assert!(
            store.items.lock().unwrap().get(&pending).is_none(),
            "the pending secret promoted"
        );
        assert_eq!(ctl.block_key("b1").unwrap().public_b64(), row.box_pubkey);
        assert!(
            block_signed(&ctl, block.id).await,
            "signed: the nodes take it"
        );
    });
}

/// TESTREVIEW27 (rf5_tests.rs:802): the rotation's hand-over fails at its last step, the push to
/// the token server, after the new master went into a real (temporary) secrets store: the error
/// says the push failed, no generation 1 is active in Turso, and the keychain keeps generation 0.
/// (The other test fails at the first step, the store; an activation moved between the store and
/// the push would pass it, not this one.)
#[test]
fn a_failed_push_to_the_token_server_activates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    // no program is ever run: the store is made and written without git
    let empty = dir.path().join("no-programs");
    std::fs::create_dir_all(&empty).unwrap();
    // the run's own store, never one the machine running the test has
    let store = dir.path().join("secrets-store");
    std::fs::create_dir_all(&store).unwrap();
    super::super::secrets::init_repo(&store).unwrap();
    let [master_var] = vars();
    let run_vars = [
        master_var,
        ("PATH", empty.display().to_string()),
        (super::super::secrets::REPO_ENV, store.display().to_string()),
    ];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &run_vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let mut cfg = super::super::config::CtlConfig::default();
        super::super::secrets::init(&mut cfg, true).expect("a local secrets store");
        assert!(
            super::super::secrets::provider(&cfg, "trial", "cloudflare", "account_id").is_none(),
            "this test needs no Cloudflare account id (the push must fail before any request)"
        );
        let before = super::super::secrets::get(&cfg, "trial/token-server.token_master").unwrap();
        // Cloudflare's account id is not in the store: the push to the token server fails
        let failed =
            super::super::secrets::rotate_on(&cfg, "trial", &ctl, false, true, false).await;
        let why = failed.err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(
            why.contains("the push to the token server failed"),
            "the run failed elsewhere, not at the push: {why}"
        );
        // the steps before the push ran: the store holds both masters, the new one first
        let held = super::super::secrets::get(&cfg, "trial/token-server.token_master").unwrap();
        assert_ne!(held, before, "the hand-over never reached the store");
        assert!(held.starts_with("g1:") && held.contains(",g0:"), "{held}");
        // and nothing was activated
        assert_eq!(
            count(&ctl, "master_generations where gen = 1").await,
            0,
            "generation 1 active although the token server never got it"
        );
        assert_eq!(
            ctl.token_master().unwrap().gen,
            0,
            "the keychain keeps generation 0"
        );
    });
}

/// TESTREVIEW27 (rf5_tests.rs:940, server add's re-run): `server add` fails after the node's row
/// (its output folder cannot be made, a file stands in its place) and is run again: the same
/// row in the same block, the kept seed in the node.toml it writes, the kept seed gone, one
/// block. Before, the run again made the first server's `stage-` block again and was refused,
/// and the row's seed was never written anywhere.
#[test]
fn a_server_add_that_stopped_after_its_row_is_finished_by_the_same_add_again() {
    use super::super::servers::{add, AddSpec};
    use azlin_proto::placement::fixture;
    with_flaky_db(|ctl, _store| async move {
        ctl.apply_schema().await.unwrap();
        let slug = super::super::profiles::slugs()[0].to_string();
        super::super::profiles::register(&ctl, std::slice::from_ref(&slug), false)
            .await
            .unwrap();
        // a cluster has its map key before its first server: the node.toml names the root key
        let root = fixture::root();
        super::super::map::key_init_with(&ctl, "trial", super::super::map::Root::Open(&root))
            .await
            .unwrap();
        let cfg = super::super::config::CtlConfig::default();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("n1");
        std::fs::write(&out, b"a file where the folder goes").unwrap();
        let spec = || AddSpec {
            name: "n1".into(),
            cluster: "eu1".into(),
            dc: "dc1".into(),
            metro: "dc".into(),
            profile: slug.clone(),
            info: azlin_proto::inventory::ServerInfo {
                public_addrs: vec!["203.0.113.5".into()],
                ..Default::default()
            },
            boot: "rescue".into(),
            out_dir: out.clone(),
            no_offsite: true,
            ..Default::default()
        };
        let failed = add(&cfg, &ctl, "trial", spec(), true, false).await;
        assert!(failed.is_err(), "the output folder is a file");
        let row = ctl.node_by_name("n1").await.expect("its row went in");
        let pending = super::super::config::secret_name("trial", "node/n1/seed-pending");
        let kept = super::super::keychain::get(&pending).expect("the seed is kept");
        let kept = azlin_proto::keys::Seed::from_b64(&kept).unwrap();
        assert_eq!(kept.public_keys().0, row.sign_pubkey, "the row's seed");
        // the run again, the obstacle gone
        std::fs::remove_file(&out).unwrap();
        add(&cfg, &ctl, "trial", spec(), true, false)
            .await
            .expect("finished by the same add again");
        let node = ctl.node_by_name("n1").await.unwrap();
        assert_eq!(
            (node.id, node.block_id),
            (row.id, row.block_id),
            "the same row"
        );
        let toml = azlin_proto::node_toml::NodeToml::parse(
            &std::fs::read_to_string(out.join("node.toml")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            toml.seed.public_keys().0,
            row.sign_pubkey,
            "the kept seed in its node.toml"
        );
        assert!(
            super::super::keychain::get(&pending).is_none(),
            "gone once node.toml holds it"
        );
        assert_eq!(count(&ctl, "nodes").await, 1, "one row");
        assert_eq!(count(&ctl, "blocks").await, 1, "one block");
    });
}

/// TESTREVIEW27 (rf5_tests.rs:940, provisioning's re-run): a provision that stopped after the
/// node's row, its seed kept, is let through by the same provision run again into that slot -
/// [`Ctl::node_add`] then finishes it from the kept seed. Before, the run again was refused (the
/// name and the slot taken) and `node move`, the finish it named, needs the node.toml that was
/// never written. A node whose node.toml was written, another slot, or another node in the slot
/// still refuse.
#[test]
fn a_provision_that_stopped_after_its_row_is_let_through_into_its_own_slot() {
    use super::super::fleet::registration;
    use super::super::{node_add_written, NodeAdd};
    with_db(|ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (block, _) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node-n1.toml");
        let add = |site: Option<&'static str>| NodeAdd {
            block: "b1",
            slot: 0,
            name: "n1",
            cluster_addr: "10.0.0.1:7000",
            public_url: "http://n1.test",
            ipv4: None,
            ipv6: None,
            token: Some("a token".into()),
            data_dir: Vec::new(),
            control_url: None,
            site,
            profile: None,
        };
        assert!(node_add_written(&ctl, add(Some("no-such-site")), &path)
            .await
            .is_err());
        let row = ctl.node_by_name("n1").await.expect("its row went in");
        let nodes = ctl.nodes(Some(block.id)).await.unwrap();
        let kept = ctl.kept_seed(&row).unwrap().is_some();
        assert!(kept, "the stopped add kept its seed");
        assert_eq!(
            registration(&nodes, block.id, 0, "n1", true, kept, None),
            (None, false),
            "the same provision into its own slot goes on"
        );
        assert_eq!(
            registration(&nodes, block.id, 1, "n1", true, kept, None),
            (None, true),
            "into another slot it is a second node of that name"
        );
        assert_eq!(
            registration(&nodes, block.id, 0, "n2", false, false, None),
            (Some("n1".to_string()), false),
            "another node into its slot"
        );
        // finished: the seed is in node.toml, nothing is kept, the name is taken again
        node_add_written(&ctl, add(None), &path)
            .await
            .expect("finished");
        let row = ctl.node_by_name("n1").await.unwrap();
        let kept = ctl.kept_seed(&row).unwrap().is_some();
        assert!(!kept);
        assert_eq!(
            registration(&nodes, block.id, 0, "n1", true, kept, None),
            (Some("n1".to_string()), true)
        );
    });
}

// ---- X-DELTA-MONEY11-4: the operator's tool reads a drive row's MAC against the requirement the token server is deployed with ----

/// Bucket `d-x` as the nodes read it.
async fn bucket_row(ctl: &Ctl) -> rowsig::BucketRow {
    rowsig::read_bucket(&ctl.client, "d-x")
        .await
        .unwrap()
        .unwrap()
}

/// `ctl` as `Ctl::connect` makes it for an environment whose token server is deployed with `DRIVE_MAC_REQUIRED` = `setting`.
fn deployed(ctl: Ctl, setting: &str) -> Ctl {
    Ctl {
        drive_mac_setting: Some(setting.into()),
        split: false,
        ..ctl
    }
}

/// X-DELTA-MONEY11-4. Property (planning/architecture.md section 2.4, the account plane: entitlements): the operator's tool reads a
/// drive row's MAC against the requirement the token server is DEPLOYED with, not against a knob row a writer can delete. A writer
/// deletes the knob's row and plants an unsigned `active` row on a lapsed drive; `bucket set --read-only
/// false` read the row as believed - the knob alone says "not required" - and signed the bucket writable without the unpaid hold.
/// With the deployed flag at 1 the row is no payment and the unpaid hold stays: the one the token server's tick would put back.
#[test]
fn x_delta_money11_4_a_lift_with_the_knob_deleted_keeps_the_unpaid_hold_when_the_servers_requirement_is_on(
) {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        delete_the_knob(&ctl).await;
        // the plant: unsigned (version 0, no MAC), `active`, a far period - and no knob row
        raw_drive(&ctl, "d_x", "d-x", "active", 9_000_000_000).await;
        let knob = ctl
            .client
            .query(
                "select 1 from node_config where key = ?",
                args![rowsig::DRIVE_MAC_REQUIRED_KEY],
            )
            .await
            .unwrap();
        assert!(knob.is_empty(), "setup: the knob's row is not there");
        // the control: an environment that deploys no requirement reads the knob alone, finds none and believes the row
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        ctl.bucket_set("d-x", Some(false), None, None, None)
            .await
            .unwrap();
        assert!(
            !bucket_row(&ctl).await.bucket.read_only,
            "the control: the row is believed and the bucket lifted"
        );
        // the token server is deployed with the requirement on: the row is no payment
        let ctl = deployed(ctl, "1");
        ctl.bucket_set("d-x", Some(true), None, None, None)
            .await
            .unwrap();
        ctl.bucket_set("d-x", Some(false), None, None, None)
            .await
            .unwrap();
        let after = bucket_row(&ctl).await;
        assert_eq!(
            (after.bucket.read_only, after.bucket.read_only_reason),
            (true, ReadOnlyWhy::Unpaid),
            "the unpaid hold stays: {after:?}"
        );
        // a setting no Worker would start with is no guess to read a row against: the lift is refused
        let ctl = deployed(ctl, "yes");
        let e = ctl
            .bucket_set("d-x", Some(false), None, None, None)
            .await
            .expect_err("a setting a Worker would not start with");
        assert!(format!("{e:#}").contains("DRIVE_MAC_REQUIRED"), "{e:#}");
    });
}

/// X-DELTA-MONEY11-4, the archive's facts (every step of an export, a check, the release that drops the live copy and an import is
/// decided from them): a row from before the MACs - unsigned - is believed where the token server deploys no requirement and the
/// knob is not set, and refused where it is deployed with the requirement on, whatever the knob's row says or a writer deleted.
#[test]
fn x_delta_money11_4_the_archive_facts_refuse_a_row_without_its_mac_when_the_servers_requirement_is_on(
) {
    with_db(|ctl| async move {
        bucket(&ctl).await;
        delete_the_knob(&ctl).await;
        raw_drive(&ctl, "d_x", "d-x", "archived", 100).await;
        let facts = super::super::archive::facts(&ctl, "d_x").await.unwrap();
        assert_eq!(
            facts.status, "archived",
            "the control: no requirement, no knob"
        );
        let ctl = deployed(ctl, "1");
        let refused = super::super::archive::facts(&ctl, "d_x")
            .await
            .expect_err("an unsigned row where the server requires MACs");
        assert!(
            refused.to_string().contains("does not verify"),
            "{refused:#}"
        );
    });
}

/// X-DELTA-MONEY11-4, the one reading: the deployed setting is read as the Worker reads it (`azlin_token::money_switch`), so a value the
/// Worker would not start with is an error here too, and an environment that deploys no token server has none.
#[test]
fn x_delta_money11_4_the_deployed_setting_is_read_as_the_worker_reads_it() {
    let held = [master()];
    let ctl = Ctl::with_token("http://127.0.0.1:1", None, "trial");
    assert!(
        !ctl.drive_macs(&held).unwrap().required,
        "no token server deployed here: the knob decides alone"
    );
    for (setting, want) in [("1", true), ("true", true), ("0", false), ("false", false)] {
        let ctl = deployed(
            Ctl::with_token("http://127.0.0.1:1", None, "trial"),
            setting,
        );
        assert_eq!(ctl.drive_macs(&held).unwrap().required, want, "{setting}");
    }
    for setting in ["", " 1", "yes", "TRUE"] {
        let ctl = deployed(
            Ctl::with_token("http://127.0.0.1:1", None, "trial"),
            setting,
        );
        let e = ctl.drive_macs(&held).expect_err(setting);
        assert!(
            format!("{e:#}").contains("DRIVE_MAC_REQUIRED"),
            "{setting}: {e:#}"
        );
    }
}
