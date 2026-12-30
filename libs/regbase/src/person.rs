//! Who says yes to an order beside the device that signs it: a person with a passkey
//! ([`PasskeyProof`]), another device, or a way back in ([`Cosigner`], [`Way`]).

use core::fmt;

use azlin_cbor::Value;
use azlin_keys::{DeviceId, MemberId};

use crate::{
    document::SignatureSet,
    error::BoundError,
    written::{case, case_of, fields, group, parts, NotRead, Written},
};

/// Bytes with a largest length and never empty. They are refused, not cut.
macro_rules! bounded {
    ($($(#[$meta:meta])* $name:ident = $most:expr;)+) => {
        $($(#[$meta])*
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Vec<u8>);

        impl $name {
            /// The most bytes that it can have.
            pub const MOST: usize = $most;

            /// The value with these bytes.
            ///
            /// # Errors
            ///
            /// [`BoundError::Empty`] and [`BoundError::TooLong`].
            pub fn new(value: Vec<u8>) -> Result<$name, BoundError> {
                let what = stringify!($name);
                if value.is_empty() {
                    return Err(BoundError::Empty { what });
                }
                if value.len() > Self::MOST {
                    return Err(BoundError::TooLong {
                        what,
                        len: value.len(),
                        max: Self::MOST,
                    });
                }
                Ok($name(value))
            }

            /// The bytes.
            pub fn as_bytes(&self) -> &[u8] {
                &self.0
            }
        }

        /// The length only.
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({} bytes)"), self.0.len())
            }
        }

        impl Written for $name {
            fn to_value(&self) -> Value {
                Value::Bytes(self.0.clone())
            }

            fn from_value(value: &Value) -> Result<Self, NotRead> {
                let read = value.as_bytes().ok_or(NotRead::OtherKind)?;
                $name::new(read.to_vec()).map_err(|_| NotRead::OverLimit)
            }
        })+
    };
}

bounded! {
    /// The id of a passkey, as the browser or the phone gave it when the passkey was made. The signed
    /// list of a member names his passkeys by it. The standard (WebAuthn) allows 1,023 bytes.
    PasskeyId = 1023;
    /// `clientDataJSON` or `authenticatorData` of an answer of a passkey.
    PasskeyDocument = 16 * 1024;
    /// The signature of a passkey, in the form that its algorithm has.
    PasskeySignature = 1024;
}

/// A person says yes: what a passkey signed over the hash of an order, after a finger, a face or a
/// PIN. Which passkeys belong to the person says the signed list, and not this proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasskeyProof {
    /// Which passkey of the signed list.
    pub passkey: PasskeyId,
    /// What the browser signed: the hash of the order and the address of the page.
    pub client_data: PasskeyDocument,
    /// What the chip signed beside it, for example that a person was there.
    pub authenticator_data: PasskeyDocument,
    /// The signature over both.
    pub signature: PasskeySignature,
}

impl Written for PasskeyProof {
    fn to_value(&self) -> Value {
        group([
            self.passkey.to_value(),
            self.client_data.to_value(),
            self.authenticator_data.to_value(),
            self.signature.to_value(),
        ])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [passkey, client_data, authenticator_data, signature] = fields(value)?;
        Ok(PasskeyProof {
            passkey: Written::from_value(passkey)?,
            client_data: Written::from_value(client_data)?,
            authenticator_data: Written::from_value(authenticator_data)?,
            signature: Written::from_value(signature)?,
        })
    }
}

/// A way back in for somebody who has lost all devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Way {
    /// The code on the paper.
    Code,
    /// The people whom the member has named.
    Contacts,
}

impl Written for Way {
    fn to_value(&self) -> Value {
        Value::Uint(match self {
            Way::Code => 1,
            Way::Contacts => 2,
        })
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match value.as_uint().ok_or(NotRead::OtherKind)? {
            1 => Ok(Way::Code),
            2 => Ok(Way::Contacts),
            _ => Err(NotRead::UnknownCase),
        }
    }
}

/// Whose key made the signatures of a [`Cosigner`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CosignedBy {
    /// A device of the signed list.
    Device {
        /// Which one.
        device: DeviceId,
    },
    /// The key that comes out of a way back in. The signed list has the public key of each way that a
    /// member has set up.
    Recovery {
        /// Whose way it is.
        member: MemberId,
        /// Which of his ways.
        way: Way,
    },
}

impl Written for CosignedBy {
    fn to_value(&self) -> Value {
        match self {
            CosignedBy::Device { device } => case(1, [device.to_value()]),
            CosignedBy::Recovery { member, way } => case(2, [member.to_value(), way.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [device] = parts(rest)?;
                Ok(CosignedBy::Device {
                    device: Written::from_value(device)?,
                })
            }
            (2, rest) => {
                let [member, way] = parts(rest)?;
                Ok(CosignedBy::Recovery {
                    member: Written::from_value(member)?,
                    way: Written::from_value(way)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

/// The signatures of somebody else under the same text, where an order needs more than one key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cosigner {
    /// Whose key it is.
    pub by: CosignedBy,
    /// Both signatures, the classical one and the post-quantum one.
    pub signatures: SignatureSet,
}

impl Written for Cosigner {
    fn to_value(&self) -> Value {
        group([self.by.to_value(), self.signatures.to_value()])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [by, signatures] = fields(value)?;
        Ok(Cosigner {
            by: Written::from_value(by)?,
            signatures: Written::from_value(signatures)?,
        })
    }
}
