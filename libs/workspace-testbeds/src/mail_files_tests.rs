//! The files that the program for root makes out of an order, read by `azdrive` itself. A field that drifts between the writer and the reader fails here,
//! and not on somebody's server.

use std::{fs, path::Path};

use azdrive_cli::mail::{account::ServerKey, link::MailLink};
use azlin_deliver::{
    dropfile::load_drop,
    rules::{Backlog, Rules as DeliverRules},
    setup::SetUp,
};
use azlin_root::server::drive::{drive_files, key_text, rules_file, OPEN_KEY};
use azul_storage::transport::{HttpCall, HttpReply, Transport};
use azworkspace_core::{
    server_files::{chosen_binary, program, ServerBinary},
    server_orders::drive::{rules, OldMail, Seconds, Then},
};

use crate::mail_copy_line::orders_of;

/// Every address has a file that is not the one of the list.
struct Other;

impl Transport for Other {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        assert!(call.url.starts_with("https://"), "{}", call.url);
        Ok(HttpReply { status: 200, headers: Vec::new(), body: b"another file".to_vec() })
    }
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
    let set_up = SetUp::of_nobody([7; 16]).unwrap();
    let (drive, key) = orders_of(&set_up).unwrap();
    let [link, seal_to] = drive_files(&drive).unwrap();
    // the side that seals: where to, and the key of the request
    let found = load_drop(&seal_to.bytes).unwrap();
    assert_eq!((&found.place, found.key_text()), (&set_up.drop.place, set_up.drop.key_text()));
    // the side that sends: the storage, and where its own key lies
    let read = MailLink::parse(&link.bytes).unwrap();
    assert_eq!((read.storage.to_string(), read.cluster.as_str(), read.space), (set_up.storage.clone(), "eu1", set_up.drop.place.space));
    assert_eq!(read.key, Path::new(OPEN_KEY));

    let (link_text, seal_text) = (String::from_utf8(link.bytes.to_vec()).unwrap(), String::from_utf8(seal_to.bytes.to_vec()).unwrap());
    for text in [&link_text, &seal_text] {
        assert!(!text.contains(key.key.expose()) && !text.contains(key.member.as_str()), "neither holds what the server signs in with: {text}");
    }
    assert!(!link_text.contains(drive.request.as_str()) && !link_text.contains(drive.seal_to.as_str()), "{link_text}");
    // neither is taken for the other
    let refused = load_drop(&link.bytes).err().unwrap_or_default();
    assert!(refused.starts_with("drop-file-bad"), "{refused}");
    assert!(MailLink::parse(&seal_to.bytes).is_err());
}

#[test]
fn another_request_of_the_space_changes_only_the_file_of_the_side_that_seals() {
    let (old, _) = orders_of(&SetUp::of_nobody([7; 16]).unwrap()).unwrap();
    let mut new = old.clone();
    new.request = "44".repeat(16).try_into().unwrap();
    let ([old_link, old_seal], [new_link, new_seal]) = (drive_files(&old).unwrap(), drive_files(&new).unwrap());
    assert_eq!(old_link.bytes, new_link.bytes);
    assert_ne!(old_seal.bytes, new_seal.bytes);
    assert_eq!(load_drop(&new_seal.bytes).unwrap().place.request.to_string(), new.request.as_str());
}

#[test]
fn azdrive_reads_the_key_with_which_the_server_signs_in() {
    let set_up = SetUp::of_nobody([7; 16]).unwrap();
    let (_, key) = orders_of(&set_up).unwrap();
    let read = ServerKey::parse(&key_text(&key).unwrap()).unwrap();
    assert_eq!((read.account, read.member, &*read.digits()), (set_up.account, set_up.member, &*set_up.key));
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
