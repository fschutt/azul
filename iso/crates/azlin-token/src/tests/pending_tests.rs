//! D42: a family whose recovery-key lockdown is pending gets that lockdown's status and nothing
//! else until the 48 h notice ends and the drive is handed over.

use super::*;
use crate::tests::{ready, scripted, Row};

const T: i64 = 1_791_255_600;
const TOKEN: &str = "dt_f_p.0.pending-token";
const PENDING: &str = "recovery-pending";

/// Drive `d_x`, paid for a month, its recovery-key lockdown pending for another day when
/// `pending`, with family `f_p` of `member` at its first token [`TOKEN`] (MAC'd as the server
/// does), a block and its bucket.
fn rows(member: &str, pending: bool) -> Vec<(&'static str, Vec<Row>)> {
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
        ("status", json!("active")),
        ("period_until", json!(T + 30 * 86_400)),
        ("lockdown_pending_until", until),
    ];
    let block: Row = vec![
        ("endpoint", json!("http://127.0.0.1:9000")),
        ("box_pubkey", json!("")),
    ];
    let bucket: Row = vec![
        ("name", json!("d-x")),
        ("block_id", json!(1)),
        ("quota_bytes", json!(1)),
        ("read_only", json!(if pending { 1 } else { 0 })),
        ("canary", json!(0)),
        ("created_at", json!(T - 86_400)),
        ("retention_days", json!(14)),
        ("version", json!(1)),
    ];
    vec![
        ("from drives d", vec![drive]),
        ("from drive_tokens where family", vec![family]),
        ("from blocks where id", vec![block]),
        ("from buckets where name", vec![bucket]),
    ]
}

/// A call with the family's token.
fn call(method: &str, path: &str, body: &str) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        query: None,
        headers: vec![("authorization".into(), format!("Bearer {TOKEN}"))],
        body: body.as_bytes().to_vec(),
        client_ip: None,
    }
}

fn body_of(r: &Response) -> J {
    serde_json::from_slice(&r.body).unwrap_or_default()
}

/// The statements that changed something.
fn writes(seen: &std::sync::Mutex<Vec<String>>) -> Vec<String> {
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
