//! The seam to the library that does the OpenPGP work: requests and answers in plain bytes and in the
//! types of this module. No type of a library is in it, so an engine can be linked, live in another
//! process, or be exchanged.
//!
//! What an engine promises (every engine passes the same tests):
//!
//! - It takes binary data only; armor is read in front of it ([`crate::armor`]).
//! - It never panics on any input and keeps the caps of [`Limits`].
//! - It gives out the text of an encrypted message only after the integrity of the WHOLE message was
//!   checked. A message without integrity protection is [`Error::Refused`], an altered one
//!   [`Error::Damaged`].
//! - A signature over MD5, SHA-1 or RIPEMD-160 is [`Status::WeakHash`], never good.
//! - User IDs, subkeys and expiry times in a [`Cert`] are only those that the key itself signed.
//! - Its answer about time uses `now` of the request; it reads no clock and takes its random bytes from
//!   the caller.

use core::fmt;

use azul_crypto::Rng;

use crate::{
    address,
    error::Error,
    limits::Limits,
    secret::{SecretBytes, SecretText},
};

/// The fingerprint of a key: 20 bytes (version 4) or 32 bytes (version 6).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fingerprint(Vec<u8>);

impl Fingerprint {
    /// The fingerprint of these bytes; `None` for another length.
    #[must_use]
    pub fn new(bytes: &[u8]) -> Option<Fingerprint> {
        matches!(bytes.len(), 20 | 32).then(|| Fingerprint(bytes.to_vec()))
    }

    /// Reads hexadecimal digits, blanks between them allowed.
    #[must_use]
    pub fn parse(text: &str) -> Option<Fingerprint> {
        let digits: Vec<u8> =
            text.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16).and_then(|d| u8::try_from(d).ok())).collect::<Option<_>>()?;
        if digits.len() % 2 != 0 {
            return None;
        }
        let bytes: Vec<u8> = digits.chunks_exact(2).filter_map(|pair| Some(pair.first()? << 4 | pair.get(1)?)).collect();
        Fingerprint::new(&bytes)
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The key ID: the last eight bytes of a version 4 fingerprint, the first eight of a version 6 one.
    #[must_use]
    pub fn key_id(&self) -> KeyId {
        let part = if self.0.len() == 20 { self.0.last_chunk::<8>() } else { self.0.first_chunk::<8>() };
        KeyId(part.copied().unwrap_or_default())
    }

    /// Hexadecimal capitals without blanks: a file name, a field of the key book.
    #[must_use]
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02X}")).collect()
    }

    /// Groups of four digits, as people compare them.
    #[must_use]
    pub fn groups(&self) -> String {
        let hex = self.hex();
        let mut out = String::with_capacity(hex.len() + hex.len() / 4);
        for (at, c) in hex.chars().enumerate() {
            if at > 0 && at % 4 == 0 {
                out.push(' ');
            }
            out.push(c);
        }
        out
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

/// The 64-bit ID of a key. Two keys can have the same one on purpose: it finds a key, it never proves one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyId(pub [u8; 8]);

impl KeyId {
    /// The ID of a recipient that is hidden.
    pub const HIDDEN: KeyId = KeyId([0; 8]);

    #[must_use]
    pub fn hex(self) -> String {
        self.0.iter().map(|b| format!("{b:02X}")).collect()
    }

    /// Reads sixteen hexadecimal digits.
    #[must_use]
    pub fn parse(text: &str) -> Option<KeyId> {
        if text.len() != 16 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u64::from_str_radix(text, 16).ok().map(|n| KeyId(n.to_be_bytes()))
    }
}

/// The kind of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    /// Ed25519 / X25519.
    Curve25519,
    /// NIST P-256, P-384 or P-521: the number.
    Nist(u16),
    /// Brainpool: the number.
    Brainpool(u16),
    /// RSA: the bits of the modulus.
    Rsa(u16),
}

impl fmt::Display for Algorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Algorithm::Curve25519 => f.write_str("Curve25519"),
            Algorithm::Nist(bits) => write!(f, "NIST P-{bits}"),
            Algorithm::Brainpool(bits) => write!(f, "Brainpool P{bits}"),
            Algorithm::Rsa(bits) => write!(f, "RSA {bits}"),
        }
    }
}

/// A public key with what the engine checked of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Cert {
    /// The key as binary OpenPGP data, reduced to what the engine checked.
    pub data: Vec<u8>,
    pub fingerprint: Fingerprint,
    pub algorithm: Algorithm,
    /// Seconds since 1970.
    pub created: i64,
    /// When it stops being valid; `None`: never.
    pub expires: Option<i64>,
    pub revoked: bool,
    /// The user IDs the key signed itself and did not revoke, the main one first.
    pub user_ids: Vec<String>,
    /// The IDs of the keys messages are encrypted to.
    pub encryption_ids: Vec<KeyId>,
    /// The IDs of the keys it signs with.
    pub signing_ids: Vec<KeyId>,
}

impl fmt::Debug for Cert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cert").field("fingerprint", &self.fingerprint).field("user_ids", &self.user_ids).finish_non_exhaustive()
    }
}

/// Whether a key can be used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validity {
    Valid,
    /// Expired at this time.
    Expired(i64),
    Revoked,
    /// It has no key for the purpose.
    NotForThis,
}

impl Cert {
    /// Whether one of its user IDs is this address.
    #[must_use]
    pub fn has_address(&self, wanted: &str) -> bool {
        self.user_ids.iter().filter_map(|id| address::of_user_id(id)).any(|own| address::same(&own, wanted))
    }

    /// The first address of its user IDs.
    #[must_use]
    pub fn address(&self) -> Option<String> {
        self.user_ids.iter().find_map(|id| address::of_user_id(id))
    }

    /// Whether messages can be encrypted to it now.
    #[must_use]
    pub fn for_encryption(&self, now: i64) -> Validity {
        self.validity(now, &self.encryption_ids)
    }

    /// Whether it is valid now as a key that signs.
    #[must_use]
    pub fn for_signing(&self, now: i64) -> Validity {
        self.validity(now, &self.signing_ids)
    }

    fn validity(&self, now: i64, keys: &[KeyId]) -> Validity {
        match self.expires {
            _ if self.revoked => Validity::Revoked,
            Some(at) if at <= now => Validity::Expired(at),
            _ if keys.is_empty() => Validity::NotForThis,
            _ => Validity::Valid,
        }
    }

    /// Whether the key ID is one of its keys.
    #[must_use]
    pub fn has_id(&self, id: KeyId) -> bool {
        self.fingerprint.key_id() == id || self.encryption_ids.contains(&id) || self.signing_ids.contains(&id)
    }
}

/// An own key: the public half and the secret one, open (not under a passphrase).
#[derive(Debug)]
pub struct SecretKey {
    pub cert: Cert,
    /// The transferable secret key as binary OpenPGP data.
    pub secret: SecretBytes,
}

/// A key to make. It is Ed25519 for signing and X25519 for encryption; there is no other choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewKey {
    /// `Ada Lovelace <ada@example.org>`.
    pub user_id: String,
    pub created: i64,
    /// `None`: it does not expire.
    pub expires: Option<i64>,
}

/// Why a key is revoked (RFC 9580, section 5.2.3.31).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationReason {
    Unspecified,
    Superseded,
    Compromised,
    Retired,
}

/// Who a message is encrypted to, readable by anyone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipients {
    pub ids: Vec<KeyId>,
    /// How many recipients are hidden.
    pub hidden: usize,
}

/// Who made a signature, as the signature says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issuer {
    pub id: Option<KeyId>,
    pub fingerprint: Option<Fingerprint>,
}

/// What the engine found out about one signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub issuer: Issuer,
    pub status: Status,
    /// When it was made, as it says; 0 when it does not say.
    pub made: i64,
}

/// The outcome for one signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// It is a signature of this key over exactly this text, made while the key was valid.
    Good(Cert),
    /// It is a signature of this key, but the key was expired when it was made, or the signature is.
    Expired(Cert),
    /// It is a signature of this key, and the key is revoked.
    Revoked(Cert),
    /// It is no signature over this text.
    Bad,
    /// No key for it is known.
    UnknownKey,
    /// It is made over a hash that can be forged.
    WeakHash,
    /// Its algorithm or its form is not known or not allowed.
    Unsupported,
}

/// Where an engine looks for the public key of a signature.
pub trait Certs {
    /// The keys that have this ID, at most `Limits::same_id`, each once.
    fn with_id(&self, id: KeyId) -> Vec<Cert>;

    /// Whether the key is known as a key of this address. A key is kept with the user ID of its contact alone, so
    /// what [`Certs::with_id`] gives may name another address of the same key.
    fn is_of(&self, cert: &Cert, address: &str) -> bool {
        cert.has_address(address)
    }
}

/// No keys at all.
pub struct NoCerts;

impl Certs for NoCerts {
    fn with_id(&self, _: KeyId) -> Vec<Cert> {
        Vec::new()
    }
}

/// A message that was opened.
#[derive(Debug)]
pub struct Opened {
    /// The text, checked as a whole.
    pub plain: SecretBytes,
    /// The signatures inside the encryption, over exactly `plain`.
    pub signatures: Vec<Found>,
}

/// A detached signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detached {
    pub signature: Vec<u8>,
    /// The hash as `micalg` names it: `pgp-sha512`.
    pub micalg: &'static str,
}

/// The OpenPGP work. See the module for what an engine promises.
pub trait Engine: Send + Sync {
    /// Makes a key.
    ///
    /// # Errors
    ///
    /// `Refused` for a user ID that is no `Name <address>`, `Rng`.
    fn create(&self, key: &NewKey, rng: &mut dyn Rng) -> Result<SecretKey, Error>;

    /// The public keys in binary data; from a secret key its public half.
    ///
    /// # Errors
    ///
    /// `Malformed` when there is no key that can be used, `Refused` when all of them are too weak.
    fn public_keys(&self, data: &[u8], limits: &Limits) -> Result<Vec<Cert>, Error>;

    /// The secret keys in binary data, opened with the passphrase where they are under one.
    ///
    /// # Errors
    ///
    /// `WrongPassphrase` when one is needed and this is not it, `Malformed`, `Refused`.
    fn secret_keys(&self, data: &[u8], passphrase: Option<&SecretText>, limits: &Limits) -> Result<Vec<SecretKey>, Error>;

    /// The secret key as binary data under a passphrase, in a form GnuPG reads.
    ///
    /// # Errors
    ///
    /// `Rng`.
    fn lock(&self, key: &SecretKey, passphrase: &SecretText, rng: &mut dyn Rng) -> Result<Vec<u8>, Error>;

    /// The key with another expiry time.
    ///
    /// # Errors
    ///
    /// `Refused` for a time before the key was made.
    fn set_expiry(&self, key: &SecretKey, expires: Option<i64>, now: i64, rng: &mut dyn Rng) -> Result<SecretKey, Error>;

    /// The key revoked. It cannot be taken back.
    ///
    /// # Errors
    ///
    /// `Rng`.
    fn revoke(&self, key: &SecretKey, reason: RevocationReason, now: i64, rng: &mut dyn Rng) -> Result<SecretKey, Error>;

    /// Two copies of one public key as one: every signature of both. A revocation in either stays.
    ///
    /// # Errors
    ///
    /// `Refused` when they are not the same key.
    fn merge(&self, one: &Cert, other: &Cert, limits: &Limits) -> Result<Cert, Error>;

    /// Another copy of an own key, as one key with what is known of it: the subkeys of both with their secret halves and
    /// every signature of both. `old` is the secret key as it is kept, `None` when it does not open; `known` is its
    /// public half. Nothing that was there is missing in the result.
    ///
    /// # Errors
    ///
    /// `Refused("own-key-incomplete")` when `old` does not open and `key` lacks a subkey that `known` has;
    /// `Refused("another-key")`.
    fn join(&self, key: &SecretKey, old: Option<&SecretKey>, known: &Cert, limits: &Limits) -> Result<SecretKey, Error>;

    /// The key with nothing but this address: one user ID, the keys for signing and encryption, no
    /// signatures of others. For an Autocrypt header and for what a directory answered.
    ///
    /// # Errors
    ///
    /// `Refused` when no user ID has the address.
    fn only_address(&self, cert: &Cert, address: &str, limits: &Limits) -> Result<Cert, Error>;

    /// Who a message is encrypted to.
    ///
    /// # Errors
    ///
    /// `Malformed` when it is no encrypted message.
    fn recipients(&self, message: &[u8], limits: &Limits) -> Result<Recipients, Error>;

    /// Opens a message with one of the own keys.
    ///
    /// # Errors
    ///
    /// `KeyMissing`, `Damaged`, `Refused` (no integrity protection, a weak cipher), `TooLarge`.
    fn open(&self, message: &[u8], key: &SecretKey, certs: &dyn Certs, now: i64, limits: &Limits, rng: &mut dyn Rng) -> Result<Opened, Error>;

    /// Encrypts `plain` to `to`, signed with `signer` inside the encryption when there is one.
    ///
    /// # Errors
    ///
    /// `KeyMissing` for no recipient, `Refused` for a key that cannot be encrypted to now, `Rng`.
    fn seal(&self, plain: &[u8], to: &[&Cert], signer: Option<&SecretKey>, now: i64, rng: &mut dyn Rng) -> Result<Vec<u8>, Error>;

    /// A detached signature over exactly `data`.
    ///
    /// # Errors
    ///
    /// `Refused` for a key that cannot sign now, `Rng`.
    fn sign(&self, data: &[u8], key: &SecretKey, now: i64, rng: &mut dyn Rng) -> Result<Detached, Error>;

    /// Checks a detached signature over exactly `data`.
    ///
    /// # Errors
    ///
    /// `Malformed` when `signature` holds no signature, `TooLarge` for too many.
    fn verify(&self, data: &[u8], signature: &[u8], certs: &dyn Certs, now: i64, limits: &Limits) -> Result<Vec<Found>, Error>;
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod engine_test;
