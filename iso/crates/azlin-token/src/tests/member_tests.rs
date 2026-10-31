//! A drive's devices one by one: a member removed from another device loses its families and
//! its credentials and leaves the list; the list and the device limit count only members with
//! a live family.

use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, T};
use crate::grant_tests::{keyed, plain, run, statement, wrote, Answers, KEY};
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
    // remembered by the nodes, and a Turso writer could delete it
    assert_eq!(a[0], json!("d_x"), "{revocation}");
    assert_eq!(a[2], json!(T), "every credential from now on: {revocation}");
    let r = azlin_proto::control::Revocation {
        drive: "d_x".into(),
        member: Some("laptop".into()),
        not_before: T,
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

/// ARCH27 K2-15: a device added by a device that a lockdown or a removal revoked after the add's
/// checks is not added - the new family is written only while the asking family is still live,
/// a check of the add's own transaction. Before, the add's write had no guard, and a device added
/// during a lockdown or a removal survived it.
#[test]
fn k2_15_a_device_added_by_a_device_revoked_meanwhile_is_not_added() {
    let mut a = with_members(owner_and_laptop());
    // the add's transaction finds the asking family revoked: the lockdown came first
    a.insert(
        0,
        (
            "from drive_tokens t join drives d on d.id = t.drive",
            vec![],
        ),
    );
    a.insert(0, ("select 1 as live from drive_tokens", vec![]));
    let body = json!({"member": "m_late"}).to_string();
    let req = keyed(call("POST", "/v1/drives/d_x/members", &body), KEY);
    let (r, probe) = run(a, None, req, T);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "credentials_revoked");
    let checked = probe.sent().iter().any(|s| {
        s["sql"]
            .as_str()
            .is_some_and(|q| q.contains("from drive_tokens t join drives d"))
    });
    assert!(checked, "the add is checked as it commits");
    assert!(!wrote(&probe, "insert into drive_tokens"), "no family made");
    assert!(!wrote(&probe, "insert into drive_members"));
}
