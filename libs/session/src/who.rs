//! Who speaks for whom, and what he signs with.

use azlin_keys::Entropy;
use azlin_regbase::{
    hello_message, proof_message, sign_hello_proof, sign_key_proof, AccountId, DeviceId,
    DocumentKey, Exporter, HardwareSignature, HelloFrom, HelloProof, KeyFault, KeyProof, MemberId,
    ProofPurpose, SignerId, Way,
};

/// Who asks, as the program knows it from the day on which it was let in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Me {
    /// The account.
    pub account: AccountId,
    /// The one who asks.
    pub who: Who,
}

/// The one who asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    /// A device with a key.
    Device {
        /// Which device.
        device: DeviceId,
        /// The name of its key.
        key: SignerId,
    },
    /// An app that speaks for itself.
    App {
        /// Which one.
        member: MemberId,
        /// The name of its key.
        key: SignerId,
    },
    /// A device without a key. It has a token.
    WithoutKey {
        /// Which device.
        device: DeviceId,
    },
    /// Somebody who has lost all devices and has the code from his paper, or the help of two contacts.
    /// His credential is good for ten minutes, so the program keeps it in the memory only.
    Recovering {
        /// Whose way it is.
        member: MemberId,
        /// Which way.
        way: Way,
        /// The name of the key that comes out of it.
        key: SignerId,
    },
}

/// How the one who asks proves that he is the one. Most of this crate hangs on it: a question with a key
/// can be asked as often as one likes, and one with a token must not be on its way twice.
#[derive(Clone, Copy)]
pub(crate) enum Proves {
    WithKey,
    WithToken,
}

impl Who {
    pub(crate) fn proves(&self) -> Proves {
        match self {
            Who::Device { .. } | Who::App { .. } | Who::Recovering { .. } => Proves::WithKey,
            Who::WithoutKey { .. } => Proves::WithToken,
        }
    }
}

/// What a program signs with.
#[derive(Clone, Copy)]
pub enum Signs<'k> {
    /// Its key.
    Key(&'k DocumentKey),
    /// Its key, and a second one that never leaves the chip of the device. The credential names both, and
    /// one signature without the other is refused.
    KeyAndChip(&'k DocumentKey, &'k dyn Chip),
    /// No key. Only [`Who::WithoutKey`] needs none.
    Nothing,
}

/// The key in the chip of a device.
pub trait Chip {
    /// The signature over `message`, just these bytes. It may ask the person for a finger, so it can take
    /// long.
    ///
    /// # Errors
    ///
    /// [`NoSignature`].
    fn sign(&self, message: &[u8]) -> Result<HardwareSignature, NoSignature>;
}

/// The chip has not signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the chip of this device has not signed")]
pub struct NoSignature;

/// There is no proof. Nothing was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotSigned {
    /// It needs a key, and the program gave none.
    #[error("a key is needed")]
    NoKey,
    /// The key that the program gave is another one than the credential names. A server would refuse it, and
    /// the person would be told to sign in again for no reason.
    #[error("this is not the key of this device")]
    OtherKey,
    /// The key could not sign.
    #[error(transparent)]
    Key(#[from] KeyFault),
    /// The chip did not.
    #[error(transparent)]
    Chip(#[from] NoSignature),
}

impl Me {
    /// The proof for `hello`, for the connection that has this exporter and no other. It goes beside the
    /// credential that [`Session::show`](crate::Session::show) gives.
    ///
    /// # Errors
    ///
    /// [`NotSigned`]; [`NotSigned::NoKey`] always for [`Who::WithoutKey`].
    pub fn hello(
        &self,
        exporter: &Exporter,
        signs: Signs<'_>,
        random: &mut dyn Entropy,
    ) -> Result<HelloProof, NotSigned> {
        let (from, named) = match self.who {
            Who::Device { device, key } => (HelloFrom::Device(device), key),
            Who::App { member, key } => (HelloFrom::App(member), key),
            Who::Recovering { member, key, .. } => (HelloFrom::Recovery(member), key),
            Who::WithoutKey { .. } => return Err(NotSigned::NoKey),
        };
        let proof = sign_hello_proof(
            &from,
            &self.account,
            exporter,
            signs.key_named(&named)?,
            random,
        )?;
        Ok(match signs {
            Signs::KeyAndChip(_, chip) => {
                proof.with_hardware(chip.sign(&hello_message(&from, &self.account, exporter))?)
            }
            Signs::Key(_) | Signs::Nothing => proof,
        })
    }

    /// The proof for a question for a new credential.
    pub(crate) fn asks(
        &self,
        purpose: ProofPurpose,
        subject: &[u8; 16],
        named: &SignerId,
        exporter: &Exporter,
        signs: Signs<'_>,
        random: &mut dyn Entropy,
    ) -> Result<KeyProof, NotSigned> {
        let key = signs.key_named(named)?;
        let proof = sign_key_proof(purpose, &self.account, subject, exporter, key, random)?;
        Ok(match signs {
            Signs::KeyAndChip(_, chip) => proof.with_hardware(chip.sign(&proof_message(
                purpose,
                &self.account,
                subject,
                exporter,
            ))?),
            Signs::Key(_) | Signs::Nothing => proof,
        })
    }
}

impl<'k> Signs<'k> {
    fn key_named(self, named: &SignerId) -> Result<&'k DocumentKey, NotSigned> {
        let key = match self {
            Signs::Key(key) | Signs::KeyAndChip(key, _) => key,
            Signs::Nothing => return Err(NotSigned::NoKey),
        };
        if key.public().id() == *named {
            Ok(key)
        } else {
            Err(NotSigned::OtherKey)
        }
    }
}

#[cfg(test)]
#[path = "who_test.rs"]
mod tests;
