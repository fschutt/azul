//! Restore announcements at the token server (V3): every refresh and the drive's info name the
//! newest restore of the drive's bucket a token master signed, so the devices take the older
//! index they meet as that restore; a planted row names none, and a drive's own point-in-time
//! restore is announced before it is queued.

use super::*;
use azlin_proto::announce::{Announcement, KIND_OFFSITE, KIND_POINT_IN_TIME};
use serde_json::json;

use crate::drives::pending_tests::{body_of, call, rows, writes, T};
use crate::tests::{ready, scripted, scripted_sent, Row};

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

fn announcement(epoch: i64) -> Announcement {
    Announcement {
        bucket: "d-x".into(),
        epoch,
        kind: KIND_OFFSITE.into(),
        as_of: Some(T - 3_600),
        prefix: String::new(),
        announced_at: T - 600,
        announced_by: "ctl".into(),
    }
}

/// The row of `a`, signed by the server's master (`true`) or planted with a made-up signature.
fn row(a: &Announcement, signed: bool) -> Row {
    let sig = if signed {
        master().sign_row(&a.msg())
    } else {
        "AAAA".to_string()
    };
    vec![
        ("bucket", json!(a.bucket)),
        ("epoch", json!(a.epoch)),
        ("kind", json!(a.kind)),
        ("as_of", json!(a.as_of)),
        ("prefix", json!(a.prefix)),
        ("announced_at", json!(a.announced_at)),
        ("announced_by", json!(a.announced_by)),
        ("sig", json!(sig)),
    ]
}

fn answers(announced: Vec<Row>) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows("owner", false);
    a.push(("from restore_announcements where bucket", announced));
    a
}

#[test]
fn a_refresh_and_the_drive_s_info_name_the_newest_signed_restore() {
    let newest = announcement(2);
    let rows = vec![row(&newest, true), row(&announcement(1), true)];
    let (svc, _) = scripted(answers(rows.clone()));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["restore"]["epoch"], 2, "{body}");
    assert_eq!(body["restore"]["kind"], "offsite", "{body}");
    assert_eq!(
        body["restore"]["as_of"],
        azlin_proto::time::rfc3339(T - 3_600),
        "{body}"
    );
    assert_eq!(
        body["restore"]["sig"],
        master().sign_row(&newest.msg()),
        "{body}"
    );
    let (svc, _) = scripted(answers(rows));
    let r = ready(svc.handle(call("GET", "/v1/drives/d_x", ""), T));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["restore"]["epoch"], 2, "{body}");
}

/// A database writer can plant a row with any epoch, never one that excuses a rollback: the
/// answer skips it for the newest signed one, or names none.
#[test]
fn a_planted_announcement_names_no_restore() {
    let (svc, _) = scripted(answers(vec![
        row(&announcement(9), false),
        row(&announcement(1), true),
    ]));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert_eq!(body["restore"]["epoch"], 1, "{body}");
    let (svc, _) = scripted(answers(vec![row(&announcement(9), false)]));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let body = body_of(&r);
    assert!(body["restore"].is_null(), "{body}");
    let (svc, _) = scripted(rows("owner", false));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert!(body_of(&r)["restore"].is_null(), "never restored");
}

/// A drive's own point-in-time restore brings back an older index too: it is announced, one
/// epoch above the newest, with the moment and the prefix, before the request is queued.
#[test]
fn a_point_in_time_restore_is_announced_before_it_is_queued() {
    let mut a = rows("owner", false);
    a.push((
        "coalesce(max(epoch), 0) as e from restore_announcements",
        vec![vec![("e", json!(4))]],
    ));
    let (svc, seen, sent) = scripted_sent(a);
    let as_of = T - 7_200;
    let body = json!({"prefix": "photos/", "as_of": as_of}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/restore", &body), T));
    assert_eq!(r.status, 202, "{}", body_of(&r));
    let written = writes(&seen);
    let ann = written
        .iter()
        .position(|w| w.starts_with("insert into restore_announcements"))
        .expect("announced");
    let queued = written
        .iter()
        .position(|w| w.starts_with("insert into restore_requests"))
        .expect("queued");
    assert!(ann < queued, "announced first: {written:#?}");
    let sent = sent.lock().unwrap();
    let stmt = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("insert into restore_announcements"))
        })
        .unwrap();
    let arg = |i: usize| stmt["args"][i]["value"].as_str().unwrap_or("").to_string();
    assert_eq!(arg(1), "5", "one above the newest");
    assert_eq!(arg(2), KIND_POINT_IN_TIME);
    assert_eq!(arg(3), as_of.to_string());
    assert_eq!(arg(4), "photos/");
    let want = Announcement {
        bucket: "d-x".into(),
        epoch: 5,
        kind: KIND_POINT_IN_TIME.into(),
        as_of: Some(as_of),
        prefix: "photos/".into(),
        announced_at: T,
        announced_by: "device".into(),
    };
    assert_eq!(
        arg(7),
        master().sign_row(&want.msg()),
        "signed by the server's master"
    );
}
