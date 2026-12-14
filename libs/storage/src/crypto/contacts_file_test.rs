//! Suite 4 for the shares of the trusted contacts, and the contact key as a file (crypto audit
//! 2026-12-09, row CRYPTO-D1-12). Every key and code here is a test key.

use azul_crypto::{
    header::{Header, Kind, HEADER_BYTES},
    kem::kem_public_len,
    registry::SUITE_ROOT_1024,
};

use super::*;
use crate::{
    crypto::device::{contact_key_entry, load_contact_key, new_contact_key},
    keyring::{KeyringStore, MemoryKeyring},
    testing::TempDir,
};

/// The tag of the payload of a key file, after the header.
const TAG: &[u8] = b"AZCK";

fn a_share() -> CodeShare {
    CodeShare::split(&RecoveryCode::from_bytes([7u8; RECOVERY_CODE_LEN])).unwrap().remove(1)
}

/// A contact key made as a contact's AzDrive makes it, and its public half.
fn a_contact_key() -> (MemoryKeyring, ContactPublic) {
    let keyring = MemoryKeyring::new();
    let public = new_contact_key(&keyring).unwrap();
    (keyring, public)
}

/// The header a key file of `public` has.
fn header_of(public: &ContactPublic) -> Header {
    Header::new(Kind::KeyRecord, 1, public.suite(), public.0.key_id())
}

/// A key file by hand: the header, the tag, the key's bytes.
fn made(header: &Header, tag: &[u8], key: &[u8]) -> Vec<u8> {
    let mut bytes = header.to_bytes().to_vec();
    bytes.extend_from_slice(tag);
    bytes.extend_from_slice(key);
    bytes
}

/// The file `public` has, made by hand.
fn file_by_hand(public: &ContactPublic) -> Vec<u8> {
    made(&header_of(public), TAG, &public.0.bytes)
}

/// The bytes of a file of a suite 4 key.
fn suite_4_file_len() -> usize {
    HEADER_BYTES + TAG.len() + kem_public_len(SUITE_ROOT_1024).unwrap()
}

#[test]
fn a_new_contact_key_is_a_suite_4_key() {
    let (_keyring, public) = a_contact_key();
    assert_eq!(public.suite(), SUITE_ROOT_1024);
    assert_eq!(public.0.bytes.len(), kem_public_len(SUITE_ROOT_1024).unwrap());
}

#[test]
fn a_share_sealed_to_a_contact_key_is_a_suite_4_envelope_that_only_that_key_opens() {
    let (keyring, public) = a_contact_key();
    let (_other_keyring, other) = a_contact_key();
    let share = a_share();
    let text = seal_share(&share, "Felix, drive Photos", &public).unwrap();
    let bytes = from_hex(text.strip_prefix(SHARE_PREFIX).unwrap()).unwrap();
    assert!(bytes.len() <= MAX_BOX_LEN, "{} bytes", bytes.len());
    let header = peek(&bytes).unwrap();
    assert_eq!(header.suite, SUITE_ROOT_1024, "the envelope is sealed under suite 4");
    assert_eq!(header.key_id.to_hex(), public.id());
    assert_eq!(share_recipient(&text), Some(public.id()));
    let key = load_contact_key(&keyring, &public.id()).unwrap().expect("the contact's keyring has the key");
    let (opened, label) = open_share(&text, &key).unwrap();
    assert_eq!((opened, label.as_str()), (share, "Felix, drive Photos"));
    // The key of another contact does not open it, and has no entry here.
    assert_eq!(load_contact_key(&keyring, &other.id()).unwrap().map(|_| ()), None);
}

#[test]
fn a_share_is_not_sealed_to_a_suite_3_contact_key_any_more() {
    let key = MemberKey::generate().unwrap();
    let old = ContactPublic::of_key(&key).unwrap();
    assert_eq!(old.suite(), SUITE_STRONG_1024);
    let refused = seal_share(&a_share(), "Felix", &old).unwrap_err();
    assert!(
        matches!(&refused, CryptoError::Unsupported(why) if why.contains("suite 4") && why.contains("suite 3")),
        "{refused:?}"
    );
}

/// What the version before wrote: a share sealed to a suite 3 contact key, and the keyring entry of
/// that key. Both are still read; neither is written again.
#[test]
fn the_shares_and_the_keys_of_the_version_before_still_open() {
    let key = MemberKey::generate().unwrap();
    let public = ContactPublic::of_key(&key).unwrap();
    let share = a_share();
    let json = format!(r#"{{"v":1,"share":"{}","label":"Felix"}}"#, to_hex(&share.to_bytes()));
    let sealed =
        seal_to(&Policy::strongest(), &public.0, &envelope_context(KIND_SHARE), json.as_bytes(), &mut OsRng)
            .unwrap();
    assert_eq!(peek(&sealed).unwrap().suite, SUITE_STRONG_1024);
    let text = format!("{SHARE_PREFIX}{}", to_hex(&sealed));
    // The entry as the version before kept it: the key's bytes and its id.
    let keyring = MemoryKeyring::new();
    let entry = format!(
        r#"{{"kind":"contact-key","key":"{}","member":"{}"}}"#,
        to_hex(&key.to_bytes()),
        public.id()
    );
    keyring.set(&contact_key_entry(&public.id()), &entry).unwrap();
    assert_eq!(share_recipient(&text), Some(public.id()));
    let loaded = load_contact_key(&keyring, &public.id()).unwrap().expect("the old entry is read");
    let (opened, label) = open_share(&text, &loaded).unwrap();
    assert_eq!((opened, label.as_str()), (share.clone(), "Felix"));
    // The reply of a contact to a recovery request is sealed to the request's key, as before.
    let reply = seal_reply(&share, &public).unwrap();
    assert_eq!(open_reply(&reply, &key).unwrap(), share);
}

#[test]
fn a_contact_key_file_round_trips_and_has_the_size_of_a_suite_4_key() {
    let (_keyring, public) = a_contact_key();
    let file = contact_key_file(&public).unwrap();
    assert_eq!(file.len(), suite_4_file_len());
    assert_eq!(file, file_by_hand(&public), "the layout is the header, the tag, the key");
    assert_eq!(contact_key_from_file(&file).unwrap(), public);
    // Whatever the file is read from, the key opens a share sealed to it.
    let again = contact_key_from_file(&file).unwrap();
    assert_eq!(again.id(), public.id());
}

#[test]
fn the_cap_of_a_key_file_fits_a_suite_4_key_and_not_much_more() {
    let cap = max_key_file_bytes();
    assert!(cap >= suite_4_file_len(), "cap {cap}");
    assert!(cap <= suite_4_file_len() + 2048, "cap {cap}");
}

#[test]
fn a_file_over_the_cap_is_refused_with_its_size_and_the_cap() {
    let cap = max_key_file_bytes();
    let refused = contact_key_from_file(&vec![0u8; cap + 1]).unwrap_err();
    assert_eq!(refused, KeyFileError::TooLarge { len: cap as u64 + 1, cap });
    assert_eq!(refused.code(), "contact-file-too-large");
    let words = refused.to_string();
    assert!(words.contains(&(cap + 1).to_string()) && words.contains(&cap.to_string()), "{words}");
}

#[test]
fn a_file_that_is_cut_short_is_refused_with_what_it_has_and_what_it_needs() {
    let (_keyring, public) = a_contact_key();
    let file = file_by_hand(&public);
    for have in [0usize, 2, 10, HEADER_BYTES - 1, HEADER_BYTES + 2, HEADER_BYTES + TAG.len() + 100, file.len() - 1] {
        let refused = contact_key_from_file(&file[..have]).unwrap_err();
        assert!(
            matches!(refused, KeyFileError::Truncated { have: h, want } if h == have && want == suite_4_file_len()),
            "{have} bytes: {refused:?}"
        );
        assert_eq!(refused.code(), "contact-file-truncated");
    }
}

#[test]
fn a_file_of_another_suite_is_refused_and_names_the_suite() {
    let key = MemberKey::generate().unwrap();
    let old = ContactPublic::of_key(&key).unwrap();
    let refused = contact_key_from_file(&file_by_hand(&old)).unwrap_err();
    assert_eq!(refused, KeyFileError::OtherSuite { found: 3 });
    assert_eq!(refused.code(), "contact-file-other-suite");
    let words = refused.to_string();
    assert!(words.contains("suite 3") && words.contains("suite 4"), "{words}");
}

#[test]
fn a_file_of_a_newer_layout_is_refused_and_names_both_versions() {
    let (_keyring, public) = a_contact_key();
    let newer = Header::new(Kind::KeyRecord, 2, public.suite(), public.0.key_id());
    let refused = contact_key_from_file(&made(&newer, TAG, &public.0.bytes)).unwrap_err();
    assert_eq!(refused, KeyFileError::NewerVersion { found: 2, newest: 1 });
    assert_eq!(refused.code(), "contact-file-newer-version");
    let words = refused.to_string();
    assert!(words.contains('2') && words.contains('1'), "{words}");
}

#[test]
fn a_file_that_is_no_contact_key_file_is_refused() {
    let (_keyring, public) = a_contact_key();
    let size = suite_4_file_len();
    // Another magic, another kind of record, another tag.
    let text = vec![b'x'; size];
    let other_kind = Header::new(Kind::Envelope, 1, public.suite(), public.0.key_id());
    let tagged = made(&header_of(&public), b"NOPE", &public.0.bytes);
    for bytes in [text, made(&other_kind, TAG, &public.0.bytes), tagged] {
        let refused = contact_key_from_file(&bytes).unwrap_err();
        assert_eq!(refused, KeyFileError::NotAKeyFile);
        assert_eq!(refused.code(), "contact-file-not-a-key-file");
    }
}

#[test]
fn a_file_whose_key_is_not_the_key_it_names_or_that_has_more_bytes_is_refused_as_damaged() {
    let (_keyring, public) = a_contact_key();
    let mut flipped = file_by_hand(&public);
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0x55;
    let mut longer = file_by_hand(&public);
    longer.push(0);
    for bytes in [flipped, longer] {
        let refused = contact_key_from_file(&bytes).unwrap_err();
        assert!(matches!(refused, KeyFileError::Damaged(_)), "{refused:?}");
        assert_eq!(refused.code(), "contact-file-damaged");
    }
}

#[test]
fn a_key_file_on_disk_round_trips_and_a_file_over_the_cap_is_refused_before_it_is_read() {
    let dir = TempDir::create();
    let (_keyring, public) = a_contact_key();
    let path = dir.path().join(format!("friend.{KEY_FILE_EXTENSION}"));
    write_contact_key_file(&path, &public).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), suite_4_file_len() as u64);
    assert_eq!(read_contact_key_file(&path).unwrap(), public);
    // A file of 4 GiB (a sparse file: it takes no room) is refused from its length alone.
    let big = dir.path().join("big");
    std::fs::File::create(&big).unwrap().set_len(1 << 32).unwrap();
    let refused = read_contact_key_file(&big).unwrap_err();
    assert_eq!(refused, KeyFileError::TooLarge { len: 1 << 32, cap: max_key_file_bytes() });
    let missing = read_contact_key_file(&dir.path().join("none")).unwrap_err();
    assert!(matches!(missing, KeyFileError::Io(_)), "{missing:?}");
}

#[test]
fn only_a_suite_4_key_is_written_as_a_key_file() {
    let key = MemberKey::generate().unwrap();
    let old = ContactPublic::of_key(&key).unwrap();
    let refused = contact_key_file(&old).unwrap_err();
    assert_eq!(refused, KeyFileError::OtherSuite { found: 3 });
}
