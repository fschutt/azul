//! The public key of a file request, for somebody who may only send files (planning/architecture.md section
//! 5.12 "Requests").
//!
//! *Example.* The server that takes in the mail may put files into "Inbox" and may read none. The files are
//! sealed to the key of the request. That key stands in the list of the space, and he may not read the list. So
//! the manager who lets him in seals the public key to him, like the key of a space to a member.
//!
//! The key of a space is named in a signed list that its receiver reads. Here the receiver has no list: which key
//! is right he only knows from the manager. So [`open_request_key`] asks the signature, and the functions for
//! persons, groups and spaces do not.

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::sig::VerifyKeys;
use azul_crypto::SuiteId;

use super::check::Expected;
use super::{unseal, wrap, Ctx, Holds, Signer, StrongEnvelope, StrongError, Target};
use crate::ids::{DeviceId, Epoch, KeyId, RequestId};
use crate::seam::Entropy;

/// What an envelope with the key of `request` says about itself. `key` is the id of the key that the list of the
/// space names for this request ([`KeyId::of_sealing`]). A request keeps its key for life, so its number is
/// always 1, also when the space has key 7.
///
/// Caller: this module; a server, for [`StrongEnvelope::check`].
pub fn request_ctx(request: &RequestId, key: &KeyId) -> Ctx {
    Ctx { of: Holds::Request(*request), epoch: Epoch::FIRST, key: *key }
}

/// Seals the public key of `request` to somebody who may send files there. `key` is the one in the list of the
/// space.
///
/// # Errors
///
/// As [`wrap`].
///
/// Caller: the device of the manager who lets him in; a device that brings a missing one (`keys_add`).
pub fn wrap_request_key(
    policy: &Policy,
    request: &RequestId,
    key: &KemPublic,
    to: &KemPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    let ctx = request_ctx(request, &KeyId::of_kem(key));
    let mut inside = Vec::with_capacity(2 + key.bytes.len());
    inside.extend_from_slice(&key.suite.0.to_be_bytes());
    inside.extend_from_slice(&key.bytes);
    wrap(policy, &Target { to, ctx: &ctx }, &inside, signer, ent)
}

/// Who sealed the key of a request.
///
/// Caller: [`open_request_key`].
#[derive(Clone, Copy, Debug)]
pub struct SealedBy<'a> {
    /// A device of somebody who manages the space.
    pub device: &'a DeviceId,
    /// Its public keys, from the log of its team and never from the message that brought the envelope.
    pub keys: &'a VerifyKeys,
}

/// Opens the key of the request to which `me` may send files. Whoever calls this has looked up that the device
/// belongs to a manager of the space: a file that is sealed to the key of somebody else is read by somebody else.
///
/// # Errors
///
/// `CtxMismatch`: it belongs to another request, or the key inside is not the one that it names.
/// `OtherSigner`, `Unverified`: this device has not signed it. `OtherRecipient`: it is sealed to somebody else.
/// `Crypto`: it does not open, or the key inside is no key.
///
/// Caller: the client of somebody who may only send files, before his first file.
pub fn open_request_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    request: &RequestId,
    by: &SealedBy<'_>,
    me: &KemSecret,
) -> Result<KemPublic, StrongError> {
    let ctx = envelope.ctx;
    if ctx != request_ctx(request, &ctx.key) {
        return Err(StrongError::CtxMismatch);
    }
    let to = KeyId::of_kem(&me.public()?);
    envelope.check(policy, &Expected { ctx: &ctx, to: &to, signer: by.device, keys: by.keys })?;
    let inside = unseal(policy, envelope, &ctx, me)?;
    let (suite, bytes) = inside.split_first_chunk::<2>().ok_or(StrongError::Malformed("request-key"))?;
    let key = KemPublic { suite: SuiteId(u16::from_be_bytes(*suite)), bytes: bytes.to_vec() };
    key.validate()?;
    if KeyId::of_kem(&key) != ctx.key {
        return Err(StrongError::CtxMismatch);
    }
    Ok(key)
}
