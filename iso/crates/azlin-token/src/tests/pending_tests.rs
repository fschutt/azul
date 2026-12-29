//! D42: a family whose recovery-key lockdown is pending gets that lockdown's status and nothing
//! else until the 48 h notice ends and the drive is handed over.

use super::*;
use crate::tests::{ready, scripted, scripted_sent, Row};

pub(crate) const T: i64 = 1_791_255_600;
pub(crate) const TOKEN: &str = "dt_f_p.0.pending-token";
pub(crate) const PENDING: &str = "recovery-pending";

/// Drive `d_x`, paid for a month, its recovery-key lockdown pending for another day when
/// `pending`, with family `f_p` of `member` at its first token [`TOKEN`] (MAC'd as the server
/// does), a block and its bucket.
pub(crate) fn rows(member: &str, pending: bool) -> Vec<(&'static str, Vec<Row>)> {
    rows_of(member, pending, "active")
}

/// [`rows`] with the drive's `status` (`read_only`: unpaid past its grace).
pub(crate) fn rows_of(member: &str, pending: bool, status: &str) -> Vec<(&'static str, Vec<Row>)> {
    let master = MasterKey::new(0, [7; 32]);
    let f = FamilyRow {
        family: "f_p".into(),
        drive: "d_x".into(),
        member: member.into(),
        current_hash: token_hash(TOKEN),
        generation: 0,
        used_hashes: String::new(),
        created_at: T - 86_400,
        last_used_at: Some(T - 86_400),
        revoked_at: None,
        current_used: true,
    };
    let mac = rowsig::row_mac(&master, &rowsig::family_msg(&f));
    let family: Row = vec![
        ("family", json!(f.family)),
        ("drive", json!(f.drive)),
        ("member", json!(f.member)),
        ("current_hash", json!(f.current_hash)),
        ("generation", json!(f.generation)),
        ("used_hashes", json!(f.used_hashes)),
        ("created_at", json!(f.created_at)),
        ("last_used_at", json!(f.last_used_at)),
        ("revoked_at", json!(null)),
        ("mac", json!(mac)),
    ];
    let until = if pending {
        json!(T + 86_400)
    } else {
        json!(null)
    };
    let drive: Row = vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("block_id", json!(1)),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(1)),
        ("status", json!(status)),
        ("period_until", json!(T + 30 * 86_400)),
        ("lockdown_pending_until", until),
    ];
    let block = crate::control_tests::block_row(1, "", Some(&master));
    let mut bucket: Row = vec![
        ("name", json!("d-x")),
        ("block_id", json!(1)),
        ("quota_bytes", json!(1)),
        ("read_only", json!(if pending { 1 } else { 0 })),
        ("canary", json!(0)),
        ("created_at", json!(T - 86_400)),
        ("retention_days", json!(14)),
        ("ban_until", json!(null)),
        // the schema's column: a pending lockdown froze the bucket and said so
        (
            "read_only_reason",
            json!(pending.then_some("lockdown_pending")),
        ),
        ("version", json!(1)),
    ];
    sign_bucket(&mut bucket, &master);
    vec![
        ("from drives d", vec![drive]),
        ("from drive_tokens where family", vec![family]),
        ("from blocks where id", vec![block]),
        ("from buckets where name", vec![bucket]),
    ]
}

/// Signs the scripted `buckets` row with `by`, in the place of the signature it had.
pub(crate) fn sign_bucket(row: &mut Row, by: &MasterKey) {
    let get = |name: &str| row.iter().find(|(c, _)| *c == name).map(|(_, v)| v.clone());
    let number = |name: &str| get(name).and_then(|v| v.as_i64());
    let b = azlin_proto::control::Bucket {
        name: get("name")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default(),
        block_id: number("block_id").unwrap_or_default(),
        quota_bytes: azlin_proto::units::ByteSize::from_i64(
            number("quota_bytes").unwrap_or_default(),
        )
        .unwrap_or_default(),
        read_only: number("read_only") == Some(1),
        canary: number("canary") == Some(1),
        created_at: number("created_at").unwrap_or_default(),
        deleted_at: number("deleted_at"),
        retention_days: azlin_proto::units::Days::new(
            number("retention_days")
                .and_then(|n| n.try_into().ok())
                .unwrap_or(14),
        ),
        lockdown_until: number("lockdown_until"),
        ban_until: number("ban_until"),
        read_only_reason: get("read_only_reason")
            .and_then(|v| v.as_str().map(azlin_proto::control::ReadOnlyWhy::from_wire))
            .unwrap_or_default(),
    };
    let sig = by.sign_row(&rowsig::bucket_msg(
        &b,
        number("version").unwrap_or_default(),
    ));
    row.retain(|(c, _)| *c != "sig");
    row.push(("sig", json!(sig)));
}

/// Signs the scripted `buckets` rows in `answers` again: a test that changes one calls it after that,
/// because the server takes no row whose signature does not fit.
pub(crate) fn sign_buckets(answers: &mut [(&'static str, Vec<Row>)]) {
    let master = MasterKey::new(0, [7; 32]);
    for (needle, found) in answers {
        if *needle == "from buckets where name" {
            found.iter_mut().for_each(|row| sign_bucket(row, &master));
        }
    }
}

/// The needle of the read the token server makes of ONE drive to act on its entitlement (WO-1:
/// `azlin_proto::private::rows::read_drive`, which the tick and the writers use), apart from `find_drive`'s read
/// (`from drives d`): a script that answers the drive for a handler answers this one separately.
pub(crate) const READ_DRIVE: &str = "from drives d where d.id";

/// What the database answers to that read ([`READ_DRIVE`]) for drive `d_x` in `status`, paid until
/// `period_until`: its entitlement, unsigned (a row from before the MACs).
pub(crate) fn entitled(status: &str, period_until: i64) -> (&'static str, Vec<Row>) {
    let row: Row = vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(1)),
        ("status", json!(status)),
        ("period_until", json!(period_until)),
    ];
    (READ_DRIVE, vec![row])
}

/// One update of a drive's entitlement as `DriveRow::step` writes it (WO-1: MAC'd, a
/// compare-and-set on the version it was read at), decoded from the statement as it was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub tier: String,
    pub quota_bytes: i64,
    pub status: String,
    pub period_until: Option<i64>,
    /// The version it writes.
    pub version: i64,
    pub drive: String,
    /// The version it applies to.
    pub was: i64,
}

/// The entitlement updates among `sent` (the statements with their arguments), in order.
pub(crate) fn steps(sent: &std::sync::Mutex<Vec<serde_json::Value>>) -> Vec<Step> {
    let sent = sent.lock().unwrap();
    let text = |s: &serde_json::Value, i: usize| s["args"][i]["value"].as_str().map(String::from);
    let int = |s: &serde_json::Value, i: usize| text(s, i).and_then(|v| v.parse::<i64>().ok());
    sent.iter()
        .filter(|s| {
            s["sql"].as_str().is_some_and(|q| {
                q.starts_with("update drives set tier = ?, quota_bytes = ?, status = ?, period_until = ?, version = ?, mac = ?")
            })
        })
        .map(|s| Step {
            tier: text(s, 0).unwrap_or_default(),
            quota_bytes: int(s, 1).unwrap_or(-1),
            status: text(s, 2).unwrap_or_default(),
            period_until: int(s, 3),
            version: int(s, 4).unwrap_or(-1),
            // the arguments 5 and 6 are the MAC and whether the drive ever had a recovery key
            drive: text(s, 7).unwrap_or_default(),
            was: int(s, 8).unwrap_or(-1),
        })
        .collect()
}

/// A call with the family's token.
pub(crate) fn call(method: &str, path: &str, body: &str) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        query: None,
        headers: vec![("authorization".into(), format!("Bearer {TOKEN}"))],
        body: body.as_bytes().to_vec(),
        client_ip: None,
    }
}

pub(crate) fn body_of(r: &Response) -> J {
    serde_json::from_slice(&r.body).unwrap_or_default()
}

/// The `action` of every `lockdown_log` row in `sent` (the statements with their arguments): the
/// action is an argument of the one statement builder, not part of its SQL.
pub(crate) fn logged_actions(sent: &std::sync::Mutex<Vec<serde_json::Value>>) -> Vec<String> {
    let sent = sent.lock().unwrap();
    sent.iter()
        .filter(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("insert into lockdown_log"))
        })
        .filter_map(|s| s["args"][2]["value"].as_str().map(String::from))
        .collect()
}

/// The statements that changed something.
pub(crate) fn writes(seen: &std::sync::Mutex<Vec<String>>) -> Vec<String> {
    let seen = seen.lock().unwrap();
    let changes = |s: &&String| {
        let s = s.trim_start().to_ascii_lowercase();
        ["insert", "update", "delete", "create"]
            .iter()
            .any(|w| s.starts_with(w))
    };
    seen.iter().filter(changes).cloned().collect()
}

#[test]
fn a_family_whose_recovery_lockdown_is_pending_gets_no_credentials_and_keeps_its_token() {
    let (svc, seen) = scripted(rows(PENDING, true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 403, "{body}");
    assert_eq!(body["error"], "lockdown_pending", "{body}");
    assert!(
        body["pending_until"].is_string(),
        "it says until when: {body}"
    );
    assert!(body.get("credentials").is_none(), "{body}");
    assert!(body.get("drive_token").is_none(), "{body}");
    let written = writes(&seen);
    assert!(
        written.is_empty(),
        "nothing rotated or changed: {written:#?}"
    );
}

#[test]
fn the_owner_still_refreshes_while_a_recovery_lockdown_is_pending() {
    let (svc, _) = scripted(rows("owner", true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(body["credentials"]["session_token"].is_string(), "{body}");
}

/// The `read_only` the last bucket update sent (`update_bucket`'s third argument).
pub(crate) fn bucket_read_only(sent: &std::sync::Mutex<Vec<J>>) -> Option<bool> {
    let sent = sent.lock().unwrap();
    let update = sent.iter().rev().find(|s| {
        let sql = s["sql"].as_str().unwrap_or("");
        sql.starts_with("update buckets set")
    })?;
    Some(update["args"][2]["value"] == "1")
}

#[test]
fn every_route_but_the_drive_s_status_refuses_a_family_whose_recovery_lockdown_is_pending() {
    let pk = azlin_proto::b64(&[3; 32]);
    let code = azlin_proto::voucher::generate();
    let routes: Vec<(&str, &str, J)> = vec![
        (
            "POST",
            "/v1/drives/d_x/members",
            json!({"member": "m_late"}),
        ),
        ("POST", "/v1/drives/d_x/keys", json!({"perms": "rw"})),
        ("DELETE", "/v1/drives/d_x/keys/AZKOWNERSKEY", json!({})),
        ("POST", "/v1/drives/d_x/lockdown", json!({})),
        (
            "POST",
            "/v1/drives/d_x/recovery",
            json!({"recovery_pubkey": pk}),
        ),
        (
            "POST",
            "/v1/drives/d_x/restore",
            json!({"prefix": "", "as_of": T - 3600}),
        ),
        ("GET", "/v1/drives/d_x/restore/r_x", json!({})),
        (
            "POST",
            "/v1/drives/d_x/redeem",
            json!({"tier": "100GB", "year": 2026, "nonce": "n", "signature": "AAAA"}),
        ),
        (
            "POST",
            "/v1/vouchers/redeem",
            json!({"code": code, "drive_id": "d_x"}),
        ),
    ];
    for (method, path, body) in routes {
        let (svc, seen) = scripted(rows(PENDING, true));
        let r = ready(svc.handle(call(method, path, &body.to_string()), T));
        let answer = body_of(&r);
        assert_eq!(r.status, 403, "{method} {path}: {answer}");
        assert_eq!(
            answer["error"], "lockdown_pending",
            "{method} {path}: {answer}"
        );
        assert!(
            answer["pending_until"].is_string(),
            "{method} {path}: {answer}"
        );
        let written = writes(&seen);
        assert!(written.is_empty(), "{method} {path} changed: {written:#?}");
    }
    // the cancel keeps its own answer: the pending device cannot call its lockdown off
    let (svc, seen) = scripted(rows(PENDING, true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown/cancel", "{}"), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert!(writes(&seen).is_empty());
}

#[test]
fn the_owner_still_adds_a_member_while_a_recovery_lockdown_is_pending() {
    let (svc, _) = scripted(rows("owner", true));
    let body = json!({"member": "m_new"}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/members", &body), T));
    assert_eq!(r.status, 201, "{}", body_of(&r));
}

#[test]
fn the_drive_s_status_tells_a_pending_family_its_lockdown_and_nothing_else() {
    let (svc, seen) = scripted(rows(PENDING, true));
    let r = ready(svc.handle(call("GET", "/v1/drives/d_x", ""), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["status"], "lockdown_pending", "{body}");
    assert!(body["lockdown_pending_until"].is_string(), "{body}");
    assert_eq!(body["you"], PENDING, "{body}");
    let mut keys: Vec<&String> = body
        .as_object()
        .map(|o| o.keys().collect())
        .unwrap_or_default();
    keys.sort();
    assert_eq!(
        keys,
        ["id", "lockdown_pending_until", "status", "you"],
        "{body}"
    );
    let seen = seen.lock().unwrap();
    let members = seen.iter().any(|s| s.contains("from drive_members"));
    assert!(!members, "the owner's devices stay unnamed: {seen:#?}");
}

#[test]
fn a_voucher_redeemed_while_a_recovery_lockdown_is_pending_leaves_the_drive_frozen() {
    let mut answers = rows("owner", true);
    let voucher: Row = vec![
        ("tier", json!(null)),
        ("months", json!(1)),
        ("value_cents", json!(0)),
        ("redeemed", json!(0)),
        ("voided", json!(0)),
    ];
    answers.push(("from vouchers where code_hash", vec![voucher]));
    let (svc, _, sent) = scripted_sent(answers);
    let code = azlin_proto::voucher::generate();
    let body = json!({"code": code, "drive_id": "d_x"}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(bucket_read_only(&sent), Some(true), "still frozen");
}

/// ARCH27 K1-1: a voucher redeemed on a drive the operator froze (`bucket set --read-only true`)
/// leaves the freeze as it is: the paid path lifts the unpaid hold, its own, and nothing else.
/// Before, it wrote the row writable and the frozen bucket took writes again.
#[test]
fn k1_1_a_voucher_redeemed_on_a_drive_the_operator_froze_leaves_it_frozen() {
    let mut answers = rows("owner", false);
    for (needle, found) in answers.iter_mut() {
        if *needle == "from buckets where name" {
            for (col, v) in found[0].iter_mut() {
                match *col {
                    "read_only" => *v = json!(1),
                    "read_only_reason" => *v = json!("operator"),
                    _ => {}
                }
            }
        }
    }
    sign_buckets(&mut answers);
    let voucher: Row = vec![
        ("tier", json!(null)),
        ("months", json!(1)),
        ("value_cents", json!(0)),
        ("redeemed", json!(0)),
        ("voided", json!(0)),
    ];
    answers.push(("from vouchers where code_hash", vec![voucher]));
    let (svc, _, sent) = scripted_sent(answers);
    let code = azlin_proto::voucher::generate();
    let body = json!({"code": code, "drive_id": "d_x"}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        bucket_read_only(&sent),
        Some(true),
        "the operator's freeze stays"
    );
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
        .expect("the paid path writes the bucket");
    assert_eq!(update["args"][8]["value"], "operator", "{update}");
}

#[test]
fn a_recovery_lockdown_handed_over_on_an_unpaid_drive_leaves_it_read_only() {
    let due: Row = vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("status", json!("read_only")),
    ];
    let mut answers = rows_of(PENDING, true, "read_only");
    answers.insert(0, ("from drives where lockdown_pending_until", vec![due]));
    let (svc, _, sent) = scripted_sent(answers);
    let done = ready(finish_pending_lockdowns(&svc, T + 3 * 86_400));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    assert_eq!(
        bucket_read_only(&sent),
        Some(true),
        "unpaid: still read-only"
    );
}

#[test]
fn a_device_lockdown_leaves_a_pending_recovery_lockdown_its_family_and_its_freeze_alone() {
    // F12 (option 1): the recovery key wins - a thief's device lockdown cannot end the owner's
    // pending recovery
    let (svc, seen, sent) = scripted_sent(rows("owner", true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(
        body["lockdown_pending_until"].is_string(),
        "the new family sees it pending: {body}"
    );
    assert_eq!(bucket_read_only(&sent), Some(true), "still frozen");
    let seen = seen.lock().unwrap();
    let revoke = seen
        .iter()
        .find(|s| s.contains("revoked_reason"))
        .expect("the other families are revoked");
    assert!(
        revoke.contains("member != 'recovery-pending'"),
        "but not the pending one: {revoke}"
    );
    let ended = seen
        .iter()
        .any(|s| s.contains("lockdown_pending_until = null"));
    assert!(!ended, "{seen:#?}");
}

#[test]
fn every_device_sees_a_pending_recovery_lockdown_in_its_refresh() {
    let (svc, _) = scripted(rows("owner", true));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(body["lockdown_pending_until"].is_string(), "{body}");
    let (svc, _) = scripted(rows("owner", false));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(body["lockdown_pending_until"].is_null(), "{body}");
}
