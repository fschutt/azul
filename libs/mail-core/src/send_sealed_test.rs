use super::{
    super::{
        remove_failed_entry, retry_outbox_with, sent_store_root,
        tests::{Fake, ACCOUNT, OCT_1},
        Delivery, RecipientStatus,
    },
    *,
};
use crate::{
    store,
    testutil::{MailFolder, TempDir},
};

fn bytes(what: &str) -> Vec<u8> {
    format!("Message-ID: <one@example.org>\r\nFrom: ada@example.org\r\nSubject: ...\r\nX-Copy: {what}\r\n\r\nsealed\r\n").into_bytes()
}

/// To Ben and Cy, Bcc Dan and Eve.
fn letter() -> SealedMail {
    let copy = |what: &str, to: &[&str]| SealedCopy { recipients: to.iter().map(|a| a.to_string()).collect(), bytes: bytes(what) };
    SealedMail {
        from: String::from("Ada <ada@example.org>"),
        copies: vec![copy("main", &["ben@example.net", "Cy <cy@example.com>"]), copy("dan", &["dan@example.org"]), copy("eve", &["eve@example.org"])],
        own: bytes("own"),
    }
}

fn relay() -> SendSettings {
    SendSettings { route: super::super::SendRoute::Smtp { host: String::from("relay"), port: 25 }, ..SendSettings::default() }
}

fn accepted() -> RecipientStatus {
    RecipientStatus::Accepted { server: String::from("mx") }
}

fn refused() -> RecipientStatus {
    RecipientStatus::Rejected {
        server: String::from("mx"),
        reply: super::super::Reply { code: 550, enhanced: None, text: String::from("no such user") },
    }
}

fn sent(dir: &TempDir) -> Vec<String> {
    let store = MailStore::new(sent_store_root(&dir.folder(), ACCOUNT));
    let index = store.get(&store::index_key("sent")).unwrap_or_default();
    store::index_from_jsonl(&String::from_utf8_lossy(&index)).iter().map(|line| String::from_utf8(store.get(&line.path).unwrap()).unwrap()).collect()
}

/// Every file of the Outbox. (`MailStore::keys("")` of the folder itself lists nothing: it asks from the account.)
fn outbox_files(dir: &TempDir) -> Vec<String> {
    let folder = outbox_dir(&dir.folder(), ACCOUNT).path();
    let mut names: Vec<String> =
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
    names.retain(|name| !name.starts_with('.'));
    names.sort();
    names
}

fn send(dir: &TempDir, transport: &mut Fake, kept: &mut dyn FnMut()) -> SendStatus {
    send_sealed_with(&dir.folder(), ACCOUNT, &relay(), &letter(), None, kept, OCT_1, transport)
}

#[test]
fn every_copy_goes_to_its_own_recipients_and_sent_keeps_the_own_one() {
    let dir = TempDir::new("azmail-sealed");
    let mut transport = Fake::new(|_| accepted());
    let mut kept = 0;
    let status = send(&dir, &mut transport, &mut || kept += 1);
    assert_eq!(status, SendStatus::Sent { message_id: String::from("one@example.org") });
    assert_eq!(kept, 1);
    let to: Vec<Vec<String>> = transport.calls.iter().map(|call| call.1.clone()).collect();
    assert_eq!(to, [vec!["ben@example.net", "cy@example.com"], vec!["dan@example.org"], vec!["eve@example.org"]]);
    let sent = sent(&dir);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("X-Copy: own"));
    assert!(outbox_files(&dir).is_empty(), "{:?}", outbox_files(&dir));
}

#[test]
fn a_refused_bcc_recipient_stays_in_the_outbox_alone() {
    let dir = TempDir::new("azmail-sealed-refused");
    let mut transport = Fake::new(|address| if address.starts_with("dan") { refused() } else { accepted() });
    let SendStatus::Undelivered(Delivery { refused, waiting, reached, .. }) = send(&dir, &mut transport, &mut || {}) else { panic!() };
    assert_eq!((refused.len(), refused[0].address.as_str(), waiting.len(), reached.len()), (1, "dan@example.org", 0, 0));
    let entries = super::super::outbox_entries(&dir.folder(), ACCOUNT);
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].subject.as_str(), entries[0].state), ("...", OutboxState::Failed));
    assert_eq!(sent(&dir).len(), 1);
    // The person deletes the row: nothing is left behind.
    remove_failed_entry(&dir.folder(), ACCOUNT, &entries[0].id, OCT_1 + 5).unwrap();
    assert!(outbox_files(&dir).is_empty(), "{:?}", outbox_files(&dir));
}

#[test]
fn what_waits_is_tried_again_and_filed_once() {
    let dir = TempDir::new("azmail-sealed-waits");
    let mut down = Fake::new(|_| RecipientStatus::Deferred { reply: None, reason: String::from("no route") });
    assert!(matches!(send(&dir, &mut down, &mut || {}), SendStatus::Queued { .. }));
    assert_eq!(outbox_files(&dir).len(), 9, "an entry, a message and an own copy for each: {:?}", outbox_files(&dir));
    assert_eq!(outbox_files(&dir).iter().filter(|f| f.ends_with(".own.eml")).count(), 3);
    assert!(sent(&dir).is_empty());
    let mut up = Fake::new(|_| accepted());
    let results = retry_outbox_with(&dir.folder(), ACCOUNT, &relay(), true, OCT_1 + 60, &mut up);
    assert_eq!(results.len(), 3);
    assert_eq!(up.calls.len(), 3);
    let sent = sent(&dir);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("X-Copy: own"));
    assert!(outbox_files(&dir).is_empty());
}

#[test]
fn a_recipient_gets_one_copy_and_nobody_is_an_error() {
    let dir = TempDir::new("azmail-sealed-twice");
    let mut mail = letter();
    mail.copies[1].recipients.push(String::from("BEN@example.net"));
    let mut transport = Fake::new(|_| accepted());
    send_sealed_with(&dir.folder(), ACCOUNT, &relay(), &mail, None, &mut || {}, OCT_1, &mut transport);
    assert_eq!(transport.calls.iter().flat_map(|c| c.1.clone()).filter(|a| a.eq_ignore_ascii_case("ben@example.net")).count(), 1);
    for broken in [SealedMail { copies: Vec::new(), ..letter() }, SealedMail { from: String::from("Ada"), ..letter() }] {
        let status = send_sealed_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &broken,
            None,
            &mut || panic!("nothing is kept"),
            OCT_1,
            &mut Fake::new(|_| accepted()),
        );
        assert!(matches!(status, SendStatus::Failed { .. }));
    }
}
