//! The claim of a paid drive: the sign-up the token server seals to a checkout's claim key opens
//! with that key, for that checkout, as it was sealed - and with nothing else.

use azul_crypto::{
    hash::{hash_role, HashRole},
    registry::SUITE_STRONG_1024,
    seal::peek,
};
use base64::Engine;

use crate::claim::{claim_context, seal, seal_with, ClaimError, ClaimKey};

/// What a token server seals: the sign-up JSON's bytes.
const SIGNUP: &[u8] = br#"{"drive": {"id": "d_1"}, "drive_token": "dt_f.0.sesame"}"#;

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn unb64(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap()
}

/// A claim key of claim contract v1 (an X25519 key), the form of a checkout begun before the
/// suite 3 key. A new key is never made in this form.
fn legacy_key(fill: u8) -> ClaimKey {
    ClaimKey::from_base64(&b64(&[fill; 32])).unwrap()
}

/// One key of each form.
fn both_forms() -> [ClaimKey; 2] {
    [ClaimKey::generate().unwrap(), legacy_key(9)]
}

#[test]
fn a_sealed_signup_opens_with_its_claim_key_for_its_checkout() {
    for key in both_forms() {
        let sealed = seal(&key.public_base64(), "ck_1", SIGNUP);
        assert_eq!(key.open("ck_1", &sealed).unwrap().as_bytes(), SIGNUP);
        // Each seal is a fresh ephemeral key and nonce: the same sign-up seals differently.
        assert_ne!(sealed, seal(&key.public_base64(), "ck_1", SIGNUP));
    }
}

#[test]
fn a_new_claim_key_is_a_suite_3_key_and_its_sign_up_an_envelope() {
    let key = ClaimKey::generate().unwrap();
    assert!(key.is_strong());
    let public = unb64(&key.public_base64());
    // The suite number (2 bytes), then the public bundle of P-384 and ML-KEM-1024 (97 + 1,568).
    assert_eq!(public.len(), 2 + 1_665);
    assert_eq!(&public[..2], &SUITE_STRONG_1024.0.to_be_bytes());
    let sealed = unb64(&seal(&key.public_base64(), "ck_1", SIGNUP));
    let header = peek(&sealed).expect("the sign-up is an AZX envelope");
    assert_eq!(header.suite, SUITE_STRONG_1024);
}

#[test]
fn a_suite_3_sign_up_is_bound_to_the_context_of_its_checkout() {
    assert_eq!(claim_context("ck_1"), b"azlin-claim-v2\0ck_1");
    assert_ne!(claim_context("ck_1"), claim_context("ck_2"));
}

#[test]
fn a_sealed_signup_of_claim_contract_v1_has_the_layout_of_the_token_server() {
    let key = legacy_key(7);
    let sealed = seal(&key.public_base64(), "ck_1", SIGNUP);
    assert_eq!(key.open("ck_1", &sealed).unwrap().as_bytes(), SIGNUP);
    // eph_pk (32) || nonce (12) || the sign-up and its tag (16).
    assert_eq!(unb64(&sealed).len(), 32 + 12 + SIGNUP.len() + 16);
}

#[test]
fn a_sign_up_does_not_open_with_a_key_of_the_other_form() {
    let [strong, legacy] = both_forms();
    let for_strong = seal(&strong.public_base64(), "ck_1", SIGNUP);
    let for_legacy = seal(&legacy.public_base64(), "ck_1", SIGNUP);
    assert_eq!(legacy.open("ck_1", &for_strong), Err(ClaimError::Open));
    assert_eq!(strong.open("ck_1", &for_legacy), Err(ClaimError::Open));
}

#[test]
fn a_sealed_signup_does_not_open_with_another_claim_key() {
    for (key, other) in [
        (ClaimKey::generate().unwrap(), ClaimKey::generate().unwrap()),
        (legacy_key(1), legacy_key(2)),
    ] {
        let sealed = seal(&key.public_base64(), "ck_1", SIGNUP);
        assert_eq!(other.open("ck_1", &sealed), Err(ClaimError::Open));
    }
}

#[test]
fn a_sealed_signup_does_not_open_for_another_checkout() {
    for key in both_forms() {
        let sealed = seal(&key.public_base64(), "ck_1", SIGNUP);
        for other in ["ck_2", "ck_1 ", "CK_1", ""] {
            assert_eq!(key.open(other, &sealed), Err(ClaimError::Open), "{other:?}");
        }
    }
}

#[test]
fn a_sealed_signup_with_a_flipped_byte_does_not_open() {
    for key in both_forms() {
        let sealed = unb64(&seal(&key.public_base64(), "ck_1", SIGNUP));
        // The header or the ephemeral key, the nonce, the ciphertext, the tag: every part is bound.
        for at in [0, 5, 31, 32, 43, 44, sealed.len() / 2, sealed.len() - 17, sealed.len() - 1] {
            let mut changed = sealed.clone();
            changed[at] ^= 0x01;
            assert_eq!(
                key.open("ck_1", &b64(&changed)),
                Err(ClaimError::Open),
                "byte {at} flipped"
            );
        }
        let mut cut = sealed.clone();
        cut.pop();
        assert_eq!(key.open("ck_1", &b64(&cut)), Err(ClaimError::Open), "a byte short");
    }
}

#[test]
fn what_is_no_sealed_signup_is_refused_before_it_is_opened() {
    for key in both_forms() {
        refuses_what_is_no_sealed_signup(&key);
    }
}

fn refuses_what_is_no_sealed_signup(key: &ClaimKey) {
    // One byte short of an ephemeral key, a nonce and a tag.
    let too_short = b64(&[0u8; 59]);
    for bad in ["", "not base64!", "AAAA", too_short.as_str()] {
        assert!(
            matches!(key.open("ck_1", bad), Err(ClaimError::Malformed(_))),
            "{bad:?}"
        );
    }
    // A sealed sign-up whose ephemeral key is of a small order (all zero) gives no shared
    // secret: it never opens.
    let mut zero = vec![0u8; 32 + 12 + 16 + 4];
    zero[40] = 1;
    assert_eq!(key.open("ck_1", &b64(&zero)), Err(ClaimError::Open));
}

/// What scripts/azlin_claim.py (the mock token server's seal, stdlib Python) answers for
/// `--vector`: the claim secret is the bytes 1..=32, the ephemeral secret 101..=132, the nonce
/// 201..=212.
#[test]
fn a_signup_the_mock_token_server_sealed_opens() {
    let key = ClaimKey::from_base64("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=").unwrap();
    assert_eq!(
        key.public_base64(),
        "B6N8vBQgk8i3VdwbEOhstCY3StFqqFPtC9/AsrhtHHw="
    );
    let sealed = "VxR2nRFr92Q2rnS8eT0sMK0ZA8WaxSc4BcfiaYtBDDbJysvMzc7P0NHS09Q5pJMPjcOP\
                  L6JRCNRLDWdeMTaiu2DPk9ijRPiLqjWgxw7Y2XSnqDEhXIemDIEF3e6FkAn4yqIuEeuR3T\
                  tQIx8jGbsC4ensAW9nTDVTSJYy0hc=";
    assert_eq!(
        key.open("ck_vector", sealed).unwrap(),
        r#"{"drive_token":"dt_f_vector.0.claimed","drive":{"id":"d_vector"}}"#
    );
    // ... and the Rust seal of the same inputs is the same bytes.
    let eph: [u8; 32] = std::array::from_fn(|i| 101 + i as u8);
    let nonce: [u8; 12] = std::array::from_fn(|i| 201 + i as u8);
    assert_eq!(
        seal_with(
            &key.public_base64(),
            "ck_vector",
            br#"{"drive_token":"dt_f_vector.0.claimed","drive":{"id":"d_vector"}}"#,
            eph,
            nonce
        ),
        sealed
    );
}

#[test]
fn a_claim_key_keeps_its_secret_through_the_keyring_and_debug_shows_none() {
    let key = ClaimKey::generate().unwrap();
    let kept = key.to_base64();
    // A suite 3 key is kept as `s3:` and the base64 of its 32-byte seed.
    assert!(kept.starts_with("s3:"), "{kept}");
    assert_eq!(unb64(&kept["s3:".len()..]).len(), 32);
    let back = ClaimKey::from_base64(&kept).unwrap();
    assert!(back.is_strong());
    assert_eq!(back.public_base64(), key.public_base64());
    assert_eq!(back.to_base64(), kept);
    // The checkout's claim_kem: the standard padded base64 of the suite number and the bundle.
    let public = key.public_base64();
    assert!(public.ends_with('='));
    assert_eq!(unb64(&public).len(), 2 + 1_665);
    assert_ne!(public, kept, "the checkout names the public key, never the secret");
    let shown = format!("{key:?}");
    assert!(!shown.contains(kept.as_str()), "{shown}");
    assert!(!shown.contains(&kept["s3:".len()..]), "{shown}");
    assert_bad_keys_refused();
}

#[test]
fn a_claim_key_of_claim_contract_v1_is_read_and_kept_as_it_was() {
    let secret = b64(&[7u8; 32]);
    let key = ClaimKey::from_base64(&secret).unwrap();
    assert!(!key.is_strong());
    assert_eq!(key.to_base64(), secret, "an old checkout's keyring text does not change");
    // The checkout's claim_key: standard padded base64 of the 32-byte public key.
    let public = key.public_base64();
    assert_eq!(public.len(), 44);
    assert!(public.ends_with('='));
    assert_eq!(unb64(&public).len(), 32);
    assert_ne!(public, secret);
    let shown = format!("{key:?}");
    assert!(!shown.contains(secret.as_str()), "{shown}");
    assert_bad_keys_refused();
}

fn assert_bad_keys_refused() {
    let (short, long) = (b64(&[7u8; 31]), b64(&[7u8; 33]));
    let strong_short = format!("s3:{short}");
    for bad in [
        "",
        "AAAA",
        short.as_str(),
        long.as_str(),
        "B6N8vBQgk8i3VdwbEOhs",
        "s3:",
        strong_short.as_str(),
    ] {
        assert!(
            matches!(ClaimKey::from_base64(bad), Err(ClaimError::Malformed(_))),
            "{bad:?}"
        );
    }
}

#[test]
fn a_checkout_names_its_key_in_the_field_of_its_form() {
    let strong = ClaimKey::generate().unwrap();
    let mut body = serde_json::json!({"plan": "x"});
    strong.add_to_request(&mut body);
    assert_eq!(body["claim_kem"], strong.public_base64());
    assert!(body.get("claim_key").is_none(), "no X25519 key goes with a suite 3 key");
    let legacy = legacy_key(3);
    let mut body = serde_json::json!({"plan": "x"});
    legacy.add_to_request(&mut body);
    assert_eq!(body["claim_key"], legacy.public_base64());
    assert!(body.get("claim_kem").is_none());
}

#[test]
fn an_order_is_named_by_a_hash_of_its_public_key() {
    // The entries of before are named by the first 8 bytes of the SHA-256 of the public key.
    let legacy = legacy_key(3);
    let sha = {
        use sha2::{Digest, Sha256};
        Sha256::digest(legacy.public_base64().as_bytes())
    };
    assert_eq!(legacy.name_digest(), sha[..8]);
    // A suite 3 key takes the hash of the role of an id.
    let strong = ClaimKey::generate().unwrap();
    let id = hash_role(HashRole::Id, strong.public_base64().as_bytes()).bytes;
    assert_eq!(strong.name_digest(), id[..8]);
}
