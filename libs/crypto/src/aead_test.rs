//! AEAD: the published vectors, the round trip, and what must fail.

use super::*;
use crate::rng::testing::SeqRng;
use crate::vectors::with_prefix;

#[test]
fn xchacha20_poly1305_matches_the_draft_appendix() {
    let kat = &with_prefix("xchacha20poly1305")[0];
    let (key, nonce, aad) = (kat.bytes("key").unwrap(), kat.bytes("nonce").unwrap(), kat.bytes("aad").unwrap());
    let (plain, sealed) = (kat.bytes("plaintext").unwrap(), kat.bytes("sealed").unwrap());
    assert_eq!(aead_seal_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &nonce, &aad, &plain).unwrap(), sealed);
    assert_eq!(*aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, &key, &nonce, &aad, &sealed).unwrap(), plain);
}

#[test]
fn aes_256_gcm_matches_the_gcm_spec_case() {
    let kat = &with_prefix("aes256gcm")[0];
    let (key, nonce, aad) = (kat.bytes("key").unwrap(), kat.bytes("nonce").unwrap(), kat.bytes("aad").unwrap());
    let (plain, sealed) = (kat.bytes("plaintext").unwrap(), kat.bytes("sealed").unwrap());
    assert_eq!(aead_seal_with_nonce(AeadAlg::Aes256Gcm, &key, &nonce, &aad, &plain).unwrap(), sealed);
    assert_eq!(*aead_open_with_nonce(AeadAlg::Aes256Gcm, &key, &nonce, &aad, &sealed).unwrap(), plain);
}

#[test]
fn the_role_calls_round_trip_with_a_random_nonce() {
    let limits = Limits::default();
    let key = [3u8; 32];
    for alg in [AeadAlg::XChaCha20Poly1305, AeadAlg::Aes256Gcm] {
        let mut rng = SeqRng::counting(1, 64);
        let blob = aead_seal(alg, &key, b"ad", b"secret", &limits, &mut rng).unwrap();
        assert_eq!(blob.len(), alg.nonce_len() + 6 + TAG_BYTES);
        assert_eq!(&*aead_open(alg, &key, b"ad", &blob, &limits).unwrap(), b"secret");
        assert_eq!(aead_open(alg, &key, b"other", &blob, &limits), Err(CryptoError::AuthFailed));
        let mut bad = blob.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert_eq!(aead_open(alg, &key, b"ad", &bad, &limits), Err(CryptoError::AuthFailed));
        assert_eq!(aead_open(alg, &[4u8; 32], b"ad", &blob, &limits), Err(CryptoError::AuthFailed));
    }
}

#[test]
fn bad_sizes_are_errors_not_panics() {
    let limits = Limits::default();
    let mut rng = SeqRng::counting(0, 64);
    assert_eq!(aead_seal(AeadAlg::XChaCha20Poly1305, &[0u8; 31], b"", b"x", &limits, &mut rng), Err(CryptoError::BadKey("aead-key-length")));
    assert!(aead_open(AeadAlg::XChaCha20Poly1305, &[0u8; 32], b"", &[0u8; 10], &limits).is_err());
    assert!(aead_open(AeadAlg::XChaCha20Poly1305, &[0u8; 32], b"", &[0u8; 24 + 15], &limits).is_err());
    assert!(aead_open_with_nonce(AeadAlg::Aes256Gcm, &[0u8; 32], &[0u8; 11], b"", &[0u8; 32]).is_err());
    let small = Limits { max_plaintext: 4, ..Limits::default() };
    assert!(matches!(aead_seal(AeadAlg::XChaCha20Poly1305, &[0u8; 32], b"", b"12345", &small, &mut rng), Err(CryptoError::TooLarge { .. })));
}

#[test]
fn ids_round_trip() {
    assert_eq!(AeadAlg::from_id(AeadAlg::Aes256Gcm.id()), Ok(AeadAlg::Aes256Gcm));
    assert_eq!(AeadAlg::from_id(AeadAlg::XChaCha20Poly1305.id()), Ok(AeadAlg::XChaCha20Poly1305));
    assert_eq!(AeadAlg::from_id(AlgId(50)), Err(CryptoError::UnknownAlg(50)));
}
