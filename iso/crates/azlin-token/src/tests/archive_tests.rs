//! A locked drive on the token server: its refresh is refused with where it stands, its device
//! keeps its token, nothing new is granted on it; it comes back only to an owner who proves it -
//! one of the drive's recovery keys or one of its device keys signs the statement of a challenge
//! of this server (its purpose, the drive, the nonce, the expiry, the payment it unlocks),
//! counted once - and who paid three months. A device key is good for that and nothing else: a
//! recovery lockdown signed by one is refused, while a recovery key does both. A wrong key, a challenge sent again or out of time, any line that differs,
//! a payment before the proof and a checkout that is not paid are refused and spend nothing.

use super::*;
use azlin_contract::{archive_statement, device_key_statement, LOCK_AFTER_SECS};
use azlin_proto::master::MasterKey;
use azlin_proto::{keys, rowsig};
use ed25519_dalek::SigningKey;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, logged_actions, rows, steps, writes, T};
use crate::tests::{post, ready, scripted, scripted_sent, Row};

const DAY: i64 = 86_400;
/// The drive's old period end: locked 104 days after it, a while ago.
const PERIOD: i64 = T - 200 * DAY;
const LOCKED: i64 = PERIOD + 104 * DAY;

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn public(k: &SigningKey) -> String {
    azlin_proto::b64(k.verifying_key().as_bytes())
}

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// The recovery code's key of `d_x` (a key from before, in the drive row).
fn kit() -> SigningKey {
    key(3)
}

/// Drive `d_x` in `status`, paid until `period_until`, its recovery code's key `legacy` MAC'd as
/// the server does.
fn drive(status: &str, period_until: i64, legacy: Option<&SigningKey>) -> Row {
    let pk = legacy.map(public);
    let mac = pk
        .as_deref()
        .map(|p| rowsig::row_mac(&master(), &rowsig::recovery_msg("d_x", Some(p))));
    vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("block_id", json!(1)),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(1)),
        ("status", json!(status)),
        ("period_until", json!(period_until)),
        ("lockdown_pending_until", json!(null)),
        ("recovery_pubkey", json!(pk)),
        ("recovery_mac", json!(mac)),
    ]
}

/// The drive's row in the archive's index: proven or not, its live copy dropped or not.
fn archive_row(proven: bool, released: bool) -> Row {
    vec![
        ("drive", json!("d_x")),
        ("bucket", json!("d-x")),
        ("locked_at", json!(LOCKED)),
        ("state", json!("locked")),
        (
            "disk_label",
            json!(if released {
                json!("AZ-COLD-07")
            } else {
                json!(null)
            }),
        ),
        (
            "disk_path",
            json!(if released {
                json!("/Volumes/AZ-COLD-07/d_x")
            } else {
                json!(null)
            }),
        ),
        (
            "released_at",
            json!(if released {
                json!(LOCKED + 10 * DAY)
            } else {
                json!(null)
            }),
        ),
        (
            "proof_at",
            json!(if proven { json!(T - DAY) } else { json!(null) }),
        ),
        (
            "proof_key",
            json!(if proven {
                json!("recovery_key:rk_legacy")
            } else {
                json!(null)
            }),
        ),
    ]
}

/// The locked bucket as the nodes read it, signed.
fn locked_bucket() -> Row {
    let mut row: Row = vec![
        ("name", json!("d-x")),
        ("block_id", json!(1)),
        ("quota_bytes", json!(1)),
        ("read_only", json!(1)),
        ("canary", json!(0)),
        ("created_at", json!(T - 400 * DAY)),
        ("retention_days", json!(14)),
        ("ban_until", json!(null)),
        ("read_only_reason", json!("archived")),
        ("version", json!(3)),
    ];
    crate::drives::pending_tests::sign_bucket(&mut row, &master());
    row
}

/// A recovery key of `d_x` (`id`, `label`) in the table, MAC'd as the server does: a passkey or
/// a second kit.
fn key_row(id: &str, k: &SigningKey, label: &str) -> Row {
    let pk = public(k);
    let mac = rowsig::row_mac(&master(), &rowsig::recovery_key_msg(id, "d_x", &pk, label));
    vec![
        ("id", json!(id)),
        ("drive", json!("d_x")),
        ("pubkey", json!(pk)),
        ("label", json!(label)),
        ("created_at", json!(T - 86_400)),
        ("mac", json!(mac)),
    ]
}

/// The owner's family on a locked `d_x` paid until `period_until`, with `archive` as its row in
/// the index and `more` as its recovery keys besides the code's from before (`legacy`).
fn answers(
    status: &str,
    period_until: i64,
    legacy: Option<&SigningKey>,
    archive: Row,
    more: Vec<Row>,
) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows("owner", false);
    a.insert(
        0,
        ("from drives d", vec![drive(status, period_until, legacy)]),
    );
    a.insert(0, ("from buckets where name", vec![locked_bucket()]));
    a.push(("from drive_archives where drive", vec![archive]));
    a.push(("from recovery_keys where drive", more));
    a
}

/// A device key of `d_x` registered by family `f_p` (the caller's), MAC'd as the server does.
fn device_row(id: &str, k: &SigningKey) -> Row {
    let pk = public(k);
    let mac = rowsig::row_mac(&master(), &device_key_msg(id, "d_x", "f_p", &pk));
    vec![
        ("id", json!(id)),
        ("drive", json!("d_x")),
        ("family", json!("f_p")),
        ("pubkey", json!(pk)),
        ("mac", json!(mac)),
    ]
}

/// `a` with `devices` as the drive's device keys.
fn with_devices(
    mut a: Vec<(&'static str, Vec<Row>)>,
    devices: Vec<Row>,
) -> Vec<(&'static str, Vec<Row>)> {
    a.push(("from device_keys k", devices));
    a
}

/// A checkout of `d_x`'s tier in `status`, of `months`, `issued` of them as period tokens.
fn checkout_row(status: &str, tier: &str, months: i64, issued: i64) -> Row {
    vec![
        ("status", json!(status)),
        ("tier", json!(tier)),
        ("months", json!(months)),
        ("tokens_issued", json!(issued)),
    ]
}

fn locked_answers(archive: Row) -> Vec<(&'static str, Vec<Row>)> {
    answers("archived", PERIOD, Some(&kit()), archive, vec![])
}

fn sql_of(s: &J) -> &str {
    s["sql"].as_str().unwrap_or("")
}

/// A challenge of `svc` for `d_x`, asked at `now`: its body (`challenge`, `nonce`,
/// `expires_at`).
fn challenge_of(svc: &crate::Service<crate::tests::Scripted>, now: i64) -> J {
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/archive/challenge", "{}"), now));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    body
}

/// The challenge's expiry (seconds since 1970).
fn expires_of(c: &J) -> i64 {
    azlin_contract::Rfc3339::parse(c["expires_at"].as_str().unwrap())
        .unwrap()
        .unix()
}

/// A proof of challenge `c` naming `checkout`, `k` signing `statement` (the right one unless a
/// test makes another).
fn signed_body(k: &SigningKey, c: &J, checkout: Option<&str>, statement: &str) -> String {
    let sig = keys::ed::sign_b64(k, statement.as_bytes());
    let mut body = json!({"challenge": c["challenge"], "signature": sig});
    if let Some(checkout) = checkout {
        body["checkout_id"] = json!(checkout);
    }
    body.to_string()
}

/// A proof of challenge `c` naming `checkout`, signed by `k` over its statement.
fn proof_body(k: &SigningKey, c: &J, checkout: Option<&str>) -> String {
    let nonce = c["nonce"].as_str().unwrap();
    let statement = archive_statement("d_x", nonce, expires_of(c), checkout);
    signed_body(k, c, checkout, &statement)
}

fn prove(svc: &crate::Service<crate::tests::Scripted>, body: &str, now: i64) -> crate::Response {
    ready(svc.handle(call("POST", "/v1/drives/d_x/archive/proof", body), now))
}

/// Nothing counted, proven or paid.
fn spent_nothing(sent: &[J]) -> bool {
    !sent.iter().any(|s| {
        let q = sql_of(s);
        q.starts_with("insert into recovery_nonces")
            || q.starts_with("update drive_archives")
            || q.starts_with("update checkouts")
    })
}

#[test]
fn a_locked_drive_refuses_its_refresh_says_where_it_stands_and_keeps_the_token() {
    let (svc, seen) = scripted(locked_answers(archive_row(false, true)));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 403, "{body}");
    let said: azlin_contract::RefreshRefusal = serde_json::from_value(body.clone()).unwrap();
    let azlin_contract::RefreshRefusal::DriveArchived(wire) = said else {
        panic!("{body}");
    };
    assert_eq!(wire.state, azlin_contract::ArchiveState::Locked);
    assert_eq!(wire.locked_at.unix(), LOCKED);
    assert_eq!(
        wire.pay_through.unix(),
        PERIOD + 90 * DAY,
        "three months after its old period end"
    );
    assert!(!wire.proven);
    assert!(body.get("credentials").is_none() && body.get("drive_token").is_none());
    let written = writes(&seen);
    assert!(
        written
            .iter()
            .all(|w| !w.starts_with("update drive_tokens set current_hash")),
        "the token is not rotated: {written:#?}"
    );
}

#[test]
fn the_status_of_a_locked_drive_names_its_archive_and_the_lock() {
    let (svc, _) = scripted(locked_answers(archive_row(true, true)));
    let r = ready(svc.handle(call("GET", "/v1/drives/d_x", ""), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["status"], "archived", "{body}");
    assert_eq!(body["archive"]["state"], "locked", "{body}");
    assert_eq!(body["archive"]["proven"], true, "{body}");
    let notices = body["notices"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        notices.last().map(|n| n["kind"].clone()),
        Some(json!("archived")),
        "{body}"
    );
}

#[test]
fn nothing_new_is_granted_on_a_locked_drive() {
    let k = key(5);
    let pk = public(&k);
    let sig = keys::ed::sign_b64(&k, device_key_statement("d_x", &pk).as_bytes());
    let routes: Vec<(&str, String)> = vec![
        (
            "/v1/drives/d_x/members",
            json!({"member": "m_late"}).to_string(),
        ),
        ("/v1/drives/d_x/keys", json!({"perms": "rw"}).to_string()),
        (
            "/v1/drives/d_x/device_keys",
            json!({"public_key": pk, "signature": sig}).to_string(),
        ),
    ];
    for (path, body) in routes {
        let (svc, _) = scripted(locked_answers(archive_row(false, true)));
        let r = ready(svc.handle(call("POST", path, &body), T));
        let answer = body_of(&r);
        assert_eq!(r.status, 403, "{path}: {answer}");
        assert_eq!(answer["error"], "drive_archived", "{path}: {answer}");
    }
}

#[test]
fn a_proof_signed_with_the_recovery_code_is_taken_once_and_logged() {
    let (svc, _, sent) = scripted_sent(locked_answers(archive_row(false, true)));
    let c = challenge_of(&svc, T);
    assert!(
        c["challenge"].as_str().unwrap().starts_with("ac1.d_x."),
        "{c}"
    );
    let r = prove(&svc, &proof_body(&kit(), &c, None), T + 10);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["proven"], true, "{body}");
    assert_eq!(
        body["state"], "locked",
        "not paid yet: it stays locked: {body}"
    );
    let actions = logged_actions(&sent);
    let sent = sent.lock().unwrap().clone();
    let noted = sent
        .iter()
        .find(|s| sql_of(s).starts_with("insert into recovery_nonces"))
        .expect("the nonce is counted, as a recovery lockdown's");
    assert!(noted["args"][1]["value"].is_string(), "{noted}");
    let proof = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update drive_archives set proof_at"))
        .expect("the archive row says so");
    assert_eq!(
        proof["args"][0]["value"],
        json!(azlin_proto::time::day_start(T).to_string())
    );
    assert_eq!(
        proof["args"][1]["value"],
        json!("recovery_key:rk_legacy"),
        "{proof}"
    );
    assert!(
        actions.contains(&"archive_proof".to_string()),
        "{actions:?}"
    );
}

#[test]
fn a_recovery_key_from_the_drive_s_list_proves_the_owner_too() {
    let second = key(8);
    let more = vec![key_row("rk_kit2", &second, "second kit")];
    let a = answers(
        "archived",
        PERIOD,
        Some(&kit()),
        archive_row(false, true),
        more,
    );
    let (svc, _, sent) = scripted_sent(a);
    let c = challenge_of(&svc, T);
    let r = prove(&svc, &proof_body(&second, &c, None), T + 10);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let proof = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update drive_archives set proof_at"))
        .expect("proven");
    assert_eq!(
        proof["args"][1]["value"],
        json!("recovery_key:rk_kit2"),
        "{proof}"
    );
}

#[test]
fn a_device_key_proves_the_owner_for_a_restore() {
    let laptop = key(6);
    let a = with_devices(
        locked_answers(archive_row(false, true)),
        vec![device_row("dk_laptop", &laptop)],
    );
    let (svc, _, sent) = scripted_sent(a);
    for named in [None, Some("dk_laptop")] {
        let c = challenge_of(&svc, T);
        let nonce = c["nonce"].as_str().unwrap();
        let statement = archive_statement("d_x", nonce, expires_of(&c), None);
        let mut body: J =
            serde_json::from_str(&signed_body(&laptop, &c, None, &statement)).unwrap();
        if let Some(id) = named {
            body["key_id"] = json!(id);
        }
        let r = prove(&svc, &body.to_string(), T + 10);
        assert_eq!(r.status, 200, "{named:?}: {}", body_of(&r));
    }
    let sent = sent.lock().unwrap().clone();
    let proof = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update drive_archives set proof_at"))
        .expect("proven");
    assert_eq!(
        proof["args"][1]["value"],
        json!("device_key:dk_laptop"),
        "{proof}"
    );
}

#[test]
fn a_device_key_that_names_a_recovery_key_or_whose_device_was_removed_proves_nothing() {
    let laptop = key(6);
    // it names the code's key but the device key signed
    let a = with_devices(
        locked_answers(archive_row(false, true)),
        vec![device_row("dk_laptop", &laptop)],
    );
    let (svc, _, sent) = scripted_sent(a);
    let c = challenge_of(&svc, T);
    let mut body: J = serde_json::from_str(&proof_body(&laptop, &c, None)).unwrap();
    body["key_id"] = json!("rk_legacy");
    let r = prove(&svc, &body.to_string(), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert!(spent_nothing(&sent.lock().unwrap()));
    // a device whose family was revoked has no key any more: the query leaves it out
    let (svc, _, sent) = scripted_sent(with_devices(
        locked_answers(archive_row(false, true)),
        vec![],
    ));
    let c = challenge_of(&svc, T);
    let r = prove(&svc, &proof_body(&laptop, &c, None), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let asked = sent
        .iter()
        .find(|s| sql_of(s).contains("from device_keys k"))
        .expect("the device keys are asked for");
    assert!(sql_of(asked).contains("t.revoked_at is null"), "{asked}");
}

/// An open `d_x` (the code's key from before as its recovery key) with `devices` as its device
/// keys: what a recovery lockdown meets.
fn open_answers(devices: Vec<Row>) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows("owner", false);
    a.insert(
        0,
        (
            "from drives d",
            vec![drive("active", T + 30 * DAY, Some(&kit()))],
        ),
    );
    a.push(("from recovery_keys where drive", vec![]));
    with_devices(a, devices)
}

/// A recovery-key lockdown request (no drive token) signed by `k`.
fn lockdown_request(k: &SigningKey) -> crate::Request {
    let nonce = "nonce-0123456789abcdef";
    let sig = keys::ed::sign_b64(k, format!("lockdown:d_x:{nonce}").as_bytes());
    post(
        "/v1/drives/d_x/lockdown",
        &json!({"nonce": nonce, "signature": sig}).to_string(),
    )
}

#[test]
fn a_device_key_never_starts_a_recovery_lockdown() {
    let laptop = key(6);
    let (svc, seen) = scripted(open_answers(vec![device_row("dk_laptop", &laptop)]));
    let r = ready(svc.handle(lockdown_request(&laptop), T));
    assert_eq!(r.status, 401, "{}", body_of(&r));
    let written = writes(&seen);
    assert!(
        !written
            .iter()
            .any(|w| w.contains("insert into drive_tokens")),
        "no pending family: {written:#?}"
    );
}

#[test]
fn a_recovery_key_both_restores_and_starts_a_lockdown() {
    // the lockdown, on the open drive
    let (svc, seen) = scripted(open_answers(vec![]));
    let r = ready(svc.handle(lockdown_request(&kit()), T));
    assert_eq!(r.status, 202, "{}", body_of(&r));
    assert!(writes(&seen)
        .iter()
        .any(|w| w.contains("insert into drive_tokens")));
    // the restore's proof, on the locked drive
    let (svc, _) = scripted(locked_answers(archive_row(false, true)));
    let c = challenge_of(&svc, T);
    let r = prove(&svc, &proof_body(&kit(), &c, None), T + 10);
    assert_eq!(r.status, 200, "{}", body_of(&r));
}

#[test]
fn a_device_registers_its_key_while_the_drive_is_open_with_its_own_statement() {
    let k = key(5);
    let pk = public(&k);
    let (svc, _, sent) = scripted_sent(rows("owner", false));
    // a signature by another key, or over a lockdown's words: the device does not hold this one
    for wrong in [
        keys::ed::sign_b64(&key(9), device_key_statement("d_x", &pk).as_bytes()),
        keys::ed::sign_b64(&k, b"lockdown:d_x:nonce-0123456789abcdef"),
    ] {
        let body = json!({"public_key": pk, "signature": wrong}).to_string();
        let r = ready(svc.handle(call("POST", "/v1/drives/d_x/device_keys", &body), T));
        assert_eq!(r.status, 401, "{}", body_of(&r));
    }
    let sig = keys::ed::sign_b64(&k, device_key_statement("d_x", &pk).as_bytes());
    let body = json!({"public_key": pk, "signature": sig}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/device_keys", &body), T));
    let answer = body_of(&r);
    assert_eq!(r.status, 201, "{answer}");
    let id = answer["key_id"].as_str().expect("its id").to_string();
    assert!(id.starts_with("dk_"), "{id}");
    let sent = sent.lock().unwrap().clone();
    let insert = sent
        .iter()
        .find(|s| sql_of(s).starts_with("insert into device_keys"))
        .expect("stored apart from the recovery keys");
    assert_eq!(
        insert["args"][2]["value"],
        json!("f_p"),
        "the device's family: {insert}"
    );
    let mac = insert["args"][5]["value"].as_str().map(String::from);
    let msg = device_key_msg(&id, "d_x", "f_p", &pk);
    assert!(
        rowsig::mac_ok(&[master()], &msg, mac.as_deref()),
        "MAC'd: {insert}"
    );
    assert!(
        !sent
            .iter()
            .any(|s| sql_of(s).starts_with("insert into recovery_keys")),
        "never a recovery key"
    );
}

#[test]
fn a_signature_by_a_key_that_is_not_the_drive_s_is_refused_and_spends_nothing() {
    let (svc, _, sent) = scripted_sent(locked_answers(archive_row(false, true)));
    let c = challenge_of(&svc, T);
    let r = prove(&svc, &proof_body(&key(9), &c, None), T + 10);
    let body = body_of(&r);
    assert_eq!(r.status, 401, "{body}");
    assert_eq!(body["error"], "bad_signature", "{body}");
    assert!(
        spent_nothing(&sent.lock().unwrap()),
        "the challenge is not spent"
    );
}

#[test]
fn a_statement_that_differs_in_any_line_proves_nothing() {
    let (svc, _, sent) = scripted_sent(locked_answers(archive_row(false, true)));
    let c = challenge_of(&svc, T);
    let nonce = c["nonce"].as_str().unwrap();
    let expires = expires_of(&c);
    let right = archive_statement("d_x", nonce, expires, Some("ck_paid"));
    let others = [
        // another purpose
        right.replacen("azlin-archive-restore-v1", "azlin-archive-restore-v2", 1),
        // another drive
        archive_statement("d_y", nonce, expires, Some("ck_paid")),
        // another nonce
        archive_statement("d_x", "another-nonce-0123", expires, Some("ck_paid")),
        // another expiry
        archive_statement("d_x", nonce, expires + 60, Some("ck_paid")),
        // another payment than the one the proof names
        archive_statement("d_x", nonce, expires, Some("ck_other")),
        archive_statement("d_x", nonce, expires, None),
    ];
    for statement in others {
        let r = prove(
            &svc,
            &signed_body(&kit(), &c, Some("ck_paid"), &statement),
            T + 10,
        );
        assert_eq!(r.status, 401, "{statement:?}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "bad_signature");
    }
    assert!(spent_nothing(&sent.lock().unwrap()));
}

#[test]
fn a_challenge_answered_before_is_refused() {
    let mut a = locked_answers(archive_row(false, true));
    // the challenge's nonce was counted for this drive already
    a.insert(0, ("from recovery_nonces", vec![vec![("used", json!(1))]]));
    let (svc, _, sent) = scripted_sent(a);
    let c = challenge_of(&svc, T);
    let r = prove(&svc, &proof_body(&kit(), &c, None), T + 10);
    let body = body_of(&r);
    assert_eq!(r.status, 409, "{body}");
    assert_eq!(body["error"], "challenge_used", "{body}");
    let sent = sent.lock().unwrap().clone();
    assert!(
        !sent
            .iter()
            .any(|s| sql_of(s).starts_with("update drive_archives")),
        "a replay proves nothing"
    );
}

#[test]
fn a_challenge_out_of_time_or_not_this_server_s_is_refused() {
    let (svc, _) = scripted(locked_answers(archive_row(false, true)));
    let c = challenge_of(&svc, T);
    let late = prove(&svc, &proof_body(&kit(), &c, None), T + 301);
    assert_eq!(late.status, 401, "{}", body_of(&late));
    assert_eq!(body_of(&late)["error"], "bad_challenge");
    // one made up, with the same shape and a MAC of another master
    let other = MasterKey::new(0, [8; 32]);
    let expires = T + 200;
    let nonce = "abcdefghijklmnopqrstuvwx";
    let forged_mac = rowsig::row_mac(
        &other,
        &rowsig::Msg::new("archive_challenge")
            .text("d_x")
            .int(expires)
            .text(nonce)
            .bytes(),
    );
    let forged = json!({
        "challenge": format!("ac1.d_x.{expires}.{nonce}.{forged_mac}"),
        "nonce": nonce,
        "expires_at": azlin_proto::time::rfc3339(expires),
    });
    let r = prove(&svc, &proof_body(&kit(), &forged, None), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    // one of this server for another drive
    let mut theirs = c.clone();
    theirs["challenge"] = json!(c["challenge"]
        .as_str()
        .unwrap()
        .replacen("ac1.d_x.", "ac1.d_y.", 1));
    let r = prove(&svc, &proof_body(&kit(), &theirs, None), T + 10);
    assert_eq!(r.status, 401, "{}", body_of(&r));
}

#[test]
fn a_drive_without_any_key_cannot_be_brought_back() {
    let (svc, _) = scripted(answers(
        "archived",
        PERIOD,
        None,
        archive_row(false, true),
        vec![],
    ));
    let c = challenge_of(&svc, T);
    let r = prove(&svc, &proof_body(&kit(), &c, None), T + 10);
    let body = body_of(&r);
    assert_eq!(r.status, 403, "{body}");
    assert_eq!(body["error"], "no_key", "{body}");
}

#[test]
fn a_proof_naming_a_paid_checkout_credits_its_months_at_once_without_naming_it_in_the_log() {
    let mut a = locked_answers(archive_row(false, true));
    // six months paid, one issued as a period token so far: three of the other five pay the debt
    a.push((
        "from checkouts where id",
        vec![checkout_row("approved", "100GB", 6, 1)],
    ));
    let (svc, _, sent) = scripted_sent(a);
    let c = challenge_of(&svc, T);
    let r = prove(&svc, &proof_body(&kit(), &c, Some("ck_paid")), T + 10);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let actions = logged_actions(&sent);
    let moved = steps(&sent);
    let sent = sent.lock().unwrap().clone();
    let issued = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update checkouts set tokens_issued"))
        .expect("the checkout's months move on");
    assert_eq!(issued["args"][0]["value"], json!("3"), "{issued}");
    assert_eq!(issued["args"][1]["value"], json!("ck_paid"), "{issued}");
    assert_eq!(issued["args"][2]["value"], json!("1"), "compared: {issued}");
    // the period moves on from its old end, the drive staying locked (its row MAC'd, WO-1), and
    // only with the checkout: the same transaction refuses both when the checkout's count moved
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(
        (
            moved[0].status.as_str(),
            moved[0].period_until,
            moved[0].was
        ),
        ("archived", Some(PERIOD + 90 * DAY), 0),
        "{moved:?}"
    );
    let order: Vec<&str> = sent
        .iter()
        .map(sql_of)
        .filter(|q| q.starts_with("update checkouts") || q.starts_with("update drives set tier"))
        .collect();
    assert_eq!(
        order.len(),
        2,
        "the checkout's count first, then the drive: {order:?}"
    );
    assert!(order[0].starts_with("update checkouts"), "{order:?}");
    assert!(actions.contains(&"archive_paid".to_string()), "{actions:?}");
    for s in &sent {
        if sql_of(s).starts_with("insert into lockdown_log") {
            let detail = s["args"][4]["value"].as_str().unwrap_or("");
            assert!(
                !detail.contains("ck_paid"),
                "the drive's log names no payment: {detail}"
            );
        }
    }
}

#[test]
fn a_checkout_not_paid_or_of_another_tier_is_refused_and_spends_nothing() {
    for (row, code) in [
        (checkout_row("pending", "100GB", 3, 0), "checkout_not_paid"),
        (checkout_row("approved", "1TB", 3, 0), "checkout_other_tier"),
    ] {
        let mut a = locked_answers(archive_row(false, true));
        a.push(("from checkouts where id", vec![row]));
        let (svc, _, sent) = scripted_sent(a);
        let c = challenge_of(&svc, T);
        let r = prove(&svc, &proof_body(&kit(), &c, Some("ck_x")), T + 10);
        assert_eq!(r.status, 409, "{}", body_of(&r));
        assert_eq!(body_of(&r)["error"], code);
        assert!(spent_nothing(&sent.lock().unwrap()), "{code}");
    }
}

#[test]
fn a_payment_on_a_locked_drive_before_the_proof_is_refused_and_spends_nothing() {
    let (svc, _, sent) = scripted_sent(locked_answers(archive_row(false, true)));
    let token = json!({"tier": "100GB", "year": 2026, "nonce": "00", "signature": "AA=="});
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/redeem", &token.to_string()), T));
    let body = body_of(&r);
    assert_eq!(r.status, 403, "{body}");
    let said: azlin_contract::RedeemRefusal = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(
        said,
        azlin_contract::RedeemRefusal::ArchiveProofRequired,
        "{body}"
    );
    let sent = sent.lock().unwrap().clone();
    assert!(
        !sent.iter().any(|s| {
            let q = sql_of(s);
            q.starts_with("insert into period_tokens") || q.starts_with("update drives")
        }),
        "no token spent, no period moved"
    );
    // a voucher's days the same
    let voucher = json!({"code": "AAAA-BBBB-CCCC", "drive_id": "d_x"});
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &voucher.to_string()), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "archive_proof_required");
}

#[test]
fn a_month_on_a_locked_drive_counts_from_its_old_period_end_and_keeps_it_locked() {
    let at = |status: &str, until: Option<i64>| azlin_proto::rowsig::DriveFields {
        id: "d_x".into(),
        bucket: "d-x".into(),
        tier: "100GB".into(),
        quota_bytes: azlin_proto::units::ByteSize::gib(1),
        status: status.into(),
        period_until: until.map(azlin_proto::units::UnixSecs::new),
        recovery_keys: azlin_proto::rowsig::RecoveryKeys::NeverHad,
    };
    let month = azlin_proto::units::Days::new(30).secs();
    let after = |status: &str, until: Option<i64>| {
        let mut f = at(status, until);
        add_period(&mut f, T + DAY, month);
        (f.status, f.period_until.map(|t| t.get()))
    };
    // locked: from the old end (the time kept is paid first), still locked
    for status in ["archived", "restore_pending"] {
        assert_eq!(
            after(status, Some(PERIOD)),
            (status.to_string(), Some(PERIOD + 30 * DAY)),
            "{status}"
        );
    }
    // lapsed: from tomorrow, open again; paid: added to the period
    assert_eq!(
        after("read_only", Some(PERIOD)),
        ("active".into(), Some(T + DAY + 30 * DAY))
    );
    assert_eq!(
        after("active", Some(T + 10 * DAY)),
        ("active".into(), Some(T + 40 * DAY))
    );
    // no period yet: counted from tomorrow, or from 0 when locked
    assert_eq!(
        after("active", None),
        ("active".into(), Some(T + DAY + 30 * DAY))
    );
    assert_eq!(after("archived", None), ("archived".into(), Some(30 * DAY)));
}

#[test]
fn proven_with_two_of_its_three_months_paid_a_drive_stays_locked() {
    let paid = PERIOD + 60 * DAY;
    let a = answers(
        "archived",
        paid,
        Some(&kit()),
        archive_row(true, true),
        vec![],
    );
    let (svc, _, sent) = scripted_sent(a);
    let wire = ready(restore_due(&svc, "d_x", T))
        .expect("answered")
        .expect("still locked");
    assert_eq!(wire.state, azlin_contract::ArchiveState::Locked);
    assert!(wire.proven);
    let sent = sent.lock().unwrap().clone();
    assert!(
        !sent.iter().any(|s| sql_of(s).starts_with("update drives")),
        "nothing moves before the three months are paid"
    );
}

#[test]
fn proven_and_paid_a_drive_whose_files_left_the_servers_waits_for_the_operator() {
    // three months paid since its old period end
    let paid = PERIOD + 90 * DAY;
    let a = answers(
        "archived",
        paid,
        Some(&kit()),
        archive_row(true, true),
        vec![],
    );
    let (svc, _, sent) = scripted_sent(a);
    let wire = ready(restore_due(&svc, "d_x", T)).expect("answered");
    assert_eq!(
        wire.map(|w| w.state),
        Some(azlin_contract::ArchiveState::RestorePending)
    );
    let actions = logged_actions(&sent);
    let sent = sent.lock().unwrap().clone();
    let pending = crate::drives::pending_tests::steps(&std::sync::Mutex::new(sent.clone()));
    assert_eq!(
        pending
            .iter()
            .map(|p| p.status.as_str())
            .collect::<Vec<_>>(),
        vec!["restore_pending"],
        "the drive waits for the operator (its row MAC'd, WO-1): {pending:?}"
    );
    let log = sent
        .iter()
        .find(|s| {
            sql_of(s).starts_with("insert into lockdown_log")
                && s["args"][2]["value"] == "restore_pending"
        })
        .expect("the operator's task");
    assert!(
        sql_of(log).contains("where changes() = 1"),
        "logged once: {log}"
    );
    let detail = log["args"][4]["value"].as_str().unwrap_or("");
    assert!(detail.contains("AZ-COLD-07"), "it names the disk: {detail}");
    assert!(
        actions.contains(&"restore_pending".to_string()),
        "{actions:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|s| sql_of(s).starts_with("update buckets set")),
        "the bucket stays locked until the files are back"
    );
}

#[test]
fn proven_and_paid_a_drive_whose_files_never_left_opens_at_once_and_owes_nothing_for_the_wait() {
    // four months paid: three for the time it was kept, one that starts now
    let paid = PERIOD + 120 * DAY;
    let a = answers(
        "archived",
        paid,
        Some(&kit()),
        archive_row(true, false),
        vec![],
    );
    let (svc, _, sent) = scripted_sent(a);
    let wire = ready(restore_due(&svc, "d_x", T)).expect("answered");
    assert_eq!(wire, None, "open again");
    let actions = logged_actions(&sent);
    let sent = sent.lock().unwrap().clone();
    let opened = crate::drives::pending_tests::steps(&std::sync::Mutex::new(sent.clone()));
    let tomorrow = azlin_proto::time::day_start(T) + DAY;
    assert_eq!(opened.len(), 1, "the drive opens: {opened:?}");
    assert_eq!(
        (opened[0].status.as_str(), opened[0].period_until),
        ("active", Some(tomorrow + 30 * DAY)),
        "the month paid beyond the three starts now: {opened:?}"
    );
    let bucket = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update buckets set"))
        .expect("the bucket opens, signed");
    assert_eq!(bucket["args"][2]["value"], json!("0"), "{bucket}");
    assert_eq!(
        bucket["args"][8]["value"],
        json!("unpaid"),
        "no reason left: {bucket}"
    );
    assert!(
        actions.contains(&"archive_restored".to_string()),
        "{actions:?}"
    );
    assert_eq!(LOCK_AFTER_SECS, 104 * DAY);
}

/// TESTREVIEW27 (archive_tests.rs:490): every archive test had a live token family, but the
/// retention forgets an unpaid drive's idle families after 120 days, so an owner may come back
/// to a locked drive with no token at all. The recovery code alone starts the way back: its
/// lockdown is taken on the locked drive without any family (a pending one is made), and when
/// its notice ends the pending family is handed over as the owner's, which then asks for the
/// archive challenge and proves the drive (the proof itself: the tests above).
#[test]
fn an_archived_drive_whose_families_were_forgotten_comes_back_with_its_recovery_code_alone() {
    // the locked drive, its families all gone
    let mut answers = locked_answers(archive_row(false, true));
    answers.retain(|(needle, _)| !needle.contains("from drive_tokens"));
    answers.push(("from drive_tokens", vec![]));
    let (svc, seen) = scripted(with_devices(answers, vec![]));
    let r = ready(svc.handle(lockdown_request(&kit()), T));
    assert_eq!(r.status, 202, "{}", body_of(&r));
    let written = writes(&seen);
    assert!(
        written
            .iter()
            .any(|w| w.contains("insert into drive_tokens")),
        "a pending family for the owner: {written:#?}"
    );
    // its notice over: the pending family becomes the owner's on the archived drive
    let due: Row = vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("status", json!("archived")),
    ];
    let mut answers = crate::drives::pending_tests::rows_of(
        crate::drives::pending_tests::PENDING,
        true,
        "archived",
    );
    answers.insert(0, ("from drives where lockdown_pending_until", vec![due]));
    // the hand-over reads the drive's pending family (MAC'd as the server does)
    let pending = answers
        .iter()
        .find(|(needle, _)| needle.contains("from drive_tokens where family"))
        .map(|(_, rows)| rows.clone())
        .expect("the fixture's family");
    answers.insert(
        0,
        (
            "from drive_tokens where drive = ? and member = 'recovery-pending'",
            pending,
        ),
    );
    let (svc, seen, sent) = scripted_sent(answers);
    let done = ready(crate::drives::finish_pending_lockdowns(&svc, T + 3 * DAY));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    let handed = sent
        .lock()
        .unwrap()
        .iter()
        .find(|s| sql_of(s).starts_with("update drive_tokens set member = ?"))
        .cloned()
        .expect("the pending family is handed over");
    assert_eq!(handed["args"][0]["value"], json!("owner"), "{handed}");
    assert!(
        writes(&seen)
            .iter()
            .any(|w| w.contains("lockdown_pending_until = null")),
        "the lockdown is over"
    );
}

/// A request to `path` with `token` as the drive token.
fn with_token(path: &str, token: &str) -> crate::Request {
    let mut r = post(path, "{}");
    r.headers
        .push(("authorization".into(), format!("Bearer {token}")));
    r
}

/// TESTREVIEW27 (archive_tests.rs:898, :490), on a real SQLite and through to the challenge: a
/// locked drive whose families were all forgotten. The recovery code's lockdown gives a pending
/// token (202); that token gets no archive challenge while the notice runs; once the tick hands
/// the drive over, the same token is the owner's and gets the challenge (200) that starts the
/// owner's proof. Before, the test stopped at the scripted hand-over.
#[test]
fn a_forgotten_owner_gets_the_archive_challenge_with_the_handed_over_token() {
    use crate::sqlite_db::{change_bucket, seed_drive, sqlite_service};
    let (svc, db) = sqlite_service();
    seed_drive(&db, "archived", PERIOD, T);
    // the retention forgot every family of the unpaid drive
    db.exec("delete from drive_tokens");
    let pk = public(&kit());
    let mac = rowsig::row_mac(&master(), &rowsig::recovery_msg("d_x", Some(&pk)));
    db.exec(&format!(
        "update drives set recovery_pubkey = '{pk}', recovery_mac = '{mac}' where id = 'd_x'"
    ));
    change_bucket(&svc, |_, h| {
        h.hold(azlin_proto::control::ReadOnlyWhy::Archived)
    });
    db.exec(&format!(
        "insert into drive_archives(drive, bucket, locked_at, period_until, state) values('d_x', 'd-x', {LOCKED}, {PERIOD}, 'locked')"
    ));
    let challenge = "/v1/drives/d_x/archive/challenge";
    // the recovery code alone starts the way back
    let r = ready(svc.handle(lockdown_request(&kit()), T));
    assert_eq!(r.status, 202, "{}", body_of(&r));
    let token = body_of(&r)["drive_token"]
        .as_str()
        .expect("a pending token")
        .to_string();
    assert_eq!(
        db.count("from drive_tokens where member = 'recovery-pending'"),
        1
    );
    // while the notice runs, the pending token gets no challenge
    let early = ready(svc.handle(with_token(challenge, &token), T + DAY));
    assert_ne!(early.status, 200, "{}", body_of(&early));
    // the notice over: the tick hands the drive over, the token is the owner's
    ready(crate::drives::finish_pending_lockdowns(&svc, T + 3 * DAY)).expect("the tick");
    assert_eq!(
        db.count("from drive_tokens where member = 'owner' and revoked_at is null"),
        1,
        "the pending family is the owner's"
    );
    let r = ready(svc.handle(with_token(challenge, &token), T + 3 * DAY));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let c = body_of(&r)["challenge"].as_str().unwrap_or("").to_string();
    assert!(c.starts_with("ac1.d_x."), "{c}");
    assert_eq!(
        db.column("select status from drives where id = 'd_x'"),
        vec![Some("archived".to_string())],
        "still locked: the proof and the payment open it"
    );
}
