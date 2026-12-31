//! How the values of a question go over the line: each in the bytes that it has in the database or in a signed document, as base64.
//!
//! So this folder defines no second form of a key row or of a credential, and a row that does not read is refused by the rules that hold for it
//! everywhere else.

use azlin_chain::{Document, SignedEnds, SignedTime, SpaceHead, TeamHead};
use azlin_creds::{AssertionClaims, Canonical, CredentialClaims, GrantClaims};
use azlin_mesh::{Id, VerifyKeys, SUITE};
use azlin_orders::Zeroizing;
use azlin_proto::keys::BoxKey;
use azlin_proto::{b64, b64_decode};
use azlin_regbase::{AnchorSet, KeyEpoch, LeaderTime, SignerId, SignerPublic, VoterId};
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::keys::{KeyCmd, KeyPins};
use azlin_registry::rows::{KeyEpochRow, KeyKind, VoterSet};
use azlin_wire::head::Header;
use azlin_wire::verbs::{PackReceipt, ReceiptText};
use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A value that has one form in bytes.
pub trait OneForm: Sized {
    /// # Errors
    /// It breaks a rule of its kind.
    fn write(&self) -> Result<Vec<u8>, String>;

    /// # Errors
    /// The bytes are no such value.
    fn read(bytes: &[u8]) -> Result<Self, String>;
}

/// The values of the registry.
macro_rules! rows {
    ($($kind:ty),+ $(,)?) => {$(
        impl OneForm for $kind {
            fn write(&self) -> Result<Vec<u8>, String> {
                Ok(to_vec(self))
            }

            fn read(bytes: &[u8]) -> Result<$kind, String> {
                from_slice(bytes).map_err(|why| why.to_string())
            }
        }
    )+};
}

rows!(
    AnchorSet,
    KeyCmd,
    KeyEpoch,
    KeyKind,
    KeyPins,
    SignerId,
    Vec<KeyEpochRow>,
    VoterId,
    VoterSet,
);

/// What the group signs for everybody.
macro_rules! documents {
    ($($kind:ty),+ $(,)?) => {$(
        impl OneForm for $kind {
            fn write(&self) -> Result<Vec<u8>, String> {
                self.text().map_err(|why| format!("the document breaks a rule: {why}"))
            }

            fn read(bytes: &[u8]) -> Result<$kind, String> {
                <$kind as Document>::read(bytes).map_err(|why| why.to_string())
            }
        }
    )+};
}

documents!(SignedEnds, SignedTime, SpaceHead, TeamHead);

/// The heads of the protocol of the clients.
macro_rules! headers {
    ($($kind:ty),+ $(,)?) => {$(
        impl OneForm for $kind {
            fn write(&self) -> Result<Vec<u8>, String> {
                self.encode().map_err(|why| why.to_string())
            }

            fn read(bytes: &[u8]) -> Result<$kind, String> {
                <$kind as Header>::decode(bytes).map_err(|why| why.to_string())
            }
        }
    )+};
}

headers!(PackReceipt, ReceiptText);

impl OneForm for LeaderTime {
    fn write(&self) -> Result<Vec<u8>, String> {
        Ok(self.as_secs().to_be_bytes().to_vec())
    }

    fn read(bytes: &[u8]) -> Result<LeaderTime, String> {
        let bytes: [u8; 8] = bytes.try_into().map_err(|_| "no time".to_string())?;
        Ok(LeaderTime::from_secs(u64::from_be_bytes(bytes)))
    }
}

impl OneForm for SignerPublic {
    fn write(&self) -> Result<Vec<u8>, String> {
        Ok(self.to_bytes())
    }

    fn read(bytes: &[u8]) -> Result<SignerPublic, String> {
        SignerPublic::from_bytes(bytes).map_err(|why| why.to_string())
    }
}

impl OneForm for VerifyKeys {
    fn write(&self) -> Result<Vec<u8>, String> {
        Ok(self.to_bytes())
    }

    fn read(bytes: &[u8]) -> Result<VerifyKeys, String> {
        VerifyKeys::from_bytes(SUITE, bytes).map_err(|why| why.to_string())
    }
}

/// As it stands in a list of servers.
impl OneForm for Id {
    fn write(&self) -> Result<Vec<u8>, String> {
        Ok(self.to_string().into_bytes())
    }

    fn read(bytes: &[u8]) -> Result<Id, String> {
        let text = std::str::from_utf8(bytes).ok();
        text.and_then(Id::parse).ok_or("no id of a server".into())
    }
}

/// As it lies in a sealed row.
impl OneForm for BoxKey {
    fn write(&self) -> Result<Vec<u8>, String> {
        Ok(self.secret().to_vec())
    }

    fn read(bytes: &[u8]) -> Result<BoxKey, String> {
        BoxKey::from_secret(bytes).map_err(|why| why.to_string())
    }
}

/// Bytes that are what they are: a signature, a paper.
impl OneForm for Vec<u8> {
    fn write(&self) -> Result<Vec<u8>, String> {
        Ok(self.clone())
    }

    fn read(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok(bytes.to_vec())
    }
}

/// As a credential, whose facts they are. The number of the key is the one thing that the keyholder adds.
impl OneForm for GrantClaims {
    fn write(&self) -> Result<Vec<u8>, String> {
        let facts = self.clone();
        let paper = CredentialClaims {
            account: facts.account,
            member: facts.member,
            device: facts.device,
            policy_epoch: facts.policy_epoch,
            scopes: facts.scopes,
            issued_at: facts.issued_at,
            expires_at: facts.expires_at,
            key_epoch: KeyEpoch::new(0),
            nonce: facts.nonce,
            sso: facts.sso,
            holder: facts.holder,
            hardware: facts.hardware,
            place: facts.place,
        };
        paper.canonical_bytes().map_err(|why| why.to_string())
    }

    fn read(bytes: &[u8]) -> Result<GrantClaims, String> {
        let paper = CredentialClaims::decode_payload(bytes).map_err(|why| why.to_string())?;
        Ok(GrantClaims {
            account: paper.account,
            member: paper.member,
            device: paper.device,
            policy_epoch: paper.policy_epoch,
            scopes: paper.scopes,
            issued_at: paper.issued_at,
            expires_at: paper.expires_at,
            nonce: paper.nonce,
            sso: paper.sso,
            holder: paper.holder,
            hardware: paper.hardware,
            place: paper.place,
        })
    }
}

/// The groups stand in it in their order, each once.
impl OneForm for AssertionClaims {
    fn write(&self) -> Result<Vec<u8>, String> {
        let mut facts = self.clone();
        facts.groups.sort();
        facts.groups.dedup();
        facts.canonical_bytes().map_err(|why| why.to_string())
    }

    fn read(bytes: &[u8]) -> Result<AssertionClaims, String> {
        AssertionClaims::decode_payload(bytes).map_err(|why| why.to_string())
    }
}

/// `#[serde(with = "form")]` for a field that has one.
///
/// # Errors
/// The value breaks a rule of its kind.
pub fn serialize<T: OneForm, S: Serializer>(value: &T, to: S) -> Result<S::Ok, S::Error> {
    // some of these values are secrets, and none is worse off for it
    let bytes = Zeroizing::new(value.write().map_err(S::Error::custom)?);
    Zeroizing::new(b64(&bytes)).as_str().serialize(to)
}

/// The other half of [`serialize`].
///
/// # Errors
/// The text is no such value.
pub fn deserialize<'de, T: OneForm, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    let text = Zeroizing::new(String::deserialize(from)?);
    let bytes = b64_decode(&text).ok_or_else(|| D::Error::custom("no base64"))?;
    let bytes = Zeroizing::new(bytes);
    T::read(&bytes).map_err(D::Error::custom)
}

/// A value with one form where serde wants a type of its own, for example in a `Result`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InBytes<T>(pub T);

impl<T: OneForm> Serialize for InBytes<T> {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        serialize(&self.0, to)
    }
}

impl<'de, T: OneForm> Deserialize<'de> for InBytes<T> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<InBytes<T>, D::Error> {
        deserialize(from).map(InBytes)
    }
}

#[cfg(test)]
#[path = "form_test.rs"]
mod tests;
