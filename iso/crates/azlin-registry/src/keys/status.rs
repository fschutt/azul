//! What a voter's status line says about the group's keys (planning/architecture.md section 1.4 rule 9:
//! "the failure shows in the status line"; build unit S9, lane W1-S9f).
//!
//! [`key_status`] reads the registry and changes nothing. It answers also when this voter has no pins:
//! that is itself something the line has to show.

use azlin_regbase::{KeyEpoch, LeaderTime, MetaGroupId, VoterId};

use super::custody::{held_by_a_stranger, KeyRows};
use super::pins::{KeyPins, PinFault, Pinned};
use super::rotation::{broken_chains, operator_needs, stops_signing, OperatorNeed};
use crate::error::StoreError;
use crate::rows::{KeyFailure, KeyKind};
use crate::store::RegistryRead;

/// Something that is wrong with the group's keys, as one voter sees it.
///
/// Caller: `KeyStatus::faults`; the status line and AzCtl name each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyTrouble {
    /// This voter has no pins of the group, so it opens no key.
    Pins(PinFault),
    /// No key signs credentials.
    NoActiveKey,
    /// The registry's active key is one that ended long ago. It is not used.
    ActiveOlderThanSeen,
    /// The registry knows fewer numbers of this kind of key than this server remembers. Its database was set
    /// back, or a leader whose own numbers were too low gave out one that was used before.
    RowsBehind(KeyKind),
    /// The registry has the anchors of an older map than the newest one this server has.
    AnchorsBehind,
    /// The active key should have been replaced by now, and its certificate is about to end or has ended.
    Overdue,
    /// The certificate of the active key does not count any more.
    ChainBroken,
    /// Somebody who is no voter any more holds a copy of the active key.
    HeldByAStranger,
    /// This voter has no copy of the key yet. Were it the leader now, it could not sign.
    NoCopyHere(KeyKind),
}

/// The state of a metadata group's keys.
///
/// Caller: the node's status document (S41, S2); AzCtl shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyStatus {
    /// The number of the identity key.
    pub identity: Option<KeyEpoch>,
    /// The number of the credential key that signs.
    pub active: Option<KeyEpoch>,
    /// The number of the one before it, while its last credentials are alive.
    pub previous: Option<KeyEpoch>,
    /// The number of the one that waits.
    pub waiting: Option<KeyEpoch>,
    /// When the next key takes over.
    pub next_rotation: Option<LeaderTime>,
    /// Why the waiting key does not work: the active key goes on meanwhile.
    pub failing: Option<KeyFailure>,
    /// What is wrong.
    pub faults: Vec<KeyTrouble>,
    /// What only the operator can do.
    pub needs: Vec<OperatorNeed>,
}

/// The state of the keys of `group` as the voter `me` sees it at `now`.
///
/// Implements planning/architecture.md section 1.4 rule 9.
///
/// # Errors
///
/// The store's failure: a status that cannot be read is not a good one.
///
/// Caller: the node, for its status line; `me` is this node's number, also when it is no voter (then
/// nothing is said about copies it has no right to).
pub fn key_status(
    view: &impl RegistryRead,
    group: MetaGroupId,
    me: VoterId,
    now: LeaderTime,
    pins: &Pinned,
) -> Result<KeyStatus, StoreError> {
    let rows = KeyRows::read(view, group)?;
    let voters = view.voters()?;
    let anchors = view.anchors()?;
    let mut faults = Vec::new();
    let known = match pins.of_group(group) {
        Ok(pins) => pins,
        Err(fault) => {
            faults.push(KeyTrouble::Pins(fault));
            // The numbers of the registry alone, so that the rest of the line can still be filled in.
            KeyPins::of(
                group,
                anchors.map_epoch,
                rows.pin_of(KeyKind::Identity),
                rows.pin_of(KeyKind::Credential),
            )
        }
    };
    if known.anchors_behind(&anchors) {
        faults.push(KeyTrouble::AnchorsBehind);
    }
    for kind in KeyKind::VARIANTS.iter().copied() {
        if known.pin(kind).given_out() > rows.latest(kind) {
            faults.push(KeyTrouble::RowsBehind(kind));
        }
    }
    let active = rows.active(KeyKind::Credential);
    match active {
        None => faults.push(KeyTrouble::NoActiveKey),
        Some(row) => {
            if !known.pin(KeyKind::Credential).may_sign(row.epoch) {
                faults.push(KeyTrouble::ActiveOlderThanSeen);
            }
            if now >= stops_signing(row) {
                faults.push(KeyTrouble::Overdue);
            }
            if broken_chains(&rows, &anchors, now)?.contains(&row.epoch) {
                faults.push(KeyTrouble::ChainBroken);
            }
            if held_by_a_stranger(row, &voters) {
                faults.push(KeyTrouble::HeldByAStranger);
            }
        }
    }
    if voters.contains(me) {
        for row in [rows.active(KeyKind::Identity), active]
            .into_iter()
            .flatten()
        {
            if !row.sealed.iter().any(|(voter, _)| *voter == me) {
                faults.push(KeyTrouble::NoCopyHere(row.kind));
            }
        }
    }
    let waiting = rows.waiting();
    Ok(KeyStatus {
        identity: rows.active(KeyKind::Identity).map(|row| row.epoch),
        active: active.map(|row| row.epoch),
        previous: rows.previous(KeyKind::Credential).map(|row| row.epoch),
        waiting: waiting.map(|row| row.epoch),
        next_rotation: active.map(stops_signing),
        failing: waiting.and_then(|row| row.failure),
        faults,
        needs: operator_needs(&rows, &voters, &anchors, &known, now),
    })
}
