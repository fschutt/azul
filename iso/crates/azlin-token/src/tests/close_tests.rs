//! A drive is erased by its owner's word and by nothing else, and only when two databases say so.

use azlin_contract::ClosingState;
use ed25519_dalek::SigningKey;
use serde_json::{json, Value};

use super::{Closing, Now, FOLLOW_SECS, LATE_SECS};
use crate::drives::pending_tests::{body_of, call, T};
use crate::races_sqlite_tests::recovery_key;
use crate::sqlite_db::{seed_drive, sqlite_service, Sqlite};
use crate::tests::{post, ready};
use crate::{Response, Service};

const DAY: i64 = 86_400;

fn kit() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

/// A paid drive `d_x` with the recovery key `rk_kit`.
fn drive() -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 300 * DAY, T);
    db.exec(&recovery_key("rk_kit", &kit(), "kit"));
    (svc, db)
}

fn signed(k: &SigningKey, what: &str, nonce: &str) -> String {
    let signature = azlin_proto::keys::ed::sign_b64(k, format!("{what}:d_x:{nonce}").as_bytes());
    json!({"nonce": nonce, "signature": signature}).to_string()
}

fn close(svc: &Service<Sqlite>, k: &SigningKey, nonce: &str, now: i64) -> Response {
    ready(svc.handle(
        post("/v1/drives/d_x/close", &signed(k, "close", nonce)),
        now,
    ))
}

const NONCE: &str = "nonce-0123456789abcdef";

/// The drive closing since [`T`]: its receipt and the day it is erased.
fn closing() -> (Service<Sqlite>, Sqlite, String, i64) {
    let (svc, db) = drive();
    let r = close(&svc, &kit(), NONCE, T);
    let said = body_of(&r);
    assert_eq!(
        (r.status, said["state"].as_str()),
        (202, Some("cooling_off")),
        "{said}"
    );
    let erase_at = one(&db, "select erase_at from drive_closings")
        .parse()
        .expect("a time");
    (
        svc,
        db,
        said["receipt"].as_str().expect("a receipt").to_string(),
        erase_at,
    )
}

fn one(db: &Sqlite, sql: &str) -> String {
    db.column(sql)
        .first()
        .cloned()
        .flatten()
        .unwrap_or_default()
}

fn tick(svc: &Service<Sqlite>, now: i64) {
    assert!(ready(super::tick(svc, Now::new(now))).is_ok());
}

fn state_of(svc: &Service<Sqlite>, receipt: &str, now: i64) -> Value {
    let mut ask = post(&format!("/v1/closings/{receipt}"), "");
    ask.method = "GET".into();
    body_of(&ready(svc.handle(ask, now)))
}

fn deleted(db: &Sqlite) -> bool {
    !one(db, "select deleted_at from buckets where name = 'd-x'").is_empty()
}

#[test]
fn only_a_recovery_key_closes_a_drive() {
    let (svc, db) = drive();
    // a device's token alone, which a thief's laptop has
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/close", "{}"), T));
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (403, Some("recovery_key_required"))
    );
    let thief = SigningKey::from_bytes(&[9; 32]);
    assert_eq!(close(&svc, &thief, NONCE, T).status, 401);
    // a signature that the key made for something else
    let body = signed(&kit(), "lockdown", NONCE);
    assert_eq!(
        ready(svc.handle(post("/v1/drives/d_x/close", &body), T)).status,
        401
    );
    assert_eq!(db.count("from drive_closings"), 0);
    assert_eq!(close(&svc, &kit(), NONCE, T).status, 202);
    assert_eq!(
        close(&svc, &kit(), NONCE, T + 1).status,
        409,
        "a nonce counts once"
    );
}

/// From the owner's word to the end, day by day.
#[test]
fn a_closed_drive_cools_off_then_is_erased_and_leaves_a_receipt() {
    let (svc, db, receipt, erase_at) = closing();
    assert_eq!(
        erase_at,
        azlin_proto::time::day_start(T) + 15 * DAY,
        "14 whole days"
    );
    // it can be read and not written, and every device sees why
    assert_eq!(one(&db, "select read_only_reason from buckets"), "closing");
    let info = body_of(&ready(
        svc.handle(call("GET", "/v1/drives/d_x", ""), T + DAY),
    ));
    assert_eq!(info["closing"]["state"], "cooling_off", "{info}");
    // asked again, it is the same closing
    let again = body_of(&close(&svc, &kit(), "nonce-fedcba9876543210", T + 60));
    assert_eq!(again["receipt"], receipt.as_str());
    tick(&svc, erase_at - 1);
    assert!(!deleted(&db));
    tick(&svc, erase_at);
    assert_eq!(state_of(&svc, &receipt, erase_at)["state"], "erasing");
    // marked so that the servers purge it at their next look, not in 30 days
    let since: i64 = one(&db, "select deleted_at from buckets")
        .parse()
        .expect("a time");
    assert!(erase_at - since > 30 * DAY);
    assert_eq!(
        db.count("from revocations where drive = 'd_x'"),
        1,
        "every credential is cut"
    );
    assert_eq!(
        db.count("from drive_tokens"),
        1,
        "the rows wait for the files"
    );
    db.exec("insert into period_tokens(nonce_hash, tier, drive) values('n1', '100GB', 'd_x')");
    let end = erase_at + 3 * DAY;
    tick(&svc, end);
    let over = state_of(&svc, &receipt, end);
    assert_eq!(over["state"], "erased", "{over}");
    assert!(over["erased_at"].is_string());
    for table in [
        "drive_tokens",
        "recovery_keys",
        "drive_members",
        "recovery_nonces",
        "lockdown_log",
    ] {
        assert_eq!(db.count(&format!("from {table}")), 0, "{table}");
    }
    assert_eq!(one(&db, "select status from drives"), "retired");
    assert_eq!(
        db.count("from period_tokens where drive is null"),
        1,
        "spent stays spent"
    );
    let mut holding = db.tables_holding("d_x");
    holding.sort();
    assert_eq!(holding, ["drive_closings", "drives", "revocations"]);
    assert_eq!(
        ready(svc.handle(call("GET", "/v1/drives/d_x", ""), end)).status,
        404
    );
    // the next tick has nothing to do
    tick(&svc, end + DAY);
    assert_eq!(state_of(&svc, &receipt, end + DAY)["state"], "erased");
}

#[test]
fn any_device_calls_it_off_and_the_drive_is_as_it_was() {
    let (svc, db, receipt, erase_at) = closing();
    let r = ready(svc.handle(
        call("POST", "/v1/drives/d_x/close/cancel", "{}"),
        erase_at - 60,
    ));
    assert_eq!(
        (r.status, body_of(&r)["state"].as_str()),
        (200, Some("cancelled"))
    );
    assert_eq!(one(&db, "select read_only from buckets"), "0");
    tick(&svc, erase_at + 10 * DAY);
    assert!(!deleted(&db));
    assert_eq!(state_of(&svc, &receipt, erase_at)["state"], "cancelled");
    let info = body_of(&ready(
        svc.handle(call("GET", "/v1/drives/d_x", ""), erase_at),
    ));
    assert!(info["closing"].is_null(), "{info}");
    // closed again later, it is a new closing with days of its own
    let later = erase_at + 20 * DAY;
    let again = body_of(&close(&svc, &kit(), "nonce-fedcba9876543210", later));
    assert_ne!(again["receipt"], receipt.as_str());
    // called off with the code, from a computer without the drive
    let body = signed(&kit(), "close-cancel", "nonce-aaaabbbbccccdddd");
    let r = ready(svc.handle(post("/v1/drives/d_x/close/cancel", &body), later + DAY));
    assert_eq!(r.status, 200, "{}", body_of(&r));
}

#[test]
fn it_is_too_late_once_the_days_are_over() {
    let (svc, db, _, erase_at) = closing();
    let cancel = |now| ready(svc.handle(call("POST", "/v1/drives/d_x/close/cancel", "{}"), now));
    let r = cancel(erase_at);
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (409, Some("not_closing"))
    );
    tick(&svc, erase_at);
    assert!(deleted(&db));
    // a drive that no one closes says the same
    let (svc, _) = drive();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/close/cancel", "{}"), T));
    assert_eq!(r.status, 409);
}

/// Somebody who can write `accounts` puts a closing there: made up, or a real one that was called off.
#[test]
fn a_closing_that_somebody_put_into_the_database_erases_nothing() {
    let (svc, db) = drive();
    let t = T - 30 * DAY;
    db.exec(&format!(
        "insert into drive_closings(drive, bucket, receipt, state, asked_at, erase_at, changed_at, proof_key, mac) \
         values('d_x', 'd-x', 'cl_made', 'cooling_off', {t}, {}, {t}, 'recovery_key:rk_kit', 'g0:00')",
        T - DAY
    ));
    tick(&svc, T);
    assert!(!deleted(&db), "made up");
    assert_eq!(one(&db, "select read_only from buckets"), "0");

    let (svc, db, receipt, erase_at) = closing();
    let real = db.column("select state || '|' || changed_at || '|' || mac from drive_closings")[0]
        .clone()
        .unwrap();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/close/cancel", "{}"), T + DAY));
    assert_eq!(r.status, 200);
    let mut parts = real.splitn(3, '|');
    let (state, changed, mac) = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap(),
    );
    db.exec(&format!(
        "update drive_closings set state = '{state}', changed_at = {changed}, mac = '{mac}'"
    ));
    assert_eq!(
        state_of(&svc, &receipt, T + 2 * DAY)["state"],
        "cooling_off",
        "its seal is a true one"
    );
    tick(&svc, T + 3 * DAY);
    tick(&svc, erase_at + DAY);
    assert!(
        !deleted(&db),
        "the bucket, signed in the other database, is not held for a closing"
    );
    assert_eq!(one(&db, "select read_only from buckets"), "0");
}

/// Both rows of a closing that was called off are put back, true seals and all: the servers refuse the bucket's as
/// older than what they saw, whatever is signed on top of it, and days later nothing begins at all.
#[test]
fn both_rows_of_a_called_off_closing_put_back_reach_no_server() {
    let (svc, db, _, erase_at) = closing();
    let keep = "create table kept_c as select * from drive_closings; create table kept_b as select * from buckets";
    db.exec(keep);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/close/cancel", "{}"), T + DAY));
    assert_eq!(r.status, 200);
    let version = |db: &Sqlite| {
        one(db, "select version from buckets")
            .parse::<i64>()
            .expect("a version")
    };
    let seen = version(&db);
    let back = "delete from drive_closings; insert into drive_closings select * from kept_c; \
                delete from buckets; insert into buckets select * from kept_b";
    db.exec(back);
    tick(&svc, erase_at + LATE_SECS.to_i64());
    assert!(!deleted(&db), "too late to begin");
    tick(&svc, erase_at);
    assert!(
        version(&db) < seen,
        "a server that saw {seen} refuses {}",
        version(&db)
    );
}

/// A closing whose day was missed erases nothing any more: its owner asks again, or calls it off.
#[test]
fn a_closing_that_missed_its_day_is_asked_again_or_called_off() {
    let (svc, db, receipt, erase_at) = closing();
    let late = erase_at + LATE_SECS.to_i64();
    tick(&svc, late);
    assert!(!deleted(&db));
    let again = body_of(&close(&svc, &kit(), "nonce-fedcba9876543210", late));
    assert_ne!(again["receipt"], receipt.as_str(), "with days of its own");
    let (svc, db, _, _) = closing();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/close/cancel", "{}"), late));
    assert_eq!(r.status, 200);
    assert_eq!(one(&db, "select read_only from buckets"), "0");
}

/// The bucket's row could not be written: the owner's next request or the next tick does it.
#[test]
fn a_step_that_failed_is_done_by_the_next_one() {
    let (svc, db) = drive();
    db.fail_once("update buckets set");
    assert!(close(&svc, &kit(), NONCE, T).status >= 500);
    db.assert_spent();
    assert_eq!(db.count("from drive_closings"), 1);
    assert_eq!(one(&db, "select read_only from buckets"), "0");
    // a hold is set by the owner's own request only, so he asks again
    tick(&svc, T + 300);
    assert_eq!(one(&db, "select read_only from buckets"), "0");
    assert_eq!(
        close(&svc, &kit(), "nonce-fedcba9876543210", T + 360).status,
        200
    );
    assert_eq!(one(&db, "select read_only_reason from buckets"), "closing");
    let erase_at: i64 = one(&db, "select erase_at from drive_closings")
        .parse()
        .expect("a time");
    db.fail_once("update buckets set");
    assert!(ready(super::tick(&svc, Now::new(erase_at))).is_err());
    assert!(!deleted(&db));
    tick(&svc, erase_at + 300);
    assert!(deleted(&db));
    // a call-off whose bucket stayed held
    let (svc, db, _, _) = closing();
    db.fail_once("update buckets set");
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/close/cancel", "{}"), T + DAY));
    assert!(r.status >= 500);
    tick(&svc, T + DAY + 300);
    assert_eq!(one(&db, "select read_only from buckets"), "0");
    assert!(FOLLOW_SECS.to_i64() > DAY);
}

/// A drive in offline storage is closed as well; the disk is somebody's work, and the closing waits for it.
#[test]
fn a_copy_on_a_disk_waits_for_the_person_who_erases_it() {
    let (svc, db, receipt, erase_at) = closing();
    db.exec(&format!(
        "insert into drive_archives(drive, bucket, locked_at, state, disk_label, disk_path, exported_at) values('d_x', 'd-x', {T}, 'locked', 'AZ-COLD-07', 'd_x-2026', {T})"
    ));
    tick(&svc, erase_at);
    let end = erase_at + 3 * DAY;
    tick(&svc, end);
    assert_eq!(state_of(&svc, &receipt, end)["state"], "offline_copy_left");
    let accounts = &svc.dbs.accounts;
    let left = ready(super::offline_copies(accounts)).expect("the list");
    assert_eq!(
        left,
        [("d_x".to_string(), "AZ-COLD-07 d_x-2026".to_string())]
    );
    let masters = svc.config().masters();
    let erased = |now| {
        ready(super::offline_erased(
            accounts,
            &masters,
            "d_x",
            Now::new(now),
        ))
        .expect("it answers")
    };
    assert!(erased(end + DAY));
    assert!(!erased(end + DAY), "once");
    assert_eq!(state_of(&svc, &receipt, end + DAY)["state"], "erased");
    assert_eq!(db.count("from drive_archives"), 0);
}

/// The seal covers every field that decides, and a drive that nobody pays for is not closed by it.
#[test]
fn the_seal_covers_the_row_and_not_paying_closes_nothing() {
    let base = Closing {
        drive: "d_x".into(),
        bucket: "d-x".into(),
        receipt: "cl_1".into(),
        state: ClosingState::CoolingOff,
        asked_at: Now::new(1),
        erase_at: Now::new(2),
        erased_at: None,
        changed_at: Now::new(3),
        proof: "recovery_key:rk".into(),
    };
    let others = [
        Closing {
            drive: "d_y".into(),
            ..base.clone()
        },
        Closing {
            bucket: "d-y".into(),
            ..base.clone()
        },
        Closing {
            receipt: "cl_2".into(),
            ..base.clone()
        },
        Closing {
            state: ClosingState::Erasing,
            ..base.clone()
        },
        Closing {
            asked_at: Now::new(0),
            ..base.clone()
        },
        Closing {
            erase_at: Now::new(1),
            ..base.clone()
        },
        Closing {
            erased_at: Some(Now::new(2)),
            ..base.clone()
        },
        Closing {
            changed_at: Now::new(4),
            ..base.clone()
        },
        Closing {
            proof: "x".into(),
            ..base.clone()
        },
    ];
    for other in others {
        assert_ne!(other.msg(), base.msg(), "{other:?}");
    }
    let (svc, db) = drive();
    db.exec(&format!(
        "update drives set period_until = {}",
        T - 4000 * DAY
    ));
    tick(&svc, T);
    assert_eq!(db.count("from drive_closings"), 0);
    assert!(!deleted(&db));
}
