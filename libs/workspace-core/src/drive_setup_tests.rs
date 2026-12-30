use super::*;
use crate::server_orders::drive::{Base64, Cluster, Number, Root, StorageText};

fn copy() -> Drive {
    Drive {
        storage: StorageText::try_from("azlin://203.0.113.7:12611/ab?map=cd".to_string()).unwrap(),
        cluster: Cluster::try_from("eu1".to_string()).unwrap(),
        root: Root::try_from("cd".repeat(48)).unwrap(),
        space: Number::try_from("2".repeat(32)).unwrap(),
        request: Number::try_from("0123456789abcdef0123456789abcdef".to_string()).unwrap(),
        seal_to: Base64::try_from("QUJD".to_string()).unwrap(),
    }
}

fn complete() -> DriveSetup {
    DriveSetup { copy: Some(copy()), ..DriveSetup::default() }
}

#[test]
fn a_complete_setup_says_where_the_copies_go() {
    assert_eq!(complete().drive(), Ok(copy()));
    assert_eq!(DriveSetup { bucket: "mail-drops".to_string(), ..DriveSetup::default() }.drive().expect_err("no line").key, "azworkspace-drive-needs-line");
}

#[test]
fn the_address_of_the_storage_is_https_whatever_the_user_typed() {
    assert_eq!(endpoint_of("storage.example.org").as_deref(), Ok("https://storage.example.org"));
    assert_eq!(endpoint_of(" https://storage.example.org/ ").as_deref(), Ok("https://storage.example.org"));
    assert_eq!(endpoint_of("storage.example.org:9000").as_deref(), Ok("https://storage.example.org:9000"));
    assert!(endpoint_of("http://storage.example.org").is_err(), "no plain http");
    assert!(endpoint_of("ftp://storage.example.org").is_err());
    assert!(endpoint_of("https://").is_err());
    assert_eq!(endpoint_of("  ").expect_err("none").key, "azworkspace-drive-needs-storage");
}

#[test]
fn a_setup_knows_when_it_is_empty_and_when_it_is_complete() {
    assert!(DriveSetup::default().is_empty() && !DriveSetup::default().is_complete());
    let setup = complete();
    assert!(setup.is_complete() && !setup.is_empty());
    assert_eq!(setup.request_short().as_deref(), Some("01234567"));
    let before = DriveSetup { bucket: "mail-drops".to_string(), region: "auto".to_string(), ..DriveSetup::default() };
    assert!(!before.is_empty() && !before.is_complete(), "a drive in a bucket is not where the copies go");
    assert_eq!(DriveSetup::default().request_short(), None);
}

#[test]
fn the_setup_is_saved_and_read_back() {
    let setup = complete();
    let text = serde_json::to_string(&setup).expect("saved");
    assert_eq!(serde_json::from_str::<DriveSetup>(&text).expect("read"), setup);
    assert_eq!(serde_json::from_str::<DriveSetup>(r#"{"folder":""}"#).expect("nothing"), DriveSetup::default());
}

const CHECKED_IN: &str = include_str!("../../deliver/server-binaries.json");

#[test]
fn the_pinned_list_of_the_repository_is_read_for_both_cpus() {
    let list = program_list(CHECKED_IN).expect("the list");
    let targets: Vec<&str> = list.iter().map(|b| b.target.as_str()).collect();
    assert_eq!(targets, ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]);
    assert!(list.iter().all(|b| b.name == "azdrive" && b.local_path.is_none() && b.url.starts_with("https://")));
}

#[test]
fn a_list_of_a_local_build_or_a_bad_entry_is_refused() {
    let unpublished = CHECKED_IN.replace("\"published\": true", "\"published\": false");
    assert_eq!(program_list(&unpublished).expect_err("unpublished").key, "azworkspace-drive-list-unpublished");
    // the hash that is cut is the first of the checked-in list, whichever build the list is of
    let first = program_list(CHECKED_IN).expect("the list").remove(0).sha256;
    let short_hash = CHECKED_IN.replace(first.as_str(), &first[..8]);
    assert_eq!(program_list(&short_hash).expect_err("bad").key, "azworkspace-deliver-binary-bad");
    assert_eq!(program_list("not json").expect_err("bad").key, "azworkspace-drive-list-bad");
    assert_eq!(program_list(&" ".repeat(MAX_LIST_BYTES + 1)).expect_err("big").key, "azworkspace-drive-list-bad");
}
