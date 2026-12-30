//! The key hierarchy on the strong lane: the member key to a device, the group key to a member,
//! the space key to a member or a group (planning/architecture.md section 5.5 "Key hierarchy";
//! crypto audit 2026-12-09, rows CRYPTO-30 to 34).
//!
//! The contexts are `member/<id>/key`, `group/<id>/epoch/<n>` and `space/<id>/epoch/<n>`. Every
//! function writes a [`StrongEnvelope`] and signs it with the strong keys of the wrapping device.
//! The recipient is a [`KemPublic`]: the `kem` of a [`StrongPublic`](super::StrongPublic) for a
//! member or a device, the public half of its key for a group.
//!
//! The key of a group is a KEM key pair of its own ([`new_group_key`]). The team log names the
//! public half and its number (`group_rekey`). Who gets it, and when a group needs another one,
//! says the crate `azlin-groupkeys`.

use azul_crypto::kem::{kem_keygen, KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use azul_crypto::{seal, SuiteId};
use zeroize::Zeroizing;

use super::{open, open_with, wrap, EntropyRng, Signer, StrongDirectory, StrongEnvelope, StrongError, StrongKeys, Target};
use crate::envelope::Ctx;
use crate::ids::{Epoch, GroupId, MemberId, SpaceId};
use crate::member::{KeyBundle, KeyError, PublicBundle};
use crate::seam::Entropy;
use crate::sign::VerifyAt;
use crate::space::SpaceKey;

/// Wraps the member key `m` to the device whose strong KEM key is `to`, for the context
/// `member/<member id>/key`, signed by the wrapping device. Adding a device is exactly ONE such
/// wrap, however many spaces the member has.
///
/// Caller: INT-S15-1 (device enrollment and account setup), S17.
pub fn wrap_member_key_to_device(
    policy: &Policy,
    m: &KeyBundle,
    to: &KemPublic,
    member: &MemberId,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    let plaintext = m.to_plaintext();
    let ctx = Ctx::member_key(member);
    wrap(policy, &Target { to, ctx: &ctx }, plaintext.expose(), signer, ent)
}

/// Opens the wrap of a member key with the strong keys of one device. The opened bytes must be the
/// member's registered keys: a wrap of any other key is `Key(BundleMismatch)`, so a device never
/// adopts a member key the registry does not name.
///
/// Caller: INT-S15-1 (a new device adopts the member key; recovery re-opens it), S17.
pub fn open_member_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    device: &StrongKeys,
    member: &MemberId,
    expect: &PublicBundle,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<KeyBundle, StrongError> {
    let plaintext = open(policy, envelope, device, &Ctx::member_key(member), dir, at)?;
    let bundle = KeyBundle::from_plaintext(&plaintext).map_err(StrongError::Key)?;
    if bundle.public() != *expect {
        return Err(StrongError::Key(KeyError::BundleMismatch));
    }
    Ok(bundle)
}

/// A new key of a group, from fresh randomness. It is made from no older key: whoever has the one
/// before learns nothing about this one.
///
/// # Errors
///
/// `Entropy`; `Crypto` for a suite that this build cannot seal with.
///
/// Caller: `azlin_groupkeys::reconcile`.
pub fn new_group_key(suite: SuiteId, ent: &mut dyn Entropy) -> Result<(KemPublic, KemSecret), StrongError> {
    let mut rng = EntropyRng::new(ent);
    let made = kem_keygen(suite, &mut rng);
    made.map_err(|error| rng.explain(error))
}

/// Wraps key `epoch` of a group to a member of it, or to the key of a group in it, for the context
/// `group/<group id>/epoch/<n>`.
///
/// # Errors
///
/// As [`wrap`].
///
/// Caller: `azlin_groupkeys::reconcile`.
pub fn wrap_group_key(
    policy: &Policy,
    key: &KemSecret,
    group: &GroupId,
    epoch: Epoch,
    to: &KemPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    let plaintext = key.to_bytes();
    let ctx = Ctx::group_epoch(group, epoch);
    wrap(policy, &Target { to, ctx: &ctx }, &plaintext, signer, ent)
}

/// Opens the wrap of key `epoch` of a group. `named` is the public half that the team log names for
/// this group and this number, never one that came with the envelope.
///
/// **The signature is not asked here.** The log says which key is the right one, so a right key is
/// right whoever has wrapped it. *Example.* Ben's laptop wrapped the key of "sales" to Anna and is
/// taken out a year later. Anna still opens the envelope. With a wrong key inside, the signature says
/// whose device made it ([`StrongEnvelope::signer`], [`StrongEnvelope::check`]).
///
/// # Errors
///
/// `CtxMismatch`: it is for another group or another number. `Crypto`: `me` does not open it, or a byte
/// was changed. `Key(BundleMismatch)`: another key is inside than the one that the log names.
///
/// Caller: `azlin_groupkeys::unlock`.
pub fn open_group_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    group: &GroupId,
    epoch: Epoch,
    named: &KemPublic,
    me: &KemSecret,
) -> Result<KemSecret, StrongError> {
    let ctx = Ctx::group_epoch(group, epoch);
    if envelope.ctx != ctx {
        return Err(StrongError::CtxMismatch);
    }
    let plaintext = seal::open(policy, me, ctx.as_str().as_bytes(), &envelope.sealed)?;
    let key = KemSecret::from_bytes(named.suite, &plaintext)?;
    if key.public()? == *named {
        Ok(key)
    } else {
        Err(StrongError::Key(KeyError::BundleMismatch))
    }
}

/// Wraps the space key `k` to `to` (a member's or a group's strong KEM key) for the context
/// `space/<space id>/epoch/<n>`. `space` must be the key's own space.
///
/// Caller: S15c2 (`execute` of a rekey), INT-S15-1 (a grant, a join, `space_create`).
pub fn wrap_space_key(
    policy: &Policy,
    k: &SpaceKey,
    space: &SpaceId,
    to: &KemPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    if k.space() != space {
        return Err(StrongError::Key(KeyError::WrongSpace));
    }
    let plaintext = k.to_plaintext();
    let ctx = Ctx::space_epoch(space, k.epoch);
    wrap(policy, &Target { to, ctx: &ctx }, plaintext.expose(), signer, ent)
}

/// Opens the wrap of the space key of `epoch` with the KEM secret it was wrapped to: a member's
/// (`StrongKeys::kem_secret`) or a group's (`azlin_groupkeys::KeyRing::get`).
///
/// Caller: a member's or a group's way into a space, S15c2 (a keyring adopts what a member opens).
pub fn open_space_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    space: &SpaceId,
    epoch: Epoch,
    kem: &KemSecret,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<SpaceKey, StrongError> {
    let plaintext: Zeroizing<Vec<u8>> = open_with(policy, envelope, kem, &Ctx::space_epoch(space, epoch), dir, at)?;
    SpaceKey::from_plaintext(space, epoch, &plaintext).map_err(StrongError::Key)
}
