//! The AZD1 drop and the AZC1 contact box of version 1: the vector the Email Worker and
//! `scripts/azlin_drop.py` check too, and the round trips and refusals of both readers.

use super::*;
use crate::compat::x25519_public_of;
use crate::vectors::{decode_hex, encode_hex};

/// `examples/azlin-mail-worker/test/azd1-vector.json`: fixed keys and nonce (never fixed for real mail).
const DROP_SECRET: &str = "404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f";
const DROP_PUBLIC: &str = "79a631eede1bf9c98f12032cdeadd0e7a079398fc786b88cc846ec89af85a51a";
const DROP_KEY_ID: &str = "1800bf02a5fe11e0c6ae34f454d57640";
const EPHEMERAL_SECRET: &str = "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f";
const EPHEMERAL_PUBLIC: &str = "493e82fc74464a59268817623d2053c5eb8e2cc4a988b4fee179ec6b010d531d";
const NONCE: &str = "a0a1a2a3a4a5a6a7a8a9aaab";
const DRIVE: &str = "d_azd1_vector";
const OBJECT_KEY: &str = ".azlin/drop/000102030405060708090a0b0c0d0e0f";
const PLAINTEXT: &str = "7b2276223a312c227265636569766564223a313739313631393230302c22666f6c646572223a22496e626f78227d0a46726f6d3a20416c696365204578616d706c65203c616c696365406578616d706c652e636f6d3e0d0a546f3a20626f62406578616d706c652e6f72670d0a5375626a6563743a20415a4431207465737420766563746f720d0a446174653a205361742c203130204f637420323032362030383a30303a3030202b303030300d0a4d6573736167652d49443a203c617a64312d766563746f72406578616d706c652e636f6d3e0d0a0d0a48656c6c6f2066726f6d2074686520415a4431207465737420766563746f722e0d0a";
const SEALED: &str = "415a4431011800bf02a5fe11e0c6ae34f454d57640493e82fc74464a59268817623d2053c5eb8e2cc4a988b4fee179ec6b010d531da0a1a2a3a4a5a6a7a8a9aaab3cb5c6db97921d58c127b58d511760b3ae21a4a0943bdaaabdcb06390a5d1e1e02277f2b54b5635d1d51c70da654f2f5b73e50288b828cc9cd3323708c75dbe73c7df1b12fee3518cefd12f01cc300a75401bf01d9fd5a9c40cfb8f9d553a2913550321234e04bc6639207677508321e9265aa6f725a63a3a1da0a3b17bdc6ebeab42a8d423cc37e99d2a57004ca787640a724e854336dd1415afd1879ac09c5d30e56a3c76b08f93271e2b60a012ede4e89cf252b8911eed0106800e576ccc63642667009a11fa13e266bcf6adc3b8789477de1d7721812192eca4f27a232de2e7f56a96f55c06dbcca24417d9faa861591ac97f202ea47f1bd4c25e905cf1a7d856f5584cedf30a7c6";

/// The bytes of a header line of the vector: the magic, the version, the key id, the ephemeral
/// public key, the nonce.
const HEADER_BYTES: usize = 4 + 1 + 16 + 32 + 12;

fn array<const N: usize>(hex: &str) -> [u8; N] {
    decode_hex(hex).unwrap().try_into().unwrap()
}

/// The associated data of a drop: the header, then the drive and the object key, each with its
/// length (4 bytes, little endian) in front.
fn drop_aad(header: &[u8]) -> Vec<u8> {
    let mut aad = header.to_vec();
    for part in [DRIVE, OBJECT_KEY] {
        aad.extend_from_slice(&(part.len() as u32).to_le_bytes());
        aad.extend_from_slice(part.as_bytes());
    }
    aad
}

#[test]
fn the_drop_key_and_its_id_are_the_vectors() {
    let secret: [u8; 32] = array(DROP_SECRET);
    assert_eq!(encode_hex(&x25519_public_of(&secret)), DROP_PUBLIC);
    assert_eq!(encode_hex(&azlin_drop_v1_key_id(&array(DROP_PUBLIC))), DROP_KEY_ID);
    assert_eq!(encode_hex(&x25519_public_of(&array(EPHEMERAL_SECRET))), EPHEMERAL_PUBLIC);
}

#[test]
fn the_reader_opens_the_drop_the_worker_made() {
    let sealed = decode_hex(SEALED).unwrap();
    let (header, body) = sealed.split_at(HEADER_BYTES);
    let plain = open_azlin_drop_v1(&array(DROP_SECRET), &array(EPHEMERAL_PUBLIC), &array(NONCE), &drop_aad(header), body).unwrap();
    assert_eq!(encode_hex(&plain), PLAINTEXT);
}

#[test]
fn the_test_sealer_makes_the_bytes_of_the_vector() {
    let sealed = decode_hex(SEALED).unwrap();
    let (header, body) = sealed.split_at(HEADER_BYTES);
    let made = legacy_seal_azlin_drop_v1(&array(EPHEMERAL_SECRET), &array(DROP_PUBLIC), &array(NONCE), &drop_aad(header), &decode_hex(PLAINTEXT).unwrap()).unwrap();
    assert_eq!(made, body);
}

#[test]
fn a_drop_opens_only_for_its_key_its_place_and_its_bytes() {
    let sealed = decode_hex(SEALED).unwrap();
    let (header, body) = sealed.split_at(HEADER_BYTES);
    let (secret, ephemeral, nonce) = (array(DROP_SECRET), array(EPHEMERAL_PUBLIC), array(NONCE));
    let other = [7u8; 32];
    assert_eq!(open_azlin_drop_v1(&other, &ephemeral, &nonce, &drop_aad(header), body), Err(CryptoError::AuthFailed));
    let mut moved = drop_aad(header);
    moved.push(1);
    assert_eq!(open_azlin_drop_v1(&secret, &ephemeral, &nonce, &moved, body), Err(CryptoError::AuthFailed));
    let mut changed = body.to_vec();
    changed[3] ^= 1;
    assert_eq!(open_azlin_drop_v1(&secret, &ephemeral, &nonce, &drop_aad(header), &changed), Err(CryptoError::AuthFailed));
    // A public key of low order gives no shared secret.
    assert_eq!(open_azlin_drop_v1(&secret, &[0u8; 32], &nonce, &drop_aad(header), body), Err(CryptoError::BadKey("x25519-non-contributory")));
    assert_eq!(
        legacy_seal_azlin_drop_v1(&array(EPHEMERAL_SECRET), &[0u8; 32], &nonce, b"", b"x"),
        Err(CryptoError::BadKey("x25519-non-contributory"))
    );
}

const SHARE_CONTEXT: &str = "Azlin 2026-10-10 trusted contacts: share sealed to a contact";
const REPLY_CONTEXT: &str = "Azlin 2026-10-10 trusted contacts: share sealed to a request";

#[test]
fn a_contact_box_round_trips_and_belongs_to_its_kind_its_key_and_its_bytes() {
    // Throw-away keys of this test, never used for anything else.
    let (recipient, ephemeral, nonce) = ([0x11u8; 32], [0x22u8; 32], [0x33u8; 24]);
    let to = x25519_public_of(&recipient);
    let aad = b"AZC1 test header";
    let sealed = legacy_seal_azlin_contact_box_v1(SHARE_CONTEXT, &ephemeral, &to, &nonce, aad, b"a share").unwrap();
    assert_eq!(sealed.len(), 7 + 16);
    let eph_public = x25519_public_of(&ephemeral);
    assert_eq!(&*open_azlin_contact_box_v1(SHARE_CONTEXT, &recipient, &eph_public, &nonce, aad, &sealed).unwrap(), b"a share");
    // The kind's context is part of the key: a share does not open as a reply.
    assert_eq!(open_azlin_contact_box_v1(REPLY_CONTEXT, &recipient, &eph_public, &nonce, aad, &sealed), Err(CryptoError::AuthFailed));
    assert_eq!(open_azlin_contact_box_v1(SHARE_CONTEXT, &[0x44u8; 32], &eph_public, &nonce, aad, &sealed), Err(CryptoError::AuthFailed));
    assert_eq!(open_azlin_contact_box_v1(SHARE_CONTEXT, &recipient, &eph_public, &nonce, b"other", &sealed), Err(CryptoError::AuthFailed));
    let mut changed = sealed.clone();
    changed[0] ^= 1;
    assert_eq!(open_azlin_contact_box_v1(SHARE_CONTEXT, &recipient, &eph_public, &nonce, aad, &changed), Err(CryptoError::AuthFailed));
    assert_eq!(open_azlin_contact_box_v1(SHARE_CONTEXT, &recipient, &[0u8; 32], &nonce, aad, &sealed), Err(CryptoError::BadKey("x25519-non-contributory")));
}

#[test]
fn the_contact_box_key_is_the_blake3_key_of_the_secret_and_both_public_keys() {
    // The key is made again by hand from the roles of the crate: the shared secret of the two
    // keys, the ephemeral public key and the recipient's, under the kind's context.
    let (recipient, ephemeral, nonce) = ([0x55u8; 32], [0x66u8; 32], [0x77u8; 24]);
    let (to, eph_public) = (x25519_public_of(&recipient), x25519_public_of(&ephemeral));
    let shared = *x25519_shared(&ephemeral, &to).unwrap();
    assert_eq!(shared, *x25519_shared(&recipient, &eph_public).unwrap(), "both sides give one secret");
    let mut ikm = shared.to_vec();
    ikm.extend_from_slice(&eph_public);
    ikm.extend_from_slice(&to);
    let key = crate::kdf::blake3_derive_key(SHARE_CONTEXT, &ikm);
    let by_hand = aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, &*key, &nonce, b"aad", b"plain").unwrap();
    assert_eq!(legacy_seal_azlin_contact_box_v1(SHARE_CONTEXT, &ephemeral, &to, &nonce, b"aad", b"plain").unwrap(), by_hand);
}
