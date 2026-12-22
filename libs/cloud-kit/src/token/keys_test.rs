//! Keys for backup hosts: what is sent, what is taken for an answer, and the two files.

use azul_storage::{
    config::{DriveAuth, DriveEntry, DriveLocation},
    Method,
};
use zeroize::Zeroizing;

use super::*;
use crate::tests::{json as json_reply, Fake, Shared, TOKEN};

const MADE: &str = r#"{"access_key_id": "AZKTEST", "secret_access_key": "not-a-real-secret", "perms": "wo",
    "prefix": "backups/web1/", "expires_at": "2027-01-15T08:00:00Z"}"#;

fn entry(auth: DriveAuth) -> DriveEntry {
    DriveEntry {
        id: "azlin-1".to_string(),
        name: "Azlin Storage".to_string(),
        location: DriveLocation::S3 {
            endpoint: "https://s1.example.net".to_string(),
            region: "us-east-1".to_string(),
            bucket: "d-abc123".to_string(),
            path_style: true,
            auth,
        },
    }
}

fn azlin() -> DriveEntry {
    let auth = serde_json::from_value(json!({
        "type": "azlin", "drive_id": "d_abc123", "account_url": "https://pay.azlin.io",
    }));
    entry(auth.expect("an Azlin drive's sign-in"))
}

fn key() -> HostKey {
    HostKey {
        access_key_id: "AZKTESTTESTTESTTEST".to_string(),
        secret_access_key: Zeroizing::new("not-a-real-secret".to_string()),
        prefix: "backups/web1/".to_string(),
        expires: Some(1_800_000_000),
    }
}

#[test]
fn a_host_has_a_plain_name_and_a_folder_of_its_own() {
    for name in ["web1", "db.example.net", "A_b-3", " web1 "] {
        assert_eq!(
            host_folder(name),
            Some(format!("backups/{}/", name.trim())),
            "{name:?}"
        );
    }
    let long = "x".repeat(HOST_NAME_CHARS + 1);
    for name in [
        "",
        " ",
        ".",
        "..",
        ".git",
        "a/b",
        "a b",
        "ü",
        "a\\b",
        "a\nb",
        long.as_str(),
    ] {
        assert_eq!(host_folder(name), None, "{name:?}");
    }
}

#[test]
fn a_key_is_asked_for_with_its_folder_and_its_days() {
    let fake = Fake::new(|call, _| {
        assert_eq!(call.method, Method::Post);
        assert_eq!(call.url, format!("{TOKEN}/v1/drives/d_1/keys"));
        let body: Value = serde_json::from_slice(&call.body).unwrap();
        assert_eq!(
            body,
            json!({"perms": "wo", "prefix": "backups/web1/", "expires_days": 366})
        );
        Ok(json_reply(201, MADE))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let made = server
        .create_backup_key("d_1", "dt_f.1.x", "backups/web1/", 9_999)
        .unwrap();
    assert_eq!(
        (made.access_key_id.as_str(), made.prefix.as_str()),
        ("AZKTEST", "backups/web1/")
    );
    assert_eq!(made.expires, parse_iso8601("2027-01-15T08:00:00Z"));
    assert!(!format!("{made:?}").contains("not-a-real-secret"));
    assert_eq!(fake.calls().len(), 1);
}

/// A token server from before these keys ignores what it does not know: `wo` was refused there, and a
/// folder it did not read left the key with the whole drive. Such a key is taken back, not given out.
#[test]
fn a_key_that_can_do_more_is_taken_back_and_not_given_out() {
    for answer in [
        r#"{"access_key_id": "AZKTEST", "secret_access_key": "s", "perms": "rw", "expires_at": "2027-01-15T08:00:00Z"}"#,
        r#"{"access_key_id": "AZKTEST", "secret_access_key": "s", "perms": "wo", "prefix": null}"#,
        r#"{"access_key_id": "AZKTEST", "secret_access_key": "s", "perms": "wo", "prefix": "backups/"}"#,
    ] {
        let fake = Fake::new(move |_, n| {
            Ok(match n {
                0 => json_reply(201, answer),
                _ => json_reply(200, r#"{"revoked": "AZKTEST"}"#),
            })
        });
        let transport = Shared(fake.clone());
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        let refused = server.create_backup_key("d_1", "dt_f.1.x", "backups/web1/", 30);
        assert!(
            matches!(refused, Err(TokenError::Protocol(_))),
            "{answer}: {refused:?}"
        );
        let calls = fake.calls();
        assert_eq!(calls.len(), 2, "{answer}");
        assert_eq!(calls[1].method, Method::Delete);
        assert_eq!(calls[1].url, format!("{TOKEN}/v1/drives/d_1/keys/AZKTEST"));
    }
}

/// The key that signs the addresses of one link reads and does nothing else.
#[test]
fn a_link_gets_a_key_that_only_reads() {
    let good = r#"{"access_key_id": "AZKTEST", "secret_access_key": "s", "perms": "ro", "prefix": null, "expires_at": "2027-01-15T08:00:00Z"}"#;
    for (answer, given) in [
        (good.to_string(), true),
        (good.replace("\"ro\"", "\"rw\""), false),
        (good.replace("null", "\"backups/\""), false),
    ] {
        let fake = Fake::new(move |call, n| {
            Ok(match n {
                0 => {
                    let body: Value = serde_json::from_slice(&call.body).unwrap();
                    assert_eq!(body, json!({"perms": "ro", "prefix": null, "expires_days": 7}));
                    json_reply(201, &answer)
                }
                _ => json_reply(200, r#"{"revoked": "AZKTEST"}"#),
            })
        });
        let transport = Shared(fake.clone());
        let server = TokenServer::new(TOKEN, &transport).unwrap();
        let made = server.create_link_key("d_1", "dt_f.1.x", 7);
        assert_eq!(made.is_ok(), given, "{made:?}");
        assert_eq!(fake.calls().len(), if given { 1 } else { 2 }, "another key is taken back");
    }
}

#[test]
fn the_list_names_the_hosts_and_leaves_other_keys_alone() {
    let fake = Fake::new(|call, _| {
        assert_eq!(call.method, Method::Get);
        Ok(json_reply(
            200,
            r#"{"keys": [
                {"access_key_id": "AZKA", "perms": "wo", "prefix": "backups/web1/", "created_at": "2026-12-22T01:00:00Z", "expires_at": "2027-12-22T01:00:00Z"},
                {"access_key_id": "AZKB", "perms": "rw", "prefix": null, "created_at": "2026-12-22T01:00:00Z", "expires_at": "2027-12-22T01:00:00Z"},
                {"access_key_id": "AZKC", "perms": "wo", "prefix": "backups/", "created_at": "x", "expires_at": null},
                {"access_key_id": "AZKD", "perms": "wo", "prefix": "other/web1/"},
                {"perms": "wo", "prefix": "backups/nobody/"}
            ]}"#,
        ))
    });
    let transport = Shared(fake);
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let keys = server.drive_keys("d_1", "dt_f.1.x").unwrap();
    let hosts: Vec<_> = keys
        .iter()
        .map(|k| (k.access_key_id.as_str(), k.host()))
        .collect();
    assert_eq!(
        hosts,
        [
            ("AZKA", Some("web1")),
            ("AZKB", None),
            ("AZKC", None),
            ("AZKD", None)
        ]
    );
    assert_eq!(keys[0].expires, parse_iso8601("2027-12-22T01:00:00Z"));
    // a name in an answer is no path of ours
    assert!(server
        .remove_key("d_1", "dt_f.1.x", "../members/m")
        .is_err());
}

/// The sample `azctl key create --backup-host` holds its own files to (azul-apps,
/// `iso/crates/azctl/src/ctl/backup_host_tests.rs`), letter for letter.
#[test]
fn the_two_files_are_the_written_sample() {
    let files = host_files(&azlin(), &key()).expect("a bucket");
    assert_eq!(
        files.link,
        r#"{
  "version": 1,
  "drive": "d_abc123",
  "endpoint": "https://s1.example.net",
  "region": "us-east-1",
  "bucket": "d-abc123",
  "path_style": true,
  "prefix": "backups/web1/",
  "rights": "wo"
}
"#
    );
    assert_eq!(
        files.credentials.as_str(),
        r#"{
  "access_key_id": "AZKTESTTESTTESTTEST",
  "secret_access_key": "not-a-real-secret",
  "expire": 1800000000
}
"#
    );
    assert!(!format!("{files:?}").contains("not-a-real-secret"));
}

#[test]
fn another_provider_s_drive_has_files_and_a_policy_and_a_folder_has_neither() {
    let mut foreign = key();
    foreign.expires = None;
    let files = host_files(&entry(DriveAuth::Keyring), &foreign).expect("a bucket");
    let link: Value = serde_json::from_str(&files.link).unwrap();
    assert_eq!(
        (&link["drive"], &link["rights"]),
        (&json!(""), &json!("wo"))
    );
    let credentials: Value = serde_json::from_str(&files.credentials).unwrap();
    assert!(credentials.get("expire").is_none());

    let policy: Value = serde_json::from_str(&provider_policy("shop", "backups/web1/")).unwrap();
    let rule = &policy["Statement"][0];
    assert_eq!(rule["Resource"], "arn:aws:s3:::shop/backups/web1/*");
    let actions = rule["Action"].to_string();
    for no in ["Get", "Delete", "*", "ListBucket"] {
        assert!(!actions.contains(no), "{no}: {actions}");
    }

    let folder = DriveEntry {
        location: DriveLocation::Local {
            root: "/x".to_string(),
        },
        ..entry(DriveAuth::Keyring)
    };
    assert!(host_files(&folder, &key()).is_none());
}
