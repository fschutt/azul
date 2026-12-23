//! Each message of the sample is what its scene says it is.

use std::sync::Arc;

use azmail_crypt::{
    display::{Lock, Seal},
    keybook::Offer,
    read::Closed,
};
use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::{
    crypt::{Opened, Opening},
    message, store,
    testutil::{MailFolder, TempDir},
};

const NOW: i64 = 1_797_000_000;

#[test]
fn every_message_of_the_sample_shows_its_state() {
    let dir = TempDir::new("sample-crypt");
    let root = dir.folder();
    sample::install(&root, "en").unwrap();
    let desk = Desk { root: root.clone(), account_id: SAMPLE_EMAIL.into(), ring: Arc::new(MemoryKeyring::new()) };
    install(&desk, NOW).unwrap();
    let store = MailStore::new(account::mail_root(&root, &sample::sample_account()));
    let inbox = store::index_from_jsonl(&String::from_utf8(store.get(&store::index_key("inbox")).unwrap()).unwrap());
    assert_eq!(inbox.iter().filter(|line| line.subject == "...").count(), 2);
    // The last two are about the sender: a header that names two, and a domain that denies the mail.
    let view = |line: &store::IndexEntry| message::parse_view(&store.get(&line.path).unwrap()).unwrap();
    assert!(inbox[7].from.is_empty() && matches!(view(&inbox[7]).doubt, Some(message::Doubt::Sender(named)) if named.len() == 2));
    assert_eq!((inbox[8].vouch.clone(), view(&inbox[8]).doubt), (Some(Vouch::Denied(String::from("bank.example.com"))), None));
    assert_eq!(inbox[1].vouch, Some(Vouch::Sent(String::from("example.org"))));
    let opened: Vec<Opened> = inbox
        .iter()
        .take(7)
        .map(|line| {
            let raw = store.get(&line.path).unwrap();
            let from = message::parse_view(&raw).unwrap().from;
            crypt::open(&desk, &Opening { path: line.path.clone(), raw: Arc::new(raw), from, sent: NOW - 600, learn: true }, NOW)
        })
        .collect();
    let bars: Vec<(Lock, Seal)> = opened.iter().map(|o| o.shown.as_ref().unwrap().bar.clone().unwrap()).map(|bar| (bar.lock, bar.seal)).collect();
    let by_ben = Seal::Signed { address: "ben@example.org".into(), verified: false };
    assert_eq!(bars[0], (Lock::Encrypted, by_ben.clone()));
    assert_eq!(bars[1], (Lock::None, by_ben));
    assert_eq!(bars[2], (Lock::None, Seal::NotValid));
    assert!(matches!(bars[3], (Lock::None, Seal::UnknownKey(Some(_)))), "{:?}", bars[3]);
    assert!(matches!(&bars[4], (Lock::None, Seal::KeyChanged { address, .. }) if address == "cleo@example.org"), "{:?}", bars[4]);
    assert_eq!(opened[4].offer, Some(Offer::Changed));
    assert!(matches!(bars[5], (Lock::Closed(Closed::NoKey(_)), _)), "{:?}", bars[5]);
    // The stolen text is a document of its own: no other document has a part of it, none loads anything.
    assert_eq!(bars[6].0, Lock::Partly);
    let shown = opened[6].shown.as_ref().unwrap();
    let parts: Vec<(bool, bool)> =
        shown.parts.iter().map(|part| (part.encrypted, String::from_utf8_lossy(part.bytes.expose()).contains("4711"))).collect();
    assert_eq!(parts, [(false, false), (true, true), (false, false)]);
    assert!(shown.parts.iter().all(|part| part.sanitized.as_ref().is_none_or(|html| !format!("{html:?}").contains("4711"))));
}
