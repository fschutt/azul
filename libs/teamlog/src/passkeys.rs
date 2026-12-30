//! The passkeys of a person, and what one of them says to an entry (planning/architecture.md section 5.9
//! `webauthn`, section 7.5).
//!
//! Example: a program that was slipped onto Anna's laptop signs orders with the key of the laptop while she
//! makes coffee. A passkey asks for her finger, her face or her PIN, so an order that carries the answer of one
//! was seen by a person. A program can make a passkey too. So only a passkey counts that stands in the
//! person's list in the log (`passkeys_set`).

use core::fmt;

use azlin_regbase::PasskeyProof;
use azlin_webauthn::{says_yes, usable_key, Assertion, Party, WebauthnError};

/// The longest public key of a passkey: an RSA key of 4,096 bits with its header has 550 bytes.
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `PasskeyKey::new`.
pub const PASSKEY_KEY_MOST: usize = 600;

/// The bytes are no key that a passkey can have.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `PasskeyKey::new`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("this is no public key of a passkey")]
pub struct BadPasskeyKey;

/// Why the answer of a passkey refuses the entry it came with. An entry with a passkey that does not hold
/// is refused as a whole, and it is not taken as an entry without a passkey: whoever signed it believes
/// that a person stands behind it.
///
/// Implements planning/architecture.md section 5.9 (`webauthn`).
///
/// Caller: `Refusal::Passkey`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasskeyRefusal {
    /// The passkey is in the list of none of the members who signed the entry.
    #[error("the passkey is in the list of nobody who signed")]
    NotListed,
    /// The caller did not say for whom our passkeys are made, so none can be checked.
    #[error("no passkey can be checked here")]
    NoParty,
    /// The answer does not hold.
    #[error("the answer of the passkey does not hold: {0}")]
    Answer(WebauthnError),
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
    /// [`BadPasskeyKey`].
    pub fn new(spki: &[u8]) -> Result<PasskeyKey, BadPasskeyKey> {
        if spki.len() > PASSKEY_KEY_MOST || usable_key(spki).is_err() {
            return Err(BadPasskeyKey);
        }
        Ok(PasskeyKey(spki.to_vec()))
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Whether this passkey said yes to the entry with this hash, and a person was there.
    ///
    /// # Errors
    ///
    /// What is wrong with the answer.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: `verify_signatures`; `azlin_spaces` for the entries of a member list, whose passkeys stand in the
    /// same signed list.
    pub fn said_yes(
        &self,
        answer: &PasskeyProof,
        entry: &[u8],
        party: &PasskeyParty,
    ) -> Result<(), WebauthnError> {
        let assertion = Assertion {
            auth_data: answer.authenticator_data.as_bytes(),
            client_data_json: answer.client_data.as_bytes(),
            signature_der: answer.signature.as_bytes(),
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

/// For whom the passkeys of our accounts are made. A passkey that answered for another site does not count.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `TrustedKeys`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyParty {
    /// The domain that the passkeys belong to. Example: `azlin.io`.
    pub name: String,
    /// The programs that may ask, as the browser or the system names them. Example: `https://drive.azlin.io`.
    pub origins: Vec<String>,
}

/// The domain of our own apps.
const OUR_NAME: &str = "azlin.io";

/// Who may ask a passkey of our own apps. Each one is written out. "Every name below azlin.io" would let in a page that
/// somebody puts under such a name one day.
///
/// The place for Android is here: `android:apk-key-hash:` with the SHA-256 of the certificate that signs the app. Until
/// it is known, a passkey on Android is refused.
const OUR_ORIGINS: [&str; 3] = [
    "https://workspace.azlin.io",
    "https://drive.azlin.io",
    // Our app on Windows writes this into the answer, and so do the systems of Apple for an app.
    "https://azlin.io",
];

impl PasskeyParty {
    /// Our own apps: the same on every server and every device, because all of them have to come to the same answer
    /// about an entry. A company with servers of its own uses the same apps, so its passkeys are made for them too.
    ///
    /// A name may be added and never taken away. An entry of last year keeps the answer that was made then, and a
    /// device that reads the log from its first entry checks that answer again.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: the check of the servers, and every device that reads the log.
    pub fn of_our_apps() -> PasskeyParty {
        PasskeyParty {
            name: OUR_NAME.to_owned(),
            origins: OUR_ORIGINS.map(str::to_owned).to_vec(),
        }
    }
}
