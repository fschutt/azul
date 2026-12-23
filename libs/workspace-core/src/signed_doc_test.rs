//! The key that is made once and stays in the key store, and what a changed file or a bad key comes to.

use azul_crypto::rng::testing::SeqRng;

use super::*;
use crate::key_store::MemoryKeyStore;

const DOMAIN: &str = "azlin-a-document-v1";

fn rng() -> SeqRng {
    SeqRng::counting(9, 16_384)
}

#[test]
fn the_key_is_made_once_and_reads_back_from_its_text() {
    let store = MemoryKeyStore::new();
    assert!(stored_signing_keys(&store).expect("asked").is_none(), "asking makes no key");
    let (first, made) = signing_keys(&store, &mut rng()).expect("a key");
    assert!(made);
    let (second, made) = signing_keys(&store, &mut SeqRng::counting(77, 16_384)).expect("the same key");
    assert!(!made);
    assert_eq!(second.verify_keys(), first.verify_keys());
    assert_eq!(keys_of_text(&keys_text(&first)).expect("read back").verify_keys(), first.verify_keys());
    assert_eq!(store.names(), [SIGNING_KEY_NAME.to_string()]);
}

#[test]
fn text_in_the_key_store_that_is_no_key_is_refused_and_not_replaced() {
    let store = MemoryKeyStore::new();
    for text in ["nothing", "x:AAAA", "5:@@@@", "5:AAAA"] {
        store.put(SIGNING_KEY_NAME, &Secret::new(text)).expect("kept");
        assert_eq!(signing_keys(&store, &mut rng()).map(|_| ()).expect_err(text).key, "azworkspace-runners-sign-failed", "{text}");
        assert_eq!(store.get(SIGNING_KEY_NAME).expect("asked").expect("kept").expose(), text, "the key of the user is not replaced");
    }
}

#[test]
fn a_document_opens_with_the_public_key_and_not_after_a_change() {
    let (public, keys) = sig::sig_keygen(sig::default_suite(false), &mut rng()).expect("a pair");
    let policy = Policy::default();
    let mut signed = sign_document(b"a document", 1, DOMAIN, &policy, &keys, &mut rng()).expect("signed");
    let public = PublicKeyFile::of(&public).keys().expect("the public key");
    assert_eq!(open_document(&signed, DOMAIN, &policy, &public).expect("verified"), b"a document");
    signed.document = STANDARD.encode(b"a documenT");
    assert_eq!(open_document(&signed, DOMAIN, &policy, &public).expect_err("changed").key, "azworkspace-runners-settings-unverified");
    signed.signatures.clear();
    assert_eq!(open_document(&signed, DOMAIN, &policy, &public).expect_err("no signature").key, "azworkspace-runners-settings-unverified");
    let big = vec![b'x'; MAX_SETTINGS_BYTES + 1];
    assert_eq!(sign_document(&big, 1, DOMAIN, &policy, &keys, &mut rng()).expect_err("too big").key, "azworkspace-runners-settings-too-big");
}

#[test]
fn a_public_key_file_of_another_layout_is_refused() {
    let (public, _keys) = sig::sig_keygen(sig::default_suite(false), &mut rng()).expect("a pair");
    let mut file = PublicKeyFile::of(&public);
    assert_eq!(file.keys().expect("read"), public);
    file.header.fmt_ver = KEY_FILE_FMT + 1;
    assert_eq!(file.keys().expect_err("too new").key, "azworkspace-runners-settings-bad");
    let mut file = PublicKeyFile::of(&public);
    file.parts[0].public = "@@@".to_string();
    assert_eq!(file.keys().expect_err("not base64").key, "azworkspace-runners-settings-bad");
}
