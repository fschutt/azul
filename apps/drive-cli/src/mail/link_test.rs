use std::path::Path;

use serde_json::{json, Value};

use super::*;
use crate::mail::test_storage::{InMemory, SPACE};

fn good() -> Value {
    InMemory::default().link(Path::new("/run/credentials/azlin-sync.service/drive-key"))
}

fn with(field: &str, value: Value) -> Result<MailLink, String> {
    let mut link = good();
    link[field] = value;
    MailLink::parse(link.to_string().as_bytes())
}

#[test]
fn the_link_names_the_storage_the_space_and_the_key() {
    let link = MailLink::parse(good().to_string().as_bytes()).unwrap();
    assert_eq!(link.storage.to_string(), good()["storage"].as_str().unwrap());
    assert_eq!((link.cluster.as_str(), link.space), ("eu1", SPACE));
    assert_eq!(link.key, Path::new("/run/credentials/azlin-sync.service/drive-key"));
}

#[test]
fn a_wrong_field_has_a_code_of_its_own() {
    for (field, value, code) in [
        ("version", json!(1), "link-bad:version"),
        ("version", json!(3), "link-bad:version"),
        ("version", json!("2"), "link-bad:json"),
        ("storage", json!("https://storage.example.org"), "link-bad:storage"),
        ("storage", json!(""), "link-bad:storage"),
        ("cluster", json!(""), "link-bad:cluster"),
        ("cluster", json!("EU 1"), "link-bad:cluster"),
        ("cluster", json!("e".repeat(33)), "link-bad:cluster"),
        ("space", json!("5"), "link-bad:space"),
        ("key", json!("drive-key"), "link-bad:key"),
        ("key", json!("/run/a\0b"), "link-bad:key"),
        // a field that this version does not know: somebody expects something of it
        ("bucket", json!("b"), "link-bad:json"),
    ] {
        assert_eq!(with(field, value.clone()), Err(code.to_string()), "{field} = {value}");
    }
}

/// The file of an older version has other fields. It is named as an older one, and not as damaged.
#[test]
fn the_link_of_a_bucket_is_an_older_version() {
    let old = json!({ "version": 1, "endpoint": "https://storage.example.org", "bucket": "b", "credentials_file": "/etc/azlin/key" });
    assert_eq!(MailLink::parse(old.to_string().as_bytes()), Err("link-bad:version".to_string()));
}

#[test]
fn a_file_that_is_too_long_or_no_json_is_not_read() {
    assert_eq!(MailLink::parse(&vec![b' '; MAX_FILE_BYTES + 1]), Err("link-bad:size".to_string()));
    for text in ["", "{", "[]", "{}"] {
        assert_eq!(MailLink::parse(text.as_bytes()), Err("link-bad:json".to_string()), "{text}");
    }
}
