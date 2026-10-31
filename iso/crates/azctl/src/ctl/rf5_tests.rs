//! ARCH27 RF5, Turso write discipline: a write that depends on what was read holds only together
//! with it. A compare-and-set and the checks of a transaction (`hrana::Tx`) run here against the
//! local stand-in's SQLite, which runs Hrana's batches as Turso does; two writers are interleaved
//! by hand between one's read and its write.

use azlin_proto::args;
use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::hrana::{Check, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;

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
            Err(e @ TxError::Failed(_)) => assert!(!e.maybe_applied(), "{e}"),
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
    ctl.bucket_create("d-x", &block, 1 << 30, false, 14)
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
        ctl.bucket_set("d-x", None, None, Some(5 << 30), None)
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
        assert_eq!(row.bucket.quota_bytes, 5 << 30, "B's change stands");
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
            900,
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
            900,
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
        azlin_token::ban::ban_drive(&ctl.client, &m, "d_x", "d-x", "spam", 5_000, "op", 900, &[])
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
