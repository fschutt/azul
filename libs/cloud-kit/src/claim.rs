//! The claim of a paid drive (claim contract). A checkout names a public key the app made for it.
//! Once the payment is approved, the token server answers the drive's sign-up SEALED to that key -
//! for 30 days, to every poll - so the drive reaches the app however late it asks (after "Stop
//! waiting", after a restart), and whoever else learns the checkout id (the payment page's
//! address) learns nothing.
//!
//! A claim key has one of two forms.
//!
//! The suite 3 key is the form every new checkout makes. The app keeps a 32-byte seed. The key
//! pair is [`kem_keygen_from_seed`] of it: P-384 and ML-KEM-1024. The request names the public
//! half as `claim_kem`: the standard padded base64 of the suite number (2 bytes, big endian) and
//! the 1,665-byte public bundle. The token server seals with `seal_to` and answers the standard
//! padded base64 of the AZX envelope. Its context is [`claim_context`]: `azlin-claim-v2`, a zero
//! byte and the checkout id. The request carries no X25519 key, so a token server that knows only
//! the first form refuses the order, and nothing is sealed to a weaker key.
//!
//! The X25519 key is the form of claim contract v1. A checkout that was begun before the suite 3
//! key keeps it in the keyring, and a claim code of before (AZK1, AZK2) holds it. It is read and
//! never made. Its request field is `claim_key`, and its sealed sign-up is the layout that
//! [`azul_crypto::compat::open_azlin_claim_v1`] reads.
//!
//! The plaintext is the sign-up a token server without claims handed out as `signup`: a drive
//! bundle ([`crate::bundle`]). A [`ClaimKey`] is kept, as its base64 text, in the keyring with its
//! checkout until the drive is the app's ([`crate::pending`]); `Debug` never shows it.

use std::fmt;

use azul_crypto::{
    compat::{open_azlin_claim_v1, sha256, x25519_public_of, AZLIN_CLAIM_V1_MIN_BYTES},
    hash::{hash_role, HashRole},
    kem::{kem_keygen_from_seed, KemPublic},
    policy::Policy,
    registry::SUITE_STRONG_1024,
    seal::{open as open_sealed, peek as peek_sealed},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use zeroize::Zeroizing;

/// The word of the associated data of a suite 3 claim. A zero byte and the checkout id follow.
pub const CLAIM_CONTEXT_V2: &[u8] = b"azlin-claim-v2\0";
/// The request field of an X25519 claim key (claim contract v1).
pub const CLAIM_KEY_FIELD: &str = "claim_key";
/// The request field of a suite 3 claim key.
pub const CLAIM_KEM_FIELD: &str = "claim_kem";
/// What the keyring text of a suite 3 claim key starts with. Base64 has no colon, so a text of the
/// first form never starts with it.
const STRONG_MARK: &str = "s3:";
/// The bytes of a claim secret (an X25519 key, or the seed of a suite 3 key).
const KEY_LEN: usize = 32;
/// The bytes of the name a claim key gives its order.
const NAME_LEN: usize = 8;

/// The associated data of a suite 3 claim for `checkout_id`.
#[must_use]
pub fn claim_context(checkout_id: &str) -> Vec<u8> {
    let mut context = Vec::with_capacity(CLAIM_CONTEXT_V2.len() + checkout_id.len());
    context.extend_from_slice(CLAIM_CONTEXT_V2);
    context.extend_from_slice(checkout_id.as_bytes());
    context
}

/// Why a claim key could not be made or a sealed sign-up not opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimError {
    /// The system's random source failed.
    Random,
    /// Not what it should be: what it is not (a claim key, a sealed sign-up, UTF-8 text).
    Malformed(&'static str),
    /// It does not open with this claim key for this checkout: another key, another checkout,
    /// a changed byte.
    Open,
}

impl fmt::Display for ClaimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClaimError::Random => f.write_str("the system's random source failed"),
            ClaimError::Malformed(what) => write!(f, "not {what}"),
            ClaimError::Open => {
                f.write_str("the sealed sign-up does not open with this checkout's claim key")
            }
        }
    }
}

impl std::error::Error for ClaimError {}

/// The public bundle of the suite 3 key of `seed`.
fn strong_public(seed: &[u8; KEY_LEN]) -> Result<KemPublic, ClaimError> {
    kem_keygen_from_seed(SUITE_STRONG_1024, seed)
        .map(|(public, _secret)| public)
        .map_err(|_| ClaimError::Malformed("a claim key"))
}

/// The key of one checkout: its public half goes to `POST /v1/checkout` as `claim_kem` (a suite 3
/// key) or `claim_key` (an X25519 key), the secret opens the sealed sign-up. `Debug` shows the
/// public half only.
#[derive(Clone)]
pub struct ClaimKey {
    /// The seed of a suite 3 key, or the X25519 secret.
    secret: Zeroizing<[u8; KEY_LEN]>,
    strong: bool,
}

impl fmt::Debug for ClaimKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let public = if self.strong {
            strong_public(&self.secret)
                .map(|public| public.key_id().to_hex())
                .unwrap_or_default()
        } else {
            self.public_base64()
        };
        f.debug_struct("ClaimKey")
            .field("suite", &if self.strong { "3" } else { "x25519" })
            .field("public", &public)
            .field("secret", &"<hidden>")
            .finish()
    }
}

impl ClaimKey {
    /// A new suite 3 claim key from the OS random source.
    ///
    /// # Errors
    ///
    /// [`ClaimError::Random`] when the random source fails.
    pub fn generate() -> Result<ClaimKey, ClaimError> {
        let mut secret = Zeroizing::new([0u8; KEY_LEN]);
        getrandom::getrandom(&mut secret[..]).map_err(|_| ClaimError::Random)?;
        Ok(ClaimKey {
            secret,
            strong: true,
        })
    }

    /// The claim key whose secret [`Self::to_base64`] wrote: the padded base64 of 32 bytes (an
    /// X25519 key), or `s3:` and the same (the seed of a suite 3 key).
    ///
    /// # Errors
    ///
    /// [`ClaimError::Malformed`] for anything else.
    pub fn from_base64(text: &str) -> Result<ClaimKey, ClaimError> {
        let text = text.trim();
        let (strong, body) = match text.strip_prefix(STRONG_MARK) {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let bytes = Zeroizing::new(
            STANDARD
                .decode(body)
                .map_err(|_| ClaimError::Malformed("a claim key"))?,
        );
        if bytes.len() != KEY_LEN {
            return Err(ClaimError::Malformed("a claim key"));
        }
        let mut secret = Zeroizing::new([0u8; KEY_LEN]);
        secret.copy_from_slice(&bytes);
        Ok(ClaimKey { secret, strong })
    }

    /// The secret, as the keyring keeps it. A secret: never print it.
    #[must_use]
    pub fn to_base64(&self) -> String {
        let body = STANDARD.encode(&self.secret[..]);
        if self.strong {
            format!("{STRONG_MARK}{body}")
        } else {
            body
        }
    }

    /// Whether this is a suite 3 key (the form of every new checkout).
    #[must_use]
    pub fn is_strong(&self) -> bool {
        self.strong
    }

    /// The secret's 32 bytes (the claim code's). A secret: never print them.
    pub(crate) fn secret_bytes(&self) -> Zeroizing<[u8; KEY_LEN]> {
        self.secret.clone()
    }

    /// The X25519 claim key of the secret `bytes` (a claim code of before).
    pub(crate) fn from_secret_bytes(bytes: [u8; KEY_LEN]) -> ClaimKey {
        ClaimKey {
            secret: Zeroizing::new(bytes),
            strong: false,
        }
    }

    /// The suite 3 claim key of the seed `bytes` (a strong claim code).
    pub(crate) fn from_strong_seed(bytes: [u8; KEY_LEN]) -> ClaimKey {
        ClaimKey {
            secret: Zeroizing::new(bytes),
            strong: true,
        }
    }

    /// The public key, as the checkout names it: standard padded base64. An X25519 key is its 32
    /// bytes. A suite 3 key is the suite number (2 bytes, big endian) and the public bundle.
    #[must_use]
    pub fn public_base64(&self) -> String {
        if self.strong {
            match strong_public(&self.secret) {
                Ok(public) => {
                    let mut bytes = Vec::with_capacity(2 + public.bytes.len());
                    bytes.extend_from_slice(&public.suite.0.to_be_bytes());
                    bytes.extend_from_slice(&public.bytes);
                    STANDARD.encode(bytes)
                }
                Err(_) => String::new(),
            }
        } else {
            STANDARD.encode(x25519_public_of(&self.secret))
        }
    }

    /// Names this key in the checkout request `body` (a JSON object): `claim_kem` for a suite 3
    /// key, `claim_key` for an X25519 key. Only one of the two is ever sent.
    pub(crate) fn add_to_request(&self, body: &mut serde_json::Value) {
        let field = if self.strong {
            CLAIM_KEM_FIELD
        } else {
            CLAIM_KEY_FIELD
        };
        body[field] = serde_json::Value::String(self.public_base64());
    }

    /// Eight bytes of a hash of the public key: what names the order's entry in the list of
    /// unfinished checkouts. An X25519 key keeps SHA-256, as the entries of before name it. A
    /// suite 3 key takes the hash of the role of an id.
    pub(crate) fn name_digest(&self) -> [u8; NAME_LEN] {
        let public = self.public_base64();
        let digest = if self.strong {
            hash_role(HashRole::Id, public.as_bytes()).bytes
        } else {
            sha256(public.as_bytes()).to_vec()
        };
        let mut name = [0u8; NAME_LEN];
        for (slot, byte) in name.iter_mut().zip(digest.iter()) {
            *slot = *byte;
        }
        name
    }

    /// The sign-up `sealed` holds, sealed for `checkout_id` (its JSON text).
    ///
    /// # Errors
    ///
    /// [`ClaimError::Malformed`] for what is no sealed sign-up (not base64, too short, a
    /// plaintext that is no UTF-8 text); [`ClaimError::Open`] when it was sealed to another key,
    /// for another checkout, or a byte of it changed.
    pub fn open(&self, checkout_id: &str, sealed: &str) -> Result<String, ClaimError> {
        let bytes = STANDARD
            .decode(sealed.trim())
            .map_err(|_| ClaimError::Malformed("a sealed sign-up (standard base64)"))?;
        if bytes.len() < AZLIN_CLAIM_V1_MIN_BYTES {
            return Err(ClaimError::Malformed("a sealed sign-up (it is too short)"));
        }
        let plain = if peek_sealed(&bytes).is_ok() {
            self.open_envelope(checkout_id, &bytes)?
        } else {
            self.open_v1(checkout_id, &bytes)?
        };
        std::str::from_utf8(&plain)
            .map(str::to_string)
            .map_err(|_| ClaimError::Malformed("UTF-8 text"))
    }

    /// An AZX envelope: only a suite 3 key opens it.
    fn open_envelope(
        &self,
        checkout_id: &str,
        bytes: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, ClaimError> {
        if !self.strong {
            return Err(ClaimError::Open);
        }
        let (_public, secret) =
            kem_keygen_from_seed(SUITE_STRONG_1024, &self.secret).map_err(|_| ClaimError::Open)?;
        open_sealed(
            &Policy::strongest(),
            &secret,
            &claim_context(checkout_id),
            bytes,
        )
        .map_err(|_| ClaimError::Open)
    }

    /// The layout of claim contract v1: only an X25519 key opens it.
    fn open_v1(&self, checkout_id: &str, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, ClaimError> {
        if self.strong {
            return Err(ClaimError::Open);
        }
        open_azlin_claim_v1(&self.secret, checkout_id.as_bytes(), bytes)
            .map_err(|_| ClaimError::Open)
    }
}

/// The token server's half, for the tests' round trips: `plaintext` sealed to the claim key
/// `claim_key` (the base64 a checkout names, either form) for `checkout_id`, with a fresh
/// ephemeral key and nonce.
#[cfg(test)]
pub(crate) fn seal(claim_key: &str, checkout_id: &str, plaintext: &[u8]) -> String {
    use azul_crypto::{
        compat::AZLIN_CLAIM_V1_NONCE_BYTES, ids::SuiteId, rng::OsRng, seal::seal_to,
    };
    let bytes = STANDARD.decode(claim_key).expect("a claim key is base64");
    if bytes.len() != KEY_LEN {
        let (suite, rest) = bytes.split_at(2);
        let public = KemPublic {
            suite: SuiteId(u16::from_be_bytes([suite[0], suite[1]])),
            bytes: rest.to_vec(),
        };
        let sealed = seal_to(
            &Policy::strongest(),
            &public,
            &claim_context(checkout_id),
            plaintext,
            &mut OsRng,
        )
        .expect("a suite 3 seal");
        return STANDARD.encode(sealed);
    }
    let mut eph = [0u8; KEY_LEN];
    let mut nonce = [0u8; AZLIN_CLAIM_V1_NONCE_BYTES];
    getrandom::getrandom(&mut eph).expect("the OS random source");
    getrandom::getrandom(&mut nonce).expect("the OS random source");
    seal_with(claim_key, checkout_id, plaintext, eph, nonce)
}

/// [`seal`] of an X25519 claim key with the ephemeral secret `eph` and the nonce `nonce` (a fixed
/// vector).
#[cfg(test)]
pub(crate) fn seal_with(
    claim_key: &str,
    checkout_id: &str,
    plaintext: &[u8],
    eph: [u8; KEY_LEN],
    nonce: [u8; azul_crypto::compat::AZLIN_CLAIM_V1_NONCE_BYTES],
) -> String {
    let claim_pk: [u8; KEY_LEN] = STANDARD
        .decode(claim_key)
        .expect("a claim key is base64")
        .try_into()
        .expect("an X25519 claim key is 32 bytes");
    let sealed = azul_crypto::compat::legacy_seal_azlin_claim_v1(
        &eph,
        &claim_pk,
        &nonce,
        checkout_id.as_bytes(),
        plaintext,
    )
    .expect("a claim key is no point of low order");
    STANDARD.encode(sealed)
}
