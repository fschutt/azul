//! What the bar says for every state of a message, and what is asked before a message leaves unencrypted.

use azmail_crypt::{
    engine::{Engine, KeyId, NewKey},
    keybook::Source,
    Limits, OsRng,
};
use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::{
    crypt::ENGINE,
    store::DriveFolder,
    testutil::{MailFolder, TempDir},
};

const NOW: i64 = 1_790_000_000;

fn bar(lock: Lock, seal: Signed) -> Bar {
    Bar { lock, seal, partly_signed: false, other_sender: false }
}

fn cert(user_id: &str) -> Cert {
    ENGINE.create(&NewKey { user_id: user_id.into(), created: NOW - 100, expires: None }, &mut OsRng).unwrap().cert
}

#[test]
fn every_state_has_its_own_words_and_a_bad_one_never_looks_good() {
    let _words = crate::l10n::in_english();
    let ada = || String::from("ada@example.org");
    let seals = [
        (Signed::Signed { address: ada(), verified: true }, Tone::Good),
        (Signed::Signed { address: ada(), verified: false }, Tone::Good),
        (Signed::KeyChanged { address: ada(), key: cert("x@example.org").fingerprint }, Tone::Warning),
        (Signed::Other { address: ada() }, Tone::Warning),
        (Signed::NotValid, Tone::Danger),
        (Signed::UnknownKey(Some(KeyId([1; 8]))), Tone::Plain),
        (Signed::Expired { address: ada() }, Tone::Warning),
        (Signed::Revoked { address: ada() }, Tone::Danger),
        (Signed::Weak, Tone::Warning),
    ];
    let mut texts = Vec::new();
    for (seal, tone) in seals {
        let lines = lines(&bar(Lock::None, seal.clone()));
        assert_eq!((lines.len(), lines[0].tone), (1, tone), "{seal:?}");
        assert!(!lines[0].text.is_empty() && !lines[0].text.contains("azmail-"), "{seal:?} has no text: {lines:?}");
        texts.push(lines[0].text.clone());
    }
    let locks = [
        (Lock::Encrypted, Tone::Good),
        (Lock::Partly, Tone::Warning),
        (Lock::Closed(Closed::NoKey(Vec::new())), Tone::Danger),
        (Lock::Closed(Closed::Error(Error::Damaged)), Tone::Danger),
        (Lock::Closed(Closed::Error(Error::Refused("no-integrity"))), Tone::Danger),
    ];
    for (lock, tone) in locks {
        let lines = lines(&bar(lock.clone(), Signed::None));
        assert_eq!((lines.len(), lines[0].tone), (1, tone), "{lock:?}");
        texts.push(lines[0].text.clone());
    }
    let count = texts.len();
    texts.sort();
    texts.dedup();
    assert_eq!(texts.len(), count, "two states say the same: {texts:?}");
    assert!(lines(&bar(Lock::None, Signed::None)).is_empty());
}

#[test]
fn what_is_only_partly_signed_or_names_another_sender_is_said_as_well() {
    let _words = crate::l10n::in_english();
    let both = Bar { partly_signed: true, other_sender: true, ..bar(Lock::Encrypted, Signed::Weak) };
    assert_eq!(lines(&both).iter().map(|l| l.tone).collect::<Vec<_>>(), [Tone::Good, Tone::Warning, Tone::Warning, Tone::Danger]);
}

#[test]
fn every_error_has_words() {
    let _words = crate::l10n::in_english();
    for error in [
        Error::KeyMissing,
        Error::WrongPassphrase,
        Error::Damaged,
        Error::Refused("weak-cipher"),
        Error::Refused("user-id"),
        Error::Refused("key-book-version"),
        Error::NoEngine,
    ] {
        let text = error_text(&error);
        assert!(!text.is_empty() && !text.contains("azmail-"), "{error:?}: {text}");
    }
}

struct Bench {
    _dir: TempDir,
    desk: Desk,
    known: Known,
}

/// Ada has a key and knows Ben's, not Cy's.
fn bench(own: bool) -> Bench {
    let dir = TempDir::new("ui-crypt");
    let root: DriveFolder = dir.folder();
    let desk = Desk { root, account_id: "ada".into(), ring: Arc::new(MemoryKeyring::new()), lock: Arc::default() };
    let mut known = Known::default();
    if own {
        known.own.push(azmail_crypt::custody::OwnKey { address: "ada@example.org".into(), cert: cert("Ada <ada@example.org>"), saved: false });
    }
    known.book.offer("ben@example.net", &cert("ben@example.net"), Source::Import, NOW, &ENGINE, &Limits::default()).unwrap();
    Bench { _dir: dir, desk, known }
}

impl Bench {
    fn decide(&self, to: &str, bcc: &str, switches: &Switches, accepted: &[SendDoubt]) -> Result<Option<(bool, bool)>, SendDoubt> {
        let fields = ComposeFields {
            from: "Ada <ada@example.org>".into(),
            to: to.into(),
            cc: String::new(),
            bcc: bcc.into(),
            subject: "Garden".into(),
            body: azul::widgets::RichTextDoc::create_from_plain_text("Hi", 0),
            in_reply_to: None,
            references: Vec::new(),
        };
        decide(&self.known, self.desk.clone(), &fields, switches, accepted, NOW).map(|order| order.map(|order| (order.sign, order.encrypt)))
    }
}

const BOTH: Switches = Switches { sign: true, encrypt: true, from_encrypted: false };
const ANSWER_IN_CLEAR: Switches = Switches { sign: false, encrypt: false, from_encrypted: true };

#[test]
fn encrypt_is_never_dropped_without_a_question() {
    let bench = bench(true);
    assert_eq!(bench.decide("ben@example.net", "", &BOTH, &[]), Ok(Some((true, true))));
    for (to, bcc) in [("cy@example.com", ""), ("ben@example.net, cy@example.com", ""), ("ben@example.net", "cy@example.com")] {
        assert_eq!(bench.decide(to, bcc, &BOTH, &[]), Err(SendDoubt::NoKey), "{to} {bcc}");
        // The answer to another question is not the answer to this one.
        assert_eq!(bench.decide(to, bcc, &BOTH, &[SendDoubt::InClear, SendDoubt::NoOwnKey]), Err(SendDoubt::NoKey));
        assert_eq!(bench.decide(to, bcc, &BOTH, &[SendDoubt::NoKey]), Ok(Some((true, false))));
    }
}

#[test]
fn an_answer_to_an_encrypted_message_asks_before_it_goes_in_clear() {
    for own in [true, false] {
        let bench = bench(own);
        assert_eq!(bench.decide("ben@example.net", "", &ANSWER_IN_CLEAR, &[]), Err(SendDoubt::InClear));
        assert_eq!(bench.decide("ben@example.net", "", &ANSWER_IN_CLEAR, &[SendDoubt::InClear]), Ok(own.then_some((false, false))));
    }
}

#[test]
fn without_an_own_key_encrypt_and_sign_ask_and_an_ordinary_mail_goes() {
    let bench = bench(false);
    for switches in [BOTH, Switches { encrypt: false, ..BOTH }, Switches { sign: false, ..BOTH }] {
        assert_eq!(bench.decide("ben@example.net", "", &switches, &[]), Err(SendDoubt::NoOwnKey));
        assert_eq!(bench.decide("ben@example.net", "", &switches, &[SendDoubt::NoOwnKey]), Ok(None));
    }
    assert_eq!(bench.decide("cy@example.com", "", &Switches::default(), &[]), Ok(None));
}

#[test]
fn a_changed_key_is_asked_about_and_no_other_answer_passes_it() {
    let mut bench = bench(true);
    bench.known.book.offer("ben@example.net", &cert("ben@example.net"), Source::Import, NOW, &ENGINE, &Limits::default()).unwrap();
    let everything = [SendDoubt::NoKey, SendDoubt::NoOwnKey, SendDoubt::InClear, SendDoubt::KeyChanged];
    assert_eq!(bench.decide("ben@example.net", "", &BOTH, &everything), Err(SendDoubt::KeyChanged));
    bench.known.book.take_changed("ben@example.net");
    assert_eq!(bench.decide("ben@example.net", "", &BOTH, &[]), Ok(Some((true, true))));
}
