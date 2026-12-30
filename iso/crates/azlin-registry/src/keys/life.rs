//! The life of a key after it came in: tried, active, the one before, over, revoked (planning/
//! architecture.md section 2.4, section 1.4 rule 9 "New credentials are tested before they are used. ...
//! Until the test passes the old one stays", section 2.19 "Deleted once used"; build unit S9, lane
//! W1-S9f).
//!
//! ```text
//!   stage            probe             activate             the next key is activated
//! ---------> Staged ---------> Probed ----------> Active ------------------------------> Previous
//!              |  the probe failed: the failure is noted,   |                                |
//!              |  the old key stays, a new key is made      | revoke                         | its last
//!              v                                            v                                v credential ended
//!           Retired                                      Revoked                          Retired
//! ```
//!
//! Three rules hold for every way through this picture. There is at most one active key and one before it.
//! No key comes back: `Retired` and `Revoked` have no way out. Only a key that signs or waits has sealed
//! copies; from the moment it does neither, they are gone.

use azlin_creds::{verify_probe, ProbedKey, VerifyRules};
use azlin_keys::Span;
use azlin_regbase::{DayStart, KeyEpoch, LeaderTime, SignatureSet, SignerId};

use super::custody::{
    chain_holds, done, ended, held_by_a_stranger, named_by_the_map, stored_cert, KeyRows,
};
use super::refusal::{refused, stale, KeyOutcome, KeyRefusal};
use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, Invariant};
use crate::groups::day_not_before;
use crate::rows::{
    KeyEpochRow, KeyFailure, KeyKind, KeyState, RevocationRow, RevocationSubject, RevokeReason,
};
use crate::store::{Change, RegistryRead};

/// How long a key's last credential can be alive after the key stopped signing: the longest credential (12
/// hours) and the clock difference a node tolerates (30 seconds). Not a setting: the verifiers' own rules
/// give the numbers, and a shorter time here would refuse good credentials.
///
/// Caller: `activate` (the end of the key before), `plan_rotation` (the end of a certificate).
pub const CREDENTIAL_TAIL: Span = Span::secs(
    VerifyRules::DEFAULT.max_credential_lifetime.as_secs() + VerifyRules::DEFAULT.skew.as_secs(),
);

/// Notes that the waiting key was tried and works. `proof` is a signature the new key made over the group,
/// its number and its own id; every voter checks it here, so the group does not depend on the leader's
/// word. The leader opened the key from its sealed copy to sign, so the copy was tried too.
pub(crate) fn probe_ok(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    epoch: KeyEpoch,
    proof: &SignatureSet,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let Some(row) = rows.find(KeyKind::Credential, epoch) else {
        return Ok(refused(KeyRefusal::NoSuchEpoch));
    };
    match row.state {
        KeyState::Staged => {}
        KeyState::Probed => return Ok(stale()),
        KeyState::Active | KeyState::Previous | KeyState::Retired | KeyState::Revoked => {
            return Ok(refused(KeyRefusal::NotInThatState));
        }
    }
    if row.failure.is_some() {
        return Ok(refused(KeyRefusal::ProbeFailed));
    }
    let checked = verify_probe(&row.public, ProbedKey::Credential, ctx.group, epoch, proof);
    if checked.is_err() {
        return Ok(refused(KeyRefusal::BadProbe));
    }
    Ok(done(vec![Change::PutKeyEpoch(KeyEpochRow {
        state: KeyState::Probed,
        ..row.clone()
    })]))
}

/// Notes that the waiting key does not work, and why. The active key is not touched. A key that failed once
/// is not tried again: the next one is a new key with a new number.
pub(crate) fn probe_failed(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    epoch: KeyEpoch,
    why: KeyFailure,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let Some(row) = rows.find(KeyKind::Credential, epoch) else {
        return Ok(refused(KeyRefusal::NoSuchEpoch));
    };
    match row.state {
        KeyState::Staged | KeyState::Probed => {}
        KeyState::Active | KeyState::Previous | KeyState::Retired | KeyState::Revoked => {
            return Ok(refused(KeyRefusal::NotInThatState));
        }
    }
    if row.failure.is_some() {
        return Ok(stale());
    }
    Ok(done(vec![Change::PutKeyEpoch(KeyEpochRow {
        state: KeyState::Staged,
        failure: Some(why),
        ..row.clone()
    })]))
}

/// Makes the waiting key the one that signs. It was tried, its certificate still counts, only voters hold a
/// copy. The key that signed until now becomes the one before: its sealed copies are wiped in the same
/// step, and its signatures count until its last credential has ended.
pub(crate) fn activate(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    epoch: KeyEpoch,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let voters = view.voters()?;
    let anchors = view.anchors()?;
    let kind = KeyKind::Credential;
    let Some(row) = rows.find(kind, epoch) else {
        return Ok(refused(KeyRefusal::NoSuchEpoch));
    };
    if row.failure.is_some() && matches!(row.state, KeyState::Staged | KeyState::Probed) {
        return Ok(refused(KeyRefusal::ProbeFailed));
    }
    match row.state {
        KeyState::Probed => {}
        KeyState::Active => return Ok(stale()),
        KeyState::Staged => return Ok(refused(KeyRefusal::NotProbed)),
        KeyState::Previous | KeyState::Retired | KeyState::Revoked => {
            return Ok(refused(KeyRefusal::NotInThatState));
        }
    }
    if ctx.now < row.not_before || ctx.now >= row.not_after {
        return Ok(refused(KeyRefusal::OutsideWindow));
    }
    if voters.is_empty() {
        return Ok(refused(KeyRefusal::NoVoters));
    }
    if held_by_a_stranger(row, &voters) {
        return Ok(refused(KeyRefusal::SealSet));
    }
    if chain_holds(&rows, &anchors, &stored_cert(row)?, ctx.now).is_err() {
        return Ok(refused(KeyRefusal::BadCertificate));
    }

    let mut changes = Vec::new();
    if let Some(older) = rows.previous(kind) {
        changes.push(Change::PutKeyEpoch(ended(older, KeyState::Retired)));
    }
    if let Some(former) = rows.active(kind) {
        if former.epoch >= epoch {
            return Err(Invariant::new("key_epoch_went_back").into());
        }
        changes.push(Change::PutKeyEpoch(KeyEpochRow {
            not_after: last_credential_ends(ctx.now, former.not_after),
            ..ended(former, KeyState::Previous)
        }));
    }
    changes.push(Change::PutKeyEpoch(KeyEpochRow {
        state: KeyState::Active,
        ..row.clone()
    }));
    Ok(done(changes))
}

/// When the last credential of a key ends that stops signing at `now`, but never later than its
/// certificate.
fn last_credential_ends(now: LeaderTime, not_after: LeaderTime) -> LeaderTime {
    match now.checked_add(CREDENTIAL_TAIL) {
        Some(end) => end.min(not_after),
        None => not_after,
    }
}

/// Ends the key before the active one, once its last credential has ended.
pub(crate) fn retire(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    epoch: KeyEpoch,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let Some(row) = rows.find(KeyKind::Credential, epoch) else {
        return Ok(refused(KeyRefusal::NoSuchEpoch));
    };
    match row.state {
        KeyState::Previous => {}
        KeyState::Retired => return Ok(stale()),
        KeyState::Staged | KeyState::Probed | KeyState::Active | KeyState::Revoked => {
            return Ok(refused(KeyRefusal::NotInThatState));
        }
    }
    if ctx.now < row.not_after {
        return Ok(refused(KeyRefusal::StillValid));
    }
    Ok(done(vec![Change::PutKeyEpoch(ended(
        row,
        KeyState::Retired,
    ))]))
}

/// How the word that a key is over ended.
pub(crate) enum Ended {
    /// The key ends with these changes.
    Now(Vec<Change>),
    /// It was revoked before.
    Before,
    /// The group has no key with this id.
    NoSuchKey,
}

/// Revokes a key: it is stolen, or may be. It signs nothing from here on, its sealed copies are wiped, and
/// for a credential key the revocation row says so to every node.
///
/// Its one caller is [`crate::account::apply_key_revocation`], after the operator's signature was checked.
///
/// When the ACTIVE credential key is revoked, the waiting one ends too: both were sealed to the same voters
/// and lay in the same memory, so whoever read one could read the other. A new key is made then.
///
/// A revoked IDENTITY key has no revocation row (`RevocationSubject::KeyEpoch` is about credential keys, and
/// the two kinds count from one each). Its row says it: no certificate of it counts any more in this
/// module. What the nodes accept is decided by the signed map, which has to name a new identity key
/// (`OperatorNeed::IdentityRevoked`).
pub(crate) fn revoke(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    key: &SignerId,
) -> Result<Ended, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let Some(row) = rows.with_id(key) else {
        return Ok(Ended::NoSuchKey);
    };
    if row.state == KeyState::Revoked {
        return Ok(Ended::Before);
    }
    let mut changes = vec![Change::PutKeyEpoch(ended(row, KeyState::Revoked))];
    match row.kind {
        KeyKind::Identity => {}
        KeyKind::Credential => {
            // The row may go once no certificate of this key can be good any more. The certificate's own
            // end decides: the row of the key before the active one ends earlier.
            let last = stored_cert(row)?.not_after;
            changes.push(Change::PutRevocation(RevocationRow {
                subject: RevocationSubject::KeyEpoch(ctx.group, row.epoch),
                at: DayStart::of(ctx.now),
                reason: RevokeReason::Compromised,
                prune_after: day_not_before(last),
            }));
            if row.state == KeyState::Active {
                if let Some(waiting) = rows.waiting() {
                    changes.push(Change::PutKeyEpoch(ended(waiting, KeyState::Retired)));
                }
            }
        }
    }
    Ok(Ended::Now(changes))
}

/// What one pass of [`sweep_keys`] ended.
///
/// Caller: S9i's tick (it counts them).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct KeySweep {
    /// The keys that ended, by kind and number.
    pub retired: Vec<(KeyKind, KeyEpoch)>,
}

/// The tick: ends every key whose time is over.
///
/// - the credential key before the active one, once its last credential has ended;
/// - a waiting credential key whose certificate ran out before it was ever used;
/// - an identity key before the active one, once the map names it no more.
///
/// A second pass at the same time changes nothing. The active key is never ended by the clock: when it is
/// overdue, `plan_rotation` and the status line say so.
///
/// Implements planning/architecture.md section 2.19 ("Deleted once used").
///
/// Caller: S9i's tick, beside `sweep_accounts`; the group is the one of the entry.
pub fn sweep_keys(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
) -> Result<Applied<KeySweep>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let anchors = view.anchors()?;
    let mut over: Vec<&KeyEpochRow> = Vec::new();
    if let Some(row) = rows.previous(KeyKind::Identity) {
        if !named_by_the_map(&anchors, ctx.group, &row.public.id(), ctx.now) {
            over.push(row);
        }
    }
    let credentials = rows.previous(KeyKind::Credential).into_iter();
    over.extend(
        credentials
            .chain(rows.waiting())
            .filter(|row| ctx.now >= row.not_after),
    );
    Ok(Applied {
        changes: over
            .iter()
            .map(|row| Change::PutKeyEpoch(ended(row, KeyState::Retired)))
            .collect(),
        events: Vec::new(),
        effects: Vec::new(),
        reply: KeySweep {
            retired: over.iter().map(|row| (row.kind, row.epoch)).collect(),
        },
    })
}
