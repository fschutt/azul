//! Compatibility helpers: the things a protocol outside our control fixes.
//!
//! Each is visible here, by name, so the source gate has one place to look and a reader sees why
//! the weaker primitive is used. None of these is a default for our own ends.

use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::hash::{hash, HashAlg};
use crate::ids::SuiteId;
use crate::registry::{SUITE_COMPAT_SSH_MLKEM768X25519, SUITE_COMPAT_SSH_SNTRUP761X25519};
use crate::rng::Rng;

pub use crate::es256::{es256_public_check, es256_signature_to_der, es256_verify, es256_verify_der, Es256Key, ES256_DER_SIGNATURE_MAX_LEN, ES256_PUBLIC_LEN, ES256_SECRET_LEN, ES256_SIGNATURE_LEN};
pub use crate::compat_openpgp::{wkd_local_part_hash, x25519_public_is_usable, RSA_ALWAYS_BLINDED};
pub use crate::rs256::{Rs256Key, RS256_DEFAULT_BITS, RS256_MAX_BITS, RS256_MAX_PKCS8_LEN, RS256_MAX_SPKI_LEN, RS256_MIN_BITS};

/// An Ed25519 key pair, for the protocols that fix the algorithm (an OpenSSH key file). Our own
/// signatures use the signature sets of [`crate::sig`], never this.
pub struct Ed25519Pair {
    seed: Zeroizing<[u8; 32]>,
    public: [u8; 32],
}

impl Ed25519Pair {
    /// The 32-byte seed (the private key of RFC 8032). Store it only sealed.
    #[must_use]
    pub fn seed(&self) -> Zeroizing<[u8; 32]> {
        self.seed.clone()
    }

    /// The 32-byte public key.
    #[must_use]
    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    /// The 64-byte signature of `message` (RFC 8032 section 5.1.6). For a protocol that checks
    /// a bare Ed25519 signature, a Cloudflare Worker for one. A signature our own programs check
    /// among themselves is a signature set of [`crate::sig`].
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        use ed25519_dalek::Signer;
        ed25519_dalek::SigningKey::from_bytes(&self.seed).sign(message).to_bytes()
    }
}

impl core::fmt::Debug for Ed25519Pair {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Ed25519Pair(..)")
    }
}

/// The key pair of a seed (RFC 8032 section 5.1.5).
#[must_use]
pub fn ed25519_from_seed(seed: &[u8; 32]) -> Ed25519Pair {
    let key = ed25519_dalek::SigningKey::from_bytes(seed);
    Ed25519Pair { seed: Zeroizing::new(*seed), public: key.verifying_key().to_bytes() }
}

/// A new key pair from the caller's random source.
///
/// # Errors
///
/// `Rng` when the source fails.
pub fn ed25519_generate(rng: &mut dyn Rng) -> Result<Ed25519Pair, CryptoError> {
    let mut seed = Zeroizing::new([0u8; 32]);
    rng.fill(&mut *seed)?;
    Ok(ed25519_from_seed(&seed))
}

/// Whether `signature` is `public`'s Ed25519 signature of `message` (RFC 8032, strict: no
/// malleable signature, no key of small order). False for a key or a signature that is none.
#[must_use]
pub fn ed25519_verify_strict(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(public) else {
        return false;
    };
    key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(signature)).is_ok()
}

/// What an Ed25519 public key is. The strict verifier refuses a signature under a key that is not
/// [`Ed25519Public::Usable`]; the code that names the reason of a refusal asks this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ed25519Public {
    /// A point of the curve with a large order: a signature can verify under it.
    Usable,
    /// A point of small order (the identity is one): no signature is accepted under it.
    SmallOrder,
    /// 32 bytes that are no point of the curve.
    NotAPoint,
}

/// Tells which of the three a 32-byte Ed25519 public key is. No signature is looked at.
#[must_use]
pub fn ed25519_public_check(public: &[u8; 32]) -> Ed25519Public {
    match ed25519_dalek::VerifyingKey::from_bytes(public) {
        Ok(key) if key.is_weak() => Ed25519Public::SmallOrder,
        Ok(_) => Ed25519Public::Usable,
        Err(_) => Ed25519Public::NotAPoint,
    }
}

/// SHA-256 of `data`, for the formats that fix it today: a body hash the meeting service
/// recomputes in JavaScript, the AzMeet key ids of version 1, the typo check of a claim code and
/// the entry names of the claim keys of before. A hash of a new format takes a role of
/// [`crate::hash`]. The one new
/// format that still calls this is the AzMeet message text of version 2, until the room Worker
/// recomputes SHA-384 (crypto audit, section 9, row CRYPTO-D1-7).
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&hash(HashAlg::Sha256, data).bytes);
    out
}

/// HKDF-SHA-256 (RFC 5869) with a caller-fixed `salt` and `info`, for the formats that exist
/// today and fix it (the AzMeet identity and invite keys of version 1). New formats use
/// [`crate::kdf::kdf`].
///
/// # Errors
///
/// `TooLarge` when `out` is longer than 255 blocks of 32 bytes.
pub fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], out: &mut [u8]) -> Result<(), CryptoError> {
    hkdf::Hkdf::<sha2::Sha256>::new(Some(salt), ikm)
        .expand(info, out)
        .map_err(|_| CryptoError::TooLarge { what: "hkdf-sha256-output", len: out.len(), max: 255 * 32 })
}

/// The X25519 types of the formats that fix the curve: a secret, its public key, the shared
/// secret. A reader of AzMeet version 1 keys opens a copy with them and never makes one.
pub use x25519_dalek::{PublicKey as X25519Public, SharedSecret as X25519Shared, StaticSecret as X25519Secret};

/// The PKCE `S256` code challenge (RFC 7636): `BASE64URL(SHA-256(verifier))` without padding.
/// RFC 7636 fixes SHA-256, so this is a compatibility use, not a hash role.
#[must_use]
pub fn pkce_s256_challenge(verifier: &str) -> String {
    base64url_nopad(&hash(HashAlg::Sha256, verifier.as_bytes()).bytes)
}

/// The signature of a request to the OVHcloud API: `$1$` and the hex of SHA-1 over the application
/// secret, the consumer key, the method, the whole address, the body and the timestamp, joined by
/// `+`. OVHcloud fixes SHA-1, so this is a compatibility use, not a hash role: it signs nothing of
/// ours and protects no secret of ours. The text holds the application secret, so it is wiped.
#[must_use]
pub fn ovh_request_signature(application_secret: &str, consumer_key: &str, method: &str, url: &str, body: &str, timestamp: i64) -> String {
    use sha1::{Digest, Sha1};
    let text = Zeroizing::new(format!("{application_secret}+{consumer_key}+{method}+{url}+{body}+{timestamp}"));
    let digest = Sha1::digest(text.as_bytes());
    let mut out = String::with_capacity(3 + digest.len() * 2);
    out.push_str("$1$");
    for byte in digest.iter() {
        out.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        out.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
    }
    out
}

/// Base64url without padding (RFC 4648 section 5).
#[must_use]
pub fn base64url_nopad(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(ALPHABET[((n >> 18) & 63) as usize]));
        out.push(char::from(ALPHABET[((n >> 12) & 63) as usize]));
        if chunk.len() > 1 {
            out.push(char::from(ALPHABET[((n >> 6) & 63) as usize]));
        }
        if chunk.len() > 2 {
            out.push(char::from(ALPHABET[(n & 63) as usize]));
        }
    }
    out
}

// ---- the Azlin member wrap of the drive key, file version 1 ---------------------------------------

/// The BLAKE3 context of the wrapping key of a member wrap, version 1 (written 2026-10-08).
const AZLIN_MEMBER_WRAP_V1_CONTEXT: &str = "Azlin 2026-10-08 member wrap: X25519 to drive key wrapping";

/// The label that starts the associated data of a member wrap, version 1.
const AZLIN_MEMBER_WRAP_V1_LABEL: &[u8] = b"Azlin member drive key v1";

/// The bytes of the X25519 keys and of the drive key in a member wrap, version 1.
pub const AZLIN_MEMBER_WRAP_V1_KEY_BYTES: usize = 32;

/// The bytes of the nonce of a member wrap, version 1 (XChaCha20-Poly1305).
pub const AZLIN_MEMBER_WRAP_V1_NONCE_BYTES: usize = 24;

/// The bytes of the sealed drive key of a member wrap, version 1: the key and the 16-byte tag.
pub const AZLIN_MEMBER_WRAP_V1_SEALED_BYTES: usize = 48;

/// The parts of a member wrap, version 1, as its key file holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AzlinMemberWrapV1 {
    /// The X25519 public key that was made for this wrap.
    pub ephemeral: [u8; AZLIN_MEMBER_WRAP_V1_KEY_BYTES],
    pub nonce: [u8; AZLIN_MEMBER_WRAP_V1_NONCE_BYTES],
    /// The drive key under the cipher, then its tag.
    pub sealed: [u8; AZLIN_MEMBER_WRAP_V1_SEALED_BYTES],
}

/// What a member wrap, version 1, is bound to: its drive, its member, the id of the drive key
/// inside. The associated data holds each with its length in front (u32, little endian).
#[derive(Debug, Clone, Copy)]
pub struct AzlinMemberWrapV1Binding<'a> {
    pub drive: &'a str,
    pub member: &'a str,
    pub drive_key_id: &'a [u8; 16],
}

fn azlin_member_wrap_v1_ad(binding: &AzlinMemberWrapV1Binding<'_>) -> Vec<u8> {
    let mut out = AZLIN_MEMBER_WRAP_V1_LABEL.to_vec();
    for part in [binding.drive.as_bytes(), binding.member.as_bytes(), binding.drive_key_id.as_slice()] {
        out.extend_from_slice(&(part.len() as u32).to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// The X25519 public key of a 32-byte secret. Version 1 of the member wrap, and the member id
/// of a device that was made before suite 3, name the key by it.
#[must_use]
pub fn x25519_public_of(secret: &[u8; 32]) -> [u8; 32] {
    x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(*secret)).to_bytes()
}

/// The wrapping key of version 1: BLAKE3 `derive_key` over the shared secret, the ephemeral
/// public key and the member's public key.
fn azlin_member_wrap_v1_key(shared: &[u8; 32], ephemeral: &[u8; 32], member: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut ikm = Zeroizing::new(Vec::with_capacity(96));
    ikm.extend_from_slice(shared);
    ikm.extend_from_slice(ephemeral);
    ikm.extend_from_slice(member);
    crate::kdf::blake3_derive_key(AZLIN_MEMBER_WRAP_V1_CONTEXT, &ikm)
}

/// Opens a member wrap of file version 1 (X25519 and XChaCha20-Poly1305, written until the
/// member wrap moved to suite 3): the drive key it holds. A reader only. The format is fixed by
/// the files that exist, so it is not a suite and it is never written again (see
/// [`legacy_seal_azlin_member_wrap_v1`]). The caller checks the key's id against the one the
/// file names.
///
/// # Errors
///
/// `BadKey` when the ephemeral key is of low order, `AuthFailed` for another member's secret,
/// another drive, another member id or another key id, and for altered bytes.
pub fn open_azlin_member_wrap_v1(
    secret: &[u8; 32],
    binding: &AzlinMemberWrapV1Binding<'_>,
    wrap: &AzlinMemberWrapV1,
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let mine = x25519_dalek::StaticSecret::from(*secret);
    let shared = mine.diffie_hellman(&x25519_dalek::PublicKey::from(wrap.ephemeral));
    if !shared.was_contributory() {
        return Err(CryptoError::BadKey("x25519-non-contributory"));
    }
    let public = x25519_dalek::PublicKey::from(&mine).to_bytes();
    let key = azlin_member_wrap_v1_key(shared.as_bytes(), &wrap.ephemeral, &public);
    let plain = crate::aead::aead_open_with_nonce(
        crate::aead::AeadAlg::XChaCha20Poly1305,
        &*key,
        &wrap.nonce,
        &azlin_member_wrap_v1_ad(binding),
        &wrap.sealed,
    )?;
    let array: [u8; 32] = plain.as_slice().try_into().map_err(|_| CryptoError::Malformed("azlin-member-wrap-v1-key-length"))?;
    Ok(Zeroizing::new(array))
}

/// Seals a drive key the way version 1 did. NOT for production: nothing writes version 1 any
/// more (a member wrap is sealed with [`crate::seal::seal_to`] under suite 3). It is here so the
/// tests of a reader can make the files an old program made, and the source gate
/// (`member_wrap_gate`) fails the build when a function outside the tests calls it.
///
/// # Errors
///
/// `BadKey` for a public key of low order, `Rng`.
pub fn legacy_seal_azlin_member_wrap_v1(
    to: &[u8; 32],
    binding: &AzlinMemberWrapV1Binding<'_>,
    drive_key: &[u8; 32],
    rng: &mut dyn Rng,
) -> Result<AzlinMemberWrapV1, CryptoError> {
    let mut secret = Zeroizing::new([0u8; 32]);
    rng.fill(&mut *secret)?;
    let mine = x25519_dalek::StaticSecret::from(*secret);
    let ephemeral = x25519_dalek::PublicKey::from(&mine).to_bytes();
    let shared = mine.diffie_hellman(&x25519_dalek::PublicKey::from(*to));
    if !shared.was_contributory() {
        return Err(CryptoError::BadKey("x25519-non-contributory"));
    }
    let key = azlin_member_wrap_v1_key(shared.as_bytes(), &ephemeral, to);
    let mut nonce = [0u8; AZLIN_MEMBER_WRAP_V1_NONCE_BYTES];
    rng.fill(&mut nonce)?;
    let sealed = crate::aead::aead_seal_with_nonce(
        crate::aead::AeadAlg::XChaCha20Poly1305,
        &*key,
        &nonce,
        &azlin_member_wrap_v1_ad(binding),
        drive_key,
    )?;
    let sealed: [u8; AZLIN_MEMBER_WRAP_V1_SEALED_BYTES] =
        sealed.as_slice().try_into().map_err(|_| CryptoError::Malformed("azlin-member-wrap-v1-sealed-length"))?;
    Ok(AzlinMemberWrapV1 { ephemeral, nonce, sealed })
}

// ---- the Azlin envelope of suite 1 and 2 (azlin-keys, envelope v2, algorithms 1 and 2) ------------------

/// The X25519 shared secret of `secret` and `public` (RFC 7748), or `None` when it is the all-zero
/// secret that a public key of low order gives. Such a secret keys nothing, so a caller refuses it.
/// For the formats that fix the curve: the Azlin envelope of algorithm 1 and 2, written until the
/// strong envelope of `azlin-keys` replaced them.
#[must_use]
pub fn x25519_dh(secret: &[u8; 32], public: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let shared = x25519_dalek::StaticSecret::from(*secret).diffie_hellman(&x25519_dalek::PublicKey::from(*public));
    if shared.was_contributory() {
        Some(Zeroizing::new(*shared.as_bytes()))
    } else {
        None
    }
}

/// The bytes of an ML-KEM-768 encapsulation key.
pub const MLKEM768_PUBLIC_BYTES: usize = 1184;

/// The bytes of an ML-KEM-768 ciphertext.
pub const MLKEM768_CIPHERTEXT_BYTES: usize = 1088;

/// The bytes of the seed `d || z` of an ML-KEM-768 decapsulation key.
pub const MLKEM768_SEED_BYTES: usize = 64;

/// A source that serves one fixed message once. ML-KEM encapsulation of the Azlin envelope of
/// algorithm 2 takes its 32-byte message from the caller's entropy seam, so the bytes replay.
struct OneMessage<'a> {
    message: &'a [u8; 32],
    used: bool,
}

impl Rng for OneMessage<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), crate::error::RngError> {
        if self.used || out.len() != 32 {
            return Err(crate::error::RngError);
        }
        out.copy_from_slice(self.message);
        self.used = true;
        Ok(())
    }
}

/// The ML-KEM-768 encapsulation key of the seed `d || z`: 1,184 bytes. The Azlin envelope of
/// algorithm 2 (X25519 and ML-KEM-768, suite 2) is the one format that still holds such a key.
///
/// # Errors
///
/// `BadKey` for a seed of another length.
pub fn mlkem768_public_of_seed(seed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    crate::kem::comp_public(crate::ids::ML_KEM_768, seed)
}

/// Checks an ML-KEM-768 encapsulation key: exactly 1,184 bytes, and the canonical encoding (FIPS 203
/// section 7.2). A key that is none is refused here and never reaches an encapsulation.
///
/// # Errors
///
/// `BadKey`.
pub fn mlkem768_check_public(public: &[u8]) -> Result<(), CryptoError> {
    crate::kem::check_public(crate::ids::ML_KEM_768, public)
}

/// Encapsulates the 32-byte `message` to `public`: the ciphertext (1,088 bytes) and the shared secret.
/// The message must be 32 uniformly random bytes that are used once. The caller draws them from its
/// own seam. A message that is derived or reused breaks the KEM.
///
/// # Errors
///
/// `BadKey` for a key that is not valid.
pub fn mlkem768_encapsulate(public: &[u8], message: &[u8; 32]) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>), CryptoError> {
    let mut source = OneMessage { message, used: false };
    let (ciphertext, secret) = crate::kem::comp_encaps(crate::ids::ML_KEM_768, public, &mut source)?;
    let array: [u8; 32] = secret.as_slice().try_into().map_err(|_| CryptoError::Malformed("kem-shared-secret-length"))?;
    Ok((ciphertext, Zeroizing::new(array)))
}

/// The shared secret of `ciphertext` under the decapsulation key of `seed`. ML-KEM rejects
/// implicitly: a damaged ciphertext of the right length gives a pseudorandom secret, so the AEAD
/// that follows is the one that fails.
///
/// # Errors
///
/// `Malformed` for a ciphertext of another length, `BadKey` for a seed of another length.
pub fn mlkem768_decapsulate(seed: &[u8], ciphertext: &[u8]) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let secret = crate::kem::comp_decaps(crate::ids::ML_KEM_768, seed, ciphertext)?;
    let array: [u8; 32] = secret.as_slice().try_into().map_err(|_| CryptoError::Malformed("kem-shared-secret-length"))?;
    Ok(Zeroizing::new(array))
}

/// The OpenSSH key-exchange names with a post-quantum part, strongest first, and the
/// compatibility suite that names each in a [`crate::policy::PeerRule`] and in the log. OpenSSH
/// 8.5 to 9.8 gave the sntrup exchange the name with `@openssh.com`. There is no ML-KEM-1024
/// exchange in a released OpenSSH, so these are the best a client can offer today.
pub static SSH_KEX: [(&str, SuiteId); 3] = [
    ("mlkem768x25519-sha256", SUITE_COMPAT_SSH_MLKEM768X25519),
    ("sntrup761x25519-sha512", SUITE_COMPAT_SSH_SNTRUP761X25519),
    ("sntrup761x25519-sha512@openssh.com", SUITE_COMPAT_SSH_SNTRUP761X25519),
];

#[path = "compat_ssh_sig.rs"]
mod ssh_sig;
pub use ssh_sig::{
    ssh_mldsa44_ed25519_generate, ssh_mldsa44_ed25519_public, ssh_sig_name, ssh_sig_suite, SSH_MLDSA44_ED25519_PUBLIC_BYTES, SSH_MLDSA44_ED25519_SEED_BYTES, SSH_SIG,
};

#[path = "compat_azlin_boxes.rs"]
mod azlin_boxes;
pub use azlin_boxes::{
    azlin_drop_v1_key_id, legacy_seal_azlin_contact_box_v1, legacy_seal_azlin_drop_v1, open_azlin_contact_box_v1, open_azlin_drop_v1,
    AZLIN_CONTACT_BOX_V1_NONCE_BYTES, AZLIN_DROP_V1_KEY_ID_BYTES, AZLIN_DROP_V1_NONCE_BYTES,
};

#[path = "compat_azlin_claim.rs"]
mod azlin_claim;
pub use azlin_claim::{legacy_seal_azlin_claim_v1, open_azlin_claim_v1, AZLIN_CLAIM_V1_MIN_BYTES, AZLIN_CLAIM_V1_NONCE_BYTES};

#[cfg(test)]
#[path = "compat_test.rs"]
mod compat_test;

#[cfg(test)]
#[path = "compat_member_wrap_test.rs"]
mod compat_member_wrap_test;

#[cfg(test)]
#[path = "compat_ed25519_hkdf_test.rs"]
mod compat_ed25519_hkdf_test;

#[cfg(test)]
#[path = "compat_ovh_test.rs"]
mod compat_ovh_test;

#[cfg(test)]
#[path = "compat_ed25519_public_test.rs"]
mod compat_ed25519_public_test;

#[cfg(test)]
#[path = "compat_azlin_keys_test.rs"]
mod compat_azlin_keys_test;

#[cfg(test)]
#[path = "compat_ssh_sig_test.rs"]
mod compat_ssh_sig_test;
