//! A grant whose answer was lost, asked again, on Turso's SQL (TESTREVIEW27 lib.rs:1500, the
//! guard tests left on `Scripted`): the first try runs on the real SQLite stand-in
//! (`tests/sqlite_db.rs`) and loses its answer or fails after its transaction, and the same
//! request again meets what that try left in the database - its kept answer, its family, its
//! count - not rows a script stitched together from the statements the first try sent. So the
//! guards decide as the database runs them: the kept answer's lookup by caller, the family's
//! compare-and-swap, `insert or ignore`, the counts.

use azlin_contract::ALREADY_ANSWERED;
use azlin_proto::rowsig::{self, FamilyRow};
use ed25519_dalek::SigningKey;
use serde_json::json;

use crate::drives::pending_tests::{body_of, call, PENDING, T};
use crate::grant_tests::{family_in, generation_in, keyed, KEY};
use crate::races_sqlite_tests::{
    claimable, key, master, one, paid_drive, public, recovery_key, FIRST,
};
use crate::sqlite_db::Sqlite;
use crate::tests::{post, ready};
use crate::{Request, Response, Service};

/// Another idempotency key.
const OTHER: &str = "DwwODQsKCQgHBgUEAwIBAA";

/// The family `id` as stored.
fn family(db: &Sqlite, id: &str) -> FamilyRow {
    let text = |col: &str| one(db, &format!("select {col} from drive_tokens where family = '{id}'"));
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
    db.stmt(&rowsig::family_insert(&master(), f));
}

/// The one family the first try granted (live, not the owner's `f_p`).
fn granted(db: &Sqlite) -> String {
    let live = db.column("select family from drive_tokens where family != 'f_p' and revoked_at is null");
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
        one(&db, "select revoked_at from drive_tokens where family = 'f_p'").is_some(),
        "the lockdown revoked the asking device's family"
    );
    assert_eq!(db.count("from idempotent_answers"), 1, "kept with the revocation");
    assert!(!family(&db, &f).current_used, "its token was never presented");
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
    assert!(body["credentials"]["access_key_id"].is_string(), "a whole grant: {body}");
    assert_eq!(db.count("from drive_tokens"), 2, "no second family");
    let pause = T + crate::drives::LOCKDOWN_DELETE_PAUSE_SECS;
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
    let late = T + crate::drives::LOCKDOWN_REPEAT_SECS + 1;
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
    db.stmt(&rowsig::family_insert(&master(), &laptop));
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
    assert_eq!(family(&db, &f).generation, 0, "the first's grant not rotated for it");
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

/// A pick-up whose transaction went in and whose answer was lost, asked again twice: the same
/// pick-up each time - its member, its family rotated once more each time, one pick-up counted -
/// not a second family or a second count.
#[test]
fn a_claim_whose_answer_was_lost_is_one_pick_up_however_often_it_is_asked_again() {
    let (svc, db) = claimable(0);
    db.lose_answer_once("insert into drive_tokens");
    let r = ask(&svc, claim(KEY), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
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
        assert_eq!(body["member"], "pickup-1", "the first pick-up's member: {body}");
        assert_eq!(
            body["claims_left"],
            crate::pool::CLAIMS_MAX - 1,
            "one pick-up counted: {body}"
        );
        let token = body["drive_token"].as_str().unwrap_or_default();
        assert_eq!(family_in(token), f, "repeat {n}: {body}");
        assert_eq!(generation_in(token), n, "repeat {n}: {body}");
        assert_eq!(one(&db, "select claims from drive_claims"), Some("1".into()), "repeat {n}");
        assert_eq!(db.count("from drive_tokens"), 2, "repeat {n}: no second family");
    }
}

/// The last pick-up whose answer was lost is answered when asked again, although no pick-up is
/// left by then.
#[test]
fn the_last_pick_up_whose_answer_was_lost_is_answered_although_none_is_left() {
    let (svc, db) = claimable(crate::pool::CLAIMS_MAX - 1);
    db.lose_answer_once("insert into drive_tokens");
    let r = ask(&svc, claim(KEY), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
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

/// A device added whose answer was lost is the same device when asked again: its member, its
/// family - not a second device.
#[test]
fn a_member_whose_answer_was_lost_is_the_same_member_when_asked_again() {
    let (svc, db) = paid_drive();
    let add = || keyed(call("POST", "/v1/drives/d_x/members", r#"{"member": "laptop"}"#), KEY);
    db.lose_answer_once("insert into drive_tokens");
    let r = ask(&svc, add(), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let f = granted(&db);
    let r = ask(&svc, add(), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["member"], "laptop", "{body}");
    assert_eq!(family_in(body["drive_token"].as_str().unwrap_or_default()), f, "{body}");
    assert_eq!(db.count("from drive_tokens"), 2, "no second device");
    assert_eq!(db.count("from drive_members where member = 'laptop'"), 1);
}

/// A restore whose answer was lost is queued once: asked again, the same request id, one row.
#[test]
fn a_restore_whose_answer_was_lost_is_queued_once() {
    let (svc, db) = paid_drive();
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        keyed(call("POST", "/v1/drives/d_x/restore", &body), KEY)
    };
    db.lose_answer_once("insert into restore_requests");
    let r = ask(&svc, restore(), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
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
    let body = json!({"recovery_pubkey": public(new), "label": label, "nonce": NONCE, "signature": sig});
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
    db.interleave("insert into recovery_keys", &recovery_key("rk_other", &passkey, "other"));
    let r = ask(&svc, add_key(&kit, &passkey, "passkey"), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_exists");
    assert_eq!(
        db.count(&format!("from recovery_keys where pubkey = '{}'", public(&passkey))),
        1,
        "the key once"
    );
    // the tenth key, added by another device meanwhile
    let mut held: Vec<(String, SigningKey)> = vec![("rk_kit".into(), kit.clone())];
    held.extend((10..18u8).map(|n| (format!("rk_{n}"), key(n))));
    let refs: Vec<(&str, &SigningKey)> = held.iter().map(|(i, k)| (i.as_str(), k)).collect();
    let (svc, db) = with_keys(&refs);
    assert_eq!(db.count("from recovery_keys"), 9);
    db.interleave("insert into recovery_keys", &recovery_key("rk_tenth", &key(30), "tenth"));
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
        db.try_exec(&recovery_key("rk_dup", &passkey, "dup")).is_err(),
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
    let clock = one(&db, "select lockdown_pending_until from drives where id = 'd_x'");
    assert!(clock.is_some(), "pending");
    let r = ask(&svc, recovery_lockdown(&passkey, "nonce-another-0123456789"), T + 3600);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lockdown_pending");
    assert!(body_of(&r)["pending_until"].is_string());
    assert_eq!(
        one(&db, "select lockdown_pending_until from drives where id = 'd_x'"),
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

/// A recovery key added whose answer was lost: the same request again (its key, its nonce) is
/// answered as the first was, and the key is there once.
#[test]
fn a_recovery_key_whose_answer_was_lost_is_added_once() {
    let (kit, passkey) = (key(1), key(2));
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    let add = || keyed(add_key(&kit, &passkey, "passkey"), KEY);
    db.lose_answer_once("insert into recovery_keys");
    let r = ask(&svc, add(), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let id = one(
        &db,
        &format!("select id from recovery_keys where pubkey = '{}'", public(&passkey)),
    )
    .expect("the first try stored the key");
    let r = ask(&svc, add(), T + 5);
    let answer = body_of(&r);
    assert_eq!(r.status, 201, "{answer}");
    assert_eq!(answer["key_id"], json!(id), "{answer}");
    assert_eq!(db.count("from recovery_keys"), 2, "added once");
}

/// A recovery-key lockdown whose answer was lost: signed again with a fresh nonce (the first
/// request replayed gets nothing, F14) under the same key, it hands over the pending family of
/// the first try, rotated once more - no second pending family - and the new nonce counts once.
#[test]
fn a_recovery_lockdown_whose_answer_was_lost_hands_the_same_family_to_a_new_signature() {
    let kit = key(1);
    let (svc, db) = with_keys(&[("rk_kit", &kit)]);
    db.lose_answer_once("insert into drive_tokens");
    let r = ask(&svc, keyed(recovery_lockdown(&kit, "nonce-0123456789abcdef"), KEY), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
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
    assert_eq!(db.count("from recovery_nonces"), 2, "the new nonce counts once");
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
    db.stmt(&rowsig::family_insert(&master(), &held_family()));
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
    one(db, "select revoked_at from drive_tokens where family = 'f_r'").is_some()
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
    let lost = body["drive_token"].as_str().expect("the next token").to_string();
    assert!(!family(&db, "f_r").current_used, "nobody presented the new token yet");
    // the answer never arrived: the device asks again with the token it still holds
    let r = ask(&svc, refresh_with(HELD), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "a lost answer, not a reuse: {body}");
    assert!(!revoked(&db), "the family stays");
    let next = body["drive_token"].as_str().expect("a new token").to_string();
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
    let next = body_of(&r)["drive_token"].as_str().unwrap_or_default().to_string();
    let r = ask(&svc, with_token("GET", "/v1/drives/d_x", &next), T + 5);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(family(&db, "f_r").current_used, "its first use marks it used");
    let r = ask(&svc, refresh_with(HELD), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "token_reuse");
    assert!(revoked(&db));
}

/// A grant asked with the token of a refresh whose answer was lost is the device's own, not a
/// reuse: authenticated, nothing revoked.
#[test]
fn a_grant_with_the_token_of_a_lost_refresh_is_no_reuse() {
    let (svc, db) = holding("active", T + 30 * 86_400);
    let r = ask(&svc, refresh_with(HELD), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let caller = ready(crate::drives::authenticate(&svc, "d_x", &refresh_with(HELD), T + 5));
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
    assert_eq!(family(&db, "f_r").generation, 2, "it was: the rotation went in");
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
    assert_eq!(family(&db, "f_r").current_hash, theirs.current_hash, "the other's row stands");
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
    db.fail_once("update drives set status = 'active'");
    let r = ask(&svc, refresh_with(HELD), T);
    let body = body_of(&r);
    assert_eq!(r.status, 503, "{body}");
    assert_eq!(body["spent"], json!(false), "{body}");
    let said: azlin_contract::RefreshRefusal = serde_json::from_value(body.clone()).unwrap();
    assert!(said.spent_nothing(), "the contract reads it as not spent: {said:?}");
    let now = family(&db, "f_r");
    assert_eq!(
        (now.generation, now.current_hash),
        (1, crate::token_hash(HELD)),
        "the token was not spent"
    );
}
