//! The public key of a file request, for somebody who may only send files (planning/architecture.md section
//! 5.12 "Requests").
//!
//! *Example.* The server that takes in the mail may put files into "Inbox" and may read none. The files are
//! sealed to the key of the request. That key stands in the list of the space, and he may not read the list. So
//! the manager who lets him in seals the public key to him, like the key of a space to a member.
//!
//! The key of a space is named in a signed list that its receiver reads. Here the receiver has no list. So
//! [`open_request_key`] asks the signature, and the functions for persons, groups and spaces do not.
//!
//! **What the signature says, and what it does not.** It says that a device of the account has sealed this key. It
//! does not say that this person manages the space: only the list says that. So he keeps the id of the first key that
//! he gets for a request ([`Kept`]). A request keeps its key for life. Another one later is an alarm
//! ([`NoRequestKey::AnotherKey`]), and he stops sending.

use std::fmt;

use azul_crypto::error::CryptoError;
use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::registry;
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

/// Whether `key` is a key to which files may be sealed. The manager asks it before he seals the key, so he sees the
/// fault and not the mail server at night.
fn takes_files(policy: &Policy, key: &KemPublic) -> Result<(), CryptoError> {
    policy.admit_produce(registry::suite(key.suite)?, None)?;
    key.validate()
}

/// Seals the public key of `request` to somebody who may send files there. `key` is the one in the list of the
/// space.
///
/// # Errors
///
/// As [`wrap`]. `Crypto`: `key` is no key, or the policy does not write to a key of its kind.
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
    takes_files(policy, key)?;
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
    /// A device that counts now, of an active person of the account to which the space belongs.
    pub device: &'a DeviceId,
    /// Its public keys, from the log of its team and never from the message that brought the envelope.
    pub keys: &'a VerifyKeys,
}

/// The key to which the files for a request are sealed, and its id.
///
/// Caller: [`open_request_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestKey {
    /// The key.
    pub key: KemPublic,
    /// Its id. The first one for a request is kept, and one with another id is never taken for it.
    pub id: KeyId,
}

/// What this device remembers of the key of a request.
///
/// Caller: [`open_request_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// It never had a key for this request.
    NoneYet,
    /// It has sent files to this key, or was about to.
    Is(KeyId),
}

/// Why somebody has no key for his request.
///
/// Caller: [`open_request_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoRequestKey {
    /// A device of the account has sealed another key than the one that he had for this request. A request keeps its key
    /// for life, so somebody may want to read what he sends. The app shows an alarm and stops sending.
    AnotherKey {
        /// The one that he had.
        kept: KeyId,
        /// The one in this envelope.
        sealed: KeyId,
    },
    /// The envelope is refused, and that is no alarm. `CtxMismatch`: it belongs to another request, or the key inside is
    /// not the one that it names. `OtherSigner`, `Unverified`: this device has not signed it. `OtherRecipient`: it is
    /// sealed to somebody else. `Crypto`: it does not open, or no file may be sealed to the key inside.
    Envelope(StrongError),
}

impl fmt::Display for NoRequestKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoRequestKey::AnotherKey { kept, sealed } => {
                write!(f, "the file request has the key {kept}, and now somebody has sealed the key {sealed} for it")
            }
            NoRequestKey::Envelope(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for NoRequestKey {}

impl From<StrongError> for NoRequestKey {
    fn from(why: StrongError) -> NoRequestKey {
        NoRequestKey::Envelope(why)
    }
}

/// Opens the key of the request to which `me` may send files. The caller stores the id that comes back before he sends
/// the first file, and brings it as `kept` the next time.
///
/// # Errors
///
/// See [`NoRequestKey`].
///
/// Caller: the client of somebody who may only send files, before his first file.
pub fn open_request_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    request: &RequestId,
    by: &SealedBy<'_>,
    kept: Kept,
    me: &KemSecret,
) -> Result<RequestKey, NoRequestKey> {
    let found = open_signed(policy, envelope, request, by, me)?;
    match kept {
        Kept::Is(kept) if kept != found.id => Err(NoRequestKey::AnotherKey { kept, sealed: found.id }),
        Kept::NoneYet | Kept::Is(_) => Ok(found),
    }
}

/// The key in `envelope`, signed by this device. What the reader had before is not looked at yet: an alarm is only for a
/// key that a device of the account has really sealed.
fn open_signed(
    policy: &Policy,
    envelope: &StrongEnvelope,
    request: &RequestId,
    by: &SealedBy<'_>,
    me: &KemSecret,
) -> Result<RequestKey, StrongError> {
    let ctx = envelope.ctx;
    if ctx != request_ctx(request, &ctx.key) {
        return Err(StrongError::CtxMismatch);
    }
    let to = KeyId::of_kem(&me.public()?);
    envelope.check(policy, &Expected { ctx: &ctx, to: &to, signer: by.device, keys: by.keys })?;
    let inside = unseal(policy, envelope, &ctx, me)?;
    let (suite, bytes) = inside.split_first_chunk::<2>().ok_or(StrongError::Malformed("request-key"))?;
    let key = KemPublic { suite: SuiteId(u16::from_be_bytes(*suite)), bytes: bytes.to_vec() };
    takes_files(policy, &key)?;
    if KeyId::of_kem(&key) != ctx.key {
        return Err(StrongError::CtxMismatch);
    }
    Ok(RequestKey { key, id: ctx.key })
}
