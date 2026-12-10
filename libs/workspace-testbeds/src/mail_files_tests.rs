//! The files the app writes for the two sides of the program on the server, read with the
//! program's own types. The core crate does not depend on `azlin-deliver` or `azdrive`; a field
//! that drifts between the writer and the reader fails here, and not on a customer's server.

use std::{fs, path::PathBuf};

use azdrive_cli::link::DriveLink as AzdriveLink;
use azlin_deliver::{dropfile::load_drop, rules::Rules as DeliverRules};
use azlin_drop::{DropPublic, DropPublicRecord, DropSecret, OsEntropy};
use azworkspace_core::{
    limits::Limits,
    server_files::{credentials_script, deliver_script, Backlog, DriveCredentials, DriveLink, DropFile, DropKey, MailboxRule, Rules, ServerBinary, CREDENTIALS_FILE},
    stalwart_plan::{Mode, Secret},
};

fn drop_public() -> DropPublic {
    let (_secret, public): (DropSecret, DropPublic) = DropSecret::generate(&mut OsEntropy).unwrap();
    public
}

fn drive_link() -> DriveLink {
    DriveLink::new("d_1234", "https://s3.example.org", "auto", "azlin-team")
}

fn drop_file(public: &DropPublic) -> DropFile {
    let record = DropPublicRecord::of(public);
    DropFile::new("d_1234", DropKey { suite: record.suite, key_id: record.key_id, public: record.public })
}

#[test]
fn the_rules_the_app_writes_are_read_by_azlin_deliver_with_no_note_and_no_drift() {
    let mut first = MailboxRule::new("anna@example.org");
    first.backlog = Backlog::Copy;
    let mut second = MailboxRule::new("ben@example.org");
    second.delete_after_sync = true;
    second.delay_seconds = 3 * 24 * 3600;
    second.backlog = Backlog::CopyDelete;
    let mut third = MailboxRule::new("cora@example.org");
    third.delete_after_sync = false;
    let rules = Rules { mailboxes: vec![first, second, third], ..Rules::default() };

    let text = rules.text(&Limits::default()).unwrap();
    let loaded = DeliverRules::parse(text.as_bytes()).unwrap();
    assert!(loaded.notes.is_empty(), "{:?}", loaded.notes);
    assert!(loaded.drift.is_empty(), "{:?}", loaded.drift);
    let read = &loaded.rules;
    assert_eq!(read.mailboxes.len(), 3);
    assert_eq!(read.jmap, rules.jmap);
    assert_eq!(read.poll_seconds, rules.poll_seconds);
    assert_eq!(read.spool_max_bytes, rules.spool_max_bytes);
    assert_eq!(read.min_free_bytes, rules.min_free_bytes);
    assert_eq!(read.max_message_bytes, rules.max_message_bytes);
    for (ours, theirs) in rules.mailboxes.iter().zip(&read.mailboxes) {
        assert_eq!(ours.address, theirs.address);
        assert_eq!(ours.login, theirs.login);
        assert_eq!(ours.password_file, theirs.password_file);
        assert_eq!(ours.delete_after_sync, theirs.delete_after_sync);
        assert_eq!(ours.delay_seconds, theirs.delay_seconds);
        // the same word on the wire for the same choice
        assert_eq!(serde_json::to_value(ours.backlog).unwrap(), serde_json::to_value(theirs.backlog).unwrap(), "{}", ours.address);
    }
}

#[test]
fn every_backlog_choice_has_the_same_name_on_both_sides() {
    for (ours, name) in [(Backlog::Undecided, "undecided"), (Backlog::Copy, "copy"), (Backlog::CopyDelete, "copy_delete")] {
        assert_eq!(serde_json::to_value(ours).unwrap(), serde_json::json!(name));
        let theirs: azlin_deliver::rules::Backlog = serde_json::from_value(serde_json::json!(name)).unwrap();
        assert_eq!(serde_json::to_value(theirs).unwrap(), serde_json::json!(name));
    }
}

#[test]
fn a_rule_file_with_no_mailbox_is_read_too() {
    let text = Rules::default().text(&Limits::default()).unwrap();
    let loaded = DeliverRules::parse(text.as_bytes()).unwrap();
    assert!(loaded.rules.mailboxes.is_empty());
    assert!(loaded.notes.is_empty(), "{:?}", loaded.notes);
}

#[test]
fn the_two_files_of_the_drive_are_each_read_by_their_own_side_of_the_program() {
    let public = drop_public();
    let link = drive_link();
    let link_text = link.text(&Limits::default()).unwrap();
    let drop_text = drop_file(&public).text(&Limits::default()).unwrap();

    // azdrive deliver reads the drop key out of drop.json and finds the key the app wrote
    let key = load_drop(drop_text.as_bytes()).unwrap();
    assert_eq!(key.key_id_hex(), public.key_id_hex());
    assert_eq!(key.suite(), public.suite());

    // azdrive sync reads the rest out of drive.json
    let theirs = AzdriveLink::parse(link_text.as_bytes()).unwrap();
    assert_eq!(theirs.endpoint, link.endpoint);
    assert_eq!(theirs.bucket, link.bucket);
    assert_eq!(theirs.region, link.region);
    assert_eq!(theirs.drive, link.drive);
    assert_eq!(theirs.path_style, link.path_style);
    assert_eq!(theirs.credentials_file.as_deref(), Some(CREDENTIALS_FILE));
    assert!(theirs.credentials.is_none(), "the file the app writes holds no secret");

    // each side is given only its own file: drive.json has no drop key, drop.json has no endpoint
    assert!(!link_text.contains("key_id") && !link_text.contains("\"drop\""), "{link_text}");
    assert!(!drop_text.contains("endpoint") && !drop_text.contains("bucket") && !drop_text.contains("credentials"), "{drop_text}");
    // a drive.json is no drop file and a drop.json is no drive link
    let refused = load_drop(link_text.as_bytes()).err().unwrap_or_default();
    assert!(refused.starts_with("drop-file-bad"), "{refused}");
    assert!(AzdriveLink::parse(drop_text.as_bytes()).is_err());
}

#[test]
fn after_a_change_of_the_drive_key_only_the_drop_file_changes_and_both_sides_still_read_theirs() {
    let old = drop_public();
    let new = drop_public();
    assert_ne!(old.key_id_hex(), new.key_id_hex());
    let limits = Limits::default();
    let old_text = drop_file(&old).text(&limits).unwrap();
    let new_text = drop_file(&new).text(&limits).unwrap();
    assert_ne!(old_text, new_text, "a look at the Drive step sees the file differ");
    assert_eq!(load_drop(new_text.as_bytes()).unwrap().key_id_hex(), new.key_id_hex());
    // drive.json does not name the key, so the sync side's file is the same before and after
    assert_eq!(drive_link().text(&limits).unwrap(), drive_link().text(&limits).unwrap());
    assert!(AzdriveLink::parse(drive_link().text(&limits).unwrap().as_bytes()).is_ok());
    // the check script of the step carries the text it compares with
    let script = azworkspace_core::server_files::drive_script(&drive_link(), &drop_file(&new), None, 1_800_000_000, Mode::Check, &limits).unwrap();
    assert!(script.script.contains(&new.key_id_hex()));
    assert!(!script.script.contains(&old.key_id_hex()));
}

/// The text a script writes to the credential file: between the heredoc lines.
fn heredoc_text(script: &str, marker: &str) -> String {
    let start = script.find(&format!("<<'{marker}'\n")).unwrap() + marker.len() + 5;
    let rest = &script[start..];
    rest[..rest.find(&format!("\n{marker}\n")).unwrap() + 1].to_string()
}

fn temp_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("azworkspace-testbeds-{}-{name}", std::process::id()))
}

#[test]
fn the_credential_file_is_read_by_azdrive_with_its_expiry_and_a_late_clock_is_refused() {
    let credentials = DriveCredentials {
        access_key_id: Secret::new("AKIAEXAMPLE"),
        secret_access_key: Secret::new("secret-example"),
        session_token: Some(Secret::new("token-example")),
        expires: 1_900_000_000,
    };
    let script = credentials_script(&credentials).unwrap();
    let text = heredoc_text(&script.script, "AZLIN_DRIVE_CREDENTIALS");
    // the shown text has no secret in it
    assert!(!script.shown.contains("secret-example") && !script.shown.contains("AKIAEXAMPLE"));

    let path = temp_file("credentials.json");
    fs::write(&path, &text).unwrap();
    let drive = drive_link().text(&Limits::default()).unwrap();
    let mut theirs = AzdriveLink::parse(drive.as_bytes()).unwrap();
    theirs.credentials_file = Some(path.to_string_lossy().into_owned());

    let (read, expire) = theirs.credentials(1_800_000_000).unwrap();
    assert_eq!(expire, Some(1_900_000_000), "azdrive must see the expiry the app wrote");
    assert_eq!(read.access_key_id, "AKIAEXAMPLE");
    assert_eq!(theirs.credentials(1_900_000_001).unwrap_err(), "credentials-expired");
    let _ = fs::remove_file(&path);
}

#[test]
fn the_server_binaries_the_program_lists_are_read_by_the_app_and_installable_once_published() {
    let text = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../azlin-deliver/server-binaries.json")).unwrap();
    let file: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["version"], 1);
    let binaries: Vec<ServerBinary> = serde_json::from_value(file["binaries"].clone()).unwrap();
    assert_eq!(binaries.len(), 2, "one program, two CPUs");
    for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        let one = binaries.iter().find(|b| b.name == "azdrive" && b.target == target).unwrap_or_else(|| panic!("azdrive {target}"));
        assert_eq!(one.sha256.len(), 64, "azdrive {target}");
        assert!(one.size > 0);
    }
    // an unpublished list has no address: the step refuses it by field. A published list has real addresses and both CPUs install.
    for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        let result = deliver_script(&binaries, target, Mode::Apply);
        if file["published"] == false {
            assert!(result.unwrap_err().to_string().contains("url"), "{target}");
        } else {
            let script = result.unwrap_or_else(|e| panic!("{target}: {e}"));
            assert!(script.script.contains("want_unit azlin-deliver deliver 'azdrive'") && script.script.contains("want_unit azlin-sync sync 'azdrive'"), "{target}");
            assert!(binaries.iter().filter(|b| b.target == target).all(|b| b.url.starts_with("https://") && script.script.contains(&b.sha256)), "{target}");
        }
    }
}
