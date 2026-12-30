//! Who speaks for whom, and what he signs with.

use azlin_keys::Entropy;
use azlin_regbase::{
    hello_message, proof_message, sign_hello_proof, sign_key_proof, AccountId, AsksFrom,
    CredentialNonce, DeviceId, DocumentKey, Exporter, HardwareSignature, HelloFrom, HelloProof,
    KeyFault, KeyProof, MemberId, SignerId, Way,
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
    /// A device, a browser too.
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

/// What a program signs with, when it has its key in the memory. A program in a browser has not: see
/// [`outside`](crate::outside).
#[derive(Clone, Copy)]
pub enum Signs<'k> {
    /// Its key.
    Key(&'k DocumentKey),
    /// Its key, and a second one that never leaves the chip of the device. The credential names both, and
    /// one signature without the other is refused.
    KeyAndChip(&'k DocumentKey, &'k dyn Chip),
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
    /// [`NotSigned`].
    pub fn hello(
        &self,
        exporter: &Exporter,
        signs: Signs<'_>,
        random: &mut dyn Entropy,
    ) -> Result<HelloProof, NotSigned> {
        let (from, named) = (self.who.greets(), self.who.key());
        let proof = sign_hello_proof(
            &from,
            &self.account,
            exporter,
            signs.key_named(named)?,
            random,
        )?;
        Ok(match signs {
            Signs::KeyAndChip(_, chip) => {
                proof.with_hardware(chip.sign(&hello_message(&from, &self.account, exporter))?)
            }
            Signs::Key(_) => proof,
        })
    }

    /// The proof for a question for a new credential. `from` is what [`Who::asks`] gives.
    pub(crate) fn asks(
        &self,
        from: &AsksFrom,
        exporter: &Exporter,
        signs: Signs<'_>,
        random: &mut dyn Entropy,
    ) -> Result<KeyProof, NotSigned> {
        let key = signs.key_named(self.who.key())?;
        let proof = sign_key_proof(from, &self.account, exporter, key, random)?;
        Ok(match signs {
            Signs::KeyAndChip(_, chip) => {
                proof.with_hardware(chip.sign(&proof_message(from, &self.account, exporter))?)
            }
            Signs::Key(_) => proof,
        })
    }
}

impl Who {
    /// The name of the key.
    pub(crate) fn key(&self) -> &SignerId {
        match self {
            Who::Device { key, .. } | Who::App { key, .. } | Who::Recovering { key, .. } => key,
        }
    }

    /// Who says `hello`.
    pub(crate) fn greets(&self) -> HelloFrom {
        match *self {
            Who::Device { device, .. } => HelloFrom::Device(device),
            Who::App { member, .. } => HelloFrom::App(member),
            Who::Recovering { member, .. } => HelloFrom::Recovery(member),
        }
    }

    /// What the signature on a question for a new credential is about. Only a device says what it got last
    /// and how often it has asked since.
    pub(crate) fn asks(&self, last: Option<CredentialNonce>, attempt: u32) -> AsksFrom {
        match *self {
            Who::Device { device, .. } => AsksFrom::Device {
                device,
                last,
                attempt,
            },
            Who::App { member, .. } => AsksFrom::App(member),
            Who::Recovering { member, .. } => AsksFrom::Recovery(member),
        }
    }
}

impl<'k> Signs<'k> {
    fn key_named(self, named: &SignerId) -> Result<&'k DocumentKey, NotSigned> {
        let (Signs::Key(key) | Signs::KeyAndChip(key, _)) = self;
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
