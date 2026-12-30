//! The token server's guards against a write that lands between a request's read and its own
//! write, on Turso's SQL (TESTREVIEW27, TURSO27 P2): each test runs the request on the real
//! SQLite stand-in (`tests/sqlite_db.rs`) with the other writer's statements committed right
//! before the guarded transaction (`Sqlite::interleave`), so the guard's own SQL and arguments
//! decide - not a script answering it with the empty result it would give. Each has its control:
//! the same request without the other writer does its write.

use ed25519_dalek::SigningKey;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, T};
use crate::grant_tests::{keyed, KEY};
use crate::sqlite_db::{
    change_bucket, priced_sqlite, seed_drive, seed_second_drive, sqlite_service, unwritable_bucket,
    Sqlite,
};
use crate::tests::{post, ready};
use azlin_proto::control::{ReadOnlyWhy, Revocation};
use azlin_proto::creds::{self, Principal};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{self, FamilyRow};

const DAY: i64 = 86_400;

pub(crate) fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// A paid, active drive `d_x` with its owner's device.
pub(crate) fn paid_drive() -> (crate::Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * DAY, T);
    (svc, db)
}

pub(crate) fn one(db: &Sqlite, sql: &str) -> Option<String> {
    db.column(sql).first().cloned().flatten()
}

// ---- K2-19: the end of a ban's grace -------------------------------------------------------

/// Drive `d_x` banned until `until`, its ban MAC'd by the test master as `ban_drive` writes it.
fn banned(db: &Sqlite, until: i64) {
    let mac = rowsig::row_mac(&master(), &rowsig::ban_msg("d_x", "spam", until));
    db.exec(&format!(
        "update drives set ban_reason = 'spam', ban_until = {until}, ban_mac = '{mac}' where id = 'd_x'"
    ));
}

/// ARCH27 K2-19 on Turso's SQL: an unban that commits between the tick's query (the grace is
/// over) and its write marks nothing: the bucket keeps no `deleted_at` (the leader would purge it
/// 30 days later), no credential is cut, nothing is logged. The control, without the unban, marks
/// the bucket deleted at the grace's end.
#[test]
fn k2_19_a_ban_lifted_after_the_ticks_query_marks_nothing() {
    let until = T - 60;
    let deleted = |db: &Sqlite| one(db, "select deleted_at from buckets where name = 'd-x'");
    let (svc, db) = paid_drive();
    banned(&db, until);
    db.interleave(
        "insert into revocations",
        "update drives set ban_reason = null, ban_until = null, ban_mac = null where id = 'd_x'",
    );
    let done = ready(crate::ban::lock_bans(&svc, T));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    assert_eq!(
        deleted(&db),
        None,
        "the unbanned bucket is not marked deleted"
    );
    assert_eq!(db.count("from revocations"), 0, "nothing cut");
    assert_eq!(db.count("from lockdown_log where action = 'ban_locked'"), 0);
    // the control: the ban still there, the bucket marked at the grace's end
    let (svc, db) = paid_drive();
    banned(&db, until);
    ready(crate::ban::lock_bans(&svc, T)).expect("locked");
    assert_eq!(deleted(&db), Some(until.to_string()));
    assert_eq!(db.count("from revocations"), 1);
}

/// MONEY-APPS-14, the ban (`lock_bans`): the tick returned at the first ban whose bucket would not
/// change - here the row of a reason only a newer build knows - so the bans behind it were never
/// locked: their buckets not marked deleted, their credentials not cut, while every tick met the
/// same drive first. The failing ban is the tick's error and writes nothing; the one behind it is
/// locked as in the control above.
#[test]
fn x_delta_money_apps_14_one_ban_whose_bucket_will_not_change_does_not_stop_the_others() {
    let until = T - 60;
    let (svc, db) = paid_drive();
    seed_second_drive(&db, "active", T + 30 * DAY, T);
    banned(&db, until);
    let mac = rowsig::row_mac(&master(), &rowsig::ban_msg("d_y", "spam", until));
    db.exec(&format!(
        "update drives set ban_reason = 'spam', ban_until = {until}, ban_mac = '{mac}' where id = 'd_y'"
    ));
    unwritable_bucket(&db, "d-x");
    let done = ready(crate::ban::lock_bans(&svc, T));
    assert!(done.is_err(), "the failure is the tick's");
    assert_eq!(
        one(&db, "select deleted_at from buckets where name = 'd-y'"),
        Some(until.to_string()),
        "the ban behind the failing one is locked"
    );
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_y' and action = 'ban_locked'"),
        1
    );
    assert_eq!(
        one(&db, "select deleted_at from buckets where name = 'd-x'"),
        None,
        "the failing one is left as it was"
    );
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_x' and action = 'ban_locked'"),
        0
    );
}

// ---- K2-21: a locked drive opened at once ----------------------------------------------------

/// Drive `d_x` locked (archived) on `T - 10 days` with its files still on the servers: its
/// archive row, its bucket held read-only for the lock.
fn locked_drive() -> (crate::Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "archived", T + 100 * DAY, T);
    db.exec(&format!(
        "insert into drive_archives(drive, bucket, locked_at, period_until, state) values('d_x', 'd-x', {}, {}, 'locked')",
        T - 10 * DAY,
        T + 100 * DAY
    ));
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Archived));
    (svc, db)
}

fn reopening() -> crate::archive::Reopen<'static> {
    crate::archive::Reopen {
        drive: "d_x",
        bucket: "d-x",
        period_until: T + 100 * DAY,
        pay_through: T + 90 * DAY,
        locked_at: T - 10 * DAY,
        live: true,
    }
}

/// ARCH27 K2-21 on Turso's SQL: `archive release-live` claims the live copy (`released_at`)
/// between the restore's read and its write: the drive does not open at once - it stays locked,
/// its bucket read-only, its archive row not restored. The control opens it.
#[test]
fn k2_21_a_drive_whose_live_copy_was_claimed_meanwhile_does_not_open_at_once() {
    let state = |db: &Sqlite| {
        (
            one(db, "select status from drives where id = 'd_x'"),
            one(db, "select read_only from buckets where name = 'd-x'"),
            one(db, "select state from drive_archives where drive = 'd_x'"),
        )
    };
    let (svc, db) = locked_drive();
    db.interleave(
        "update drive_archives set state = 'restored'",
        &format!("update drive_archives set released_at = {T} where drive = 'd_x'"),
    );
    let opened = ready(crate::archive::reopen(
        &svc.db,
        &svc.db,
        &master(),
        rowsig::DriveMacs::knob_only(&[master()]),
        &reopening(),
        "policy",
        T,
    ));
    assert_eq!(opened.ok(), Some(false), "not opened");
    assert_eq!(
        state(&db),
        (
            Some("archived".into()),
            Some("1".into()),
            Some("locked".into())
        )
    );
    let (svc, db) = locked_drive();
    let opened = ready(crate::archive::reopen(
        &svc.db,
        &svc.db,
        &master(),
        rowsig::DriveMacs::knob_only(&[master()]),
        &reopening(),
        "policy",
        T,
    ));
    assert_eq!(opened.ok(), Some(true), "the control opens");
    assert_eq!(
        state(&db),
        (
            Some("active".into()),
            Some("0".into()),
            Some("restored".into())
        )
    );
}

/// WO-1: the drive a restore opens is a signed row, written over the version read. A payment that
/// moved the drive between the read and the write (a signed write at the next version) is read
/// again: when it moved the period the restore was planned from the drive is not opened on the old
/// plan (asked again with the new period, it is), and when the row moved with the same fields
/// (a re-signing) the restore goes through at the next version.
#[test]
fn wo_1_a_reopened_drive_is_a_signed_row_and_a_moved_one_is_read_again() {
    use crate::drives::entitlement_tests::{row_of, trust};
    use crate::sqlite_db::{seeded, signed_drive_sql};
    let held = [master()];
    let reopen = |svc: &crate::Service<Sqlite>, it: &crate::archive::Reopen<'_>, at: i64| {
        ready(crate::archive::reopen(
            &svc.db,
            &svc.db,
            &master(),
            rowsig::DriveMacs::knob_only(&held),
            it,
            "policy",
            at,
        ))
    };
    // as the server writes it: the unsigned row of a drive from before the MACs becomes a signed one
    let (svc, db) = locked_drive();
    assert_eq!(reopen(&svc, &reopening(), T).ok(), Some(true));
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("active", 1, rowsig::DriveTrust::Signed)
    );
    // moved with the same fields: read again, opened at the next version
    let (svc, db) = locked_drive();
    db.exec(&signed_drive_sql(&seeded("archived", T + 100 * DAY), 1));
    db.interleave(
        "update drives set tier = ?",
        &signed_drive_sql(&seeded("archived", T + 100 * DAY), 2),
    );
    assert_eq!(reopen(&svc, &reopening(), T).ok(), Some(true));
    db.assert_spent();
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("active", 3, rowsig::DriveTrust::Signed)
    );
    // moved with a payment: not opened on the plan made from the old period; the plan made from
    // the new one opens it
    let (svc, db) = locked_drive();
    db.exec(&signed_drive_sql(&seeded("archived", T + 100 * DAY), 1));
    db.interleave(
        "update drives set tier = ?",
        &signed_drive_sql(&seeded("archived", T + 130 * DAY), 2),
    );
    assert_eq!(
        reopen(&svc, &reopening(), T).ok(),
        Some(false),
        "the old plan"
    );
    db.assert_spent();
    assert_eq!(row_of(&db).fields.status, "archived");
    let again = crate::archive::Reopen {
        period_until: T + 130 * DAY,
        ..reopening()
    };
    assert_eq!(
        reopen(&svc, &again, T + 60).ok(),
        Some(true),
        "the new plan"
    );
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("active", 3, rowsig::DriveTrust::Signed)
    );
    // a record a writer changed is no drive to open
    let (svc, db) = locked_drive();
    db.exec(&signed_drive_sql(&seeded("archived", T + 100 * DAY), 1));
    db.exec("update drives set tier = '10TB' where id = 'd_x'");
    let failed = reopen(&svc, &reopening(), T);
    assert!(failed.is_err(), "its record does not verify: {failed:?}");
    assert_eq!(row_of(&db).fields.status, "archived", "left as it is");
}

/// ARCH27 K3-3 on Turso's SQL: a restore whose bucket write fails leaves the drive locked -
/// archived, its bucket read-only, its archive row not restored - so the next try opens it whole.
/// Before, the drive turned active first and its bucket stayed locked for good: the next try found
/// an open drive and returned early. A paid drive must never stay locked.
#[test]
fn k3_3_a_reopen_whose_bucket_write_fails_is_opened_by_the_next_try() {
    let state = |db: &Sqlite| {
        (
            one(db, "select status from drives where id = 'd_x'"),
            one(db, "select read_only from buckets where name = 'd-x'"),
            one(db, "select state from drive_archives where drive = 'd_x'"),
        )
    };
    let (svc, db) = locked_drive();
    db.fail_once("update buckets set");
    let failed = ready(crate::archive::reopen(
        &svc.db,
        &svc.db,
        &master(),
        rowsig::DriveMacs::knob_only(&[master()]),
        &reopening(),
        "policy",
        T,
    ));
    assert!(failed.is_err(), "the bucket write failed: {failed:?}");
    assert_eq!(
        state(&db),
        (
            Some("archived".into()),
            Some("1".into()),
            Some("locked".into())
        ),
        "nothing of the reopen"
    );
    let opened = ready(crate::archive::reopen(
        &svc.db,
        &svc.db,
        &master(),
        rowsig::DriveMacs::knob_only(&[master()]),
        &reopening(),
        "policy",
        T + 60,
    ));
    assert_eq!(opened.ok(), Some(true), "the next try opens it");
    assert_eq!(
        state(&db),
        (
            Some("active".into()),
            Some("0".into()),
            Some("restored".into())
        )
    );
}

/// ARCH27 K3-1 on Turso's SQL (TESTREVIEW27 ban_tests.rs:259): an unban after the grace takes
/// back the deletion the grace's end marked on the bucket (the leader would purge it 30 days
/// later). Its bucket write failing leaves the ban whole, so the unban run again still knows the
/// ban's end and clears the deletion. Before, the drive's ban was cleared first: the run again
/// read no ban and could never take the deletion back.
#[test]
fn k3_1_an_unban_after_the_grace_whose_bucket_write_failed_clears_the_deletion_when_run_again() {
    let until = T - 60;
    let bucket = |db: &Sqlite| {
        (
            one(db, "select deleted_at from buckets where name = 'd-x'"),
            one(db, "select ban_until from buckets where name = 'd-x'"),
        )
    };
    let (svc, db) = paid_drive();
    banned(&db, until);
    ready(crate::ban::lock_bans(&svc, T)).expect("the grace's end");
    assert_eq!(bucket(&db).0, Some(until.to_string()), "marked deleted");
    db.fail_once("update buckets set");
    let failed = ready(crate::ban::unban_drive(
        &svc.db,
        &master(),
        "d_x",
        "d-x",
        "operator",
        T + 60,
    ));
    assert!(failed.is_err(), "the bucket write failed");
    assert_eq!(
        one(&db, "select ban_until from drives where id = 'd_x'"),
        Some(until.to_string()),
        "the ban stays whole"
    );
    assert_eq!(bucket(&db).0, Some(until.to_string()));
    ready(crate::ban::unban_drive(
        &svc.db,
        &master(),
        "d_x",
        "d-x",
        "operator",
        T + 120,
    ))
    .expect("the unban run again");
    assert_eq!(bucket(&db), (None, None), "the deletion taken back");
    assert_eq!(
        one(&db, "select ban_until from drives where id = 'd_x'"),
        None
    );
}

/// TESTREVIEW27 (archive_tests.rs:898, :490): an archived drive whose token families were all
/// forgotten (the retention drops an unpaid drive's idle families after 120 days) comes back with
/// its recovery code alone, end to end on Turso's SQL. The recovery-key lockdown makes a pending
/// family and answers its token; while the 48 h notice runs that token gets no archive challenge
/// (the lockdown can still be called off); once the notice ends and the family is handed over as
/// the owner's, the same token gets the challenge - the proof and the payment follow (the
/// archive tests). Before, the test stopped at the scripted hand-over.
#[test]
fn an_archived_drive_without_families_gets_its_archive_challenge_through_its_recovery_code() {
    let (svc, db) = locked_drive();
    db.exec("delete from drive_tokens");
    let kit = key(3);
    db.exec(&recovery_key("rk_kit", &kit, "kit"));
    let nonce = "nonce-0123456789abcdef";
    let sig = azlin_proto::keys::ed::sign_b64(&kit, format!("lockdown:d_x:{nonce}").as_bytes());
    let body = json!({"nonce": nonce, "signature": sig}).to_string();
    let r = ready(svc.handle(post("/v1/drives/d_x/lockdown", &body), T));
    assert_eq!(r.status, 202, "{}", body_of(&r));
    let token = body_of(&r)["drive_token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        token.starts_with("dt_"),
        "the pending family's token: {}",
        body_of(&r)
    );
    let challenge = |at: i64| {
        let req = crate::Request {
            headers: vec![("authorization".into(), format!("Bearer {token}"))],
            ..post("/v1/drives/d_x/archive/challenge", "{}")
        };
        ready(svc.handle(req, at))
    };
    let r = challenge(T + 60);
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lockdown_pending");
    ready(crate::drives::finish_pending_lockdowns(&svc, T + 3 * DAY)).expect("handed over");
    let member = one(
        &db,
        "select member from drive_tokens where revoked_at is null",
    );
    assert_eq!(
        member.as_deref(),
        Some("owner"),
        "the pending family is the owner's"
    );
    let r = challenge(T + 3 * DAY + 60);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let c = body_of(&r)["challenge"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(c.starts_with("ac1.d_x."), "{c}");
}

/// ARCH27 K3-2 on Turso's SQL (TESTREVIEW27 ban_tests.rs:195): a ban is one transaction. Its
/// bucket row failing leaves no part of it - the drive not banned, no revocation, its long-lived
/// key and public link still live - never a drive that says banned while its bucket, keys and
/// links work; the ban run again writes it whole.
#[test]
fn k3_2_a_ban_whose_bucket_write_fails_leaves_nothing_and_is_whole_when_run_again() {
    let (svc, db) = paid_drive();
    db.exec(&format!(
        "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AKLIVE', 'd-x', 'x', 'rw', {}, {}); insert into public_links(id, bucket, object_key, created_at) values('l_1', 'd-x', 'a.txt', {})",
        T - DAY,
        T + 300 * DAY,
        T - DAY
    ));
    let state = |db: &Sqlite| {
        (
            one(db, "select ban_until from drives where id = 'd_x'"),
            one(db, "select ban_until from buckets where name = 'd-x'"),
            db.count("from revocations where drive = 'd_x'"),
            db.count("from access_keys where revoked_at is null"),
            db.count("from public_links where revoked_at is null"),
        )
    };
    let until = T + 7 * DAY;
    let ban = |at: i64| {
        ready(crate::ban::ban_drive(
            &svc.db,
            &master(),
            "d_x",
            "d-x",
            "abuse",
            until,
            "ctl",
            azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(at),
            &[],
        ))
    };
    db.fail_once("update buckets set");
    assert!(ban(T).is_err(), "the bucket row failed");
    assert_eq!(state(&db), (None, None, 0, 1, 1), "no part of the ban");
    ban(T + 60).expect("the ban run again");
    assert_eq!(
        state(&db),
        (Some(until.to_string()), Some(until.to_string()), 1, 0, 0),
        "the ban whole: drive, bucket, credentials, keys and links"
    );
}

/// ARCH27 K2-16, a kept answer's found-means-repeat branch (TESTREVIEW27 redeem_tests.rs:428):
/// a voucher redeemed under an idempotency key whose transaction went in but whose answer was
/// lost finds its own kept answer and answers as written - the days added once, the voucher spent
/// once - and the same request again gets the same answer and changes nothing.
#[test]
fn k2_16_a_redeem_whose_answer_was_lost_is_answered_as_written() {
    let (svc, db) = paid_drive();
    let code = azlin_proto::voucher::generate();
    let n = azlin_proto::voucher::normalize(&code).expect("a code");
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel) values('{}', null, 1, 0, 'site')",
        azlin_proto::voucher::hash(&n)
    ));
    let redeem = || {
        let body = json!({"code": code, "drive_id": "d_x"}).to_string();
        ready(svc.handle(keyed(call("POST", "/v1/vouchers/redeem", &body), KEY), T))
    };
    let period = |db: &Sqlite| one(db, "select period_until from drives where id = 'd_x'");
    db.lose_answer_once("insert into idempotent_answers");
    let r = redeem();
    assert_eq!(r.status, 200, "answered as written: {}", body_of(&r));
    db.assert_spent();
    let added = Some((T + 60 * DAY).to_string());
    assert_eq!(period(&db), added, "the month added once");
    assert_eq!(db.count("from vouchers where redeemed = 1"), 1);
    let again = redeem();
    assert_eq!(again.status, 200, "{}", body_of(&again));
    assert_eq!(body_of(&again), body_of(&r), "the same answer");
    assert_eq!(period(&db), added, "nothing twice");
    assert_eq!(db.count("from idempotent_answers"), 1);
}

// ---- K2-14, K2-10: a long-lived key ----------------------------------------------------------

/// `POST /v1/drives/d_x/keys` of the owner's device, a key that writes.
fn ask_key(svc: &crate::Service<Sqlite>) -> crate::Response {
    let body = json!({ "perms": "rw" }).to_string();
    ready(svc.handle(call("POST", "/v1/drives/d_x/keys", &body), T))
}

/// ARCH27 K2-14 on Turso's SQL: the asking device revoked (a lockdown) between the key's checks
/// and its insert: no key is made, the device is told it was removed. The control gets its key.
#[test]
fn k2_14_a_key_asked_by_a_device_revoked_meanwhile_is_not_made() {
    let (svc, db) = paid_drive();
    db.interleave(
        "insert into access_keys",
        &format!("update drive_tokens set revoked_at = {T} where family = 'f_p'"),
    );
    let r = ask_key(&svc);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "credentials_revoked");
    assert_eq!(db.count("from access_keys"), 0, "no key made");
    let (svc, db) = paid_drive();
    let r = ask_key(&svc);
    assert_eq!(r.status, 201, "the control: {}", body_of(&r));
    assert_eq!(db.count("from access_keys where bucket = 'd-x'"), 1);
}

/// ARCH27 K2-10 on Turso's SQL: a `block rekey` gives the block a new box key between the key's
/// seal and its insert: the key sealed to the old box key (which the fenced node holds) is not
/// made; the app is told to try again, and its next try seals to the new key.
#[test]
fn k2_10_a_key_sealed_to_a_box_key_a_rekey_replaced_is_not_made() {
    let (svc, db) = paid_drive();
    // the rekey writes the new key and signs the row again
    let there = ready(svc.db.query("select * from blocks where id = 1", vec![])).unwrap();
    let mut block = azlin_proto::control::rows::row_block(there.first().expect("the block"));
    block.box_pubkey = azlin_proto::keys::BoxKey::generate().public_b64();
    let sig = master().sign_row(&rowsig::block_msg(&block));
    db.interleave(
        "insert into access_keys",
        &format!(
            "update blocks set box_pubkey = '{}', sig = '{sig}' where id = 1",
            block.box_pubkey
        ),
    );
    let r = ask_key(&svc);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "try_again");
    assert_eq!(
        db.count("from access_keys"),
        0,
        "nothing sealed to the old key"
    );
    let r = ask_key(&svc);
    assert_eq!(r.status, 201, "the next try: {}", body_of(&r));
    assert_eq!(db.count("from access_keys"), 1);
}

// ---- K2-15: a device added -----------------------------------------------------------------

/// ARCH27 K2-15 on Turso's SQL: the asking device revoked between the add's checks and its
/// write: no family, no member, no kept answer; 401. The control adds the device.
#[test]
fn k2_15_a_device_added_by_a_device_revoked_meanwhile_is_not_added() {
    let add = |svc: &crate::Service<Sqlite>| {
        let body = json!({"member": "m_late"}).to_string();
        let req = keyed(call("POST", "/v1/drives/d_x/members", &body), KEY);
        ready(svc.handle(req, T))
    };
    let (svc, db) = paid_drive();
    db.interleave(
        "insert into idempotent_answers",
        &format!("update drive_tokens set revoked_at = {T} where family = 'f_p'"),
    );
    let r = add(&svc);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "credentials_revoked");
    assert_eq!(db.count("from drive_tokens"), 1, "no family made");
    assert_eq!(db.count("from drive_members where member = 'm_late'"), 0);
    assert_eq!(db.count("from idempotent_answers"), 0);
    let (svc, db) = paid_drive();
    let r = add(&svc);
    assert_eq!(r.status, 201, "the control: {}", body_of(&r));
    assert_eq!(db.count("from drive_members where member = 'm_late'"), 1);
    assert_eq!(db.count("from drive_tokens where member = 'm_late'"), 1);
}

// ---- K2-24: the recovery key replaced ----------------------------------------------------------

pub(crate) fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

pub(crate) fn public(k: &SigningKey) -> String {
    azlin_proto::b64(k.verifying_key().as_bytes())
}

/// A `recovery_keys` row of `d_x`, MAC'd as the server writes it.
pub(crate) fn recovery_key(id: &str, k: &SigningKey, label: &str) -> String {
    let pk = public(k);
    let mac = rowsig::row_mac(&master(), &rowsig::recovery_key_msg(id, "d_x", &pk, label));
    format!(
        "insert into recovery_keys(id, drive, pubkey, label, created_at, mac) values('{id}', 'd_x', '{pk}', '{label}', {}, '{mac}')",
        T - DAY
    )
}

/// ARCH27 K2-24 on Turso's SQL: the recovery key that consented to its replacement is removed -
/// another device's change put another key in its place - between the request's check and its
/// write. The replacement changes nothing: the other key stays, the new one is not written. The
/// control replaces the key.
#[test]
fn k2_24_a_replacement_consented_by_a_key_removed_meanwhile_changes_nothing() {
    let (passkey, other, new_kit) = (key(2), key(3), key(4));
    let body = || {
        let nonce = "nonce-fedcba9876543210";
        let what = format!("recovery:d_x:{}", public(&new_kit));
        let sig = azlin_proto::keys::ed::sign_b64(&passkey, format!("{what}:{nonce}").as_bytes());
        json!({"recovery_pubkey": public(&new_kit), "key_id": "rk_passkey",
               "nonce": nonce, "signature": sig})
        .to_string()
    };
    let replace = |svc: &crate::Service<Sqlite>| {
        ready(svc.handle(call("POST", "/v1/drives/d_x/recovery", &body()), T))
    };
    let pubkeys = |db: &Sqlite| db.column("select pubkey from recovery_keys order by id");
    let (svc, db) = paid_drive();
    db.exec(&recovery_key("rk_passkey", &passkey, "passkey"));
    db.interleave(
        "delete from recovery_keys where drive",
        &format!(
            "delete from recovery_keys where id = 'rk_passkey'; {}",
            recovery_key("rk_other", &other, "kit")
        ),
    );
    let r = replace(&svc);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(
        pubkeys(&db),
        vec![Some(public(&other))],
        "the other device's key stays, the new one is not written"
    );
    let (svc, db) = paid_drive();
    db.exec(&recovery_key("rk_passkey", &passkey, "passkey"));
    let r = replace(&svc);
    assert_eq!(r.status, 200, "the control: {}", body_of(&r));
    assert_eq!(pubkeys(&db), vec![Some(public(&new_kit))]);
}

// ---- the claim race ------------------------------------------------------------------------

pub(crate) const FIRST: &str = "dt_f_first.0.the-first-token-of-the-pool-drive";

/// Drive `d_x` picked up `claims` times, its claim ticket's row MAC'd, the window open.
pub(crate) fn claimable(claims: i64) -> (crate::Service<Sqlite>, Sqlite) {
    let (svc, db) = paid_drive();
    let hash = crate::token_hash(&crate::pool::claim_ticket(FIRST));
    let mac = rowsig::row_mac(&master(), &rowsig::claim_msg("d_x", &hash));
    db.exec(&format!(
        "insert into drive_claims(drive, ticket_hash, claims, until, mac) values('d_x', '{hash}', {claims}, {}, '{mac}')",
        T + DAY
    ));
    (svc, db)
}

fn pick_up(svc: &crate::Service<Sqlite>) -> crate::Response {
    let body = json!({ "ticket": crate::pool::claim_ticket(FIRST) }).to_string();
    ready(svc.handle(post("/v1/drives/d_x/claim", &body), T))
}

/// TESTREVIEW27 (claim_tests.rs:192) on Turso's SQL: two pick-ups at once at the last free one.
/// The other counts first, between this one's read and its write: this one's guarded count
/// changes no row and it mints nothing - no family, no member, no log - and is told to try
/// again. The control picks the drive up.
#[test]
fn a_pick_up_that_lost_the_race_mints_nothing() {
    let last = crate::pool::CLAIMS_MAX - 1;
    let (svc, db) = claimable(last);
    db.interleave(
        "update drive_claims set claims = claims + 1",
        "update drive_claims set claims = claims + 1 where drive = 'd_x'",
    );
    let r = pick_up(&svc);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "try_again");
    assert_eq!(db.count("from drive_tokens"), 1, "no family");
    assert_eq!(db.count("from drive_members"), 1, "no member");
    assert_eq!(db.count("from lockdown_log where action = 'claim'"), 0);
    assert_eq!(
        one(&db, "select claims from drive_claims"),
        Some(crate::pool::CLAIMS_MAX.to_string()),
        "the other's count alone"
    );
    let (svc, db) = claimable(last);
    let r = pick_up(&svc);
    assert_eq!(r.status, 201, "the control: {}", body_of(&r));
    assert_eq!(db.count("from drive_tokens"), 2);
    assert_eq!(db.count("from lockdown_log where action = 'claim'"), 1);
}

// ---- prices: the lock, one key -------------------------------------------------------------

use crate::price_tests::{at_most, decided, shown, with_price, T0};

/// A server selling ladder 1 (1 TB at 59.99 a year) and, since yesterday, ladder 2 (69.99), with
/// checkout `ck_old` of 1 TB on ladder 1 in `status`: the issue key that renews it.
fn renewable(status: &str, tier: &str) -> (crate::Service<Sqlite>, Sqlite, String) {
    let v2 = with_price(decided(2, T0 - DAY), "1TB", 699, 6999);
    let (svc, db) = priced_sqlite(&[(decided(1, 0), true), (v2, true)]);
    let (key, hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, ladder_version, currency, issue_key_hash) values('ck_old', '{tier}', 'sepa', 12, 5999, '{status}', {}, 1, 'EUR', '{hash}')",
        T0 - 300 * DAY
    ));
    (svc, db, key)
}

fn renew(svc: &crate::Service<Sqlite>, key: &str) -> crate::Response {
    let (_, public) = azlin_proto::claim::generate();
    let body = json!({
        "tier": "1TB", "method": "sepa", "months": 12, "country": "DE",
        "shown": at_most(5999, "EUR"), "claim_key": azlin_proto::b64(&public),
        "renews": {"checkout_id": "ck_old", "issue_key": key},
    });
    ready(svc.handle(post("/v1/checkout", &body.to_string()), T0))
}

/// TESTREVIEW27 (price_tests.rs:303) on Turso's SQL: a price lock renews once.
/// - Another renewal, paid, takes the lock between this one's read and its claim: the guarded
///   claim changes no row - 409 `lock_used`, no checkout made, the lock stays the other's.
/// - One whose lock a renewal that was never paid holds takes it over.
/// - A lock a paid renewal used, an unpaid earlier checkout and another tier renew nothing.
/// - The control renews at the locked price and holds the lock.
#[test]
fn a_price_lock_renews_once() {
    let renewed_by = |db: &Sqlite| one(db, "select renewed_by from checkouts where id = 'ck_old'");
    let other = |status: &str| {
        format!(
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at) values('ck_other', '1TB', 'sepa', 12, 5999, '{status}', {T0}); update checkouts set renewed_by = 'ck_other' where id = 'ck_old'"
        )
    };
    // the race: the other renewal, paid, claims the lock in between
    let (svc, db, key) = renewable("approved", "1TB");
    db.interleave("update checkouts set renewed_by", &other("approved"));
    let r = renew(&svc, &key);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lock_used");
    assert_eq!(db.count("from checkouts"), 2, "no checkout made");
    assert_eq!(renewed_by(&db).as_deref(), Some("ck_other"));
    // the other renewal never paid: its lock is given back to this one
    let (svc, db, key) = renewable("approved", "1TB");
    db.interleave("update checkouts set renewed_by", &other("pending"));
    let r = renew(&svc, &key);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let id = body_of(&r)["checkout_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(renewed_by(&db), Some(id));
    // used by a paid renewal before the read; an unpaid earlier checkout; another tier
    let (svc, db, key) = renewable("approved", "1TB");
    db.exec(&other("approved"));
    let r = renew(&svc, &key);
    assert_eq!(
        (r.status, body_of(&r)["error"].clone()),
        (409, json!("lock_used"))
    );
    for (status, tier, code, want) in [
        ("pending", "1TB", "not_paid", 409),
        ("approved", "100GB", "lock_tier", 400),
    ] {
        let (svc, db, key) = renewable(status, tier);
        let r = renew(&svc, &key);
        assert_eq!(r.status, want, "{code}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], code);
        assert_eq!(db.count("from checkouts"), 1, "{code}: no checkout made");
    }
    // the control: the locked price, the lock held by the renewal
    let (svc, db, key) = renewable("approved", "1TB");
    let r = renew(&svc, &key);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["amount_cents"], 5999, "ladder 1's price: {body}");
    assert_eq!(body["ladder_version"], 1);
    let id = body["checkout_id"].as_str().unwrap_or_default().to_string();
    assert_eq!(renewed_by(&db), Some(id));
}

/// Who can write the database gives himself an old price: a paid checkout of last year that was never sold here, or the old
/// price list on a real one. Neither carries the server's seal, so neither renews anything. The same real checkout, as the
/// server wrote it, does.
#[test]
fn a_price_that_somebody_gave_himself_is_not_renewed() {
    let strict = |change: &str| {
        let (svc, db, key) = renewable("approved", "1TB");
        svc.cfg.lock().unwrap().unsealed_rows_count = false;
        let master = crate::sqlite_db::master_of_these_tests();
        let settings = crate::tax_settings::Settings::default()
            .replace(&master, azlin_tax::Day::from_unix(T0));
        ready(svc.dbs.biz.commit(&settings)).expect("the tax settings");
        let old = "select * from checkouts where id = 'ck_old'";
        let rows = ready(svc.dbs.biz.query(old, vec![])).expect("the old checkout");
        let sold = crate::money_seal::Sale::of("ck_old", &rows.first().expect("one row"));
        let seal = crate::money_seal::seal(&master, &sold.msg());
        db.exec(&format!("update checkouts set mac = '{seal}'"));
        db.exec(&format!("update checkouts set {change}"));
        let r = renew(&svc, &key);
        (r.status, db.count("from checkouts"), body_of(&r))
    };
    let (status, checkouts, said) = strict("months = 12");
    assert_eq!((status, checkouts), (201, 2), "as it was sold: {said}");
    for change in [
        "mac = null",
        "ladder_version = 2",
        "ladder_version = null",
        "currency = 'PLN'",
        "amount_cents = 1",
    ] {
        let (status, checkouts, said) = strict(change);
        assert_eq!((status, checkouts), (500, 1), "{change}: {said}");
    }
}

/// The checkout that a renewal continues is gone when the renewal is paid. Nobody can say any more what its price was, or
/// whether another renewal had it. So the payment buys nothing and is no sale; it is money that goes back.
#[test]
fn a_renewal_with_a_missing_row_pays_nothing_out_and_books_nothing() {
    let (svc, db, key) = renewable("approved", "1TB");
    let r = renew(&svc, &key);
    let id = body_of(&r)["checkout_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(r.status, 201, "{}", body_of(&r));
    db.exec("delete from checkouts where id = 'ck_old'");
    let paid = ready(crate::payments::approve(&svc, &id, T0 + 60)).expect_err("not approved");
    assert_eq!(
        (paid.status, body_of(&paid)["error"].clone()),
        (409, json!("lock_used"))
    );
    let status = one(
        &db,
        &format!("select status from checkouts where id = '{id}'"),
    );
    assert_eq!(status.as_deref(), Some("declined"));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        0,
        "no sale"
    );
    assert_eq!(db.count("from signup_handoff"), 0, "no drive");
    // and a renewal that is asked for now finds nothing that it could continue
    assert_eq!(renew(&svc, &key).status, 404);
}

/// TESTREVIEW27 (price_tests.rs:685) on Turso's SQL: two tries of one checkout under one
/// idempotency key at the same moment. The second's lookup finds no kept answer; the first keeps
/// its answer before the second commits; the second's kept answer meets the first's primary key
/// (UNIQUE) and it answers the first's checkout - the app pays that one. (The second's own
/// pending checkout is answered to nobody and expires unpaid, as a try cut off before its answer
/// does.)
#[test]
fn two_checkouts_under_one_key_at_once_answer_the_first() {
    let (svc, db) = priced_sqlite(&[(decided(1, 0), true)]);
    let (_, public) = azlin_proto::claim::generate();
    let order = json!({
        "tier": "1TB", "method": "sepa", "months": 12, "country": "DE",
        "shown": shown(1, 5999, "EUR"), "claim_key": azlin_proto::b64(&public),
    })
    .to_string();
    let send = || ready(svc.handle(keyed(post("/v1/checkout", &order), KEY), T0));
    let first = send();
    assert_eq!(first.status, 201, "{}", body_of(&first));
    let first_id = body_of(&first)["checkout_id"].clone();
    // the second's lookup comes before the first's answer is kept ...
    db.exec(
        "create table held as select * from idempotent_answers; delete from idempotent_answers;",
    );
    // ... which is there by the time the second has made its checkout
    db.interleave(
        "insert into checkouts",
        "insert into idempotent_answers select * from held",
    );
    let second = send();
    assert_eq!(second.status, 201, "{}", body_of(&second));
    assert_eq!(
        body_of(&second)["checkout_id"],
        first_id,
        "the first checkout, not its own"
    );
    assert_eq!(body_of(&second), body_of(&first));
    assert_eq!(db.count("from idempotent_answers"), 1, "one answer kept");
    let made = db
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.starts_with("insert into checkouts"))
        .count();
    assert_eq!(made, 2, "the second made its own, answered to nobody");
    // and the same order once more is answered from the kept answer, making nothing
    let third = send();
    assert_eq!(body_of(&third)["checkout_id"], first_id);
    assert_eq!(db.count("from checkouts"), 2);
}

// ---- the share credentials of a drive that is cut ------------------------------------------

/// The shares drive `d_x` is in, signed as the server writes them: `s_1` from `d_y` it took (its
/// credentials live), `s_2` from `d_y` it never took, `s_3` from `d_z` revoked already, and `s_4`
/// it gave to `d_w`.
fn shares_of_d_x(db: &Sqlite) {
    use azlin_proto::control::ShareGrant;
    let grant =
        |id: &str, owner: &str, grantee: &str, accepted: Option<i64>, revoked: Option<i64>| {
            ShareGrant {
                id: id.into(),
                bucket: owner.replace('_', "-"),
                prefix: "team/".into(),
                owner_drive: owner.into(),
                grantee_drive: grantee.into(),
                perms: "ro".into(),
                cap_bytes: azlin_proto::units::ByteSize::new(0),
                created_at: T - DAY,
                accepted_at: accepted,
                revoked_at: revoked,
            }
        };
    for g in [
        grant("s_1", "d_y", "d_x", Some(T - DAY), None),
        grant("s_2", "d_y", "d_x", None, None),
        grant("s_3", "d_z", "d_x", Some(T - DAY), Some(T - 60)),
        grant("s_4", "d_x", "d_w", Some(T - DAY), None),
    ] {
        db.stmt(&rowsig::share_grant_insert(&master(), &g));
    }
}

/// The share credentials cut: `<owner drive> <member>` of every revocation of a share's member.
fn share_cuts(db: &Sqlite) -> Vec<Option<String>> {
    db.column(
        "select drive || ' ' || member from revocations where member like 'share:%' order by id",
    )
}

/// TESTREVIEW27 (share_tests.rs:439, shares.rs:409) on Turso's SQL: share credentials are minted
/// under the owner's drive, so a grantee that is banned, whose ban's grace ends, that is locked
/// down from a device or handed over by its recovery key would keep them for their 12 h - unless
/// each cuts them: one signed revocation of the share's member on the owner's drive, for the
/// share it took and holds and no other (the query that picks them runs, not a script), the
/// shares themselves left as they are. A recovery lockdown cuts them at its hand-over, not before.
#[test]
fn every_cut_of_a_grantee_cuts_the_share_credentials_it_holds() {
    let holds = vec![Some("d_y share:s_1".to_string())];
    let shares_stay = |db: &Sqlite| db.count("from share_grants where revoked_at is null");
    // a ban
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    ready(crate::ban::ban_drive(
        &svc.db,
        &master(),
        "d_x",
        "d-x",
        "abuse",
        T + 7 * DAY,
        "ctl",
        azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(T),
        &[],
    ))
    .expect("banned");
    assert_eq!(share_cuts(&db), holds, "the ban");
    assert_eq!(shares_stay(&db), 3);
    // the end of a ban's grace
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    banned(&db, T - 60);
    ready(crate::ban::lock_bans(&svc, T)).expect("the grace's end");
    assert_eq!(share_cuts(&db), holds, "the grace's end");
    // a lockdown from one of its devices
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(share_cuts(&db), holds, "the device lockdown");
    assert_eq!(shares_stay(&db), 3);
    // a recovery-key lockdown, at its hand-over
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    let kit = key(3);
    db.exec(&recovery_key("rk_kit", &kit, "kit"));
    let nonce = "nonce-0123456789abcdef";
    let sig = azlin_proto::keys::ed::sign_b64(&kit, format!("lockdown:d_x:{nonce}").as_bytes());
    let body = json!({"nonce": nonce, "signature": sig}).to_string();
    let r = ready(svc.handle(post("/v1/drives/d_x/lockdown", &body), T));
    assert_eq!(r.status, 202, "{}", body_of(&r));
    assert!(
        share_cuts(&db).is_empty(),
        "nothing cut while it may be called off"
    );
    ready(crate::drives::finish_pending_lockdowns(&svc, T + 3 * DAY)).expect("handed over");
    assert_eq!(share_cuts(&db), holds, "the hand-over");
}

/// TESTREVIEW27 (share_tests.rs:248): the owner's drive banned past its grace serves nothing more
/// of itself - its shares' credentials neither (403 `drive_banned`); within the grace the
/// grantee still gets them.
#[test]
fn a_share_of_an_owner_banned_past_its_grace_mints_nothing() {
    use azlin_proto::control::{Bucket, ShareGrant};
    let (svc, db) = paid_drive();
    let until = T + DAY;
    let mac = rowsig::row_mac(&master(), &rowsig::ban_msg("d_y", "abuse", until));
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at, ban_reason, ban_until, ban_mac) values('d_y', 'd-y', 1, '100GB', {}, 'active', {}, {}, 'abuse', {until}, '{mac}')",
        1i64 << 30,
        T + 30 * DAY,
        T - DAY
    ));
    let bucket = Bucket {
        name: "d-y".into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::new(1 << 30),
        read_only: false,
        canary: false,
        created_at: T - DAY,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: Some(until),
        read_only_reason: ReadOnlyWhy::Unpaid,
    };
    db.stmt(&rowsig::bucket_insert(&master(), &bucket));
    let share = ShareGrant {
        id: "s_1".into(),
        bucket: "d-y".into(),
        prefix: "team/".into(),
        owner_drive: "d_y".into(),
        grantee_drive: "d_x".into(),
        perms: "ro".into(),
        cap_bytes: azlin_proto::units::ByteSize::new(0),
        created_at: T - DAY,
        accepted_at: Some(T - DAY),
        revoked_at: None,
    };
    db.stmt(&rowsig::share_grant_insert(&master(), &share));
    let mint = |at: i64| {
        ready(svc.handle(
            call("POST", "/v1/drives/d_x/shares/s_1/credentials", "{}"),
            at,
        ))
    };
    let r = mint(T);
    assert_eq!(r.status, 200, "within the owner's grace: {}", body_of(&r));
    let r = mint(until + 60);
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "drive_banned");
}

// ---- X-DELTA-EDGE-1 (E12): a refresh that rotated before the removal committed ------------------

/// The token of the second device that [`a_drive_and_a_device_to_remove`] makes (family `f_d`).
const DOOMED: &str = "dt_f_d.0.the-doomed-devices-token";
/// The idempotency key of the removal request of a test (another than the member's add or the
/// lockdown's [`KEY`]).
const REMOVAL_KEY: &str = "DwwODQsKCQgHBgUEAwIBAA";

/// Drive `d_x` (paid, active) with its owner's device `f_p` and a second device: member `m_doomed`,
/// family `f_d` at [`DOOMED`], whose token it has presented before.
pub(crate) fn a_drive_and_a_device_to_remove() -> (crate::Service<Sqlite>, Sqlite) {
    let (svc, db) = paid_drive();
    let family = FamilyRow {
        family: "f_d".into(),
        drive: "d_x".into(),
        member: "m_doomed".into(),
        current_hash: crate::token_hash(DOOMED),
        generation: 0,
        used_hashes: String::new(),
        created_at: T - DAY,
        last_used_at: Some(T - DAY),
        revoked_at: None,
        current_used: true,
    };
    db.stmt(&azlin_proto::private::rows::family_insert(
        &master(),
        &family,
    ));
    db.exec(&format!(
        "insert into drive_members(drive, member, role, added_at) values('d_x', 'm_doomed', 'member', {})",
        T - DAY
    ));
    (svc, db)
}

/// A request to `path` of drive `d_x` with the token of a device.
fn as_device(method: &str, path: &str, token: &str) -> crate::Request {
    let mut r = call(method, path, "{}");
    r.headers = vec![("authorization".into(), format!("Bearer {token}"))];
    r
}

/// The doomed device's credential refresh.
fn refresh_as_doomed() -> crate::Request {
    as_device("POST", "/v1/drives/d_x/credentials", DOOMED)
}

/// The owner's device asks to remove the doomed one.
fn removal() -> crate::Request {
    keyed(
        call("DELETE", "/v1/drives/d_x/members/m_doomed", ""),
        REMOVAL_KEY,
    )
}

/// The owner's device asks for a lockdown.
fn lockdown_request() -> crate::Request {
    keyed(call("POST", "/v1/drives/d_x/lockdown", "{}"), KEY)
}

/// `req` handled at `now`.
fn handled(svc: &crate::Service<Sqlite>, req: crate::Request, now: i64) -> crate::Response {
    ready(svc.handle(req, now))
}

/// What the `credentials` of an answer allow, read as a node reads them: the key id names the
/// block and the epoch, the block secret derives from the test server's master, and the session
/// token is verified against it (as `ban::tests::principal_of` reads a refresh's).
pub(crate) fn principal_of(credentials: &J, now: i64) -> Principal {
    let akid = credentials["access_key_id"]
        .as_str()
        .expect("an access key id");
    let token = credentials["session_token"]
        .as_str()
        .expect("a session token");
    let (block, word, _) = creds::parse_access_key_id(akid).expect("an access key id");
    let secret = creds::derive_block_secret(master().key.expose(), block, word);
    creds::verify(&secret, akid, token, now).expect("credentials a node takes")
}

/// The `revocations` rows of the database, as a node's poll reads them.
pub(crate) fn revocation_rows(db: &Sqlite) -> Vec<Revocation> {
    let text = |col: &str| db.column(&format!("select {col} from revocations order by id"));
    let int = |col: &str| -> Vec<i64> {
        text(col)
            .into_iter()
            .map(|v| v.expect("a stamp").parse().expect("a number"))
            .collect()
    };
    let (drive, member) = (text("drive"), text("member"));
    let (not_before, created_at) = (int("not_before"), int("created_at"));
    (0..drive.len())
        .map(|i| Revocation {
            drive: drive[i].clone().expect("a drive"),
            member: member[i].clone(),
            not_before: not_before[i],
            created_at: created_at[i],
        })
        .collect()
}

/// X-DELTA-EDGE-1 (E12), the removal's side: a device is removed from another one. The removal
/// request began in second `T`; the doomed device's refresh began in `T + 1` (a device in a refresh
/// loop, or a Worker whose clock is a second ahead) and its rotation committed first - the family
/// was not revoked yet, so its compare-and-swap held - and then the removal committed. The
/// credentials that refresh minted carry `issued_at = T + 1`; a node refuses only credentials
/// issued at or before a revocation's `not_before`, and the removal stamped its row with the
/// second its request BEGAN: nothing covered them, and every node served the removed device for
/// the credentials' 12 h. The assertion is what a node asks (`creds::is_revoked`) of the
/// credentials the refresh minted and the rows the removal wrote. RED on the code that stamps a
/// revocation with the request's start second: `issued_at` T + 1 against `not_before` T.
#[test]
fn x_delta_edge_1_a_refresh_that_rotated_before_the_removal_committed_gets_no_surviving_credential()
{
    let (svc, db) = a_drive_and_a_device_to_remove();
    let refreshed = handled(&svc, refresh_as_doomed(), T + 1);
    assert_eq!(refreshed.status, 200, "{}", body_of(&refreshed));
    let minted = principal_of(&body_of(&refreshed)["credentials"], T + 1);
    assert_eq!(minted.member.as_deref(), Some("m_doomed"));
    assert_eq!(minted.issued_at, T + 1, "minted at its request's second");
    assert_eq!(
        one(
            &db,
            "select generation from drive_tokens where family = 'f_d'"
        ),
        Some("1".into()),
        "its rotation committed: the family was not revoked yet"
    );
    // the removal, which began a second before the refresh did, commits now
    let removed = handled(&svc, removal(), T);
    assert_eq!(removed.status, 200, "{}", body_of(&removed));
    assert!(
        one(
            &db,
            "select revoked_at from drive_tokens where family = 'f_d'"
        )
        .is_some(),
        "the family is revoked: no refresh from here on"
    );
    let rows = revocation_rows(&db);
    assert!(
        creds::is_revoked(&minted, &rows),
        "a node accepts for 12 h the credentials the removed device's refresh minted at {} (member {:?}): the removal's rows are {rows:?}",
        minted.issued_at,
        minted.member
    );
    // and only the doomed device's: the owner's credentials of the same second are its own
    let owner = creds::new_principal(
        1,
        T + 1,
        "d_x",
        "d-x",
        creds::Perms::Rw,
        None,
        Some("owner".into()),
    );
    assert!(
        !creds::is_revoked(&owner, &rows),
        "the removal is the doomed member's alone: {rows:?}"
    );
}

/// X-DELTA-EDGE2-3 (the old code: the removal's one row led its request's START by the lead, an
/// assumption that a removal commits within a few seconds of its start): the removal began at `T`, the
/// control database is slow (its several calls take 15 s), the doomed device's refresh began at
/// `T + 12` - after the first row's `not_before` `T + 10` - and its rotation committed before the
/// removal's commit. Its credentials, issued at `T + 12`, were covered by no row. After the commit the
/// removal writes ONE more signed row for the same drive and member, dated by the clock then (`T +
/// 15`): every refresh that committed before the removal's commit began before that second, so its
/// credentials are covered whatever the duration. The removal that took more than half the lead says so
/// as an error event; one that took no time writes no second row; a host that gives no clock knows
/// no later second and writes none (the first row stands). The assertion is what a node asks
/// (`creds::is_revoked`). RED on the code with one row: `issued_at` T + 12 against `not_before` T + 10.
#[test]
fn x_delta_edge2_3_a_refresh_after_the_lead_that_committed_before_a_slow_removal_is_covered() {
    let (svc, db) = a_drive_and_a_device_to_remove();
    // the clock the removal reads after its commit: fifteen seconds on
    let svc = svc.with_clock(Box::new(|| T + 15));
    let refreshed = handled(&svc, refresh_as_doomed(), T + 12);
    assert_eq!(refreshed.status, 200, "{}", body_of(&refreshed));
    let minted = principal_of(&body_of(&refreshed)["credentials"], T + 12);
    assert_eq!(minted.issued_at, T + 12, "minted at its request's second");
    let removed = handled(&svc, removal(), T);
    assert_eq!(removed.status, 200, "{}", body_of(&removed));
    let rows = revocation_rows(&db);
    assert_eq!(
        rows.len(),
        2,
        "the removal's row and the one after its commit: {rows:?}"
    );
    assert!(
        !creds::is_revoked(&minted, &rows[..1]),
        "the control: the first row's lead (to T + 10) does not reach T + 12: {rows:?}"
    );
    assert!(
        creds::is_revoked(&minted, &rows),
        "a node accepts for 12 h the credentials of a refresh that began at {} after the lead: the rows are {rows:?}",
        minted.issued_at
    );
    assert!(
        rows.iter().all(|r| r.member.as_deref() == Some("m_doomed")),
        "both rows are the doomed member's alone: {rows:?}"
    );
    // said: the removal took 15 s from its start to its commit, more than half the lead
    let said = db.column(
        "select message from node_events where node_id = 0 and level = 'error' and kind = 'token_tick'",
    );
    assert!(
        said.iter()
            .flatten()
            .any(|m| m.contains("took 15 s") && m.contains("revocation lead")),
        "{said:?}"
    );
    // a removal that took no time writes no second row, and says nothing
    let (svc, db) = a_drive_and_a_device_to_remove();
    let svc = svc.with_clock(Box::new(|| T));
    handled(&svc, removal(), T);
    assert_eq!(revocation_rows(&db).len(), 1, "one row");
    assert_eq!(db.count("from node_events where kind = 'token_tick'"), 0);
    // and a host that gives no clock: the first row stands alone
    let (svc, db) = a_drive_and_a_device_to_remove();
    handled(&svc, removal(), T);
    assert_eq!(revocation_rows(&db).len(), 1, "the first row stands");
    // a clock that stepped back dates nothing earlier than the request's own second: no second row,
    // and no event
    let (svc, db) = a_drive_and_a_device_to_remove();
    let svc = svc.with_clock(Box::new(|| T - 30));
    handled(&svc, removal(), T);
    assert_eq!(revocation_rows(&db).len(), 1, "the first row stands");
    assert_eq!(db.count("from node_events where kind = 'token_tick'"), 0);
    // the second row is not written when its write fails: logged, the first row stands
    let (svc, db) = a_drive_and_a_device_to_remove();
    let svc = svc.with_clock(Box::new(|| T + 15));
    db.fail_nth("insert into revocations", 2);
    let removed = handled(&svc, removal(), T);
    assert_eq!(removed.status, 200, "{}", body_of(&removed));
    db.assert_spent();
    assert_eq!(revocation_rows(&db).len(), 1, "the first row stands");
}

/// X-DELTA-EDGE-1, the other orders. (1) The removal commits BETWEEN the refresh's checks and its
/// rotation: the rotation's compare-and-swap (`revoked_at is null`) changes no row, nothing is
/// spent (`spent: false`, the device keeps its token), and the answer holds neither the
/// credentials the refresh had minted nor a new token - they exist only in the request. (2) The
/// removal committed before the refresh began: the family is revoked, 401, nothing minted. In both
/// the device leaves with no credential at all, whatever second its request carried.
#[test]
fn x_delta_edge_1_a_refresh_that_meets_the_committed_removal_gets_no_credentials_at_all() {
    // (1) between the refresh's checks and its rotation
    let (svc, db) = a_drive_and_a_device_to_remove();
    db.interleave(
        "update drive_tokens set current_hash",
        &format!(
            "update drive_members set removed_at = {T} where drive = 'd_x' and member = 'm_doomed'; update drive_tokens set revoked_at = {T}, revoked_reason = 'removed' where family = 'f_d'"
        ),
    );
    let r = handled(&svc, refresh_as_doomed(), T + 1);
    db.assert_spent();
    let body = body_of(&r);
    assert_eq!(r.status, 503, "{body}");
    assert_eq!(body["error"], "try_again", "{body}");
    assert_eq!(body["spent"], json!(false), "nothing was spent: {body}");
    assert!(body.get("credentials").is_none(), "{body}");
    assert!(body.get("drive_token").is_none(), "{body}");
    assert_eq!(
        one(
            &db,
            "select generation from drive_tokens where family = 'f_d'"
        ),
        Some("0".into()),
        "the family did not rotate"
    );
    // (2) after the removal
    let (svc, _db) = a_drive_and_a_device_to_remove();
    let removed = handled(&svc, removal(), T);
    assert_eq!(removed.status, 200, "{}", body_of(&removed));
    let r = handled(&svc, refresh_as_doomed(), T + 1);
    let body = body_of(&r);
    assert_eq!(r.status, 401, "{body}");
    assert_eq!(body["error"], "credentials_revoked", "{body}");
    assert!(body.get("credentials").is_none(), "{body}");
    assert!(body.get("drive_token").is_none(), "{body}");
}

/// X-DELTA-EDGE-1, the lockdown's side (`device_lockdown`, a drive-wide revocation): the doomed
/// device's refresh began one second after the lockdown request did and rotated first. Its
/// credentials are cut off by the lockdown's row all the same, and the credentials the asking
/// device is handed in the answer - minted after the row, as the lockdown always did - are not.
/// RED on the code that stamps the row with the request's start second: the doomed credentials'
/// `issued_at` T + 1 is past it.
#[test]
fn x_delta_edge_1_a_lockdown_cuts_a_credential_minted_just_ahead_of_it_and_not_the_askers() {
    let (svc, db) = a_drive_and_a_device_to_remove();
    let refreshed = handled(&svc, refresh_as_doomed(), T + 1);
    assert_eq!(refreshed.status, 200, "{}", body_of(&refreshed));
    let doomed = principal_of(&body_of(&refreshed)["credentials"], T + 1);
    let locked = handled(&svc, lockdown_request(), T);
    assert_eq!(locked.status, 200, "{}", body_of(&locked));
    let asker = principal_of(&body_of(&locked)["credentials"], T);
    let rows = revocation_rows(&db);
    assert!(
        rows.iter().any(|r| r.member.is_none() && r.drive == "d_x"),
        "the lockdown wrote the drive's revocation: {rows:?}"
    );
    assert!(
        creds::is_revoked(&doomed, &rows),
        "a node accepts for 12 h the credentials the other device minted at {} before the lockdown committed: {rows:?}",
        doomed.issued_at
    );
    assert!(
        !creds::is_revoked(&asker, &rows),
        "the asking device is cut off by its own lockdown: issued {} against {rows:?}",
        asker.issued_at
    );
}

/// X-DELTA-EDGE-1: the lockdown's answer lost, the same request asked again with the token the
/// lockdown revoked (`device_lockdown_again`): the credentials it hands the device a few seconds
/// later are not cut off by the revocation row the first try wrote.
#[test]
fn x_delta_edge_1_a_lockdown_asked_again_hands_credentials_its_own_revocation_does_not_cut() {
    let (svc, db) = a_drive_and_a_device_to_remove();
    let first = handled(&svc, lockdown_request(), T);
    assert_eq!(first.status, 200, "{}", body_of(&first));
    let again = handled(&svc, lockdown_request(), T + 3);
    assert_eq!(again.status, 200, "{}", body_of(&again));
    let asker = principal_of(&body_of(&again)["credentials"], T + 3);
    let rows = revocation_rows(&db);
    assert_eq!(rows.len(), 1, "one revocation, the first try's: {rows:?}");
    assert!(
        !creds::is_revoked(&asker, &rows),
        "the repeat's credentials are cut off by the first try's row: issued {} against {rows:?}",
        asker.issued_at
    );
}

/// X-DELTA-EDGE-1: the row of a removal covers every second up to the lead past its request and not
/// one more: the first credential issued after the lead is a device's own (one added again under the
/// name), never a ghost of the removed one. What the lead assumes (a request takes less than it
/// from its start to its commit, plus the clock difference of two Workers) is its own constant's
/// doc; past it a refresh that rotated first is not covered.
#[test]
fn x_delta_edge_1_the_removal_s_row_covers_the_lead_and_not_a_second_more() {
    let (svc, db) = a_drive_and_a_device_to_remove();
    let removed = handled(&svc, removal(), T);
    assert_eq!(removed.status, 200, "{}", body_of(&removed));
    let rows = revocation_rows(&db);
    let lead = creds::REVOCATION_LEAD_SECS.to_i64();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (
            rows[0].drive.as_str(),
            rows[0].member.as_deref(),
            rows[0].not_before,
            rows[0].created_at
        ),
        ("d_x", Some("m_doomed"), T + lead, T),
        "the doomed member's, from the request's second up to the lead past it"
    );
    let issued = |at: i64| {
        creds::new_principal(
            1,
            at,
            "d_x",
            "d-x",
            creds::Perms::Rw,
            None,
            Some("m_doomed".into()),
        )
    };
    assert!(
        creds::is_revoked(&issued(T + lead), &rows),
        "the lead's last second is cut off"
    );
    assert!(
        !creds::is_revoked(&issued(T + lead + 1), &rows),
        "the first second past the lead is a device's own"
    );
}

/// X-DELTA-EDGE-1: the lead is not shorter than the longest the token server waits for one answer
/// of the control database (`DB_TIMEOUT_SECS`): a request that reads, checks and commits spends
/// its time in such calls, and the lead is what the row must reach past a refresh that began in
/// the meantime.
#[test]
fn x_delta_edge_1_the_lead_is_not_shorter_than_one_database_call_may_take() {
    assert!(
        creds::REVOCATION_LEAD_SECS >= crate::DB_TIMEOUT_SECS,
        "the revocation's lead ({} s) is shorter than one call of the token server to the control database may take ({} s)",
        creds::REVOCATION_LEAD_SECS.get(),
        crate::DB_TIMEOUT_SECS.get()
    );
}

/// X-DELTA-EDGE-1: a device added again under the name of a removed one, once the lead is over, is
/// its own: its first credentials are not cut off by the removed device's row. (A member removed
/// and added again is live again, `plan_family`.)
#[test]
fn x_delta_edge_1_a_device_added_again_under_the_name_after_the_lead_is_not_cut_off() {
    let (svc, db) = a_drive_and_a_device_to_remove();
    let removed = handled(&svc, removal(), T);
    assert_eq!(removed.status, 200, "{}", body_of(&removed));
    let again = T + creds::REVOCATION_LEAD_SECS.to_i64() + 5;
    let add = keyed(
        call(
            "POST",
            "/v1/drives/d_x/members",
            &json!({"member": "m_doomed"}).to_string(),
        ),
        KEY,
    );
    let added = handled(&svc, add, again);
    assert_eq!(added.status, 201, "{}", body_of(&added));
    let token = body_of(&added)["drive_token"]
        .as_str()
        .expect("its first token")
        .to_string();
    let refreshed = handled(
        &svc,
        as_device("POST", "/v1/drives/d_x/credentials", &token),
        again + 1,
    );
    assert_eq!(refreshed.status, 200, "{}", body_of(&refreshed));
    let own = principal_of(&body_of(&refreshed)["credentials"], again + 1);
    assert_eq!(own.member.as_deref(), Some("m_doomed"));
    let rows = revocation_rows(&db);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        !creds::is_revoked(&own, &rows),
        "the new device is cut off by the old one's row: issued {} against {rows:?}",
        own.issued_at
    );
}

/// X-DELTA-EDGE-1, every writer of a `revocations` row (the sites of `drives::revocation`): a
/// removal, a reuse, a device lockdown, a recovery lockdown's hand-over, a ban, the end of a ban's
/// grace, and the share credentials those cut or a share's end cuts. Each row it leaves has the
/// request's own second as `created_at` (nodes poll the rows by it) and leads it by the lead as
/// `not_before`. RED on the code that stamps the request's start second, site by site.
#[test]
fn x_delta_edge_1_every_writer_of_a_revocation_leads_its_request() {
    let lead = creds::REVOCATION_LEAD_SECS.to_i64();
    let led = |what: &str, db: &Sqlite, now: i64| {
        let rows = revocation_rows(db);
        assert!(!rows.is_empty(), "{what}: no revocation row written");
        for r in &rows {
            assert_eq!(
                (r.created_at, r.not_before),
                (now, now + lead),
                "{what}: {r:?}"
            );
        }
    };
    // a removal
    let (svc, db) = a_drive_and_a_device_to_remove();
    let r = handled(&svc, removal(), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    led("a removal", &db, T);
    // a reuse: the device presents the token it rotated away after its new one was used
    let (svc, db) = a_drive_and_a_device_to_remove();
    let r = handled(&svc, refresh_as_doomed(), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let next = body_of(&r)["drive_token"]
        .as_str()
        .expect("its next token")
        .to_string();
    let r = handled(&svc, as_device("GET", "/v1/drives/d_x", &next), T + 1);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let r = handled(&svc, refresh_as_doomed(), T + 5);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "token_reuse");
    led("a reuse", &db, T + 5);
    // a device lockdown, with the share credentials the drive holds
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    let r = handled(&svc, lockdown_request(), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(share_cuts(&db).len(), 1, "the share credentials too");
    led("a device lockdown", &db, T);
    // a ban, and the end of its grace
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    ready(crate::ban::ban_drive(
        &svc.db,
        &master(),
        "d_x",
        "d-x",
        "abuse",
        T + 7 * DAY,
        "ctl",
        azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(T),
        &[],
    ))
    .expect("banned");
    assert_eq!(share_cuts(&db).len(), 1, "the share credentials too");
    led("a ban", &db, T);
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    banned(&db, T - 60);
    ready(crate::ban::lock_bans(&svc, T)).expect("the grace's end");
    assert_eq!(share_cuts(&db).len(), 1, "the share credentials too");
    led("the end of a ban's grace", &db, T);
    // a recovery lockdown's hand-over, by the tick
    let (svc, db) = paid_drive();
    let kit = key(3);
    db.exec(&recovery_key("rk_kit", &kit, "kit"));
    let nonce = "nonce-0123456789abcdef";
    let sig = azlin_proto::keys::ed::sign_b64(&kit, format!("lockdown:d_x:{nonce}").as_bytes());
    let body = json!({"nonce": nonce, "signature": sig}).to_string();
    let r = handled(&svc, post("/v1/drives/d_x/lockdown", &body), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    assert!(
        revocation_rows(&db).is_empty(),
        "nothing before the hand-over"
    );
    ready(crate::drives::finish_pending_lockdowns(&svc, T + 3 * DAY)).expect("handed over");
    led("a hand-over", &db, T + 3 * DAY);
    // the end of a share the drive received (it leaves it): the share's credentials on its owner's drive
    let (svc, db) = paid_drive();
    shares_of_d_x(&db);
    let r = handled(&svc, call("DELETE", "/v1/drives/d_x/shares/s_1", ""), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(share_cuts(&db), vec![Some("d_y share:s_1".to_string())]);
    led("a share left", &db, T);
}

// ---- X-DELTA-SCHEMA-MONEY2-1: the requirement is the server's own --------------------------------

/// A server that holds the requirement does not open a locked drive whose row has no MAC - the opening is a signed
/// write over a record nobody vouches for - and one that holds none MACs it, as it always did (the rollout).
#[test]
fn x_delta_schema_money2_1_a_locked_drive_without_its_mac_is_not_opened_by_a_server_that_requires_one(
) {
    let (svc, db) = locked_drive();
    let held = [master()];
    let open = |required: bool| {
        ready(crate::archive::reopen(
            &svc.db,
            &svc.db,
            &master(),
            rowsig::DriveMacs::new(&held, required),
            &reopening(),
            "policy",
            T,
        ))
    };
    let refused = open(true);
    assert!(refused.is_err(), "no MAC, MACs required: {refused:?}");
    assert_eq!(
        one(&db, "select status from drives where id = 'd_x'"),
        Some("archived".to_string()),
        "still locked"
    );
    assert_eq!(open(false).ok(), Some(true), "no requirement: opened");
    assert_eq!(
        one(&db, "select status from drives where id = 'd_x'"),
        Some("active".to_string())
    );
}

/// X-DELTA-SCHEMA-MONEY2-1, the restore the server runs itself after a payment or a proof (`restore_due`): its opening is a
/// signed write over the row it reads AT THE WRITE, and it reads it under the requirement the SERVER holds. A writer who
/// takes the MAC off the row after the restore's first read found it signed - and before the opening reads it again - finds
/// the drive still locked and the row as it left it; a server that holds no requirement opens it (the control: the rollout).
#[test]
fn x_delta_schema_money2_1_the_servers_own_restore_opens_a_locked_drive_under_the_requirement_it_holds(
) {
    use crate::sqlite_db::{seeded, signed_drive_sql};
    for required in [true, false] {
        let (svc, db) = locked_drive();
        db.exec(&signed_drive_sql(&seeded("archived", T + 100 * DAY), 1));
        db.exec(&format!(
            "update drive_archives set proof_at = {T} where drive = 'd_x'"
        ));
        svc.cfg.lock().unwrap().drive_mac_required = required;
        // after the restore's read of the drive, before its read of the archive: the MAC is taken off
        db.interleave(
            "from drive_archives",
            "update drives set version = 0, mac = null where id = 'd_x'",
        );
        let done = ready(crate::archive::restore_due(&svc, "d_x", T));
        db.assert_spent();
        let status = one(&db, "select status from drives where id = 'd_x'");
        if required {
            assert!(
                done.is_err(),
                "the opening refuses a row nobody vouches for"
            );
            assert_eq!(status, Some("archived".to_string()), "still locked");
            assert_eq!(
                one(&db, "select mac from drives where id = 'd_x'"),
                None,
                "the row is as the writer left it"
            );
        } else {
            assert!(matches!(done, Ok(None)), "no requirement: it opens");
            assert_eq!(status, Some("active".to_string()));
        }
    }
}
