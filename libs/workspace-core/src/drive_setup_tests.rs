use super::*;

const KEY_ID: &str = "0123456789abcdef0123456789abcdef";
const PUBLIC: &str = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=";

fn record() -> String {
    format!(r#"{{"suite":5,"key_id":"{KEY_ID}","public":"{PUBLIC}"}}"#)
}

fn storage() -> StorageAnswer {
    StorageAnswer { skipped: false, server: "storage.example.org".to_string(), drive: "team-drive".to_string() }
}

fn complete() -> DriveSetup {
    DriveSetup { bucket: "mail-drops".to_string(), region: "auto".to_string(), drop: parse_drop_key(&record(), "", &Limits::default()).ok(), folder: String::new(), upload: None, mail_told: String::new() }
}

#[test]
fn a_record_and_the_text_of_the_drop_file_both_give_the_key() {
    let limits = Limits::default();
    let key = parse_drop_key(&record(), "d_1234", &limits).expect("the record");
    assert_eq!((key.suite, key.key_id.as_str(), key.public.as_str()), (5, KEY_ID, PUBLIC));
    let file = format!(r#"{{"version":1,"drive":"team-drive","drop":{}}}"#, record());
    assert_eq!(parse_drop_key(&file, " team-drive ", &limits).expect("the file"), key);
    // the record of another drive: nobody of this one could open the copies
    assert_eq!(parse_drop_key(&file, "d_1234", &limits).unwrap_err().get("why"), Some("other-drive"));
    assert_eq!(parse_drop_key(&format!("\n  {}  \n", record()), "d_1234", &limits).expect("with blanks"), key);
}

#[test]
fn a_text_that_is_no_drop_key_is_refused_with_its_reason() {
    let limits = Limits::default();
    let why = |text: &str| parse_drop_key(text, "d_1234", &limits).expect_err("refused").args.iter().find(|(name, _)| name == "why").map(|(_, value)| value.clone());
    assert_eq!(why("   "), Some("empty".to_string()));
    assert_eq!(why("hello"), Some("not-json".to_string()));
    assert_eq!(why(r#"{"suite":5}"#), Some("no-key".to_string()));
    assert_eq!(why(&"x".repeat(MAX_DROP_TEXT_BYTES + 1)), Some("too-big".to_string()));
}

#[test]
fn a_key_with_a_wrong_id_or_a_public_part_that_is_no_base64_is_refused_with_its_field() {
    let limits = Limits::default();
    let field = |text: String| parse_drop_key(&text, "d_1234", &limits).expect_err("refused").args.iter().find(|(name, _)| name == "field").map(|(_, value)| value.clone());
    assert_eq!(field(format!(r#"{{"suite":5,"key_id":"abc","public":"{PUBLIC}"}}"#)), Some("drop.key_id".to_string()));
    assert_eq!(field(format!(r#"{{"suite":5,"key_id":"{KEY_ID}","public":"not base64 !"}}"#)), Some("drop.public".to_string()));
}

#[test]
fn the_files_of_a_complete_setup_are_the_ones_the_steps_write() {
    let limits = Limits::default();
    let (link, drop) = complete().files(&storage(), &limits).expect("the files");
    assert_eq!((link.drive.as_str(), link.endpoint.as_str(), link.region.as_str(), link.bucket.as_str()), ("team-drive", "https://storage.example.org", "auto", "mail-drops"));
    assert_eq!(drop.drive, "team-drive");
    assert!(link.text(&limits).is_ok() && drop.text(&limits).is_ok());
}

#[test]
fn what_is_missing_is_named_before_anything_is_written() {
    let limits = Limits::default();
    let key = |setup: &DriveSetup, storage: &StorageAnswer| setup.files(storage, &limits).expect_err("refused").key;
    assert_eq!(key(&complete(), &StorageAnswer::default()), "azworkspace-drive-needs-storage");
    assert_eq!(key(&complete(), &StorageAnswer { skipped: true, ..storage() }), "azworkspace-drive-needs-storage");
    assert_eq!(key(&complete(), &StorageAnswer { server: String::new(), ..storage() }), "azworkspace-drive-needs-storage");
    assert_eq!(key(&DriveSetup { drop: None, ..complete() }, &storage()), "azworkspace-drive-needs-key");
    let bad_bucket = DriveSetup { bucket: "no spaces here".to_string(), ..complete() }.files(&storage(), &limits).expect_err("refused");
    assert_eq!((bad_bucket.key.as_str(), bad_bucket.args.iter().any(|(_, v)| v == "bucket")), ("azworkspace-drive-link-bad", true));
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
    assert_eq!(setup.key_short().as_deref(), Some("01234567"));
    assert!(!DriveSetup { region: String::new(), ..complete() }.is_complete());
    assert_eq!(DriveSetup::default().key_short(), None);
}

#[test]
fn the_setup_is_saved_and_read_back_and_an_old_file_without_it_is_empty() {
    let setup = complete();
    let text = serde_json::to_string(&setup).expect("saved");
    assert_eq!(serde_json::from_str::<DriveSetup>(&text).expect("read"), setup);
    assert_eq!(serde_json::from_str::<DriveSetup>(r#"{"bucket":"","region":""}"#).expect("old"), DriveSetup::default());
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
