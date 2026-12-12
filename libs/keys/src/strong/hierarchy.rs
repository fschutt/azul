//! The key hierarchy on the strong lane: the member key to a device, the group key to a member,
//! the space key to a member or a group (planning/architecture.md section 5.5 "Key hierarchy";
//! crypto audit 2026-12-09, rows CRYPTO-30 to 34).
//!
//! Each function is the sibling of one of `member`, `group` and `space`, with the same checks and
//! the same contexts (`member/<id>/key`, `group/<id>/epoch/<n>`, `space/<id>/epoch/<n>`). They
//! write a [`StrongEnvelope`] of suite 3 and sign it with the strong keys of the wrapping device.
//! The recipient is a [`KemPublic`] of suite 3: the `kem` of a
//! [`StrongPublic`](super::StrongPublic) for a member or a device, [`group_kem`] for a group.
//!
//! The group key and the space key keep their plaintext (`to_plaintext`, `from_plaintext`): what
//! changes is the envelope around it.

use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::policy::Policy;
use zeroize::Zeroizing;

use super::{kem_of, open, open_with, wrap, Signer, StrongDirectory, StrongEnvelope, StrongError, StrongKeys, Target};
use crate::envelope::Ctx;
use crate::group::GroupKey;
use crate::ids::{Epoch, GroupId, MemberId, SpaceId};
use crate::member::{KeyBundle, KeyError, PublicBundle};
use crate::seam::Entropy;
use crate::sign::VerifyAt;
use crate::space::SpaceKey;

/// The suite-3 key pair of a group key: the KEM public key to wrap to, and the secret that opens.
/// A group key has an X25519 secret only, so the pair is derived from that.
///
/// Caller: `wrap_space_key` (the target of a space granted to a group), INT-S15-1 (the registry
/// column of a group's strong key).
pub fn group_kem(group: &GroupKey) -> Result<(KemPublic, KemSecret), StrongError> {
    kem_of(&group.recipient_secret())
}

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

/// Wraps the group key `g` to the member whose strong KEM key is `to`, for the context
/// `group/<group id>/epoch/<n>`. `group` must be the key's own group.
///
/// Caller: S15c2 (`execute` of a rekey), INT-S15-1 (a member joins a group).
pub fn wrap_group_key_to_member(
    policy: &Policy,
    g: &GroupKey,
    group: &GroupId,
    to: &KemPublic,
    signer: &Signer<'_>,
    ent: &mut dyn Entropy,
) -> Result<StrongEnvelope, StrongError> {
    if g.group() != group {
        return Err(StrongError::Key(KeyError::WrongGroup));
    }
    let plaintext = g.to_plaintext();
    let ctx = Ctx::group_epoch(group, g.epoch);
    wrap(policy, &Target { to, ctx: &ctx }, plaintext.expose(), signer, ent)
}

/// Opens the wrap of the group key of `epoch` with a member's strong keys. A group key of another
/// epoch or group is refused as `CtxMismatch` before any decryption.
///
/// Caller: `open_space_key_via_group`, INT-S15-1.
pub fn open_group_key(
    policy: &Policy,
    envelope: &StrongEnvelope,
    group: &GroupId,
    epoch: Epoch,
    member: &StrongKeys,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<GroupKey, StrongError> {
    let plaintext = open(policy, envelope, member, &Ctx::group_epoch(group, epoch), dir, at)?;
    GroupKey::from_plaintext(group, epoch, &plaintext).map_err(StrongError::Key)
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
/// (`StrongKeys::kem_secret`) or a group's (`group_kem`).
///
/// Caller: INT-S15-1 (a member reads a space), S15c2 (a keyring adopts what a member opens).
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

/// The group key a space key was wrapped to, as the member reaches it: the group, the epoch of its
/// key, and the member's own wrap of that group key.
///
/// Caller: INT-S15-1 (a member reads a space granted to a group), `open_space_key_via_group`.
#[derive(Clone, Copy, Debug)]
pub struct GroupRoute<'a> {
    /// The group the space is granted to.
    pub group: &'a GroupId,
    /// The epoch of the group key the space key was wrapped to.
    pub group_epoch: Epoch,
    /// The member's wrap of that group key.
    pub group_wrap: &'a StrongEnvelope,
}

/// The whole path for a space granted to a group: the member's keys open the group key of epoch g,
/// and the group key opens the space key of epoch n. Every envelope's signer is verified through the
/// directory at `at`.
///
/// Caller: INT-S15-1 (a member reads a space granted to a group).
#[allow(clippy::too_many_arguments)]
pub fn open_space_key_via_group(
    policy: &Policy,
    space_wrap: &StrongEnvelope,
    space: &SpaceId,
    epoch: Epoch,
    route: &GroupRoute<'_>,
    member: &StrongKeys,
    dir: &dyn StrongDirectory,
    at: VerifyAt,
) -> Result<SpaceKey, StrongError> {
    let group_key = open_group_key(policy, route.group_wrap, route.group, route.group_epoch, member, dir, at)?;
    let (_public, secret) = group_kem(&group_key)?;
    open_space_key(policy, space_wrap, space, epoch, &secret, dir, at)
}
