//! The link file and the credentials file.

use std::fs;

use serde_json::json;

use crate::{link::DriveLink, testdir::TestDir};

fn base() -> serde_json::Value {
    json!({ "version": 1, "drive": "d_1", "endpoint": "https://storage.azlin.io", "region": "auto", "bucket": "d-1",
            "credentials": { "access_key_id": "AK", "secret_access_key": "SK" } })
}

fn parse(value: &serde_json::Value) -> Result<DriveLink, String> {
    DriveLink::parse(value.to_string().as_bytes())
}

#[test]
fn a_good_link_is_read_and_unknown_keys_are_ignored() {
    let mut value = base();
    value["drop"] = json!({ "suite": 5, "key_id": "x", "public": "y" });
    value["something_new"] = json!(true);
    let link = parse(&value).unwrap();
    assert_eq!(
        (link.bucket.as_str(), link.region.as_str(), link.path_style),
        ("d-1", "auto", true)
    );
}

#[test]
fn an_endpoint_must_be_https_or_this_computer() {
    for (endpoint, ok) in [
        ("https://s3.eu-central-1.amazonaws.com", true),
        ("http://127.0.0.1:9000", true),
        ("http://localhost:9000/base", true),
        ("http://[::1]:9000", true),
        ("http://storage.azlin.io", false),
        ("http://192.0.2.1", false),
        ("ftp://x.example", false),
        ("https://exa mple.org", false),
        ("", false),
    ] {
        let mut value = base();
        value["endpoint"] = json!(endpoint);
        assert_eq!(parse(&value).is_ok(), ok, "{endpoint}");
    }
}

#[test]
fn a_version_above_this_builds_is_refused_and_the_caps_hold() {
    let mut value = base();
    value["version"] = json!(2);
    assert_eq!(parse(&value).err().as_deref(), Some("link-bad:version"));
    value["version"] = json!(0);
    assert_eq!(parse(&value).err().as_deref(), Some("link-bad:version"));
    assert_eq!(
        DriveLink::parse(&vec![b' '; 2 * 1024 * 1024])
            .err()
            .as_deref(),
        Some("link-bad:size")
    );
    let mut value = base();
    value["credentials_file"] = json!("relative/path");
    assert_eq!(parse(&value).err().as_deref(), Some("link-bad:credentials"));
}

#[test]
fn a_link_says_the_folder_and_the_right_of_its_key() {
    let link = parse(&base()).unwrap();
    assert!(link.prefix.is_empty() && !link.only_adds());
    let mut value = base();
    value["rights"] = json!("wo");
    for prefix in ["", "backups/", "backups/web1/", "backups/web1", "Büro/a b/"] {
        value["prefix"] = json!(prefix);
        let link = parse(&value).unwrap();
        assert!(link.only_adds() && link.prefix == prefix, "{prefix}");
    }
    let long = "x".repeat(300);
    for prefix in ["/", "/etc/", "a//b/", "../", "a/../b/", "./", "a=b/", "a\\b/", "a\nb/", long.as_str()] {
        value["prefix"] = json!(prefix);
        assert_eq!(parse(&value).err().as_deref(), Some("link-bad:prefix"), "{prefix:?}");
    }
}

#[test]
fn credentials_come_from_the_file_when_there_is_one_and_never_show_in_debug() {
    let dir = TestDir::new("link");
    let path = dir.join("creds.json");
    fs::write(&path, json!({ "access_key_id": "FILEKEY", "secret_access_key": "FILESECRET", "session_token": "TOKEN", "expire": 2000 }).to_string()).unwrap();
    let mut value = base();
    value["credentials_file"] = json!(path.to_string_lossy());
    let link = parse(&value).unwrap();
    let (credentials, expire) = link.credentials(1000).unwrap();
    assert_eq!(
        (
            credentials.access_key_id.as_str(),
            credentials.session_token.as_deref(),
            expire
        ),
        ("FILEKEY", Some("TOKEN"), Some(2000))
    );
    assert_eq!(
        link.credentials(2000).err().as_deref(),
        Some("credentials-expired")
    );
    let shown = format!("{link:?} {credentials:?}");
    assert!(
        !shown.contains("FILESECRET") && !shown.contains("SK") && !shown.contains("TOKEN"),
        "{shown}"
    );
    fs::write(&path, "{}").unwrap();
    assert_eq!(
        link.credentials(1).err().as_deref(),
        Some("link-bad:credentials")
    );
    fs::write(
        &path,
        json!({ "access_key_id": "", "secret_access_key": "s" }).to_string(),
    )
    .unwrap();
    assert_eq!(
        link.credentials(1).err().as_deref(),
        Some("link-bad:credentials")
    );
    fs::write(&path, vec![b' '; 100_000]).unwrap();
    assert_eq!(
        link.credentials(1).err().as_deref(),
        Some("link-bad:credentials")
    );
}
