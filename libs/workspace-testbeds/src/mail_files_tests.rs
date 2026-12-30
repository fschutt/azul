//! The files that the program for root makes out of an order, read by `azdrive` itself. A field that drifts between the writer and the reader fails here,
//! and not on somebody's server.

use std::{fs, path::Path};

use azdrive_cli::link::DriveLink;
use azlin_deliver::{
    dropfile::load_drop,
    rules::{Backlog, Rules as DeliverRules},
};
use azlin_drop::{DropPublic, DropPublicRecord, DropSecret, OsEntropy};
use azlin_root::server::drive::{drive_files, key_text, rules_file, OPEN_KEY};
use azworkspace_core::{
    server_files::{chosen_binary, program, DropKey, ServerBinary},
    server_orders::drive::{drive, key, rules, Drive, OldMail, Seconds, Then},
};
use azul_storage::{
    testing::TempDir,
    transport::{HttpCall, HttpReply, Transport},
};

/// Every address has a file that is not the one of the list.
struct Other;

impl Transport for Other {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        assert!(call.url.starts_with("https://"), "{}", call.url);
        Ok(HttpReply { status: 200, headers: Vec::new(), body: b"another file".to_vec() })
    }
}

fn drop_public() -> DropPublic {
    let (_secret, public): (DropSecret, DropPublic) = DropSecret::generate(&mut OsEntropy).unwrap();
    public
}

fn sealed_to(public: &DropPublic) -> Drive {
    let record = DropPublicRecord::of(public);
    let seal_to = DropKey { suite: record.suite, key_id: record.key_id, public: record.public };
    drive("d_1234", "https://s3.example.org", "auto", "azlin-team", &seal_to).unwrap()
}

#[test]
fn azdrive_reads_the_rules_with_no_note_and_no_drift() {
    let after = Seconds::try_from(3 * 24 * 3600).unwrap();
    let given = [("anna@example.org", Then::Stays), ("ben@example.org", Then::Goes { after, old: OldMail::Goes }), ("cora@example.org", Then::Goes { after, old: OldMail::Stays })];
    let loaded = DeliverRules::parse(&rules_file(&rules(given).unwrap()).unwrap().bytes).unwrap();
    assert!(loaded.notes.is_empty() && loaded.drift.is_empty(), "{:?} {:?}", loaded.notes, loaded.drift);
    let read: Vec<_> = loaded.rules.mailboxes.iter().map(|rule| (rule.address.as_str(), rule.login.as_str(), rule.delete_after_sync, rule.delay_seconds, rule.backlog)).collect();
    assert_eq!(
        read,
        [
            ("anna@example.org", "anna@example.org", false, 0, Backlog::Copy),
            ("ben@example.org", "ben@example.org", true, 259_200, Backlog::CopyDelete),
            ("cora@example.org", "cora@example.org", true, 259_200, Backlog::Copy),
        ]
    );
    // no mailbox is a rule file too
    let none = DeliverRules::parse(&rules_file(&rules([]).unwrap()).unwrap().bytes).unwrap();
    assert!(none.rules.mailboxes.is_empty() && none.notes.is_empty(), "{:?}", none.notes);
}

#[test]
fn each_side_of_azdrive_reads_its_own_file_and_has_nothing_of_the_other() {
    let public = drop_public();
    let [link, seal_to] = drive_files(&sealed_to(&public)).unwrap();
    let found = load_drop(&seal_to.bytes).unwrap().key;
    assert_eq!((found.key_id_hex(), found.suite()), (public.key_id_hex(), public.suite()));

    let read = DriveLink::parse(&link.bytes).unwrap();
    assert_eq!((read.endpoint.as_str(), read.bucket.as_str(), read.region.as_str(), read.drive.as_str(), read.path_style), ("https://s3.example.org", "azlin-team", "auto", "d_1234", true));
    assert_eq!(read.credentials_file.as_deref(), Some(OPEN_KEY));
    assert!(read.credentials.is_none(), "the file holds no secret");

    let (link_text, seal_text) = (String::from_utf8(link.bytes.to_vec()).unwrap(), String::from_utf8(seal_to.bytes.to_vec()).unwrap());
    assert!(!link_text.contains("key_id") && !link_text.contains("\"drop\""), "{link_text}");
    assert!(!seal_text.contains("credentials"), "{seal_text}");
    // neither is taken for the other
    let refused = load_drop(&link.bytes).err().unwrap_or_default();
    assert!(refused.starts_with("drop-file-bad"), "{refused}");
    assert!(DriveLink::parse(&seal_to.bytes).is_err());
}

#[test]
fn another_key_of_the_drive_changes_only_the_file_of_the_side_that_seals() {
    let (old, new) = (drop_public(), drop_public());
    let ([old_link, old_seal], [new_link, new_seal]) = (drive_files(&sealed_to(&old)).unwrap(), drive_files(&sealed_to(&new)).unwrap());
    assert_eq!(old_link.bytes, new_link.bytes);
    assert_ne!(old_seal.bytes, new_seal.bytes);
    assert_eq!(load_drop(&new_seal.bytes).unwrap().key.key_id_hex(), new.key_id_hex());
}

#[test]
fn azdrive_reads_the_key_of_the_storage() {
    let room = TempDir::create();
    let path = room.0.join("drive-key");
    fs::write(&path, &*key_text(&key("AKIAEXAMPLE", "secret-example").unwrap()).unwrap()).unwrap();
    let [link, _] = drive_files(&sealed_to(&drop_public())).unwrap();
    let mut read = DriveLink::parse(&link.bytes).unwrap();
    read.credentials_file = Some(path.to_string_lossy().into_owned());
    let (credentials, ends) = read.credentials(1_800_000_000).unwrap();
    assert_eq!((credentials.access_key_id.as_str(), ends), ("AKIAEXAMPLE", None));
}

#[test]
fn the_server_binaries_the_program_lists_are_read_by_the_app_and_installable_once_published() {
    let text = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../deliver/server-binaries.json")).unwrap();
    let file: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["version"], 1);
    let binaries: Vec<ServerBinary> = serde_json::from_value(file["binaries"].clone()).unwrap();
    assert_eq!(binaries.len(), 2, "one program, two CPUs");
    for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        let one = binaries.iter().find(|b| b.name == "azdrive" && b.target == target).unwrap_or_else(|| panic!("azdrive {target}"));
        assert_eq!(one.sha256.len(), 64, "azdrive {target}");
        assert!(one.size > 0);
    }
    // an unpublished list has no address: the program is refused by that field. In a published list both have one, and what comes from there is compared.
    for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        let binary = chosen_binary(&binaries, target).unwrap();
        assert!(binary.number().is_ok(), "{target}: {}", binary.version);
        let refused = program(binary, Path::new("/"), &Other).unwrap_err();
        if file["published"] == false {
            assert!(refused.to_string().contains("url"), "{target}: {refused}");
        } else {
            assert_eq!(refused.key, "azworkspace-install-checksum", "{target}: {refused}");
        }
    }
}
