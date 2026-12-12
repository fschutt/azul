//! The drive key in the bucket: sealed to each member's key (`.azlin/keys/<member>.key`) and to the
//! drive's recovery code (`.azlin/keys/recovery.key`). The bucket never holds the drive key in the
//! clear; a share never holds it at all (a [`super::ShareKey`] wraps file keys only).
//!
//! A MEMBER is a device or a person with a key pair ([`MemberKey`]). The secret stays in that
//! member's OS keyring. The member wrap is FILE VERSION 2 (`azlin-crypto`, suite 3, strong-1024:
//! P-384 and ML-KEM-1024). The drive key is sealed to the member's public key with `seal_to`, and
//! the result is an AZX envelope. The context of the envelope binds the drive, the member and the
//! drive key's id. The key file is JSON, so a reader dispatches on `version`. The envelope is in
//! hex.
//!
//! FILE VERSION 1 (until 2026-12) sealed the drive key to an X25519 key, from the primitives of
//! the crates. A bucket may hold such a file until its member unlocks. The file is READ through
//! the legacy opener of `azlin-crypto` ([`azul_crypto::compat::open_azlin_member_wrap_v1`]). It is
//! NEVER WRITTEN. A device rewraps its own file on the first unlock
//! ([`super::device::unlock_reporting`]). The gate `tests/member_wrap_gate.rs` of the source gate
//! fails the build when a function outside the tests makes a version 1 file.
//!
//! The RECOVERY CODE ([`RecoveryCode`]) is 256 random bits, written as 52 Crockford base32
//! symbols in groups of four. The password-hash role of `azlin-crypto` (Argon2id) turns it into a
//! root key. It uses 512 MiB, 3 passes and 4 lanes by default, and the cost and the salt are stored
//! with the wrap. The key-derivation role turns the root key into the wrapping key, and the AEAD role seals
//! the drive key with it. Other keys, like the lockdown signing key, can come from the same root
//! under other contexts later. The wrap stays symmetric. A code of 128 bits keeps about 64 bits
//! against a quantum computer, so no new code has that length (CRYPTO-14). A classic code, 26
//! symbols, is still read and typed back. Its wrap is key file version 1, a wrap of a new code is
//! version 2, and [`RecoveryWrap::rotate`] says that a wrap should be replaced.
//!
//! The key files are small JSON documents (format `azlin-drive-key`), their binary
//! fields in hex. They name the member by an opaque id ([`MemberKey::id`]), never by a
//! person's name: the bucket shows only how many members a drive has.

use std::{collections::BTreeMap, fmt};

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    compat::{
        open_azlin_member_wrap_v1, x25519_public_of, AzlinMemberWrapV1, AzlinMemberWrapV1Binding,
    },
    kdf::blake3_derive_key,
    kem::{kem_keygen, kem_keygen_from_seed, kem_secret_len, KemPublic, KemSecret},
    policy::Policy,
    pwhash::{check_cost, password_hash_in, KdfCost, KdfMemory, COST_PHONE},
    recovery_code::{code_from_text, code_to_text, CODE_BYTES, CODE_SYMBOLS},
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    seal::{open as open_envelope, peek, seal_to},
    CryptoError as SuiteError, SuiteId,
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::{
    from_hex, hex_array, random_bytes, to_hex, CryptoError, DriveKey, KeyId, KEY_LEN, NONCE_LEN,
    TAG_LEN,
};
use crate::{Drive, DriveError};

#[cfg(test)]
use azul_crypto::compat::legacy_seal_azlin_member_wrap_v1;

/// The folder of the key files in the bucket.
pub const KEYS_PREFIX: &str = ".azlin/keys/";
/// The recovery code's key file.
pub const RECOVERY_KEY_FILE: &str = ".azlin/keys/recovery.key";
/// The start of an invite's member id (`invite-<id>`): a one-time wrap for a join code, not a
/// member.
pub const INVITE_PREFIX: &str = "invite-";
/// The drive's key chain: the drive keys from before its key rotations, each sealed under the key
/// that replaced it ([`KeyChain`]). Not a member's file (`_` is no member id's letter), so a
/// rotation leaves it where it is.
pub const CHAIN_KEY_FILE: &str = ".azlin/keys/_chain.key";
/// Bytes of a classic recovery code (128 random bits). It is read and typed back, and no code of
/// this length is made any more.
pub const RECOVERY_CODE_LEN: usize = 16;
/// Bytes of a recovery code of today (256 random bits), written as 52 symbols.
pub const RECOVERY_CODE_STRONG_LEN: usize = CODE_BYTES;
/// Bytes of an Argon2id salt.
pub const SALT_LEN: usize = 16;

/// BLAKE3 `derive_key` context of the id of an X25519 key (the invite's, a contact's, and a device made
/// before suite 3).
const MEMBER_ID_CONTEXT: &str = "Azlin 2026-10-08 member id";
/// BLAKE3 `derive_key` context of the wrapping key of a classic recovery wrap (from the Argon2id root).
pub const RECOVERY_WRAP_CONTEXT: &str = "Azlin 2026-10-08 recovery code: drive key wrapping";
/// The same for the recovery wrap of a code of 256 bits (file version 2).
pub const RECOVERY_WRAP_CONTEXT_STRONG: &str =
    "Azlin 2026-12-10 recovery code of 256 bits: drive key wrapping";
/// The first bytes of the context of a member wrap's envelope (file version 2), and of the associated data
/// of the recovery wrap.
const MEMBER_ENVELOPE_LABEL: &[u8] = b"Azlin member drive key v2";
const RECOVERY_AAD_LABEL: &[u8] = b"Azlin recovery drive key v1";
const RECOVERY_AAD_LABEL_STRONG: &[u8] = b"Azlin recovery drive key v2";
/// BLAKE3 `derive_key` context of the key that seals an older drive key in the key chain (from
/// the newer drive key).
pub const CHAIN_WRAP_CONTEXT: &str = "Azlin 2026-11-04 key chain: older drive key wrapping";
/// The first bytes of the associated data of a key chain link.
const CHAIN_AAD_LABEL: &[u8] = b"Azlin key chain link v1";
/// The most links a key chain file may hold (a rotation adds one; a file with more is refused
/// before anything is allocated for it).
pub const CHAIN_MAX_LINKS: usize = 256;
/// The most bytes a key chain file may have (a link is about 330 bytes of JSON).
const CHAIN_MAX_BYTES: usize = 256 * 1024;

/// The key file format.
const FORMAT: &str = "azlin-drive-key";
const FILE_VERSION: u32 = 1;
/// The member key file of suite 3: an AZX envelope.
const FILE_VERSION_STRONG: u32 = 2;
const KIND_MEMBER: &str = "member";
const KIND_RECOVERY: &str = "recovery";
const KIND_CHAIN: &str = "chain";
const ARGON2ID: &str = "argon2id";
/// Argon2 version 1.3 (0x13).
const ARGON2_VERSION: u32 = 19;
/// The longest member id.
const MEMBER_ID_MAX: usize = 64;

/// Crockford's base32 alphabet (no I, L, O, U).
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Base32 characters of a classic recovery code (130 bits: the code's 128 and two zero bits).
const RECOVERY_CODE_CHARS: usize = 26;

fn damaged(why: impl Into<String>) -> CryptoError {
    CryptoError::Damaged(why.into())
}

/// A member id fit for a file name in the bucket: 1 to 64 of `a-z`, `0-9` and `-`, and not
/// `recovery` (the recovery code's file).
fn check_member(member: &str) -> Result<(), CryptoError> {
    let fits = (1..=MEMBER_ID_MAX).contains(&member.len())
        && member
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && member != "recovery";
    if fits {
        Ok(())
    } else {
        Err(CryptoError::Unsupported(format!(
            "the member id \"{member}\" (1 to 64 of a-z, 0-9 and -, not \"recovery\")"
        )))
    }
}

/// `.azlin/keys/<member>.key`: the member's copy of the drive key in the bucket.
pub fn member_key_file(member: &str) -> Result<String, CryptoError> {
    check_member(member)?;
    Ok(format!("{KEYS_PREFIX}{member}.key"))
}

/// `label`, then each part with its length in front (two different lists never give the same
/// bytes).
pub(crate) fn associated_data(label: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut out = label.to_vec();
    for part in parts {
        out.extend_from_slice(&(part.len() as u32).to_le_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// The drive key sealed under `wrapping_key` with a fresh random nonce.
fn seal_drive_key(
    wrapping_key: &[u8; KEY_LEN],
    drive_key: &DriveKey,
    aad: &[u8],
) -> Result<([u8; NONCE_LEN], [u8; KEY_LEN + TAG_LEN]), CryptoError> {
    let mut nonce = [0u8; NONCE_LEN];
    random_bytes(&mut nonce)?;
    let sealed = aead_seal_with_nonce(
        AeadAlg::XChaCha20Poly1305,
        wrapping_key,
        &nonce,
        aad,
        drive_key.as_bytes(),
    )
    .map_err(|_| damaged("the cipher refused to seal the drive key"))?;
    let sealed: [u8; KEY_LEN + TAG_LEN] = sealed
        .as_slice()
        .try_into()
        .map_err(|_| damaged("a sealed key of the wrong length"))?;
    Ok((nonce, sealed))
}

/// The drive key a wrap holds: `WrongKey` when `wrapping_key` does not open it, `Damaged` when
/// it opens to a key with another id than the wrap names.
fn open_drive_key(
    wrapping_key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    sealed: &[u8; KEY_LEN + TAG_LEN],
    aad: &[u8],
    expected: &KeyId,
) -> Result<DriveKey, CryptoError> {
    let plain = aead_open_with_nonce(AeadAlg::XChaCha20Poly1305, wrapping_key, nonce, aad, sealed)
        .map_err(|_| CryptoError::WrongKey)?;
    let drive_key =
        DriveKey::from_slice(&plain).ok_or_else(|| damaged("a sealed drive key is not 32 bytes"))?;
    if drive_key.id() != *expected {
        return Err(damaged("the sealed drive key is not the one its file names"));
    }
    Ok(drive_key)
}

/// A secret key of file version 1: X25519, 32 bytes. Since the member wrap moved to suite 3, it is
/// no device's member key. That is a [`MemberKey`]. This type is still the one-time secret of a
/// join code. The code carries these 32 bytes, and [`MemberKey::of_invite`] makes the strong key
/// from them. It is also the old key of a device that has not rewrapped yet, and the key of a
/// contact box or of a recovery request (`contacts`). Wiped when dropped, never printed.
pub struct MemberSecret(Zeroizing<[u8; KEY_LEN]>);

impl MemberSecret {
    /// A new key from the OS random source.
    pub fn generate() -> Result<MemberSecret, CryptoError> {
        let mut bytes = Zeroizing::new([0u8; KEY_LEN]);
        random_bytes(&mut bytes[..])?;
        Ok(MemberSecret(bytes))
    }

    /// The secret of these bytes (from the keyring). Wipe the caller's copy.
    #[must_use]
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> MemberSecret {
        MemberSecret(Zeroizing::new(bytes))
    }

    /// The secret's bytes, for the keyring.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<[u8; KEY_LEN]> {
        self.0.clone()
    }

    /// The public half.
    #[must_use]
    pub fn public(&self) -> MemberPublic {
        MemberPublic(x25519_public_of(&self.0))
    }
}

impl fmt::Debug for MemberSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MemberSecret(***)")
    }
}

/// An X25519 public key of file version 1. It names a join code's invite and a contact. A device
/// made before suite 3 keeps the id of this key as its member id.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MemberPublic(pub [u8; KEY_LEN]);

impl MemberPublic {
    /// The member's id in the bucket: 32 hex digits of a BLAKE3 derivation from the public
    /// key (says nothing of the person or the device).
    #[must_use]
    pub fn id(&self) -> String {
        to_hex(&blake3_derive_key(MEMBER_ID_CONTEXT, &self.0)[..16])
    }

    #[must_use]
    pub fn to_hex(&self) -> String {
        to_hex(&self.0)
    }

    #[must_use]
    pub fn from_hex(text: &str) -> Option<MemberPublic> {
        hex_array(text).map(MemberPublic)
    }
}

impl fmt::Debug for MemberPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MemberPublic({})", self.to_hex())
    }
}

/// An `azlin-crypto` error as this module's error. A wrong key stays a wrong key. A suite this
/// build does not know, or its policy refuses, stays visible as `Unsupported`, with the code and
/// the number. Bytes that are not what their format says are `Damaged`.
fn suite_error(e: SuiteError) -> CryptoError {
    match e {
        SuiteError::AuthFailed | SuiteError::WrongKey => CryptoError::WrongKey,
        SuiteError::Rng => CryptoError::Random,
        SuiteError::UnknownSuite(_)
        | SuiteError::UnknownAlg(_)
        | SuiteError::Unsupported { .. }
        | SuiteError::Refused(_) => CryptoError::Unsupported(format!("the member key file ({e})")),
        SuiteError::Malformed(_)
        | SuiteError::TooLarge { .. }
        | SuiteError::BadKey(_)
        | SuiteError::CostOutOfRange { .. } => damaged(format!("the member key file ({e})")),
    }
}

/// A member's secret key. It lives in that member's OS keyring, never in the bucket. Wiped when
/// dropped, never printed.
///
/// It holds a suite 3 key. The drive key is sealed to it. The key is P-384 and ML-KEM-1024, from
/// 48 + 64 bytes of seeds. Until the device has rewrapped, the key also holds the X25519 key of
/// before, which opens the wrap of file version 1. The member's id is kept with it. A device made
/// before suite 3 keeps the id it had, because the policy, the roles and the grants name that id.
/// A new key is named by its own key id.
pub struct MemberKey {
    strong: Option<(KemSecret, KemPublic)>,
    legacy: Option<MemberSecret>,
    id: String,
}

/// The bytes in front of the secret in the keyring: the suite's id, a u16 in big endian. An entry
/// of exactly 32 bytes has none. It is the X25519 key of before.
const MEMBER_KEY_TAG_BYTES: usize = 2;

impl MemberKey {
    /// A new key from the OS random source, under the member suite.
    pub fn generate() -> Result<MemberKey, CryptoError> {
        let (public, secret) = kem_keygen(MEMBER_SUITE, &mut OsRng).map_err(suite_error)?;
        Ok(MemberKey {
            id: public.key_id().to_hex(),
            strong: Some((secret, public)),
            legacy: None,
        })
    }

    /// The key of a join code's one-time secret. It is the suite 3 pair the 32 bytes name. The 32
    /// bytes are the X25519 key as well, so the code opens a wrap of file version 1 too. The id is
    /// the invite's.
    pub fn of_invite(invite: &MemberSecret) -> Result<MemberKey, CryptoError> {
        let (public, secret) = kem_keygen_from_seed(MEMBER_SUITE, &invite.0).map_err(suite_error)?;
        Ok(MemberKey {
            id: invite.public().id(),
            strong: Some((secret, public)),
            legacy: Some(MemberSecret::from_bytes(*invite.0)),
        })
    }

    /// The key of an old keyring entry: the X25519 key of before, with its id. It has no suite 3
    /// key yet ([`MemberKey::with_strong_key`]).
    #[must_use]
    pub fn from_legacy(secret: MemberSecret) -> MemberKey {
        MemberKey {
            id: secret.public().id(),
            strong: None,
            legacy: Some(secret),
        }
    }

    /// The key of the bytes the keyring holds ([`MemberKey::to_bytes`]). `id` is the member id kept
    /// with them, when the keyring has one. An entry of 32 bytes is the X25519 key of before. Any
    /// other entry starts with the suite's id.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a suite this build does not know. `Damaged` for bytes of another length
    /// than the suite table gives, for a secret that is no key, and for an id that is no member id.
    pub fn from_bytes(bytes: &[u8], id: Option<&str>) -> Result<MemberKey, CryptoError> {
        if let Some(id) = id {
            check_member(id)?;
        }
        if let Ok(array) = <[u8; KEY_LEN]>::try_from(bytes) {
            let mut key = MemberKey::from_legacy(MemberSecret::from_bytes(array));
            if let Some(id) = id {
                key.id = id.to_string();
            }
            return Ok(key);
        }
        let kept = || damaged("a member key of the keyring is cut short or has a length no suite gives");
        let (tag, rest) = bytes.split_at_checked(MEMBER_KEY_TAG_BYTES).ok_or_else(kept)?;
        let suite = SuiteId(u16::from_be_bytes(tag.try_into().map_err(|_| kept())?));
        if suite != MEMBER_SUITE {
            return Err(CryptoError::Unsupported(format!("a member key of the suite {suite}")));
        }
        let secret_len = kem_secret_len(suite).map_err(suite_error)?;
        let (seeds, rest) = rest.split_at_checked(secret_len).ok_or_else(kept)?;
        let legacy = match <[u8; KEY_LEN]>::try_from(rest) {
            Ok(array) => Some(MemberSecret::from_bytes(array)),
            Err(_) if rest.is_empty() => None,
            Err(_) => return Err(kept()),
        };
        let secret = KemSecret::from_bytes(suite, seeds).map_err(suite_error)?;
        let public = secret.public().map_err(suite_error)?;
        let id = match (id, &legacy) {
            (Some(id), _) => id.to_string(),
            (None, Some(legacy)) => legacy.public().id(),
            (None, None) => public.key_id().to_hex(),
        };
        Ok(MemberKey { strong: Some((secret, public)), legacy, id })
    }

    /// The bytes for the keyring: the suite's id and the seeds, then the X25519 key while the key
    /// has both. A key with no suite 3 part yet gives the 32 bytes of before. Store them only in a
    /// keyring.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::new());
        match &self.strong {
            None => {
                if let Some(legacy) = &self.legacy {
                    out.extend_from_slice(&legacy.0[..]);
                }
            }
            Some((secret, _)) => {
                out.extend_from_slice(&MEMBER_SUITE.0.to_be_bytes());
                out.extend_from_slice(&secret.to_bytes());
                if let Some(legacy) = &self.legacy {
                    out.extend_from_slice(&legacy.0[..]);
                }
            }
        }
        out
    }

    /// The same key with a suite 3 part, made now when it has none. This is the first step of the
    /// rewrap.
    pub fn with_strong_key(mut self) -> Result<MemberKey, CryptoError> {
        if self.strong.is_none() {
            let (public, secret) = kem_keygen(MEMBER_SUITE, &mut OsRng).map_err(suite_error)?;
            self.strong = Some((secret, public));
        }
        Ok(self)
    }

    /// The same key without the X25519 part: nothing in the bucket needs it any more.
    #[must_use]
    pub fn without_legacy_key(mut self) -> MemberKey {
        self.legacy = None;
        self
    }

    /// Whether the key still has the X25519 part of before. As far as this key knows, the wrap of
    /// file version 1 is then not rewrapped yet.
    #[must_use]
    pub fn has_legacy_key(&self) -> bool {
        self.legacy.is_some()
    }

    /// Whether the key has a suite 3 part.
    #[must_use]
    pub fn has_strong_key(&self) -> bool {
        self.strong.is_some()
    }

    /// The member's id: the name of its key file in the bucket.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The suite 3 secret, when the key has one.
    #[must_use]
    pub(crate) fn strong_secret(&self) -> Option<&KemSecret> {
        self.strong.as_ref().map(|(secret, _)| secret)
    }

    /// The X25519 key of before, when the key still has it.
    #[must_use]
    pub(crate) fn legacy_secret(&self) -> Option<&MemberSecret> {
        self.legacy.as_ref()
    }

    /// The public half, which the drive key is sealed to.
    #[must_use]
    pub fn public(&self) -> MemberKeyPublic {
        MemberKeyPublic {
            strong: self.strong.as_ref().map(|(_, public)| public.clone()),
            id: self.id.clone(),
        }
    }
}

impl fmt::Debug for MemberKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MemberKey(***)")
    }
}

/// The public half of a [`MemberKey`]: the suite 3 key (when the key has one) and the member's id.
#[derive(Clone, PartialEq, Eq)]
pub struct MemberKeyPublic {
    strong: Option<KemPublic>,
    id: String,
}

impl MemberKeyPublic {
    /// The member's id.
    #[must_use]
    pub fn id(&self) -> String {
        self.id.clone()
    }

    /// The suite 3 public key, when the member has one.
    #[must_use]
    pub fn strong_key(&self) -> Option<&KemPublic> {
        self.strong.as_ref()
    }
}

impl fmt::Debug for MemberKeyPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.strong {
            Some(public) => write!(f, "MemberKeyPublic({}, {public:?})", self.id),
            None => write!(f, "MemberKeyPublic({}, no suite 3 key)", self.id),
        }
    }
}

/// What the drive key is sealed to ([`MemberWrap::seal`]). A member's public key
/// ([`MemberKeyPublic`]) seals under suite 3. The X25519 key of file version 1 seals in the tests
/// only. No program writes version 1 any more.
pub trait WrapTarget {
    /// The wrap of `drive_key` for `member` in `drive`.
    fn seal_wrap(&self, drive_key: &DriveKey, drive: &str, member: &str) -> Result<MemberWrap, CryptoError>;
}

/// What opens a member wrap ([`MemberWrap::open`]). A [`MemberKey`] opens both versions, and its
/// X25519 part opens version 1. A join code's [`MemberSecret`] opens both as well.
pub trait WrapKey {
    /// The drive key in `wrap`, for the drive `drive`.
    fn open_wrap(&self, wrap: &MemberWrap, drive: &str) -> Result<DriveKey, CryptoError>;
}

impl WrapTarget for MemberKeyPublic {
    fn seal_wrap(&self, drive_key: &DriveKey, drive: &str, member: &str) -> Result<MemberWrap, CryptoError> {
        let Some(public) = &self.strong else {
            return Err(CryptoError::Unsupported(format!(
                "the member key {} has no suite 3 key yet: it gets one when the device unlocks",
                self.id
            )));
        };
        MemberWrap::seal_strong(drive_key, drive, member, public)
    }
}

#[cfg(test)]
impl WrapTarget for MemberPublic {
    fn seal_wrap(&self, drive_key: &DriveKey, drive: &str, member: &str) -> Result<MemberWrap, CryptoError> {
        MemberWrap::seal_legacy(drive_key, drive, member, &self.0)
    }
}

impl WrapKey for MemberKey {
    fn open_wrap(&self, wrap: &MemberWrap, drive: &str) -> Result<DriveKey, CryptoError> {
        match &wrap.envelope {
            Some(_) => match &self.strong {
                Some((secret, _)) => wrap.open_strong(drive, secret),
                None => Err(CryptoError::Unsupported(format!(
                    "the member key {} has no suite 3 key, and the wrap is of file version 2",
                    self.id
                ))),
            },
            None => match &self.legacy {
                Some(legacy) => wrap.open_legacy(drive, legacy),
                None => Err(CryptoError::Unsupported(format!(
                    "the member key {} has no X25519 key any more, and the wrap is of file version 1",
                    self.id
                ))),
            },
        }
    }
}

impl WrapKey for MemberSecret {
    fn open_wrap(&self, wrap: &MemberWrap, drive: &str) -> Result<DriveKey, CryptoError> {
        match &wrap.envelope {
            Some(_) => MemberKey::of_invite(self)?.open_wrap(wrap, drive),
            None => wrap.open_legacy(drive, self),
        }
    }
}

/// The suite a member wrap is sealed under: suite 3, strong-1024 (P-384 and ML-KEM-1024). It is
/// the default of `azlin-crypto`. The policy that writes it is [`Policy::strongest`].
const MEMBER_SUITE: SuiteId = SUITE_STRONG_1024;

/// The most bytes the envelope of a member wrap may have: 30 KiB. Its hex text and the rest of the
/// JSON then fit the cap of a key file (64 KiB, [`crate::limits::named::KEY_FILE`]). Suite 3 needs
/// 1765. A file with a bigger envelope is refused before anything is decoded or allocated.
pub const MEMBER_ENVELOPE_MAX: usize = 30 * 1024;

/// The context of a member wrap's envelope (file version 2). It holds the drive, the member and
/// the drive key's id, each with its length in front. So the wrap opens only for that member and
/// that drive.
fn member_envelope_context(drive: &str, member: &str, drive_key_id: &KeyId) -> Vec<u8> {
    associated_data(
        MEMBER_ENVELOPE_LABEL,
        &[drive.as_bytes(), member.as_bytes(), &drive_key_id.0],
    )
}

/// The drive key sealed to one member's key: `.azlin/keys/<member>.key`. File version 2 holds an
/// AZX envelope of `azlin-crypto` (suite 3). The fields `ephemeral`, `nonce` and `sealed` are those
/// of file version 1, which is only read. They are zero in a wrap of version 2. `envelope` is
/// `None` in a wrap of version 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberWrap {
    /// The member's id ([`MemberKey::id`], [`MemberPublic::id`] or another opaque id).
    pub member: String,
    /// The id of the drive key inside.
    pub drive_key_id: KeyId,
    /// Version 1: the public half of the X25519 key made for this wrap.
    pub ephemeral: [u8; KEY_LEN],
    /// Version 1.
    pub nonce: [u8; NONCE_LEN],
    /// Version 1.
    pub sealed: [u8; KEY_LEN + TAG_LEN],
    /// Version 2: the envelope, from `seal_to` under suite 3. It holds the AZX header, the key
    /// encapsulations, the nonce and the sealed drive key.
    pub envelope: Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
struct MemberFile {
    format: String,
    version: u32,
    kind: String,
    member: String,
    drive_key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ephemeral: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<String>,
    /// Version 2: the envelope's suite. Its header says it too, and the two must agree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suite: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    envelope: Option<String>,
}

impl MemberWrap {
    /// `drive_key` sealed to `to`, the public key of `member`, for the drive `drive`. The drive is
    /// named by its Azlin drive id, or by the bucket's name for a bucket of the user's own. The wrap
    /// opens only for that member and that drive. A [`MemberKeyPublic`] gives a wrap of file
    /// version 2 (suite 3, [`Policy::strongest`]).
    pub fn seal<T: WrapTarget + ?Sized>(
        drive_key: &DriveKey,
        drive: &str,
        member: &str,
        to: &T,
    ) -> Result<MemberWrap, CryptoError> {
        check_member(member)?;
        to.seal_wrap(drive_key, drive, member)
    }

    fn seal_strong(
        drive_key: &DriveKey,
        drive: &str,
        member: &str,
        to: &KemPublic,
    ) -> Result<MemberWrap, CryptoError> {
        check_member(member)?;
        let drive_key_id = drive_key.id();
        let context = member_envelope_context(drive, member, &drive_key_id);
        let envelope = seal_to(&Policy::strongest(), to, &context, drive_key.as_bytes(), &mut OsRng)
            .map_err(suite_error)?;
        if envelope.len() > MEMBER_ENVELOPE_MAX {
            return Err(damaged(format!(
                "the member wrap's envelope has {} bytes, over the cap of {MEMBER_ENVELOPE_MAX}",
                envelope.len()
            )));
        }
        Ok(MemberWrap {
            member: member.to_string(),
            drive_key_id,
            ephemeral: [0u8; KEY_LEN],
            nonce: [0u8; NONCE_LEN],
            sealed: [0u8; KEY_LEN + TAG_LEN],
            envelope: Some(envelope),
        })
    }

    /// The wrap of file version 1, for the tests of the reader. No program writes it.
    #[cfg(test)]
    fn seal_legacy(
        drive_key: &DriveKey,
        drive: &str,
        member: &str,
        to: &[u8; KEY_LEN],
    ) -> Result<MemberWrap, CryptoError> {
        check_member(member)?;
        let drive_key_id = drive_key.id();
        let binding = AzlinMemberWrapV1Binding {
            drive,
            member,
            drive_key_id: &drive_key_id.0,
        };
        let wrap = legacy_seal_azlin_member_wrap_v1(to, &binding, drive_key.as_bytes(), &mut OsRng)
            .map_err(suite_error)?;
        Ok(MemberWrap {
            member: member.to_string(),
            drive_key_id,
            ephemeral: wrap.ephemeral,
            nonce: wrap.nonce,
            sealed: wrap.sealed,
            envelope: None,
        })
    }

    /// The file version of this wrap. Version 2 holds an envelope of `azlin-crypto`. Version 1 holds
    /// the X25519 fields.
    #[must_use]
    pub fn version(&self) -> u32 {
        if self.envelope.is_some() {
            FILE_VERSION_STRONG
        } else {
            FILE_VERSION
        }
    }

    /// The drive key, opened with the member's secret key. That is a [`MemberKey`] or a join
    /// code's [`MemberSecret`]. `WrongKey` for another member's secret or another drive.
    pub fn open<K: WrapKey + ?Sized>(&self, drive: &str, secret: &K) -> Result<DriveKey, CryptoError> {
        secret.open_wrap(self, drive)
    }

    fn open_strong(&self, drive: &str, secret: &KemSecret) -> Result<DriveKey, CryptoError> {
        let Some(envelope) = &self.envelope else {
            return Err(damaged("a member wrap of file version 1 where one of version 2 belongs"));
        };
        let context = member_envelope_context(drive, &self.member, &self.drive_key_id);
        let plain = open_envelope(&Policy::strongest(), secret, &context, envelope).map_err(suite_error)?;
        let drive_key = DriveKey::from_slice(&plain).ok_or_else(|| damaged("a sealed drive key is not 32 bytes"))?;
        if drive_key.id() != self.drive_key_id {
            return Err(damaged("the sealed drive key is not the one its file names"));
        }
        Ok(drive_key)
    }

    fn open_legacy(&self, drive: &str, secret: &MemberSecret) -> Result<DriveKey, CryptoError> {
        if self.envelope.is_some() {
            return Err(damaged("a member wrap of file version 2 where one of version 1 belongs"));
        }
        let binding = AzlinMemberWrapV1Binding {
            drive,
            member: &self.member,
            drive_key_id: &self.drive_key_id.0,
        };
        let wrap = AzlinMemberWrapV1 {
            ephemeral: self.ephemeral,
            nonce: self.nonce,
            sealed: self.sealed,
        };
        let plain = open_azlin_member_wrap_v1(&secret.0, &binding, &wrap).map_err(suite_error)?;
        let drive_key = DriveKey::from_bytes(*plain);
        if drive_key.id() != self.drive_key_id {
            return Err(damaged("the sealed drive key is not the one its file names"));
        }
        Ok(drive_key)
    }

    /// The key file's bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut file = MemberFile {
            format: FORMAT.to_string(),
            version: self.version(),
            kind: KIND_MEMBER.to_string(),
            member: self.member.clone(),
            drive_key_id: self.drive_key_id.to_hex(),
            ephemeral: None,
            nonce: None,
            sealed: None,
            suite: None,
            envelope: None,
        };
        match &self.envelope {
            Some(envelope) => {
                file.suite = peek(envelope).ok().map(|header| header.suite.0);
                file.envelope = Some(to_hex(envelope));
            }
            None => {
                file.ephemeral = Some(to_hex(&self.ephemeral));
                file.nonce = Some(to_hex(&self.nonce));
                file.sealed = Some(to_hex(&self.sealed));
            }
        }
        let mut bytes = serde_json::to_vec_pretty(&file).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// The wrap of a key file, of file version 1 or 2. The envelope of version 2 is checked for
    /// its header and its size only. The suite is judged when the wrap is opened. `Unsupported`
    /// says a suite this build does not know.
    #[deny(clippy::indexing_slicing)]
    pub fn parse(bytes: &[u8]) -> Result<MemberWrap, CryptoError> {
        let file: MemberFile =
            serde_json::from_slice(bytes).map_err(|_| damaged("not a member key file"))?;
        check_file_versions(
            &file.format,
            file.version,
            &file.kind,
            KIND_MEMBER,
            &[FILE_VERSION, FILE_VERSION_STRONG],
        )?;
        check_member(&file.member)?;
        let field = |what: &str| damaged(format!("the member key file's {what}"));
        let drive_key_id = KeyId::from_hex(&file.drive_key_id).ok_or_else(|| field("key id"))?;
        if file.version == FILE_VERSION_STRONG {
            if file.ephemeral.is_some() || file.nonce.is_some() || file.sealed.is_some() {
                return Err(damaged("a member key file of version 2 with the fields of version 1"));
            }
            let text = file.envelope.as_deref().ok_or_else(|| field("envelope"))?;
            if text.len() > 2 * MEMBER_ENVELOPE_MAX {
                return Err(damaged(format!(
                    "the member key file's envelope has {} bytes, over the cap of {MEMBER_ENVELOPE_MAX}",
                    text.len() / 2
                )));
            }
            let envelope = from_hex(text).ok_or_else(|| field("envelope"))?;
            let header = peek(&envelope).map_err(suite_error)?;
            if file.suite.is_some_and(|suite| suite != header.suite.0) {
                return Err(field("suite (it is not the envelope's)"));
            }
            return Ok(MemberWrap {
                member: file.member,
                drive_key_id,
                ephemeral: [0u8; KEY_LEN],
                nonce: [0u8; NONCE_LEN],
                sealed: [0u8; KEY_LEN + TAG_LEN],
                envelope: Some(envelope),
            });
        }
        if file.envelope.is_some() || file.suite.is_some() {
            return Err(damaged("a member key file of version 1 with the fields of version 2"));
        }
        Ok(MemberWrap {
            drive_key_id,
            ephemeral: hex_array(file.ephemeral.as_deref().unwrap_or_default()).ok_or_else(|| field("ephemeral key"))?,
            nonce: hex_array(file.nonce.as_deref().unwrap_or_default()).ok_or_else(|| field("nonce"))?,
            sealed: hex_array(file.sealed.as_deref().unwrap_or_default()).ok_or_else(|| field("sealed key"))?,
            member: file.member,
            envelope: None,
        })
    }
}

/// A key file of this format and version, of the kind expected.
fn check_file(format: &str, version: u32, kind: &str, expected: &str) -> Result<(), CryptoError> {
    check_file_versions(format, version, kind, expected, &[FILE_VERSION])
}

/// A key file of this format, of one of the `versions` and of the kind expected.
fn check_file_versions(
    format: &str,
    version: u32,
    kind: &str,
    expected: &str,
    versions: &[u32],
) -> Result<(), CryptoError> {
    if format != FORMAT {
        return Err(damaged(format!("\"{format}\" is not a drive key file")));
    }
    if !versions.contains(&version) {
        return Err(CryptoError::Unsupported(format!(
            "drive key file version {version}"
        )));
    }
    if kind != expected {
        return Err(damaged(format!("a {kind} key file where a {expected} one belongs")));
    }
    Ok(())
}

/// The value of one Crockford base32 character (either case; `O` reads as 0, `I` and `L` as
/// 1, as Crockford's decoding does).
#[deny(clippy::indexing_slicing)]
fn crockford_value(c: char) -> Option<u32> {
    match c.to_ascii_uppercase() {
        'O' => Some(0),
        'I' | 'L' => Some(1),
        c => CROCKFORD
            .iter()
            .position(|&a| char::from(a) == c)
            .map(|p| p as u32),
    }
}

/// A drive's recovery code. A new code has 256 random bits and is written as 52 Crockford base32
/// symbols in groups of four. A code of 128 bits (26 symbols) made before 2026-12 is still read
/// and typed back, and no code of that length is made any more: [`RecoveryCode::is_classic`] says
/// that it should be replaced. Wiped when dropped, never printed; shown to the user once as
/// [`RecoveryCode::to_text`] (the recovery sheet), typed back with [`RecoveryCode::parse`].
pub struct RecoveryCode {
    bytes: [u8; RECOVERY_CODE_STRONG_LEN],
    len: usize,
}

impl RecoveryCode {
    /// A new code of 256 bits from the OS random source.
    pub fn generate() -> Result<RecoveryCode, CryptoError> {
        let mut code = RecoveryCode {
            bytes: [0u8; RECOVERY_CODE_STRONG_LEN],
            len: RECOVERY_CODE_STRONG_LEN,
        };
        random_bytes(&mut code.bytes)?;
        Ok(code)
    }

    /// A classic code of 128 bits: for reading a code made before 2026-12 and for the tests of
    /// that path. A wrap sealed to it is a classic wrap, which [`RecoveryWrap::rotate`] flags.
    #[must_use]
    pub fn from_bytes(bytes: [u8; RECOVERY_CODE_LEN]) -> RecoveryCode {
        let mut code = RecoveryCode {
            bytes: [0u8; RECOVERY_CODE_STRONG_LEN],
            len: RECOVERY_CODE_LEN,
        };
        for (slot, byte) in code.bytes.iter_mut().zip(bytes) {
            *slot = byte;
        }
        code
    }

    /// A code of 256 bits from its 32 bytes (the shares of a split put it back together).
    #[must_use]
    pub fn from_strong_bytes(bytes: [u8; RECOVERY_CODE_STRONG_LEN]) -> RecoveryCode {
        RecoveryCode {
            bytes,
            len: RECOVERY_CODE_STRONG_LEN,
        }
    }

    /// The code of 16 bytes (a classic code) or 32 bytes (a code of 256 bits); `None` for any
    /// other length.
    #[must_use]
    pub fn from_slice(bytes: &[u8]) -> Option<RecoveryCode> {
        if let Ok(classic) = <[u8; RECOVERY_CODE_LEN]>::try_from(bytes) {
            return Some(RecoveryCode::from_bytes(classic));
        }
        let strong = <[u8; RECOVERY_CODE_STRONG_LEN]>::try_from(bytes).ok()?;
        Some(RecoveryCode::from_strong_bytes(strong))
    }

    /// The code's bytes: 32 for a new code, 16 for a classic one.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or(&[])
    }

    /// Whether this is a classic code of 128 bits, which keeps about 64 bits against a quantum
    /// computer. A drive whose recovery code is classic should make a new one.
    #[must_use]
    pub fn is_classic(&self) -> bool {
        self.len == RECOVERY_CODE_LEN
    }

    /// A new code: 52 Crockford base32 symbols in 13 groups of four (the text of
    /// `azul_crypto::recovery_code`). A classic code: 26 symbols in groups of five (the last of
    /// six), `XXXXX-XXXXX-XXXXX-XXXXX-XXXXXX`, whose last character carries the code's last three
    /// bits and two zero bits.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        if let Ok(strong) = <[u8; RECOVERY_CODE_STRONG_LEN]>::try_from(self.as_bytes()) {
            return code_to_text(&strong);
        }
        let mut symbols = Zeroizing::new(String::with_capacity(RECOVERY_CODE_CHARS));
        let mut buffer: u32 = 0;
        let mut bits: u32 = 0;
        for &byte in self.as_bytes() {
            buffer = ((buffer << 8) | u32::from(byte)) & 0xFFFF;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                symbols.push(char::from(CROCKFORD[((buffer >> bits) & 31) as usize]));
            }
        }
        if bits > 0 {
            symbols.push(char::from(CROCKFORD[((buffer << (5 - bits)) & 31) as usize]));
        }
        buffer.zeroize();
        let mut text = Zeroizing::new(String::with_capacity(RECOVERY_CODE_CHARS + 4));
        for (i, c) in symbols.chars().enumerate() {
            if i > 0 && i % 5 == 0 && i < RECOVERY_CODE_CHARS - 1 {
                text.push('-');
            }
            text.push(c);
        }
        text
    }

    /// The code of its text, as a person types it back: any case, with or without dashes and
    /// spaces, `O` for 0 and `I` / `L` for 1. Exactly 52 symbols give a new code, exactly 26 give a
    /// classic code (whose last two bits must be zero); `None` for anything else.
    #[must_use]
    #[deny(clippy::indexing_slicing)]
    pub fn parse(text: &str) -> Option<RecoveryCode> {
        let symbols = text
            .chars()
            .filter(|c| *c != '-' && !c.is_whitespace())
            .take(CODE_SYMBOLS + 1)
            .count();
        if symbols == CODE_SYMBOLS {
            let secret = code_from_text(text).ok()?;
            return Some(RecoveryCode::from_strong_bytes(*secret.expose()));
        }
        RecoveryCode::parse_classic(text)
    }

    /// The classic code (26 symbols) of `text`.
    #[deny(clippy::indexing_slicing)]
    fn parse_classic(text: &str) -> Option<RecoveryCode> {
        let mut code = RecoveryCode::from_bytes([0u8; RECOVERY_CODE_LEN]);
        let mut filled = 0;
        let mut buffer: u32 = 0;
        let mut bits: u32 = 0;
        let mut symbols = 0;
        for c in text.chars() {
            if c == '-' || c.is_whitespace() {
                continue;
            }
            let value = crockford_value(c)?;
            symbols += 1;
            if symbols > RECOVERY_CODE_CHARS {
                return None;
            }
            buffer = ((buffer << 5) | value) & 0xFFFF;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                *code.bytes.get_mut(filled)? = (buffer >> bits) as u8;
                filled += 1;
            }
        }
        let canonical = symbols == RECOVERY_CODE_CHARS
            && filled == RECOVERY_CODE_LEN
            && bits == 2
            && buffer & 0b11 == 0;
        buffer.zeroize();
        canonical.then_some(code)
    }
}

impl Clone for RecoveryCode {
    fn clone(&self) -> RecoveryCode {
        RecoveryCode {
            bytes: self.bytes,
            len: self.len,
        }
    }
}

impl Drop for RecoveryCode {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

impl fmt::Debug for RecoveryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryCode(***)")
    }
}

/// How the recovery code becomes a key: Argon2id (version 1.3) with this cost and salt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryKdf {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
    pub salt: [u8; SALT_LEN],
}

impl RecoveryKdf {
    /// The cost of a new recovery wrap: the phone cost of the cost registry of `azlin-crypto`
    /// (`COST_PHONE`: 512 MiB, 3 passes, 4 lanes). It takes about a second, once per recovery.
    /// The code itself has 256 bits, the cost is the margin. It is the floor of a new slot
    /// (`Limits::min_new_kdf_memory_kib`). A wrap of before (256 MiB, 3 passes, 1 lane) still
    /// opens, with the cost its file names.
    pub const DEFAULT_MEMORY_KIB: u32 = COST_PHONE.memory_kib;
    pub const DEFAULT_ITERATIONS: u32 = COST_PHONE.passes;
    pub const DEFAULT_PARALLELISM: u32 = COST_PHONE.lanes;
    /// The most a key file may ask for (a file asking for more is refused rather than
    /// exhausting the machine). The cost comes from the bucket - whoever can write to it can
    /// name any - and is paid before the code is known to be right, once per recovery file, so
    /// the maxima are a few times the default's: 1 GiB, 8 passes, 8 lanes, and no more than
    /// 4 GiB-passes of work together (a request of 4 GiB and 64 passes used to be accepted: an
    /// abort on a small device, minutes of CPU on a large one).
    pub const MAX_MEMORY_KIB: u32 = 1024 * 1024;
    pub const MAX_ITERATIONS: u32 = 8;
    pub const MAX_PARALLELISM: u32 = 8;
    /// The most work a key file may ask for: KiB of memory times passes (4 GiB-passes).
    pub const MAX_WORK: u64 = 4 * 1024 * 1024;
    /// The work of the default cost: what every wrap this software writes asks for.
    pub const DEFAULT_WORK: u64 =
        RecoveryKdf::DEFAULT_MEMORY_KIB as u64 * RecoveryKdf::DEFAULT_ITERATIONS as u64;

    /// What this cost asks of a device that derives with it: KiB of memory times passes.
    #[must_use]
    pub fn work(&self) -> u64 {
        u64::from(self.memory_kib) * u64::from(self.iterations)
    }

    /// The default cost with a fresh random salt.
    pub fn fresh() -> Result<RecoveryKdf, CryptoError> {
        RecoveryKdf::with_cost(
            RecoveryKdf::DEFAULT_MEMORY_KIB,
            RecoveryKdf::DEFAULT_ITERATIONS,
            RecoveryKdf::DEFAULT_PARALLELISM,
        )
    }

    /// This cost with a fresh random salt (the tests use a tiny one).
    pub fn with_cost(
        memory_kib: u32,
        iterations: u32,
        parallelism: u32,
    ) -> Result<RecoveryKdf, CryptoError> {
        let mut salt = [0u8; SALT_LEN];
        random_bytes(&mut salt)?;
        let kdf = RecoveryKdf {
            memory_kib,
            iterations,
            parallelism,
            salt,
        };
        kdf.check()?;
        Ok(kdf)
    }

    /// A cost this build derives with: in bounds, and the 8 KiB per lane Argon2 needs.
    fn check(&self) -> Result<(), CryptoError> {
        let lanes = (1..=RecoveryKdf::MAX_PARALLELISM).contains(&self.parallelism);
        let passes = (1..=RecoveryKdf::MAX_ITERATIONS).contains(&self.iterations);
        let memory = self.memory_kib <= RecoveryKdf::MAX_MEMORY_KIB
            && u64::from(self.memory_kib) >= 8 * u64::from(self.parallelism.max(1));
        let work = u64::from(self.memory_kib) * u64::from(self.iterations) <= RecoveryKdf::MAX_WORK;
        if lanes && passes && memory && work {
            Ok(())
        } else {
            Err(CryptoError::Unsupported(format!(
                "an Argon2id cost out of bounds ({} KiB, {} passes, {} lanes)",
                self.memory_kib, self.iterations, self.parallelism
            )))
        }
    }

    /// The root key of `code`: Argon2id over the code's bytes (16 or 32) and the salt, through the
    /// password-hash role of `azlin-crypto`. The cost is checked against this crate's maxima and
    /// the caps of the policy before any memory is taken, and the memory is wiped afterwards.
    fn root(&self, code: &RecoveryCode) -> Result<Zeroizing<[u8; KEY_LEN]>, CryptoError> {
        self.check()?;
        let cost = KdfCost {
            memory_kib: self.memory_kib,
            passes: self.iterations,
            lanes: self.parallelism,
        };
        let policy = Policy::strongest();
        check_cost(&policy, &cost).map_err(kdf_error)?;
        let mut memory = KdfMemory::try_new(&cost).map_err(kdf_error)?;
        let root = password_hash_in(&policy, code.as_bytes(), &self.salt, &cost, &mut memory);
        memory.zeroize();
        let root = root.map_err(kdf_error)?;
        Ok(Zeroizing::new(*root.expose()))
    }
}

/// A refusal of the password-hash role as a key file error.
fn kdf_error(e: SuiteError) -> CryptoError {
    match e {
        SuiteError::CostOutOfRange { .. } => CryptoError::Unsupported(format!(
            "an Argon2id cost out of bounds or more memory than this device can give ({e})"
        )),
        other => damaged(format!("the recovery key derivation ({other})")),
    }
}

fn recovery_aad(
    kind: RecoveryWrapKind,
    drive: &str,
    kdf: &RecoveryKdf,
    drive_key_id: &KeyId,
) -> Vec<u8> {
    let label = match kind {
        RecoveryWrapKind::Classic => RECOVERY_AAD_LABEL,
        RecoveryWrapKind::Strong => RECOVERY_AAD_LABEL_STRONG,
    };
    associated_data(
        label,
        &[
            drive.as_bytes(),
            &kdf.memory_kib.to_le_bytes(),
            &kdf.iterations.to_le_bytes(),
            &kdf.parallelism.to_le_bytes(),
            &kdf.salt,
            &drive_key_id.0,
        ],
    )
}

/// Which recovery code a wrap is for. The key file says it with its version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryWrapKind {
    /// File version 1: a code of 128 bits. It is read, and no new wrap is of this kind.
    Classic,
    /// File version 2: a code of 256 bits, its wrapping key derived with its own context, its
    /// associated data with its own label.
    Strong,
}

/// The drive key sealed to the recovery code: `.azlin/keys/recovery.key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryWrap {
    pub kind: RecoveryWrapKind,
    pub drive_key_id: KeyId,
    pub kdf: RecoveryKdf,
    pub nonce: [u8; NONCE_LEN],
    pub sealed: [u8; KEY_LEN + TAG_LEN],
}

#[derive(Serialize, Deserialize)]
struct KdfFile {
    algorithm: String,
    version: u32,
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
    salt: String,
}

#[derive(Serialize, Deserialize)]
struct RecoveryFile {
    format: String,
    version: u32,
    kind: String,
    drive_key_id: String,
    kdf: KdfFile,
    nonce: String,
    sealed: String,
}

impl RecoveryWrapKind {
    /// The kind of wrap a code opens.
    #[must_use]
    fn of_code(code: &RecoveryCode) -> RecoveryWrapKind {
        if code.is_classic() {
            RecoveryWrapKind::Classic
        } else {
            RecoveryWrapKind::Strong
        }
    }

    fn context(self) -> &'static str {
        match self {
            RecoveryWrapKind::Classic => RECOVERY_WRAP_CONTEXT,
            RecoveryWrapKind::Strong => RECOVERY_WRAP_CONTEXT_STRONG,
        }
    }

    fn file_version(self) -> u32 {
        match self {
            RecoveryWrapKind::Classic => FILE_VERSION,
            RecoveryWrapKind::Strong => FILE_VERSION_STRONG,
        }
    }
}

impl RecoveryWrap {
    /// `drive_key` sealed to `code` for the drive `drive`, the code's key derived with `kdf`
    /// (its cost and salt are bound into the wrap: a lowered cost does not open it). A code of
    /// 256 bits gives a wrap of file version 2. The only source of a classic code is a code typed
    /// back from before 2026-12, and a wrap of this kind is flagged by [`RecoveryWrap::rotate`].
    pub fn seal(
        drive_key: &DriveKey,
        drive: &str,
        code: &RecoveryCode,
        kdf: RecoveryKdf,
    ) -> Result<RecoveryWrap, CryptoError> {
        let kind = RecoveryWrapKind::of_code(code);
        let root = kdf.root(code)?;
        let wrapping_key = blake3_derive_key(kind.context(), &root[..]);
        let drive_key_id = drive_key.id();
        let (nonce, sealed) = seal_drive_key(
            &wrapping_key,
            drive_key,
            &recovery_aad(kind, drive, &kdf, &drive_key_id),
        )?;
        Ok(RecoveryWrap {
            kind,
            drive_key_id,
            kdf,
            nonce,
            sealed,
        })
    }

    /// The drive key, opened with the recovery code. `WrongKey` for a wrong code (or another
    /// drive), and at once, without the Argon2id run, for a code of the other length than the
    /// wrap's.
    pub fn open(&self, drive: &str, code: &RecoveryCode) -> Result<DriveKey, CryptoError> {
        if RecoveryWrapKind::of_code(code) != self.kind {
            return Err(CryptoError::WrongKey);
        }
        let root = self.kdf.root(code)?;
        let wrapping_key = blake3_derive_key(self.kind.context(), &root[..]);
        open_drive_key(
            &wrapping_key,
            &self.nonce,
            &self.sealed,
            &recovery_aad(self.kind, drive, &self.kdf, &self.drive_key_id),
            &self.drive_key_id,
        )
    }

    /// Whether the wrap is of a classic code of 128 bits, so the drive should get a new recovery
    /// code of 256 bits and a new wrap in place of this one.
    #[must_use]
    pub fn rotate(&self) -> bool {
        self.kind == RecoveryWrapKind::Classic
    }

    /// The key file's bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let file = RecoveryFile {
            format: FORMAT.to_string(),
            version: self.kind.file_version(),
            kind: KIND_RECOVERY.to_string(),
            drive_key_id: self.drive_key_id.to_hex(),
            kdf: KdfFile {
                algorithm: ARGON2ID.to_string(),
                version: ARGON2_VERSION,
                memory_kib: self.kdf.memory_kib,
                iterations: self.kdf.iterations,
                parallelism: self.kdf.parallelism,
                salt: to_hex(&self.kdf.salt),
            },
            nonce: to_hex(&self.nonce),
            sealed: to_hex(&self.sealed),
        };
        let mut bytes = serde_json::to_vec_pretty(&file).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// The wrap of a key file (version 1 or 2); its cost must be one this build derives with.
    #[deny(clippy::indexing_slicing)]
    pub fn parse(bytes: &[u8]) -> Result<RecoveryWrap, CryptoError> {
        let file: RecoveryFile =
            serde_json::from_slice(bytes).map_err(|_| damaged("not a recovery key file"))?;
        check_file_versions(
            &file.format,
            file.version,
            &file.kind,
            KIND_RECOVERY,
            &[FILE_VERSION, FILE_VERSION_STRONG],
        )?;
        let kind = if file.version == FILE_VERSION_STRONG {
            RecoveryWrapKind::Strong
        } else {
            RecoveryWrapKind::Classic
        };
        if file.kdf.algorithm != ARGON2ID || file.kdf.version != ARGON2_VERSION {
            return Err(CryptoError::Unsupported(format!(
                "the key derivation {} version {}",
                file.kdf.algorithm, file.kdf.version
            )));
        }
        let field = |what: &str| damaged(format!("the recovery key file's {what}"));
        let kdf = RecoveryKdf {
            memory_kib: file.kdf.memory_kib,
            iterations: file.kdf.iterations,
            parallelism: file.kdf.parallelism,
            salt: hex_array(&file.kdf.salt).ok_or_else(|| field("salt"))?,
        };
        kdf.check()?;
        Ok(RecoveryWrap {
            kind,
            drive_key_id: KeyId::from_hex(&file.drive_key_id).ok_or_else(|| field("key id"))?,
            kdf,
            nonce: hex_array(&file.nonce).ok_or_else(|| field("nonce"))?,
            sealed: hex_array(&file.sealed).ok_or_else(|| field("sealed key"))?,
        })
    }
}

// ==== The key chain: the drive keys from before a rotation ====

/// The drive keys from before the drive's key rotations, each sealed under the key that replaced
/// it, so whoever holds the drive's current key opens every older one - and with it the file
/// keys wrapped before the rotation: the old pointers of the history, the trash and the versions
/// a restore puts back. The chain is the rotation's honest price: the history older than the
/// rotation stays readable to anyone who held the old key (and can fetch the ciphertext); only
/// the files re-encrypted since are out of its reach.
///
/// The chain is a file in the bucket ([`CHAIN_KEY_FILE`]) that holds no key in the clear: the key
/// recovered from the recovery code, a member's wrap or a join code is the current one, and it
/// opens the rest. A rotation adds one link, K1 sealed under K2 ([`KeyChain::add`]), before it
/// lets go of K1. Nothing prunes it here: a link goes only when no object that needs its key is
/// left (past retention, or re-encrypted).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyChain {
    links: Vec<ChainLink>,
}

/// One older key sealed under the key that replaced it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ChainLink {
    /// The id of the older drive key inside.
    older: KeyId,
    /// The id of the drive key that seals it.
    newer: KeyId,
    nonce: [u8; NONCE_LEN],
    sealed: [u8; KEY_LEN + TAG_LEN],
}

#[derive(Serialize, Deserialize)]
struct ChainFile {
    format: String,
    version: u32,
    kind: String,
    links: Vec<ChainLinkFile>,
}

#[derive(Serialize, Deserialize)]
struct ChainLinkFile {
    older: String,
    newer: String,
    nonce: String,
    sealed: String,
}

fn chain_aad(drive: &str, older: &KeyId, newer: &KeyId) -> Vec<u8> {
    associated_data(CHAIN_AAD_LABEL, &[drive.as_bytes(), &older.0, &newer.0])
}

impl KeyChain {
    /// A chain without a link: a drive that was never rotated.
    #[must_use]
    pub fn new() -> KeyChain {
        KeyChain::default()
    }

    /// Whether the chain holds no link.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    /// The links.
    #[must_use]
    pub fn len(&self) -> usize {
        self.links.len()
    }

    /// The ids of the older keys the chain holds.
    #[must_use]
    pub fn older_ids(&self) -> Vec<KeyId> {
        self.links.iter().map(|link| link.older).collect()
    }

    /// Seals `older` under `newer`, the key that replaces it, for the drive `drive`. A link for
    /// the same older key is replaced (a rotation that runs again adds it once).
    pub fn add(
        &mut self,
        drive: &str,
        older: &DriveKey,
        newer: &DriveKey,
    ) -> Result<(), CryptoError> {
        let (older_id, newer_id) = (older.id(), newer.id());
        if older_id == newer_id {
            return Err(damaged("a key chain link from a key to itself"));
        }
        if self.links.len() >= CHAIN_MAX_LINKS && !self.links.iter().any(|l| l.older == older_id) {
            return Err(CryptoError::Unsupported(format!(
                "a key chain of more than {CHAIN_MAX_LINKS} links"
            )));
        }
        let wrapping_key = newer.derive(CHAIN_WRAP_CONTEXT);
        let (nonce, sealed) = seal_drive_key(
            &wrapping_key,
            older,
            &chain_aad(drive, &older_id, &newer_id),
        )?;
        self.links.retain(|link| link.older != older_id);
        self.links.push(ChainLink {
            older: older_id,
            newer: newer_id,
            nonce,
            sealed,
        });
        Ok(())
    }

    /// The drive keys before `newest` the chain opens, the nearest first: the one `newest`
    /// replaced, the one that replaced, and so on. A link that does not open (changed, sealed
    /// for another drive) is passed over: a chain only gives keys it proves, and a link that
    /// somebody planted for a key (the file is the bucket's, anyone who can write there can add a
    /// line) does not hide the genuine link of the same key, wherever it stands in the file. The
    /// walk ends where no link opens.
    #[must_use]
    pub fn open(&self, drive: &str, newest: &DriveKey) -> Vec<DriveKey> {
        let mut keys: Vec<DriveKey> = Vec::new();
        let mut seen = vec![newest.id()];
        let mut current = newest.clone();
        // Each link is used at most once.
        for _ in 0..self.links.len() {
            let wrapping_key = current.derive(CHAIN_WRAP_CONTEXT);
            let current_id = current.id();
            let Some((link, older)) = self
                .links
                .iter()
                .filter(|link| link.newer == current_id && !seen.contains(&link.older))
                .find_map(|link| {
                    open_drive_key(
                        &wrapping_key,
                        &link.nonce,
                        &link.sealed,
                        &chain_aad(drive, &link.older, &link.newer),
                        &link.older,
                    )
                    // collapse-ok: a link that does not open is passed over, the next one is tried.
                    .ok()
                    .map(|older| (link, older))
                })
            else {
                break;
            };
            seen.push(link.older);
            keys.push(older.clone());
            current = older;
        }
        keys
    }

    /// The chain file's bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let file = ChainFile {
            format: FORMAT.to_string(),
            version: FILE_VERSION,
            kind: KIND_CHAIN.to_string(),
            links: self
                .links
                .iter()
                .map(|link| ChainLinkFile {
                    older: link.older.to_hex(),
                    newer: link.newer.to_hex(),
                    nonce: to_hex(&link.nonce),
                    sealed: to_hex(&link.sealed),
                })
                .collect(),
        };
        let mut bytes = serde_json::to_vec_pretty(&file).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// The chain of a key chain file; a file over [`CHAIN_MAX_BYTES`] or holding more than
    /// [`CHAIN_MAX_LINKS`] links is refused.
    #[deny(clippy::indexing_slicing)]
    pub fn parse(bytes: &[u8]) -> Result<KeyChain, CryptoError> {
        if bytes.len() > CHAIN_MAX_BYTES {
            return Err(damaged("a key chain file of an unreasonable size"));
        }
        let file: ChainFile =
            serde_json::from_slice(bytes).map_err(|_| damaged("not a key chain file"))?;
        check_file(&file.format, file.version, &file.kind, KIND_CHAIN)?;
        if file.links.len() > CHAIN_MAX_LINKS {
            return Err(damaged("a key chain with an unreasonable number of links"));
        }
        let field = |what: &str| damaged(format!("the key chain file's {what}"));
        let links = file
            .links
            .iter()
            .map(|link| {
                Ok(ChainLink {
                    older: KeyId::from_hex(&link.older).ok_or_else(|| field("older key id"))?,
                    newer: KeyId::from_hex(&link.newer).ok_or_else(|| field("newer key id"))?,
                    nonce: hex_array(&link.nonce).ok_or_else(|| field("nonce"))?,
                    sealed: hex_array(&link.sealed).ok_or_else(|| field("sealed key"))?,
                })
            })
            .collect::<Result<Vec<_>, CryptoError>>()?;
        Ok(KeyChain { links })
    }
}

/// Puts the key chain at [`CHAIN_KEY_FILE`] in `bucket` (the bucket itself, below any encrypted
/// drive).
pub fn store_key_chain(bucket: &dyn Drive, chain: &KeyChain) -> Result<(), DriveError> {
    bucket.put(CHAIN_KEY_FILE, &chain.to_bytes())
}

/// The drive's key chain from `bucket`; `None` for a drive that was never rotated.
///
/// A file over the size a chain can have is [`DriveError::Corrupt`], like one that does not parse
/// (whoever can write to the bucket can plant either); a bucket that cannot be asked is an error
/// of its own.
pub fn load_key_chain(bucket: &dyn Drive) -> Result<Option<KeyChain>, DriveError> {
    let bytes = match crate::limits::named::KEY_CHAIN.read_from(bucket, CHAIN_KEY_FILE) {
        Ok(bytes) => bytes,
        Err(DriveError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    KeyChain::parse(&bytes)
        .map(Some)
        .map_err(|e| e.for_key(CHAIN_KEY_FILE))
}

/// Puts `wrap` at `.azlin/keys/<member>.key` in `bucket` (the bucket itself, below any
/// encrypted drive).
pub fn store_member_wrap(bucket: &dyn Drive, wrap: &MemberWrap) -> Result<(), DriveError> {
    let key = member_key_file(&wrap.member).map_err(|e| e.for_key(&wrap.member))?;
    bucket.put(&key, &wrap.to_bytes())
}

/// The wrap of `member` from `bucket`.
pub fn load_member_wrap(bucket: &dyn Drive, member: &str) -> Result<MemberWrap, DriveError> {
    let key = member_key_file(member).map_err(|e| e.for_key(member))?;
    let bytes = crate::limits::named::KEY_FILE.read_from(bucket, &key)?;
    MemberWrap::parse(&bytes).map_err(|e| e.for_key(&key))
}

/// Every member's key file in `bucket` (`.azlin/keys/<member>.key`), its bytes by member id:
/// not the recovery wrap, not a journal (`_rotation.key`), not an invite's one-time wrap. A
/// file that holds no member wrap is left out. This is the record of a drive whose index has
/// no policy yet (`crate::meta::policy`).
pub fn load_member_wraps(bucket: &dyn Drive) -> Result<BTreeMap<String, Vec<u8>>, DriveError> {
    let mut wraps = BTreeMap::new();
    for object in crate::ops::list_all(bucket, KEYS_PREFIX)? {
        let Some(member) = object
            .key
            .strip_prefix(KEYS_PREFIX)
            .and_then(|rest| rest.strip_suffix(".key"))
        else {
            continue;
        };
        if check_member(member).is_err() || member.starts_with(INVITE_PREFIX) {
            continue;
        }
        let bytes = match crate::limits::named::KEY_FILE.read_from(bucket, &object.key) {
            Ok(bytes) => bytes,
            // Gone meanwhile, or bigger than any key file is: it is no member's wrap.
            Err(DriveError::NotFound { .. } | DriveError::Corrupt { .. }) => continue,
            Err(e) => return Err(e),
        };
        if MemberWrap::parse(&bytes).is_ok_and(|wrap| wrap.member == member) {
            wraps.insert(member.to_string(), bytes);
        }
    }
    Ok(wraps)
}

/// Puts `wrap` at `.azlin/keys/recovery.key` in `bucket`. A wrap leaves the device through
/// [`super::device::publish_recovery_wrap`] only, which asks for the evidence that the key it seals
/// is in the keyring.
pub(crate) fn store_recovery_wrap(bucket: &dyn Drive, wrap: &RecoveryWrap) -> Result<(), DriveError> {
    bucket.put(RECOVERY_KEY_FILE, &wrap.to_bytes())
}

/// The recovery wrap from `bucket`.
pub fn load_recovery_wrap(bucket: &dyn Drive) -> Result<RecoveryWrap, DriveError> {
    let bytes = crate::limits::named::KEY_FILE.read_from(bucket, RECOVERY_KEY_FILE)?;
    RecoveryWrap::parse(&bytes).map_err(|e| e.for_key(RECOVERY_KEY_FILE))
}

#[cfg(test)]
#[path = "keys_member_test.rs"]
mod keys_member_test;

#[cfg(test)]
#[path = "keys_recovery_test.rs"]
mod keys_recovery_test;
