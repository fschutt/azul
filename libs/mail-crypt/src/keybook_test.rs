use super::*;
use crate::{engine::SecretKey, fake::FakeEngine};

const ADA: &str = "ada@example.org";

fn limits() -> Limits {
    Limits::default()
}

fn key(seed: u8) -> SecretKey {
    FakeEngine::key(seed, "Ada <ada@example.org>")
}

fn offer(book: &mut KeyBook, cert: &Cert, source: Source) -> Result<Offer, Error> {
    book.offer(ADA, cert, source, 5000, &FakeEngine, &limits())
}

fn used(book: &KeyBook) -> Option<u8> {
    match book.choose(ADA, 5000) {
        Choice::Use { cert, .. } => cert.fingerprint.bytes().first().copied(),
        _ => None,
    }
}

#[test]
fn the_first_key_is_used_and_a_second_one_waits() {
    let mut book = KeyBook::default();
    assert_eq!(book.choose(ADA, 5000), Choice::Missing);
    assert_eq!(offer(&mut book, &key(1).cert, Source::Autocrypt), Ok(Offer::First));
    assert_eq!(offer(&mut book, &key(1).cert, Source::Wkd), Ok(Offer::Known));
    assert_eq!(used(&book), Some(1));
    for source in [Source::Autocrypt, Source::Wkd, Source::Import] {
        let mut book = book.clone();
        assert_eq!(offer(&mut book, &key(2).cert, source), Ok(Offer::Changed));
        assert_eq!(book.contact(ADA).unwrap().key.as_ref().unwrap().cert.fingerprint, key(1).cert.fingerprint);
        assert_eq!(book.choose(ADA, 5000), Choice::Ask { changed: key(2).cert }, "{source:?} is never used by itself");
    }
}

#[test]
fn the_person_takes_the_new_key_or_keeps_the_old_one() {
    let mut book = KeyBook::default();
    offer(&mut book, &key(1).cert, Source::Autocrypt).unwrap();
    assert!(book.verify(ADA, &key(1).cert.fingerprint, 5000));
    offer(&mut book, &key(2).cert, Source::Autocrypt).unwrap();
    let another = key(3).cert.fingerprint;
    assert!(!book.take_changed(ADA, &another) && !book.keep_old(ADA, &another), "not the key the person saw");
    let mut kept = book.clone();
    assert!(kept.keep_old("Ada@Example.org", &key(2).cert.fingerprint));
    assert_eq!(kept.choose(ADA, 5000), Choice::Use { cert: key(1).cert, verified: true });
    assert_eq!(offer(&mut kept, &key(2).cert, Source::Autocrypt), Ok(Offer::Ignored), "it is not asked twice");
    assert_eq!(used(&kept), Some(1));
    assert_eq!(offer(&mut kept, &key(2).cert, Source::Import), Ok(Offer::Changed), "a file the person picks counts again");
    assert!(book.take_changed(ADA, &key(2).cert.fingerprint));
    assert_eq!(book.choose(ADA, 5000), Choice::Use { cert: key(2).cert, verified: false }, "the mark belongs to the old key");
    assert_eq!(offer(&mut book, &key(1).cert, Source::Autocrypt), Ok(Offer::Ignored));
    let new = key(2).cert.fingerprint;
    assert!(!book.take_changed(ADA, &new) && !book.keep_old(ADA, &new));
}

#[test]
fn a_gossiped_key_fills_a_gap_and_changes_nothing() {
    let mut book = KeyBook::default();
    assert_eq!(offer(&mut book, &key(3).cert, Source::Gossip), Ok(Offer::First));
    assert_eq!(offer(&mut book, &key(4).cert, Source::Gossip), Ok(Offer::Ignored));
    assert_eq!(used(&book), Some(3));
}

#[test]
fn a_revocation_and_a_new_expiry_reach_the_known_key() {
    let rng = &mut azul_crypto::rng::testing::SeqRng::counting(0, 64);
    let (mut book, limits) = (KeyBook::default(), limits());
    offer(&mut book, &key(1).cert, Source::Autocrypt).unwrap();
    book.verify(ADA, &key(1).cert.fingerprint, 5000);
    let short = FakeEngine.set_expiry(&key(1), Some(6000), 5000, rng).unwrap();
    assert_eq!(offer(&mut book, &short.cert, Source::Wkd), Ok(Offer::Updated));
    assert_eq!(book.choose(ADA, 5999), Choice::Use { cert: short.cert.clone(), verified: true });
    assert_eq!(book.choose(ADA, 6000), Choice::Expired(6000));
    let gone = FakeEngine.revoke(&short, crate::engine::RevocationReason::Retired, 5500, rng).unwrap();
    assert_eq!(offer(&mut book, &gone.cert, Source::Autocrypt), Ok(Offer::Updated));
    assert_eq!(book.choose(ADA, 5000), Choice::Revoked);
    // An old copy does not bring it back.
    offer(&mut book, &key(1).cert, Source::Import).unwrap();
    assert_eq!(book.choose(ADA, 5000), Choice::Revoked);
    // A dead key is nothing to start with.
    assert_eq!(KeyBook::default().offer(ADA, &gone.cert, Source::Wkd, 5000, &FakeEngine, &limits), Err(Error::Refused("key-not-usable")));
}

#[test]
fn a_key_of_another_address_is_refused() {
    let mut book = KeyBook::default();
    let eve = FakeEngine::key(9, "ada@example.org <eve@example.org>");
    assert_eq!(offer(&mut book, &eve.cert, Source::Import), Err(Error::Refused("user-id")));
    assert_eq!(book, KeyBook::default(), "no empty line is left behind");
}

#[test]
fn verifying_needs_the_key_that_was_seen() {
    let mut book = KeyBook::default();
    offer(&mut book, &key(1).cert, Source::Wkd).unwrap();
    assert!(!book.verify(ADA, &key(2).cert.fingerprint, 1));
    assert!(book.verify(ADA, &key(1).cert.fingerprint, 1));
    book.unverify(ADA);
    assert_eq!(book.choose(ADA, 5000), Choice::Use { cert: key(1).cert, verified: false });
}

fn header(seed: u8) -> Header {
    Header { address: ADA.into(), prefers_encryption: true, key: key(seed).cert.data }
}

#[test]
fn messages_teach_the_book_and_an_old_one_teaches_nothing() {
    let (mut book, limits) = (KeyBook::default(), limits());
    let mut saw = |sent: i64, h: Option<&Header>| book.saw_message(ADA, sent, h, 5000, &FakeEngine, &limits);
    assert_eq!(saw(100, None), Ok(None));
    assert_eq!(saw(1000, Some(&header(1))), Ok(Some(Offer::First)));
    assert_eq!(saw(999, Some(&header(2))), Ok(None), "an older message with another key");
    assert_eq!(saw(1001, Some(&header(2))), Ok(Some(Offer::Changed)));
    assert_eq!(saw(1002, None), Ok(None));
    let contact = book.contact(ADA).unwrap();
    assert_eq!((contact.autocrypt.stamp, contact.autocrypt.last_seen), (1001, 1002));
    assert_eq!(book.contacts().count(), 1);
    // A key for another address than the sender's on the screen is not taken, whatever the message says.
    assert_eq!(book.saw_message("shop@example.com", 2000, Some(&header(3)), 5000, &FakeEngine, &limits), Ok(None));
    assert!(book.contact("shop@example.com").is_none() && used(&book).is_none(), "Ada's changed key still waits");
    // Someone without a key leaves no line.
    book.saw_message("ben@example.org", 1, None, 5000, &FakeEngine, &limits).unwrap();
    assert_eq!(book.contacts().count(), 1);
}

#[test]
fn the_book_survives_its_file() {
    let mut book = KeyBook::default();
    offer(&mut book, &key(1).cert, Source::Autocrypt).unwrap();
    book.verify(ADA, &key(1).cert.fingerprint, 77);
    offer(&mut book, &key(2).cert, Source::Wkd).unwrap();
    book.keep_old(ADA, &key(2).cert.fingerprint);
    offer(&mut book, &key(3).cert, Source::Wkd).unwrap();
    let json = book.to_json(&limits()).unwrap();
    assert_eq!(KeyBook::from_json(&json, &FakeEngine, &limits()), Ok((book, 0)));
}

#[test]
fn a_file_that_was_changed_by_hand_keeps_no_mark_for_another_key() {
    let mut book = KeyBook::default();
    offer(&mut book, &key(1).cert, Source::Autocrypt).unwrap();
    book.verify(ADA, &key(1).cert.fingerprint, 77);
    let json = String::from_utf8(book.to_json(&limits()).unwrap()).unwrap();
    let swapped = json.replace(&STANDARD.encode(&key(1).cert.data), &STANDARD.encode(&key(2).cert.data));
    assert_ne!(json, swapped);
    let (read, lost) = KeyBook::from_json(swapped.as_bytes(), &FakeEngine, &limits()).unwrap();
    assert_eq!((lost, read.choose(ADA, 5000)), (1, Choice::Missing));
}

/// A key that does not read any more (a stricter library, a damaged line) does not make room for a stranger's.
#[test]
fn in_the_place_of_a_key_that_is_lost_no_other_steps_by_itself() {
    let mut book = KeyBook::default();
    offer(&mut book, &key(1).cert, Source::Autocrypt).unwrap();
    book.verify(ADA, &key(1).cert.fingerprint, 77);
    let json = String::from_utf8(book.to_json(&limits()).unwrap()).unwrap();
    let damaged = json.replace(&STANDARD.encode(&key(1).cert.data), "AAAA");
    let (mut read, lost) = KeyBook::from_json(damaged.as_bytes(), &FakeEngine, &limits()).unwrap();
    assert_eq!(lost, 1);
    assert_eq!(read.to_json(&limits()).unwrap(), damaged.as_bytes(), "its line stays in the file");
    assert_eq!(offer(&mut read, &key(2).cert, Source::Gossip), Ok(Offer::Ignored));
    assert_eq!(offer(&mut read, &key(2).cert, Source::Autocrypt), Ok(Offer::Changed));
    assert_eq!(read.choose(ADA, 5000), Choice::Ask { changed: key(2).cert });
    let mut same = read.clone();
    assert!(read.take_changed(ADA, &key(2).cert.fingerprint) && used(&read) == Some(2));
    // The very key comes back: it is the first one again, and its mark has to be given anew.
    assert!(same.keep_old(ADA, &key(2).cert.fingerprint));
    assert_eq!(offer(&mut same, &key(1).cert, Source::Autocrypt), Ok(Offer::First));
    assert_eq!(same.choose(ADA, 5000), Choice::Use { cert: key(1).cert, verified: false });
}

#[test]
fn a_newer_or_foreign_file_is_refused_and_not_read_as_empty() {
    let read = |json: &str| KeyBook::from_json(json.as_bytes(), &FakeEngine, &limits());
    assert_eq!(read(r#"{"format":"azmail.keys","version":2,"people":[]}"#), Err(Error::Refused("key-book-version")));
    for bad in ["", "{}", r#"{"format":"other","version":1,"contacts":[]}"#, r#"{"format":"azmail.keys","version":1}"#] {
        assert_eq!(read(bad), Err(Error::Malformed("key-book")), "{bad}");
    }
}

#[test]
fn a_signature_finds_the_key_in_use_and_the_one_that_waits() {
    let mut book = KeyBook::default();
    offer(&mut book, &key(1).cert, Source::Autocrypt).unwrap();
    offer(&mut book, &key(2).cert, Source::Autocrypt).unwrap();
    assert_eq!(book.with_id(key(1).cert.fingerprint.key_id()).len(), 1);
    assert_eq!(book.with_id(key(2).cert.fingerprint.key_id()).len(), 1);
    assert!(book.with_id(key(3).cert.fingerprint.key_id()).is_empty());
}

#[test]
fn the_cap_of_contacts_holds() {
    let small = Limits { contacts: 1, ..limits() };
    let mut book = KeyBook::default();
    book.offer(ADA, &key(1).cert, Source::Wkd, 5000, &FakeEngine, &small).unwrap();
    let ben = FakeEngine::key(2, "ben@example.org").cert;
    assert!(matches!(book.offer("ben@example.org", &ben, Source::Wkd, 5000, &FakeEngine, &small), Err(Error::TooLarge { .. })));
    assert_eq!(book.offer(ADA, &key(1).cert, Source::Wkd, 5000, &FakeEngine, &small), Ok(Offer::Known));
}
