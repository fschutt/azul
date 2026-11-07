//! The drive token is spent once: a refresh whose answer was lost is answered again from the
//! same token (until the new one is used), the rotation is the refresh's last write and only
//! changes the row it saw, a refusal before it says nothing was spent, and a paid drive's
//! family does not run out while nobody opens the app. The lost answers, the reuse and the
//! rotation's compare-and-swap run on Turso's SQL in `tests/repeats_sqlite_tests.rs`.

use super::*;
use crate::drives::pending_tests::{body_of, rows_of, writes, T};
use crate::tests::{ready, service_on, Row, Scripted};

const DAY: i64 = 86_400;
/// The token the device holds (the answer of its last refresh, or its first).
const HELD: &str = "dt_f_r.1.held-token";
/// The one it rotated from before.
const OLDER: &str = "dt_f_r.0.older-token";

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// Family `f_r` of drive `d_x` at [`HELD`], [`OLDER`] used before it.
fn held_family(current_used: bool) -> FamilyRow {
    FamilyRow {
        family: "f_r".into(),
        drive: "d_x".into(),
        member: "owner".into(),
        current_hash: token_hash(HELD),
        generation: 1,
        used_hashes: token_hash(OLDER),
        created_at: T - 10 * DAY,
        last_used_at: Some(T - DAY),
        revoked_at: None,
        current_used,
    }
}

/// The `drive_tokens` row of `f`, MAC'd as the server does.
fn family_row(f: &FamilyRow) -> Row {
    let mac = rowsig::row_mac(&master(), &rowsig::family_msg(f));
    vec![
        ("family", json!(f.family)),
        ("drive", json!(f.drive)),
        ("member", json!(f.member)),
        ("current_hash", json!(f.current_hash)),
        ("generation", json!(f.generation)),
        ("used_hashes", json!(f.used_hashes)),
        ("created_at", json!(f.created_at)),
        ("last_used_at", json!(f.last_used_at)),
        ("revoked_at", json!(null)),
        ("current_used", json!(i64::from(f.current_used))),
        ("mac", json!(mac)),
    ]
}

/// Drive `d_x` (`status`, paid until `period_until`) with the family `f`.
fn answers(f: &FamilyRow, status: &str, period_until: i64) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows_of("owner", false, status);
    for (needle, rows) in a.iter_mut() {
        if needle.starts_with("from drive_tokens") {
            *rows = vec![family_row(f)];
        }
        if needle.starts_with("from drives d") {
            for (col, value) in rows[0].iter_mut() {
                if *col == "period_until" {
                    *value = json!(period_until);
                }
            }
        }
    }
    // the idle check asks the drive's period and status on its own (a locked drive never idles out)
    a.insert(
        0,
        (
            "select period_until, status from drives where id",
            vec![vec![
                ("period_until", json!(period_until)),
                ("status", json!(status)),
            ]],
        ),
    );
    a
}

fn with_token(method: &str, path: &str, token: &str) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        query: None,
        headers: vec![("authorization".into(), format!("Bearer {token}"))],
        body: b"{}".to_vec(),
        client_ip: None,
    }
}

fn refresh_with(token: &str) -> Request {
    with_token("POST", "/v1/drives/d_x/credentials", token)
}

fn revoked(seen: &[String]) -> bool {
    seen.iter().any(|s| s.contains("revoked_reason"))
}

fn text_of(v: &J) -> String {
    v["value"].as_str().unwrap_or_default().to_string()
}

fn int_of(v: &J) -> i64 {
    v["value"]
        .as_str()
        .and_then(|n| n.parse().ok())
        .unwrap_or(-1)
}

/// One refresh with `token` of the family `f` (an active drive paid for a month): the answer,
/// every statement it sent (with arguments) and the SQL it ran.
fn refresh_once(f: &FamilyRow, token: &str) -> (Response, Vec<J>, Vec<String>) {
    let db = Scripted::new(answers(f, "active", T + 30 * DAY));
    let probe = db.probe();
    let svc = service_on(db);
    let r = ready(svc.handle(refresh_with(token), T));
    (r, probe.sent(), probe.seen())
}

#[test]
fn the_rotation_is_the_refresh_s_last_write() {
    // a pool drive's first refresh, unpaid past its grace: both are written before the token
    // is spent
    let f = held_family(true);
    let db = Scripted::new(answers(&f, "pool", T - 20 * DAY));
    let probe = db.probe();
    let svc = service_on(db);
    let r = ready(svc.handle(refresh_with(HELD), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let seen = std::sync::Mutex::new(probe.seen());
    let written = writes(&seen);
    // the drive's row (MAC'd, WO-1): active first, then read-only over the version that wrote it
    let sent = std::sync::Mutex::new(probe.sent());
    let steps = crate::drives::pending_tests::steps(&sent);
    assert_eq!(
        steps
            .iter()
            .map(|s| (s.status.as_str(), s.was, s.version))
            .collect::<Vec<_>>(),
        vec![("active", 0, 1), ("read_only", 1, 2)],
        "{steps:?}"
    );
    let last = written.last().expect("writes");
    assert!(
        last.starts_with("update drive_tokens set current_hash"),
        "the rotation comes last: {written:#?}"
    );
}

/// A refresh at `T` of a family last used 91 days before, its drive paid until `period_until`.
fn idle_refresh(period_until: i64) -> Response {
    let f = FamilyRow {
        last_used_at: Some(T - 91 * DAY),
        ..held_family(true)
    };
    let db = Scripted::new(answers(&f, "active", period_until));
    let svc = service_on(db);
    ready(svc.handle(refresh_with(HELD), T))
}

#[test]
fn a_family_idle_for_91_days_on_a_paid_drive_still_refreshes() {
    let paid = idle_refresh(T + 10 * DAY);
    assert_eq!(paid.status, 200, "paid: {}", body_of(&paid));
    let grace = idle_refresh(T - 5 * DAY);
    assert_eq!(
        grace.status,
        200,
        "in its read-only grace: {}",
        body_of(&grace)
    );
    let lapsed = idle_refresh(T - 30 * DAY);
    assert_eq!(lapsed.status, 401, "lapsed: {}", body_of(&lapsed));
    assert_eq!(body_of(&lapsed)["error"], "credentials_revoked");
}

#[test]
fn the_refresh_says_when_the_family_runs_out() {
    let period_until = T + 200 * DAY;
    let f = held_family(true);
    let db = Scripted::new(answers(&f, "active", period_until));
    let svc = service_on(db);
    let r = ready(svc.handle(refresh_with(HELD), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let at = (azlin_proto::time::day_start(T) + crate::drives::FAMILY_IDLE_SECS.to_i64())
        .max(period_until + crate::drives::READ_ONLY_GRACE_SECS.to_i64());
    assert_eq!(
        body["family_expires_at"],
        json!({"at": azlin_proto::time::rfc3339(at), "kind": "family_idle"}),
        "{body}"
    );
}

#[test]
fn the_retention_keeps_idle_families_of_paid_drives() {
    let now = 1_791_590_400;
    let idle = crate::retention(now)
        .into_iter()
        .find(|s| s.sql.starts_with("delete from drive_tokens ") && s.sql.contains("last_used_at"))
        .expect("the idle families' retention");
    assert!(idle.sql.contains("period_until"), "{}", idle.sql);
    let cutoff = azlin_proto::hrana::Value::Integer(
        now - crate::drives::READ_ONLY_GRACE_SECS.to_i64()
            - crate::kept::IDLE_FAMILIES_SECS.to_i64()
            + crate::drives::FAMILY_IDLE_SECS.to_i64(),
    );
    assert!(idle.args.contains(&cutoff), "{:?}", idle.args);
}

/// DOCS27 #5: the control database restored from an export older than the device's token. The
/// device presents a token of a generation its family's row never saw; the token's tag shows a
/// token master made it, so the family is re-anchored on it (the restored row's token counted as
/// rotated away, a line in the drive's log) and the refresh goes on from there. A forged tag, a
/// token without one, another master's and a generation the row knows already stay unknown.
#[test]
fn after_a_restore_a_newer_token_of_ours_re_anchors_its_family() {
    let restored = held_family(true);
    let newer = crate::drives::new_token(&master(), "f_r", 4);
    let (r, sent, seen) = refresh_once(&restored, &newer);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(!revoked(&seen));
    let updates: Vec<&J> = sent
        .iter()
        .filter(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("update drive_tokens set current_hash"))
        })
        .collect();
    let anchored = updates
        .iter()
        .find(|s| int_of(&s["args"][1]) == 4)
        .expect("the family re-anchored at generation 4");
    assert_eq!(text_of(&anchored["args"][0]), token_hash(&newer));
    assert!(
        text_of(&anchored["args"][2]).ends_with(&token_hash(HELD)),
        "the restored row's token is rotated away"
    );
    let logged = sent.iter().any(|s| {
        s["sql"]
            .as_str()
            .is_some_and(|q| q.starts_with("insert into lockdown_log"))
            && text_of(&s["args"][2]) == "token_reanchored"
    });
    assert!(logged, "{sent:#?}");
    // the refresh rotates on from the re-anchored generation
    assert!(
        updates.iter().any(|s| int_of(&s["args"][1]) == 5),
        "{updates:#?}"
    );
    let next = body["drive_token"].as_str().expect("the next token");
    assert!(next.starts_with("dt_f_r.5."), "{next}");
    assert!(crate::drives::tagged_generation(&[master()], next).is_some());

    for unknown in [
        format!("dt_f_r.4.{}", azlin_proto::b64url(&[0u8; 28])),
        "dt_f_r.4.untagged-token".to_string(),
        crate::drives::new_token(&MasterKey::new(9, [3; 32]), "f_r", 4),
        crate::drives::new_token(&master(), "f_r", 1),
        crate::drives::new_token(&master(), "f_other", 4),
    ] {
        let (r, sent, seen) = refresh_once(&restored, &unknown);
        assert_eq!(r.status, 401, "{unknown}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "unauthorized", "{unknown}");
        assert!(!revoked(&seen), "{unknown}");
        assert!(
            !sent.iter().any(|s| s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("update drive_tokens"))),
            "{unknown}: nothing re-anchored"
        );
    }
}

/// A token carries its family, its generation and a tag only a token master makes.
#[test]
fn a_drive_token_carries_a_tag_of_its_family_and_generation() {
    let t = crate::drives::new_token(&master(), "f_r", 7);
    assert!(t.starts_with("dt_f_r.7."), "{t}");
    assert_eq!(
        crate::drives::tagged_generation(&[master()], &t),
        Some(("f_r".to_string(), 7))
    );
    assert_ne!(
        t,
        crate::drives::new_token(&master(), "f_r", 7),
        "a fresh nonce each time"
    );
    // the generation or the family changed in the token: the tag no longer checks
    let moved = t.replacen("dt_f_r.7.", "dt_f_r.8.", 1);
    assert_eq!(crate::drives::tagged_generation(&[master()], &moved), None);
    let other = t.replacen("dt_f_r.", "dt_f_x.", 1);
    assert_eq!(crate::drives::tagged_generation(&[master()], &other), None);
}
