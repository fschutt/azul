//! A message with Encrypt on, through the thread that saves and sends it: what is on the disk at every step.

use std::sync::Arc;

use azmail_crypt::{
    engine::{Engine, NewKey},
    plan::Party,
    Cert, OsRng,
};
use azul_storage::keyring::MemoryKeyring;

use super::{tests::compose, *};
use crate::{
    crypt::{self, Desk, KeyWork, Seal, ENGINE},
    testutil::{MailFolder, TempDir},
};

const NOW: i64 = 1_790_000_000;
const SECRET: &str = "the bulbs are under the shed";

struct Nobody;

impl azmail_crypt::wkd::Fetch for Nobody {
    fn get(&mut self, _: &azmail_crypt::wkd::Url, _: usize) -> azmail_crypt::wkd::Answer {
        azmail_crypt::wkd::Answer::Failed
    }
}

/// Every file below `folder`, as text.
fn files(folder: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.push((path.display().to_string(), String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned()));
        }
    }
    out
}

fn assert_sealed(dir: &TempDir, at_least: usize) {
    let all = files(&dir.0);
    for word in [SECRET, "Garden plan", "cleo@example.org"] {
        assert!(all.iter().all(|(_, text)| !text.contains(word)), "{word} is in {:?}", all.iter().find(|(_, text)| text.contains(word)));
    }
    let sealed = all.iter().filter(|(_, text)| text.contains("BEGIN PGP MESSAGE")).count();
    assert!(sealed >= at_least, "{sealed} sealed files of {}", all.len());
}

fn job(c: &Compose, desk: &Desk, step: OutgoingStep, keep: ui_crypt::Keep, seal: Option<Seal>) -> OutgoingJob {
    let root = &desk.root;
    OutgoingJob {
        compose_id: c.id,
        window_id: c.window_id.clone(),
        root: root.clone(),
        account_id: String::from("ada"),
        store_root: account::account_dir(root, "ada"),
        fields: c.fields(),
        attachments: Vec::new(),
        draft_uid: c.draft_uid,
        draft_message_id: c.draft_message_id.clone(),
        step,
        resend: None,
        seal,
        keep,
        recovery: Recovery::create(root, "ada", "test", c.id),
        dkim_key: None,
        relay_key: None,
        sign_in: None,
        azlin: None,
        tls_memory: azmail_core::tls::TlsMemory::default(),
    }
}

fn letter() -> Compose {
    let mut c = compose();
    c.subject = String::from("Garden plan");
    c.bcc = String::from("cleo@example.org");
    c.body = body_state(RichTextDoc::create_from_plain_text(SECRET, 0));
    c
}

fn desk(dir: &TempDir) -> Desk {
    Desk { root: dir.folder(), account_id: String::from("ada"), ring: Arc::new(MemoryKeyring::new()), lock: Arc::default() }
}

#[test]
fn a_message_to_be_encrypted_is_on_the_disk_as_ciphertext_only() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("window-crypt");
    let desk = desk(&dir);
    crypt::work(&desk, "ada@example.org", &KeyWork::Create { user_id: String::from("Ada <ada@example.org>") }, NOW, &mut Nobody)
        .0
        .map(|_| ())
        .unwrap();
    let own = crypt::load(&desk.root, "ada").own[0].cert.clone();
    let other = |id: &str| ENGINE.create(&NewKey { user_id: id.into(), created: NOW, expires: None }, &mut OsRng).unwrap().cert;
    let party = |address: &str, cert: Cert| Party { address: address.into(), cert: Some(cert) };
    let order = |desk: &Desk| Seal {
        desk: desk.clone(),
        sign: true,
        encrypt: true,
        own: own.clone(),
        address: String::from("ada@example.org"),
        to_and_cc: vec![party("ben@example.org", other("ben@example.org"))],
        bcc: vec![party("cleo@example.org", other("cleo@example.org"))],
    };
    let keep = || ui_crypt::Keep::Sealed(Box::new(own.clone()));
    let mut c = letter();
    let OutgoingDone::DraftSaved { uid, message_id, .. } = run_outgoing(&job(&c, &desk, OutgoingStep::Save, keep(), None)) else {
        panic!("the draft is not saved");
    };
    (c.draft_uid, c.draft_message_id) = (Some(uid), message_id);
    assert_sealed(&dir, 1);

    // The keyring has lost the key: nothing goes out, and the draft and the copy for a crash stay.
    let lost = Desk { ring: Arc::new(MemoryKeyring::new()), ..desk.clone() };
    let done = run_outgoing(&job(&c, &desk, OutgoingStep::Send, keep(), Some(order(&lost))));
    assert!(matches!(done, OutgoingDone::Problem(_)));
    assert!(send::outbox_entries(&desk.root, "ada").is_empty());
    assert_sealed(&dir, 2);

    // No server answers: the mail waits in the Outbox, a copy for each recipient group.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let settings = send::SendSettings {
        route: send::SendRoute::Smtp { host: String::from("127.0.0.1"), port },
        tls: send::TlsPolicy::Off,
        ..send::SendSettings::default()
    };
    settings.save(&desk.root, "ada").unwrap();
    let done = run_outgoing(&job(&c, &desk, OutgoingStep::Send, keep(), Some(order(&desk))));
    assert!(matches!(done, OutgoingDone::Sent(_)), "handed over");
    let waiting = send::outbox_entries(&desk.root, "ada");
    assert_eq!(waiting.iter().map(|e| e.subject.as_str()).collect::<Vec<_>>(), ["...", "..."]);
    for (path, text) in files(&dir.0) {
        assert!(!text.contains(SECRET) && !text.contains("Garden plan"), "{path}");
        // The envelope of its own copy names the Bcc recipient; no message does.
        assert!(!text.contains("cleo@example.org") || path.ends_with(".json"), "{path}");
    }
}

#[test]
fn without_a_key_a_message_to_be_encrypted_is_not_written() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("window-crypt-nowhere");
    let desk = desk(&dir);
    let done = run_outgoing(&job(&letter(), &desk, OutgoingStep::Save, ui_crypt::Keep::Nowhere, None));
    let OutgoingDone::Problem(why) = done else { panic!("saved") };
    assert!(format!("{why:?}").contains("azmail-crypt-draft-no-key"), "{why:?}");
    assert_sealed(&dir, 0);
    // Sent unencrypted after the question, to nobody who answers: only the Outbox has it, as every mail.
    let mut c = letter();
    c.to = String::from("no address");
    assert!(matches!(run_outgoing(&job(&c, &desk, OutgoingStep::Send, ui_crypt::Keep::Nowhere, None)), OutgoingDone::Problem(_)));
    assert_sealed(&dir, 0);
}

#[test]
fn encrypt_without_a_key_takes_the_clear_copy_away() {
    let dir = TempDir::new("window-crypt-switched");
    let desk = desk(&dir);
    let recovery = Recovery::create(&desk.root, "ada", "test", 1);
    let job = |keep| RecoveryJob { keep, recovery: recovery.clone(), fields: letter().fields(), attachments: Vec::new() };
    let copies = || files(&dir.0).into_iter().filter(|(_, text)| text.contains(SECRET)).count();
    write_copy(&job(ui_crypt::Keep::Plain));
    assert_eq!(copies(), 1, "the copy of an ordinary message");
    write_copy(&job(ui_crypt::Keep::Nowhere));
    assert_eq!(copies(), 0, "it would be a draft after a crash, on the server too");
    write_copy(&job(ui_crypt::Keep::Plain));
    assert_eq!(copies(), 1, "Encrypt is off again");
}
