//! The claim seal of a paid checkout (CLAIM CONTRACT v1, AZLINSEC17).
//!
//! The app makes an X25519 key pair for each checkout and sends the public half as `claim_key` with
//! `POST /v1/checkout`. On approval the token server builds the signup response, seals it to that
//! key and keeps only the sealed text (`signup_handoff`), so the drive token never rests in
//! plaintext and only the app that started the checkout can open it (D37):
//!
//! ```text
//! eph     = a fresh X25519 secret
//! shared  = X25519(eph, claim_pk)
//! key     = HKDF-SHA256(ikm = shared, salt = eph_pk || claim_pk, info = "azlin-claim-v1"), 32 bytes
//! nonce   = 12 random bytes
//! ct      = ChaCha20Poly1305(key, nonce, plaintext = the signup JSON, aad = the checkout id)
//! sealed  = standard padded base64(eph_pk[32] || nonce[12] || ct)
//! ```

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use x25519_dalek_v2::{x25519, X25519_BASEPOINT_BYTES};

/// HKDF's `info` of the claim seal.
pub const INFO: &[u8] = b"azlin-claim-v1";

/// The length of an X25519 key and of the derived ChaCha20Poly1305 key.
pub const KEY_LEN: usize = 32;

/// The length of the ChaCha20Poly1305 nonce.
pub const NONCE_LEN: usize = 12;

/// The length of the Poly1305 tag at the end of the ciphertext.
pub const TAG_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ClaimError {
    #[error("a claim key is the standard base64 of a 32-byte X25519 public key")]
    BadKey,
    #[error("the claim key is a low-order point: nothing sealed to it stays secret")]
    WeakKey,
    #[error("a sealed signup is the base64 of eph_pk[32] || nonce[12] || ciphertext")]
    Malformed,
    #[error("the sealed signup does not open with this key for this checkout")]
    Open,
}

/// A fixed scalar for the low-order test of a claim key: X25519 maps a small-order point to zero
/// under every clamped scalar, and a point of large order to zero under none but multiples of the
/// group order (this one is not).
const PROBE: [u8; KEY_LEN] = [0x5a; KEY_LEN];

/// The 32 bytes of a claim key: standard base64 (padding optional), never a low-order point.
pub fn parse_key(b64: &str) -> Result<[u8; KEY_LEN], ClaimError> {
    let raw = crate::b64_decode(b64.trim()).ok_or(ClaimError::BadKey)?;
    let key: [u8; KEY_LEN] = raw.try_into().map_err(|_| ClaimError::BadKey)?;
    if x25519(PROBE, key) == [0u8; KEY_LEN] {
        return Err(ClaimError::WeakKey);
    }
    Ok(key)
}

/// The public half of a claim secret (the app side and the tests).
pub fn public_key(secret: &[u8; KEY_LEN]) -> [u8; KEY_LEN] {
    x25519(*secret, X25519_BASEPOINT_BYTES)
}

/// A fresh claim key pair `(secret, public)` (the app side and the tests).
pub fn generate() -> ([u8; KEY_LEN], [u8; KEY_LEN]) {
    let mut secret = [0u8; KEY_LEN];
    crate::random_bytes(&mut secret);
    (secret, public_key(&secret))
}

/// Seals `signup` (the signup JSON's UTF-8 bytes) for the holder of `claim_pk`, bound to the
/// checkout: a fresh ephemeral key and nonce each time.
pub fn seal(
    claim_pk: &[u8; KEY_LEN],
    checkout_id: &str,
    signup: &[u8],
) -> Result<String, ClaimError> {
    let mut eph = [0u8; KEY_LEN];
    crate::random_bytes(&mut eph);
    let mut nonce = [0u8; NONCE_LEN];
    crate::random_bytes(&mut nonce);
    seal_with(eph, nonce, claim_pk, checkout_id, signup)
}

/// [`seal`] with a given ephemeral secret and nonce.
fn seal_with(
    eph: [u8; KEY_LEN],
    nonce: [u8; NONCE_LEN],
    claim_pk: &[u8; KEY_LEN],
    checkout_id: &str,
    signup: &[u8],
) -> Result<String, ClaimError> {
    let shared = x25519(eph, *claim_pk);
    if shared == [0u8; KEY_LEN] {
        return Err(ClaimError::WeakKey);
    }
    let eph_pk = x25519(eph, X25519_BASEPOINT_BYTES);
    let payload = Payload {
        msg: signup,
        aad: checkout_id.as_bytes(),
    };
    let ct = cipher(&shared, &eph_pk, claim_pk)?
        .encrypt(Nonce::from_slice(&nonce), payload)
        .map_err(|_| ClaimError::Malformed)?;
    let mut out = Vec::with_capacity(KEY_LEN + NONCE_LEN + ct.len());
    out.extend_from_slice(&eph_pk);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(crate::b64(&out))
}

/// The AEAD of one seal: its key is HKDF-SHA256(ikm = shared, salt = eph_pk || claim_pk, info =
/// [`INFO`]).
fn cipher(
    shared: &[u8; KEY_LEN],
    eph_pk: &[u8; KEY_LEN],
    claim_pk: &[u8; KEY_LEN],
) -> Result<ChaCha20Poly1305, ClaimError> {
    let mut salt = [0u8; 2 * KEY_LEN];
    salt[..KEY_LEN].copy_from_slice(eph_pk);
    salt[KEY_LEN..].copy_from_slice(claim_pk);
    let hk = hkdf::Hkdf::<sha2_v010::Sha256>::new(Some(&salt), shared);
    let mut key = [0u8; KEY_LEN];
    // 32 bytes is a valid HKDF-SHA256 output (at most 255 * 32); an error makes no key
    hk.expand(INFO, &mut key)
        .map_err(|_| ClaimError::Malformed)?;
    Ok(ChaCha20Poly1305::new(Key::from_slice(&key)))
}

/// Opens what [`seal`] made: the signup JSON's bytes, if `claim_secret` is the key the checkout
/// was created with and `checkout_id` is that checkout.
pub fn open(
    claim_secret: &[u8; KEY_LEN],
    checkout_id: &str,
    sealed: &str,
) -> Result<Vec<u8>, ClaimError> {
    let raw = crate::b64_decode(sealed.trim()).ok_or(ClaimError::Malformed)?;
    if raw.len() < KEY_LEN + NONCE_LEN + TAG_LEN {
        return Err(ClaimError::Malformed);
    }
    let (eph_pk, rest) = raw.split_at(KEY_LEN);
    let (nonce, ct) = rest.split_at(NONCE_LEN);
    let eph_pk: [u8; KEY_LEN] = eph_pk.try_into().map_err(|_| ClaimError::Malformed)?;
    let shared = x25519(*claim_secret, eph_pk);
    if shared == [0u8; KEY_LEN] {
        return Err(ClaimError::Open);
    }
    let payload = Payload {
        msg: ct,
        aad: checkout_id.as_bytes(),
    };
    cipher(&shared, &eph_pk, &public_key(claim_secret))?
        .decrypt(Nonce::from_slice(nonce), payload)
        .map_err(|_| ClaimError::Open)
}

/// Seals a secret only its writer reads back (the token server's drive pool): ChaCha20Poly1305
/// under `key` with a random nonce and `aad` bound; standard base64(nonce[12] || ct).
pub fn seal_secret(key: &[u8; KEY_LEN], aad: &[u8], plaintext: &[u8]) -> String {
    let mut nonce = [0u8; NONCE_LEN];
    crate::random_bytes(&mut nonce);
    let payload = Payload {
        msg: plaintext,
        aad,
    };
    // ChaCha20Poly1305 refuses only messages past 256 GiB; then the text is the nonce alone,
    // which open_secret refuses (too short): nothing opens, nothing panics
    let ct = ChaCha20Poly1305::new(Key::from_slice(key))
        .encrypt(Nonce::from_slice(&nonce), payload)
        .unwrap_or_default();
    let mut out = nonce.to_vec();
    out.extend_from_slice(&ct);
    crate::b64(&out)
}

/// Opens what [`seal_secret`] made with the same key and `aad`.
pub fn open_secret(key: &[u8; KEY_LEN], aad: &[u8], sealed: &str) -> Result<Vec<u8>, ClaimError> {
    let raw = crate::b64_decode(sealed.trim()).ok_or(ClaimError::Malformed)?;
    if raw.len() < NONCE_LEN + TAG_LEN {
        return Err(ClaimError::Malformed);
    }
    let (nonce, ct) = raw.split_at(NONCE_LEN);
    let payload = Payload { msg: ct, aad };
    ChaCha20Poly1305::new(Key::from_slice(key))
        .decrypt(Nonce::from_slice(nonce), payload)
        .map_err(|_| ClaimError::Open)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECKOUT: &str = "ck_5qmb2kz3vxw7aeyl4odfj6gn2u";

    fn signup() -> Vec<u8> {
        let v = serde_json::json!({
            "drive": {"id": "d_x", "location": {"bucket": "d-x"}},
            "drive_token": "dt_f.0.secret",
        });
        serde_json::to_vec(&v).unwrap()
    }

    #[test]
    fn a_sealed_signup_opens_with_the_claim_key_of_its_checkout() {
        let (secret, public) = generate();
        let sealed = seal(&public, CHECKOUT, &signup()).unwrap();
        assert_eq!(open(&secret, CHECKOUT, &sealed).unwrap(), signup());
        let again = seal(&public, CHECKOUT, &signup()).unwrap();
        assert_ne!(again, sealed, "a fresh ephemeral key and nonce each time");
        assert_eq!(open(&secret, CHECKOUT, &again).unwrap(), signup());
    }

    #[test]
    fn a_wrong_key_a_wrong_checkout_or_a_flipped_byte_does_not_open() {
        let (secret, public) = generate();
        let sealed = seal(&public, CHECKOUT, &signup()).unwrap();
        let (other, _) = generate();
        assert_eq!(open(&other, CHECKOUT, &sealed), Err(ClaimError::Open));
        let wrong = "ck_aaaaaaaaaaaaaaaaaaaaaaaaaa";
        assert_eq!(open(&secret, wrong, &sealed), Err(ClaimError::Open));
        let raw = crate::b64_decode(&sealed).unwrap();
        // the ephemeral key, the nonce, the ciphertext and the tag: each byte counts
        let last = raw.len() - 1;
        for i in [0, 31, 32, 43, 44, last - TAG_LEN, last] {
            let mut flipped = raw.clone();
            flipped[i] ^= 0x01;
            let text = crate::b64(&flipped);
            assert_eq!(
                open(&secret, CHECKOUT, &text),
                Err(ClaimError::Open),
                "byte {i}"
            );
        }
        let short = crate::b64(&raw[..KEY_LEN + NONCE_LEN + TAG_LEN - 1]);
        assert_eq!(open(&secret, CHECKOUT, &short), Err(ClaimError::Malformed));
        assert_eq!(
            open(&secret, CHECKOUT, "not base64!"),
            Err(ClaimError::Malformed)
        );
    }

    #[test]
    fn the_seal_follows_the_contract_byte_for_byte() {
        let (secret, claim_pk) = generate();
        let eph = [7u8; KEY_LEN];
        let nonce = [9u8; NONCE_LEN];
        let sealed = seal_with(eph, nonce, &claim_pk, CHECKOUT, &signup()).unwrap();
        assert_eq!(sealed.len() % 4, 0, "padded");
        assert_eq!(
            crate::b64(&crate::b64_decode(&sealed).unwrap()),
            sealed,
            "standard"
        );
        let raw = crate::b64_decode(&sealed).unwrap();
        assert_eq!(raw.len(), KEY_LEN + NONCE_LEN + signup().len() + TAG_LEN);
        // the contract, step by step, with the crates the apps use
        let base = x25519_dalek_v2::X25519_BASEPOINT_BYTES;
        let eph_pk = x25519_dalek_v2::x25519(eph, base);
        assert_eq!(raw[..KEY_LEN], eph_pk, "eph_pk first");
        assert_eq!(raw[KEY_LEN..KEY_LEN + NONCE_LEN], nonce, "then the nonce");
        let shared = x25519_dalek_v2::x25519(secret, eph_pk);
        assert_eq!(
            shared,
            x25519_dalek_v2::x25519(eph, claim_pk),
            "X25519(eph, claim_pk)"
        );
        let mut salt = eph_pk.to_vec();
        salt.extend_from_slice(&claim_pk);
        let hk = hkdf::Hkdf::<sha2_v010::Sha256>::new(Some(&salt), &shared);
        let mut key = [0u8; KEY_LEN];
        hk.expand(b"azlin-claim-v1", &mut key).unwrap();
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        let payload = Payload {
            msg: &raw[KEY_LEN + NONCE_LEN..],
            aad: CHECKOUT.as_bytes(),
        };
        let plain = cipher.decrypt(Nonce::from_slice(&nonce), payload).unwrap();
        assert_eq!(plain, signup());
    }

    #[test]
    fn a_sealed_secret_opens_only_with_its_key_and_aad() {
        let key = [3u8; KEY_LEN];
        let sealed = seal_secret(&key, b"p_slot", b"{\"drive\":\"d_x\"}");
        assert_eq!(
            open_secret(&key, b"p_slot", &sealed).unwrap(),
            b"{\"drive\":\"d_x\"}"
        );
        assert_ne!(
            seal_secret(&key, b"p_slot", b"x"),
            seal_secret(&key, b"p_slot", b"x")
        );
        assert_eq!(
            open_secret(&[4u8; KEY_LEN], b"p_slot", &sealed),
            Err(ClaimError::Open)
        );
        assert_eq!(
            open_secret(&key, b"p_other", &sealed),
            Err(ClaimError::Open)
        );
        let mut raw = crate::b64_decode(&sealed).unwrap();
        raw[NONCE_LEN] ^= 1;
        let flipped = crate::b64(&raw);
        assert_eq!(
            open_secret(&key, b"p_slot", &flipped),
            Err(ClaimError::Open)
        );
        let short = crate::b64(&raw[..NONCE_LEN + TAG_LEN - 1]);
        assert_eq!(
            open_secret(&key, b"p_slot", &short),
            Err(ClaimError::Malformed)
        );
    }

    #[test]
    fn a_claim_key_is_32_bytes_of_standard_base64_and_no_low_order_point() {
        let (_, public) = generate();
        let text = crate::b64(&public);
        assert!(text.ends_with('='), "standard padded base64: {text}");
        assert_eq!(parse_key(&text), Ok(public));
        assert_eq!(
            parse_key(text.trim_end_matches('=')),
            Ok(public),
            "padding optional"
        );
        assert_eq!(parse_key(""), Err(ClaimError::BadKey));
        assert_eq!(parse_key("c2hvcnQ="), Err(ClaimError::BadKey), "5 bytes");
        assert_eq!(parse_key(&crate::b64(&[1u8; 33])), Err(ClaimError::BadKey));
        // small-order points (u = 0, u = 1): every shared secret with them is zero
        assert_eq!(parse_key(&crate::b64(&[0u8; 32])), Err(ClaimError::WeakKey));
        let mut one = [0u8; 32];
        one[0] = 1;
        assert_eq!(parse_key(&crate::b64(&one)), Err(ClaimError::WeakKey));
        assert_eq!(seal(&[0u8; 32], CHECKOUT, b"x"), Err(ClaimError::WeakKey));
        let (secret, public) = generate();
        assert_eq!(public_key(&secret), public);
    }
}
