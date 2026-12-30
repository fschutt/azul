//! A grant whose answer was lost, asked again, on Turso's SQL (TESTREVIEW27 lib.rs:1500, the
//! guard tests left on `Scripted`): the first try runs on the real SQLite stand-in
//! (`tests/sqlite_db.rs`) and loses its answer or fails after its transaction, and the same
//! request again meets what that try left in the database - its kept answer, its family, its
//! count - not rows a script stitched together from the statements the first try sent. So the
//! guards decide as the database runs them: the kept answer's lookup by caller, the family's
//! compare-and-swap, `insert or ignore`, the counts. The lockdown, a pick-up, a member, a
//! restore, the recovery keys, a refresh, a period token and a voucher (on a drive and at
//! sign-up), a checkout and a period-token issue.

use azlin_contract::ALREADY_ANSWERED;
use azlin_proto::rowsig::{self, FamilyRow};
use ed25519_dalek::SigningKey;
use serde_json::json;

use crate::drives::pending_tests::{body_of, call, PENDING, T};
use crate::grant_tests::{family_in, generation_in, keyed, KEY};
use crate::races_sqlite_tests::{
    claimable, key, master, one, paid_drive, principal_of, public, recovery_key, revocation_rows,
    FIRST,
};
use crate::sqlite_db::Sqlite;
use crate::tests::{post, ready};
use crate::{Request, Response, Service};

/// The cut matrix over the lifecycles below (RF16).
#[path = "cuts_tests.rs"]
mod cuts_tests;

/// Limits counted inside the insert, and facts written as one transaction (REVIEW28 T1-4).
#[path = "limits_counted_tests.rs"]
mod limits_counted_tests;

/// A database behind the code: the guards that read "no rows" from a missing table (X-AR3-N6).
#[path = "schema_gap_tests.rs"]
mod schema_gap_tests;

/// What the refusals say, as the app reads them (T1-7).
#[path = "refusal_codes_tests.rs"]
mod refusal_codes_tests;

/// Which block takes a new drive and which nodes a client is sent to (X-AR2-A1, X-AR2-C2).
#[path = "placement_tests.rs"]
mod placement_tests;

/// The tick's retention and the account policy, run over rows (T1-TS3, T1-TS4).
#[path = "retention_rows_tests.rs"]
mod retention_rows_tests;

/// The router's refusals, as a real database answers them (T1-TS6).
#[path = "router_refusals_tests.rs"]
mod router_refusals_tests;

/// The Azlin Bridge of a device: a member that goes with it.
#[path = "bridge_member_tests.rs"]
mod bridge_member_tests;

/// The first recovery key of a drive, and a drive whose keys somebody deleted.
#[path = "first_key_tests.rs"]
mod first_key_tests;

/// Another idempotency key.
const OTHER: &str = "DwwODQsKCQgHBgUEAwIBAA";

/// The family `id` as stored.
fn family(db: &Sqlite, id: &str) -> FamilyRow {
    let text = |col: &str| {
        one(
            db,
            &format!("select {col} from drive_tokens where family = '{id}'"),
        )
    };
    let int = |col: &str| text(col).and_then(|v| v.parse::<i64>().ok());
    FamilyRow {
        family: id.to_string(),
        drive: text("drive").unwrap_or_default(),
        member: text("member").unwrap_or_default(),
        current_hash: text("current_hash").unwrap_or_default(),
        generation: int("generation").unwrap_or(-1),
        used_hashes: text("used_hashes").unwrap_or_default(),
        created_at: int("created_at").unwrap_or(0),
        last_used_at: int("last_used_at"),
        revoked_at: int("revoked_at"),
        current_used: int("current_used") != Some(0),
    }
}

/// Family `f` written over its row, MAC'd as the server MACs it: its device presented its
/// token, or refreshed it, after the first try.
fn rewrite(db: &Sqlite, f: &FamilyRow) {
    db.exec(&format!(
        "delete from drive_tokens where family = '{}'",
        f.family
    ));
    db.stmt(&azlin_proto::private::rows::family_insert(&master(), f));
}

/// The one family the first try granted (live, not the owner's `f_p`).
fn granted(db: &Sqlite) -> String {
    let live =
        db.column("select family from drive_tokens where family != 'f_p' and revoked_at is null");
    assert_eq!(live.len(), 1, "one family granted: {live:?}");
    live[0].clone().unwrap_or_default()
}

fn ask(svc: &Service<Sqlite>, req: Request, now: i64) -> Response {
    ready(svc.handle(req, now))
}

// ---- the lockdown from a device ----------------------------------------------------------------

fn lockdown(key: &str) -> Request {
    keyed(call("POST", "/v1/drives/d_x/lockdown", "{}"), key)
}

/// A lockdown whose transaction went in (the asking device's family revoked with the others, its
/// new family and kept answer written) and whose bucket write after it failed: the device holds
/// only its revoked token. A drive `d_x` in that state, and the family it was granted.
fn locked_down_halfway() -> (Service<Sqlite>, Sqlite, String) {
    let (svc, db) = paid_drive();
    db.fail_once("update buckets");
    let r = ask(&svc, lockdown(KEY), T);
    assert_eq!(r.status, 503, "the bucket write failed: {}", body_of(&r));
    let f = granted(&db);
    (svc, db, f)
}

/// The device whose lockdown's writes failed after its revocation asks again with its revoked
/// token and the same key: the grant of its first try, rotated once more, a whole answer - and
/// the writes after the revocation done now. No second family.
#[test]
fn a_lockdown_whose_writes_fail_after_the_revocation_answers_the_same_device_again() {
    let (svc, db, f) = locked_down_halfway();
    assert!(
        one(
            &db,
            "select revoked_at from drive_tokens where family = 'f_p'"
        )
        .is_some(),
        "the lockdown revoked the asking device's family"
    );
    assert_eq!(
        db.count("from idempotent_answers"),
        1,
        "kept with the revocation"
    );
    assert!(
        !family(&db, &f).current_used,
        "its token was never presented"
    );
    assert_eq!(
        one(&db, "select lockdown_until from buckets where name = 'd-x'"),
        None,
        "the bucket write failed"
    );
    let r = ask(&svc, lockdown(KEY), T + 60);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let token = body["drive_token"].as_str().unwrap_or_default();
    assert_eq!(family_in(token), f, "the grant of the first try: {body}");
    assert_eq!(generation_in(token), 1, "rotated once more: {body}");
    assert_eq!(family(&db, &f).generation, 1);
    assert!(
        body["credentials"]["access_key_id"].is_string(),
        "a whole grant: {body}"
    );
    assert_eq!(db.count("from drive_tokens"), 2, "no second family");
    let pause = T + crate::drives::LOCKDOWN_DELETE_PAUSE_SECS.to_i64();
    assert_eq!(
        one(&db, "select lockdown_until from buckets where name = 'd-x'"),
        Some(pause.to_string()),
        "the writes after the revocation are done now, from the revocation's time"
    );
}

/// Asked again after its grant was used - its token presented, or refreshed - the lockdown is
/// answered "already answered": nothing rotated, no family made.
#[test]
fn a_lockdown_asked_again_after_its_grant_was_used_is_refused() {
    for case in ["presented", "refreshed"] {
        let (svc, db, f) = locked_down_halfway();
        let first = family(&db, &f);
        let used = match case {
            "presented" => FamilyRow {
                current_used: true,
                ..first.clone()
            },
            _ => FamilyRow {
                generation: 1,
                current_hash: crate::token_hash("dt_f.1.refreshed"),
                used_hashes: first.current_hash.clone(),
                ..first.clone()
            },
        };
        rewrite(&db, &used);
        let r = ask(&svc, lockdown(KEY), T + 60);
        assert_eq!(r.status, 409, "{case}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], ALREADY_ANSWERED, "{case}");
        let now = family(&db, &f);
        assert_eq!(
            (now.generation, now.current_hash),
            (used.generation, used.current_hash),
            "{case}: nothing rotated"
        );
        assert_eq!(db.count("from drive_tokens"), 2, "{case}: no family made");
    }
}

/// Ten minutes after the revocation, or with another key, the revoked device's lockdown grants
/// nothing: 401, nothing rotated, no family made.
#[test]
fn a_lockdown_asked_again_ten_minutes_later_or_with_another_key_grants_nothing() {
    let late = T + crate::drives::LOCKDOWN_REPEAT_SECS.to_i64() + 1;
    for (key, at) in [(KEY, late), (OTHER, T + 60)] {
        let (svc, db, f) = locked_down_halfway();
        let r = ask(&svc, lockdown(key), at);
        assert_eq!(r.status, 401, "{key} at +{}: {}", at - T, body_of(&r));
        assert_eq!(family(&db, &f).generation, 0, "{key}: nothing rotated");
        assert_eq!(db.count("from drive_tokens"), 2, "{key}: no family made");
    }
}

/// TESTREVIEW27 (grant_tests.rs:302) on Turso's SQL: another device of the drive asking with the
/// first one's key looks up its own caller's kept answer - there is none - and gets nothing of
/// the first's: no 200, its family not rotated. The first device's repeat is still answered.
#[test]
fn a_kept_answer_is_never_given_to_another_caller_with_the_same_key() {
    let (svc, db) = paid_drive();
    let other = "dt_f_q.0.another-device-token";
    let laptop = FamilyRow {
        family: "f_q".into(),
        drive: "d_x".into(),
        member: "laptop".into(),
        current_hash: crate::token_hash(other),
        generation: 0,
        used_hashes: String::new(),
        created_at: T - 86_400,
        last_used_at: Some(T - 86_400),
        revoked_at: None,
        current_used: true,
    };
    db.stmt(&azlin_proto::private::rows::family_insert(
        &master(),
        &laptop,
    ));
    db.exec("insert into drive_members(drive, member, role, added_at) values('d_x', 'laptop', 'member', 0)");
    db.fail_once("update buckets");
    let r = ask(&svc, lockdown(KEY), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let f = granted(&db);
    let mut req = lockdown(KEY);
    for (name, value) in req.headers.iter_mut() {
        if name.eq_ignore_ascii_case("authorization") {
            *value = format!("Bearer {other}");
        }
    }
    let r = ask(&svc, req, T + 60);
    assert_ne!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        family(&db, &f).generation,
        0,
        "the first's grant not rotated for it"
    );
    let theirs = azlin_proto::hex(&azlin_proto::sha256(b"family:f_p"));
    assert_eq!(
        db.column("select caller_hash from idempotent_answers"),
        vec![Some(theirs)],
        "the one kept answer is the first caller's"
    );
    let r = ask(&svc, lockdown(KEY), T + 90);
    assert_eq!(r.status, 200, "the first device's repeat: {}", body_of(&r));
}

/// A kept answer a database writer planted (its MAC not a token master's) grants nothing.
#[test]
fn a_kept_answer_a_database_writer_planted_grants_nothing() {
    let (svc, db, f) = locked_down_halfway();
    db.exec(&format!(
        "update idempotent_answers set mac = 'g0:{}'",
        "00".repeat(32)
    ));
    let r = ask(&svc, lockdown(KEY), T + 60);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(family(&db, &f).generation, 0, "nothing rotated");
}

// ---- a pick-up's claim -------------------------------------------------------------------------

fn claim(key: &str) -> Request {
    let body = json!({ "ticket": crate::pool::claim_ticket(FIRST) }).to_string();
    keyed(post("/v1/drives/d_x/claim", &body), key)
}

/// A pick-up whose answer was lost on its way to the app, asked again twice: the same pick-up
/// each time - its member, its family rotated once more each time, one pick-up counted - not a
/// second family or a second count. (An answer the database lost is answered in the request
/// itself: ARCH27 K2-16, the races' tests.)
#[test]
fn a_claim_whose_answer_was_lost_is_one_pick_up_however_often_it_is_asked_again() {
    let (svc, db) = claimable(0);
    let r = ask(&svc, claim(KEY), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(
        generation_in(body_of(&r)["drive_token"].as_str().unwrap_or_default()),
        0
    );
    assert_eq!(
        one(&db, "select claims from drive_claims"),
        Some("1".into()),
        "the first try was written whole"
    );
    let f = granted(&db);
    for n in 1..=2 {
        let r = ask(&svc, claim(KEY), T + 5 * n);
        let body = body_of(&r);
        assert_eq!(r.status, 201, "repeat {n}: {body}");
        assert_eq!(
            body["member"], "pickup-1",
            "the first pick-up's member: {body}"
        );
        assert_eq!(
            body["claims_left"],
            crate::pool::CLAIMS_MAX - 1,
            "one pick-up counted: {body}"
        );
        let token = body["drive_token"].as_str().unwrap_or_default();
        assert_eq!(family_in(token), f, "repeat {n}: {body}");
        assert_eq!(generation_in(token), n, "repeat {n}: {body}");
        assert_eq!(
            one(&db, "select claims from drive_claims"),
            Some("1".into()),
            "repeat {n}"
        );
        assert_eq!(
            db.count("from drive_tokens"),
            2,
            "repeat {n}: no second family"
        );
    }
}

/// The last pick-up whose answer was lost is answered when asked again, although no pick-up is
/// left by then.
#[test]
fn the_last_pick_up_whose_answer_was_lost_is_answered_although_none_is_left() {
    let (svc, db) = claimable(crate::pool::CLAIMS_MAX - 1);
    let r = ask(&svc, claim(KEY), T);
    assert_eq!(
        r.status,
        201,
        "the answer the app never got: {}",
        body_of(&r)
    );
    assert_eq!(
        one(&db, "select claims from drive_claims"),
        Some(crate::pool::CLAIMS_MAX.to_string()),
        "none left"
    );
    let r = ask(&svc, claim(KEY), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["claims_left"], 0, "{body}");
}

// ---- a member's family, a restore --------------------------------------------------------------

/// A device added whose answer was lost on its way to the app is the same device when asked
/// again: its member, its family - not a second device.
#[test]
fn a_member_whose_answer_was_lost_is_the_same_member_when_asked_again() {
    let (svc, db) = paid_drive();
    let add = || {
        keyed(
            call("POST", "/v1/drives/d_x/members", r#"{"member": "laptop"}"#),
            KEY,
        )
    };
    let r = ask(&svc, add(), T);
    assert_eq!(
        r.status,
        201,
        "the answer the app never got: {}",
        body_of(&r)
    );
    let f = granted(&db);
    let r = ask(&svc, add(), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["member"], "laptop", "{body}");
    assert_eq!(
        family_in(body["drive_token"].as_str().unwrap_or_default()),
        f,
        "{body}"
    );
    assert_eq!(db.count("from drive_tokens"), 2, "no second device");
    assert_eq!(db.count("from drive_members where member = 'laptop'"), 1);
}

/// A restore whose answer was lost on its way to the app is queued once: asked again, the same
/// request id, one row.
#[test]
fn a_restore_whose_answer_was_lost_is_queued_once() {
    let (svc, db) = paid_drive();
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        keyed(call("POST", "/v1/drives/d_x/restore", &body), KEY)
    };
    let r = ask(&svc, restore(), T);
    assert_eq!(
        r.status,
        202,
        "the answer the app never got: {}",
        body_of(&r)
    );
    let id = one(&db, "select id from restore_requests").expect("queued by the first try");
    let r = ask(&svc, restore(), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 202, "{body}");
    assert_eq!(body["request_id"], json!(id), "the same request: {body}");
    assert_eq!(db.count("from restore_requests"), 1, "queued once");
}

// ---- the recovery keys -------------------------------------------------------------------------

const NONCE: &str = "nonce-fedcba9876543210";

/// A paid drive `d_x` whose recovery keys are `keys` (`(id, key)`, labelled by their id).
fn with_keys(keys: &[(&str, &SigningKey)]) -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = paid_drive();
    for (id, k) in keys {
        db.exec(&recovery_key(id, k, id));
    }
    (svc, db)
}

/// `POST /v1/drives/d_x/recovery_keys` adding `new`, signed by the current key `by` over
/// `recovery-add:d_x:<new>:<nonce>` (F12).
fn add_key(by: &SigningKey, new: &SigningKey, label: &str) -> Request {
    let what = format!("recovery-add:d_x:{}:{NONCE}", public(new));
    let sig = azlin_proto::keys::ed::sign_b64(by, what.as_bytes());
    let body =
        json!({"recovery_pubkey": public(new), "label": label, "nonce": NONCE, "signature": sig});
    call("POST", "/v1/drives/d_x/recovery_keys", &body.to_string())
}

/// A recovery-key lockdown signed by `k` over `lockdown:d_x:<nonce>`.
fn recovery_lockdown(k: &SigningKey, nonce: &str) -> Request {
    let sig = azlin_proto::keys::ed::sign_b64(k, format!("lockdown:d_x:{nonce}").as_bytes());
    post(
        "/v1/drives/d_x/lockdown",
        &json!({"nonce": nonce, "signature": sig}).to_string(),
    )
}

fn pubkeys(db: &Sqlite) -> Vec<Option<String>> {
    db.column("select pubkey from recovery_keys order by id")
}

/// A key the drive has already is not added twice, and no nonce is spent on it.
#[test]
fn a_key_the_drive_has_already_is_not_added_twice() {
    let kit = key(1);
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let r = ask(&svc, add_key(&kit, &kit, "again"), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_exists");
    assert_eq!(pubkeys(&db), vec![Some(public(&kit))]);
    assert_eq!(db.count("from recovery_nonces"), 0, "no nonce spent on it");
}

/// Two adds at once make neither the same key twice nor an eleventh: the checks are repeated in
/// the insert, so the add whose checks passed before the other add committed inserts nothing and
/// is told which refusal holds now. The script answered the insert with no row; here another
/// add commits between this one's checks and its insert. The control adds the key.
#[test]
fn the_ten_key_limit_and_the_duplicate_check_are_part_of_the_insert() {
    let (kit, passkey) = (key(1), key(2));
    // the same key, added by another device meanwhile
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    db.interleave(
        "insert into recovery_keys",
        &recovery_key("rk_other", &passkey, "other"),
    );
    let r = ask(&svc, add_key(&kit, &passkey, "passkey"), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_exists");
    assert_eq!(
        db.count(&format!(
            "from recovery_keys where pubkey = '{}'",
            public(&passkey)
        )),
        1,
        "the key once"
    );
    // the tenth key, added by another device meanwhile
    let mut held: Vec<(String, SigningKey)> = vec![("rk_kit".into(), kit.clone())];
    held.extend((10..18u8).map(|n| (format!("rk_{n}"), key(n))));
    let refs: Vec<(&str, &SigningKey)> = held.iter().map(|(i, k)| (i.as_str(), k)).collect();
    let (svc, db) = with_keys(&refs);
    assert_eq!(db.count("from recovery_keys"), 9);
    db.interleave(
        "insert into recovery_keys",
        &recovery_key("rk_tenth", &key(30), "tenth"),
    );
    let r = ask(&svc, add_key(&kit, &passkey, "passkey"), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_recovery_keys");
    assert_eq!(db.count("from recovery_keys"), 10, "no eleventh key");
    // the control: nobody else adds
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let r = ask(&svc, add_key(&kit, &passkey, "passkey"), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(db.count("from recovery_keys"), 2);
    // and the table itself holds a drive's key once
    assert!(
        db.try_exec(&recovery_key("rk_dup", &passkey, "dup"))
            .is_err(),
        "the unique index on (drive, pubkey)"
    );
}

/// A recovery-key lockdown already pending is not restarted by another signed request: the
/// owner's 48 hours to cancel are not pushed back, nothing is written.
#[test]
fn a_second_recovery_lockdown_while_one_is_pending_is_refused_and_keeps_the_clock() {
    let (kit, passkey) = (key(1), key(2));
    let (svc, db) = with_keys(&[("rk_kit", &kit), ("rk_passkey", &passkey)]);
    let r = ask(&svc, recovery_lockdown(&kit, "nonce-0123456789abcdef"), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    let clock = one(
        &db,
        "select lockdown_pending_until from drives where id = 'd_x'",
    );
    assert!(clock.is_some(), "pending");
    let r = ask(
        &svc,
        recovery_lockdown(&passkey, "nonce-another-0123456789"),
        T + 3600,
    );
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lockdown_pending");
    assert!(body_of(&r)["pending_until"].is_string());
    assert_eq!(
        one(
            &db,
            "select lockdown_pending_until from drives where id = 'd_x'"
        ),
        clock,
        "the clock kept"
    );
    assert_eq!(db.count("from recovery_nonces"), 1, "nothing written");
    assert_eq!(db.count("from drive_tokens"), 2, "one pending family");
}

/// The very request that started a pending lockdown, replayed, is told its nonce was used and
/// changes nothing.
#[test]
fn the_same_lockdown_request_again_while_it_is_pending_is_nonce_used() {
    let kit = key(1);
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let first = || recovery_lockdown(&kit, "nonce-0123456789abcdef");
    let r = ask(&svc, first(), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    let r = ask(&svc, first(), T + 60);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "nonce_used");
    assert_eq!(db.count("from recovery_nonces"), 1);
    assert_eq!(db.count("from drive_tokens"), 2, "no second pending family");
}

/// A recovery key added whose answer was lost on its way to the app: the same request again
/// (its key, its nonce - spent by now) is answered as the first was, and the key is there once.
#[test]
fn a_recovery_key_whose_answer_was_lost_is_added_once() {
    let (kit, passkey) = (key(1), key(2));
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let add = || keyed(add_key(&kit, &passkey, "passkey"), KEY);
    let r = ask(&svc, add(), T);
    assert_eq!(
        r.status,
        201,
        "the answer the app never got: {}",
        body_of(&r)
    );
    let id = one(
        &db,
        &format!(
            "select id from recovery_keys where pubkey = '{}'",
            public(&passkey)
        ),
    )
    .expect("the first try stored the key");
    let r = ask(&svc, add(), T + 5);
    let answer = body_of(&r);
    assert_eq!(r.status, 201, "{answer}");
    assert_eq!(answer["key_id"], json!(id), "{answer}");
    assert_eq!(db.count("from recovery_keys"), 2, "added once");
}

/// A recovery-key lockdown whose answer was lost on its way to the app: signed again with a
/// fresh nonce (the first request replayed gets nothing, F14) under the same key, it hands over
/// the pending family of the first try, rotated once more - no second pending family - and the
/// new nonce counts once.
#[test]
fn a_recovery_lockdown_whose_answer_was_lost_hands_the_same_family_to_a_new_signature() {
    let kit = key(1);
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let r = ask(
        &svc,
        keyed(recovery_lockdown(&kit, "nonce-0123456789abcdef"), KEY),
        T,
    );
    assert_eq!(
        r.status,
        202,
        "the answer the app never got: {}",
        body_of(&r)
    );
    let f = granted(&db);
    assert_eq!(family(&db, &f).member, PENDING);
    let again = keyed(recovery_lockdown(&kit, "nonce-another-0123456789"), KEY);
    let r = ask(&svc, again, T + 60);
    let answer = body_of(&r);
    assert_eq!(r.status, 202, "{answer}");
    let token = answer["drive_token"].as_str().unwrap_or_default();
    assert_eq!(family_in(token), f, "{answer}");
    assert_eq!(generation_in(token), 1, "{answer}");
    assert!(answer["pending_until"].is_string(), "{answer}");
    assert_eq!(db.count("from drive_tokens"), 2, "no second pending family");
    assert_eq!(
        db.count("from recovery_nonces"),
        2,
        "the new nonce counts once"
    );
}

// ---- a refresh whose answer was lost -----------------------------------------------------------

/// The token the device holds (the answer of its last refresh, or its first).
const HELD: &str = "dt_f_r.1.held-token";
/// The one it rotated from before.
const OLDER: &str = "dt_f_r.0.older-token";

/// Family `f_r` of drive `d_x` at [`HELD`], [`OLDER`] used before it, its token presented.
fn held_family() -> FamilyRow {
    FamilyRow {
        family: "f_r".into(),
        drive: "d_x".into(),
        member: "owner".into(),
        current_hash: crate::token_hash(HELD),
        generation: 1,
        used_hashes: crate::token_hash(OLDER),
        created_at: T - 10 * 86_400,
        last_used_at: Some(T - 86_400),
        revoked_at: None,
        current_used: true,
    }
}

/// A drive `d_x` in `status`, paid until `period_until`, with the family [`held_family`].
fn holding(status: &str, period_until: i64) -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    crate::sqlite_db::seed_drive(&db, status, period_until, T);
    db.stmt(&azlin_proto::private::rows::family_insert(
        &master(),
        &held_family(),
    ));
    (svc, db)
}

fn with_token(method: &str, path: &str, token: &str) -> Request {
    let mut r = call(method, path, "{}");
    r.headers = vec![("authorization".into(), format!("Bearer {token}"))];
    r
}

fn refresh_with(token: &str) -> Request {
    with_token("POST", "/v1/drives/d_x/credentials", token)
}

fn revoked(db: &Sqlite) -> bool {
    one(
        db,
        "select revoked_at from drive_tokens where family = 'f_r'",
    )
    .is_some()
}

/// A refresh whose answer was lost is answered again from the token the device still holds,
/// twice; whoever presents the lost token had an answer the device never got: a reuse, and the
/// family is revoked. Before, the script stitched each try's family from the statements the try
/// before sent; here each try meets the row the one before wrote.
#[test]
fn a_refresh_whose_answer_was_lost_is_answered_again_from_the_same_token() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    let r = ask(&svc, refresh_with(HELD), T);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let lost = body["drive_token"]
        .as_str()
        .expect("the next token")
        .to_string();
    assert!(
        !family(&db, "f_r").current_used,
        "nobody presented the new token yet"
    );
    // the answer never arrived: the device asks again with the token it still holds
    let r = ask(&svc, refresh_with(HELD), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "a lost answer, not a reuse: {body}");
    assert!(!revoked(&db), "the family stays");
    let next = body["drive_token"]
        .as_str()
        .expect("a new token")
        .to_string();
    assert_ne!(next, lost);
    let again = family(&db, "f_r");
    assert_eq!(again.current_hash, crate::token_hash(&next));
    assert_eq!(
        again.used_hashes.rsplit(',').next(),
        Some(crate::token_hash(HELD).as_str()),
        "the held token stays the one rotated from last"
    );
    assert!(
        again.used_hashes.contains(&crate::token_hash(&lost)),
        "the lost one is spent"
    );
    // lost twice: still the same token
    let r = ask(&svc, refresh_with(HELD), T + 10);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(!revoked(&db));
    // whoever presents the lost token had an answer the device never got: a leak
    let r = ask(&svc, refresh_with(&lost), T + 15);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    let said: azlin_contract::RefreshRefusal = serde_json::from_value(body_of(&r)).unwrap();
    assert_eq!(said, azlin_contract::RefreshRefusal::TokenReuse);
    assert!(revoked(&db), "the family is revoked");
}

/// Once the new token was presented (a read of the drive marks it used), the token before it is
/// a reuse: the family is revoked.
#[test]
fn once_the_new_token_was_used_the_old_one_is_a_reuse() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    let r = ask(&svc, refresh_with(HELD), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let next = body_of(&r)["drive_token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let r = ask(&svc, with_token("GET", "/v1/drives/d_x", &next), T + 5);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(
        family(&db, "f_r").current_used,
        "its first use marks it used"
    );
    let r = ask(&svc, refresh_with(HELD), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "token_reuse");
    assert!(revoked(&db));
}

/// X-COORD-5 (FIXBACK-MONEY): the family a reuse revokes carries the MAC of its REVOKED state in
/// the revoking statement itself, in one transaction with the signed revocation the nodes act on and
/// the log line. The MAC was a call after the commit; a failure or a cut invocation there left a
/// revoked row that still verified as the unrevoked one it was, and a control-database writer who
/// cleared `revoked_at` brought the leaked family back (the MAC covers it). Here the old
/// follow-up is made to fail: nothing is left to fail, and the row's MAC covers its revoked state
/// and not the revived one.
#[test]
fn x_coord_5_the_family_a_reuse_revokes_carries_the_mac_of_its_revoked_state() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    let r = ask(&svc, refresh_with(HELD), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let next = body_of(&r)["drive_token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let r = ask(&svc, with_token("GET", "/v1/drives/d_x", &next), T + 5);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    db.fail_once(AFTER_THE_COMMIT);
    let r = ask(&svc, refresh_with(HELD), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "token_reuse");
    assert!(revoked(&db), "the leaked family is cut off");
    assert_eq!(
        mac_covers(&db, "f_r"),
        (true, false),
        "the MAC is of the revoked state: clearing revoked_at breaks it"
    );
    assert_eq!(
        db.count("from lockdown_log where action = 'token_reuse'"),
        1,
        "logged once"
    );
    assert_eq!(
        db.count("from revocations where drive = 'd_x'"),
        1,
        "the nodes' signed revocation"
    );
}

/// X-COORD-5: a family rotated between the reuse's read and its commit refuses the transaction (the
/// check that none is left unrevoked) and the revocation is planned again: the family ends up
/// revoked once, with the MAC of its revoked state, and the reuse is logged once.
#[test]
fn x_coord_5_a_family_rotated_meanwhile_is_revoked_at_the_replan() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    let r = ask(&svc, refresh_with(HELD), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let next = body_of(&r)["drive_token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let r = ask(&svc, with_token("GET", "/v1/drives/d_x", &next), T + 5);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // the device refreshes with its new token between the reuse's read and its commit
    let theirs = FamilyRow {
        current_hash: crate::token_hash("dt_f_r.3.the-devices-next"),
        generation: 3,
        ..family(&db, "f_r")
    };
    let mac = rowsig::row_mac(&master(), &rowsig::family_msg(&theirs));
    db.interleave(
        "update drive_tokens set revoked_at",
        &format!(
            "update drive_tokens set current_hash = '{}', generation = 3, mac = '{mac}' where family = 'f_r'",
            theirs.current_hash
        ),
    );
    let r = ask(&svc, refresh_with(HELD), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "token_reuse");
    db.assert_spent();
    assert!(revoked(&db));
    assert_eq!(mac_covers(&db, "f_r"), (true, false));
    assert_eq!(
        db.count("from lockdown_log where action = 'token_reuse'"),
        1,
        "logged once, after the replan"
    );
}

/// A grant asked with the token of a refresh whose answer was lost is the device's own, not a
/// reuse: authenticated, nothing revoked.
#[test]
fn a_grant_with_the_token_of_a_lost_refresh_is_no_reuse() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    let r = ask(&svc, refresh_with(HELD), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let caller = ready(crate::drives::authenticate(
        &svc,
        "d_x",
        &refresh_with(HELD),
        T + 5,
    ));
    let refused = caller.as_ref().err().map(body_of);
    assert_eq!(
        caller.as_ref().map(|(f, m)| (f.as_str(), m.as_str())).ok(),
        Some(("f_r", "owner")),
        "{refused:?}"
    );
    assert!(!revoked(&db));
}

/// A rotation the database wrote but whose answer was lost: the refusal does not say "nothing
/// spent", and the device's next refresh with the same token is answered.
#[test]
fn a_rotation_whose_answer_the_database_lost_is_retried_with_the_same_token() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    db.lose_answer_once("update drive_tokens set current_hash");
    let r = ask(&svc, refresh_with(HELD), T);
    let body = body_of(&r);
    assert_eq!(r.status, 503, "{body}");
    let said: azlin_contract::RefreshRefusal = serde_json::from_value(body.clone()).unwrap();
    assert!(!said.spent_nothing(), "it may have been spent: {said:?}");
    assert_eq!(
        family(&db, "f_r").generation,
        2,
        "it was: the rotation went in"
    );
    let r = ask(&svc, refresh_with(HELD), T + 5);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(!revoked(&db));
}

/// Another refresh rotated the family between this one's check and its write: the
/// compare-and-swap changes no row, nothing is spent, the device is told to try again, and the
/// other refresh's row stands. The script answered the swap with no row; here the other rotation
/// commits in between. The control rotates.
#[test]
fn a_rotation_that_finds_the_row_changed_spends_nothing() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    let theirs = FamilyRow {
        current_hash: crate::token_hash("dt_f_r.2.the-other-refresh"),
        generation: 2,
        used_hashes: format!("{},{}", crate::token_hash(OLDER), crate::token_hash(HELD)),
        current_used: false,
        ..held_family()
    };
    let mac = rowsig::row_mac(&master(), &rowsig::family_msg(&theirs));
    db.interleave(
        "update drive_tokens set current_hash",
        &format!(
            "update drive_tokens set current_hash = '{}', generation = 2, used_hashes = '{}', mac = '{mac}', current_used = 0 where family = 'f_r'",
            theirs.current_hash, theirs.used_hashes
        ),
    );
    let r = ask(&svc, refresh_with(HELD), T);
    let body = body_of(&r);
    assert_eq!(r.status, 503, "{body}");
    assert_eq!(body["error"], "try_again", "{body}");
    assert_eq!(body["spent"], json!(false), "{body}");
    assert_eq!(
        family(&db, "f_r").current_hash,
        theirs.current_hash,
        "the other's row stands"
    );
    assert!(!revoked(&db));
    let (svc, db) = holding("active", T + 30 * 86_400);
    let r = ask(&svc, refresh_with(HELD), T);
    assert_eq!(r.status, 200, "the control: {}", body_of(&r));
    assert_eq!(family(&db, "f_r").generation, 2);
}

/// A write before the rotation failing spends nothing and says so: the family is as it was.
#[test]
fn a_failure_before_the_rotation_spends_nothing_and_says_so() {
    let (svc, db) = holding("pool", T + 30 * 86_400);
    db.fail_once("update drives set tier = ?");
    let r = ask(&svc, refresh_with(HELD), T);
    let body = body_of(&r);
    assert_eq!(r.status, 503, "{body}");
    assert_eq!(body["spent"], json!(false), "{body}");
    let said: azlin_contract::RefreshRefusal = serde_json::from_value(body.clone()).unwrap();
    assert!(
        said.spent_nothing(),
        "the contract reads it as not spent: {said:?}"
    );
    let now = family(&db, "f_r");
    assert_eq!(
        (now.generation, now.current_hash),
        (1, crate::token_hash(HELD)),
        "the token was not spent"
    );
}

// ---- a period token and a voucher, asked again ---------------------------------------------------

fn drive_period(db: &Sqlite) -> Option<String> {
    one(db, "select period_until from drives where id = 'd_x'")
}

fn redeem_token(body: &serde_json::Value) -> Request {
    call("POST", "/v1/drives/d_x/redeem", &body.to_string())
}

/// A period token presented again by the drive that redeemed it (its answer lost) gets the same
/// 200, naming the period as it stands, and nothing is added twice; once another drive holds the
/// spend, it is refused. The script answered the nonce's insert with a refusal and the lookup
/// with a row; here the second insert meets the first one's primary key.
#[test]
fn the_same_token_again_from_the_same_drive_answers_the_same_200() {
    let (svc, db) = paid_drive();
    let body = crate::guards_sqlite_tests::period_token(&db);
    let r = ask(&svc, redeem_token(&body), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let first = body_of(&r)["period_until"].clone();
    let period = drive_period(&db);
    let r = ask(&svc, redeem_token(&body), T + 5);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["period_until"], first, "the same answer");
    assert_eq!(drive_period(&db), period, "the month not added twice");
    assert_eq!(db.count("from period_tokens"), 1);
    // the spend another drive's
    db.exec("update period_tokens set drive = 'd_other'");
    let r = ask(&svc, redeem_token(&body), T + 10);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "token_used");
    assert_eq!(drive_period(&db), period);
}

/// The spend and the month are one transaction: the month's write failing leaves the token
/// unspent, and the customer's retry of the same token buys the month once.
#[test]
fn a_failure_while_the_month_is_granted_leaves_the_token_unspent() {
    let (svc, db) = paid_drive();
    let body = crate::guards_sqlite_tests::period_token(&db);
    let period = drive_period(&db);
    db.fail_once("update drives set tier = ?");
    let r = ask(&svc, redeem_token(&body), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(db.count("from period_tokens"), 0, "the token unspent");
    assert_eq!(drive_period(&db), period, "no month");
    let r = ask(&svc, redeem_token(&body), T + 5);
    assert_eq!(r.status, 200, "the retry: {}", body_of(&r));
    assert_eq!(db.count("from period_tokens"), 1);
    assert_eq!(
        drive_period(&db),
        Some((T + 60 * 86_400).to_string()),
        "the month once"
    );
}

/// A voucher of one month for any tier on drive `d_x`'s database: its code.
fn month_voucher(db: &Sqlite, tier: Option<&str>) -> String {
    let code = azlin_proto::voucher::generate();
    let n = azlin_proto::voucher::normalize(&code).expect("a code");
    let tier = tier.map_or_else(|| "null".to_string(), |t| format!("'{t}'"));
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel) values('{}', {tier}, 1, 0, 'site')",
        azlin_proto::voucher::hash(&n)
    ));
    code
}

/// A voucher is spent in the same change that adds its days: the days' write failing leaves it
/// unspent (nothing to give back afterwards), and the retry adds them once.
#[test]
fn a_voucher_whose_days_cannot_be_added_stays_unspent() {
    let (svc, db) = paid_drive();
    let code = month_voucher(&db, None);
    let on_drive = || {
        let body = json!({"code": code, "drive_id": "d_x"}).to_string();
        call("POST", "/v1/vouchers/redeem", &body)
    };
    db.fail_once("update drives set tier = ?");
    let r = ask(&svc, on_drive(), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(db.count("from vouchers where redeemed = 1"), 0, "unspent");
    let r = ask(&svc, on_drive(), T + 5);
    assert_eq!(r.status, 200, "the retry: {}", body_of(&r));
    assert_eq!(db.count("from vouchers where redeemed = 1"), 1);
    assert_eq!(drive_period(&db), Some((T + 60 * 86_400).to_string()));
}

/// Pool drive `d_x` of 100GB in slot `p_1`, its first token not presented yet, on a server
/// selling 100GB at 2.99 a month: what a voucher's sign-up hands out.
fn signup_pool() -> (Service<Sqlite>, Sqlite) {
    use crate::price_tests::{decided, with_price};
    let ladder = with_price(decided(1, 0), "100GB", 299, 2_990);
    let (svc, db) = crate::sqlite_db::priced_sqlite(&[(ladder, true)]);
    let day = T.div_euclid(86_400);
    crate::sqlite_db::seed_drive(&db, "active", crate::pool::pool_period_until(day), T);
    let unused = FamilyRow {
        current_used: false,
        ..family(&db, "f_p")
    };
    rewrite(&db, &unused);
    let key = crate::pool::pool_key(&master());
    let sealed = crate::pool::seal_slot(&key, "p_1", "d_x", crate::sqlite_db::TOKEN);
    db.exec(&format!(
        "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(1, 'p_1', '100GB', 0, '{sealed}', {day})"
    ));
    // the pick-up row the pool writes with its drive (pool.rs)
    let ticket_hash = crate::token_hash(&crate::pool::claim_ticket(crate::sqlite_db::TOKEN));
    let mac = rowsig::row_mac(&master(), &rowsig::claim_msg("d_x", &ticket_hash));
    db.exec(&format!(
        "insert into drive_claims(drive, ticket_hash, claims, mac) values('d_x', '{ticket_hash}', 0, '{mac}')"
    ));
    (svc, db)
}

fn signup_with(code: &str) -> Request {
    keyed(
        post("/v1/vouchers/redeem", &json!({ "code": code }).to_string()),
        KEY,
    )
}

/// A voucher that makes a new drive, asked again with its key: the same drive - its first family
/// rotated once more, a new claim ticket that counts - and nothing spent or taken twice. Without
/// it the voucher was spent on a drive nobody could open.
#[test]
fn a_new_drive_s_voucher_asked_again_with_its_key_gets_the_same_drive() {
    let (svc, db) = signup_pool();
    let code = month_voucher(&db, Some("100GB"));
    let r = ask(&svc, signup_with(&code), T);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["drive"]["id"], "d_x", "the pool's drive: {body}");
    assert_eq!(
        db.count("from idempotent_answers"),
        1,
        "the answer kept with the spend"
    );
    // the answer never arrived: asked again
    let r = ask(&svc, signup_with(&code), T + 60);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    let token = body["drive_token"].as_str().unwrap_or_default();
    assert_eq!(
        family_in(token),
        "f_p",
        "the drive of the first try: {body}"
    );
    assert_eq!(
        generation_in(token),
        1,
        "its family rotated once more: {body}"
    );
    assert_eq!(
        body["claim"]["ticket"],
        json!(crate::pool::claim_ticket(token)),
        "{body}"
    );
    assert_eq!(
        one(
            &db,
            "select ticket_hash from drive_claims where drive = 'd_x'"
        ),
        Some(crate::token_hash(&crate::pool::claim_ticket(token))),
        "the new ticket counts"
    );
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "spent once"
    );
    assert_eq!(db.count("from drive_pool"), 0, "one drive taken");
    assert_eq!(db.count("from drives"), 1, "no second drive");
}

/// ARCH27 K2-16: a new drive's voucher whose transaction went in but whose answer the database
/// lost finds its own kept answer and is answered as written: the drive handed out, not given
/// back to the pool (back in the pool it would be handed out twice). The script, whose lookup
/// found nothing, showed only the 503; here the lookup runs. The app's retry with its key gets
/// the same drive.
#[test]
fn k2_16_a_voucher_whose_answer_was_lost_gives_no_drive_back_to_the_pool() {
    let (svc, db) = signup_pool();
    let code = month_voucher(&db, Some("100GB"));
    db.lose_answer_once("insert into idempotent_answers");
    let r = ask(&svc, signup_with(&code), T);
    assert_eq!(r.status, 201, "answered as written: {}", body_of(&r));
    assert_eq!(body_of(&r)["drive"]["id"], "d_x");
    db.assert_spent();
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "the voucher's transaction went in"
    );
    assert_eq!(
        db.count("from drive_pool"),
        0,
        "the drive stays out of the pool"
    );
    let r = ask(&svc, signup_with(&code), T + 60);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "the retry: {body}");
    assert_eq!(
        body["drive"]["id"], "d_x",
        "the drive the lost answer named: {body}"
    );
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "spent once"
    );
}

/// REVIEW28 P1-1, a voucher's sign-up: the database refused the transaction's `BEGIN IMMEDIATE`.
/// Nothing ran, the voucher is unspent and the drive it picked is in its slot still (a pool drive
/// nobody holds is counted as sold for ever; ARCH28 RF24: the slot is taken by the transaction
/// that was refused, so nothing is given back); the app's retry spends the voucher once and gets
/// the drive. Before, the refusal read as "did it apply?" and the drive stayed taken.
#[test]
fn p1_1_a_voucher_whose_begin_failed_leaves_its_drive_in_the_pool() {
    let (svc, db) = signup_pool();
    let code = month_voucher(&db, Some("100GB"));
    db.refuse_begin_once("insert into idempotent_answers");
    let r = ask(&svc, signup_with(&code), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(db.count("from vouchers where redeemed = 1"), 0, "unspent");
    assert_eq!(
        db.count("from drive_pool where slot = 'p_1'"),
        1,
        "the drive is in its slot"
    );
    let r = ask(&svc, signup_with(&code), T + 60);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "the retry: {body}");
    assert_eq!(body["drive"]["id"], "d_x", "{body}");
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "spent once"
    );
    assert_eq!(db.count("from drive_pool"), 0, "one drive taken");
}

/// REVIEW28 P1-2, the voucher twin of the approval's: the COMMIT errored after the transaction
/// went in. The voucher is spent and its answer kept: the sign-up is answered as written and its
/// drive stays out of the pool.
#[test]
fn p1_2_a_voucher_whose_commit_errored_after_it_committed_keeps_its_drive() {
    let (svc, db) = signup_pool();
    let code = month_voucher(&db, Some("100GB"));
    db.commit_fails_after_committing_once("insert into idempotent_answers");
    let r = ask(&svc, signup_with(&code), T);
    assert_eq!(r.status, 201, "answered as written: {}", body_of(&r));
    assert_eq!(body_of(&r)["drive"]["id"], "d_x");
    db.assert_spent();
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "spent once"
    );
    assert_eq!(
        db.count("from drive_pool"),
        0,
        "the drive stays out of the pool"
    );
}

// ---- a checkout asked again ----------------------------------------------------------------------

/// A checkout asked again with its idempotency key and the same order gets the first checkout
/// back, and none is made; the same key with another order is refused and makes none either. The
/// script answered the kept answer's lookup with the first try's row; here it is the row the
/// first try wrote.
#[test]
fn a_checkout_asked_again_with_its_key_is_one_checkout() {
    use crate::price_tests::{decided, shown, T0};
    let (svc, db) = crate::sqlite_db::priced_sqlite(&[(decided(1, 0), true)]);
    let (_, public) = azlin_proto::claim::generate();
    let order = |months: i64| {
        json!({
            "tier": "1TB", "method": "sepa", "months": months, "country": "DE",
            "shown": shown(1, 5999, "EUR"),
            "claim_key": azlin_proto::b64(&public),
        })
        .to_string()
    };
    let send =
        |months: i64, now: i64| ask(&svc, keyed(post("/v1/checkout", &order(months)), KEY), now);
    let first = send(12, T0);
    let body = body_of(&first);
    assert_eq!(first.status, 201, "{body}");
    assert_eq!(db.count("from checkouts"), 1);
    assert_eq!(db.count("from idempotent_answers"), 1, "the answer is kept");
    // the answer never arrived: the same order again, under the same key
    let again = send(12, T0 + 60);
    assert_eq!(again.status, 201, "{}", body_of(&again));
    assert_eq!(body_of(&again), body, "the first checkout");
    assert_eq!(db.count("from checkouts"), 1, "no second checkout");
    // another order under the same key: refused, nothing made
    let other = send(6, T0 + 60);
    let refused = body_of(&other);
    assert_eq!(other.status, 422, "{refused}");
    assert_eq!(
        refused["error"],
        azlin_contract::IDEMPOTENCY_KEY_REUSED,
        "{refused}"
    );
    assert_eq!(db.count("from checkouts"), 1, "none made");
}

// ---- a period-token issue asked again ------------------------------------------------------------

/// A period-token issue whose count and kept answer went in but whose answer was lost, asked
/// again: the same blind signatures, the month counted once. The script answered the earlier
/// issue's lookup with a row; here it is the row the first try wrote with its count.
#[test]
fn a_token_issue_asked_again_gets_the_same_answer() {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    svc.cfg.lock().unwrap().year = 2026;
    let issuer = crate::blind::Issuer::generate_dev().expect("an issuer key");
    let pem = issuer.public_pem().expect("a pem");
    svc.state
        .lock()
        .unwrap()
        .issuer_keys
        .insert("100GB/2026".into(), issuer);
    let (key, hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, currency, issue_key_hash) values('ck_1', '100GB', 'card', 12, 2990, 'DE', 190, 'approved', {}, {}, 'EUR', '{hash}')",
        T - 86_400,
        T - 86_400
    ));
    let (_, blinded) = crate::blind::client_blind(&pem, "100GB", 2026).expect("blinded");
    let body = json!({"checkout_id": "ck_1", "issue_key": key, "key_id": "100GB/2026",
                      "blinded": [blinded]})
    .to_string();
    let issue = |now: i64| ask(&svc, post("/v1/tokens/issue", &body), now);
    let issued = |db: &Sqlite| one(db, "select tokens_issued from checkouts where id = 'ck_1'");
    db.lose_answer_once("insert into token_issues");
    let r = issue(T);
    assert!(r.status >= 500, "the answer was lost: {}", body_of(&r));
    db.assert_spent();
    assert_eq!(
        issued(&db),
        Some("1".into()),
        "counted with its kept answer"
    );
    let r = issue(T + 5);
    let v = body_of(&r);
    assert_eq!(r.status, 200, "{v}");
    let kept = one(&db, "select signatures from token_issues").expect("the kept answer");
    let kept: serde_json::Value = serde_json::from_str(&kept).expect("signatures");
    assert_eq!(v["blind_signatures"], kept, "the first try's signatures");
    assert_eq!(v["key_id"], "100GB/2026");
    assert_eq!(issued(&db), Some("1".into()), "counted once");
    assert_eq!(db.count("from token_issues"), 1);
}

/// TESTREVIEW27 lib.rs:1757 (the instalment guard ran only as a script's answer): another
/// request counts the one month due between this request's read and its count. On Turso's SQL
/// the count's guard (`tokens_issued + ? <= ?`) refuses the second: it is told to ask again, the
/// month stays counted once, and no second answer is kept. Without the guard both counted, and a
/// month was signed before its instalment was due.
#[test]
fn two_issues_of_the_one_month_due_at_once_count_it_once() {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    svc.cfg.lock().unwrap().year = 2026;
    let issuer = crate::blind::Issuer::generate_dev().expect("an issuer key");
    let pem = issuer.public_pem().expect("a pem");
    svc.state
        .lock()
        .unwrap()
        .issuer_keys
        .insert("100GB/2026".into(), issuer);
    let (key, hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, currency, issue_key_hash) values('ck_1', '100GB', 'card', 12, 2990, 'DE', 190, 'approved', {}, {}, 'EUR', '{hash}')",
        T - 86_400,
        T - 86_400
    ));
    let (_, blinded) = crate::blind::client_blind(&pem, "100GB", 2026).expect("blinded");
    let body = json!({"checkout_id": "ck_1", "issue_key": key, "key_id": "100GB/2026",
                      "blinded": [blinded]})
    .to_string();
    // the other request's count lands after this one read 0 issued of the 1 due
    db.interleave(
        "update checkouts set tokens_issued",
        "update checkouts set tokens_issued = tokens_issued + 1 where id = 'ck_1'",
    );
    let r = ask(&svc, post("/v1/tokens/issue", &body), T);
    db.assert_spent();
    let v = body_of(&r);
    assert_eq!(v["error"], "try_again", "{} {v}", r.status);
    assert!(v["blind_signatures"].is_null(), "nothing signed out: {v}");
    assert_eq!(
        one(&db, "select tokens_issued from checkouts where id = 'ck_1'"),
        Some("1".into()),
        "the month due is counted once"
    );
    assert_eq!(db.count("from token_issues"), 0, "no answer kept for it");
}

// ---- REVIEW28 T1-3: the end of a recovery lockdown's notice is one transaction -----------------

/// A paid drive `d_x` with the recovery key `kit`, locked down with it at `T`: its pending family
/// is made and its 48 h notice runs.
fn lockdown_pending() -> (Service<Sqlite>, Sqlite, SigningKey) {
    let kit = key(1);
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let r = ask(&svc, recovery_lockdown(&kit, "nonce-0123456789abcdef"), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    (svc, db, kit)
}

/// The moment the notice of [`lockdown_pending`] is over.
fn notice_over() -> i64 {
    T + crate::drives::LOCKDOWN_PENDING_SECS.to_i64() + 1
}

/// The marker of `d_x`'s pending notice.
fn marker(db: &Sqlite) -> Option<String> {
    one(
        db,
        "select lockdown_pending_until from drives where id = 'd_x'",
    )
}

/// The holds of `d_x`'s bucket.
fn holds(db: &Sqlite) -> String {
    one(db, "select read_only_holds from buckets where name = 'd-x'").unwrap_or_default()
}

/// The delete pause the hand-over starts on `d_x`'s bucket.
fn pause(db: &Sqlite) -> Option<String> {
    one(db, "select lockdown_until from buckets where name = 'd-x'")
}

fn family_revoked(db: &Sqlite, family: &str) -> bool {
    one(
        db,
        &format!("select revoked_at from drive_tokens where family = '{family}'"),
    )
    .is_some()
}

fn logged(db: &Sqlite, action: &str) -> i64 {
    db.count(&format!(
        "from lockdown_log where drive = 'd_x' and action = '{action}'"
    ))
}

/// `POST /v1/drives/d_x/lockdown/cancel` signed by `k` over `lockdown-cancel:d_x:<nonce>`.
fn cancel_lockdown(k: &SigningKey, nonce: &str) -> Request {
    let what = format!("lockdown-cancel:d_x:{nonce}");
    let sig = azlin_proto::keys::ed::sign_b64(k, what.as_bytes());
    post(
        "/v1/drives/d_x/lockdown/cancel",
        &json!({"nonce": nonce, "signature": sig}).to_string(),
    )
}

/// REVIEW28 T1-3: a hand-over is one transaction with the claim on the notice's marker, so a
/// failure after the first write leaves nothing and the next tick does it. Before, one batch of
/// independent statements cleared the marker (the only thing a retry selects on) and the bucket's
/// hold was lifted last: a failing bucket write left the drive read-only for ever, with the marker
/// gone and nothing to run again.
#[test]
fn t1_3_a_hand_over_whose_bucket_write_fails_leaves_nothing_and_the_next_tick_does_it() {
    let (svc, db, _) = lockdown_pending();
    let pending = granted(&db);
    assert!(holds(&db).contains("lockdown_pending"), "{}", holds(&db));
    let due = notice_over();
    db.fail_once("update buckets");
    let failed = ready(crate::drives::finish_pending_lockdowns(&svc, due));
    assert!(failed.is_err(), "the bucket write failed");
    db.assert_spent();
    assert!(marker(&db).is_some(), "the marker stays for the next try");
    assert_eq!(family(&db, &pending).member, PENDING, "still pending");
    assert!(
        !family_revoked(&db, &pending) && !family_revoked(&db, "f_p"),
        "no family cut"
    );
    assert_eq!(logged(&db, "lockdown_completed"), 0);
    assert!(holds(&db).contains("lockdown_pending"), "still frozen");
    ready(crate::drives::finish_pending_lockdowns(&svc, due + 300)).expect("the next tick");
    assert_eq!(marker(&db), None);
    assert!(!holds(&db).contains("lockdown_pending"), "{}", holds(&db));
    let pause_ends = due + 300 + crate::drives::LOCKDOWN_DELETE_PAUSE_SECS.to_i64();
    assert_eq!(pause(&db), Some(pause_ends.to_string()));
    assert_eq!(family(&db, &pending).member, "owner", "handed over");
    assert!(family_revoked(&db, "f_p"), "the old devices are cut off");
    assert_eq!(logged(&db, "lockdown_completed"), 1);
    // done once more it changes nothing
    ready(crate::drives::finish_pending_lockdowns(&svc, due + 600)).expect("nothing due");
    assert_eq!(logged(&db, "lockdown_completed"), 1);
}

/// REVIEW28 T1-3: the bucket's long-lived keys are revoked in the hand-over's own transaction.
/// Before, `revoke_keys` was a call after the marker was cleared: a failure there left a thief's
/// long-lived key alive after the log said `lockdown_completed`, with nothing to redo it.
#[test]
fn t1_3_a_hand_over_revokes_the_long_lived_keys_with_it() {
    let (svc, db, _) = lockdown_pending();
    db.exec(&format!(
        "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AKLIVE', 'd-x', 'x', 'rw', {}, {})",
        T - 86_400,
        T + 300 * 86_400
    ));
    let live = "from access_keys where revoked_at is null";
    let due = notice_over();
    db.fail_once("update access_keys");
    assert!(ready(crate::drives::finish_pending_lockdowns(&svc, due)).is_err());
    db.assert_spent();
    assert_eq!(db.count(live), 1, "the key lives, and so does the marker");
    assert!(marker(&db).is_some());
    ready(crate::drives::finish_pending_lockdowns(&svc, due + 300)).expect("the next tick");
    assert_eq!(db.count(live), 0, "the hand-over revoked the key");
    assert_eq!(marker(&db), None);
    // a key made after the hand-over read the keys: planned again, never left alive
    let (svc, db, _) = lockdown_pending();
    db.interleave(
        "update drives set lockdown_pending_until = null where id",
        &format!(
            "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AKLATE', 'd-x', 'x', 'rw', {}, {})",
            T,
            T + 300 * 86_400
        ),
    );
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("handed over");
    db.assert_spent();
    assert_eq!(db.count(live), 0, "the key made meanwhile is revoked too");
    assert_eq!(marker(&db), None);
}

/// Whether the MAC family `id` holds is the MAC of the row as it stands, and whether it would
/// also be the MAC of the row with `revoked_at` cleared - what a control-database writer makes of
/// a revoked row to bring it back.
fn mac_covers(db: &Sqlite, id: &str) -> (bool, bool) {
    let f = family(db, id);
    let mac = one(
        db,
        &format!("select mac from drive_tokens where family = '{id}'"),
    );
    let held = [master()];
    let as_it_stands = rowsig::mac_ok(&held, &rowsig::family_msg(&f), mac.as_deref());
    let revived = FamilyRow {
        revoked_at: None,
        ..f
    };
    let if_revived = rowsig::mac_ok(&held, &rowsig::family_msg(&revived), mac.as_deref());
    (as_it_stands, if_revived)
}

/// The call that used to give the revoked families their MAC after the transaction
/// (`mac_revoked_families`): one statement per family, which a fault can fail.
const AFTER_THE_COMMIT: &str =
    "update drive_tokens set mac = ? where family = ? and revoked_at = ?";

/// REVIEW28-delta MONEY-APPS-13: T1-3 moved the MAC of the revoked families behind the hand-over's
/// transaction, and when that call failed or the invocation was cut the marker was gone, the tick
/// never selected the drive again and nothing redid it: the revoked families kept the MAC of their
/// unrevoked state, which a control-database writer who clears `revoked_at` makes verify again (the
/// MAC covers it). The revoking statement carries the MAC of the revoked state now. Here the old
/// follow-up is made to fail; nothing is left to fail in the new code, and the row's MAC covers its
/// revoked state and not the revived one.
#[test]
fn x_delta_money_apps_13_the_families_a_hand_over_revokes_carry_the_mac_of_their_revoked_state() {
    let (svc, db, _) = lockdown_pending();
    db.fail_once(AFTER_THE_COMMIT);
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over()))
        .expect("the hand-over has no call after its transaction to fail");
    assert_eq!(marker(&db), None, "handed over");
    assert!(
        family_revoked(&db, "f_p"),
        "the owner's old device is cut off"
    );
    assert_eq!(
        mac_covers(&db, "f_p"),
        (true, false),
        "the MAC is of the revoked state: clearing revoked_at breaks it"
    );
}

/// The owner's device of before was removed by another one: the device the drive is handed to has its name, and is one of the drive.
#[test]
fn the_device_a_drive_is_handed_to_is_one_of_it() {
    let (svc, db, _) = lockdown_pending();
    db.exec(&format!("update drive_members set removed_at = {T} where drive = 'd_x' and member = 'owner'"));
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("handed over");
    let members = ready(crate::drives::members(&svc, "d_x", notice_over())).unwrap();
    assert!(members.iter().any(|m| m.id == "owner" && m.is_live()));
}

/// MONEY-APPS-13, the cancel: the same call after the commit, the same hole. The cancel answered
/// 503 when it failed - after the notice was called off - and the pending family kept the MAC of
/// its unrevoked state.
#[test]
fn x_delta_money_apps_13_the_pending_family_a_cancel_revokes_carries_the_mac_of_its_revoked_state()
{
    let (svc, db, kit) = lockdown_pending();
    let pending = granted(&db);
    db.fail_once(AFTER_THE_COMMIT);
    let r = ask(
        &svc,
        cancel_lockdown(&kit, "nonce-cancel-0123456789"),
        T + 3600,
    );
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(marker(&db), None);
    assert!(family_revoked(&db, &pending));
    assert_eq!(
        mac_covers(&db, &pending),
        (true, false),
        "the MAC is of the revoked state"
    );
}

/// MONEY-APPS-13: a family made after the hand-over read the families (a device signed in during
/// the notice's last second) refuses the transaction - the check that none is left unrevoked - and
/// the plan is made again: both families are revoked, each with the MAC of its revoked state, and
/// the hand-over is logged once.
#[test]
fn x_delta_money_apps_13_a_family_made_after_the_read_is_revoked_at_the_replan() {
    let (svc, db, _) = lockdown_pending();
    db.interleave(
        "update drives set lockdown_pending_until = null where id",
        &format!(
            "insert into drive_tokens(family, drive, member, current_hash, generation, used_hashes, created_at, last_used_at, revoked_at, mac, current_used) values('f_late', 'd_x', 'laptop', 'h_late', 0, '', {T}, {T}, null, null, 1)"
        ),
    );
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("handed over");
    db.assert_spent();
    assert_eq!(marker(&db), None);
    for f in ["f_p", "f_late"] {
        assert!(family_revoked(&db, f), "{f} is cut off");
        assert_eq!(
            mac_covers(&db, f),
            (true, false),
            "{f}: the revoked state's MAC"
        );
    }
    assert_eq!(
        logged(&db, "lockdown_completed"),
        1,
        "once, after the replan"
    );
}

/// WO-1: the end of a recovery lockdown's notice keeps the drive's unpaid hold when the drive is
/// unpaid, and the drive's standing is read as its MAC vouches for it. A writer who made the row
/// `active` with a far period would lift the unpaid hold at the notice's end (the hand-over writes
/// the hold only for a drive whose status says unpaid); a record that does not verify is no
/// payment, so the hold stays, and the row is left as it is.
#[test]
fn wo_1_a_hand_over_on_a_drive_whose_record_was_changed_keeps_the_unpaid_hold() {
    use crate::sqlite_db::{change_bucket, seeded, signed_drive_sql};
    let unpaid = T - 20 * 86_400;
    let (svc, db, _) = lockdown_pending();
    // the drive is unpaid: read-only, its row MAC'd as the server writes it, its bucket held
    db.exec(&signed_drive_sql(&seeded("read_only", unpaid), 1));
    change_bucket(&svc, |_, h| {
        h.hold(azlin_proto::control::ReadOnlyWhy::Unpaid)
    });
    // a writer makes it look paid
    db.exec("update drives set status = 'active', period_until = 9999999999 where id = 'd_x'");
    let planted = one(&db, "select mac from drives where id = 'd_x'");
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("handed over");
    assert_eq!(marker(&db), None, "the notice is over");
    let held = holds(&db);
    assert!(
        held.contains("unpaid"),
        "a record nobody vouches for is no payment: {held}"
    );
    assert!(!held.contains("lockdown_pending"), "{held}");
    assert_eq!(
        one(&db, "select mac from drives where id = 'd_x'"),
        planted,
        "the row is left as the writer left it"
    );
}

/// WO-1: the same hand-over on a drive whose record verifies: unpaid keeps its hold, paid takes
/// none; and a payment that lands between the read of the drive and the hand-over's commit (a
/// signed write at the next version) is read again - the hold is not written from the stale read.
#[test]
fn wo_1_a_hand_over_reads_the_drive_it_ends_the_notice_on_and_again_when_it_moved() {
    use crate::sqlite_db::{change_bucket, seeded, signed_drive_sql};
    let unpaid = T - 20 * 86_400;
    // unpaid and signed: the hold stays
    let (svc, db, _) = lockdown_pending();
    db.exec(&signed_drive_sql(&seeded("read_only", unpaid), 1));
    change_bucket(&svc, |_, h| {
        h.hold(azlin_proto::control::ReadOnlyWhy::Unpaid)
    });
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("handed over");
    assert!(holds(&db).contains("unpaid"), "unpaid: {}", holds(&db));
    assert!(!holds(&db).contains("lockdown_pending"));
    // paid and signed: only the lockdown's own hold is lifted, no unpaid hold is written
    let (svc, db, _) = lockdown_pending();
    db.exec(&signed_drive_sql(&seeded("active", T + 30 * 86_400), 1));
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("handed over");
    assert!(!holds(&db).contains("unpaid"), "paid: {}", holds(&db));
    assert!(!holds(&db).contains("lockdown_pending"));
    // unpaid when read, paid when the hand-over commits: planned again without the hold
    let (svc, db, _) = lockdown_pending();
    db.exec(&signed_drive_sql(&seeded("read_only", unpaid), 1));
    db.interleave(
        "update drives set lockdown_pending_until = null",
        &signed_drive_sql(&seeded("active", T + 30 * 86_400), 2),
    );
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("handed over");
    db.assert_spent();
    assert_eq!(marker(&db), None);
    assert!(
        !holds(&db).contains("unpaid"),
        "paid meanwhile: the hold is planned again without it: {}",
        holds(&db)
    );
    assert_eq!(
        logged(&db, "lockdown_completed"),
        1,
        "once, after the replan"
    );
}

/// REVIEW28 T1-3: a cancel is one transaction as well. Before, its batch cleared the marker first
/// and the bucket's hold was lifted after it: a failing bucket write left the drive frozen, the
/// owner's repeat was a 409 `no_pending_lockdown` and the app read that as "cancelled".
#[test]
fn t1_3_a_cancel_whose_bucket_write_fails_leaves_nothing_and_can_be_asked_again() {
    let (svc, db, kit) = lockdown_pending();
    let pending = granted(&db);
    db.fail_once("update buckets");
    let r = ask(
        &svc,
        cancel_lockdown(&kit, "nonce-cancel-0123456789"),
        T + 3600,
    );
    assert_eq!(r.status, 503, "{}", body_of(&r));
    db.assert_spent();
    assert!(marker(&db).is_some(), "the marker stays");
    assert!(!family_revoked(&db, &pending), "the pending family stays");
    assert!(holds(&db).contains("lockdown_pending"), "still frozen");
    assert_eq!(logged(&db, "lockdown_cancelled"), 0);
    let r = ask(
        &svc,
        cancel_lockdown(&kit, "nonce-cancel-another-01"),
        T + 3660,
    );
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["cancelled"], true);
    assert_eq!(marker(&db), None);
    assert!(
        family_revoked(&db, &pending),
        "the pending family is revoked"
    );
    assert!(!holds(&db).contains("lockdown_pending"), "{}", holds(&db));
    assert_eq!(pause(&db), None, "a cancel starts no delete pause");
    assert_eq!(logged(&db, "lockdown_cancelled"), 1);
}

/// ARCH27 K2-20 / REVIEW28 T1-3: the cancel and the hand-over are decided by the marker in the
/// database. A cancel whose hand-over committed between its read and its write is a 409 (the
/// drive was handed over; the app is not told "cancelled"), does not lift the hand-over's hold nor
/// its delete pause, and writes no `lockdown_cancelled` line; a hand-over whose cancel committed
/// between its read and its write does nothing: no family cut, no `lockdown_completed` line, no
/// delete pause. Exactly one of the two lines is in the log.
#[test]
fn k2_20_a_cancel_after_the_hand_over_is_refused_and_a_hand_over_after_the_cancel_does_nothing() {
    // the hand-over's marker, committed with its line right before the cancel's transaction
    let (svc, db, kit) = lockdown_pending();
    let pending = granted(&db);
    // the bucket's delete pause while the notice runs: the freeze's own, the notice's end
    let frozen = pause(&db);
    assert_eq!(
        frozen,
        Some((T + crate::drives::LOCKDOWN_PENDING_SECS.to_i64()).to_string())
    );
    db.interleave(
        "lockdown_at = null",
        &format!(
            "update drives set lockdown_pending_until = null where id = 'd_x'; insert into lockdown_log(drive, at, action, authorized_by) values('d_x', {}, 'lockdown_completed', 'recovery')",
            T + 3000
        ),
    );
    let r = ask(
        &svc,
        cancel_lockdown(&kit, "nonce-cancel-0123456789"),
        T + 3600,
    );
    db.assert_spent();
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "no_pending_lockdown");
    assert!(!family_revoked(&db, &pending), "the cancel revoked nothing");
    assert!(
        holds(&db).contains("lockdown_pending"),
        "and lifted nothing"
    );
    assert_eq!(pause(&db), frozen, "the cancel did not end the pause");
    assert_eq!(logged(&db, "lockdown_cancelled"), 0);
    assert_eq!(logged(&db, "lockdown_completed"), 1);
    // the cancel's marker and line, committed right before the hand-over's transaction
    let (svc, db, _) = lockdown_pending();
    let pending = granted(&db);
    db.interleave(
        "update drives set lockdown_pending_until = null where id",
        &format!(
            "update drives set lockdown_pending_until = null, lockdown_at = null, lockdown_by = null where id = 'd_x'; update drive_tokens set revoked_at = {at}, revoked_reason = 'lockdown_cancelled' where member = 'recovery-pending'; insert into lockdown_log(drive, at, action, authorized_by) values('d_x', {at}, 'lockdown_cancelled', 'recovery:rk_kit')",
            at = T + 3000
        ),
    );
    ready(crate::drives::finish_pending_lockdowns(&svc, notice_over())).expect("nothing to do");
    db.assert_spent();
    assert!(
        !family_revoked(&db, "f_p"),
        "the owner's device is not cut off"
    );
    assert!(
        family_revoked(&db, &pending),
        "the pending family is the cancel's"
    );
    assert_eq!(pause(&db), frozen, "no delete pause started");
    assert_eq!(logged(&db, "lockdown_completed"), 0);
    assert_eq!(logged(&db, "lockdown_cancelled"), 1);
}

/// REVIEW28 T1-3: one drive that cannot be handed over does not stop the tick's loop. Before, the
/// first failure returned with `?` and the drives after it waited for the next tick, which hit
/// the same drive first again; the marker now stays until a hand-over succeeds, so that would be
/// every tick.
#[test]
fn t1_3_one_drive_that_cannot_be_handed_over_does_not_hold_the_others_back() {
    use azlin_proto::control::{Bucket, ReadOnlyWhy};
    let (svc, db, _) = lockdown_pending();
    // a second drive `d_y` whose notice runs too
    let bucket = Bucket {
        name: "d-y".into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::gib(1),
        read_only: false,
        canary: false,
        created_at: T - 86_400,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::Unpaid,
    };
    db.stmt(&rowsig::bucket_insert(&master(), &bucket));
    let until = T + crate::drives::LOCKDOWN_PENDING_SECS.to_i64();
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at, lockdown_at, lockdown_by, lockdown_pending_until) values('d_y', 'd-y', 1, '100GB', {}, 'active', {}, {}, {T}, 'recovery', {until})",
        1i64 << 30,
        T + 30 * 86_400,
        T - 86_400
    ));
    let pending_q = FamilyRow {
        family: "f_q".into(),
        drive: "d_y".into(),
        member: PENDING.into(),
        current_hash: crate::token_hash("dt_f_q.0.pending"),
        generation: 0,
        used_hashes: String::new(),
        created_at: T,
        last_used_at: None,
        revoked_at: None,
        current_used: false,
    };
    db.stmt(&azlin_proto::private::rows::family_insert(
        &master(),
        &pending_q,
    ));
    let waiting = "from drives where lockdown_pending_until is not null";
    let marker_of = |id: &str| {
        one(
            &db,
            &format!("select lockdown_pending_until from drives where id = '{id}'"),
        )
    };
    assert_eq!(db.count(waiting), 2);
    // the first drive's bucket write fails; the other drive is handed over all the same
    // (the tick reads the due drives in rowid order: `d_x` first, as both markers are equal)
    db.fail_once("update buckets");
    let failed = ready(crate::drives::finish_pending_lockdowns(&svc, notice_over()));
    assert!(failed.is_err(), "the tick reports the failure");
    db.assert_spent();
    assert!(
        marker_of("d_x").is_some(),
        "the drive that failed keeps its marker, nothing of it written"
    );
    assert_eq!(
        marker_of("d_y"),
        None,
        "the other drive was handed over all the same"
    );
    assert_eq!(family(&db, "f_q").member, "owner");
    // the next tick takes the one that failed
    ready(crate::drives::finish_pending_lockdowns(
        &svc,
        notice_over() + 300,
    ))
    .expect("next tick");
    assert_eq!(db.count(waiting), 0);
    assert_eq!(
        db.count("from lockdown_log where action = 'lockdown_completed'"),
        2
    );
}

// ---- REVIEW28 T1-5: a share's end and accept are whole or redone ---------------------------------

/// The token of drive `d_y`'s device `f_y`: the grantee of the shares below.
const GRANTEE: &str = "dt_f_y.0.the-grantee-device-token";

/// Paid drives `d_x` (the owner of a folder) and `d_y` (the grantee, a quota of 1 GiB).
fn two_drives() -> (Service<Sqlite>, Sqlite) {
    use azlin_proto::control::{Bucket, ReadOnlyWhy};
    let (svc, db) = paid_drive();
    let bucket = Bucket {
        name: "d-y".into(),
        block_id: 1,
        quota_bytes: azlin_proto::units::ByteSize::gib(1),
        read_only: false,
        canary: false,
        created_at: T - 86_400,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::Unpaid,
    };
    db.stmt(&rowsig::bucket_insert(&master(), &bucket));
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_y', 'd-y', 1, '100GB', {}, 'active', {}, {})",
        1i64 << 30,
        T + 30 * 86_400,
        T - 86_400
    ));
    let device = FamilyRow {
        family: "f_y".into(),
        drive: "d_y".into(),
        member: "owner".into(),
        current_hash: crate::token_hash(GRANTEE),
        generation: 0,
        used_hashes: String::new(),
        created_at: T - 86_400,
        last_used_at: Some(T - 86_400),
        revoked_at: None,
        current_used: true,
    };
    db.stmt(&azlin_proto::private::rows::family_insert(
        &master(),
        &device,
    ));
    db.exec(&format!(
        "insert into drive_members(drive, member, role, added_at) values('d_y', 'owner', 'owner', {})",
        T - 86_400
    ));
    (svc, db)
}

/// A request of the grantee's device.
fn as_grantee(method: &str, path: &str) -> Request {
    Request {
        headers: vec![("authorization".into(), format!("Bearer {GRANTEE}"))],
        ..call(method, path, "{}")
    }
}

/// `d_x` shares `shared/` with `d_y` read-write with a cap of `cap` bytes: the share's id.
fn share_to_grantee(svc: &Service<Sqlite>, cap: i64) -> String {
    let body = json!({"prefix": "shared/", "grantee": "d_y", "perms": "rw", "cap_bytes": cap});
    let r = ask(
        svc,
        call("POST", "/v1/drives/d_x/shares", &body.to_string()),
        T,
    );
    assert_eq!(r.status, 201, "{}", body_of(&r));
    body_of(&r)["share"]["id"]
        .as_str()
        .expect("the share's id")
        .to_string()
}

/// The quota of `d_y`'s bucket, as nodes read it.
fn grantee_quota(db: &Sqlite) -> Option<String> {
    one(db, "select quota_bytes from buckets where name = 'd-y'")
}

/// REVIEW28 T1-5: ending a share is one transaction - the grant's `revoked_at`, the signed
/// revocation of the share's credentials and the two log lines. Before, the grant was written
/// first and the rest after it as independent statements: a failure there left a share that said
/// "revoked" while its grantee's credentials went on for their 12 h, and the owner's repeat was a
/// 200 that redid nothing.
#[test]
fn t1_5_a_share_end_whose_second_step_fails_is_whole_or_redone() {
    let (svc, db) = two_drives();
    let sid = share_to_grantee(&svc, 1000);
    let r = ask(
        &svc,
        as_grantee("POST", &format!("/v1/drives/d_y/shares/{sid}/accept")),
        T + 5,
    );
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let full = (1i64 << 30).to_string();
    assert_eq!(
        grantee_quota(&db),
        Some((1i64 << 30).saturating_sub(1000).to_string()),
        "the cap is off the grantee's quota"
    );
    let end = || call("DELETE", &format!("/v1/drives/d_x/shares/{sid}"), "{}");
    let revoked = |db: &Sqlite| {
        one(
            db,
            &format!("select revoked_at from share_grants where id = '{sid}'"),
        )
    };
    let cut = |db: &Sqlite| {
        db.count(&format!(
            "from revocations where drive = 'd_x' and member = 'share:{sid}'"
        ))
    };
    let lines = |db: &Sqlite| db.count("from lockdown_log where action = 'share_revoked'");
    db.fail_once("insert into revocations");
    let r = ask(&svc, end(), T + 60);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(revoked(&db), None, "nothing of the end was written");
    assert_eq!((cut(&db), lines(&db)), (0, 0));
    // the repeat: whole
    let r = ask(&svc, end(), T + 120);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(revoked(&db), Some((T + 120).to_string()));
    assert_eq!(cut(&db), 1, "the credentials are cut once");
    assert_eq!(lines(&db), 2, "one line on each drive");
    assert_eq!(grantee_quota(&db), Some(full.clone()), "the cap is back");
    // asked once more: nothing is written twice
    let r = ask(&svc, end(), T + 180);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!((cut(&db), lines(&db)), (1, 2));
}

/// REVIEW28 T1-5: an accept whose reservation (the grantee's bucket quota) failed after the
/// grant's write is finished by its repeat. Before, the repeat found the grant accepted and
/// answered 200 without reserving: the grantee wrote into the shared folder on the owner's quota
/// side, with its own cap never taken off.
#[test]
fn t1_5_an_accept_whose_reserve_fails_is_reserved_by_its_repeat() {
    let (svc, db) = two_drives();
    let sid = share_to_grantee(&svc, 1000);
    let accept = || as_grantee("POST", &format!("/v1/drives/d_y/shares/{sid}/accept"));
    db.fail_once("update buckets");
    let r = ask(&svc, accept(), T + 5);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    let accepted = one(
        &db,
        &format!("select accepted_at from share_grants where id = '{sid}'"),
    );
    assert_eq!(accepted, Some((T + 5).to_string()), "the grant is accepted");
    assert_eq!(
        grantee_quota(&db),
        Some((1i64 << 30).to_string()),
        "the reservation failed"
    );
    let r = ask(&svc, accept(), T + 60);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        grantee_quota(&db),
        Some(((1i64 << 30) - 1000).to_string()),
        "the repeat took the cap off the grantee's quota"
    );
    assert_eq!(
        db.count("from lockdown_log where action = 'share_accepted'"),
        1,
        "one line"
    );
}

/// REVIEW28 T1-5: the quota check of an accept is part of its transaction. Two accepts at once
/// both fitted before (each read the caps without the other); the one that finds the other's cap
/// there when it commits is refused as `quota_too_small`.
#[test]
fn t1_5_two_accepts_that_do_not_both_fit_take_one() {
    let (svc, db) = two_drives();
    // 600 MB each: together more than the grantee's 1 GiB
    let cap = 600_000_000;
    let (first, second) = (share_to_grantee(&svc, cap), share_to_grantee(&svc, cap));
    assert_ne!(first, second);
    // the other accept commits right before this one's transaction
    db.interleave(
        "insert into lockdown_log",
        &format!("update share_grants set accepted_at = {T} where id = '{second}'"),
    );
    let r = ask(
        &svc,
        as_grantee("POST", &format!("/v1/drives/d_y/shares/{first}/accept")),
        T + 5,
    );
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "quota_too_small");
    db.assert_spent();
    let accepted = |sid: &str| {
        one(
            &db,
            &format!("select accepted_at from share_grants where id = '{sid}'"),
        )
    };
    assert_eq!(accepted(&first), None, "the one that did not fit");
    assert_eq!(accepted(&second), Some(T.to_string()));
    assert_eq!(
        db.count("from lockdown_log where action = 'share_accepted'"),
        0
    );
}

/// X-DELTA-EDGE-1: the refresh that hands a drive over (the recovery lockdown's notice is over, the
/// pending device refreshes before the tick did) revokes every other device's credentials with a
/// drive-wide row and mints the pending device's own - now the owner's - after it. The
/// credentials it gets are not cut off by the row its own refresh wrote, and the row exists (the
/// assertion is not vacuous).
#[test]
fn x_delta_edge_1_the_credentials_a_hand_over_refresh_mints_are_not_cut_off_by_its_own_revocation()
{
    let kit = key(1);
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let r = ask(&svc, recovery_lockdown(&kit, "nonce-0123456789abcdef"), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    let token = body_of(&r)["drive_token"]
        .as_str()
        .expect("the pending device's token")
        .to_string();
    let over = notice_over();
    let r = ask(
        &svc,
        with_token("POST", "/v1/drives/d_x/credentials", &token),
        over,
    );
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(marker(&db), None, "the refresh handed the drive over");
    let minted = principal_of(&body_of(&r)["credentials"], over);
    let rows = revocation_rows(&db);
    assert!(
        rows.iter().any(|r| r.member.is_none() && r.drive == "d_x"),
        "the hand-over wrote the drive's revocation: {rows:?}"
    );
    assert!(
        !azlin_proto::creds::is_revoked(&minted, &rows),
        "the hand-over refresh's credentials are cut off by its own revocation: issued {} against {rows:?}",
        minted.issued_at
    );
}
