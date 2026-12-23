//! What the bar says for every state of a message, and what is asked before a message leaves unencrypted.

use azmail_crypt::{
    display::Rules,
    engine::{Engine, KeyId, NewKey},
    keybook::Source,
    read::Look,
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
        (Signed::Signed { address: ada(), verified: false }, Tone::Plain),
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
        (Lock::Encrypted, Tone::Plain),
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
    assert_eq!(lines(&both).iter().map(|l| l.tone).collect::<Vec<_>>(), [Tone::Plain, Tone::Warning, Tone::Warning, Tone::Danger]);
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
    let desk = Desk { root, account_id: "ada".into(), ring: Arc::new(MemoryKeyring::new()) };
    let mut known = Known::default();
    if own {
        known.own.push(azmail_crypt::custody::OwnKey { address: "ada@example.org".into(), cert: cert("Ada <ada@example.org>"), saved: false });
    }
    known.book.offer("ben@example.net", &cert("ben@example.net"), Source::Import, NOW, &ENGINE, &Limits::default()).unwrap();
    Bench { _dir: dir, desk, known }
}

fn fields_to(to: &str, bcc: &str) -> ComposeFields {
    ComposeFields {
        from: "Ada <ada@example.org>".into(),
        to: to.into(),
        cc: String::new(),
        bcc: bcc.into(),
        subject: "Garden".into(),
        body: azul::widgets::RichTextDoc::create_from_plain_text("Hi", 0),
        in_reply_to: None,
        references: Vec::new(),
    }
}

impl Bench {
    fn decide(&self, to: &str, bcc: &str, switches: &Switches, accepted: &[SendDoubt]) -> Result<Option<(bool, bool)>, SendDoubt> {
        let fields = fields_to(to, bcc);
        decide(&self.known, self.desk.clone(), &fields, switches, accepted, NOW).map(|order| order.map(|order| (order.sign, order.encrypt)))
    }
}

const BOTH: Switches = Switches { sign: true, encrypt: true, from_encrypted: false, left_out: Vec::new() };
const ANSWER_IN_CLEAR: Switches = Switches { sign: false, encrypt: false, from_encrypted: true, left_out: Vec::new() };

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
    let seen = bench.known.book.contact("ben@example.net").unwrap().changed.as_ref().unwrap().cert.fingerprint.clone();
    assert!(bench.known.book.take_changed("ben@example.net", &seen));
    assert_eq!(bench.decide("ben@example.net", "", &BOTH, &[]), Ok(Some((true, true))));
}

/// The words of a key nobody compared say so, in both languages.
#[test]
fn a_key_that_was_not_verified_is_named_as_that() {
    let seal = Signed::Signed { address: "ada@example.org".into(), verified: false };
    let (en, de) = (include_str!("../resources/en.ftl"), include_str!("../resources/de.ftl"));
    let text = |catalog: &str| catalog.lines().find_map(|l| l.strip_prefix("azmail-crypt-signed = ").map(str::to_string)).unwrap();
    assert!(text(en).contains("not verified") && text(de).contains("nicht geprüft"));
    let _words = crate::l10n::in_english();
    assert_eq!(lines(&bar(Lock::None, seal))[0].text, "Signed. Key of ada@example.org not verified");
}

/// The page says "No recovery file" until the file is really somewhere.
#[test]
fn only_a_saved_recovery_file_ends_the_reminder() {
    let made = || NewRecovery { key: cert("ada@example.org").fingerprint, file: String::new(), code: SecretText::new(String::new()), shared: false };
    let mut cancelled = made();
    assert_eq!(cancelled.saved(Went::Nowhere), None);
    assert_eq!(cancelled.done(), None, "Code Noted after a cancelled dialog");
    let mut saved = made();
    assert_eq!(saved.saved(Went::Saved), Some(saved.key.clone()));
    // A phone's share sheet came up: whether the file was kept only the person knows.
    let (mut shared, mut refused) = (made(), made());
    assert_eq!((shared.saved(Went::Sheet), refused.saved(Went::Nowhere)), (None, None));
    let key = shared.key.clone();
    assert_eq!((shared.done(), refused.done()), (Some(key), None));
}

/// Who made the key wrote the addresses into it: "Add All" would give the boss the key of somebody who named him.
#[test]
fn all_at_once_is_offered_only_when_every_key_has_one_address() {
    let (ben, eve) = (cert("ben@example.net").fingerprint, cert("eve@evil.example").fingerprint);
    let named = |address: &str, key: &Fingerprint| Named { address: address.into(), fingerprint: key.clone() };
    assert!(one_address_each(&[named("ben@example.net", &ben), named("eve@evil.example", &eve)]));
    assert!(!one_address_each(&[named("eve@evil.example", &eve), named("boss@bank.example", &eve)]));
    assert!(!one_address_each(&[named("ben@example.net", &ben), named("eve@evil.example", &eve), named("boss@bank.example", &eve)]));
}

#[test]
fn a_new_key_can_be_made_whenever_none_is_in_use() {
    let mut known = bench(true).known;
    assert_eq!(ways_to_a_key(&known, "ada@example.org", NOW), [Act::Import]);
    assert_eq!(ways_to_a_key(&known, "other@example.org", NOW), [Act::Create, Act::Import]);
    known.own[0].cert.revoked = true;
    assert_eq!(ways_to_a_key(&known, "ada@example.org", NOW), [Act::Create, Act::Import]);
    assert_eq!(ways_to_a_key(&Known::default(), "ada@example.org", NOW), [Act::Create, Act::Import]);
}

#[test]
fn the_message_window_names_a_recipient_whose_key_nobody_compared() {
    let mut bench = bench(true);
    let look = |known: &Known| missing(known, &fields_to("ben@example.net", ""), NOW);
    assert_eq!((look(&bench.known).unverified, look(&bench.known).is_empty()), (vec![String::from("ben@example.net")], true));
    let key = bench.known.book.contact("ben@example.net").unwrap().key.as_ref().unwrap().cert.fingerprint.clone();
    assert!(bench.known.book.verify("ben@example.net", &key, NOW));
    assert_eq!(look(&bench.known).unverified, Vec::<String>::new());
}

#[test]
fn a_text_that_may_not_be_quoted_leaves_neither_its_subject_nor_its_attachments() {
    let view = message::MessageView {
        subject: String::from("The plan"),
        attachments: vec![message::Attachment { name: String::from("plan.pdf"), size: 9 }],
        to: String::from("ada@example.org, cy@example.com"),
        ..Default::default()
    };
    let shown = |quote: Quote| crypt::Shown {
        bar: None,
        rules: Rules { quote, ..Rules::from_outside(Look { encrypted: true, signed: false }) },
        parts: Vec::new(),
        busy: false,
        only_outside: vec!["cc"],
    };
    let (nothing, all) = (shown(Quote::Nothing), shown(Quote::All));
    for kind in [ComposeKind::Reply, ComposeKind::ReplyAll, ComposeKind::Forward] {
        let start = to_answer(&view, "...", Some(&nothing), kind);
        assert_eq!((start.subject.as_str(), start.attachments.len(), start.to.as_str()), ("...", 0, ""));
        assert!(!may_quote(Some(&nothing), kind) && may_quote(Some(&all), kind) && may_quote(None, kind));
        assert_eq!(to_answer(&view, "...", Some(&all), kind), view);
    }
    assert!(may_quote(Some(&nothing), ComposeKind::Draft), "a draft is the person's own");
}

#[test]
fn a_mail_that_is_known_to_be_false_teaches_no_key() {
    use crate::{folders::Role, message::Doubt, vouch::Vouch};
    let (sent, denied) = (Vouch::Sent(String::from("shop.example")), Vouch::Denied(String::from("shop.example")));
    assert!(teaches(Role::Inbox, None, None) && teaches(Role::Inbox, Some(&Doubt::Header), Some(&sent)));
    assert!(!teaches(Role::Spam, None, None) && !teaches(Role::Inbox, None, Some(&denied)));
    assert!(!teaches(Role::Inbox, Some(&Doubt::Sender(Vec::new())), None));
}

#[test]
fn the_message_window_says_whom_it_did_not_take_over() {
    let shown = |quote: Quote, only_outside: &[&'static str]| crypt::Shown {
        bar: None,
        rules: Rules { quote, ..Rules::from_outside(Look { encrypted: true, signed: false }) },
        parts: Vec::new(),
        busy: false,
        only_outside: only_outside.to_vec(),
    };
    let view = message::MessageView {
        from: String::from("Ben <ben@example.net>"),
        reply_to: String::from("ben@home.example"),
        to: String::from("Ada <ada@example.org>, cy@example.com"),
        cc: String::from("dan@example.com, CY@example.com"),
        bcc: String::from("eve@evil.example"),
        ..Default::default()
    };
    let out = |quote: Quote, lines: &[&'static str], kind: ComposeKind| left_out(&view, Some(&shown(quote, lines)), kind, "ada@example.org");
    let every = ["reply-to", "to", "cc", "bcc"];
    assert_eq!(out(Quote::All, &every, ComposeKind::Reply), ["ben@home.example"]);
    assert_eq!(out(Quote::All, &["cc"], ComposeKind::ReplyAll), ["dan@example.com", "CY@example.com"]);
    assert_eq!(out(Quote::Nothing, &[], ComposeKind::ReplyAll), ["ben@home.example", "cy@example.com", "dan@example.com"]);
    assert_eq!(out(Quote::All, &["bcc"], ComposeKind::Draft), ["eve@evil.example"]);
    for (lines, kind) in [(&every[..], ComposeKind::Forward), (&every[1..], ComposeKind::Reply), (&[][..], ComposeKind::ReplyAll)] {
        assert!(out(Quote::All, lines, kind).is_empty(), "{kind:?}");
    }
    assert!(left_out(&view, None, ComposeKind::ReplyAll, "ada@example.org").is_empty(), "a mail that was not encrypted");
}
