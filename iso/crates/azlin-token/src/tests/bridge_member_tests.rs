//! The Azlin Bridge of a device on Turso's SQL: its name says whose it is, it goes with its device, and it leaves by itself.

use serde_json::json;

use super::{ask, KEY, T};
use crate::drives::pending_tests::{body_of, call};
use crate::grant_tests::keyed;
use crate::races_sqlite_tests::paid_drive;
use crate::sqlite_db::Sqlite;
use crate::{Request, Service};

const KEYS: [&str; 4] =
    ["AQEBAQEBAQEBAQEBAQEBAQ", "AgICAgICAgICAgICAgICAg", "AwMDAwMDAwMDAwMDAwMDAw", "BAQEBAQEBAQEBAQEBAQEBA"];

/// `req` of the device whose drive token is `token`.
fn by(token: &str, mut req: Request) -> Request {
    req.headers = vec![("authorization".into(), format!("Bearer {token}"))];
    req
}

/// A bridge of the device whose token is `token` (`None`: the owner's): its name and its token.
fn bridge(svc: &Service<Sqlite>, token: Option<&str>, key: &str) -> (String, String) {
    let asked = call("POST", "/v1/drives/d_x/members", r#"{"kind": "bridge"}"#);
    let asked = match token {
        Some(token) => by(token, asked),
        None => asked,
    };
    let r = ask(svc, keyed(asked, key), T);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    (body["member"].as_str().unwrap().to_string(), body["drive_token"].as_str().unwrap().to_string())
}

fn delete(member: &str) -> Request {
    call("DELETE", &format!("/v1/drives/d_x/members/{member}"), "")
}

/// Whether `token` opens the drive: the answer to a look at it.
fn look(svc: &Service<Sqlite>, token: &str) -> (u16, String) {
    let r = ask(svc, by(token, call("GET", "/v1/drives/d_x", "")), T + 5);
    (r.status, body_of(&r)["error"].as_str().unwrap_or_default().to_string())
}

#[test]
fn a_bridge_is_named_after_its_device_and_nobody_names_one_himself() {
    let (svc, _db) = paid_drive();
    let (name, token) = bridge(&svc, None, KEYS[0]);
    assert!(name.starts_with("bridge-") && name.ends_with("-owner"), "{name}");
    assert_eq!(look(&svc, &token).0, 200);
    let list = body_of(&ask(&svc, call("GET", "/v1/drives/d_x", ""), T));
    let shown = list["members"].as_array().unwrap().iter().find(|m| m["member"] == json!(name)).cloned().unwrap();
    assert_eq!(shown["bridge_of"], "owner", "{list}");
    for body in [
        r#"{"member": "bridge-aaaaaaaa-owner"}"#,
        r#"{"kind": "bridge", "member": "laptop"}"#,
        r#"{"kind": "phone"}"#,
    ] {
        let r = ask(&svc, keyed(call("POST", "/v1/drives/d_x/members", body), KEYS[1]), T);
        assert_eq!(r.status, 400, "{body}: {}", body_of(&r));
    }
    // A bridge adds nobody, no other bridge either.
    for body in ["{}", r#"{"kind": "bridge"}"#] {
        let r = ask(&svc, keyed(by(&token, call("POST", "/v1/drives/d_x/members", body)), KEYS[2]), T);
        assert_eq!((r.status, body_of(&r)["error"].as_str().unwrap_or_default()), (403, "bridge_changes_none"));
    }
}

#[test]
fn a_device_that_is_taken_out_takes_its_bridges_with_it() {
    let (svc, db) = paid_drive();
    let r = ask(&svc, keyed(call("POST", "/v1/drives/d_x/members", r#"{"member": "laptop"}"#), KEYS[0]), T);
    let laptop = body_of(&r)["drive_token"].as_str().unwrap().to_string();
    let (its, its_token) = bridge(&svc, Some(&laptop), KEYS[1]);
    let (other, other_token) = bridge(&svc, None, KEYS[2]);
    let gone = || keyed(delete("laptop"), KEY);
    let r = ask(&svc, gone(), T + 1);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["bridges"], json!([its]), "{body}");
    assert_eq!(look(&svc, &its_token), (401, String::from("credentials_revoked")));
    assert_eq!(look(&svc, &other_token).0, 200, "the bridge of another device goes on: {other}");
    assert_eq!(db.count("from drive_members where removed_at is not null"), 2);
    assert_eq!(db.count(&format!("from revocations where member = '{its}'")), 1, "its credentials are cut off too");
    assert_eq!(db.count("from lockdown_log where action = 'remove_member'"), 2);
    // Asked again, the answer names the same.
    let again = ask(&svc, gone(), T + 2);
    assert_eq!((again.status, body_of(&again)), (200, body));
}

/// The device lost its session in another way than by a removal, or the bridge came in while the device went.
#[test]
fn a_bridge_opens_nothing_without_its_device() {
    let (svc, db) = paid_drive();
    let r = ask(&svc, keyed(call("POST", "/v1/drives/d_x/members", r#"{"member": "laptop"}"#), KEYS[0]), T);
    let laptop = body_of(&r)["drive_token"].as_str().unwrap().to_string();
    let (_, its_token) = bridge(&svc, Some(&laptop), KEYS[1]);
    assert_eq!(look(&svc, &its_token).0, 200);
    db.exec("update drive_members set removed_at = 1 where member = 'laptop'");
    assert_eq!(look(&svc, &its_token), (401, String::from("credentials_revoked")));
    let r = ask(&svc, keyed(by(&its_token, call("POST", "/v1/drives/d_x/credentials", "{}")), KEYS[3]), T + 5);
    assert_eq!(r.status, 401, "no new credentials either: {}", body_of(&r));
}

/// A bridge's session is in a program that other programs talk to: it opens the files, and decides nothing.
#[test]
fn a_bridge_changes_nothing_about_who_opens_the_drive() {
    let (svc, db) = paid_drive();
    let r = ask(&svc, keyed(call("POST", "/v1/drives/d_x/members", r#"{"member": "laptop"}"#), KEYS[0]), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let (other, _) = bridge(&svc, None, KEYS[1]);
    let (_, token) = bridge(&svc, None, KEYS[2]);
    let post = |path: &str| call("POST", &format!("/v1/drives/d_x/{path}"), "{}");
    for (at, req) in [
        delete("laptop"),
        delete("owner"),
        delete(&other),
        post("keys"),
        call("DELETE", "/v1/drives/d_x/keys/k_1", ""),
        post("lockdown"),
        post("restore"),
        post("device_keys"),
        post("shares"),
        post("recovery_keys"),
    ]
    .into_iter()
    .enumerate()
    {
        let of = format!("{} {}", req.method, req.path);
        let r = ask(&svc, keyed(by(&token, req), KEYS[3]), T + 1 + i64::try_from(at).unwrap());
        assert_eq!((r.status, body_of(&r)["error"].as_str().unwrap_or_default()), (403, "bridge_changes_none"), "{of}");
    }
    assert_eq!(db.count("from drive_members where removed_at is not null"), 0);
}

#[test]
fn a_bridge_leaves_by_itself_and_a_device_does_not() {
    let (svc, _db) = paid_drive();
    let (name, token) = bridge(&svc, None, KEYS[0]);
    let r = ask(&svc, keyed(by(&token, delete(&name)), KEYS[1]), T + 1);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // Its answer was lost: the session says that it has ended.
    let r = ask(&svc, keyed(by(&token, delete(&name)), KEYS[1]), T + 2);
    assert_eq!((r.status, body_of(&r)["error"].as_str().unwrap_or_default()), (401, "credentials_revoked"));
    let r = ask(&svc, keyed(delete("owner"), KEYS[2]), T + 3);
    assert_eq!((r.status, body_of(&r)["error"].as_str().unwrap_or_default()), (409, "own_member"));
}
