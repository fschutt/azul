//! The token family rules (planning/architecture.md section 5.3 `reg_family`: "Devices use rotating
//! families"; section 2.4 "token families, reuse detection"; build unit S9, lane W1-S9a).
//!
//! The specification is the token server's code (`azlin-token` `drives.rs`: `authenticate_as`, the
//! lost-answer swap of `rotation`, `fresh_grant` and `grant_again`) and its tests, as this lane's
//! brief lists them. The rules, as pure functions of one [`FamilyRow`]:
//!
//! - a presented token hash is classified against the row ([`classify`]): the current one, the one
//!   a LOST ANSWER would have replaced (the newest rotated-away hash while the current token has
//!   not been presented), the previous one (the same hash once the current token was presented), an
//!   OLDER one (a reuse: the token leaked and the family is revoked by the caller), or unknown. The
//!   comparison is constant time and does not stop at the first match;
//! - a refresh rotates the family ([`rotate`]): the current hash joins the used hashes (at most
//!   [`USED_HASHES_KEPT`]; the 21st back is forgotten, not remembered as a reuse), the new hash is
//!   current, the generation grows by one. After a LOST answer the lost token becomes spent and the
//!   caller's token stays the newest of the used hashes, so the caller may ask again until the new
//!   token is used;
//! - a token-issuing answer that was lost is issued again ([`reissue_unused`]) only while the
//!   token was never presented;
//! - a revocation is final and idempotent ([`revoke`]).
//!
//! Nothing here reads a token: the registry holds hashes only (`TokenHash`), never a token.

use azlin_regbase::{AccountId, DayStart, DeviceId, FamilyId, MemberId, TokenHash, UsedHashes};
use subtle::Choice;

pub use azlin_regbase::USED_HASHES_KEPT;

use crate::error::FamilyError;
use crate::rows::{FamilyRow, RevokeReason};
use azlin_regbase::Generation;

/// What a presented token hash is, against a family row.
///
/// Implements the classification of `authenticate_as` in the token server (the specification).
///
/// Caller: `classify`; S9b (`apply_refresh`), S9c (`EnrollFinish`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Match {
    /// The current token: it rotates the family.
    Current,
    /// The newest rotated-away token while the current one was never presented: the answer that
    /// carried the current token was lost. The family rotates again (the lost-answer swap).
    LostAnswer,
    /// The newest rotated-away token after the current one was presented: a refresh in flight;
    /// it does not rotate.
    Previous,
    /// An older rotated-away token: it leaked. The caller revokes the family.
    Reused,
    /// No token of this family (or one older than the used hashes kept).
    Unknown,
}

/// Classifies a presented token hash against a family. A revoked family still classifies (the
/// caller refuses it). Every comparison is made (none stops at the first match) in constant time
/// (`subtle`), so the time says nothing of which hash matched.
///
/// Implements planning/architecture.md section 2.4 ("token families, reuse detection").
///
/// Caller: S9b (`apply_refresh`), S9c (`EnrollFinish`).
pub fn classify(family: &FamilyRow, presented: &TokenHash) -> Match {
    let is_current = family.current.ct_choice(presented);
    let (newest, older): (Option<&TokenHash>, &[TokenHash]) =
        match family.used.as_slice().split_last() {
            Some((newest, older)) => (Some(newest), older),
            None => (None, &[]),
        };
    let is_newest = match newest {
        Some(hash) => hash.ct_choice(presented),
        None => Choice::from(0),
    };
    let mut is_older = Choice::from(0);
    for hash in older {
        is_older |= hash.ct_choice(presented);
    }
    if bool::from(is_current) {
        Match::Current
    } else if bool::from(is_newest) {
        if family.current_used {
            Match::Previous
        } else {
            Match::LostAnswer
        }
    } else if bool::from(is_older) {
        Match::Reused
    } else {
        Match::Unknown
    }
}

/// The family of a device that has just been enrolled: generation 0, `current_used` false, no used
/// hash, made, rotated and last used `today` (a day start), not revoked.
///
/// Implements planning/architecture.md section 5.3 (`reg_family`).
///
/// Caller: S9b (a key-proof refresh of a device with no live family), S9c (`EnrollFinish`).
pub fn first(
    account: AccountId,
    member: MemberId,
    device: DeviceId,
    family: FamilyId,
    first: TokenHash,
    today: DayStart,
) -> FamilyRow {
    FamilyRow {
        family,
        account,
        member,
        device,
        current: first,
        used: UsedHashes::empty(),
        generation: Generation::ZERO,
        current_used: false,
        created_at: today,
        rotated_at: today,
        last_used: today,
        revoked_at: None,
        reason: None,
    }
}

/// The family after a refresh with `new` as its next token. `m` is the classification of the
/// presented token: only [`Match::Current`] and [`Match::LostAnswer`] rotate; the others are
/// `NotRotatable`; a revoked family is `Revoked`. A rotation moves the current hash into the used
/// hashes (newest last; for a lost answer BEFORE the caller's token, which stays the newest), makes
/// `new` current and unused, raises the generation by one and sets `rotated_at` and `last_used` to
/// `today`.
///
/// Implements the rotation of the token server (`rotation`: the lost-answer swap).
///
/// Caller: S9b (`apply_refresh`), S9c (`Lockdown` rotates the asking device's family).
pub fn rotate(
    family: &FamilyRow,
    m: Match,
    new: TokenHash,
    today: DayStart,
) -> Result<FamilyRow, FamilyError> {
    if family.revoked_at.is_some() {
        return Err(FamilyError::Revoked);
    }
    let used = match m {
        Match::Current => family.used.pushed(family.current),
        Match::LostAnswer => family.used.pushed_before_newest(family.current),
        Match::Previous | Match::Reused | Match::Unknown => return Err(FamilyError::NotRotatable),
    };
    rotated(family, used, new, today)
}

/// The rotation itself: the family with `used`, `new` current, the generation raised.
fn rotated(
    family: &FamilyRow,
    used: UsedHashes,
    new: TokenHash,
    today: DayStart,
) -> Result<FamilyRow, FamilyError> {
    let generation = family
        .generation
        .next()
        .ok_or(FamilyError::GenerationOverflow)?;
    Ok(FamilyRow {
        current: new,
        used,
        generation,
        current_used: false,
        rotated_at: today,
        last_used: today,
        ..family.clone()
    })
}

/// The family after a token-issuing answer was lost and is issued again: the current token (never
/// presented) is replaced by `new`, as a rotation of the current token. Refused with
/// `AlreadyUsed` once the current token was presented (`current_used`: the answer did arrive), and
/// with `Revoked` for a revoked family. Two reissues in a row each rotate (the first answer was
/// lost twice).
///
/// Implements `fresh_grant` and `grant_again` of the token server.
///
/// Caller: S9c (`EnrollFinish` asked again), S9b (a refresh answer asked again).
pub fn reissue_unused(
    family: &FamilyRow,
    new: TokenHash,
    today: DayStart,
) -> Result<FamilyRow, FamilyError> {
    if family.revoked_at.is_some() {
        return Err(FamilyError::Revoked);
    }
    if family.current_used {
        return Err(FamilyError::AlreadyUsed);
    }
    rotated(family, family.used.pushed(family.current), new, today)
}

/// The family after its current token was presented without rotating it (a use that is not a
/// refresh): `current_used` is set and the day of the last use is `today`. The lost-answer grace of
/// the token before it ends. A revoked family is returned unchanged.
///
/// Seam: S9b and S9c (a presentation of the current token that does not rotate it), the
/// `current_used` flag of the token server's `family_mark_used`.
pub fn mark_used(family: &FamilyRow, today: DayStart) -> FamilyRow {
    if family.revoked_at.is_some() {
        return family.clone();
    }
    FamilyRow {
        current_used: true,
        last_used: today,
        ..family.clone()
    }
}

/// The family revoked on `at` for `reason`. Final and idempotent: a family that is already revoked
/// is returned unchanged (the first reason and day are kept).
///
/// Implements planning/architecture.md section 5.3 (`revoked_at`, `reason`).
///
/// Caller: S9b (reuse, idle, never opened), S9c (lockdown, removal, cancel), S9d (operator).
pub fn revoke(family: &FamilyRow, at: DayStart, reason: RevokeReason) -> FamilyRow {
    if family.revoked_at.is_some() {
        return family.clone();
    }
    FamilyRow {
        revoked_at: Some(at),
        reason: Some(reason),
        ..family.clone()
    }
}
