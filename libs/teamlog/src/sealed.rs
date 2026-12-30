//! The sealed names of an entry: the name of a person, a device or a group, encrypted with the key of the names, which
//! only the people of the account have (planning/architecture.md sections 5.9 and 5.17).
//!
//! *Example.* Anna invites Bob. Her device seals "Bob Schmidt", bound to the number that he gets, and signs an entry
//! that has the hash of the sealed bytes ([`crate::names_hash`]). The server stores both and reads a number. Bob's
//! device opens the name.
//!
//! Sealed names are `version (1) || nonce (24) || ciphertext || tag (16)`: XChaCha20-Poly1305 with a fresh nonce from
//! the entropy seam. The associated data are `"azlin-team-names-seal-v1" || 0x00 || account (16) || kind (1) ||
//! number`, with the kind 0 for a member, 1 for a device and 2 for a group. So the name of one person does not open
//! beside another one, and a wrong key opens none: it never shows a false one. The hash of the entry is not in there,
//! because the entry has the hash of these bytes.
//!
//! The check ([`crate::admit`](mod@crate::admit)) needs no key and reads no name. When an account is erased its key
//! goes: no name can be read any more, and the log can still be checked from its first entry.

use azlin_seams::{AccountId, ByteCount, Entropy, EntropyError, Hash48, Secret};
use azul_crypto::aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg};
use zeroize::Zeroizing;

use crate::ops::{names_hash, About, SEALED_MAX};

/// The version byte.
const VERSION: u8 = 1;

/// The length of the XChaCha20 nonce.
const NONCE_LEN: usize = 24;

/// The length of the Poly1305 tag.
const TAG_LEN: usize = 16;

/// The start of the associated data: a context that no other use of the key has.
const AD_CONTEXT: &[u8] = b"azlin-team-names-seal-v1";

/// The key of the names of an account: 32 bytes, wiped on drop, never printed. An account has one for life, and the
/// first entry says its id ([`crate::TeamState::names_key`]).
///
/// Implements planning/architecture.md sections 5.9 (`sealed`) and 5.17.
///
/// Caller: [`seal_names`], [`open_names`]; the client, which opens the envelope with the key.
#[derive(Debug)]
pub struct SealKey(Secret<32>);

impl SealKey {
    /// The key made of these 32 bytes.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the client, which opens the envelope with the key.
    pub fn new(secret: Secret<32>) -> SealKey {
        SealKey(secret)
    }
}

/// Why names could not be sealed or opened.
///
/// Implements planning/architecture.md sections 5.9 and 5.17.
///
/// Caller: [`seal_names`], [`open_names`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    /// The random source gave no nonce. No name was sealed.
    #[error("the random source gave no nonce: {0}")]
    Entropy(EntropyError),
    /// The sealed names would be longer than [`SEALED_MAX`].
    #[error("the sealed names would be longer than the limit")]
    TooLong,
    /// The bytes are no sealed names (too short, or another version).
    #[error("these are no sealed names")]
    Malformed,
    /// They do not open: another key, a changed byte, or the names of somebody else.
    #[error("the sealed names do not open with this key and for this number")]
    Open,
}

/// Sealed names, ready for an entry: the bytes go beside it, and their hash goes into it.
///
/// Implements planning/architecture.md section 5.9 (`sealed`).
///
/// Caller: the device that makes an entry with a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedText {
    bytes: Vec<u8>,
    hash: Hash48,
}

impl SealedText {
    /// The sealed names, for [`crate::RawEntry::sealed`].
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the device that makes the entry.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The hash that the entry signs, for [`crate::RawEntry::names`].
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the device that makes the entry.
    pub fn hash(&self) -> Hash48 {
        self.hash
    }

    /// The sealed names without a copy.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the device that makes the entry.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// What a seal is bound to: the account, and who or what the names are about.
fn associated_data(account: &AccountId, about: &About) -> Vec<u8> {
    let (kind, number): (u8, &[u8]) = match about {
        About::Member(member) => (0, member.as_bytes()),
        About::Device(device) => (1, device.as_bytes()),
        About::Group(group) => (2, group.as_bytes()),
    };
    let mut ad = AD_CONTEXT.to_vec();
    ad.push(0);
    ad.extend_from_slice(account.as_bytes());
    ad.push(kind);
    ad.extend_from_slice(number);
    ad
}

/// Seals the names of `about` for an entry of `account`. The order says who that is ([`crate::Op::names_about`]).
///
/// Sealed names have at most [`SEALED_MAX`] bytes, so `plain` has at most 41 fewer (version, nonce and tag).
///
/// # Errors
///
/// `Entropy`: no random numbers. `TooLong`: more bytes than an entry may bring.
///
/// Implements planning/architecture.md sections 5.9 (`sealed`) and 5.17.
///
/// Caller: the device that makes an entry with a name.
pub fn seal_names(
    key: &SealKey,
    account: &AccountId,
    about: &About,
    plain: &[u8],
    ent: &mut dyn Entropy,
) -> Result<SealedText, SealError> {
    let total = plain
        .len()
        .checked_add(1 + NONCE_LEN + TAG_LEN)
        .ok_or(SealError::TooLong)?;
    if ByteCount::of_len(total) > SEALED_MAX {
        return Err(SealError::TooLong);
    }
    let mut nonce = [0u8; NONCE_LEN];
    ent.fill(&mut nonce).map_err(SealError::Entropy)?;
    // The cipher gives `ciphertext || tag`. The key always has 32 bytes and the nonce 24, so it has no reason to refuse.
    let ciphertext = aead_seal_with_nonce(
        AeadAlg::XChaCha20Poly1305,
        key.0.expose(),
        &nonce,
        &associated_data(account, about),
        plain,
    )
    .map_err(|_| SealError::Open)?;
    let mut bytes = Vec::with_capacity(total);
    bytes.push(VERSION);
    bytes.extend_from_slice(&nonce);
    bytes.extend_from_slice(&ciphertext);
    let hash = names_hash(&bytes);
    Ok(SealedText { bytes, hash })
}

/// Opens the sealed names of `about`, in a buffer that is wiped when it is dropped.
///
/// The bytes come from an entry whose signatures were checked: `verify_signatures` compares them with the hash that
/// the entry signs. This function alone says only that somebody who has the key sealed them for this number.
///
/// # Errors
///
/// `Malformed`: these are no sealed names. `Open`: another key, a changed byte, or the names of somebody else.
///
/// Implements planning/architecture.md sections 5.9 (`sealed`) and 5.17.
///
/// Caller: the devices of the people of the account (AzWorkspace shows the names).
pub fn open_names(
    key: &SealKey,
    account: &AccountId,
    about: &About,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, SealError> {
    let (version, rest) = sealed.split_first().ok_or(SealError::Malformed)?;
    if *version != VERSION || rest.len() < NONCE_LEN + TAG_LEN {
        return Err(SealError::Malformed);
    }
    let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
    aead_open_with_nonce(
        AeadAlg::XChaCha20Poly1305,
        key.0.expose(),
        nonce,
        &associated_data(account, about),
        ciphertext,
    )
    .map_err(|_| SealError::Open)
}
