//! The passkeys of a person, and what one of them says to an entry (planning/architecture.md section 5.9
//! `webauthn`, section 7.5).
//!
//! Example: a program that was slipped onto Anna's laptop signs orders with the key of the laptop while she
//! makes coffee. A passkey asks for her finger, her face or her PIN, so an order that carries the answer of one
//! was seen by a person. A program can make a passkey too. So only a passkey counts that stands in the
//! person's list in the log (`passkeys_set`).

use core::fmt;

use azlin_webauthn::{says_yes, Assertion, Party, WebauthnError};

/// The longest id of a passkey: what the WebAuthn standard allows.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `PasskeyId::new`.
pub const PASSKEY_ID_MOST: usize = 1_023;

/// The longest public key of a passkey: an RSA key of 4,096 bits with its header has 550 bytes.
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `PasskeyKey::new`.
pub const PASSKEY_KEY_MOST: usize = 600;

/// The bytes are no id and no key of a passkey.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `PasskeyId::new`, `PasskeyKey::new`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadPasskey {
    /// The id is empty or longer than [`PASSKEY_ID_MOST`].
    #[error("the id of a passkey has 1 to {PASSKEY_ID_MOST} bytes")]
    Id,
    /// The key is none that a passkey can have.
    #[error("this is no public key of a passkey")]
    Key,
}

/// The id of a passkey, as the phone or the computer gave it.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `Op::PasskeysSet`, `PasskeyAnswer`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PasskeyId(Vec<u8>);

impl PasskeyId {
    /// The id with these bytes.
    ///
    /// # Errors
    ///
    /// [`BadPasskey::Id`].
    pub fn new(bytes: &[u8]) -> Result<PasskeyId, BadPasskey> {
        if bytes.is_empty() || bytes.len() > PASSKEY_ID_MOST {
            return Err(BadPasskey::Id);
        }
        Ok(PasskeyId(bytes.to_vec()))
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for PasskeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PasskeyId({} bytes)", self.0.len())
    }
}

/// The public key of a passkey, as the browser gives it (SubjectPublicKeyInfo): P-256, or RSA for the keys
/// that Windows Hello makes on older computers.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `Op::PasskeysSet`, `PasskeyKey::said_yes`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PasskeyKey(Vec<u8>);

impl PasskeyKey {
    /// The key with these bytes.
    ///
    /// # Errors
    ///
    /// [`BadPasskey::Key`].
    pub fn new(spki: &[u8]) -> Result<PasskeyKey, BadPasskey> {
        if spki.len() > PASSKEY_KEY_MOST || azlin_webauthn::usable_key(spki).is_err() {
            return Err(BadPasskey::Key);
        }
        Ok(PasskeyKey(spki.to_vec()))
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Whether this passkey said yes to the entry with this hash, and a person was there.
    pub(crate) fn said_yes(
        &self,
        answer: &PasskeyAnswer,
        entry: &[u8],
        party: &PasskeyParty,
    ) -> Result<(), WebauthnError> {
        let assertion = Assertion {
            auth_data: &answer.authenticator_data,
            client_data_json: &answer.client_data,
            signature_der: &answer.signature,
        };
        let party = Party {
            rp_id: &party.name,
            origins: &party.origins,
        };
        says_yes(&self.0, &assertion, entry, &party)
    }
}

impl fmt::Debug for PasskeyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PasskeyKey({} bytes)", self.0.len())
    }
}

/// What a passkey answered when it was asked about an entry. The question was the hash of the entry.
///
/// Implements planning/architecture.md section 5.9 (`webauthn`).
///
/// Caller: `RawEntry::passkeys`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyAnswer {
    /// Which passkey. Its key stands in the log, and only there.
    pub passkey: PasskeyId,
    /// What the browser or the system wrote about the question.
    pub client_data: Vec<u8>,
    /// What the passkey wrote about itself: whose it is, and whether a person was verified.
    pub authenticator_data: Vec<u8>,
    /// Its signature over both.
    pub signature: Vec<u8>,
}

/// For whom the passkeys of our accounts are made. A passkey that answered for another site does not count.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `TrustedKeys`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyParty {
    /// The domain that the passkeys belong to. Example: `azlin.io`.
    pub name: String,
    /// The programs that may ask, as the browser or the system names them. Example: `https://app.azlin.io`.
    pub origins: Vec<String>,
}
