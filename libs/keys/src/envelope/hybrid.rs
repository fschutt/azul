//! Algorithm 2: the X25519 + ML-KEM-768 hybrid (planning/architecture.md section 5.5, "2 X25519 +
//! ML-KEM-768 hybrid"; section 5.1, every wrap prefers post-quantum; build unit S15, lane
//! W1-S15b).
//!
//! `wrap_hybrid` does the X25519 half of algorithm 1 and, beside it, an ML-KEM-768 encapsulation
//! to the recipient's encapsulation key; the two shared secrets and every public value feed ONE
//! combiner (`combiner::combine`), which gives the AEAD key. The draws are, in this order: the
//! 32-byte ephemeral X25519 secret, the 32-byte ML-KEM message `m` (the randomness comes from the
//! seam, so a seeded run replays), then the 24-byte nonce. The encapsulation is only secure when
//! `m` is uniformly random: here `m` is a draw from the entropy seam and nothing else (never
//! derived, never reused: check C9).
//!
//! ML-KEM-768 comes from azlin-crypto (`compat`), behind the feature `pq` (NOT a default feature:
//! ARCH29 9.13 decision 3). Without the feature the open of an algorithm 2 envelope answers
//! `Unsupported`, and nothing falls back to algorithm 1: a downgrade is the caller's decision,
//! never ours. `wrap_hybrid` is built only for the tests of the readers (feature `test-support`):
//! nothing writes algorithm 2 any more (crypto audit 2026-12-09, row CRYPTO-31). Without `pq` it
//! answers `Unsupported` BEFORE any entropy is drawn.
//!
//! The recipient's encapsulation key is checked before it is used: 1,184 bytes, and the
//! canonical encoding of a key (FIPS 203 section 7.2: decoding and encoding it again must give
//! the same bytes), because the library reduces a non-canonical key silently (DRIFT
//! X-DELTA-W1S15B-13).

#[cfg(any(test, feature = "test-support"))]
use super::alg_table::Alg;
#[cfg(any(test, feature = "test-support"))]
use super::ctx::Ctx;
#[cfg(any(test, feature = "test-support"))]
use super::error::WrapError;
#[cfg(any(test, feature = "test-support"))]
use super::wire::Envelope;
#[cfg(any(test, feature = "test-support"))]
use crate::ids::DeviceId;
use crate::ids::KeyId;
#[cfg(any(test, feature = "test-support"))]
use crate::seam::Entropy;
#[cfg(any(test, feature = "test-support"))]
use crate::sign::SignKeypair;

/// The length of an ML-KEM-768 encapsulation key, in bytes (the `pq_pub` column).
///
/// Caller: `wrap_hybrid`, `RecipientSecret`, S15c1 (`PublicBundle` has a `pq_pub` of this length).
pub const PQ_KEY_LEN: usize = 1_184;

/// A recipient that has an X25519 key and an ML-KEM-768 encapsulation key: what an envelope of
/// algorithm 2 is sealed to. Its `rcpt` is `KeyId::of_bundle(kx, Some(pq))`, so it names both
/// keys (DRIFT X-DELTA-W1S15A-1).
///
/// Caller: INT-S15-1, S15c1 (`PublicBundle::recipient`), S15d (a contact's key).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RecipientHybrid {
    /// The recipient's X25519 public key (the `kx_pub` column).
    pub kx: [u8; 32],
    /// The recipient's ML-KEM-768 encapsulation key, 1,184 bytes (the `pq_pub` column).
    pub pq: Vec<u8>,
}

impl RecipientHybrid {
    /// The `rcpt` of an envelope sealed to this recipient: the id of the bundle `(kx, pq)`.
    ///
    /// A recipient whose `pq` is empty would have the id of an X25519-only bundle (the id of
    /// `Some` of an empty key is the id of `None`), so `wrap_hybrid` refuses it before it uses
    /// the id (`WrapError::BadRecipientKey`).
    pub fn key_id(&self) -> KeyId {
        KeyId::of_bundle(&self.kx, Some(&self.pq))
    }
}

/// The ML-KEM-768 calls, with the feature `pq`. They are the compatibility helpers of azlin-crypto
/// (`azul_crypto::compat`), which hold the one ML-KEM-768 binding of the code base.
#[cfg(feature = "pq")]
pub(crate) mod kem {
    #[cfg(any(test, feature = "test-support"))]
    use azul_crypto::compat::{mlkem768_check_public, mlkem768_encapsulate};
    use azul_crypto::compat::{mlkem768_decapsulate, mlkem768_public_of_seed};

    use crate::secret::Secret;

    /// Whether `pq` is a valid encapsulation key: exactly 1,184 bytes in the canonical encoding
    /// (FIPS 203 section 7.2: the type check and the modulus check).
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn is_valid_encapsulation_key(pq: &[u8]) -> bool {
        mlkem768_check_public(pq).is_ok()
    }

    /// The ML-KEM-768 ciphertext and the shared secret of encapsulating the message `m` to `pq`;
    /// `None` when `pq` is not a valid key or the KEM refuses. The message is wiped by the callee.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn encapsulate(pq: &[u8], m: &[u8; 32]) -> Option<(Vec<u8>, Secret<32>)> {
        match mlkem768_encapsulate(pq, m) {
            Ok((ciphertext, shared)) => Some((ciphertext, Secret::from_bytes(*shared))),
            Err(_) => None,
        }
    }

    /// The encapsulation key (public) that the seed `(d, z)` generates, 1,184 bytes.
    // The hygiene test of this folder refuses the call `.ok()`, so the match stays as it is.
    #[allow(clippy::manual_ok_err)]
    pub(crate) fn public_key(seed: &Secret<64>) -> Option<Vec<u8>> {
        match mlkem768_public_of_seed(seed.expose()) {
            Ok(public) => Some(public),
            Err(_) => None,
        }
    }

    /// The ML-KEM shared secret of the ciphertext `kem_ct` under the key of `seed`. ML-KEM
    /// rejects implicitly: a corrupted ciphertext gives a pseudorandom secret, not an error, so
    /// the AEAD that follows fails. `None` only for a ciphertext of the wrong length.
    pub(crate) fn decapsulate(seed: &Secret<64>, kem_ct: &[u8]) -> Option<Secret<32>> {
        match mlkem768_decapsulate(seed.expose(), kem_ct) {
            Ok(shared) => Some(Secret::from_bytes(*shared)),
            Err(_) => None,
        }
    }
}

/// The ML-KEM-768 public key of the seed `(d, z)`, or `None` in a build without the feature `pq`
/// (a recipient has then only its X25519 key).
///
/// Caller: `RecipientSecret::new`.
#[cfg(feature = "pq")]
pub(crate) fn public_key_of_seed(seed: &crate::secret::Secret<64>) -> Option<Vec<u8>> {
    kem::public_key(seed)
}

/// The ML-KEM-768 public key of the seed `(d, z)`, or `None` in a build without the feature `pq`
/// (a recipient has then only its X25519 key).
///
/// Caller: `RecipientSecret::new`.
#[cfg(not(feature = "pq"))]
pub(crate) fn public_key_of_seed(_seed: &crate::secret::Secret<64>) -> Option<Vec<u8>> {
    None
}

/// Wraps `plaintext` to the recipient `r` as an envelope of algorithm 2 for the context `ctx`,
/// signed by the device `signer` with `key`: X25519 and ML-KEM-768 together, combined by
/// `combiner::combine`.
///
/// The draws are the 32-byte ephemeral key, the 32-byte ML-KEM message and the 24-byte nonce.
/// Without the feature `pq` this is [`WrapError::Unsupported`], before any draw. A recipient
/// without a valid `pq` key ([`WrapError::BadRecipientKey`]), an entropy failure, a recipient
/// key of low order and an oversize plaintext each return an error and NO envelope.
///
/// Caller: INT-S15-1 (azlin-storage wraps), S15c1 (member, group and space wraps for recipients
/// with an ML-KEM key: P-6, the default whenever the recipient has one), S15d.
#[cfg(feature = "pq")]
#[cfg(any(test, feature = "test-support"))]
pub fn wrap_hybrid(
    r: &RecipientHybrid,
    ctx: &Ctx,
    plaintext: &[u8],
    signer: &DeviceId,
    key: &SignKeypair,
    ent: &mut dyn Entropy,
) -> Result<Envelope, WrapError> {
    use zeroize::Zeroizing;

    use super::combiner::{combine, Transcript};
    use super::opening::seal_assembled;
    use super::wire::{Header, Params, MAX_PLAINTEXT};
    use super::x25519::{dh, public_of};
    use crate::secret::Secret;

    if plaintext.len() > MAX_PLAINTEXT {
        return Err(WrapError::PlaintextTooLarge);
    }
    if !kem::is_valid_encapsulation_key(&r.pq) {
        return Err(WrapError::BadRecipientKey);
    }
    let ephemeral = Secret::<32>::generate(ent)?;
    let mut message = Zeroizing::new([0u8; 32]);
    ent.fill(message.as_mut_slice())?;
    let epk = public_of(&ephemeral);
    let ss_x25519 = dh(&ephemeral, &r.kx).ok_or(WrapError::NonContributory)?;
    let (kem_ct, ss_mlkem) = kem::encapsulate(&r.pq, &message).ok_or(WrapError::Kem)?;
    let aead_key = combine(
        &ss_mlkem,
        &ss_x25519,
        &Transcript {
            kem_ct: &kem_ct,
            epk: &epk,
            rcpt_kx: &r.kx,
            pq: &r.pq,
        },
    );
    let header = Header {
        alg: Alg::X25519MlKem768,
        rcpt: r.key_id(),
        epk: Some(epk),
        kem_ct: Some(kem_ct),
        params: Params::None,
        ctx: ctx.clone(),
        signer: *signer,
    };
    seal_assembled(&header, &aead_key, plaintext, key, ent)
}

/// Without the feature `pq` there is no ML-KEM: algorithm 2 is `Unsupported`, before any entropy
/// is drawn, and nothing falls back to algorithm 1.
///
/// Caller: the tests of the readers.
#[cfg(not(feature = "pq"))]
#[cfg(any(test, feature = "test-support"))]
pub fn wrap_hybrid(
    _r: &RecipientHybrid,
    _ctx: &Ctx,
    _plaintext: &[u8],
    _signer: &DeviceId,
    _key: &SignKeypair,
    _ent: &mut dyn Entropy,
) -> Result<Envelope, WrapError> {
    Err(WrapError::Unsupported(Alg::X25519MlKem768))
}
