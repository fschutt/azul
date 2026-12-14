//! The numbered suites of the prelude: the one place that names what the format is made of.
//!
//! Suite 1 is the set of section 2.2: SHA-256 for the hashes and the tree, HKDF-SHA-256 for the keys,
//! AES-256-GCM for the blocks and the meta pages, HPKE (RFC 9180, base mode, DHKEM(X25519,
//! HKDF-SHA256), HKDF-SHA256, AES-256-GCM) for the key slots of a bridge and of the owner's devices, and
//! Ed25519 for the signature. It is read by every build, and it is written by the test fixtures only.
//!
//! Suite 3 keeps the symmetric half of suite 1 (the hashes, the tree, the key derivation, the blocks and
//! the meta pages) and takes the two parts that a computer of the future could break from suite 3 of
//! `azlin-crypto` (strong-1024): the file key is sealed to a key slot with `seal_to` (P-384 and
//! ML-KEM-1024 together), and the footer is signed with Ed25519 and ML-DSA-87 together. The secret of a
//! key slot and the seed of a signing key stay 32 bytes in both suites: the key pairs are made from the
//! seed by `azlin-crypto` under labels of this crate, so a key file and a keyring entry do not grow. Only
//! the public keys, the wraps and the signature are larger, and the head and the footer of a container
//! of suite 3 have the sizes that follow from them.
//!
//! All of it is reached through `azlin-crypto` (its compat helpers name the algorithms a standard
//! fixes); the rest of this crate calls the methods of [`Suite`] and never names a primitive. A
//! container with another suite number is refused (rule 2 of section 2.14), so a later suite is a new
//! `Suite` variant and nothing else.

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    compat::{ed25519_from_seed, ed25519_verify_strict, hkdf_sha256, x25519_dh, x25519_public_of},
    hash::sha256_parts,
    kdf::{kdf, mac_sha256, Context},
    kem::{kem_keygen_from_seed, kem_public_len, KemPublic, KemSecret},
    limits::Limits as CryptoLimits,
    policy::Policy,
    registry::SUITE_STRONG_1024,
    rng::Rng,
    seal::{open as open_envelope, seal_to, sealed_len},
    sig::{self, sig_public_len, sigset_len, SigSet, SigningKeys, VerifyKeys},
    CryptoError,
};
use zeroize::Zeroizing;

use crate::error::{Result, SdtError};

/// The number of suite 1 in the prelude.
pub const SUITE_V1: u8 = 1;
/// The number of suite 3 in the prelude.
pub const SUITE_V3: u8 = 3;
/// The bytes of every secret, of a seed and of a key of the symmetric half of the suites, and of a public key of suite 1.
pub const KEY_BYTES: usize = 32;
/// The bytes of a nonce.
pub const NONCE_BYTES: usize = 12;
/// The bytes of an authentication tag.
pub const TAG_BYTES: usize = 16;
/// The bytes of a digest.
pub const DIGEST_BYTES: usize = 32;
/// The bytes of a signature of suite 1.
pub const SIGNATURE_BYTES: usize = 64;
/// The bytes of a key wrap of suite 1: the 32 byte encapsulated key and the file key sealed (32 + 16).
pub const WRAP_BYTES: usize = KEY_BYTES + KEY_BYTES + TAG_BYTES;

/// An authentication tag, a signature or an unwrap did not check. Nothing says why: a wrong key, a
/// wrong context and an altered byte look the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthFailed;

/// A suite of the format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    /// Section 2.2. Read by every build, written by the test fixtures only.
    V1,
    /// The symmetric half of suite 1, key slots of `azlin-crypto` suite 3, and a hybrid signature.
    V3,
}

/// HPKE's identifiers (RFC 9180, section 7): DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-256-GCM.
const KEM_SUITE_ID: [u8; 5] = *b"KEM\x00\x20";
const HPKE_SUITE_ID: [u8; 10] = *b"HPKE\x00\x20\x00\x01\x00\x02";
const LABEL_PREFIX: &[u8] = b"HPKE-v1";

/// The label that turns the 32 byte secret of a key slot of suite 3 into the seed of its key pair.
static SLOT_SEED_CONTEXT: Context = Context("azlin-sdt/v3 key slot seed");
/// The label that turns the 32 byte seed of a signing key of suite 3 into the seeds of its two signature keys.
static SIGNING_SEEDS_CONTEXT: Context = Context("azlin-sdt/v3 signing seeds");
/// The domain of a signature of suite 3: what the signature set is bound to, besides the message.
const SIGNATURE_DOMAIN: &str = "azlin-sdt/v3 footer";
/// What the id of a publisher of suite 3 starts with.
const PUBLISHER_LABEL: &[u8] = b"azlin-sdt/v3 publisher";

/// The refusal of `azlin-crypto` as a refusal of this crate: no sentence holds a key.
fn crypto_failed(error: CryptoError) -> SdtError {
    match error {
        CryptoError::Rng => SdtError::input("sdt-rng", "the random source failed"),
        other => SdtError::input("sdt-crypto", format!("azlin-crypto refused its input ({})", other.code())),
    }
}

/// The key pair of the key slot with this secret, under suite 3 of `azlin-crypto`: the same on every computer.
fn slot_pair(secret: &[u8; KEY_BYTES]) -> Result<(KemPublic, KemSecret)> {
    let mut seed = Zeroizing::new([0u8; KEY_BYTES]);
    kdf(&SLOT_SEED_CONTEXT, &[&secret[..]], &mut *seed).map_err(crypto_failed)?;
    kem_keygen_from_seed(SUITE_STRONG_1024, &seed).map_err(crypto_failed)
}

/// The two signing keys (Ed25519 and ML-DSA-87) of the signing key with this seed, under suite 3 of `azlin-crypto`.
fn signing_keys(seed: &[u8; KEY_BYTES]) -> Result<SigningKeys> {
    let mut seeds = Zeroizing::new([0u8; 2 * KEY_BYTES]);
    kdf(&SIGNING_SEEDS_CONTEXT, &[&seed[..]], &mut *seeds).map_err(crypto_failed)?;
    SigningKeys::from_bytes(SUITE_STRONG_1024, &*seeds).map_err(crypto_failed)
}

impl Suite {
    /// The suite of every key and every file this build makes: the strongest one it writes.
    pub const DEFAULT: Suite = Suite::V3;

    /// The suite with this number.
    ///
    /// # Errors
    ///
    /// Rule 2 of section 2.14: `sdt-reject-suite` for a number this build does not know.
    pub fn from_id(id: u8) -> Result<Suite> {
        match id {
            SUITE_V1 => Ok(Suite::V1),
            SUITE_V3 => Ok(Suite::V3),
            other => Err(SdtError::reject(2, "sdt-reject-suite", format!("suite {other} is not known to this build (it knows suites 1 and 3)"))),
        }
    }

    /// The number in the prelude.
    #[must_use]
    pub const fn id(self) -> u8 {
        match self {
            Suite::V1 => SUITE_V1,
            Suite::V3 => SUITE_V3,
        }
    }

    /// The suite whose public key of a key slot has `len` bytes, when there is one.
    #[must_use]
    pub fn of_public_len(len: usize) -> Option<Suite> {
        [Suite::V1, Suite::V3].into_iter().find(|suite| suite.slot_public_bytes() == len)
    }

    /// The bytes of the public key of a key slot.
    #[must_use]
    pub fn slot_public_bytes(self) -> usize {
        match self {
            Suite::V1 => KEY_BYTES,
            Suite::V3 => kem_public_len(SUITE_STRONG_1024).unwrap_or(0),
        }
    }

    /// The bytes of the wrap of the file key in a key slot.
    #[must_use]
    pub fn wrap_bytes(self) -> usize {
        match self {
            Suite::V1 => WRAP_BYTES,
            Suite::V3 => sealed_len(SUITE_STRONG_1024, KEY_BYTES).unwrap_or(0),
        }
    }

    /// The bytes of the public key that checks the signatures: the key of suite 1, the two keys of suite 3 one after the other.
    #[must_use]
    pub fn signer_public_bytes(self) -> usize {
        match self {
            Suite::V1 => KEY_BYTES,
            Suite::V3 => sig_public_len(SUITE_STRONG_1024).unwrap_or(0),
        }
    }

    /// The bytes of a signature.
    #[must_use]
    pub fn signature_bytes(self) -> usize {
        match self {
            Suite::V1 => SIGNATURE_BYTES,
            Suite::V3 => sigset_len(SUITE_STRONG_1024).unwrap_or(0),
        }
    }

    /// The hash of the concatenation of `parts`.
    #[must_use]
    pub fn digest(self, parts: &[&[u8]]) -> [u8; DIGEST_BYTES] {
        match self {
            Suite::V1 | Suite::V3 => sha256_parts(parts),
        }
    }

    /// The leaf of the hash tree over one stored block (section 2.9).
    #[must_use]
    pub fn leaf(self, stored_block: &[u8]) -> [u8; DIGEST_BYTES] {
        self.digest(&[&[0x00], stored_block])
    }

    /// The node of the hash tree over two children (section 2.9).
    #[must_use]
    pub fn node(self, left: &[u8; DIGEST_BYTES], right: &[u8; DIGEST_BYTES]) -> [u8; DIGEST_BYTES] {
        self.digest(&[&[0x01], left, right])
    }

    /// A key derived from `key`: HKDF-SHA-256 with no salt, and `label` followed by `context` as the
    /// info (section 2.5: `HKDF(key, label, context)`).
    ///
    /// # Errors
    ///
    /// `sdt-crypto` when the derivation is refused (it is not, for 32 bytes).
    pub fn derive(self, key: &[u8; KEY_BYTES], label: &[u8], context: &[&[u8]]) -> Result<Zeroizing<[u8; KEY_BYTES]>> {
        match self {
            Suite::V1 | Suite::V3 => {
                let mut info = Zeroizing::new(label.to_vec());
                for part in context {
                    info.extend_from_slice(part);
                }
                let mut out = Zeroizing::new([0u8; KEY_BYTES]);
                hkdf_sha256(&[], key, &info, &mut *out).map_err(|_| SdtError::input("sdt-crypto", "the key derivation was refused"))?;
                Ok(out)
            }
        }
    }

    /// Seals `plain` under `key` and `nonce` with the associated data `ad`: the ciphertext and the tag.
    ///
    /// # Errors
    ///
    /// `sdt-crypto` when the cipher refuses its input.
    pub fn seal(self, key: &[u8; KEY_BYTES], nonce: &[u8; NONCE_BYTES], ad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
        match self {
            Suite::V1 | Suite::V3 => aead_seal_with_nonce(AeadAlg::Aes256Gcm, key, nonce, ad, plain).map_err(|_| SdtError::input("sdt-crypto", "the cipher refused its input")),
        }
    }

    /// Opens what [`Suite::seal`] made.
    ///
    /// # Errors
    ///
    /// [`AuthFailed`] when the tag does not match.
    pub fn open(self, key: &[u8; KEY_BYTES], nonce: &[u8; NONCE_BYTES], ad: &[u8], sealed: &[u8]) -> std::result::Result<Zeroizing<Vec<u8>>, AuthFailed> {
        match self {
            Suite::V1 | Suite::V3 => aead_open_with_nonce(AeadAlg::Aes256Gcm, key, nonce, ad, sealed).map_err(|_| AuthFailed),
        }
    }

    /// The public key of a key-slot secret: [`Suite::slot_public_bytes`] long.
    ///
    /// # Errors
    ///
    /// `sdt-crypto` when `azlin-crypto` refuses to make the key pair (it does not, for a secret of 32 bytes).
    pub fn slot_public(self, secret: &[u8; KEY_BYTES]) -> Result<Vec<u8>> {
        match self {
            Suite::V1 => Ok(x25519_public_of(secret).to_vec()),
            Suite::V3 => Ok(slot_pair(secret)?.0.bytes),
        }
    }

    /// Wraps the file key to a public key: [`Suite::wrap_bytes`] long. `info` binds the wrap to its
    /// container (the caller passes the site id and the epoch).
    ///
    /// # Errors
    ///
    /// `sdt-key-recipient` when the public key is not a key of this suite or is not usable (for suite 1 a key of low order, which
    /// would give a shared secret that keys nothing), `sdt-rng` when the random source fails.
    pub fn wrap_key(self, recipient: &[u8], info: &[u8], file_key: &[u8; KEY_BYTES], rng: &mut dyn Rng) -> Result<Vec<u8>> {
        let unusable = || SdtError::key("sdt-key-recipient", "the public key of a recipient is not usable");
        match self {
            Suite::V1 => {
                let recipient: &[u8; KEY_BYTES] = recipient.try_into().map_err(|_| unusable())?;
                let mut ephemeral = Zeroizing::new([0u8; KEY_BYTES]);
                rng.fill(&mut *ephemeral).map_err(|_| SdtError::input("sdt-rng", "the random source failed"))?;
                let (enc, shared) = hpke_encap(&ephemeral, recipient).ok_or_else(unusable)?;
                let (key, nonce) = hpke_key_schedule(&HPKE_SUITE_ID, &shared, info, KEY_BYTES).ok_or_else(|| SdtError::input("sdt-crypto", "the key schedule was refused"))?;
                let mut key32 = Zeroizing::new([0u8; KEY_BYTES]);
                key32.copy_from_slice(&key);
                let sealed = self.seal(&key32, &nonce, &[], file_key)?;
                let mut out = vec![0u8; WRAP_BYTES];
                out[..KEY_BYTES].copy_from_slice(&enc);
                out[KEY_BYTES..].copy_from_slice(&sealed);
                Ok(out)
            }
            Suite::V3 => {
                let to = KemPublic { suite: SUITE_STRONG_1024, bytes: recipient.to_vec() };
                seal_to(&Policy::strongest(), &to, info, file_key, rng).map_err(|error| match error {
                    CryptoError::Rng => SdtError::input("sdt-rng", "the random source failed"),
                    _ => unusable(),
                })
            }
        }
    }

    /// Opens a wrap made by [`Suite::wrap_key`] with the secret of the slot.
    ///
    /// # Errors
    ///
    /// [`AuthFailed`] when the wrap is not for this secret, is damaged, or is another size.
    pub fn unwrap_key(self, secret: &[u8; KEY_BYTES], info: &[u8], wrap: &[u8]) -> std::result::Result<Zeroizing<[u8; KEY_BYTES]>, AuthFailed> {
        if wrap.len() != self.wrap_bytes() {
            return Err(AuthFailed);
        }
        match self {
            Suite::V1 => {
                let mut enc = [0u8; KEY_BYTES];
                enc.copy_from_slice(&wrap[..KEY_BYTES]);
                let shared = hpke_decap(&enc, secret).ok_or(AuthFailed)?;
                let (key, nonce) = hpke_key_schedule(&HPKE_SUITE_ID, &shared, info, KEY_BYTES).ok_or(AuthFailed)?;
                let mut key32 = Zeroizing::new([0u8; KEY_BYTES]);
                key32.copy_from_slice(&key);
                let plain = self.open(&key32, &nonce, &[], &wrap[KEY_BYTES..])?;
                if plain.len() != KEY_BYTES {
                    return Err(AuthFailed);
                }
                let mut out = Zeroizing::new([0u8; KEY_BYTES]);
                out.copy_from_slice(&plain);
                Ok(out)
            }
            Suite::V3 => {
                let (_, kem) = slot_pair(secret).map_err(|_| AuthFailed)?;
                let plain = open_envelope(&Policy::strongest(), &kem, info, wrap).map_err(|_| AuthFailed)?;
                if plain.len() != KEY_BYTES {
                    return Err(AuthFailed);
                }
                let mut out = Zeroizing::new([0u8; KEY_BYTES]);
                out.copy_from_slice(&plain);
                Ok(out)
            }
        }
    }

    /// The public key that checks the signatures of `seed`: [`Suite::signer_public_bytes`] long.
    ///
    /// # Errors
    ///
    /// `sdt-crypto` when `azlin-crypto` refuses to make the keys (it does not, for a seed of 32 bytes).
    pub fn signer_public(self, seed: &[u8; KEY_BYTES]) -> Result<Vec<u8>> {
        match self {
            Suite::V1 => Ok(ed25519_from_seed(seed).public().to_vec()),
            Suite::V3 => Ok(signing_keys(seed)?.verify_keys().to_bytes()),
        }
    }

    /// The signature of `message` by `seed`: [`Suite::signature_bytes`] long. The random source is read by suite 3 only (its
    /// signature is hedged); suite 1 signs without it.
    ///
    /// # Errors
    ///
    /// `sdt-rng` when the random source fails, `sdt-crypto` when `azlin-crypto` refuses to sign.
    pub fn sign(self, seed: &[u8; KEY_BYTES], message: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>> {
        match self {
            Suite::V1 => Ok(ed25519_from_seed(seed).sign(message).to_vec()),
            Suite::V3 => {
                let keys = signing_keys(seed)?;
                let set = sig::sign(&Policy::strongest(), &keys, SIGNATURE_DOMAIN, message, rng).map_err(crypto_failed)?;
                Ok(set.to_bytes())
            }
        }
    }

    /// Whether `signature` is the signature of `message` by `public` (strict: no malleable signature; for suite 3 both signatures
    /// of the set must check, and the set must be the one of this suite and no other).
    #[must_use]
    pub fn verify(self, public: &[u8], message: &[u8], signature: &[u8]) -> bool {
        match self {
            Suite::V1 => {
                let (Ok(public), Ok(signature)) = (<&[u8; KEY_BYTES]>::try_from(public), <&[u8; SIGNATURE_BYTES]>::try_from(signature)) else {
                    return false;
                };
                ed25519_verify_strict(public, message, signature)
            }
            Suite::V3 => {
                if signature.len() != self.signature_bytes() {
                    return false;
                }
                let Ok(keys) = VerifyKeys::from_bytes(SUITE_STRONG_1024, public) else {
                    return false;
                };
                let Ok(set) = SigSet::from_bytes(signature, &CryptoLimits::default()) else {
                    return false;
                };
                set.suite == SUITE_STRONG_1024 && sig::verify(&Policy::strongest(), &keys, SIGNATURE_DOMAIN, message, &set).is_verified()
            }
        }
    }

    /// The id of the publisher whose public key is `public`: what a link pins (`#pk=`), what a place file and a proxy keep, and what
    /// a container is compared with. For suite 1 it is the public key itself. For suite 3 the key is 2,624 bytes, so the id is the
    /// SHA-256 of a label and the key: 32 bytes, and no other key has it.
    #[must_use]
    pub fn publisher_id(self, public: &[u8]) -> [u8; DIGEST_BYTES] {
        match self {
            Suite::V1 => <[u8; KEY_BYTES]>::try_from(public).unwrap_or_else(|_| self.digest(&[public])),
            Suite::V3 => self.digest(&[PUBLISHER_LABEL, public]),
        }
    }

    /// Fills `out` with random bytes.
    ///
    /// # Errors
    ///
    /// `sdt-rng` when the source fails.
    pub fn random(self, rng: &mut dyn Rng, out: &mut [u8]) -> Result<()> {
        rng.fill(out).map_err(|_| SdtError::input("sdt-rng", "the random source failed"))
    }
}

/// HPKE LabeledExtract (RFC 9180, section 4).
fn labeled_extract(suite_id: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]) -> Option<[u8; 32]> {
    let mut labeled = Vec::with_capacity(LABEL_PREFIX.len() + suite_id.len() + label.len() + ikm.len());
    labeled.extend_from_slice(LABEL_PREFIX);
    labeled.extend_from_slice(suite_id);
    labeled.extend_from_slice(label);
    labeled.extend_from_slice(ikm);
    mac_sha256(salt, &labeled).ok()
}

/// HPKE LabeledExpand (RFC 9180, section 4) for at most one block of output (every length of this
/// format is 32 bytes or less).
fn labeled_expand(suite_id: &[u8], prk: &[u8; 32], label: &[u8], info: &[u8], len: usize) -> Option<Vec<u8>> {
    if len == 0 || len > 32 {
        return None;
    }
    let mut labeled = Vec::with_capacity(2 + LABEL_PREFIX.len() + suite_id.len() + label.len() + info.len() + 1);
    labeled.extend_from_slice(&u16::try_from(len).ok()?.to_be_bytes());
    labeled.extend_from_slice(LABEL_PREFIX);
    labeled.extend_from_slice(suite_id);
    labeled.extend_from_slice(label);
    labeled.extend_from_slice(info);
    // HKDF-Expand: T(1) = HMAC(prk, info || 0x01)
    labeled.push(1);
    let block = mac_sha256(prk, &labeled).ok()?;
    Some(block[..len].to_vec())
}

/// DHKEM ExtractAndExpand (RFC 9180, section 4.1).
fn extract_and_expand(dh: &[u8; 32], kem_context: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
    let prk = Zeroizing::new(labeled_extract(&KEM_SUITE_ID, &[], b"eae_prk", dh)?);
    let secret = labeled_expand(&KEM_SUITE_ID, &prk, b"shared_secret", kem_context, 32)?;
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&secret);
    Some(out)
}

/// DHKEM Encap with the ephemeral secret given (RFC 9180, section 4.1): the encapsulated key and the
/// shared secret. `None` for a recipient key of low order.
fn hpke_encap(ephemeral: &[u8; 32], recipient: &[u8; 32]) -> Option<([u8; 32], Zeroizing<[u8; 32]>)> {
    let dh = x25519_dh(ephemeral, recipient)?;
    let enc = x25519_public_of(ephemeral);
    let mut context = Vec::with_capacity(64);
    context.extend_from_slice(&enc);
    context.extend_from_slice(recipient);
    Some((enc, extract_and_expand(&dh, &context)?))
}

/// DHKEM Decap (RFC 9180, section 4.1).
fn hpke_decap(enc: &[u8; 32], secret: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let dh = x25519_dh(secret, enc)?;
    let mut context = Vec::with_capacity(64);
    context.extend_from_slice(enc);
    context.extend_from_slice(&x25519_public_of(secret));
    extract_and_expand(&dh, &context)
}

/// HPKE KeySchedule in base mode (RFC 9180, section 5.1): the AEAD key of `key_len` bytes and the base
/// nonce. The first message of a context (sequence number 0) is sealed with the base nonce as it is.
fn hpke_key_schedule(suite_id: &[u8], shared: &[u8; 32], info: &[u8], key_len: usize) -> Option<(Zeroizing<Vec<u8>>, [u8; NONCE_BYTES])> {
    let (key, nonce, _) = hpke_schedule_steps(suite_id, shared, info, key_len)?;
    Some((key, nonce))
}

/// The key, the base nonce and the `secret` they come from.
type ScheduleSteps = (Zeroizing<Vec<u8>>, [u8; NONCE_BYTES], [u8; 32]);

/// The steps of the key schedule, with the `secret` they pass through (a known-answer test reads it).
fn hpke_schedule_steps(suite_id: &[u8], shared: &[u8; 32], info: &[u8], key_len: usize) -> Option<ScheduleSteps> {
    let psk_id_hash = labeled_extract(suite_id, &[], b"psk_id_hash", &[])?;
    let info_hash = labeled_extract(suite_id, &[], b"info_hash", info)?;
    let mut context = Vec::with_capacity(1 + 32 + 32);
    context.push(0u8);
    context.extend_from_slice(&psk_id_hash);
    context.extend_from_slice(&info_hash);
    let secret = Zeroizing::new(labeled_extract(suite_id, shared, b"secret", &[])?);
    let key = Zeroizing::new(labeled_expand(suite_id, &secret, b"key", &context, key_len)?);
    let base = labeled_expand(suite_id, &secret, b"base_nonce", &context, NONCE_BYTES)?;
    let mut nonce = [0u8; NONCE_BYTES];
    nonce.copy_from_slice(&base);
    Some((key, nonce, *secret))
}

#[cfg(test)]
#[path = "suite_test.rs"]
mod tests;
