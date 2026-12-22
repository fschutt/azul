//! `device_enroll_finish`: the new device claims its first token family (planning/architecture.md
//! section 7.4 "A second device is enrolled from the first"; section 2.4 "refresh: device key or
//! token"; section 5.3 `reg_family`; build unit S9, lane W1-S9c).
//!
//! The device proves it holds the key it registered: a signature of its device key over the
//! `azlin-enroll-finish-v1` message (account, device, the node's challenge). The registry checks the
//! signature and nothing about the challenge (whether it is fresh is the dispatcher's, from the
//! `hello` answer); the proof is checked BEFORE the device's state is told, so a stranger learns
//! nothing about a device it cannot sign for.
//!
//! The first answer may be lost. The rule of the old `fresh_grant` and `grant_again`: while the first
//! token was never presented the same call is answered again with a NEW token (the family is
//! rotated once more and the generation grows); once it was presented the claim is over.

use azlin_regbase::{
    verify_key_proof, AccountId, DayStart, DeviceId, FamilyId, Generation, KeyProof, ProofPurpose,
    TokenHash,
};

use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, FamilyError, Invariant};
use crate::family;
use crate::rows::{DeviceState, FamilyRow};
use crate::store::{Change, RegistryRead};

use super::refusal::DeviceRefusal;
use super::{refused, written, DeviceOutcome, DeviceReply};

/// The first token family of an ACTIVE device.
///
/// - A device with no family at all gets `family::first` (generation 0, unused) under the id the
///   proposer drew; an id that names another family already is refused (`FamilyExists`).
/// - A device whose one live family was never presented gets the lost answer again: the family is
///   rotated to `new_hash` (`family::reissue_unused`), generation + 1, the SAME family id; the id
///   in the command is ignored, so a device never holds a second family.
/// - A device whose family was presented, or whose families are all revoked, is `AlreadyAnswered`
///   (a revoked family is answered by the key-proof refresh of S9b, not by a second claim).
///
/// Refused before any of that, in this order: `NoSuchDevice` (also for a device of another
/// account), `BadProof` (a signature that is not this device key's over this purpose, account and
/// device, nothing created), then by state `DevicePending` (with the hold's end) and
/// `CredentialsRevoked`.
///
/// Caller: `apply_device` (`DeviceCmd::EnrollFinish`, origin: before any credential; the proof is
/// inside).
pub(crate) fn finish(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    account: &AccountId,
    device: &DeviceId,
    proof: &KeyProof,
    family_id: &FamilyId,
    new_hash: &TokenHash,
) -> Result<Applied<DeviceOutcome>, ApplyError> {
    let Some(row) = view.device(device)? else {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    };
    if row.account != *account {
        return Ok(refused(DeviceRefusal::NoSuchDevice));
    }
    if verify_key_proof(
        ProofPurpose::EnrollFinish,
        account,
        device.as_bytes(),
        &row.sign_pub,
        proof,
    )
    .is_err()
    {
        return Ok(refused(DeviceRefusal::BadProof));
    }
    match row.state {
        DeviceState::Pending => {
            return Ok(refused(DeviceRefusal::DevicePending {
                hold_until: row.hold_until,
            }))
        }
        DeviceState::Revoked => return Ok(refused(DeviceRefusal::CredentialsRevoked)),
        DeviceState::Active => {}
    }
    let today = DayStart::of(ctx.now);
    let families = view.families_of_device(device)?;
    if families.is_empty() {
        if view.family(family_id)?.is_some() {
            return Ok(refused(DeviceRefusal::FamilyExists));
        }
        let first = family::first(*account, row.member, *device, *family_id, *new_hash, today);
        return Ok(written(
            vec![Change::PutFamily(first)],
            DeviceReply::FirstFamily {
                generation: Generation::ZERO,
            },
        ));
    }
    let live: Vec<&FamilyRow> = families
        .iter()
        .filter(|candidate| candidate.revoked_at.is_none())
        .collect();
    match live.as_slice() {
        [] => Ok(refused(DeviceRefusal::AlreadyAnswered)),
        [one] => match family::reissue_unused(one, *new_hash, today) {
            Ok(again) => {
                let generation = again.generation;
                Ok(written(
                    vec![Change::PutFamily(again)],
                    DeviceReply::FirstFamily { generation },
                ))
            }
            Err(FamilyError::AlreadyUsed) => Ok(refused(DeviceRefusal::AlreadyAnswered)),
            Err(FamilyError::Revoked) => Ok(refused(DeviceRefusal::CredentialsRevoked)),
            Err(FamilyError::NotRotatable | FamilyError::GenerationOverflow) => Err(
                ApplyError::Invariant(Invariant::new("enroll_finish_family_rotation")),
            ),
        },
        _ => Err(ApplyError::Invariant(Invariant::new(
            "device_has_many_live_families",
        ))),
    }
}
