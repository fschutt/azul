//! A drive's recovery keys (§18.7, D51): several per drive, each with its own id and label; a
//! lockdown signed by any of them works; the last one is never removed.

use azlin_proto::master::MasterKey;
use azlin_proto::{keys, rowsig};
use ed25519_dalek::SigningKey;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{
    body_of, bucket_read_only, call, rows, rows_of, writes, PENDING, T,
};
use crate::grant_tests::{
    after_first, family_in, family_of_insert, generation_in, kept_row, keyed, plain, run, sent_any,
    statement, KEY,
};
use crate::tests::{post, ready, scripted, scripted_sent, Fail, Row};
use crate::Request;

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn public(k: &SigningKey) -> String {
    azlin_proto::b64(k.verifying_key().as_bytes())
}

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// Drive `d_x` as `rows` has it, with `legacy` as its key from before (`drives.recovery_pubkey`),
/// MAC'd as the server does.
fn drive_with(legacy: Option<&SigningKey>, pending: bool) -> Row {
    drive_of(legacy, pending, "active")
}

/// [`drive_with`] in `status` (`read_only`: unpaid past its grace).
fn drive_of(legacy: Option<&SigningKey>, pending: bool, status: &str) -> Row {
    let pk = legacy.map(public);
    let mac = pk
        .as_deref()
        .map(|p| rowsig::row_mac(&master(), &rowsig::recovery_msg("d_x", Some(p))));
    let until = if pending {
        json!(T + 86_400)
    } else {
        json!(null)
    };
    vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("block_id", json!(1)),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(1)),
        ("status", json!(status)),
        ("period_until", json!(T + 30 * 86_400)),
        ("lockdown_pending_until", until),
        ("recovery_pubkey", json!(pk)),
        ("recovery_mac", json!(mac)),
    ]
}

/// A `recovery_keys` row of `d_x`, MAC'd as the server does.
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

/// `member`'s family on drive `d_x`, the drive's key from before `legacy` and `more` in the table.
fn answers(
    member: &str,
    pending: bool,
    legacy: Option<&SigningKey>,
    more: Vec<Row>,
) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows(member, pending);
    a.insert(0, ("from drives d", vec![drive_with(legacy, pending)]));
    a.push(("from recovery_keys where drive", more));
    a
}

/// A recovery-key lockdown request signed by `k`, naming `key_id` when given.
fn lockdown_body(k: &SigningKey, key_id: Option<&str>) -> String {
    let nonce = "nonce-0123456789abcdef";
    let sig = keys::ed::sign_b64(k, format!("lockdown:d_x:{nonce}").as_bytes());
    let mut b = json!({"nonce": nonce, "signature": sig});
    if let Some(id) = key_id {
        b["key_id"] = json!(id);
    }
    b.to_string()
}

const NONCE: &str = "nonce-fedcba9876543210";

/// `body` with a signature by `k` over `<what>:<nonce>`: what changing the recovery keys and
/// calling a recovery-key lockdown off take (F12, option 1 + C).
fn signed(k: &SigningKey, what: &str, mut body: J) -> String {
    let sig = keys::ed::sign_b64(k, format!("{what}:{NONCE}").as_bytes());
    body["nonce"] = json!(NONCE);
    body["signature"] = json!(sig);
    body.to_string()
}

fn the_insert(sent: &[J], table: &str) -> Option<J> {
    let prefix = format!("insert into {table}");
    sent.iter()
        .find(|s| s["sql"].as_str().unwrap_or("").starts_with(&prefix))
        .cloned()
}

#[test]
fn a_drive_takes_a_second_recovery_key_with_its_own_id_and_label() {
    let (kit, passkey) = (key(1), key(2));
    let (svc, _, sent) = scripted_sent(answers("owner", false, Some(&kit), vec![]));
    let what = format!("recovery-add:d_x:{}", public(&passkey));
    let fields = json!({"recovery_pubkey": public(&passkey), "label": "passkey"});
    let body = signed(&kit, &what, fields);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/recovery_keys", &body), T));
    let answer = body_of(&r);
    assert_eq!(r.status, 201, "{answer}");
    let id = answer["key_id"].as_str().unwrap_or("").to_string();
    assert!(id.starts_with("rk_") && id != "rk_legacy", "{answer}");
    assert_eq!(answer["label"], "passkey", "{answer}");
    assert_eq!(answer["recovery_pubkey"], public(&passkey), "{answer}");
    // stored with a token master's MAC over the id, the drive, the key and the label
    let sent = sent.lock().unwrap().clone();
    let insert = the_insert(&sent, "recovery_keys").expect("the key is stored");
    let arg = |i: usize| {
        insert["args"][i]["value"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    let stored = (arg(0), arg(1), arg(2), arg(3));
    let want = (
        id.clone(),
        "d_x".to_string(),
        public(&passkey),
        "passkey".to_string(),
    );
    assert_eq!(stored, want, "{insert}");
    let msg = rowsig::recovery_key_msg(&id, "d_x", &public(&passkey), "passkey");
    assert!(
        rowsig::mac_ok(&[master()], &msg, Some(arg(5).as_str())),
        "{insert}"
    );
}

#[test]
fn a_key_the_drive_has_already_is_not_added_twice() {
    let kit = key(1);
    let (svc, seen) = scripted(answers("owner", false, Some(&kit), vec![]));
    let what = format!("recovery-add:d_x:{}", public(&kit));
    let body = signed(
        &kit,
        &what,
        json!({"recovery_pubkey": public(&kit), "label": "again"}),
    );
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/recovery_keys", &body), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_exists");
    assert!(writes(&seen).is_empty(), "no nonce spent on it either");
}

#[test]
fn adding_a_recovery_key_takes_a_current_key_s_signature_once_the_drive_has_one() {
    let (kit, passkey, stranger) = (key(1), key(2), key(3));
    let what = format!("recovery-add:d_x:{}", public(&passkey));
    let fields = || json!({"recovery_pubkey": public(&passkey), "label": "passkey"});
    let path = "/v1/drives/d_x/recovery_keys";
    // the device's token alone: a stolen device adds no key of its own (F12, C)
    let (svc, seen) = scripted(answers("owner", false, Some(&kit), vec![]));
    let r = ready(svc.handle(call("POST", path, &fields().to_string()), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_required");
    assert!(writes(&seen).is_empty());
    // signed by a key the drive does not have, or over the replacement's words
    let replace = format!("recovery:d_x:{}", public(&passkey));
    for (k, w) in [(&stranger, what.as_str()), (&kit, replace.as_str())] {
        let (svc, seen) = scripted(answers("owner", false, Some(&kit), vec![]));
        let r = ready(svc.handle(call("POST", path, &signed(k, w, fields())), T));
        assert_eq!(r.status, 401, "{w}: {}", body_of(&r));
        assert!(writes(&seen).is_empty(), "{w}");
    }
    // a drive without any key takes its first one on the token alone
    let (svc, _) = scripted(answers("owner", false, None, vec![]));
    let r = ready(svc.handle(call("POST", path, &fields().to_string()), T));
    assert_eq!(r.status, 201, "{}", body_of(&r));
}

/// Two adds at once must not make eleven keys or the same key twice: the limit and the
/// "already there" check are inside the insert, and the table holds a drive's key once.
#[test]
fn the_ten_key_limit_and_the_duplicate_check_are_part_of_the_insert() {
    let (kit, passkey) = (key(1), key(2));
    let what = format!("recovery-add:d_x:{}", public(&passkey));
    let fields = json!({"recovery_pubkey": public(&passkey), "label": "passkey"});
    let body = signed(&kit, &what, fields);
    let (svc, _, sent) = scripted_sent(answers("owner", false, Some(&kit), vec![]));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/recovery_keys", &body), T));
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let insert = the_insert(&sent, "recovery_keys").expect("the key is stored");
    let sql = insert["sql"].as_str().unwrap_or("");
    assert!(sql.contains("count(*)") && sql.contains("< 10"), "{sql}");
    assert!(sql.contains("not exists"), "{sql}");
    // the database refused it (another add won the race): no 201
    let mut a = answers("owner", false, Some(&kit), vec![]);
    a.insert(0, ("insert into recovery_keys", vec![]));
    let (svc, _) = scripted(a);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/recovery_keys", &body), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let schema = include_str!("../../../../schema/control.sql");
    assert!(
        schema.contains("create unique index if not exists recovery_keys_drive_pubkey on recovery_keys(drive, pubkey)"),
        "a drive holds each key once"
    );
}

/// A recovery-key lockdown already pending is not restarted by another signed request: the
/// owner's 48 hours to cancel cannot be pushed back again and again.
#[test]
fn a_second_recovery_lockdown_while_one_is_pending_is_refused_and_keeps_the_clock() {
    let (kit, passkey) = (key(1), key(2));
    let table = vec![key_row("rk_passkey", &passkey, "passkey")];
    let (svc, seen) = scripted(answers("owner", true, Some(&kit), table));
    let body = lockdown_body(&passkey, None);
    let r = ready(svc.handle(post("/v1/drives/d_x/lockdown", &body), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lockdown_pending");
    assert!(body_of(&r)["pending_until"].is_string());
    assert!(writes(&seen).is_empty(), "{:#?}", writes(&seen));
}

/// The very request that started a pending lockdown, sent again (captured and replayed), is
/// told its nonce was used, as at any other time: the replay learns nothing about the drive.
#[test]
fn the_same_lockdown_request_again_while_it_is_pending_is_nonce_used() {
    let (kit, passkey) = (key(1), key(2));
    let table = vec![key_row("rk_passkey", &passkey, "passkey")];
    let mut a = answers("owner", true, Some(&kit), table);
    a.push(("from recovery_nonces", vec![vec![("used", json!(1))]]));
    let (svc, seen) = scripted(a);
    let body = lockdown_body(&passkey, None);
    let r = ready(svc.handle(post("/v1/drives/d_x/lockdown", &body), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "nonce_used");
    assert!(writes(&seen).is_empty(), "{:#?}", writes(&seen));
}

#[test]
fn a_lockdown_signed_by_any_of_the_drive_s_recovery_keys_is_pending() {
    let (kit, passkey, stranger) = (key(1), key(2), key(3));
    let cases: [(&SigningKey, Option<&str>, u16); 6] = [
        (&passkey, None, 202),
        (&kit, None, 202),
        (&passkey, Some("rk_passkey"), 202),
        (&kit, Some("rk_legacy"), 202),
        // it names the kit's key but the passkey's signed it
        (&passkey, Some("rk_legacy"), 401),
        (&stranger, None, 401),
    ];
    for (signer, key_id, status) in cases {
        let table = vec![key_row("rk_passkey", &passkey, "passkey")];
        let (svc, seen) = scripted(answers("owner", false, Some(&kit), table));
        let body = lockdown_body(signer, key_id);
        let r = ready(svc.handle(post("/v1/drives/d_x/lockdown", &body), T));
        assert_eq!(r.status, status, "{key_id:?}: {}", body_of(&r));
        let pending = writes(&seen)
            .iter()
            .any(|s| s.contains("insert into drive_tokens"));
        assert_eq!(pending, status == 202, "a pending family only when signed");
    }
}

#[test]
fn a_recovery_key_a_database_writer_planted_locks_nothing_down() {
    let planted = key(6);
    let mut row = key_row("rk_planted", &planted, "x");
    row.retain(|(c, _)| *c != "mac");
    let mut unverified = row.clone();
    row.push(("mac", json!(format!("g0:{}", "00".repeat(32)))));
    unverified.push(("mac", json!(null)));
    for (row, status) in [(row, 401), (unverified, 503)] {
        let (svc, seen) = scripted(answers("owner", false, None, vec![row]));
        let body = lockdown_body(&planted, None);
        let r = ready(svc.handle(post("/v1/drives/d_x/lockdown", &body), T));
        assert_eq!(r.status, status, "{}", body_of(&r));
        assert!(writes(&seen).is_empty(), "{:#?}", writes(&seen));
    }
}

#[test]
fn the_drive_s_recovery_keys_are_listed_with_their_ids_and_labels() {
    let (kit, passkey) = (key(1), key(2));
    let table = vec![key_row("rk_passkey", &passkey, "passkey")];
    let (svc, _) = scripted(answers("owner", false, Some(&kit), table));
    let r = ready(svc.handle(call("GET", "/v1/drives/d_x/recovery_keys", ""), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let listed = body["keys"].as_array().cloned().unwrap_or_default();
    let ids: Vec<&str> = listed.iter().filter_map(|k| k["key_id"].as_str()).collect();
    assert_eq!(ids, ["rk_legacy", "rk_passkey"], "{body}");
    assert_eq!(listed[0]["recovery_pubkey"], public(&kit), "{body}");
    assert_eq!(listed[1]["label"], "passkey", "{body}");
    assert_eq!(listed[1]["recovery_pubkey"], public(&passkey), "{body}");
    assert_eq!(listed[1]["verified"], true, "{body}");
    assert!(listed.iter().all(|k| k.get("mac").is_none()), "{body}");
}

#[test]
fn removing_a_recovery_key_takes_the_drive_token_and_a_current_key_and_never_the_last() {
    let (kit, passkey, stranger) = (key(1), key(2), key(3));
    let two = || {
        let table = vec![key_row("rk_passkey", &passkey, "passkey")];
        answers("owner", false, Some(&kit), table)
    };
    let path = "/v1/drives/d_x/recovery_keys/rk_passkey";
    let remove = |k: &SigningKey, key_id: &str| {
        signed(k, &format!("recovery-remove:d_x:{key_id}"), json!({}))
    };
    // without the drive token: nothing, signed or not
    let (svc, seen) = scripted(two());
    let req = Request {
        method: "DELETE".into(),
        ..post(path, &remove(&kit, "rk_passkey"))
    };
    let r = ready(svc.handle(req, T));
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert!(writes(&seen).is_empty());
    // the token alone, or a key the drive does not have: nothing (F12, C)
    let (svc, seen) = scripted(two());
    let r = ready(svc.handle(call("DELETE", path, "{}"), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_required");
    assert!(writes(&seen).is_empty());
    let (svc, seen) = scripted(two());
    let r = ready(svc.handle(call("DELETE", path, &remove(&stranger, "rk_passkey")), T));
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert!(writes(&seen).is_empty());
    // both: gone, while another is left (a key may sign its own removal)
    let (svc, seen) = scripted(two());
    let r = ready(svc.handle(call("DELETE", path, &remove(&passkey, "rk_passkey")), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["removed"], "rk_passkey");
    let gone = writes(&seen)
        .iter()
        .any(|s| s.starts_with("delete from recovery_keys"));
    assert!(gone, "{:#?}", writes(&seen));
    // the key from before goes the same way
    let (svc, seen) = scripted(two());
    let legacy = "/v1/drives/d_x/recovery_keys/rk_legacy";
    let r = ready(svc.handle(call("DELETE", legacy, &remove(&passkey, "rk_legacy")), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let gone = writes(&seen)
        .iter()
        .any(|s| s.contains("recovery_pubkey = null"));
    assert!(gone, "{:#?}", writes(&seen));
    // the last one stays, whichever it is, and spends no nonce
    let only_legacy = answers("owner", false, Some(&kit), vec![]);
    let only_table = answers(
        "owner",
        false,
        None,
        vec![key_row("rk_passkey", &passkey, "passkey")],
    );
    let cases = [
        (only_legacy, legacy, remove(&kit, "rk_legacy")),
        (only_table, path, remove(&passkey, "rk_passkey")),
    ];
    for (a, p, body) in cases {
        let (svc, seen) = scripted(a);
        let r = ready(svc.handle(call("DELETE", p, &body), T));
        assert_eq!(r.status, 409, "{p}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "last_recovery_key");
        assert!(writes(&seen).is_empty(), "{p}: {:#?}", writes(&seen));
    }
    // and one it never had
    let (svc, _) = scripted(two());
    let nope = "/v1/drives/d_x/recovery_keys/rk_nope";
    let r = ready(svc.handle(call("DELETE", nope, &remove(&kit, "rk_nope")), T));
    assert_eq!(r.status, 404, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "no_such_key");
}

#[test]
fn the_recovery_route_replaces_every_key_of_the_drive_with_the_one_given() {
    let (kit, passkey, new_kit) = (key(1), key(2), key(4));
    let table = vec![key_row("rk_passkey", &passkey, "passkey")];
    let (svc, seen) = scripted(answers("owner", false, Some(&kit), table));
    let what = format!("recovery:d_x:{}", public(&new_kit));
    let body = signed(&kit, &what, json!({"recovery_pubkey": public(&new_kit)}));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/recovery", &body), T));
    let answer = body_of(&r);
    assert_eq!(r.status, 200, "{answer}");
    assert_eq!(answer["ok"], true, "{answer}");
    let id = answer["key_id"].as_str().unwrap_or("");
    assert!(id.starts_with("rk_") && id != "rk_legacy", "{answer}");
    let written = writes(&seen);
    let has = |needle: &str| written.iter().any(|s| s.contains(needle));
    assert!(has("delete from recovery_keys where drive"), "{written:#?}");
    assert!(has("insert into recovery_keys"), "{written:#?}");
    assert!(
        has("recovery_pubkey = null"),
        "the key from before goes too"
    );
}

#[test]
fn replacing_the_recovery_key_takes_the_current_key_s_signature() {
    let (kit, stranger, new_kit) = (key(1), key(3), key(4));
    let path = "/v1/drives/d_x/recovery";
    let what = format!("recovery:d_x:{}", public(&new_kit));
    let fields = || json!({"recovery_pubkey": public(&new_kit)});
    // a stolen device's token alone replaces nothing (F12, C)
    let (svc, seen) = scripted(answers("owner", false, Some(&kit), vec![]));
    let r = ready(svc.handle(call("POST", path, &fields().to_string()), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_required");
    assert!(writes(&seen).is_empty());
    // nor a signature of another key, or one over another new key
    let other = format!("recovery:d_x:{}", public(&stranger));
    for (k, w) in [(&stranger, what.as_str()), (&kit, other.as_str())] {
        let (svc, seen) = scripted(answers("owner", false, Some(&kit), vec![]));
        let r = ready(svc.handle(call("POST", path, &signed(k, w, fields())), T));
        assert_eq!(r.status, 401, "{w}: {}", body_of(&r));
        assert!(writes(&seen).is_empty(), "{w}");
    }
    // the same request twice: its nonce counted once
    let used: Row = vec![("used", json!(1))];
    let mut a = answers("owner", false, Some(&kit), vec![]);
    a.push(("from recovery_nonces", vec![used]));
    let (svc, _) = scripted(a);
    let r = ready(svc.handle(call("POST", path, &signed(&kit, &what, fields())), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "nonce_used");
    // a drive without one takes its first on the token alone
    let (svc, _) = scripted(answers("owner", false, None, vec![]));
    let r = ready(svc.handle(call("POST", path, &fields().to_string()), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
}

/// ARCH27 K2-24: a recovery key that consented to its replacement, removed between the
/// request's check and its write, consents to nothing: the replacement holds only while the
/// consenting key is still the drive's, and nothing is deleted. Before, the replacement was
/// written unguarded, and every current key was replaced on a removed key's word.
#[test]
fn k2_24_a_replacement_consented_by_a_key_removed_meanwhile_changes_nothing() {
    use crate::tests::{service_on, Scripted};
    let (passkey, new_kit) = (key(2), key(4));
    let what = format!("recovery:d_x:{}", public(&new_kit));
    let table = vec![key_row("rk_passkey", &passkey, "passkey")];
    let mut a = answers("owner", false, None, table);
    // the consenting key is gone by the time the replacement commits
    a.insert(0, ("from recovery_keys where id = ? and drive = ?", vec![]));
    let db = Scripted::new(a);
    let probe = db.probe();
    let svc = service_on(db);
    let body = signed(
        &passkey,
        &what,
        json!({"recovery_pubkey": public(&new_kit), "key_id": "rk_passkey"}),
    );
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/recovery", &body), T));
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let checked = probe
        .seen()
        .iter()
        .any(|s| s.contains("from recovery_keys where id = ? and drive = ?"));
    assert!(
        checked,
        "the consenting key is checked as the replacement commits"
    );
    let applied = probe.applied();
    assert!(
        !applied
            .iter()
            .any(|s| s.contains("delete from recovery_keys")),
        "nothing replaced: {applied:#?}"
    );
}

#[test]
fn cancelling_a_recovery_lockdown_takes_the_recovery_key_s_signature_not_a_device() {
    // F12 (option 1): the recovery key wins; a stolen device cannot call the owner's recovery off
    let (kit, passkey, stranger) = (key(1), key(2), key(3));
    let pending = || {
        let table = vec![key_row("rk_passkey", &passkey, "passkey")];
        answers("owner", true, Some(&kit), table)
    };
    let path = "/v1/drives/d_x/lockdown/cancel";
    let cancel = |k: &SigningKey, what: &str| signed(k, what, json!({}));
    // a device's token, without the key
    let (svc, seen) = scripted(pending());
    let r = ready(svc.handle(call("POST", path, "{}"), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "recovery_key_required");
    assert!(writes(&seen).is_empty());
    // a key the drive does not have, or the lockdown's own words
    for (k, w) in [(&stranger, "lockdown-cancel:d_x"), (&kit, "lockdown:d_x")] {
        let (svc, seen) = scripted(pending());
        let r = ready(svc.handle(post(path, &cancel(k, w)), T));
        assert_eq!(r.status, 401, "{w}: {}", body_of(&r));
        assert!(writes(&seen).is_empty(), "{w}");
    }
    // any of the drive's keys, without a token: called off
    let (svc, seen) = scripted(pending());
    let r = ready(svc.handle(post(path, &cancel(&passkey, "lockdown-cancel:d_x")), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["cancelled"], true);
    let written = writes(&seen);
    let has = |needle: &str| written.iter().any(|s| s.contains(needle));
    assert!(has("lockdown_pending_until = null"), "{written:#?}");
    assert!(has("member = 'recovery-pending'"), "{written:#?}");
    // nothing pending: nothing to call off
    let (svc, _) = scripted(answers("owner", false, Some(&kit), vec![]));
    let r = ready(svc.handle(post(path, &cancel(&kit, "lockdown-cancel:d_x")), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "no_pending_lockdown");
    // the same request again
    let used: Row = vec![("used", json!(1))];
    let mut a = pending();
    a.push(("from recovery_nonces", vec![used]));
    let (svc, _) = scripted(a);
    let r = ready(svc.handle(post(path, &cancel(&kit, "lockdown-cancel:d_x")), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "nonce_used");
}

#[test]
fn a_cancelled_recovery_lockdown_leaves_an_unpaid_drive_read_only() {
    let kit = key(1);
    let path = "/v1/drives/d_x/lockdown/cancel";
    for (status, read_only) in [("read_only", true), ("active", false)] {
        let mut a = rows_of("owner", true, status);
        a.insert(
            0,
            ("from drives d", vec![drive_of(Some(&kit), true, status)]),
        );
        let (svc, _, sent) = scripted_sent(a);
        let body = signed(&kit, "lockdown-cancel:d_x", json!({}));
        let r = ready(svc.handle(post(path, &body), T));
        assert_eq!(r.status, 200, "{status}: {}", body_of(&r));
        assert_eq!(bucket_read_only(&sent), Some(read_only), "{status}");
    }
}

#[test]
fn a_family_whose_recovery_lockdown_is_pending_neither_sees_nor_changes_the_recovery_keys() {
    let other = public(&key(5));
    let routes: [(&str, &str, J); 3] = [
        ("GET", "/v1/drives/d_x/recovery_keys", json!({})),
        (
            "POST",
            "/v1/drives/d_x/recovery_keys",
            json!({"recovery_pubkey": other}),
        ),
        (
            "DELETE",
            "/v1/drives/d_x/recovery_keys/rk_passkey",
            json!({}),
        ),
    ];
    for (method, path, body) in routes {
        let table = vec![key_row("rk_passkey", &key(2), "passkey")];
        let (svc, seen) = scripted(answers(PENDING, true, Some(&key(1)), table));
        let r = ready(svc.handle(call(method, path, &body.to_string()), T));
        let answer = body_of(&r);
        assert_eq!(r.status, 403, "{method} {path}: {answer}");
        assert_eq!(answer["error"], "lockdown_pending", "{method} {path}");
        assert!(writes(&seen).is_empty(), "{method} {path}");
    }
}

#[test]
fn a_rotation_macs_the_drives_further_recovery_keys_again() {
    let next = MasterKey::new(1, [8; 32]);
    let held = [next.clone(), master()];
    let mut planted = key_row("rk_planted", &key(6), "x");
    planted.retain(|(c, _)| *c != "mac");
    planted.push(("mac", json!(format!("g0:{}", "00".repeat(32)))));
    let table = vec![key_row("rk_passkey", &key(2), "passkey"), planted];
    let (svc, _, sent) = scripted_sent(vec![("from recovery_keys", table)]);
    let done = ready(rowsig::remac_token_rows(&svc.db, &held, &next, false));
    let done = done.expect("MAC'd again");
    assert_eq!(done.recovery_keys, 1, "{done:?}");
    assert_eq!(done.left, 1, "the planted one stays as it was: {done:?}");
    let sent = sent.lock().unwrap().clone();
    let update = sent
        .iter()
        .find(|s| {
            let sql = s["sql"].as_str().unwrap_or("");
            sql.starts_with("update recovery_keys set mac")
        })
        .cloned()
        .expect("the key is MAC'd by the new generation");
    let mac = update["args"][0]["value"].as_str().unwrap_or("");
    let msg = rowsig::recovery_key_msg("rk_passkey", "d_x", &public(&key(2)), "passkey");
    assert!(mac.starts_with("g1:"), "{update}");
    assert!(rowsig::mac_ok(&[next], &msg, Some(mac)), "{update}");
}

// ---- the lookup by recovery key: a computer that never had the drive, with the emergency kit ----

/// A fresh challenge from the server at `now`.
fn challenge(svc: &crate::Service<crate::tests::Scripted>, now: i64) -> String {
    let r = ready(svc.handle(post("/v1/recovery/challenge", ""), now));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(body["expires_at"].is_string(), "{body}");
    body["challenge"].as_str().unwrap_or("").to_string()
}

/// A lookup request for `public`'s drives, signed by `signer` over `recovery-lookup:<challenge>`.
fn lookup_body(public_of: &SigningKey, signer: &SigningKey, challenge: &str) -> String {
    let msg = format!("recovery-lookup:{challenge}");
    let sig = keys::ed::sign_b64(signer, msg.as_bytes());
    json!({"recovery_pubkey": public(public_of), "challenge": challenge, "signature": sig})
        .to_string()
}

/// The answers for a lookup: `key` in the table for `d_x` and from before on `d_y`.
fn lookup_answers(k: &SigningKey) -> Vec<(&'static str, Vec<Row>)> {
    let pk = public(k);
    let mac = rowsig::row_mac(&master(), &rowsig::recovery_msg("d_y", Some(pk.as_str())));
    let legacy: Row = vec![
        ("id", json!("d_y")),
        ("recovery_pubkey", json!(pk)),
        ("recovery_mac", json!(mac)),
    ];
    vec![
        (
            "from recovery_keys k join drives",
            vec![key_row("rk_passkey", k, "passkey")],
        ),
        ("from drives where recovery_pubkey", vec![legacy]),
    ]
}

#[test]
fn the_lookup_names_the_drives_of_a_recovery_key_whose_holder_signed_the_challenge() {
    let passkey = key(2);
    let (svc, _) = scripted(lookup_answers(&passkey));
    let c = challenge(&svc, T);
    let body = lookup_body(&passkey, &passkey, &c);
    let r = ready(svc.handle(post("/v1/recovery/lookup", &body), T + 10));
    let answer = body_of(&r);
    assert_eq!(r.status, 200, "{answer}");
    let found = json!([
        {"drive_id": "d_x", "key_id": "rk_passkey"},
        {"drive_id": "d_y", "key_id": "rk_legacy"},
    ]);
    assert_eq!(answer["drives"], found, "{answer}");
    // a key nobody registered: the same answer's shape, empty
    let (svc, _) = scripted(vec![]);
    let c = challenge(&svc, T);
    let stranger = key(3);
    let body = lookup_body(&stranger, &stranger, &c);
    let r = ready(svc.handle(post("/v1/recovery/lookup", &body), T + 10));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["drives"], json!([]));
}

#[test]
fn a_lookup_without_the_key_s_signature_asks_the_database_nothing_and_answers_alike() {
    let (passkey, stranger) = (key(2), key(3));
    let mut answers = Vec::new();
    for registered in [true, false] {
        let rows = if registered {
            lookup_answers(&passkey)
        } else {
            vec![]
        };
        let (svc, seen) = scripted(rows);
        let c = challenge(&svc, T);
        // the registered key's public half, signed by someone else's
        let body = lookup_body(&passkey, &stranger, &c);
        let r = ready(svc.handle(post("/v1/recovery/lookup", &body), T + 10));
        assert_eq!(r.status, 401, "{}", body_of(&r));
        assert!(
            seen.lock().unwrap().is_empty(),
            "{:#?}",
            seen.lock().unwrap()
        );
        answers.push(r.body.clone());
    }
    assert_eq!(
        answers[0], answers[1],
        "a registered key looks like any other"
    );
}

#[test]
fn a_lookup_takes_only_a_fresh_challenge_of_this_server() {
    let passkey = key(2);
    let (svc, seen) = scripted(lookup_answers(&passkey));
    let c = challenge(&svc, T);
    // the same challenge with a later expiry: its MAC no longer fits
    let expires = (T + 3600).to_string();
    let mut parts: Vec<&str> = c.split('.').collect();
    parts[1] = &expires;
    let forged = parts.join(".");
    for (c, at) in [(c.as_str(), T + 301), (forged.as_str(), T + 10), ("", T)] {
        let body = lookup_body(&passkey, &passkey, c);
        let r = ready(svc.handle(post("/v1/recovery/lookup", &body), at));
        assert_eq!(r.status, 401, "{c}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "bad_challenge", "{c}");
    }
    assert!(
        seen.lock().unwrap().is_empty(),
        "{:#?}",
        seen.lock().unwrap()
    );
}

#[test]
fn a_recovery_key_a_database_writer_planted_is_not_found() {
    let planted = key(6);
    let mut row = key_row("rk_planted", &planted, "x");
    row.retain(|(c, _)| *c != "mac");
    row.push(("mac", json!(format!("g0:{}", "00".repeat(32)))));
    let (svc, _) = scripted(vec![("from recovery_keys k join drives", vec![row])]);
    let c = challenge(&svc, T);
    let body = lookup_body(&planted, &planted, &c);
    let r = ready(svc.handle(post("/v1/recovery/lookup", &body), T + 10));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["drives"], json!([]));
}

#[test]
fn the_recovery_routes_are_rate_limited_per_address() {
    let (svc, _) = scripted(vec![]);
    let from = |ip: &str, path: &str| Request {
        client_ip: Some(ip.to_string()),
        ..post(path, "{}")
    };
    for _ in 0..20 {
        let r = ready(svc.handle(from("203.0.113.9", "/v1/recovery/challenge"), T));
        assert_eq!(r.status, 200, "{}", body_of(&r));
    }
    for path in ["/v1/recovery/challenge", "/v1/recovery/lookup"] {
        let r = ready(svc.handle(from("203.0.113.9", path), T));
        assert_eq!(r.status, 429, "{path}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "rate_limited");
    }
    let r = ready(svc.handle(from("198.51.100.4", "/v1/recovery/challenge"), T));
    assert_eq!(r.status, 200, "another address: {}", body_of(&r));
    // the signups keep their own window
    let r = ready(svc.handle(from("203.0.113.9", "/v1/drives"), T));
    assert_ne!(r.status, 429, "{}", body_of(&r));
}

// ---- a recovery call whose answer was lost ----

#[test]
fn a_recovery_key_whose_answer_was_lost_is_added_once() {
    let (kit, passkey) = (key(1), key(2));
    let what = format!("recovery-add:d_x:{}", public(&passkey));
    let fields = json!({"recovery_pubkey": public(&passkey), "label": "passkey"});
    let add = || {
        let body = signed(&kit, &what, fields.clone());
        keyed(call("POST", "/v1/drives/d_x/recovery_keys", &body), KEY)
    };
    let fault = Some(("insert into recovery_keys", Fail::LostAnswer));
    let (r, first) = run(answers("owner", false, Some(&kit), vec![]), fault, add(), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let stored = statement(&first, "insert into recovery_keys").expect("the key was stored");
    let id = plain(&stored["args"][0]);
    // the drive has the key now; the same request again is answered as the first was
    let table = vec![key_row(
        id.as_str().unwrap_or_default(),
        &passkey,
        "passkey",
    )];
    let mut a = answers("owner", false, Some(&kit), table);
    a.insert(0, ("from idempotent_answers where", vec![kept_row(&first)]));
    let (r, again) = run(a, None, add(), T + 5);
    let answer = body_of(&r);
    assert_eq!(r.status, 201, "{answer}");
    assert_eq!(answer["key_id"], id, "{answer}");
    assert!(!sent_any(&again, "insert into recovery_keys"), "added once");
}

#[test]
fn a_recovery_lockdown_whose_answer_was_lost_hands_the_same_family_to_a_new_signature() {
    let kit = key(1);
    let (r, first) = run(
        answers("owner", false, Some(&kit), vec![]),
        Some(("insert into drive_tokens", Fail::LostAnswer)),
        keyed(
            post("/v1/drives/d_x/lockdown", &lockdown_body(&kit, None)),
            KEY,
        ),
        T,
    );
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let granted = family_of_insert(&first);
    assert_eq!(granted.member, PENDING);
    // a fresh nonce signed again (the first request replayed gets nothing, F14), the same key
    let nonce = "nonce-another-0123456789";
    let sig = keys::ed::sign_b64(&kit, format!("lockdown:d_x:{nonce}").as_bytes());
    let body = json!({"nonce": nonce, "signature": sig}).to_string();
    let a = after_first(
        answers("owner", true, Some(&kit), vec![]),
        kept_row(&first),
        &granted,
    );
    let (r, again) = run(
        a,
        None,
        keyed(post("/v1/drives/d_x/lockdown", &body), KEY),
        T + 60,
    );
    let answer = body_of(&r);
    assert_eq!(r.status, 202, "{answer}");
    let token = answer["drive_token"].as_str().unwrap_or_default();
    assert_eq!(family_in(token), granted.family, "{answer}");
    assert_eq!(generation_in(token), 1, "{answer}");
    assert!(answer["pending_until"].is_string(), "{answer}");
    assert!(
        !sent_any(&again, "insert into drive_tokens"),
        "no second pending family"
    );
    assert!(
        sent_any(&again, "insert into recovery_nonces"),
        "the new nonce counts once"
    );
}

/// The bucket row says why the drive is read-only, so a node answers the owner's devices with
/// the recovery warning, not "your payment": the cancel of a pending lockdown leaves an unpaid
/// drive read-only as `unpaid`, and an active one writable.
#[test]
fn a_cancelled_recovery_lockdown_writes_why_the_bucket_is_still_read_only() {
    let kit = key(1);
    let path = "/v1/drives/d_x/lockdown/cancel";
    for (status, why) in [("read_only", Some("unpaid")), ("active", None)] {
        // rows_of's pending bucket names the lockdown as why it is read-only
        let mut a = rows_of("owner", true, status);
        a.insert(
            0,
            ("from drives d", vec![drive_of(Some(&kit), true, status)]),
        );
        let (svc, _, sent) = scripted_sent(a);
        let body = signed(&kit, "lockdown-cancel:d_x", json!({}));
        let r = ready(svc.handle(post(path, &body), T));
        assert_eq!(r.status, 200, "{status}: {}", body_of(&r));
        let sent = sent.lock().unwrap();
        let update = sent
            .iter()
            .rev()
            .find(|s| {
                s["sql"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("update buckets set")
            })
            .expect("the bucket row is written");
        assert!(
            update["sql"]
                .as_str()
                .unwrap()
                .contains("read_only_reason = ?"),
            "{update}"
        );
        let args = update["args"].to_string();
        assert!(
            !args.contains("lockdown_pending"),
            "{status}: the freeze is over: {args}"
        );
        if let Some(why) = why {
            assert!(args.contains(why), "{status}: {args}");
        }
    }
}

/// ARCH27 K1-1, TESTREVIEW27 (unpaid_tests.rs:142): a cancelled recovery-key lockdown ends the
/// lockdown's freeze and only it. A bucket the operator froze while the lockdown was pending
/// stays read-only under the operator's reason, its holds without the lockdown's. Before, the
/// cancel wrote the row writable whatever else held it.
#[test]
fn k1_1_a_cancelled_lockdown_leaves_an_operators_freeze() {
    let kit = key(1);
    let path = "/v1/drives/d_x/lockdown/cancel";
    let mut a = rows_of("owner", true, "active");
    for (needle, found) in a.iter_mut() {
        if *needle == "from buckets where name" {
            for (col, v) in found[0].iter_mut() {
                if *col == "read_only_reason" {
                    *v = json!("lockdown_pending");
                }
            }
            found[0].push(("read_only_holds", json!("lockdown_pending,operator")));
        }
    }
    a.insert(
        0,
        ("from drives d", vec![drive_of(Some(&kit), true, "active")]),
    );
    let (svc, _, sent) = scripted_sent(a);
    let body = signed(&kit, "lockdown-cancel:d_x", json!({}));
    let r = ready(svc.handle(post(path, &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        bucket_read_only(&sent),
        Some(true),
        "the operator's freeze stays"
    );
    let sent = sent.lock().unwrap().clone();
    let update = sent
        .iter()
        .rev()
        .find(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("update buckets set"))
        })
        .cloned()
        .expect("the bucket's row");
    let args: Vec<String> = update["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v["value"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    assert!(
        args.iter().any(|v| v == "operator"),
        "the operator's reason: {args:?}"
    );
    assert!(
        !args.iter().any(|v| v.contains("lockdown_pending")),
        "the lockdown's hold is gone: {args:?}"
    );
}
