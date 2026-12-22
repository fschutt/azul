//! A drive's devices one by one: a member removed from another device loses its families and
//! its credentials and leaves the list; the list and the device limit count only members with
//! a live family.

use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, T};
use crate::grant_tests::{keyed, plain, run, statement, Answers, KEY};
use crate::tests::Row;

/// The one query every member view reads.
const MEMBERS: &str = "from drive_members m left join drive_tokens t";

/// A member's row joined with one of its families (`family` `None`: it has none).
fn member(
    name: &str,
    removed_at: Option<i64>,
    family: Option<&str>,
    revoked_at: Option<i64>,
) -> Row {
    vec![
        ("member", json!(name)),
        ("role", json!("member")),
        ("added_at", json!(T - 10 * 86_400)),
        ("removed_at", json!(removed_at)),
        ("family", json!(family)),
        ("last_used_at", json!(family.map(|_| T - 86_400))),
        ("revoked_at", json!(revoked_at)),
        ("revoked_reason", json!(revoked_at.map(|_| "lockdown"))),
    ]
}

/// The drive of [`rows`] (the caller `owner`, family `f_p`) with `members`.
fn with_members(members: Vec<Row>) -> Answers {
    let mut a = rows("owner", false);
    a.insert(0, (MEMBERS, members));
    a
}

fn owner_and_laptop() -> Vec<Row> {
    vec![
        member("owner", None, Some("f_p"), None),
        member("laptop", None, Some("f_l"), None),
    ]
}

fn args_of(stmt: &J) -> Vec<J> {
    stmt["args"]
        .as_array()
        .map(|a| a.iter().map(plain).collect())
        .unwrap_or_default()
}

#[test]
fn removing_one_member_revokes_its_families_and_credentials_and_sets_removed_at() {
    let req = keyed(call("DELETE", "/v1/drives/d_x/members/laptop", ""), KEY);
    let (r, probe) = run(with_members(owner_and_laptop()), None, req, T);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["removed"], "laptop", "{body}");
    let removed = statement(&probe, "update drive_members set removed_at")
        .expect("the member is marked removed");
    assert!(args_of(&removed).contains(&json!("laptop")), "{removed}");
    let revoked =
        statement(&probe, "update drive_tokens set revoked_at").expect("its families are revoked");
    let a = args_of(&revoked);
    assert!(a.contains(&json!("laptop")), "only its families: {revoked}");
    assert!(!a.contains(&json!("owner")), "{revoked}");
    let revocation =
        statement(&probe, "insert into revocations").expect("a signed revocation for the nodes");
    let a = args_of(&revocation);
    assert_eq!(a[1], json!("laptop"), "its credentials only: {revocation}");
    // TESTREVIEW27 (member_tests.rs:70): of this drive, from now, signed - an unsigned one is not
    // remembered by the nodes, and a Turso writer could delete it. X-DELTA-EDGE-1: from now up to the
    // lead - a refresh that began just after the removal did and rotated first is covered - and
    // written at the request's own second
    let lead = azlin_proto::creds::REVOCATION_LEAD_SECS.to_i64();
    assert_eq!(a[0], json!("d_x"), "{revocation}");
    assert_eq!(
        a[2],
        json!(T + lead),
        "every credential up to the lead past the request: {revocation}"
    );
    assert_eq!(
        a[3],
        json!(T),
        "written at the request's second: {revocation}"
    );
    let r = azlin_proto::control::Revocation {
        drive: "d_x".into(),
        member: Some("laptop".into()),
        not_before: T + lead,
        created_at: T,
    };
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let sig = a[4].as_str().unwrap_or("");
    assert!(
        azlin_proto::rowsig::signed_by_any(
            &[master],
            &azlin_proto::rowsig::revocation_msg(&r),
            Some(sig)
        ),
        "signed by the master: {revocation}"
    );
}

#[test]
fn a_device_never_removes_its_own_member_nor_one_the_drive_does_not_have() {
    let own = keyed(call("DELETE", "/v1/drives/d_x/members/owner", ""), KEY);
    let (r, probe) = run(with_members(owner_and_laptop()), None, own, T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "own_member");
    assert!(statement(&probe, "update drive_tokens set revoked_at").is_none());
    let unknown = keyed(call("DELETE", "/v1/drives/d_x/members/phone", ""), KEY);
    let (r, probe) = run(with_members(owner_and_laptop()), None, unknown, T);
    assert_eq!(r.status, 404, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "no_such_member");
    assert!(statement(&probe, "update drive_members set removed_at").is_none());
}

#[test]
fn the_member_list_shows_only_members_with_a_live_family() {
    let members = vec![
        member("owner", None, Some("f_p"), None),
        member("laptop", Some(T - 3600), Some("f_l"), Some(T - 3600)),
        member("old-phone", None, Some("f_o"), Some(T - 7200)),
        member("tablet", None, Some("f_t"), None),
    ];
    let (r, _) = run(
        with_members(members),
        None,
        call("GET", "/v1/drives/d_x", ""),
        T,
    );
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let listed: Vec<&str> = body["members"]
        .as_array()
        .map(|m| m.iter().filter_map(|m| m["member"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(listed, ["owner", "tablet"], "{body}");
}

#[test]
fn the_device_limit_counts_live_families_only() {
    let many = |revoked: Option<i64>| -> Vec<Row> {
        let mut m: Vec<Row> = (0..64)
            .map(|i| {
                member(
                    &format!("m_{i}"),
                    None,
                    Some(format!("f_{i}").as_str()),
                    revoked,
                )
            })
            .collect();
        m.push(member("owner", None, Some("f_p"), None));
        m
    };
    let req = || keyed(call("POST", "/v1/drives/d_x/members", "{}"), KEY);
    let (r, _) = run(with_members(many(None)), None, req(), T);
    assert_eq!(r.status, 409, "65 live families: {}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_devices");
    let (r, _) = run(with_members(many(Some(T - 60))), None, req(), T);
    assert_eq!(
        r.status,
        201,
        "64 revoked families leave room: {}",
        body_of(&r)
    );
}
