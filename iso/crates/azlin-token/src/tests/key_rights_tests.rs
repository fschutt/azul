//! The rights of a drive's long-lived keys on Turso's SQL (`tests/sqlite_db.rs`): what a body asks
//! for is what the row says and the master signed, a wrong one makes nothing, and the list shows
//! every key that works and no secret.

use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, T};
use crate::races_sqlite_tests::{master, one, paid_drive};
use crate::sqlite_db::Sqlite;
use crate::tests::ready;
use azlin_proto::creds::KeyRights;
use azlin_proto::master::{evaluate, AccessKeyFields, Pin, DEFAULT_OVERLAP_SECS};

const DAY: i64 = 86_400;

fn ask(svc: &crate::Service<Sqlite>, body: J) -> crate::Response {
    ready(svc.handle(call("POST", "/v1/drives/d_x/keys", &body.to_string()), T))
}

fn list(svc: &crate::Service<Sqlite>, at: i64) -> crate::Response {
    ready(svc.handle(call("GET", "/v1/drives/d_x/keys", ""), at))
}

/// What each body makes: the row's text, which is what the nodes read and the master signs.
#[test]
fn a_key_gets_the_rights_it_was_asked_with_and_they_are_signed() {
    for (body, text) in [
        (json!({}), "rw"),
        (json!({"perms": "rw"}), "rw"),
        (json!({"perms": "r"}), "ro"),
        (json!({"perms": "ro", "prefix": "docs"}), "ro:docs/"),
        (json!({"perms": "wo"}), "wo:backups/"),
        // `w` writes and nothing more: it was `rw`, which reads and deletes
        (json!({"perms": "w"}), "wo:backups/"),
        (json!({"perms": "wo", "prefix": null}), "wo:backups/"),
        (
            json!({"perms": "wo", "prefix": "backups/web1/"}),
            "wo:backups/web1/",
        ),
    ] {
        let (svc, db) = paid_drive();
        let r = ask(&svc, body.clone());
        let out = body_of(&r);
        assert_eq!(r.status, 201, "{body}: {out}");
        assert_eq!(
            one(&db, "select perms from access_keys").as_deref(),
            Some(text),
            "{body}"
        );
        let rights = KeyRights::parse(text).expect("a right the nodes read");
        assert_eq!(out["perms"], rights.perms.as_str(), "{body}");
        assert_eq!(out["prefix"], json!(rights.prefix), "{body}");
        // signed as it stands, and as nothing else
        let col = |c: &str| one(&db, &format!("select {c} from access_keys")).expect("a value");
        let (id, sealed, sig) = (col("id"), col("secret_sealed"), col("sig"));
        let row = |perms: &'static str| (id.clone(), sealed.clone(), perms);
        let trust = evaluate(
            &[Pin {
                gen: 0,
                pubkey: master().public_b64(),
                activated_at: 0,
            }],
            &[],
            &[],
        );
        let holds = |(id, sealed, perms): (String, String, &str)| {
            let fields = AccessKeyFields {
                id: &id,
                bucket: "d-x",
                perms,
                created_at: T,
                expires_at: T + 365 * DAY,
                secret_sealed: &sealed,
            };
            let overlap = DEFAULT_OVERLAP_SECS.to_i64();
            trust
                .check_access_key(&fields, Some(&sig), T, overlap)
                .is_ok()
        };
        for other in ["rw", "ro", "ro:docs/", "wo:backups/", "wo:backups/web1/"] {
            assert_eq!(holds(row(other)), other == text, "{body}: {other}");
        }
    }
}

#[test]
fn a_wrong_right_or_folder_makes_no_key() {
    let (svc, db) = paid_drive();
    for body in [
        json!({"perms": "admin"}),
        json!({"perms": "wo:backups/"}),
        json!({"perms": 7}),
        json!({"perms": "wo", "prefix": 7}),
        json!({"perms": "wo", "prefix": "/etc"}),
        json!({"perms": "wo", "prefix": "a/../b"}),
        json!({"perms": "wo", "prefix": ".azlin/meta/"}),
        json!({"perms": "wo", "prefix": "data/"}),
        json!({"perms": "ro", "prefix": "a\nb"}),
        json!({"perms": "ro", "prefix": "x".repeat(400)}),
    ] {
        let r = ask(&svc, body.clone());
        let out = body_of(&r);
        assert_eq!(
            (r.status, &out["error"]),
            (400, &json!("bad_request")),
            "{body}: {out}"
        );
    }
    assert_eq!(db.count("from access_keys"), 0);
}

/// A drive whose paid time is over takes no new data: a key that only adds is one that writes.
#[test]
fn a_read_only_drive_gets_no_key_that_adds() {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    crate::sqlite_db::seed_drive(&db, "read_only", T - 60 * DAY, T);
    let r = ask(&svc, json!({"perms": "wo"}));
    assert_eq!(
        (r.status, &body_of(&r)["error"]),
        (403, &json!("read_only_unpaid"))
    );
    assert_eq!(db.count("from access_keys"), 0);
}

#[test]
fn the_list_shows_the_keys_that_work_and_no_secret() {
    let (svc, db) = paid_drive();
    assert_eq!(body_of(&list(&svc, T)), json!({"keys": []}));
    let web1 = body_of(&ask(
        &svc,
        json!({"perms": "wo", "prefix": "backups/web1", "expires_days": 30}),
    ));
    let web2 = body_of(&ask(&svc, json!({"perms": "wo", "prefix": "backups/web2"})));
    let secret = web1["secret_access_key"]
        .as_str()
        .expect("shown once")
        .to_string();
    // another drive's key, and a row no build of ours wrote
    db.exec(&format!(
        "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AKODD', 'd-x', 's', 'everything', {T}, {})",
        T + DAY
    ));
    let r = list(&svc, T + 1);
    let out = body_of(&r);
    let ids = |v: &J| -> Vec<String> {
        let keys = v["keys"].as_array().cloned().unwrap_or_default();
        let mut ids: Vec<String> = keys
            .iter()
            .filter_map(|k| k["access_key_id"].as_str().map(String::from))
            .collect();
        ids.sort();
        ids
    };
    let id = |v: &J| v["access_key_id"].as_str().unwrap_or("").to_string();
    let mut both = vec![id(&web1), id(&web2)];
    both.sort();
    assert_eq!((r.status, ids(&out)), (200, both), "{out}");
    let sealed = one(
        &db,
        "select secret_sealed from access_keys where perms like 'wo%' limit 1",
    );
    let shown = out.to_string();
    assert!(
        !shown.contains(&secret) && !shown.contains(&sealed.expect("sealed")),
        "{shown}"
    );
    assert!(!shown.contains("secret"), "{shown}");
    let first = out["keys"]
        .as_array()
        .and_then(|k| {
            k.iter()
                .find(|k| k["access_key_id"] == web1["access_key_id"])
        })
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        (&first["perms"], &first["prefix"]),
        (&json!("wo"), &json!("backups/web1/"))
    );
    assert_eq!(first["expires_at"], web1["expires_at"]);
    // past the first one's 30 days it is gone from the list, and a revoked one at once
    assert_eq!(ids(&body_of(&list(&svc, T + 31 * DAY))), [id(&web2)]);
    let path = format!("/v1/drives/d_x/keys/{}", id(&web2));
    let r = ready(svc.handle(call("DELETE", &path, ""), T + 2));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(ids(&body_of(&list(&svc, T + 3))), [id(&web1)]);
}

#[test]
fn the_list_is_the_drive_s_devices_alone() {
    let (svc, _db) = paid_drive();
    let mut stranger = call("GET", "/v1/drives/d_x/keys", "");
    stranger
        .headers
        .retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
    let r = ready(svc.handle(stranger, T));
    assert_eq!(r.status, 401, "{}", body_of(&r));
}
