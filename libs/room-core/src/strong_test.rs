//! Version 2 of AzMeet's keys and records: what a seed derives, the 256-bit safety code, the
//! composite signature, the sealed copy of a room key, and the texts every signature covers. Test
//! seeds only: they count up from a fixed byte and are used nowhere else.

use super::*;
use crate::crypto::{open_key, seal_key, seal_key_v2, verify, Announcement, Identity, RoomKey, SignedRequest};
use azul_crypto::compat::ed25519_verify_strict;

const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const SECRET: &str = "k7qz2m9x4c8v1b6n3r5t0w2y8p";
/// The device id and the X25519 key of the seed 00..1f: the vectors of version 1 (`crypto.rs`).
const DEVICE_A: &str = "400061d5faf0118040fd32ee5d4e0fb91e9244b8ad7899762d2d7fb1af81b259";
const DH_A: &str = "50df25dbb42b6914145052556245fa2f14d0f8d812420131094064569a88556e";

fn seed(first: u8) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = first.wrapping_add(i as u8);
    }
    out
}

fn ada() -> Identity {
    Identity::from_seed_v2(seed(0)).unwrap()
}

fn ben() -> Identity {
    Identity::from_seed_v2(seed(32)).unwrap()
}

fn bytes_of(b64: &str) -> Vec<u8> {
    decode_base64(b64).unwrap()
}

#[test]
fn a_safety_code_shows_256_bits_as_52_characters_in_13_groups_of_four() {
    assert_eq!(SAFETY_BITS, 256);
    assert_eq!(SAFETY_CHARS, 52);
    assert_eq!(
        format_safety(&seed(0)),
        "000g 40r4 0m30 e209 185g r38e 1w81 24gk 2gah c5rr 34d1 p70x 3rfg"
    );
    assert_eq!(format_safety(&[0u8; 32]), vec!["0000"; 13].join(" "));
    assert_eq!(format_safety(&[255u8; 32]), format!("{}zzzg", "zzzz ".repeat(12)));
}

#[test]
fn a_seed_keeps_its_device_id_and_gets_the_keys_of_suite_3() {
    let a = ada();
    assert!(a.is_v2());
    assert_eq!(a.device(), DEVICE_A, "the Ed25519 key of version 1 is the device id");
    assert_eq!(a.dh(), DH_A, "the X25519 key of version 1 still opens the old copies");
    assert_eq!(bytes_of(a.kem()).len(), 1665);
    assert_eq!(bytes_of(a.sig_pk()).len(), 32 + 2592);
    assert_eq!(kem_bundle_len(), 1665);
    assert_eq!(sig_bundle_len(), 2624);
    assert!(is_kem(a.kem()));
    assert!(is_sig_pk(a.device(), a.sig_pk()));
    assert_eq!(&bytes_of(a.sig_pk())[..32], &crate::crypto::unhex32(a.device()).unwrap());
    // The same seed gives the same keys; another seed other ones.
    let again = ada();
    assert_eq!((again.kem(), again.sig_pk()), (a.kem(), a.sig_pk()));
    assert_ne!(ben().kem(), a.kem());
    assert_ne!(ben().sig_pk(), a.sig_pk());
    assert_eq!(format!("{a:?}"), format!("Identity({DEVICE_A})"), "Debug shows no secret");
    // A version 1 identity of the same seed has no keys of suite 3.
    let old = Identity::from_seed(seed(0));
    assert!(!old.is_v2());
    assert_eq!((old.device(), old.kem(), old.sig_pk()), (DEVICE_A, "", ""));
}

#[test]
fn a_key_is_refused_when_it_is_not_the_size_or_the_device_of_suite_3() {
    let a = ada();
    assert!(!is_kem(""));
    assert!(!is_kem(&a.kem()[4..]));
    assert!(!is_kem(a.sig_pk()));
    assert!(!is_sig_pk(a.device(), ""));
    assert!(!is_sig_pk(a.device(), &a.sig_pk()[4..]));
    assert!(!is_sig_pk(ben().device(), a.sig_pk()), "the Ed25519 part is another device");
    assert!(!is_sig_pk("zz", a.sig_pk()));
    assert_eq!(verify_keys_of(a.device(), a.sig_pk()).unwrap().suite, SUITE);
}

#[test]
fn the_safety_code_of_a_member_is_the_one_its_device_shows_and_follows_every_key() {
    let (a, b) = (ada(), ben());
    let code = a.safety_code();
    assert_eq!(code.len(), 13 * 4 + 12);
    assert_eq!(code.split(' ').count(), 13);
    assert!(code.bytes().all(|c| c == b' ' || crate::crypto::ID_ALPHABET.contains(&c)));
    assert_eq!(safety_code(a.device(), a.kem(), a.sig_pk()).as_deref(), Some(code.as_str()));
    assert_ne!(b.safety_code(), code);
    // The code is over both bundles: another KEM bundle or another signature bundle changes it.
    assert_ne!(safety_bits(a.device(), b.kem(), a.sig_pk()), safety_bits(a.device(), a.kem(), a.sig_pk()));
    assert_eq!(safety_bits(a.device(), a.kem(), b.sig_pk()), None, "a bundle of another device");
    assert_eq!(safety_bits("zz", a.kem(), a.sig_pk()), None);
    assert_eq!(safety_bits(a.device(), "", a.sig_pk()), None);
    // 256 bits: the digest is 32 bytes and the shown text carries all of them.
    assert_eq!(safety_bits(a.device(), a.kem(), a.sig_pk()).map(|bits| format_safety(&bits)).as_deref(), Some(code.as_str()));
}

fn text(ts: u64) -> String {
    let a = ada();
    member_input(ROOM, a.device(), a.kem(), a.sig_pk(), Some("c2VhbGVk"), None, ts)
}

#[test]
fn a_composite_signature_is_a_bare_ed25519_signature_and_a_set_and_both_check() {
    let a = ada();
    let t = text(1_760_000_000_000);
    let sig = a.sign_text(&t);
    let (bare, set) = split_sig(&sig).expect("a dot between the two");
    // The service checks the bare part, as the Worker's vectors do.
    assert_eq!(bare.len(), 128);
    let bare_bytes: [u8; 64] = crate::crypto::unhex(bare).unwrap().try_into().unwrap();
    let key: [u8; 32] = crate::crypto::unhex32(a.device()).unwrap();
    assert!(ed25519_verify_strict(&key, t.as_bytes(), &bare_bytes));
    assert!(verify(a.device(), bare, &t), "the version 1 check takes the bare part");
    // The devices check the set. It is about 4.7 KB: 6,300 to 6,500 characters of base64.
    assert!((6200..6600).contains(&set.len()), "{}", set.len());
    assert!(verify_set(a.device(), a.sig_pk(), &sig, &t));
}

#[test]
fn a_set_does_not_verify_for_another_text_key_device_or_domain() {
    let (a, b) = (ada(), ben());
    let t = text(7);
    let sig = a.sign_text(&t);
    assert!(verify_set(a.device(), a.sig_pk(), &sig, &t));
    assert!(!verify_set(a.device(), a.sig_pk(), &sig, &text(8)), "another text");
    assert!(!verify_set(b.device(), b.sig_pk(), &sig, &t), "another device");
    assert!(!verify_set(a.device(), b.sig_pk(), &sig, &t), "keys of another device");
    assert!(!verify_set(a.device(), "", &sig, &t), "no keys");
    // The same set against a text of another label: the domain is part of what was signed.
    let other = t.replacen("azmeet/v2/member", "azmeet/v2/admit", 1);
    assert!(!verify_set(a.device(), a.sig_pk(), &sig, &other));
    // Damage in the set.
    let (bare, set) = split_sig(&sig).unwrap();
    let mut raw = bytes_of(set);
    let last = raw.len() - 1;
    raw[last] ^= 1;
    assert!(!verify_set(a.device(), a.sig_pk(), &format!("{bare}.{}", encode_base64(&raw)), &t));
    assert!(!verify_set(a.device(), a.sig_pk(), &format!("{bare}.!!!"), &t));
}

#[test]
fn the_bare_signature_alone_is_never_taken_from_a_member_with_keys_of_suite_3() {
    let a = ada();
    let t = text(9);
    let sig = a.sign_text(&t);
    let (bare, _) = split_sig(&sig).unwrap();
    assert!(!verify_set(a.device(), a.sig_pk(), bare, &t), "a downgrade to the Ed25519 part");
    assert!(!verify_set(a.device(), a.sig_pk(), &format!("{bare}."), &t));
    assert!(!verify_set(a.device(), a.sig_pk(), &format!(".{bare}"), &t));
    assert!(crate::crypto::verify_member(a.device(), a.sig_pk(), &sig, &t));
    assert!(!crate::crypto::verify_member(a.device(), a.sig_pk(), bare, &t));
    // A member of version 1 has no keys of suite 3: its bare signature is read as before.
    let old = Identity::from_seed(seed(0));
    let v1 = crate::crypto::proof_input(ROOM, "device", "dh");
    assert!(crate::crypto::verify_member(old.device(), "", &old.sign(&v1), &v1));
}

#[test]
fn a_device_of_version_2_signs_the_bare_part_exactly_as_one_of_version_1_does() {
    let (new, old) = (ada(), Identity::from_seed(seed(0)));
    let t = "azmeet/v2/request\nmeet.test\nGET\n/rooms/x\n1\n00";
    assert_eq!(new.sign(t), old.sign(t), "the service checks requests the same way");
    let get = SignedRequest { server: "https://meet.test", method: "GET", path: "/rooms/x", ts: 1, body: b"" };
    assert_eq!(new.request_headers(&get), old.request_headers(&get));
    assert_eq!(new.sign_text(t).split('.').next(), Some(old.sign(t).as_str()));
    assert_eq!(old.sign_text(t), old.sign(t), "a device of version 1 signs bare");
    let peer = Announcement { server: "https://meet.test", room: ROOM, node_id: "n", ticket: "t" };
    assert_eq!(new.sign_peer(peer).split('.').next(), Some(old.sign_peer(peer).as_str()));
    assert_eq!(old.sign_peer(peer).len(), 128);
}

#[test]
fn a_room_key_is_sealed_to_one_member_in_an_envelope_of_suite_3_and_opens_for_that_member_only() {
    let (a, b) = (ada(), ben());
    let key = RoomKey::generate().unwrap();
    let sealed = seal_key_v2(ROOM, &key, 3, a.device(), b.device(), b.kem(), SECRET).unwrap();
    let size = bytes_of(&sealed).len();
    assert!((1700..1900).contains(&size), "about 1,800 bytes, not {size}");
    assert!((2300..2500).contains(&sealed.len()), "about 2,400 characters, not {}", sealed.len());
    assert!(sealed.len() < crate::limits::SEALED_CHARS, "within the limit of a sealed field");
    let (opened, secret) = open_key(&b, ROOM, key.id(), 3, a.device(), &sealed).unwrap();
    assert_eq!(opened.id(), key.id());
    assert_eq!(&*secret, SECRET);
    // Another recipient, and every part of the context.
    assert!(open_key(&a, ROOM, key.id(), 3, a.device(), &sealed).is_err(), "another member");
    assert!(open_key(&b, ROOM, key.id(), 4, a.device(), &sealed).is_err(), "another epoch");
    assert!(open_key(&b, ROOM, key.id(), 3, b.device(), &sealed).is_err(), "another sender");
    assert!(open_key(&b, "0".repeat(26).as_str(), key.id(), 3, a.device(), &sealed).is_err(), "another room");
    assert!(open_key(&b, ROOM, "00".repeat(16).as_str(), 3, a.device(), &sealed).is_err(), "another key id");
    // Two copies of the same key to the same member are not the same bytes.
    assert_ne!(sealed, seal_key_v2(ROOM, &key, 3, a.device(), b.device(), b.kem(), SECRET).unwrap());
    // A device of version 1 does not open it, and a key that is none is refused when sealing.
    let old = Identity::from_seed(seed(32));
    assert!(open_key(&old, ROOM, key.id(), 3, a.device(), &sealed).is_err());
    assert!(seal_key_v2(ROOM, &key, 3, a.device(), b.device(), "", SECRET).is_err());
    assert!(seal_key_v2(ROOM, &key, 3, a.device(), b.device(), a.sig_pk(), SECRET).is_err());
}

#[test]
fn a_copy_sealed_before_version_2_still_opens_for_a_device_of_version_2() {
    let (a, b) = (ada(), ben());
    let key = RoomKey::generate().unwrap();
    let old = seal_key(ROOM, &key, 1, a.device(), b.device(), b.dh(), SECRET).unwrap();
    let (opened, secret) = open_key(&b, ROOM, key.id(), 1, a.device(), &old).unwrap();
    assert_eq!((opened.id(), secret.as_str()), (key.id(), SECRET));
    assert!(open_key(&a, ROOM, key.id(), 1, a.device(), &old).is_err(), "another member");
    assert!(!is_envelope(&bytes_of(&old)));
}

#[test]
fn the_texts_of_version_2_carry_their_label_and_both_key_bundles() {
    assert_eq!(
        member_input("r", "d", "k", "s", Some("c2VhbGVk"), None, 7),
        "azmeet/v2/member\nr\nd\nk\ns\nc2VhbGVk\n\n7"
    );
    assert_eq!(member_input("r", "d", "k", "s", None, Some("Ben"), 7), "azmeet/v2/member\nr\nd\nk\ns\n\nBen\n7");
    assert_eq!(proof_input("r", "d", "k", "s"), "azmeet/v2/proof\nr\nd\nk\ns");
    assert_eq!(admit_input("r", "d", "k", "s"), "azmeet/v2/admit\nr\nd\nk\ns");
    let members = vec!["bb".to_string(), "aa".to_string()];
    assert_eq!(key_input("r", "id", 2, &members), "azmeet/v2/key\nr\nid\n2\naa,bb");
    assert_eq!(
        message_input("r", "m", "k", "Ym9keQ=="),
        "azmeet/v2/msg\nr\nm\nk\nd943bbfe609968a98980bec7c8172bddff70be2a19d185dad68636a1d1421856"
    );
    let peer = Announcement { server: "https://Meet.Example:443/x", room: "r", node_id: "n", ticket: "t" };
    assert_eq!(peer.text(), "azmeet/v3/peer\nmeet.example\nr\nn\nt", "the service by its host, as it calls itself");
    assert_eq!(seal_context("r", "k", 3, "s", "d"), "azmeet/v2/seal\nr\nk\n3\ns\nd");
}

#[test]
fn an_identity_of_version_2_is_kept_as_the_94_byte_seed_file_of_version_1_and_comes_back_whole() {
    let a = ada();
    let json = a.to_secret_json();
    assert_eq!(json.len(), 94, "the keyring secret did not grow: {}", *json);
    assert!(json.contains("\"version\":1"), "an older program reads it too");
    let back = Identity::from_secret_json(&json).unwrap();
    assert!(back.is_v2());
    assert_eq!((back.device(), back.kem(), back.sig_pk()), (a.device(), a.kem(), a.sig_pk()));
    assert_eq!(back.safety_code(), a.safety_code());
    // The file an older program wrote gives the same device and now the keys of version 2.
    let old = Identity::from_seed(seed(32));
    let read = Identity::from_secret_json(&old.to_secret_json()).unwrap();
    assert_eq!(read.device(), old.device());
    assert_eq!(read.dh(), old.dh());
    assert!(read.is_v2() && !old.is_v2());
    assert_eq!(read.sig_pk(), ben().sig_pk(), "the seed alone gives the keys");
}
