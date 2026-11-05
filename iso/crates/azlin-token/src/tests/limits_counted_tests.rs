//! Limits counted inside the insert, and facts written as one transaction (REVIEW28 T1-4,
//! X-AR1-12, X-AR1-13, X-AR1-14's token side), on Turso's SQL: each test runs the request on the
//! SQLite stand-in with the other writer's statements committed right before the guarded write
//! (`Sqlite::interleave`), or with the second statement of a pair failing (`fail_once`), so the
//! guard's own SQL decides - not a script answering it. Each has its control.
//!
//! A child of `repeats_sqlite_tests`, whose worlds and readers it uses.

use super::*;
use crate::cuts::every_cut;
use crate::sqlite_db::{change_bucket, seed_drive, sqlite_service};
use azlin_contract::{archive_statement, device_key_statement};
use azlin_proto::control::ReadOnlyWhy;

// ---- the restore queue ----------------------------------------------------------------------

/// A restore of `d-x` already queued: what an earlier request left.
fn queued_restore(id: &str) -> String {
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values('{id}', 'd-x', 'old/', 1, 1, 'queued')"
    )
}

/// REVIEW28 T1-4: a drive's restores at once are counted in the insert that queues them. The
/// count was a read before the write: requests sent together, each under its own idempotency
/// key, all read two and all queued one, and the leader got as many whole-drive restores as the
/// client cared to send. Here another request queues the third restore between this one's read
/// and its write: this one finds three with its own and is refused whole - no row, no log line,
/// no kept answer. The control has a place free.
#[test]
fn t1_4_restores_sent_at_once_never_pass_their_limit() {
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        call("POST", "/v1/drives/d_x/restore", &body)
    };
    let (svc, db) = paid_drive();
    db.exec(&queued_restore("r_1"));
    db.exec(&queued_restore("r_2"));
    db.interleave("insert into restore_requests", &queued_restore("r_3"));
    let r = ask(&svc, restore(), T);
    assert_eq!(r.status, 429, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_restores");
    db.assert_spent();
    assert_eq!(db.count("from restore_requests"), 3, "no fourth restore");
    assert_eq!(
        db.count("from lockdown_log where action = 'restore_requested'"),
        0
    );
    assert_eq!(db.count("from idempotent_answers"), 0, "no answer kept");
    // the control: a place is free
    let (svc, db) = paid_drive();
    db.exec(&queued_restore("r_1"));
    db.exec(&queued_restore("r_2"));
    let r = ask(&svc, restore(), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    assert_eq!(db.count("from restore_requests"), 3);
}

// ---- shares ------------------------------------------------------------------------------------

/// A live share of `d_x` already given.
fn given_share(id: &str) -> String {
    format!(
        "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, cap_bytes, created_at, version) values('{id}', 'd-x', '{id}/', 'd_x', 'd_y', 'ro', 0, 1, 1)"
    )
}

/// REVIEW28 T1-4: the shares a drive gives are counted in the insert that makes one. Another
/// request gives the 64th between this one's read and its write: this one finds 65 with its own
/// and is refused whole, with no line in the log.
#[test]
fn t1_4_shares_given_at_once_never_pass_their_limit() {
    let max = crate::shares::SHARES_MAX;
    let create = || {
        let body = json!({"prefix": "new/", "grantee": "d_y", "perms": "ro"}).to_string();
        call("POST", "/v1/drives/d_x/shares", &body)
    };
    let seed = |db: &Sqlite, n: i64| {
        for i in 0..n {
            db.exec(&given_share(&format!("s_pre{i}")));
        }
    };
    let (svc, db) = two_drives();
    seed(&db, max - 1);
    db.interleave("insert into share_grants", &given_share("s_other"));
    let r = ask(&svc, create(), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_shares");
    db.assert_spent();
    assert_eq!(db.count("from share_grants"), max, "no share too many");
    assert_eq!(logged(&db, "share_created"), 0, "and no line for it");
    // the control: the last place is free
    let (svc, db) = two_drives();
    seed(&db, max - 1);
    let r = ask(&svc, create(), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(db.count("from share_grants"), max);
    assert_eq!(logged(&db, "share_created"), 1);
}

// ---- device keys -------------------------------------------------------------------------------

/// A device key of `d_x` already registered.
fn registered_key(n: i64) -> String {
    format!(
        "insert into device_keys(id, drive, family, pubkey, created_at, mac) values('dk_pre{n}', 'd_x', 'f_p', 'pk{n}', 1, 'x')"
    )
}

/// REVIEW28 T1-4: a drive's device keys are counted in the insert that registers one. The unique
/// index on (drive, key) catches the same key twice; the count race was open: another device
/// registers the 64th between this one's read and its write.
#[test]
fn t1_4_device_keys_registered_at_once_never_pass_their_limit() {
    let max = crate::drives::DEVICES_MAX;
    let register = |k: &SigningKey| {
        let pk = public(k);
        let sig = azlin_proto::keys::ed::sign_b64(k, device_key_statement("d_x", &pk).as_bytes());
        let body = json!({"public_key": pk, "signature": sig}).to_string();
        call("POST", "/v1/drives/d_x/device_keys", &body)
    };
    let seed = |db: &Sqlite, n: i64| {
        for i in 0..n {
            db.exec(&registered_key(i));
        }
    };
    let (svc, db) = paid_drive();
    seed(&db, max - 1);
    db.interleave("insert into device_keys", &registered_key(max));
    let r = ask(&svc, register(&key(5)), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_keys");
    db.assert_spent();
    assert_eq!(db.count("from device_keys"), max, "no key too many");
    // the control: the last place is free
    let (svc, db) = paid_drive();
    seed(&db, max - 1);
    let r = ask(&svc, register(&key(5)), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(db.count("from device_keys"), max);
}

// ---- the grant and its line ---------------------------------------------------------------------

/// REVIEW28 X-AR1-12: a share's grant and its log line are one write. The grant went in as one
/// of two independent statements: a failing line left a share that existed under a 5xx the owner
/// took for "nothing happened", and the next try made a second one.
#[test]
fn x_ar1_12_a_share_and_its_line_are_one_write() {
    let create = || {
        let body = json!({"prefix": "new/", "grantee": "d_y", "perms": "ro"}).to_string();
        call("POST", "/v1/drives/d_x/shares", &body)
    };
    let (svc, db) = two_drives();
    db.fail_once("insert into lockdown_log");
    let r = ask(&svc, create(), T);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(
        db.count("from share_grants"),
        0,
        "no share without its line"
    );
    assert_eq!(logged(&db, "share_created"), 0);
    // the control
    let r = ask(&svc, create(), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(
        (db.count("from share_grants"), logged(&db, "share_created")),
        (1, 1)
    );
}

// ---- the dev signup and the dev payment -----------------------------------------------------

/// A dev server on a database with one block, its one node reporting just now (a block nobody
/// reports for takes no drive).
fn dev_server() -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().dev = true;
    db.exec("insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9000', 'bk', 2, 1, 'local', 1)");
    db.exec("insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 1, 0, 'n1', 'sign1', 'box1', '10.0.0.1:7000', 'http://10.0.0.1:9000', 100)");
    let now = azlin_proto::control::DB_NOW_SQL;
    db.exec(&format!(
        "insert into node_status(node_id, ready, disk_used, disk_total, reported_at, received_at) values(1, 1, 10, 1000, {now}, {now})"
    ));
    (svc, db)
}

/// REVIEW28 X-AR1-13: a dev sign-up's bucket, drive and first token family are one fact. They
/// went in as two independent writes and a third: a cut between left a bucket no drive names, or
/// a drive nobody can open. Cut at every request, the three are whole or absent, and the retry
/// makes a whole drive.
#[test]
fn x_ar1_13_a_dev_signup_survives_a_cut_at_every_request() {
    let signup = |svc: &Service<Sqlite>| {
        ready(crate::drives::create_drive(svc, "100GB", false, 0, None, T))
            .map(|_| ())
            .map_err(|e| crate::error_code(&e))
    };
    let ran = every_cut(
        "create_drive",
        || {
            let (svc, db) = dev_server();
            (db, svc)
        },
        |_, svc| signup(svc),
        |_, svc| signup(svc),
        |db, _| {
            let (buckets, drives, owners) = (
                db.count("from buckets"),
                db.count("from drives"),
                db.count("from drive_tokens where member = 'owner'"),
            );
            if buckets == drives && drives == owners {
                Ok(())
            } else {
                Err(format!(
                    "{buckets} bucket(s), {drives} drive(s), {owners} owner family(ies)"
                ))
            }
        },
        |_, _| String::new(),
    );
    assert!(ran.requests >= 3, "{ran:?}");
}

/// REVIEW28 X-AR1-13: a declined dev payment's status and the event that says why are one write.
/// The status went first: a failing event left a declined checkout with no word why.
#[test]
fn x_ar1_13_a_declined_dev_payment_and_its_event_are_one_write() {
    let (svc, db) = dev_server();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('ck_p', '1TB', 'card', 12, 5999, 'DE', 190, 'pending', {}, 'EUR')",
        T - 60
    ));
    let pay = || {
        let body = json!({"card_number": "4000 0000 0000 0002"}).to_string();
        post("/v1/checkout/ck_p/pay", &body)
    };
    let status = |db: &Sqlite| one(db, "select status from checkouts where id = 'ck_p'");
    db.fail_once("insert into payment_events");
    let r = ask(&svc, pay(), T);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(
        status(&db),
        Some("pending".into()),
        "not declined without its event"
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_p'"),
        0
    );
    // the control: both
    let r = ask(&svc, pay(), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status(&db), Some("declined".into()));
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_p' and kind = 'declined'"),
        1
    );
}

// ---- a locked drive's proof ----------------------------------------------------------------------

/// REVIEW28 X-AR1-14 (the token side): a locked drive's proof and its log line are one write. A
/// locked drive whose owner holds the recovery code `key(3)`, its live copy already dropped.
fn locked_with_a_kit() -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "archived", T + 100 * 86_400, T);
    db.exec(&format!(
        "insert into drive_archives(drive, bucket, locked_at, period_until, state, released_at) values('d_x', 'd-x', {}, {}, 'locked', {})",
        T - 10 * 86_400,
        T + 100 * 86_400,
        T - 86_400
    ));
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Archived));
    db.exec(&recovery_key("rk_kit", &key(3), "kit"));
    (svc, db)
}

/// The owner's proof of a locked drive: the challenge, then the statement signed with the kit.
fn prove(svc: &Service<Sqlite>, at: i64) -> Response {
    let r = ask(
        svc,
        call("POST", "/v1/drives/d_x/archive/challenge", "{}"),
        at,
    );
    let c = body_of(&r);
    assert_eq!(r.status, 200, "{c}");
    let nonce = c["nonce"].as_str().expect("a nonce");
    let expires = azlin_contract::Rfc3339::parse(c["expires_at"].as_str().expect("an expiry"))
        .expect("RFC 3339")
        .unix();
    let statement = archive_statement("d_x", nonce, expires, None);
    let signature = azlin_proto::keys::ed::sign_b64(&key(3), statement.as_bytes());
    let body = json!({"challenge": c["challenge"], "signature": signature}).to_string();
    ask(
        svc,
        call("POST", "/v1/drives/d_x/archive/proof", &body),
        at + 10,
    )
}

#[test]
fn x_ar1_14_a_locked_drives_proof_and_its_line_are_one_write() {
    let proof_at = |db: &Sqlite| {
        one(
            db,
            "select proof_at from drive_archives where drive = 'd_x'",
        )
    };
    let (svc, db) = locked_with_a_kit();
    db.fail_once("insert into lockdown_log");
    let r = prove(&svc, T);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(proof_at(&db), None, "no proof without its line");
    assert_eq!(logged(&db, "archive_proof"), 0);
    // the control
    let (svc, db) = locked_with_a_kit();
    let r = prove(&svc, T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(proof_at(&db).is_some());
    assert_eq!(logged(&db, "archive_proof"), 1);
}
