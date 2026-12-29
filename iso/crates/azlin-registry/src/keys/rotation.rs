//! When the group's credential key changes (planning/architecture.md section 2.4: "The credential key
//! rotates every 30 days without a map signature: the identity key certifies the new one"; build unit S9,
//! lane W1-S9f; DRIFT D-11).
//!
//! [`plan_rotation`] reads the registry and says what the leader has to do now. It does nothing itself and
//! has no clock. The leader carries the plan out with the functions of `holder` and proposes the commands.
//!
//! THE SCHEDULE is in the certificate, so there is no second table of dates. A certificate ends one
//! [`CREDENTIAL_TAIL`] after the day its key is to stop signing. An example with the default rules, for a
//! key that takes over on day 0:
//!
//! ```text
//! day 0          day 23                    day 30                       day 30 + 12 h 30 s
//! key 1 signs    key 2 is made and tried   key 2 signs, key 1 stops     the last credential of key 1 has
//!                                          and its copies are wiped     ended, and so has its certificate
//! ```
//!
//! AT ONCE, and not on day 23, a new key is made when the active one is not to be trusted any more: a voter
//! that holds it was removed, it was revoked, its certificate does not count any more, or the database is
//! older than what this voter has seen ([`ForceWhy`]).
//!
//! An empty plan means that there is nothing to do. When something is to do and only the operator can do
//! it, the plan says so ([`OperatorNeed`]); it is never empty then. A store that does not answer is an
//! error, because an empty plan would let the keys run out in silence.

use azlin_creds::MAX_CERT_SPAN;
use azlin_keys::Span;
use azlin_regbase::{AnchorSet, KeyEpoch, LeaderTime, MetaGroupId, VoterId};

use super::custody::{
    chain_holds, held_by_a_stranger, named_by_the_map, stored_cert, weigh_waiting, KeyRows,
    WaitingIs,
};
use super::life::CREDENTIAL_TAIL;
use super::pins::{EpochPin, KeyPins, PinFault, Pinned};
use crate::error::StoreError;
use crate::rows::{KeyEpochRow, KeyKind, KeyState, VoterSet};
use crate::store::RegistryRead;

/// How long a credential key signs.
pub const ROTATION_PERIOD: Span = Span::days(30);

/// How long before its turn the next key is made and tried.
pub const STAGE_LEAD: Span = Span::days(7);

/// How long the leader waits after a key that did not work before it makes another one. Each try is an
/// entry of the log with a sealed copy for each voter, so a fault that stays must not fill it.
pub const STAGE_RETRY: Span = Span::minutes(10);

/// The two times of the schedule: how long a key signs, and how long before that its successor is made.
/// They come in from the program's start, once; this library reads no setting.
///
/// Caller: `plan_rotation`, `key_status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RotationRules {
    period: Span,
    stage_lead: Span,
}

/// Why two times are no schedule.
///
/// Caller: `RotationRules::new`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RulesError {
    /// The next key would be made before the present one took over.
    #[error("the lead has to be shorter than the period")]
    LeadNotBelowPeriod,
    /// A key would have no time to sign.
    #[error("the period has to be longer than a credential lives")]
    PeriodTooShort,
    /// The certificate of such a key would be longer than any verifier takes.
    #[error("the lead, the period and the last credential do not fit into one certificate")]
    CertificateTooLong,
}

impl RotationRules {
    /// 30 days, and the next key 7 days ahead.
    pub const DEFAULT: RotationRules = RotationRules {
        period: ROTATION_PERIOD,
        stage_lead: STAGE_LEAD,
    };

    /// These two times, when they make a schedule.
    ///
    /// # Errors
    ///
    /// [`RulesError`] says what does not fit.
    ///
    /// Caller: the node, from the signed `node_config`, once at its start.
    pub fn new(period: Span, stage_lead: Span) -> Result<RotationRules, RulesError> {
        if stage_lead >= period {
            return Err(RulesError::LeadNotBelowPeriod);
        }
        if period <= CREDENTIAL_TAIL {
            return Err(RulesError::PeriodTooShort);
        }
        let whole = stage_lead
            .checked_add(period)
            .and_then(|span| span.checked_add(CREDENTIAL_TAIL));
        match whole {
            Some(span) if span <= MAX_CERT_SPAN => Ok(RotationRules { period, stage_lead }),
            Some(_) | None => Err(RulesError::CertificateTooLong),
        }
    }

    /// How long a key signs.
    pub const fn period(&self) -> Span {
        self.period
    }

    /// How long before its turn the next key is made.
    pub const fn stage_lead(&self) -> Span {
        self.stage_lead
    }
}

impl Default for RotationRules {
    fn default() -> RotationRules {
        RotationRules::DEFAULT
    }
}

/// Why the active key is replaced at once and not on its day.
///
/// Caller: `RotationPlan::force`; the status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceWhy {
    /// No key signs, and none was revoked: the group is new, or its key ended after a restore.
    NoActiveKey,
    /// The active key was revoked.
    Revoked,
    /// The registry's active key is one that ended long ago: the database was set back.
    OlderThanSeen,
    /// The certificate of the active key does not count any more: the map does not name the identity key
    /// that signed it, or that key was revoked.
    ChainBroken,
    /// Somebody who is no voter any more holds a sealed copy of the active key.
    VoterRemoved,
}

/// What only the operator can do. While one of these stands the plan is not empty, and the status line
/// shows it.
///
/// Caller: `RotationPlan::needs`, `KeyStatus::needs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorNeed {
    /// The registry has no list of voters, so no key can be sealed to anybody.
    Voters,
    /// The group has no identity key yet.
    FirstIdentity,
    /// The signed map does not name the group's identity key now.
    IdentityInMap,
    /// The identity key was revoked: the map has to name a new one.
    IdentityRevoked,
    /// The registry's identity key is older than one this voter has seen: the database was set back.
    IdentityOlderThanSeen,
    /// Somebody who is no voter any more holds the identity key: the map should name a new one. Credential
    /// keys are still made meanwhile.
    IdentityHeldByAStranger,
    /// This voter remembers a number so far above the registry's that no restore explains it.
    NumbersTooFarApart,
}

impl OperatorNeed {
    /// Whether no credential key can be made while this stands.
    pub const fn stops_rotation(self) -> bool {
        match self {
            OperatorNeed::Voters
            | OperatorNeed::FirstIdentity
            | OperatorNeed::IdentityInMap
            | OperatorNeed::IdentityRevoked
            | OperatorNeed::IdentityOlderThanSeen
            | OperatorNeed::NumbersTooFarApart => true,
            OperatorNeed::IdentityHeldByAStranger => false,
        }
    }
}

/// The next key, as the leader has to make it: its number and the window of its certificate.
///
/// Caller: `holder::make_credential_key`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagePlan {
    /// The number of the key.
    pub epoch: KeyEpoch,
    /// The first second of the certificate: now.
    pub not_before: LeaderTime,
    /// The first second after it: the day the key stops signing, and one [`CREDENTIAL_TAIL`].
    pub not_after: LeaderTime,
    /// The leader's pin, which goes into the command.
    pub seen: EpochPin,
}

/// What the leader has to do now. `RotationPlan::default()` is "nothing".
///
/// Caller: the leader's loop (S9-int), which carries it out and proposes the commands.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RotationPlan {
    /// Make this key.
    pub stage: Option<StagePlan>,
    /// Try this key.
    pub probe: Option<KeyEpoch>,
    /// Let this key take over.
    pub activate: Option<KeyEpoch>,
    /// Seal these keys to these voters, which have no copy yet.
    pub reseal: Vec<(KeyKind, KeyEpoch, VoterId)>,
    /// End these credential keys.
    pub retire: Vec<KeyEpoch>,
    /// Why the active key is replaced at once.
    pub force: Option<ForceWhy>,
    /// The credential keys in use or waiting whose certificate does not count any more. They cannot get
    /// another certificate: a new key takes their place.
    pub recertify: Vec<KeyEpoch>,
    /// What only the operator can do.
    pub needs: Vec<OperatorNeed>,
}

/// Why there is no plan.
///
/// Caller: `plan_rotation`; the leader shows it and tries again at its next tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// The store failed.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// This voter does not know which keys were given out, so it makes none.
    #[error("{0}")]
    Pin(#[from] PinFault),
    /// The registry's anchors are of an older map than the newest one this voter has: after a restore, or for
    /// a moment after each new map. The leader writes the newest anchors first, then the voters; an older map
    /// can name an identity key that was dropped because it was stolen.
    #[error("the registry has the anchors of map {stored}, and this voter has seen map {seen}")]
    AnchorsBehind {
        /// The number of the map the registry's anchors are from.
        stored: u64,
        /// The number of the newest map this voter has.
        seen: u64,
    },
    /// The dates of the next certificate do not fit into a time.
    #[error("the next certificate would end after the last date there is")]
    Time,
}

/// What the leader has to do for the credential key of `group` at `now`.
///
/// Implements planning/architecture.md section 2.4 and section 1.4 rule 9; DRIFT D-11.
///
/// # Errors
///
/// [`PlanError`]: the store did not answer, this voter has no pins, or the registry has the anchors of an older
/// map. Never an empty plan instead.
///
/// Caller: the leader's loop (S9-int) at each tick.
pub fn plan_rotation(
    view: &impl RegistryRead,
    group: MetaGroupId,
    now: LeaderTime,
    rules: &RotationRules,
    pins: &Pinned,
) -> Result<RotationPlan, PlanError> {
    let pins = pins.of_group(group)?;
    let anchors = view.anchors()?;
    if pins.anchors_behind(&anchors) {
        return Err(PlanError::AnchorsBehind {
            stored: anchors.map_epoch,
            seen: pins.map_epoch(),
        });
    }
    let rows = KeyRows::read(view, group)?;
    let voters = view.voters()?;
    let seen = pins.pin(KeyKind::Credential);
    let active = rows.active(KeyKind::Credential);
    let broken = broken_chains(&rows, &anchors, now)?;

    let mut plan = RotationPlan {
        force: force_why(&rows, &voters, &broken, seen),
        needs: operator_needs(&rows, &voters, &anchors, &pins, now),
        reseal: missing_copies(&rows, &voters, &pins),
        retire: rows
            .previous(KeyKind::Credential)
            .filter(|row| now >= row.not_after)
            .map(|row| row.epoch)
            .into_iter()
            .collect(),
        recertify: broken,
        ..RotationPlan::default()
    };

    // The second at which the active key is to stop. A forced change is due now.
    let due = match (active, plan.force) {
        (Some(row), None) => stops_signing(row),
        (Some(_) | None, _) => now,
    };
    let is_due = now >= due;
    let make_ready = match due.checked_sub(rules.stage_lead) {
        Some(from) => now >= from,
        None => true,
    };

    let mut wants_a_key = make_ready;
    if let Some(waiting) = rows.waiting() {
        match weigh_waiting(waiting, &rows, &voters, &anchors, seen, now)? {
            WaitingIs::Good => {
                wants_a_key = false;
                if waiting.state == KeyState::Staged {
                    plan.probe = Some(waiting.epoch);
                } else if is_due {
                    plan.activate = Some(waiting.epoch);
                }
            }
            WaitingIs::Failed(_) => {
                // A failed key began to wait when it was made; another one is made some minutes later.
                let again = waiting.not_before.checked_add(STAGE_RETRY);
                wants_a_key = make_ready && again.is_some_and(|from| now >= from);
            }
            WaitingIs::OlderThanSeen
            | WaitingIs::HeldByAStranger
            | WaitingIs::WindowOver
            | WaitingIs::ChainBroken => {}
        }
    }
    if wants_a_key {
        match rows.next_epoch(KeyKind::Credential, seen) {
            Some(epoch) => {
                if !plan.needs.iter().any(|need| need.stops_rotation()) {
                    plan.stage = Some(StagePlan {
                        epoch,
                        not_before: now,
                        not_after: certificate_end(due.max(now), rules)?,
                        seen,
                    });
                }
            }
            None => plan.needs.push(OperatorNeed::NumbersTooFarApart),
        }
    }
    Ok(plan)
}

/// The second a key is to stop signing: one [`CREDENTIAL_TAIL`] before its certificate ends.
pub(crate) fn stops_signing(row: &KeyEpochRow) -> LeaderTime {
    match row.not_after.checked_sub(CREDENTIAL_TAIL) {
        Some(at) => at,
        // A certificate that ends within half a day of 1970 is over in any case.
        None => row.not_before,
    }
}

/// The end of the certificate of a key that takes over at `from`.
fn certificate_end(from: LeaderTime, rules: &RotationRules) -> Result<LeaderTime, PlanError> {
    from.checked_add(rules.period)
        .and_then(|stops| stops.checked_add(CREDENTIAL_TAIL))
        .ok_or(PlanError::Time)
}

/// Why a new key has to come at once; `None` when the active one may stay until its day. With no active key
/// there is always a reason: the group cannot sign.
fn force_why(
    rows: &KeyRows,
    voters: &VoterSet,
    broken: &[KeyEpoch],
    seen: EpochPin,
) -> Option<ForceWhy> {
    let kind = KeyKind::Credential;
    let Some(active) = rows.active(kind) else {
        let revoked = rows.of_kind(kind).any(|row| row.state == KeyState::Revoked);
        return Some(if rows.older_than(seen) {
            ForceWhy::OlderThanSeen
        } else if revoked {
            ForceWhy::Revoked
        } else {
            ForceWhy::NoActiveKey
        });
    };
    if !seen.may_sign(active.epoch) {
        return Some(ForceWhy::OlderThanSeen);
    }
    if broken.contains(&active.epoch) {
        return Some(ForceWhy::ChainBroken);
    }
    if held_by_a_stranger(active, voters) {
        return Some(ForceWhy::VoterRemoved);
    }
    None
}

/// The credential keys in use or waiting whose certificate does not count at `now`.
pub(crate) fn broken_chains(
    rows: &KeyRows,
    anchors: &AnchorSet,
    now: LeaderTime,
) -> Result<Vec<KeyEpoch>, StoreError> {
    let mut broken = Vec::new();
    for row in rows.sealed().filter(|row| row.kind == KeyKind::Credential) {
        if chain_holds(rows, anchors, &stored_cert(row)?, now).is_err() {
            broken.push(row.epoch);
        }
    }
    Ok(broken)
}

/// What only the operator can do, as the registry and the pins say.
pub(crate) fn operator_needs(
    rows: &KeyRows,
    voters: &VoterSet,
    anchors: &AnchorSet,
    pins: &KeyPins,
    now: LeaderTime,
) -> Vec<OperatorNeed> {
    let kind = KeyKind::Identity;
    let mut needs = Vec::new();
    if voters.is_empty() {
        needs.push(OperatorNeed::Voters);
    }
    match rows.active(kind) {
        None => {
            let revoked = rows.of_kind(kind).any(|row| row.state == KeyState::Revoked);
            needs.push(if revoked {
                OperatorNeed::IdentityRevoked
            } else {
                OperatorNeed::FirstIdentity
            });
        }
        Some(row) => {
            if !pins.pin(kind).may_sign(row.epoch) {
                needs.push(OperatorNeed::IdentityOlderThanSeen);
            }
            if !named_by_the_map(anchors, rows.group(), &row.public.id(), now) {
                needs.push(OperatorNeed::IdentityInMap);
            }
            if !voters.is_empty() && held_by_a_stranger(row, voters) {
                needs.push(OperatorNeed::IdentityHeldByAStranger);
            }
        }
    }
    needs
}

/// The copies that are missing: each key in use or waiting, for each voter that has none. A key below the
/// pin gets no new copy: nobody will open it.
fn missing_copies(
    rows: &KeyRows,
    voters: &VoterSet,
    pins: &KeyPins,
) -> Vec<(KeyKind, KeyEpoch, VoterId)> {
    let mut missing = Vec::new();
    for row in rows.sealed() {
        if row.failure.is_some() || !pins.pin(row.kind).may_sign(row.epoch) {
            continue;
        }
        for voter in voters.as_slice() {
            if !row.sealed.iter().any(|(holder, _)| holder == voter) {
                missing.push((row.kind, row.epoch, *voter));
            }
        }
    }
    missing
}
