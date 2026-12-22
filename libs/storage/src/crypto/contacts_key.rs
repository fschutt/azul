//! The secret half of a contact key (crypto audit 2026-12-09, row CRYPTO-D1-12).
//!
//! A contact key is a suite 4 key ([`ContactKey`]): the shares of a recovery code are sealed to it
//! under suite 4. A key a device made before is a suite 3 key or the X25519 key of before suite 3
//! ([`MemberKey`]); it still opens the shares sealed to it, and nothing is sealed to it any more.
//! [`ContactSecret`] is either, as the keyring has it. [`BoxKey`] is what opens a box.

use std::fmt;

use azul_crypto::{
    kem::{kem_keygen, KemSecret},
    registry::SUITE_ROOT_1024,
    SuiteId,
};
use zeroize::Zeroizing;

use super::{damaged, suite_error, ContactPublic};
use crate::crypto::{
    keys::{MemberKey, MemberSecret},
    random::OsRng,
    CryptoError, KEY_LEN,
};

/// The bytes in front of the secret in the keyring: the suite's id, a u16 in big endian.
const KEY_TAG_BYTES: usize = 2;

/// What opens a sealed share or a reply: the suite part of a key (an envelope) or the X25519 part of
/// before suite 3 (a box of the version before).
pub trait BoxKey {
    /// The secret of the key's suite, when it has one.
    fn envelope_secret(&self) -> Option<&KemSecret>;
    /// The X25519 key of before suite 3, when the key still has it.
    fn before_secret(&self) -> Option<&MemberSecret>;
}

impl BoxKey for MemberKey {
    fn envelope_secret(&self) -> Option<&KemSecret> {
        self.strong_secret()
    }

    fn before_secret(&self) -> Option<&MemberSecret> {
        self.legacy_secret()
    }
}

/// A contact key: a suite 4 key made on the contact's device for one owner. Wiped when dropped, never
/// printed.
pub struct ContactKey {
    secret: KemSecret,
    public: ContactPublic,
}

impl ContactKey {
    /// A new key from the operating system's random source.
    ///
    /// # Errors
    ///
    /// `Random` when the source fails.
    pub fn generate() -> Result<ContactKey, CryptoError> {
        let (public, secret) = kem_keygen(SUITE_ROOT_1024, &mut OsRng).map_err(suite_error)?;
        Ok(ContactKey { secret, public: ContactPublic(public) })
    }

    /// The public half: what the owner seals a share to.
    #[must_use]
    pub fn public(&self) -> &ContactPublic {
        &self.public
    }

    /// The key's id, as the keyring and the envelope's header name it.
    #[must_use]
    pub fn id(&self) -> String {
        self.public.id()
    }

    /// The bytes for the keyring: the suite's id and the seeds. Store them only in a keyring.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::new());
        out.extend_from_slice(&SUITE_ROOT_1024.0.to_be_bytes());
        out.extend_from_slice(&self.secret.to_bytes());
        out
    }

    /// Whether the keyring bytes are those of a [`ContactKey`]: they start with suite 4. The X25519
    /// key of before suite 3 has exactly [`KEY_LEN`] bytes and no suite in front, so those bytes are
    /// never taken for a suite 4 key, whatever their first two bytes are.
    #[must_use]
    pub fn is_stored_here(bytes: &[u8]) -> bool {
        bytes.len() != KEY_LEN && bytes.get(..KEY_TAG_BYTES) == Some(&SUITE_ROOT_1024.0.to_be_bytes()[..])
    }

    /// The key of the bytes the keyring holds ([`ContactKey::to_bytes`]).
    ///
    /// # Errors
    ///
    /// `Damaged` for bytes of another length than the suite gives, and for a secret that is no key.
    /// `Unsupported` for another suite.
    pub fn from_bytes(bytes: &[u8]) -> Result<ContactKey, CryptoError> {
        let (tag, seeds) = bytes
            .split_at_checked(KEY_TAG_BYTES)
            .ok_or_else(|| damaged("a contact key of the keyring is cut short"))?;
        let suite = SuiteId(u16::from_be_bytes([tag[0], tag[1]]));
        if suite != SUITE_ROOT_1024 {
            return Err(CryptoError::Unsupported(format!("a contact key of the suite {suite}")));
        }
        let secret = KemSecret::from_bytes(suite, seeds).map_err(suite_error)?;
        let public = ContactPublic(secret.public().map_err(suite_error)?);
        Ok(ContactKey { secret, public })
    }
}

impl BoxKey for ContactKey {
    fn envelope_secret(&self) -> Option<&KemSecret> {
        Some(&self.secret)
    }

    fn before_secret(&self) -> Option<&MemberSecret> {
        None
    }
}

impl fmt::Debug for ContactKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ContactKey(***)")
    }
}

/// A key of the contact's keyring entry: a suite 4 [`ContactKey`], or a key a version before made.
#[derive(Debug)]
pub enum ContactSecret {
    /// A key of the version that seals to suite 4.
    Suite4(ContactKey),
    /// A suite 3 key, or the X25519 key of before suite 3: it opens what was sealed to it.
    Before(MemberKey),
}

impl ContactSecret {
    /// The key's id: the name of its entry in the keyring.
    #[must_use]
    pub fn id(&self) -> String {
        match self {
            ContactSecret::Suite4(key) => key.id(),
            ContactSecret::Before(key) => key.id().to_string(),
        }
    }

    /// The public half, when the key has a suite part: a suite 4 key, or a suite 3 key (a key of
    /// before suite 3 has the X25519 part only).
    #[must_use]
    pub fn contact_public(&self) -> Option<ContactPublic> {
        match self {
            ContactSecret::Suite4(key) => Some(key.public().clone()),
            ContactSecret::Before(key) => ContactPublic::of_key(key),
        }
    }
}

impl BoxKey for ContactSecret {
    fn envelope_secret(&self) -> Option<&KemSecret> {
        match self {
            ContactSecret::Suite4(key) => key.envelope_secret(),
            ContactSecret::Before(key) => key.envelope_secret(),
        }
    }

    fn before_secret(&self) -> Option<&MemberSecret> {
        match self {
            ContactSecret::Suite4(_) => None,
            ContactSecret::Before(key) => key.before_secret(),
        }
    }
}
