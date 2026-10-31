//! The token server's guards in the SQL itself, run by a real SQLite with control.sql
//! (`tests/sqlite_db.rs`, TESTREVIEW27): a voucher spent once, a payment landing between a read
//! and its write, the read-only holds of a bucket - each with the other writer interleaved where
//! the race is, not scripted as the answer the guard would give.

use serde_json::json;

use crate::drives::pending_tests::{body_of, call, T};
use crate::sqlite_db::{change_bucket, seed_drive, sqlite_service, Sqlite};
use crate::tests::ready;
use azlin_proto::control::ReadOnlyWhy;

const DAY: i64 = 86_400;

/// A voucher of one month for any tier, unspent: its code.
fn voucher(db: &Sqlite) -> String {
    let code = azlin_proto::voucher::generate();
    let n = azlin_proto::voucher::normalize(&code).expect("a code");
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel) values('{}', null, 1, 0, 'site')",
        azlin_proto::voucher::hash(&n)
    ));
    code
}

fn redeem_on_drive(code: &str) -> crate::Request {
    let body = json!({"code": code, "drive_id": "d_x"}).to_string();
    call("POST", "/v1/vouchers/redeem", &body)
}

fn period(db: &Sqlite) -> i64 {
    db.column("select period_until from drives where id = 'd_x'")[0]
        .as_deref()
        .and_then(|p| p.parse().ok())
        .expect("a period")
}

/// `(read_only, read_only_reason)` of the bucket row the nodes read.
fn bucket_state(db: &Sqlite) -> (String, Option<String>) {
    let ro = db.column("select read_only from buckets where name = 'd-x'")[0]
        .clone()
        .unwrap_or_default();
    let why = db.column("select read_only_reason from buckets where name = 'd-x'")[0].clone();
    (ro, why)
}

/// A voucher redeemed twice on a drive adds its month once: the second finds it spent.
#[test]
fn a_voucher_redeemed_twice_adds_its_month_once() {
    let (svc, db) = sqlite_service();
    let paid = T + 30 * DAY;
    seed_drive(&db, "active", paid, T);
    let code = voucher(&db);
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let once = period(&db);
    assert_eq!(
        once,
        paid + 30 * DAY,
        "the month added to the period as it stood"
    );
    let r = ready(svc.handle(redeem_on_drive(&code), T + 60));
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "voucher_invalid");
    assert_eq!(period(&db), once, "added once");
    assert_eq!(db.count("from vouchers where redeemed = 1"), 1);
}

/// TESTREVIEW27: a voucher spent by another request between this one's lookup and its write
/// adds nothing: the spend is guarded in the transaction (it changed no row), so the days, the
/// kept answer and the spend are all left out.
#[test]
fn a_voucher_spent_meanwhile_adds_no_days() {
    let (svc, db) = sqlite_service();
    let paid = T + 30 * DAY;
    seed_drive(&db, "active", paid, T);
    let code = voucher(&db);
    // the other request's spend commits right before this one's transaction
    db.interleave(
        "update vouchers set redeemed = 1",
        "update vouchers set redeemed = 1",
    );
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "voucher_invalid");
    assert_eq!(period(&db), paid, "no days added");
    assert_eq!(db.count("from idempotent_answers"), 0, "no answer kept");
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "spent once, by the other"
    );
}

/// TESTREVIEW27: paying an unpaid, read-only drive makes it writable again - its bucket's unpaid
/// hold is lifted.
#[test]
fn a_month_paid_on_an_unpaid_read_only_drive_makes_it_writable() {
    let (svc, db) = sqlite_service();
    let lapsed = T - 20 * DAY;
    seed_drive(&db, "read_only", lapsed, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    assert_eq!(bucket_state(&db).0, "1");
    let code = voucher(&db);
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(bucket_state(&db).0, "0", "writable again");
    let status = db.column("select status from drives where id = 'd_x'");
    assert_eq!(status[0].as_deref(), Some("active"));
}

/// ARCH27 K1-1 on Turso's SQL: a month paid on a drive the operator froze lifts the unpaid hold
/// only - the operator's freeze stays, signed, and names the row. Before, the paid path wrote the
/// row writable.
#[test]
fn k1_1_a_payment_leaves_an_operators_freeze_on_the_bucket() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", T - 20 * DAY, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Operator));
    let code = voucher(&db);
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("operator".to_string())),
        "the operator's freeze stays"
    );
    let holds = db.column("select read_only_holds from buckets where name = 'd-x'");
    assert_eq!(
        holds[0].as_deref(),
        Some("operator"),
        "the unpaid hold is lifted"
    );
}

/// ARCH27 K2-18 on Turso's SQL: a payment that lands between a refresh's read of the drive
/// (unpaid past its grace) and its step to read-only keeps the drive writable - the step is
/// guarded by the period it read, and the bucket's unpaid hold goes only with it. Before, the
/// step had no period guard and the bucket was held from the stale read.
#[test]
fn k2_18_a_payment_landing_before_the_refreshs_step_keeps_the_drive_writable() {
    let (svc, db) = sqlite_service();
    let lapsed = T - 20 * DAY;
    seed_drive(&db, "active", lapsed, T);
    let paid = T + 30 * DAY;
    db.interleave(
        "update drives set status = 'read_only'",
        &format!("update drives set period_until = {paid} where id = 'd_x'"),
    );
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let status = db.column("select status from drives where id = 'd_x'");
    assert_eq!(
        status[0].as_deref(),
        Some("active"),
        "the paid drive stays active"
    );
    assert_eq!(bucket_state(&db).0, "0", "its bucket stays writable");
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_x' and action = 'read_only'"),
        0,
        "no read-only step logged"
    );
    // without the payment the step is taken: the control
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", lapsed, T);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let status = db.column("select status from drives where id = 'd_x'");
    assert_eq!(status[0].as_deref(), Some("read_only"));
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string()))
    );
}

/// The unique index on payment events (RF5): a provider's event recorded twice is refused by
/// the database itself, whatever the code before it checked.
#[test]
fn a_provider_event_is_recorded_once_by_the_database() {
    let (_, db) = sqlite_service();
    let insert = "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values(1, 'ck_1', 'paid', 599, 'in_1')";
    db.exec(insert);
    let twice = db.try_exec(insert);
    assert!(
        twice.as_ref().is_err_and(|e| e.contains("UNIQUE")),
        "the second is refused: {twice:?}"
    );
    assert_eq!(db.count("from payment_events"), 1);
    // events without a provider key (a decline in words) are not limited
    let plain = "insert into payment_events(at, checkout_id, kind, amount_cents, reason) values(1, 'ck_1', 'declined', 0, 'x')";
    db.exec(plain);
    db.exec(plain);
    assert_eq!(db.count("from payment_events where kind = 'declined'"), 2);
}
