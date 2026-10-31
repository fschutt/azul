//! A drive banned with a grace period (CONTRACT ban v1): reads with read-only credentials until
//! the grace ends, nothing after; the status names it; no new member, key or restore; a ban a
//! database writer planted is no ban.

use super::*;
use azlin_proto::creds::{self, Perms, Principal};
use azlin_proto::rowsig;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, logged_actions, rows, writes, T};
use crate::tests::{post, ready, scripted, scripted_failing, scripted_sent, Row};

const REASON: &str = "repeated uploads of films reported as infringing";
const GRACE: i64 = 48 * 3600;

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// Drive `d_x` (as `rows` has it) banned until `until`, its ban MAC'd (`true`) or planted.
fn banned_drive(until: i64, mac_ok: bool) -> Row {
    let mac = if mac_ok {
        rowsig::row_mac(&master(), &rowsig::ban_msg("d_x", REASON, until))
    } else {
        format!("g0:{}", "00".repeat(32))
    };
    vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("block_id", json!(1)),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(1)),
        ("status", json!("active")),
        ("period_until", json!(T + 30 * 86_400)),
        ("lockdown_pending_until", json!(null)),
        ("ban_reason", json!(REASON)),
        ("ban_until", json!(until)),
        ("ban_mac", json!(mac)),
    ]
}

fn answers(member: &str, until: i64, mac_ok: bool) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows(member, false);
    a.insert(0, ("from drives d", vec![banned_drive(until, mac_ok)]));
    a
}

/// What a refresh's credentials allow, read the way a node reads them.
fn principal_of(credentials: &J, now: i64) -> Principal {
    let akid = credentials["access_key_id"].as_str().unwrap_or("");
    let token = credentials["session_token"].as_str().unwrap_or("");
    let (block, word, _) = creds::parse_access_key_id(akid).expect("an access key id");
    let secret = creds::derive_block_secret(master().key.expose(), block, word);
    creds::verify(&secret, akid, token, now).expect("credentials a node takes")
}

#[test]
fn a_banned_drive_reads_until_its_grace_ends_with_read_only_credentials_that_end_with_it() {
    let until = T + GRACE;
    let (svc, _) = scripted(answers("owner", until, true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["status"], "banned", "{body}");
    assert_eq!(body["ban_reason"], REASON, "{body}");
    let want = azlin_proto::time::rfc3339(until);
    assert_eq!(body["ban_until"], want.as_str(), "{body}");
    assert_eq!(body["read_only"], true, "{body}");
    let p = principal_of(&body["credentials"], T);
    assert_eq!(p.perms, Perms::Ro, "no writes");
    assert!(
        p.expires_at <= T + CRED_SECS,
        "an hour at most: {}",
        p.expires_at
    );
    // near the end of the grace: they end with it
    let late = until - 600;
    let (svc, _) = scripted(answers("owner", until, true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), late));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let p = principal_of(&body["credentials"], late);
    assert!(p.expires_at <= until, "{} past {until}", p.expires_at);
}

#[test]
fn once_the_grace_is_over_a_banned_drive_gets_no_credentials() {
    let until = T - 60;
    let (svc, seen) = scripted(answers("owner", until, true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 403, "{body}");
    assert_eq!(body["error"], "drive_banned", "{body}");
    assert_eq!(body["status"], "banned", "{body}");
    assert_eq!(body["ban_reason"], REASON, "{body}");
    assert!(body["ban_until"].is_string(), "{body}");
    assert!(body.get("credentials").is_none(), "{body}");
    let written = writes(&seen);
    assert!(written.is_empty(), "the token is not rotated: {written:#?}");
}

#[test]
fn the_drive_s_status_names_the_ban() {
    let until = T + GRACE;
    let (svc, _) = scripted(answers("owner", until, true));
    let r = ready(svc.handle(call("GET", "/v1/drives/d_x", ""), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["status"], "banned", "{body}");
    assert_eq!(body["ban_reason"], REASON, "{body}");
    let want = azlin_proto::time::rfc3339(until);
    assert_eq!(body["ban_until"], want.as_str(), "{body}");
}

#[test]
fn a_banned_drive_takes_no_new_member_key_or_restore() {
    let until = T + GRACE;
    let routes: [(&str, &str, J); 3] = [
        ("POST", "/v1/drives/d_x/members", json!({"member": "m_new"})),
        ("POST", "/v1/drives/d_x/keys", json!({"perms": "rw"})),
        (
            "POST",
            "/v1/drives/d_x/restore",
            json!({"prefix": "", "as_of": T - 3600}),
        ),
    ];
    for (method, path, body) in routes {
        let (svc, seen) = scripted(answers("owner", until, true));
        let r = ready(svc.handle(call(method, path, &body.to_string()), T));
        let answer = body_of(&r);
        assert_eq!(r.status, 403, "{path}: {answer}");
        assert_eq!(answer["error"], "drive_banned", "{path}: {answer}");
        assert!(writes(&seen).is_empty(), "{path}");
    }
}

#[test]
fn a_ban_a_database_writer_planted_is_no_ban() {
    let (svc, _) = scripted(answers("owner", T + GRACE, false));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_ne!(body["status"], "banned", "{body}");
    assert_eq!(principal_of(&body["credentials"], T).perms, Perms::Rw);
}

/// A drive whose grace ended, as the tick's query answers it.
fn due(until: i64, mac_ok: bool) -> Row {
    let mut d = banned_drive(until, mac_ok);
    d.retain(|(c, _)| ["id", "bucket", "ban_reason", "ban_until", "ban_mac"].contains(c));
    d
}

#[test]
fn the_end_of_the_grace_marks_the_bucket_deleted_for_the_cancelled_drives_rule() {
    let until = T - 60;
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![due(until, true)]));
    let (svc, seen, sent) = scripted_sent(a);
    let done = ready(lock_bans(&svc, T));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    let actions = logged_actions(&sent);
    let sent = sent.lock().unwrap().clone();
    let update = sent
        .iter()
        .find(|s| {
            let sql = s["sql"].as_str().unwrap_or("");
            sql.starts_with("update buckets set")
        })
        .cloned()
        .expect("the bucket is marked deleted");
    // update_bucket's arguments: block, quota, read_only, canary, retention, lockdown, deleted_at
    assert_eq!(
        update["args"][6]["value"],
        until.to_string(),
        "deleted at the grace's end: {update}"
    );
    let seen = seen.lock().unwrap().clone();
    let cut = seen.iter().any(|s| s.contains("insert into revocations"));
    assert!(cut, "every credential cut: {seen:#?}");
    // TESTREVIEW27 (ban_tests.rs:179): the revocation is the banned drive's, of every member,
    // from now (past the grace's end), signed by the master
    let revocation = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("insert into revocations")
        })
        .cloned()
        .expect("the revocation's arguments");
    let arg = |i: usize| revocation["args"][i]["value"].clone();
    assert_eq!(arg(0), json!("d_x"), "{revocation}");
    assert_eq!(
        revocation["args"][1]["type"], "null",
        "every member: {revocation}"
    );
    let not_before: i64 = arg(2).as_str().and_then(|v| v.parse().ok()).unwrap_or(0);
    assert!(not_before >= until, "{revocation}");
    let r = azlin_proto::control::Revocation {
        drive: "d_x".into(),
        member: None,
        not_before,
        created_at: not_before,
    };
    let sig = arg(4);
    assert!(
        rowsig::signed_by_any(&[master()], &rowsig::revocation_msg(&r), sig.as_str()),
        "signed: {revocation}"
    );
    let logged = actions.iter().any(|a| a == "ban_locked");
    assert!(logged, "the drive's log says so: {actions:?}");
    // a ban a writer planted marks nothing
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![due(until, false)]));
    let (svc, seen) = scripted(a);
    let done = ready(lock_bans(&svc, T));
    assert!(done.is_ok());
    let seen = seen.lock().unwrap().clone();
    let marked = seen.iter().any(|s| s.starts_with("update buckets set"));
    assert!(!marked, "{seen:#?}");
}

#[test]
fn the_dev_ban_hook_exists_only_on_a_dev_server() {
    let body = json!({"reason": REASON, "grace_secs": 3600}).to_string();
    let (svc, seen) = scripted(rows("owner", false));
    let r = ready(svc.handle(post("/v1/drives/d_x/ban", &body), T));
    assert_eq!(r.status, 404, "{}", body_of(&r));
    assert!(writes(&seen).is_empty());
    let (svc, seen) = scripted(rows("owner", false));
    svc.cfg.lock().unwrap().dev = true;
    let r = ready(svc.handle(post("/v1/drives/d_x/ban", &body), T));
    let answer = body_of(&r);
    assert_eq!(r.status, 200, "{answer}");
    let want = azlin_proto::time::rfc3339(T + 3600);
    assert_eq!(answer["ban_until"], want.as_str(), "{answer}");
    let banned = writes(&seen).iter().any(|s| s.contains("ban_mac"));
    assert!(banned, "{:#?}", writes(&seen));
    let r = ready(svc.handle(post("/v1/drives/d_x/unban", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
}

#[test]
fn a_ban_reason_is_plain_one_line_and_short() {
    assert_eq!(reason_ok("  spam  ").as_deref(), Ok("spam"));
    assert!(reason_ok("").is_err());
    assert!(reason_ok(&"x".repeat(REASON_MAX_CHARS + 1)).is_err());
    assert!(reason_ok("a\nb").is_err());
}

#[test]
fn a_rotation_macs_the_drives_bans_again() {
    let next = MasterKey::new(1, [8; 32]);
    let held = [next.clone(), master()];
    let mut planted = due(T + GRACE, false);
    planted[0] = ("id", json!("d_y"));
    let found = vec![due(T + GRACE, true), planted];
    let (svc, _, sent) = scripted_sent(vec![("from drives where ban_until", found)]);
    let done = ready(rowsig::remac_token_rows(&svc.db, &held, &next, false));
    let done = done.expect("MAC'd again");
    assert_eq!(done.bans, 1, "{done:?}");
    assert_eq!(done.left, 1, "the planted one stays as it was: {done:?}");
    let sent = sent.lock().unwrap().clone();
    let update = sent
        .iter()
        .find(|s| {
            let sql = s["sql"].as_str().unwrap_or("");
            sql.starts_with("update drives set ban_mac")
        })
        .cloned()
        .expect("the ban is MAC'd by the new generation");
    let mac = update["args"][0]["value"].as_str().unwrap_or("");
    let msg = rowsig::ban_msg("d_x", REASON, T + GRACE);
    assert!(rowsig::mac_ok(&[next], &msg, Some(mac)), "{update}");
}

/// The `ban_until` of the last bucket update that wrote one (the row the nodes act on).
fn bucket_ban_until(sent: &std::sync::Mutex<Vec<J>>) -> Option<J> {
    let sent = sent.lock().unwrap();
    let update = sent.iter().rev().find(|s| {
        let sql = s["sql"].as_str().unwrap_or("");
        sql.starts_with("update buckets set") && sql.contains("ban_until = ?")
    })?;
    Some(update["args"][7].clone())
}

#[test]
fn a_ban_is_signed_into_the_bucket_row_the_nodes_read_and_an_unban_lifts_it() {
    let (svc, _, sent) = scripted_sent(rows("owner", false));
    svc.cfg.lock().unwrap().dev = true;
    let body = json!({"reason": REASON, "grace_secs": 3600}).to_string();
    let r = ready(svc.handle(post("/v1/drives/d_x/ban", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let until = bucket_ban_until(&sent).expect("the bucket row names the ban");
    assert_eq!(until["value"], (T + 3600).to_string(), "{until}");
    let r = ready(svc.handle(post("/v1/drives/d_x/unban", "{}"), T + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let lifted = bucket_ban_until(&sent).expect("the bucket row again");
    assert_eq!(lifted["type"], "null", "lifted: {lifted}");
}

/// What took effect that `needle` names.
fn took_effect(committed: &std::sync::Mutex<Vec<String>>, needle: &str) -> bool {
    committed.lock().unwrap().iter().any(|s| s.contains(needle))
}

/// ARCH27 K3-2: a ban is one transaction. Its bucket row failing leaves no part of it: no drive
/// that says banned while its bucket, keys and links still work for up to 720 h. Before, the
/// drive row was written on its own first.
#[test]
fn k3_2_a_ban_that_fails_at_its_bucket_row_writes_no_part_of_it() {
    let (svc, _, sent, committed) =
        scripted_failing(rows("owner", false), vec!["update buckets set"]);
    let done = ready(ban_drive(
        &svc.db,
        &master(),
        "d_x",
        "d-x",
        REASON,
        T + GRACE,
        "operator",
        T,
        &[],
    ));
    assert!(done.is_err(), "the bucket row failed: {done:?}");
    let tried = sent.lock().unwrap().iter().any(|s| {
        s["sql"]
            .as_str()
            .is_some_and(|q| q.starts_with("update buckets set"))
    });
    assert!(tried, "the fault fired at the bucket row");
    for part in [
        "update drives set ban_reason",
        "into revocations",
        "update public_links",
        "insert into lockdown_log",
    ] {
        assert!(!took_effect(&committed, part), "{part} took effect alone");
    }
}

/// ARCH27 K3-1: an unban is one transaction. Its bucket row failing leaves the ban whole, so the
/// unban runs again (`azctl drives unban` refuses a drive that is not banned) and brings the
/// bucket back. Before, the drive's ban was cleared first, the bucket stayed marked deleted, and
/// the leader purged an unbanned customer's bucket 30 days later.
#[test]
fn k3_1_an_unban_that_fails_at_its_bucket_row_leaves_the_ban_whole() {
    let (svc, _, sent, committed) =
        scripted_failing(rows("owner", false), vec!["update buckets set"]);
    let done = ready(unban_drive(&svc.db, &master(), "d_x", "d-x", "operator", T));
    assert!(done.is_err(), "the bucket row failed: {done:?}");
    let tried = sent.lock().unwrap().iter().any(|s| {
        s["sql"]
            .as_str()
            .is_some_and(|q| q.starts_with("update buckets set"))
    });
    assert!(tried, "the fault fired at the bucket row");
    assert!(
        !took_effect(&committed, "set ban_reason = null"),
        "the drive's ban stays"
    );
    assert!(!took_effect(&committed, "insert into lockdown_log"));
}

/// ARCH27 K2-19: a ban lifted after the tick's query found its grace over is not acted on: the
/// bucket is marked deleted only while the ban the query read is still there. Before, the tick
/// marked it from its read, and the leader purged the unbanned bucket 30 days later.
#[test]
fn k2_19_a_ban_lifted_after_the_ticks_query_marks_nothing() {
    let until = T - 60;
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![due(until, true)]));
    // the transaction finds the ban gone: the unban came first
    a.insert(0, ("from drives where id = ? and ban_until = ?", vec![]));
    let (svc, seen, sent) = scripted_sent(a);
    let done = ready(lock_bans(&svc, T));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    let checked = sent.lock().unwrap().iter().any(|s| {
        s["sql"]
            .as_str()
            .is_some_and(|q| q.contains("from drives where id = ? and ban_until = ?"))
    });
    assert!(checked, "the ban is checked as it is now");
    let seen = seen.lock().unwrap().clone();
    assert!(
        !seen.iter().any(|s| s.starts_with("update buckets set")),
        "the unbanned bucket is not marked deleted: {seen:#?}"
    );
    assert!(!seen.iter().any(|s| s.contains("insert into revocations")));
}

#[test]
fn the_end_of_the_grace_answers_its_reason_and_its_end() {
    let until = T - 60;
    let (svc, _) = scripted(answers("owner", until, true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 403, "{body}");
    assert_eq!(body["error"], "drive_banned");
    assert_eq!(body["ban_reason"], REASON);
    let want = azlin_proto::time::rfc3339(until);
    assert_eq!(body["ban_until"], want.as_str(), "{body}");
    let message = body["message"].as_str().unwrap_or("");
    assert!(message.contains(REASON), "{message}");
}

/// What [`lock_bans`] sends for the drive `d_x`, whose grace ended and whose ban generation 0
/// MAC'd, on a server holding generations 1 and 0, with 1 activated `ago` seconds before `T`.
fn lock_after_rotation(ago: i64) -> Vec<String> {
    let (g0, g1, generations) = crate::control_tests::rotated(ago);
    let until = T - 60;
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![due(until, true)]));
    let found = generations
        .iter()
        .map(crate::control_tests::generation)
        .collect();
    a.insert(0, ("from master_generations", found));
    let (svc, seen) = scripted(a);
    svc.cfg.lock().unwrap().token_masters = vec![g1.entry().into(), g0.entry().into()];
    let done = ready(lock_bans(&svc, T));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    let sent = seen.lock().unwrap().clone();
    sent
}

/// TESTREVIEW27 (ban_tests.rs:155): only a ban a generation that is not retired MAC'd marks a
/// bucket deleted (RCONTROL17 RC3). A MAC by a generation past its successor's overlap is one
/// anybody holding the old master could have written: it marks nothing. Inside the overlap the
/// same ban does.
#[test]
fn a_ban_macd_by_a_retired_generation_marks_no_bucket_deleted() {
    let marked = |seen: &[String]| seen.iter().any(|s| s.starts_with("update buckets set"));
    let cut = |seen: &[String]| seen.iter().any(|s| s.contains("insert into revocations"));
    let retired = lock_after_rotation(2 * azlin_proto::master::DEFAULT_OVERLAP_SECS);
    assert!(!marked(&retired), "{retired:#?}");
    assert!(!cut(&retired), "{retired:#?}");
    let overlap = lock_after_rotation(3600);
    assert!(
        marked(&overlap),
        "inside the overlap it counts: {overlap:#?}"
    );
    assert!(cut(&overlap), "{overlap:#?}");
}
