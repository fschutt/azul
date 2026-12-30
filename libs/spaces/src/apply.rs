//! `apply`: turns an admitted entry, deterministically, into the state's change and the effects the
//! node and the key code act on (planning/architecture.md section 5.9 "Space chains", section 5.4 "Spaces",
//! section 5.5 "Rotation ... plus the chain wrap", section 5.6 "What a removal costs", section 5.13
//! "key_epoch" and "log_appended" events; build unit S16, lane W1-S16b).
//!
//! `apply(state, admitted)` is the one place a [`SpaceState`] changes. It is a function of the state and
//! the admitted entry (the leader's stamp is in the witness): two replicas that apply the same entries in
//! the same order hold equal states (`SpaceState::state_hash`) and make equal [`SpaceEffects`]. It reads no
//! clock, draws no entropy, does no I/O and iterates only ordered collections.
//!
//! [`Admitted`] is a witness: its fields are private and it has no `Clone`, `Default` or `From`, so only
//! `admit` can make one. `apply` does not re-decide the permission, but it never leaves a half-applied
//! entry behind: it first checks that the op fits the state it is applied to (an `Admitted` made against
//! another state is not applied: `applied == false`, nothing changed), then moves the chain, then changes
//! the state, and nothing after the chain moved can fail.
//!
//! WHAT AN ENTRY MAKES THE NODE AND THE DEVICES DO (the effects; the key wraps themselves are S15's, this
//! crate only says who needs one):
//!
//! - `rows`: the `reg_space` row (the chain head moved) and the `reg_grant` row of every grant that
//!   changed, whole, as upserts.
//! - `wraps`: the wraps that must exist, by recipient (a member, an external member, a group, a
//!   capability) and epoch. A grant that gives a new reader the key in a `full` space needs one at the
//!   current epoch; a rekey needs one for every remaining reader at the new epoch. A grant in a `forward`
//!   space needs none now: the key rotates on add, so the joiner's wrap comes with the rekey.
//! - `chain_wraps`: the chain wrap of a rekey in a `full` space (the old epoch's key under the new one).
//! - `stop_serving`: the wraps the node stops serving to a grantee whose read access ended.
//! - `notices`: `log_appended` for every entry and `key_epoch` for a new epoch (section 5.13).
//! - `later`: the keys for somebody whose entry had to wait and counts now. The device that wrote the entry is
//!   long gone, so another one brings them.
//! - `obligations`: `RekeyDue` when a removal or a joiner of a forward space makes the current key
//!   something somebody should not hold; a `space_rekey` clears it (`RekeyCleared`).

use azlin_chain::Admitted as ChainAdmitted;
use azlin_keys::CommitKind;
use azlin_regbase::{LogName, Place, RecordPlace, RequestId};
use azlin_seams::{
    mutant, AccountId, ByteCount, ChainSeq, DeviceId, Epoch, Hash48, KeyId, MemberId, SpaceId,
    Stamp,
};
use azlin_space_log::{KeyChange, Position, UpTo};

use crate::admit::{admit, check_chain, AccountView, SignerFacts, SpaceRefusal};
use crate::epochs::EpochRecord;
use crate::grant::{Deletes, Grant, GrantState, Grantee, Payer, Source};
use crate::keep::{Keep, LockRule};
use crate::kind::{HistoryMode, SpaceKind};
use crate::ops::{RekeyReason, SpaceOp, SpaceOpName, TableName};
use crate::proposal::{SpaceEntry, SpaceProposal};
use crate::request::{FileRequest, RequestRow};
use crate::role::{role_caps, GrantRole, SpaceRole};
use crate::state::{
    Actor, Authority, Core, EntryRecord, LogEndRow, Raised, SpaceRow, SpaceState, Waiting, Window,
};
use crate::waits;

/// An entry the permission check admitted: the witness `apply` takes. Only `admit` makes one (the
/// constructor is crate-private; there is no `Clone`, `Default` or `From`).
///
/// ```compile_fail,E0599
/// // An admission cannot be copied: it is applied once.
/// fn twice(a: azlin_spaces::Admitted) -> (azlin_spaces::Admitted, azlin_spaces::Admitted) {
///     (a.clone(), a)
/// }
/// ```
///
/// ```compile_fail,E0451
/// // An admission cannot be built by hand: its fields are private.
/// let _forged = azlin_spaces::Admitted {
///     record: todo!(),
///     cosigners: vec![],
///     counts_from: todo!(),
///     ends: vec![],
/// };
/// ```
///
/// Implements planning/architecture.md section 5.9 ("The server enforces only what was signed") and the
/// brief's `Admitted` witness.
///
/// Caller: `admit` (makes it), `apply` (takes it), `replay`.
#[derive(Debug)]
pub struct Admitted {
    record: EntryRecord,
    cosigners: Vec<MemberId>,
    /// From when on it counts: its own stamp, or a later one when it has to wait.
    counts_from: Stamp,
    /// The waits that are over at its stamp, in the order in which they ended.
    ends: Vec<(ChainSeq, WaitEnd)>,
}

/// What the check of an entry found out about it, as far as the bytes of the entry do not say it. The node
/// keeps it beside the entry, and with it [`apply_stored`] works out the state again without a second check.
///
/// Example: Dave let Carol in when he was a manager, and is gone since June. His entry still counts. So the
/// row says who he was and by which right he signed.
///
/// Implements planning/architecture.md section 5.9 ("the metadata group applies each entry once").
///
/// Caller: `Admitted::judged`, `apply_stored`; the node's row beside each entry (SPACES-APPLY).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Judged {
    /// The account and the member of the device that signed it.
    pub by: Actor,
    /// The rule that let him sign it.
    pub authority: Authority,
    /// From when on it counts. For an entry that did not have to wait this is the leader's stamp of it.
    pub counts_from: Stamp,
    /// How its wait ended. `None` for an entry that did not have to wait, and as long as it waits; then
    /// [`SpaceDelta::WaitingOver`] says it.
    pub wait: Option<WaitEnd>,
}

impl Admitted {
    /// Makes the witness. Only `admit` calls it.
    pub(crate) fn new(
        record: EntryRecord,
        cosigners: Vec<MemberId>,
        counts_from: Stamp,
        ends: Vec<(ChainSeq, WaitEnd)>,
    ) -> Admitted {
        Admitted {
            record,
            cosigners,
            counts_from,
            ends,
        }
    }

    /// What the check found out, for the row beside the entry.
    pub fn judged(&self) -> Judged {
        Judged {
            by: self.record.actor,
            authority: self.record.authority,
            counts_from: self.counts_from,
            wait: None,
        }
    }

    /// The position of the entry.
    pub fn seq(&self) -> ChainSeq {
        self.record.seq
    }

    /// The hash of the entry.
    pub fn hash(&self) -> Hash48 {
        self.record.hash
    }

    /// The op of the entry.
    pub fn op(&self) -> &SpaceOp {
        &self.record.op
    }

    /// The leader's stamp the entry was admitted at.
    pub fn stamp(&self) -> Stamp {
        self.record.at
    }

    /// The rule that let the signer sign the entry.
    pub fn authority(&self) -> Authority {
        self.record.authority
    }

    /// The members whose cosignature counted toward an admin override (empty for every other entry).
    pub fn cosigners(&self) -> &[MemberId] {
        &self.cosigners
    }
}

/// One change of the registry that an applied entry makes: the whole row after the change (an upsert).
///
/// Implements planning/architecture.md section 5.4 (`reg_space` and `reg_grant`) and section 5.9 ("the
/// metadata group applies each entry once, as it arrives, into the registry's tables").
///
/// Caller: `SpaceEffects::rows`; the registry glue (SPACES-APPLY) turns each into a write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceDelta {
    /// The `reg_space` row: the chain head (and, after a create, a rekey or a history switch, the kind,
    /// the key epoch and the history mode).
    Space(SpaceRow),
    /// A `reg_grant` row, whole.
    Grant(Grant),
    /// A file request, whole: it was made, changed or ended.
    Request(RequestRow),
    /// The end of a log that the table of a new key did not have.
    LogEnd(LogEndRow),
    /// An entry that does not count yet.
    Waiting(Waiting),
    /// An entry waits no more.
    WaitingOver {
        /// The place of that entry.
        place: Place,
        /// What became of it.
        how: WaitEnd,
    },
}

/// What became of an entry that waited.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `SpaceDelta::WaitingOver`; the notices to the devices of its signer and to the admins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaitEnd {
    /// Its time has come, and it counts.
    Counts,
    /// Somebody stopped it.
    Stopped,
    /// A later entry about the same thing counts already.
    Overtaken,
    /// The time was over, and the rules of that time do not allow the order any more. Example: the device
    /// that signed it was taken out.
    NotAllowedAnyMore,
}

words!(
    WaitEnd,
    "end of a wait",
    [
        Counts => "counts",
        Stopped => "stopped",
        Overtaken => "overtaken",
        NotAllowedAnyMore => "not_allowed_any_more",
    ]
);

/// A wrap that must exist: the recipient (a member, an external member, a group or a capability: the
/// space key is wrapped to a group's key, not to each member of it) and the epoch whose key it holds.
///
/// Implements planning/architecture.md section 5.5 ("a new epoch key, wrapped only to the remaining
/// members and groups") and section 5.6 ("Wraps go to groups, not to each member").
///
/// Caller: `SpaceEffects::wraps`; S15c2's rekey plans and the registry's `reg_wrap` rows (through
/// SPACES-APPLY).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrapNeed {
    /// Who needs the wrap.
    pub to: Grantee,
    /// The epoch whose key it must hold.
    pub epoch: Epoch,
}

/// The address of a file request that an uploader needs: the id of the request and the secret with which a
/// file is sealed to it. It comes to him sealed, like a key.
///
/// Implements planning/architecture.md section 5.12 (Requests).
///
/// Caller: `SpaceEffects::request_wraps`; the wraps of the kind `RequestAddress` (SPACES-APPLY).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestWrapNeed {
    /// Who needs it.
    pub to: Grantee,
    /// The file request to which he sends.
    pub request: RequestId,
}

/// The keys that nobody has brought yet, because the entry that gives them to somebody waited and counts only
/// now. The next device that may read the space brings them (`keys_add`).
///
/// Implements planning/architecture.md section 5.5 (wraps) and section 7.5.
///
/// Caller: `SpaceEffects::later`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeysLater {
    /// The wraps that must exist.
    pub wraps: Vec<WrapNeed>,
    /// The addresses of file requests.
    pub request_wraps: Vec<RequestWrapNeed>,
}

/// The chain wrap of a rotation: the key of epoch `of` wrapped under the key of epoch `under`, so that
/// whoever holds the newer key reads the older epoch.
///
/// Implements planning/architecture.md section 5.5 ("plus the chain wrap (epoch n under epoch n+1)").
///
/// Caller: `SpaceEffects::chain_wraps`; S15c1's `chain_wrap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainWrapNeed {
    /// The epoch whose key is wrapped.
    pub of: Epoch,
    /// The epoch whose key it is wrapped under.
    pub under: Epoch,
}

/// The wraps the node stops serving to a grantee whose read access ended: every wrap of this recipient
/// for the space, up to and including this epoch.
///
/// Implements planning/architecture.md section 5.6 (what a removal costs) and section 2.4 (a revocation
/// takes effect at once).
///
/// Caller: `SpaceEffects::stop_serving`; the node's wrap service (through SPACES-APPLY).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StopServing {
    /// Whose wraps stop being served.
    pub to: Grantee,
    /// The newest epoch whose wrap of this recipient existed.
    pub through: Epoch,
}

/// A notice the metadata group sends over `watch` and push.
///
/// Implements planning/architecture.md section 5.13 (`log_appended`: "team log: op, subject; space
/// chain: space"; `key_epoch`: "space or group, epoch", a security event that reaches every device of
/// the member).
///
/// Caller: `SpaceEffects::notices`; S33 derives the events from them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceNotice {
    /// An entry was appended to the space's chain.
    LogAppended {
        /// The space.
        space: SpaceId,
        /// The op of the entry.
        op: SpaceOpName,
    },
    /// The space's key epoch changed (created, or rotated).
    KeyEpoch {
        /// The space.
        space: SpaceId,
        /// The new epoch.
        epoch: Epoch,
    },
}

/// Something the entry obliges the devices to do.
///
/// Implements planning/architecture.md section 5.5 (rotation after a removal), section 5.4 (`history =
/// forward`: rotate on add) and section 7.6 ("it performs forward key rotation when it holds the space
/// key through a grant").
///
/// Caller: `SpaceEffects::obligations`; the key agent and any remaining manager's device (S15c2's rekey
/// plans).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obligation {
    /// A rekey is due: the space's key must rotate.
    RekeyDue {
        /// The space.
        space: SpaceId,
        /// Why.
        reason: RekeyReason,
    },
    /// A rekey that was due is done.
    RekeyCleared {
        /// The space.
        space: SpaceId,
    },
}

/// What `apply` produced for one entry.
///
/// `applied` is `false` only when the `Admitted` witness does not fit the state it was applied to (it was
/// made against another state of the chain): nothing changed then and every list is empty.
///
/// Implements planning/architecture.md section 5.9 (the metadata group applies each entry once into the
/// registry's tables; notices come from the metadata group), section 5.5 and section 5.6.
///
/// Caller: the registry glue (SPACES-APPLY: persists `rows`, makes the `wraps`, stops serving, derives
/// the events from `notices`, tracks `obligations`), `replay`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceEffects {
    /// Whether the entry was applied.
    pub applied: bool,
    /// The registry changes, in the order to apply them.
    pub rows: Vec<SpaceDelta>,
    /// The wraps that must exist.
    pub wraps: Vec<WrapNeed>,
    /// The chain wrap of a rotation.
    pub chain_wraps: Vec<ChainWrapNeed>,
    /// The addresses of file requests that must exist: one when the entry makes somebody an uploader.
    pub request_wraps: Vec<RequestWrapNeed>,
    /// The keys for the grants whose wait is over now. Whoever wrote this entry has not to bring them.
    pub later: KeysLater,
    /// The wraps to stop serving.
    pub stop_serving: Vec<StopServing>,
    /// The notices to send.
    pub notices: Vec<SpaceNotice>,
    /// What the devices must do.
    pub obligations: Vec<Obligation>,
}

impl SpaceEffects {
    /// The effects of an entry that was applied, before its op's changes are added.
    pub(crate) fn applied() -> SpaceEffects {
        SpaceEffects {
            applied: true,
            rows: Vec::new(),
            wraps: Vec::new(),
            chain_wraps: Vec::new(),
            request_wraps: Vec::new(),
            later: KeysLater::default(),
            stop_serving: Vec::new(),
            notices: Vec::new(),
            obligations: Vec::new(),
        }
    }

    /// The effects of an entry that was not applied: nothing.
    fn not_applied() -> SpaceEffects {
        SpaceEffects {
            applied: false,
            ..SpaceEffects::applied()
        }
    }

    /// Adds what a later step does.
    fn extend(&mut self, next: SpaceEffects) {
        self.rows.extend(next.rows);
        self.wraps.extend(next.wraps);
        self.chain_wraps.extend(next.chain_wraps);
        self.request_wraps.extend(next.request_wraps);
        self.later.wraps.extend(next.later.wraps);
        self.later.request_wraps.extend(next.later.request_wraps);
        self.stop_serving.extend(next.stop_serving);
        self.notices.extend(next.notices);
        self.obligations.extend(next.obligations);
    }
}

/// An op that fits the state, with everything `apply` needs to change the state without a further
/// check.
pub(crate) enum Plan {
    Create {
        kind: SpaceKind,
        history: HistoryMode,
        first_manager: MemberId,
        key_id: KeyId,
    },
    Grant {
        grantee: Grantee,
        role: GrantRole,
        cap_bytes: Option<ByteCount>,
        payer: Payer,
        deletes: Deletes,
        before: Option<Grant>,
        mode: HistoryMode,
        current: Epoch,
    },
    Revoke {
        grantee: Grantee,
        target: Grant,
        current: Epoch,
    },
    Rekey {
        next: Epoch,
        previous: Epoch,
        key_id: KeyId,
        mode: HistoryMode,
        after: UpTo,
        ends: Option<TableName>,
        guests: Option<TableName>,
    },
    History {
        mode: HistoryMode,
    },
    Keep(Keep),
    /// The row of a file request after the order: made, changed or ended.
    Request(RequestChange),
    LogEnd {
        epoch: Epoch,
        log: LogName,
        end: RecordPlace,
    },
    Stop {
        waiting: ChainSeq,
    },
}

/// What an order does to a file request.
pub(crate) enum RequestChange {
    /// It is new.
    Made(FileRequest),
    /// It has other limits now, and its row says since when it is there.
    Changed(RequestRow, FileRequest),
    /// It takes nothing any more.
    Ended(RequestRow),
}

/// Whether the op fits the state, and what it needs: `None` when the entry cannot be applied to this
/// state (the op does not fit the state's phase, the grant to revoke is not in force, the epoch is not the
/// next, the file request has ended, the entry to stop does not wait).
pub(crate) fn plan(state: &SpaceState, op: &SpaceOp) -> Option<Plan> {
    match op {
        SpaceOp::Create {
            kind,
            history,
            first_manager,
            key_id,
        } => {
            if state.core.is_some() || !state.chain.is_empty() {
                return None;
            }
            Some(Plan::Create {
                kind: *kind,
                history: *history,
                first_manager: *first_manager,
                key_id: *key_id,
            })
        }
        SpaceOp::Grant {
            to,
            role,
            cap_bytes,
            payer,
        } => {
            let core = state.core.as_ref()?;
            let grantee = to.grantee();
            Some(Plan::Grant {
                grantee,
                role: *role,
                cap_bytes: *cap_bytes,
                payer: *payer,
                deletes: to.deletes(),
                before: state.grants.get(&grantee).cloned(),
                mode: core.history,
                current: core.key_epoch,
            })
        }
        SpaceOp::Revoke { grantee } => {
            let core = state.core.as_ref()?;
            let target = state
                .grants
                .get(grantee)
                .filter(|grant| grant.is_active())?
                .clone();
            Some(Plan::Revoke {
                grantee: *grantee,
                target,
                current: core.key_epoch,
            })
        }
        SpaceOp::Rekey {
            epoch,
            key_id,
            after,
            reason: _,
            ends,
            guests,
        } => {
            let core = state.core.as_ref()?;
            let next = core.key_epoch.next()?;
            if next != *epoch {
                return None;
            }
            Some(Plan::Rekey {
                next,
                previous: core.key_epoch,
                key_id: *key_id,
                mode: core.history,
                after: *after,
                ends: *ends,
                guests: *guests,
            })
        }
        SpaceOp::History { mode } => {
            state.core.as_ref()?;
            Some(Plan::History { mode: *mode })
        }
        SpaceOp::Keep(keep) => {
            state.core.as_ref()?;
            Some(Plan::Keep(*keep))
        }
        SpaceOp::RequestSet(request) => {
            state.core.as_ref()?;
            match state.requests.get(&request.request) {
                None => Some(Plan::Request(RequestChange::Made(request.clone()))),
                Some(row) if row.ended_at.is_none() => {
                    let change = RequestChange::Changed(row.clone(), request.clone());
                    Some(Plan::Request(change))
                }
                Some(_has_ended) => None,
            }
        }
        SpaceOp::RequestEnd { request } => {
            let row = state.requests.get(request)?;
            let is_open = row.ended_at.is_none();
            is_open.then(|| Plan::Request(RequestChange::Ended(row.clone())))
        }
        SpaceOp::LogEndAdd { epoch, log, end } => {
            state.core.as_ref()?;
            Some(Plan::LogEnd {
                epoch: *epoch,
                log: *log,
                end: *end,
            })
        }
        SpaceOp::Stop { entry } => {
            let waiting = state.waiting_at(entry)?;
            Some(Plan::Stop {
                waiting: waiting.place.seq,
            })
        }
    }
}

/// The grant row an op makes. The access that it gives begins at `seq` of the list, and at the time `now`.
fn new_grant(
    grantee: Grantee,
    role: GrantRole,
    cap_bytes: Option<ByteCount>,
    (payer, deletes): (Payer, Deletes),
    seq: ChainSeq,
    now: Stamp,
) -> Grant {
    Grant {
        grantee,
        role,
        cap_bytes,
        payer,
        deletes,
        source: Source::Chain(seq),
        state: GrantState::Active,
        added_at: now,
        removed_at: None,
    }
}

/// Whether a grantee is a member of some account (a direct grant), whose manager role the windows track.
fn is_direct(grantee: &Grantee) -> bool {
    matches!(grantee, Grantee::Member(_) | Grantee::External { .. })
}

/// The grantee holds the manage capability from position `from` on.
fn open_window(state: &mut SpaceState, grantee: &Grantee, from: ChainSeq) {
    state
        .windows
        .entry(*grantee)
        .or_default()
        .push(Window { from, until: None });
}

/// The grantee's open window ends at position `until` (exclusive).
fn close_window(state: &mut SpaceState, grantee: &Grantee, until: ChainSeq) {
    if let Some(windows) = state.windows.get_mut(grantee) {
        if let Some(open) = windows
            .iter_mut()
            .rev()
            .find(|window| window.until.is_none())
        {
            open.until = Some(until);
        }
    }
}

/// Makes a rekey due. The obligation says so unless it was due already for that reason or a worse one.
fn raise_due(state: &mut SpaceState, raised: Raised, out: &mut SpaceEffects) {
    let reason = raised.reason;
    if state.rekey_due().is_none_or(|old| reason > old) {
        out.obligations.push(Obligation::RekeyDue {
            space: state.id,
            reason,
        });
    }
    state.due.push(raised);
}

/// An entry at the moment from which it counts.
pub(crate) struct Counted {
    /// Its number.
    pub(crate) seq: ChainSeq,
    /// The newest entry of the list at that moment: this one, when it did not have to wait. The access of a new
    /// reader begins here.
    pub(crate) since: ChainSeq,
    /// The next free number. From there on a new manager can sign.
    pub(crate) next: ChainSeq,
    /// The time from which it counts.
    pub(crate) at: Stamp,
    pub(crate) signer: DeviceId,
    pub(crate) actor: Actor,
    /// How far its author had read the log of the team.
    pub(crate) team: Place,
    /// Whether it had to wait. Then nobody has brought the keys that it gives.
    pub(crate) waited: bool,
}

/// Applies an admitted entry to the state, once, in order.
///
/// The op must fit the state (checked again here: an `Admitted` made against another state is not
/// applied). On success the chain has moved to the entry, the state holds the op's change, and the effects
/// list the registry changes (in the order to apply them), the wraps that must exist, the wraps to stop
/// serving, the notices and the obligations. Otherwise the state is untouched and the effects are empty
/// with `applied == false`.
///
/// An entry that has to wait changes only the list of the entries that wait. The waits that are over at the
/// stamp of the entry end first, and their effects stand before those of the entry.
///
/// Implements planning/architecture.md section 5.9 ("the metadata group applies each entry once"),
/// section 5.5 (rotation), section 5.6 (what a removal costs) and section 12 E1 (the pure function the
/// metadata group and every device run).
///
/// Caller: the registry glue (SPACES-APPLY, inside the metadata group's apply), `replay`, the tests.
pub fn apply(state: &mut SpaceState, a: Admitted) -> SpaceEffects {
    let Admitted {
        record,
        cosigners: _,
        counts_from,
        ends,
    } = a;
    if ends.is_empty() {
        return append(state, record, counts_from);
    }
    let mut next = state.clone();
    let mut out = SpaceEffects::applied();
    for (seq, how) in ends {
        if !waits::end(&mut next, seq, how, &mut out) {
            return SpaceEffects::not_applied();
        }
    }
    let effects = append(&mut next, record, counts_from);
    if !effects.applied {
        return effects;
    }
    *state = next;
    out.extend(effects);
    out
}

/// Puts the entry at the end of the list. When it counts at once its order is carried out; else it waits.
fn append(state: &mut SpaceState, record: EntryRecord, counts_from: Stamp) -> SpaceEffects {
    if state.archived.is_some() {
        return SpaceEffects::not_applied();
    }
    let (Some(plan), Some(next)) = (plan(state, &record.op), record.seq.next()) else {
        return SpaceEffects::not_applied();
    };
    let counted = Counted {
        seq: record.seq,
        since: record.seq,
        next,
        at: record.at,
        signer: record.signer,
        actor: record.actor,
        team: record.team,
        waited: false,
    };
    let waiting = Waiting {
        place: Place {
            seq: record.seq,
            hash: record.hash,
            restores: record.epoch,
        },
        by: record.actor,
        asked_at: record.at,
        counts_from,
    };
    let op = record.op.clone();
    // The chain moves with the entry, or the entry is not applied: nothing below can fail.
    match state.chain.admit(record) {
        Ok(ChainAdmitted::Appended { .. }) => {}
        Ok(ChainAdmitted::AlreadyHeld { .. }) | Err(_) => return SpaceEffects::not_applied(),
    }
    state.signers.insert(counted.signer, counted.actor);
    let mut out = SpaceEffects::applied();
    out.notices.push(SpaceNotice::LogAppended {
        space: state.id,
        op: op.name(),
    });
    if waiting.counts_from > waiting.asked_at {
        state.waiting.insert(counted.seq, waiting);
        out.rows.push(SpaceDelta::Waiting(waiting));
    } else {
        perform(state, plan, &counted, &mut out);
        waits::overtake(state, &op, counted.seq, &mut out);
    }
    // The chain head moved with every entry: the `reg_space` row comes first.
    if let Some(row) = state.row() {
        out.rows.insert(0, SpaceDelta::Space(row));
    }
    out
}

/// Carries out the order of an entry that counts now.
pub(crate) fn perform(state: &mut SpaceState, plan: Plan, entry: &Counted, out: &mut SpaceEffects) {
    let Counted {
        seq,
        since,
        next: after,
        at: now,
        signer,
        actor,
        team,
        waited,
    } = *entry;
    match plan {
        Plan::Create {
            kind,
            history,
            first_manager,
            key_id,
        } => {
            let epoch = Epoch::FIRST;
            state.core = Some(Core {
                kind,
                history,
                key_epoch: epoch,
                created_by: actor.member,
                created_at: now,
                history_days: None,
                new_objects: LockRule::None,
            });
            state.history_switches.push((seq, history));
            state.epochs.insert(
                epoch,
                EpochRecord {
                    key_id,
                    seq,
                    kind: CommitKind::Create,
                    signer,
                    chained: false,
                    ends: None,
                    guests: None,
                },
            );
            let grantee = Grantee::Member(first_manager);
            let grant = new_grant(
                grantee,
                GrantRole::Manager,
                None,
                (Payer::Owner, Deletes::WithinTheLimits),
                seq,
                now,
            );
            state.grants.insert(grantee, grant.clone());
            state.managers_since.insert(grantee, now);
            open_window(state, &grantee, after);
            out.rows.push(SpaceDelta::Grant(grant));
            out.wraps.push(WrapNeed { to: grantee, epoch });
            out.notices.push(SpaceNotice::KeyEpoch {
                space: state.id,
                epoch,
            });
        }
        Plan::Grant {
            grantee,
            role,
            cap_bytes,
            payer,
            deletes,
            before,
            mode,
            current,
        } => {
            let due = |reason| Raised {
                since: now,
                grantee,
                reason,
            };
            let was_active = before.filter(Grant::is_active);
            let old_reads = was_active.as_ref().is_some_and(Grant::reads);
            let old_manager = was_active
                .as_ref()
                .is_some_and(|grant| grant.role.word() == SpaceRole::Manager);
            let new_reads = role_caps(role.word()).can_read();
            let old_writes = was_active
                .as_ref()
                .is_some_and(|grant| grant.caps().can_make_entries());
            let new_writes = role_caps(role.word()).can_make_entries();
            let old_request = was_active
                .as_ref()
                .and_then(|grant| its_request(&grant.role));
            let mut grant = new_grant(grantee, role, cap_bytes, (payer, deletes), since, now);
            // An update that keeps the grantee's read access keeps where the access began; gaining read
            // access is a new beginning (the position `chain_visible_to` is asked about).
            if let Some(held) = &was_active {
                if old_reads || !new_reads {
                    grant.source = held.source;
                    grant.added_at = held.added_at;
                }
            }
            state.grants.insert(grantee, grant.clone());
            let now_manager = role.word() == SpaceRole::Manager;
            if !old_manager && now_manager {
                state.managers_since.insert(grantee, now);
                if is_direct(&grantee) {
                    open_window(state, &grantee, after);
                }
            } else if old_manager && !now_manager {
                state.managers_since.remove(&grantee);
                if is_direct(&grantee) {
                    close_window(state, &grantee, after);
                }
            }
            out.rows.push(SpaceDelta::Grant(grant));
            if let Some(request) = its_request(&role).filter(|new| old_request != Some(*new)) {
                let need = RequestWrapNeed {
                    to: grantee,
                    request,
                };
                if waited {
                    out.later.request_wraps.push(need);
                } else {
                    out.request_wraps.push(need);
                }
            }
            if new_reads && !old_reads {
                match mode {
                    HistoryMode::Full => {
                        if mutant!("spaces_forward_style_grant_in_full") {
                            raise_due(state, due(RekeyReason::Joiner), out);
                        } else if !mutant!("spaces_grant_wrap_missing") {
                            let need = WrapNeed {
                                to: grantee,
                                epoch: current,
                            };
                            if waited {
                                out.later.wraps.push(need);
                            } else {
                                out.wraps.push(need);
                            }
                        }
                    }
                    HistoryMode::Forward => {
                        if !mutant!("spaces_forward_grant_no_rekey_due") {
                            raise_due(state, due(RekeyReason::Joiner), out);
                        }
                    }
                }
            }
            let stops_reading = old_reads && !new_reads;
            if stops_reading && !mutant!("spaces_revoke_no_stop_serving") {
                out.stop_serving.push(StopServing {
                    to: grantee,
                    through: current,
                });
            }
            // An editor who becomes a viewer gets the new key too. It is what ends his right to write: an
            // entry of his that names a place from before counts until a new key names the entry after which
            // it does not (section 5.6).
            let stops_writing = old_writes && !new_writes;
            if (stops_reading || stops_writing) && !mutant!("spaces_revoke_no_rekey_due") {
                raise_due(state, due(RekeyReason::Removal), out);
            }
        }
        Plan::Revoke {
            grantee,
            target,
            current,
        } => {
            let mut revoked = target;
            revoked.state = GrantState::Revoked;
            revoked.removed_at = Some(now);
            state.grants.insert(grantee, revoked.clone());
            state.managers_since.remove(&grantee);
            if is_direct(&grantee) && revoked.role.word() == SpaceRole::Manager {
                close_window(state, &grantee, after);
            }
            let reads = revoked.reads();
            out.rows.push(SpaceDelta::Grant(revoked));
            if reads {
                if !mutant!("spaces_revoke_no_stop_serving") {
                    out.stop_serving.push(StopServing {
                        to: grantee,
                        through: current,
                    });
                }
                if !mutant!("spaces_revoke_no_rekey_due") {
                    let ended = Raised {
                        since: now,
                        grantee,
                        reason: RekeyReason::Removal,
                    };
                    raise_due(state, ended, out);
                }
            }
        }
        Plan::Rekey {
            next,
            previous,
            key_id,
            mode,
            after: named,
            ends,
            guests,
        } => {
            state.key_changes.push(KeyChange {
                epoch: next,
                at: Position {
                    space_chain: seq,
                    team_log: team.seq,
                },
                after: named,
            });
            let chained = mode == HistoryMode::Full || mutant!("spaces_rekey_chain_in_forward");
            state.epochs.insert(
                next,
                EpochRecord {
                    key_id,
                    seq,
                    kind: CommitKind::Rekey,
                    signer,
                    chained,
                    ends,
                    guests,
                },
            );
            if let Some(core) = state.core.as_mut() {
                core.key_epoch = next;
            }
            // The rotation wraps the new key to every remaining reader: a grant that is ended is not one.
            for grant in state.grants.values() {
                if grant.reads() && (grant.is_active() || mutant!("spaces_rekey_wraps_revoked")) {
                    out.wraps.push(WrapNeed {
                        to: grant.grantee,
                        epoch: next,
                    });
                }
            }
            if chained {
                out.chain_wraps.push(ChainWrapNeed {
                    of: previous,
                    under: next,
                });
            }
            out.notices.push(SpaceNotice::KeyEpoch {
                space: state.id,
                epoch: next,
            });
            let was_due = !state.due.is_empty() && !mutant!("spaces_rekey_keeps_due");
            if was_due {
                state.due.clear();
                out.obligations
                    .push(Obligation::RekeyCleared { space: state.id });
            }
        }
        Plan::History { mode } => {
            let changed = state.core.as_ref().is_some_and(|core| core.history != mode);
            if changed {
                state.history_switches.push((seq, mode));
                if let Some(core) = state.core.as_mut() {
                    core.history = mode;
                }
            }
        }
        Plan::Keep(keep) => {
            if let Some(core) = state.core.as_mut() {
                match keep {
                    Keep::History { days } => core.history_days = Some(days),
                    Keep::NewObjects { rule } => core.new_objects = rule,
                }
            }
        }
        Plan::Request(change) => {
            let row = match change {
                RequestChange::Made(request) => RequestRow {
                    request,
                    made_at: now,
                    by: actor,
                    set_at: now,
                    ended_at: None,
                },
                RequestChange::Changed(row, request) => RequestRow {
                    request,
                    by: actor,
                    set_at: now,
                    ..row
                },
                RequestChange::Ended(row) => RequestRow {
                    ended_at: Some(now),
                    ..row
                },
            };
            state.requests.insert(row.request.request, row.clone());
            out.rows.push(SpaceDelta::Request(row));
        }
        Plan::LogEnd { epoch, log, end } => {
            state.log_ends.insert((epoch, log), end);
            out.rows
                .push(SpaceDelta::LogEnd(LogEndRow { epoch, log, end }));
        }
        Plan::Stop { waiting } => {
            waits::end(state, waiting, WaitEnd::Stopped, out);
        }
    }
}

/// The file request to which somebody with this role sends.
fn its_request(role: &GrantRole) -> Option<RequestId> {
    match role {
        GrantRole::Uploader { request } => Some(*request),
        GrantRole::Manager | GrantRole::Editor | GrantRole::Viewer => None,
    }
}

/// One entry of a chain to replay, with the facts the check needs.
///
/// Implements planning/architecture.md section 5.9 (a device verifies the chain entry by entry).
///
/// Caller: `replay`; the device's chain check (CHAIN-GLUE builds the facts as of each entry).
#[derive(Debug)]
pub struct ReplayStep {
    /// The entry, its signatures checked (`verify_entry`).
    pub proposal: SpaceProposal,
    /// The facts about the entry's signer.
    pub who: SignerFacts,
    /// The leader's stamp of the entry.
    pub now: Stamp,
}

/// Why a replay stopped.
///
/// Implements planning/architecture.md section 5.9 (a refused entry stops the check).
///
/// Caller: `replay`, the device's chain check.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplayRefusal {
    /// The check refused the entry at this position.
    #[error("the entry at position {at} is refused: {why}")]
    Refused {
        /// The position of the entry.
        at: ChainSeq,
        /// Why.
        why: SpaceRefusal,
    },
    /// The entry was admitted and not applied (it does not fit the state: a damaged replay).
    #[error("the entry at position {at} was admitted and could not be applied")]
    NotApplied {
        /// The position of the entry.
        at: ChainSeq,
    },
}

/// A device's whole check of a space chain: `admit` and `apply` for every step in order, from an empty
/// state. The first refusal stops the replay. The state it returns is the state the node holds
/// (`SpaceState::state_hash` says so).
///
/// `view` is the account as the entries were made in it: for a chain that is checked long after the fact
/// the glue replays step by step with the facts as of each entry instead, and calls `admit` and `apply`
/// itself, and [`crate::settle_to_head`] at the end.
///
/// `head` is the time of the signed head that covers the entries. An entry that lies after it is refused
/// ([`SpaceRefusal::AfterHead`]). The state stands at the time of the newest entry: [`crate::settle`] brings it to the
/// time of the head.
///
/// Implements planning/architecture.md section 5.9 ("the chain authenticates itself, any copy can
/// restore it") and section 12 E1 (every device runs its own check).
///
/// Caller: the device's chain check and the node's rebuild of a space after a restart (CHAIN-GLUE,
/// SPACES-APPLY), the tests `replay_equals_incremental_state_hash`.
pub fn replay(
    space: SpaceId,
    account: AccountId,
    steps: Vec<ReplayStep>,
    view: &dyn AccountView,
    head: Stamp,
) -> Result<SpaceState, ReplayRefusal> {
    let mut state = SpaceState::new(space, account);
    for step in steps {
        let at = step.proposal.entry().text.seq;
        let admitted = waits::came_before(step.now, head)
            .and_then(|()| admit(&state, &step.proposal, &step.who, view, step.now))
            .map_err(|why| ReplayRefusal::Refused { at, why })?;
        let effects = apply(&mut state, admitted);
        if !effects.applied {
            return Err(ReplayRefusal::NotApplied { at });
        }
    }
    Ok(state)
}

/// Puts an entry that was taken once at the end of the list again, as it was judged then. `at` is its stamp.
///
/// The node keeps the entries and what the check of each found out ([`Judged`]). It works out a state from them
/// when it has none at hand. Only the links between the entries are checked: nobody judges an entry a second
/// time by the rules or the people of today.
///
/// A wait that is over ends as `Judged::wait` of its entry says. When the last entry is there, the time of a
/// waiting one can have come since. If the node had ended that wait, [`crate::settle_stored`] does it again.
///
/// # Errors
///
/// [`ReplayRefusal::Refused`]: the entry does not continue the list. [`ReplayRefusal::NotApplied`]: what was
/// kept does not fit the list. The state is as it was before.
///
/// Implements planning/architecture.md section 5.9 ("the metadata group applies each entry once").
///
/// Caller: the node, when it reads a member list from its rows (SPACES-APPLY).
pub fn apply_stored(
    state: &mut SpaceState,
    entry: &SpaceEntry,
    judged: &Judged,
    at: Stamp,
) -> Result<SpaceEffects, ReplayRefusal> {
    let seq = entry.text.seq;
    let not_applied = ReplayRefusal::NotApplied { at: seq };
    let record = EntryRecord::of(entry, judged.by, judged.authority, at);
    check_chain(state, &record).map_err(|why| ReplayRefusal::Refused { at: seq, why })?;
    let ends = match waits::settled_as_stored(state, at) {
        Ok(None) => Vec::new(),
        Ok(Some(settled)) => settled.ends,
        Err(waits::NoOutcome { .. }) => return Err(not_applied),
    };
    let admitted = Admitted::new(record, Vec::new(), judged.counts_from, ends);
    let effects = apply(state, admitted);
    if !effects.applied {
        return Err(not_applied);
    }
    if let Some(how) = judged.wait.filter(|_| state.waiting.contains_key(&seq)) {
        state.stored_ends.insert(seq, how);
    }
    Ok(effects)
}
