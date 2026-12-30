//! What a server checks of an envelope that it cannot open: for which key it is, whose device signed it, and
//! that no byte was changed (planning/architecture.md sections 5.5 and 5.9).
//!
//! *Example.* Anna's laptop gives Bob the key of "plans". It sends a signed entry and, beside it, the key
//! wrapped to Bob. Somebody who got the entry early sends it first, with broken bytes in the place of the
//! wrapped key. Without a check the entry would count, and Bob could not read although the list names
//! him. So the server looks whether the device that signed the entry signed the envelope too.
//!
//! Whether the right key is inside only the reader sees. He compares it with the one that the entry names.
//!
//! Caller: SPACES-APPLY and TEAMLOG-APPLY, before a change goes to the metadata group.

use azul_crypto::hash::sha384_parts;
use azul_crypto::kem::KemPublic;
use azul_crypto::policy::Policy;
use azul_crypto::sig::VerifyKeys;
use azul_crypto::{KeyId as AzxKeyId, SuiteId};

use super::{verify_with, Ctx, StrongEnvelope, StrongError};
use crate::ids::{DeviceId, KeyId};

impl KeyId {
    /// The id of a public key that things are sealed to: the first 32 bytes of SHA-384 over the number of the
    /// suite (two bytes, big endian) and the key. It is the `recipient` of a wrapped key in azlin/1. The first
    /// 16 of these bytes are the id in the head of the envelope itself ([`StrongEnvelope::rcpt`]).
    ///
    /// The bytes are those of a `SealPublic` (`suite()`, `keys()`) and of the columns of a person or a device
    /// (`suite()`, `kem_pub()`) in `azlin-regbase`.
    ///
    /// Caller: whoever wraps a key and names the receiver, and the server that compares.
    pub fn of_sealing(suite: SuiteId, public: &[u8]) -> KeyId {
        let digest = sha384_parts(&[&suite.0.to_be_bytes(), public]);
        let mut id = [0u8; KeyId::LEN];
        for (slot, byte) in id.iter_mut().zip(digest) {
            *slot = byte;
        }
        KeyId::from_bytes(id)
    }

    /// The id of this key ([`KeyId::of_sealing`]).
    ///
    /// Caller: as [`KeyId::of_sealing`].
    pub fn of_kem(public: &KemPublic) -> KeyId {
        KeyId::of_sealing(public.suite, &public.bytes)
    }

    /// Whether the head of an envelope names this key: its id there has 16 bytes, the first ones of this id.
    ///
    /// Caller: [`StrongEnvelope::check`], `azlin_groupkeys::Wrap::fits_its_place`.
    pub fn begins_with(&self, short: &AzxKeyId) -> bool {
        self.as_bytes().starts_with(&short.0)
    }
}

/// What the entry and the rows say about an envelope that lies beside them.
///
/// Caller: [`StrongEnvelope::check`].
#[derive(Clone, Copy, Debug)]
pub struct Expected<'a> {
    /// Which key is inside: the one that the entry names, for example [`NamedSpaceKey::ctx`](super::space::NamedSpaceKey::ctx).
    pub ctx: &'a Ctx,
    /// Whose key it is wrapped to.
    pub to: &'a KeyId,
    /// The device that signed the entry.
    pub signer: &'a DeviceId,
    /// The public keys of that device, from the team log and never from the change.
    pub keys: &'a VerifyKeys,
}

/// Who sealed a key that no signed entry names.
///
/// Caller: [`open_request_key`](super::request::open_request_key), [`open_names_key`](super::names::open_names_key).
#[derive(Clone, Copy, Debug)]
pub struct SealedBy<'a> {
    /// A device of an active person of the account.
    pub device: &'a DeviceId,
    /// Its public keys, from the log of its team and never from the message that brought the envelope.
    pub keys: &'a VerifyKeys,
}

impl StrongEnvelope {
    /// Checks everything that can be checked without a secret.
    ///
    /// # Errors
    ///
    /// `CtxMismatch`: it holds another key than the one named. `OtherSigner`: another device signed it.
    /// `OtherRecipient`: it is wrapped to another key. `Unverified`: a byte was changed, or the policy does
    /// not take the signature. `Crypto`: the head of the envelope is none.
    ///
    /// Caller: SPACES-APPLY, TEAMLOG-APPLY.
    pub fn check(&self, policy: &Policy, expected: &Expected<'_>) -> Result<(), StrongError> {
        if self.ctx != *expected.ctx {
            return Err(StrongError::CtxMismatch);
        }
        if self.signer != *expected.signer {
            return Err(StrongError::OtherSigner);
        }
        if !expected.to.begins_with(&self.rcpt()?) {
            return Err(StrongError::OtherRecipient);
        }
        verify_with(policy, self, expected.keys)
    }
}
