//! `apply`: turns an admitted entry, deterministically, into the registry's rows and the notices of
//! section 5.9 (planning/architecture.md section 5.9 "The team log and the space chains": "the
//! metadata group applies each entry once, as it arrives, into the registry's tables"; build unit S17,
//! lane W1-S17c1).
//!
//! `apply(state, admitted)` is the one place the state of the team log changes. It is a function of
//! the state, the admitted entry and the leader's stamp: two replicas that apply the same entries in
//! the same order hold equal states (`TeamState::state_hash`) and make equal [`Effects`]. It reads no
//! clock (the stamp is in the witness), draws no entropy, touches no I/O, and iterates only ordered
//! collections.
//!
//! [`Admitted`] is a witness: its fields are private and it has no `Clone`, `Default` or `From`, so
//! only `admit` (the permission check) can make one. `apply` does not re-decide the permission, but
//! it never leaves a half-applied entry behind either: each op first computes everything that can
//! fail and only then changes the state, and an entry that does not fit the state it is applied to
//! (an `Admitted` made against another state of the chain) is not applied at all
//! (`Effects::applied == false`, state untouched).
//!
//! An order that waits ([`When::From`]) stands in the log and in [`TeamState::waiting`] and changes no
//! more than that. When its time has come, [`settle`] does the rest, and `apply` calls it before every entry.

use std::collections::BTreeMap;

use azlin_chain::{Admitted as ChainAdmitted, ChainEntry, ChainId};
use azlin_policy::{apply as apply_patch, next_epoch, DeviceApproval, PolicyPatch};
use azlin_regbase::{CosignedBy, PasskeyId, Place, SignerId, Way};
use azlin_seams::{
    AccountId, ChainSeq, DeviceId, Epoch, GroupId, Hash48, MemberId, MemberKind, RestoreEpoch,
    Stamp,
};

use crate::authority::Gives;
use crate::carry::{about, about_the_ended};
use crate::devices::{Device, DeviceState, EnrolledBy};
use crate::effects::{
    subject_of, Audience, Effects, Notice, PersonChange, PersonNotice, RegistryDelta,
    RevocationReason, RevocationSubject,
};
use crate::groups::{Group, GroupFacts, MemberFacts};
use crate::members::{
    Away, InRole, Invite, KeyStands, LogMoment, Member, MemberState, WaySet, MOST_AWAY,
};
use crate::ops::{NameOf, Names, Op, PolicyScope, Which, Wipe};
use crate::order::{standing_of, who_wins, whom_it_is_about, Wins, A_DAY, BARRED_AFTER_A_STOP};
use crate::passkeys::PasskeyKey;
use crate::past::Reach;
use crate::roles::{is_admin_class, needs_scope};
use crate::settle::settle;
use crate::state::{
    Delegation, EntitlementFacts, Life, PendingOpen, RefusedKey, TeamState, MAX_DELEGATIONS,
    MAX_PENDING_ESCROW_OPENS,
};
use crate::waiting::{WaitEnd, Waiting, When};

/// The fields of an entry that the chain and the state read: its place in the chain and its hash.
///
/// Every change uses the leader's stamp and not the time that the signer gave (`at`). `admit` compares the two
/// (`MAX_AHEAD`).
///
/// Implements planning/architecture.md section 5.9 (the chain fields `v`, `account`, `seq`, `prev`).
///
/// Caller: `Admitted`, `Link`, `admit.rs` (made from a `RawEntry`).
#[derive(Clone, Debug)]
pub(crate) struct EntryMeta {
    /// The account the entry belongs to.
    pub(crate) account: AccountId,
    /// The position the entry claims.
    pub(crate) seq: ChainSeq,
    /// The hash of the entry before it.
    pub(crate) prev: Hash48,
    /// The hash of the entry.
    pub(crate) hash: Hash48,
    /// The restore epoch the entry was written in.
    pub(crate) epoch: RestoreEpoch,
    /// The time that the signer gave. The past of the log keeps it beside the leader's stamp.
    pub(crate) at: Stamp,
    /// The hash of the order in it. It is `hash`, unless the entry carries an order that was signed before.
    pub(crate) order: Hash48,
}

/// Who acted, as `admit` resolved it.
///
/// Implements planning/architecture.md section 5.9 (`signer`: a device, a delegate key or the payments
/// key) and section 7.5 (the ways back in).
///
/// Caller: `Admitted`, `admit.rs`, `Waiting::by`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    /// A device of a member (for a `genesis` and a `member_join` the device is the new one).
    Device {
        /// The device that signed.
        device: DeviceId,
        /// Its member.
        member: MemberId,
    },
    /// A member who has no device any more, with one of his ways back in.
    Recovery {
        /// The member.
        member: MemberId,
        /// The way.
        way: Way,
    },
    /// A delegate key.
    Delegate(SignerId),
    /// The payments service's key.
    Payments,
}

impl Actor {
    /// The member behind the signer; `None` for a key that belongs to a service.
    pub fn member(&self) -> Option<MemberId> {
        match self {
            Actor::Device { member, .. } | Actor::Recovery { member, .. } => Some(*member),
            Actor::Delegate(_) | Actor::Payments => None,
        }
    }
}

/// The chain machinery's view of an entry: the leader's stamp stands in for `at` (planning/
/// architecture.md section 2.4 "Time is the leader's stamp"), so a device whose clock runs behind
/// another's does not make the chain's stamp rule refuse an entry. The signatures were checked by
/// `verify_signatures`, so the copy is intact.
///
/// Implements planning/architecture.md section 5.9 (hash-chained) and section 2.4.
///
/// Caller: `admit.rs` (the chain check), `apply` (the tip moves with it).
pub(crate) struct Link<'a> {
    /// The entry's chain fields.
    pub(crate) meta: &'a EntryMeta,
    /// The leader's stamp.
    pub(crate) stamp: Stamp,
}

impl ChainEntry for Link<'_> {
    fn chain(&self) -> ChainId {
        ChainId::team_log(self.meta.account)
    }

    fn seq(&self) -> ChainSeq {
        self.meta.seq
    }

    fn prev(&self) -> Hash48 {
        self.meta.prev
    }

    fn hash(&self) -> Hash48 {
        self.meta.hash
    }

    fn at(&self) -> Stamp {
        self.stamp
    }

    fn epoch(&self) -> RestoreEpoch {
        self.meta.epoch
    }

    fn is_intact(&self) -> bool {
        true
    }
}

/// An entry the permission check admitted: the witness `apply` takes. Only `admit` makes one (the
/// constructor is crate-private; there is no `Clone`, `Default` or `From`), and it records the entry's
/// place in the chain, the leader's stamp it was admitted at, who acted, the members whose devices
/// cosigned and were counted, and the op itself.
///
/// Implements planning/architecture.md section 5.9 ("The server enforces only what was signed") and
/// the brief's `Admitted` witness.
///
/// Caller: `admit::admit` (makes it), `apply` (consumes it), `replay::replay`.
#[derive(Debug)]
pub struct Admitted {
    meta: EntryMeta,
    stamp: Stamp,
    actor: Actor,
    cosigners: Vec<MemberId>,
    op: Op,
    names: Option<Names>,
    /// Everybody whose signature beside the signer's counted.
    helpers: Vec<CosignedBy>,
    seen: Seen,
    when: When,
    gives: Gives,
    bars: Bars,
}

/// Whether a stop bars the ways back in that had signed the order which it ends
/// ([`crate::order::BARRED_AFTER_A_STOP`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bars {
    /// All of them: whoever stopped it stands higher than they do.
    TheWays,
    /// It ends that one order, or it is no stop.
    NoWay,
}

/// Whether the signer used a passkey of his list for the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    /// He did.
    ByThePerson,
    /// The entry has only the signature of a device. A program can make one.
    ByNobody,
}

impl Admitted {
    /// Makes the witness. Only `admit` (and the tests of this crate) call it.
    pub(crate) fn new(
        meta: EntryMeta,
        stamp: Stamp,
        actor: Actor,
        cosigners: Vec<MemberId>,
        op: Op,
        names: Option<Names>,
    ) -> Admitted {
        Admitted {
            meta,
            stamp,
            actor,
            cosigners,
            op,
            names,
            helpers: Vec::new(),
            seen: Seen::ByNobody,
            when: When::AtOnce,
            gives: Gives::Gives,
            bars: Bars::NoWay,
        }
    }

    /// The same entry, signed along by these, and counting from `when` on. `gives` is what the order does by its words.
    pub(crate) fn counting(
        self,
        when: When,
        gives: Gives,
        helpers: Vec<CosignedBy>,
        seen: Seen,
    ) -> Admitted {
        Admitted {
            helpers,
            seen,
            when,
            gives,
            ..self
        }
    }

    /// The same entry; when it is a stop, `bars` says what else it does.
    pub(crate) fn barring(self, bars: Bars) -> Admitted {
        Admitted { bars, ..self }
    }

    /// An order whose wait is over, as if its entry came now.
    pub(crate) fn that_waited(
        waiting: &Waiting,
        account: AccountId,
        cosigners: Vec<MemberId>,
    ) -> Admitted {
        let meta = EntryMeta {
            account,
            seq: waiting.place.seq,
            prev: waiting.place.hash,
            hash: waiting.place.hash,
            epoch: waiting.place.restores,
            at: waiting.asked_at,
            // Its row stands there since the entry.
            order: waiting.place.hash,
        };
        let order = waiting.order.clone();
        let names = waiting.names.clone();
        let stamp = waiting.counts_from;
        Admitted::new(meta, stamp, waiting.by, cosigners, order, names)
    }

    fn place(&self) -> Place {
        Place {
            seq: self.meta.seq,
            hash: self.meta.hash,
            restores: self.meta.epoch,
        }
    }

    /// When the order counts. A program shows it before anybody sends the entry: "this laptop can write
    /// from Friday, 14:00".
    pub fn when(&self) -> When {
        self.when
    }

    /// [`Gives::Takes`] when the order only takes away and counts at once. Such an entry may come with any later time of
    /// its signer ([`crate::MAX_AHEAD`]), and a device may sign it behind an end of the log that is older than ten minutes.
    ///
    /// Example: the servers have lost the time at eleven, so the newest end of the log is from eleven too. At three Anna
    /// stops a thief's phone. A role for Bob has to wait until the servers know the time again.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: the client, before it sends an entry that it has signed behind an old end.
    pub fn gives(&self) -> Gives {
        match self.when {
            When::AtOnce => self.gives,
            When::From(_) => Gives::Gives,
        }
    }

    /// The members whose signatures beside the first signer's counted.
    pub(crate) fn counted(&self) -> &[MemberId] {
        &self.cosigners
    }

    /// Who gave the order.
    pub(crate) fn actor(&self) -> Actor {
        self.actor
    }

    /// The op of the entry; when the entry carries an order, the one of that order.
    pub fn op(&self) -> &Op {
        &self.op
    }

    /// The position of the entry.
    pub fn seq(&self) -> ChainSeq {
        self.meta.seq
    }

    /// The hash of the entry.
    pub fn hash(&self) -> Hash48 {
        self.meta.hash
    }

    /// The leader's stamp the entry was admitted at.
    pub fn stamp(&self) -> Stamp {
        self.stamp
    }
}

/// What one op changed.
#[derive(Default)]
pub(crate) struct Out {
    pub(crate) registry: Vec<RegistryDelta>,
    pub(crate) credentials_invalidated: bool,
    pub(crate) persons: Vec<PersonNotice>,
    /// The member one of whose ways back in ended with it.
    pub(crate) new_ways: Option<MemberId>,
}

impl Out {
    /// A change that invalidates no credential.
    fn rows(registry: Vec<RegistryDelta>) -> Option<Out> {
        Some(Out {
            registry,
            ..Out::default()
        })
    }

    /// A change that also tells a person's devices what happened to the person.
    fn rows_and_person(registry: Vec<RegistryDelta>, notice: PersonNotice) -> Option<Out> {
        Some(Out {
            registry,
            persons: vec![notice],
            ..Out::default()
        })
    }
}

/// Which entry a change belongs to, and from when on it counts. For an order that waited the three differ:
/// entry 10 asked for it, it counts from Friday, and the next entry of the log is number 41.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    /// The time from which it counts.
    pub(crate) stamp: Stamp,
    /// The entry with the order. The rows name it.
    pub(crate) seq: ChainSeq,
    /// The first place of the log at which it is so.
    pub(crate) place: ChainSeq,
}

/// Applies an admitted entry to the state, once, in order.
///
/// The entry must be the next one of the state's chain and must carry exactly the restore epoch the
/// chain stands in (checked again here: an `Admitted` made against another state is not applied; only
/// `TeamState::raise_floor`, a verified restore record, moves the epoch: X-DELTA-W1S47A-3). On success
/// the state holds the op's change and the chain's head and stamp have moved to the entry; the effects
/// list the registry changes (in the order to apply them) and the `log_appended` notice. Otherwise the
/// state is untouched and the effects are empty with `applied == false`.
///
/// Implements planning/architecture.md section 5.9 ("the metadata group applies each entry once, as
/// it arrives, into the registry's tables"; "Notices come from the metadata group"), section 5.11 (a
/// policy change invalidates older credentials) and section 12 E1 (the pure function the metadata
/// group and every device run).
///
/// Caller: the registry glue (TEAMLOG-APPLY, inside `MetaDb::apply`), `replay::replay`, the tests.
pub fn apply(state: &mut TeamState, a: Admitted) -> Effects {
    let link = Link {
        meta: &a.meta,
        stamp: a.stamp,
    };
    // An entry carries exactly the restore epoch the chain stands in: the chain's epoch is moved by an
    // announced restore only, never by an entry (`Tip::advance` would take the entry's epoch).
    if a.meta.epoch != state.tip.epoch() {
        return Effects::not_applied();
    }
    // The chain moves with the entry, or the entry is not applied. The new tip is computed first so
    // that nothing can fail after the op changed the state.
    let mut next_tip = state.tip.clone();
    match next_tip.advance(&link) {
        Ok(ChainAdmitted::Appended { .. }) => {}
        Ok(ChainAdmitted::AlreadyHeld { .. }) | Err(_) => return Effects::not_applied(),
    }
    // The first entry of a log is its genesis, and a genesis is nothing but the first entry.
    if state.is_empty() != matches!(a.op, Op::Genesis { .. }) {
        return Effects::not_applied();
    }
    // Orders whose time came before this entry count before it.
    let settled = settle(state, a.stamp);
    if matches!(state.life, Life::Deleted { .. }) {
        return settled.and_then(Effects::not_applied());
    }
    let mark = Mark {
        stamp: a.stamp,
        seq: a.meta.seq,
        place: a.meta.seq,
    };
    let before = state.reaches_of(&a.op, &a.actor, a.stamp);
    let audience = audience_of(state, &a.op);
    let mut whom = about(state, &a.op);
    let waited = state.waiting.clone();
    let out = match a.when {
        When::AtOnce => apply_op(state, &a, mark),
        When::From(from) => begin_to_wait(state, &a, from, mark),
    };
    match out {
        Some(out) => {
            state.tip = next_tip;
            note_losses(state, &a.op, &before, &out, mark);
            state
                .past
                .note(a.meta.seq, a.stamp, a.meta.at, &out.registry, &state.groups);
            // An order that this entry has ended was about somebody too.
            whom.extend(about_the_ended(state, &waited));
            state
                .last_day
                .note_entry(a.place(), a.stamp, a.meta.order, whom);
            settled.and_then(effects_of(&a.op, audience, out))
        }
        None => settled.and_then(Effects::not_applied()),
    }
}

/// Notes what was lost: `before` was taken before the op, and the state is the one after it.
pub(crate) fn note_losses(state: &mut TeamState, op: &Op, before: &[Reach], out: &Out, mark: Mark) {
    for reach in before {
        let after = state.reach_again(op, reach, mark.stamp);
        state.past.note_loss(mark.place, mark.stamp, reach, &after);
    }
    if let Some(member) = out.new_ways {
        let reach = state.reach_of_member(&member, mark.stamp);
        state
            .past
            .note_new_ways(mark.place, mark.stamp, member, &reach);
    }
}

/// Whom the notice of an entry goes to. `state` is the one before it. Whoever heard that the account ends hears also
/// that somebody has stopped it.
fn audience_of(state: &TeamState, op: &Op) -> Audience {
    if let Op::Stop { entry } = op {
        let stopped = state.waiting.get(&entry.seq);
        let heard = stopped.map(|waiting| subject_of(&waiting.order).1);
        if heard == Some(Audience::Everybody) {
            return Audience::Everybody;
        }
    }
    subject_of(op).1
}

pub(crate) fn effects_of(op: &Op, audience: Audience, out: Out) -> Effects {
    let (subject, _) = subject_of(op);
    Effects {
        registry: out.registry,
        notices: vec![Notice {
            op: op.name(),
            subject,
            audience,
        }],
        credentials_invalidated: out.credentials_invalidated,
        applied: true,
        persons: out.persons,
    }
}

/// Takes an order into the log that does not count yet. What already holds of it holds at once: a device that
/// shall delete its files is out, a passkey that is no longer in the list is gone, and a new laptop is shown
/// as one that waits.
fn begin_to_wait(state: &mut TeamState, a: &Admitted, from: Stamp, mark: Mark) -> Option<Out> {
    let mut out = match &a.op {
        Op::DeviceAdd { .. } | Op::EscrowOpen { .. } => apply_op(state, a, mark)?,
        Op::DeviceRemove { which, .. } => device_remove(state, which, Wipe::Keep, &a.actor, mark)?,
        Op::PasskeysSet { member, passkeys } => {
            let mut out = Out::default();
            end_older_list(state, member, mark, &mut out.registry);
            let found = state.members.get_mut(member)?;
            note_missed_passkey(found, passkeys, a.seen, mark);
            let kept = found.passkeys.clone().into_iter();
            found.passkeys = kept
                .filter(|(id, key)| passkeys.get(id) == Some(key))
                .collect();
            found.log_seq = mark.seq;
            out.registry.push(RegistryDelta::Member(found.clone()));
            out
        }
        Op::RecoverySet { member, .. } => {
            let mut out = Out::default();
            end_older_sets(state, member, mark, &mut out.registry);
            out
        }
        _ => Out::default(),
    };
    let waiting = Waiting {
        place: a.place(),
        order: a.op.clone(),
        by: a.actor,
        helpers: a.helpers.clone(),
        asked_at: a.stamp,
        counts_from: from,
        names: a.names.clone(),
    };
    state.past.note_waiting(&waiting);
    state.waiting.insert(mark.seq, waiting.clone());
    out.registry.push(RegistryDelta::Waiting(waiting));
    Some(out)
}

/// The entries whose orders wait and fit.
fn waits(state: &TeamState, fits: impl Fn(&Waiting) -> bool) -> Vec<ChainSeq> {
    let all = state.waiting.values().filter(|waiting| fits(waiting));
    all.map(|waiting| waiting.place.seq).collect()
}

/// Ends the wait of an order and leaves what it had shown already as it is.
fn forget_wait(
    state: &mut TeamState,
    asked: ChainSeq,
    how: WaitEnd,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) -> Option<Waiting> {
    let waiting = state.waiting.remove(&asked)?;
    state.past.note_waiting_over(asked, how, mark.place);
    registry.push(RegistryDelta::WaitingOver { seq: asked, how });
    Some(waiting)
}

/// Ends the wait of an order that will never count. A laptop that waited is out with it.
fn end_wait(
    state: &mut TeamState,
    asked: ChainSeq,
    how: WaitEnd,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let Some(waiting) = forget_wait(state, asked, how, mark, registry) else {
        return;
    };
    take_back(state, &waiting, mark, registry);
}

/// Takes back what an order showed while it waited, because it will never count: the laptop that waited is out, and
/// the row of an escrow opening is gone.
pub(crate) fn take_back(
    state: &mut TeamState,
    waiting: &Waiting,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    if let Op::DeviceAdd { device, .. } = &waiting.order {
        take_device_out(state, device, Wipe::Keep, mark, registry);
    }
    if let Op::EscrowOpen { .. } = &waiting.order {
        state.pending_opens.remove(&waiting.place.seq);
        registry.push(RegistryDelta::EscrowOpenStopped(waiting.place.seq));
    }
}

/// A new list of passkeys takes the place of one that still waits.
fn end_older_list(
    state: &mut TeamState,
    of: &MemberId,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let older = waits(
        state,
        |waiting| matches!(&waiting.order, Op::PasskeysSet { member, .. } if member == of),
    );
    for asked in older {
        end_wait(state, asked, WaitEnd::Replaced, mark, registry);
    }
}

/// A new set of ways takes the place of one that still waits. `admit` lets it in only when nobody higher
/// asked for that one.
fn end_older_sets(
    state: &mut TeamState,
    of: &MemberId,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let older = waits(
        state,
        |waiting| matches!(&waiting.order, Op::RecoverySet { member, .. } if member == of),
    );
    for asked in older {
        end_wait(state, asked, WaitEnd::Replaced, mark, registry);
    }
}

/// Takes one device out, with everything that it had begun alone. The key of the person is due from then on.
pub(crate) fn take_device_out(
    state: &mut TeamState,
    id: &DeviceId,
    wipe: Wipe,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let Some(found) = state.devices.get_mut(id) else {
        return;
    };
    if found.state == DeviceState::Revoked {
        return;
    }
    // A laptop whose order ends at the last second of its wait never was active, so nobody sealed anything to it.
    let had_the_key = found.state == DeviceState::Active;
    let member = found.member;
    found.state = DeviceState::Revoked;
    found.revoked_at = Some(mark.stamp);
    found.out_from = Some(mark.place);
    found.log_seq = mark.seq;
    registry.push(RegistryDelta::Device(found.clone()));
    registry.push(RegistryDelta::Revocation {
        subject: RevocationSubject::Device(*id),
        at: mark.stamp,
        reason: RevocationReason::DeviceRemoved,
        wipe,
    });
    if had_the_key {
        key_is_due(state, &member, mark, registry);
    }
    end_waits_of(state, id, mark, registry);
}

/// A passkey that goes from the list without the yes of a passkey is missed for a day.
///
/// Example: a program on Anna's laptop sends an empty list, and a second later it wants to let a device in.
/// Without this time nobody would ask for her finger, because she has no passkey any more.
fn note_missed_passkey(
    member: &mut Member,
    next: &BTreeMap<PasskeyId, PasskeyKey>,
    seen: Seen,
    mark: Mark,
) {
    let goes = member
        .passkeys
        .iter()
        .any(|(id, key)| next.get(id) != Some(key));
    match seen {
        Seen::ByNobody if goes => member.passkey_missed_until = mark.stamp.checked_add(A_DAY),
        Seen::ByNobody | Seen::ByThePerson => {}
    }
}

/// Ends what this device had begun alone, and its own wait.
fn end_waits_of(
    state: &mut TeamState,
    id: &DeviceId,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let its_own = waits(state, |waiting| {
        let began = matches!(waiting.by, Actor::Device { device, .. } if device == *id);
        let for_it = matches!(&waiting.order, Op::DeviceAdd { device, .. } if device == id);
        (began && waiting.began_alone()) || for_it
    });
    for asked in its_own {
        end_wait(state, asked, WaitEnd::DeviceOut, mark, registry);
    }
}

/// From now on nobody seals anything to the key of this member, until a device of his has made the next one.
fn key_is_due(
    state: &mut TeamState,
    member: &MemberId,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let Some(found) = state.members.get_mut(member) else {
        return;
    };
    if found.keys.is_none() || found.key_stands != KeyStands::InUse {
        return;
    }
    found.key_stands = KeyStands::Due { since: mark.place };
    found.log_seq = mark.seq;
    registry.push(RegistryDelta::Member(found.clone()));
}

/// Stores the facts of a group and gives the delta of the row that holds them. `None`: the group is not
/// in the state (nothing was changed).
fn group_facts_out(
    state: &mut TeamState,
    group: &GroupId,
    facts: GroupFacts,
    seq: ChainSeq,
) -> Option<Out> {
    if !state.groups.set_facts(group, facts, seq) {
        return None;
    }
    Out::rows(vec![RegistryDelta::GroupFacts {
        group: *group,
        kind: facts.kind,
        state: facts.state,
        ends: facts.end_to_show(),
        log_seq: seq,
    }])
}

/// The change of one op. `None`: the op does not fit the state (nothing was changed).
pub(crate) fn apply_op(state: &mut TeamState, a: &Admitted, mark: Mark) -> Option<Out> {
    let seq = mark.seq;
    let stamp = mark.stamp;
    match &a.op {
        Op::Genesis {
            owner,
            device,
            member_keys,
            device_keys,
            random: _,
            policy,
            names_key,
        } => {
            // planning/architecture.md section 5.9: `genesis`, the first owner device; seq 0, prev
            // zero, account empty (`apply` checked it); pins `genesis_hash`.
            state.policy = policy.clone();
            state.install_genesis(
                *owner,
                *device,
                member_keys,
                device_keys,
                *names_key,
                a.meta.hash,
                stamp,
            );
            let member = state.members.get(owner)?.clone();
            let device_row = state.devices.get(device)?.clone();
            Out::rows(vec![
                RegistryDelta::AccountGenesis {
                    genesis_hash: a.meta.hash,
                },
                RegistryDelta::AccountPolicy {
                    policy: state.policy.clone(),
                    epoch: state.policy_epoch,
                },
                RegistryDelta::Member(member),
                RegistryDelta::Device(device_row),
            ])
        }
        Op::DeviceAdd {
            member,
            device,
            keys,
            note: _,
        } => {
            // `device_add`: `admit` has worked out who lets it in and how long it waits.
            if !state.members.contains_key(member) {
                return None;
            }
            let enrolled_by = match a.actor {
                Actor::Device { member: signer, .. } if signer == *member => EnrolledBy::OwnDevice,
                Actor::Device { .. } => EnrolledBy::Quorum,
                Actor::Recovery { way, .. } => EnrolledBy::Recovery(way),
                Actor::Delegate(_) | Actor::Payments => return None,
            };
            let mut registry = Vec::new();
            let mut label = a.names.clone();
            if let Some(there) = state.devices.get(device) {
                // Somebody who stands higher says yes to a device that waits: it waits less or not at all.
                let waits_with_these_keys = there.member == *member
                    && there.keys == *keys
                    && !there.state.is_active_at(stamp)
                    && there.state != DeviceState::Revoked;
                if !waits_with_these_keys {
                    return None;
                }
                label = label.or_else(|| there.label.clone());
                let older = waits(
                    state,
                    |waiting| matches!(&waiting.order, Op::DeviceAdd { device: id, .. } if id == device),
                );
                for asked in older {
                    forget_wait(state, asked, WaitEnd::Replaced, mark, &mut registry);
                }
            }
            let (device_state, hold) = match a.when {
                When::AtOnce => (DeviceState::Active, None),
                When::From(hold_until) => (DeviceState::Pending { hold_until }, Some(hold_until)),
            };
            let row = Device {
                id: *device,
                member: *member,
                keys: keys.clone(),
                state: device_state,
                enrolled_by,
                label,
                added_at: stamp,
                revoked_at: None,
                hold,
                out_from: None,
                log_seq: seq,
            };
            state.devices.insert(*device, row.clone());
            registry.push(RegistryDelta::Device(row));
            Out::rows(registry)
        }
        Op::DeviceRemove { which, wipe } => device_remove(state, which, *wipe, &a.actor, mark),
        Op::MemberInvite {
            member,
            kind,
            role,
            invite_hash,
            groups,
            app,
        } => {
            // `member_invite`: creates an Invited member (the secret's hash is in the entry; the
            // pseudonymous id is the inviter's choice).
            if state.members.contains_key(member) {
                return None;
            }
            if groups.iter().any(|group| !state.groups.contains(group)) {
                return None;
            }
            let managed = *kind == MemberKind::Person && state.policy.managed_default.is_managed();
            let row = Member {
                id: *member,
                kind: *kind,
                role: *role,
                admin_scope: None,
                managed,
                state: MemberState::Invited,
                keys: None,
                key_epoch: Epoch::FIRST,
                key_seq: seq,
                key_stands: KeyStands::InUse,
                in_role: InRole::Since(stamp),
                admin_since: InRole::Since(stamp),
                role_from: mark.place,
                passkeys: BTreeMap::new(),
                passkey_missed_until: None,
                recovery: None,
                invite: Some(Invite {
                    hash: *invite_hash,
                    inviter: a.actor.member(),
                }),
                app: app.clone(),
                added_at: stamp,
                removed_at: None,
                out_from: None,
                out_at: None,
                away: Vec::new(),
                locked_at: None,
                log_seq: seq,
            };
            state.members.insert(*member, row.clone());
            let mut registry = vec![RegistryDelta::Member(row)];
            for group in groups {
                state.groups.add_member(group, *member);
                registry.push(RegistryDelta::GroupMember {
                    group: *group,
                    member: *member,
                    present: true,
                });
            }
            Out::rows(registry)
        }
        Op::MemberJoin {
            member,
            device,
            member_keys,
            device_keys,
            ..
        } => {
            // `member_join`: the invitee's device joins; the member becomes Active and the invitation
            // is used up (planning/architecture.md section 5.11).
            let found = state.members.get(member)?;
            if found.state != MemberState::Invited
                || found.invite.is_none()
                || state.devices.contains_key(device)
            {
                return None;
            }
            let found = state.members.get_mut(member)?;
            found.state = MemberState::Active;
            found.keys = Some(member_keys.clone());
            found.key_seq = seq;
            found.invite = None;
            // His time in the role begins with him and not with the invitation.
            found.in_role = InRole::Since(stamp);
            found.admin_since = InRole::Since(stamp);
            found.log_seq = seq;
            let member_row = found.clone();
            let device_row = Device {
                id: *device,
                member: *member,
                keys: device_keys.clone(),
                state: DeviceState::Active,
                enrolled_by: EnrolledBy::Invite,
                label: a.names.clone(),
                added_at: stamp,
                revoked_at: None,
                hold: None,
                out_from: None,
                log_seq: seq,
            };
            state.devices.insert(*device, device_row.clone());
            Out::rows(vec![
                RegistryDelta::Member(member_row),
                RegistryDelta::Device(device_row),
            ])
        }
        Op::MemberRole {
            member,
            role,
            admin_scope,
        } => {
            // `member_role`: the role, and the scope group of a group admin or a helpdesk member. A
            // removed member has no role to change.
            let found = state.members.get_mut(member)?;
            if found.state == MemberState::Removed {
                return None;
            }
            if found.role != *role {
                found.in_role = InRole::Since(stamp);
                found.role_from = mark.place;
                if !(is_admin_class(found.role) && is_admin_class(*role)) {
                    found.admin_since = InRole::Since(stamp);
                }
            }
            found.role = *role;
            found.admin_scope = if needs_scope(*role) {
                *admin_scope
            } else {
                None
            };
            found.log_seq = seq;
            Out::rows(vec![RegistryDelta::Member(found.clone())])
        }
        Op::MemberSuspend { member } => {
            // `member_suspend`: only an Active member can be suspended.
            let found = state.members.get_mut(member)?;
            if found.state != MemberState::Active {
                return None;
            }
            found.state = MemberState::Suspended;
            found.out_from = Some(mark.place);
            found.out_at = Some(stamp);
            found.log_seq = seq;
            Out::rows(vec![RegistryDelta::Member(found.clone())])
        }
        Op::MemberRemove { member } => member_remove(state, member, mark),
        Op::MemberManaged { member, managed } => {
            // `member_managed`: a removed member has nothing to manage.
            let found = state.members.get_mut(member)?;
            if found.state == MemberState::Removed {
                return None;
            }
            found.managed = *managed;
            found.log_seq = seq;
            Out::rows(vec![RegistryDelta::Member(found.clone())])
        }
        Op::GroupCreate { group, parent } => {
            // `group_create`: the entry signs the hash of the name.
            if state.groups.contains(group) {
                return None;
            }
            if let Some(parent) = parent {
                if !state.groups.contains(parent) {
                    return None;
                }
            }
            let row = Group {
                id: *group,
                parent: *parent,
                name: a.names.clone(),
                log_seq: seq,
            };
            state.groups.insert(row.clone());
            Out::rows(vec![RegistryDelta::Group(row)])
        }
        Op::GroupMember {
            group,
            member,
            present,
        } => {
            // `group_member`: a removed member joins no group.
            let found = state.members.get(member)?;
            if !state.groups.contains(group) || (*present && found.state == MemberState::Removed) {
                return None;
            }
            if *present {
                state.groups.add_member(group, *member);
            } else {
                state.groups.remove_member(group, member);
            }
            Out::rows_and_person(
                vec![RegistryDelta::GroupMember {
                    group: *group,
                    member: *member,
                    present: *present,
                }],
                PersonNotice {
                    op: a.op.name(),
                    group: *group,
                    member: *member,
                    change: if *present {
                        PersonChange::Added
                    } else {
                        PersonChange::Removed
                    },
                },
            )
        }
        Op::GroupMove { group, new_parent } => {
            // `group_move`: the group never becomes its own ancestor, and a top-level group never moves.
            let found = state.groups.get(group)?;
            if found.parent.is_none()
                || !state.groups.contains(new_parent)
                || state.groups.is_in_subtree(new_parent, group)
            {
                return None;
            }
            state.groups.set_parent(group, Some(*new_parent), seq);
            let row = state.groups.get(group)?.clone();
            Out::rows(vec![RegistryDelta::Group(row)])
        }
        Op::GroupKind { group, kind } => {
            // `group_kind`: a project with an end day keeps its kind. Otherwise the day would be gone.
            let mut facts = state.groups.facts_of(group);
            if facts.kind != *kind && facts.end_to_show().is_some() {
                return None;
            }
            facts.kind = *kind;
            group_facts_out(state, group, facts, seq)
        }
        Op::GroupRename { group } => {
            // `group_rename`: the entry signs the hash of the new name.
            if !state.groups.set_name(group, a.names.clone(), seq) {
                return None;
            }
            let row = state.groups.get(group)?.clone();
            Out::rows(vec![RegistryDelta::Group(row)])
        }
        // `rename`: the entry signs the hash of the new name.
        Op::Rename { who } => match who {
            // The state has no names of members. Whoever shows one reads the newest entry about him.
            NameOf::Member { .. } => Out::rows(Vec::new()),
            NameOf::Device { device } => {
                let name = a.names.clone()?;
                let found = state.devices.get_mut(device)?;
                // `log_seq` stays: it says which entry let the device in, and what a new name does not change goes by it.
                found.label = Some(name.clone());
                Out::rows(vec![RegistryDelta::DeviceName {
                    device: *device,
                    name,
                }])
            }
        },
        Op::GroupState {
            group,
            state: to,
            ends,
        } => {
            // `group_state`: archives or restores, and sets the end of a project.
            let facts = GroupFacts::new(state.groups.kind_of(group), *to, *ends);
            group_facts_out(state, group, facts, seq)
        }
        Op::GroupRole {
            group,
            member,
            role,
            ends,
        } => {
            // `group_role`: the role and the end of a direct membership.
            let facts = MemberFacts::new(*role, *ends);
            if !state.groups.set_member_facts(group, member, facts) {
                return None;
            }
            Out::rows_and_person(
                vec![RegistryDelta::GroupRole {
                    group: *group,
                    member: *member,
                    role: *role,
                    ends: *ends,
                }],
                PersonNotice {
                    op: a.op.name(),
                    group: *group,
                    member: *member,
                    change: PersonChange::RoleChanged(*role),
                },
            )
        }
        Op::PolicySet { scope, patch } => policy_set(state, scope, patch, mark),
        Op::EscrowSet {
            escrow_pub,
            holders,
        } => {
            // `escrow_set`: the escrow public key and the holder set.
            state.escrow_pub = Some(escrow_pub.clone());
            state.escrow_holders = holders.clone();
            Out::rows(vec![RegistryDelta::AccountEscrow {
                escrow_pub: escrow_pub.clone(),
                holders: holders.iter().copied().collect(),
            }])
        }
        Op::AuditKeySet { audit_pub } => {
            // `audit_key_set`.
            state.audit_pub = Some(audit_pub.clone());
            Out::rows(vec![RegistryDelta::AccountAudit {
                audit_pub: audit_pub.clone(),
            }])
        }
        Op::AdminQuorumSet { quorum } => {
            // `admin_quorum_set`: a change of the account's policy, so the epoch moves with it.
            let mut after = state.policy.clone();
            after.admin_quorum = *quorum;
            let epoch = match next_epoch(state.policy_epoch, &state.policy, &after) {
                Ok(epoch) => epoch,
                Err(_) => return None,
            };
            let moved = epoch != state.policy_epoch;
            state.policy = after;
            state.policy_epoch = epoch;
            Some(Out {
                registry: vec![RegistryDelta::AccountPolicy {
                    policy: state.policy.clone(),
                    epoch,
                }],
                credentials_invalidated: moved,
                ..Out::default()
            })
        }
        Op::EscrowOpen { member, reason } => {
            // `escrow_open`: records when the wait ends (the wait itself is lane S17f's): the policy's
            // `escrow_open_wait` for a member who is still a member, none for one already removed. A group of
            // his can ask for a longer one.
            let found = state.members.get(member)?;
            let ready_at = match found.state {
                MemberState::Removed => None,
                MemberState::Active | MemberState::Suspended => {
                    let wait = state.policy_for(member, stamp).escrow_open_wait;
                    Some(stamp.checked_add(wait)?)
                }
                MemberState::Invited | MemberState::Pending => return None,
            };
            if state.pending_opens.len() >= MAX_PENDING_ESCROW_OPENS {
                return None;
            }
            let mut signers = a.cosigners.clone();
            if let Some(signer) = a.actor.member() {
                signers.push(signer);
            }
            signers.sort();
            signers.dedup();
            let open = PendingOpen {
                seq,
                member: *member,
                reason: *reason,
                requested_at: stamp,
                ready_at,
                signers,
            };
            state.pending_opens.insert(seq, open.clone());
            Out::rows(vec![RegistryDelta::EscrowOpen(open)])
        }
        Op::Delegate { key, ops, expires } => {
            // `delegate`: names a key and the exact ops; an empty set revokes.
            let granted_by = a.actor.member()?;
            let id = key.id();
            if ops.is_empty() {
                state.delegations.remove(&id)?;
                return Out::rows(vec![RegistryDelta::Delegation {
                    key: id,
                    delegation: None,
                }]);
            }
            if !state.delegations.contains_key(&id) && state.delegations.len() >= MAX_DELEGATIONS {
                return None;
            }
            let row = Delegation {
                key: key.clone(),
                ops: ops.clone(),
                expires: *expires,
                granted_by,
                granted_at: stamp,
                log_seq: seq,
            };
            state.delegations.insert(id, row.clone());
            Out::rows(vec![RegistryDelta::Delegation {
                key: id,
                delegation: Some(row),
            }])
        }
        Op::Entitlement {
            version,
            state: entitlement_state,
            quota,
            seats,
        } => {
            // `entitlement`: the payments service's submission; the higher version wins, and the entry
            // changes no member and no role.
            if let Some(current) = &state.entitlement {
                if *version <= current.version {
                    return None;
                }
            }
            let facts = EntitlementFacts {
                version: *version,
                state: *entitlement_state,
                quota: *quota,
                seats: *seats,
                applied_at: stamp,
            };
            state.entitlement = Some(facts.clone());
            Out::rows(vec![RegistryDelta::AccountEntitlement(facts)])
        }
        // `app:<name>/...`: stored and served, never interpreted: no row changes.
        Op::App { .. } => Out::rows(Vec::new()),
        Op::DeviceRefuse { device, key } => {
            // `device_refuse`: whoever stands no higher than this member cannot let the key in any more.
            let row = RefusedKey {
                key: *key,
                device: *device,
                by: a.actor.member()?,
                at: stamp,
                log_seq: seq,
            };
            state.refused_keys.insert((*key, row.by), row.clone());
            Out::rows(vec![RegistryDelta::DeviceRefused(row)])
        }
        Op::MemberRekey { member, keys } => {
            // `member_rekey`: from now on new things are sealed to these keys.
            if state.check_next_member_keys(member, keys).is_err() {
                return None;
            }
            let found = state.members.get_mut(member)?;
            found.keys = Some(keys.keys.clone());
            found.key_epoch = keys.epoch;
            found.key_seq = seq;
            found.key_stands = KeyStands::InUse;
            found.log_seq = seq;
            Out::rows(vec![RegistryDelta::Member(found.clone())])
        }
        Op::GroupRekey { group, keys } => {
            state.set_group_key(group, keys)?;
            Out::rows(vec![RegistryDelta::GroupKey {
                group: *group,
                key: keys.clone(),
                log_seq: seq,
            }])
        }
        Op::PasskeysSet { member, passkeys } => {
            // `passkeys_set`: the whole list.
            let mut registry = Vec::new();
            if !state.members.contains_key(member) {
                return None;
            }
            end_older_list(state, member, mark, &mut registry);
            let found = state.members.get_mut(member)?;
            note_missed_passkey(found, passkeys, a.seen, mark);
            found.passkeys = passkeys.clone();
            found.log_seq = seq;
            registry.push(RegistryDelta::Member(found.clone()));
            Out::rows(registry)
        }
        Op::RecoverySet {
            member,
            number,
            ways,
        } => recovery_set(
            state,
            member,
            WaySet {
                number: *number,
                ways: ways.clone(),
                since: stamp,
                log_seq: seq,
                barred: BTreeMap::new(),
            },
            mark,
        ),
        Op::Stop { entry } => {
            // `stop`: ends an order before it counts.
            let stopped = state.waiting.get(&entry.seq)?.clone();
            if stopped.place != *entry {
                return None;
            }
            let mut registry = Vec::new();
            end_wait(state, entry.seq, WaitEnd::Stopped, mark, &mut registry);
            match a.bars {
                Bars::TheWays => bar_the_ways(state, &stopped, &a.actor, mark, &mut registry),
                Bars::NoWay => {}
            }
            Out::rows(registry)
        }
        Op::AccountDelete => {
            // `account_delete`: the 14 days are over, and nobody called it off.
            state.life = Life::Deleted {
                by: a.place(),
                at: stamp,
            };
            Out::rows(vec![RegistryDelta::AccountDeleted {
                by: a.place(),
                at: stamp,
            }])
        }
        Op::MemberResume { member } => member_resume(state, member, mark),
        // `admit` has taken the order out of it.
        Op::OrderCarry { .. } => None,
    }
}

/// `member_resume`: he is in again with the devices that he had. The time in which he was out stays in his row, because
/// what his devices signed in it counts for nobody.
///
/// Three kinds of orders that wait end with it, and whoever began one of them begins it again:
///
/// - Those about him. While he was out he could stop none of them, and their time ran. Example: a thief brings in a laptop
///   with Anna's paper, and an hour later the helpdesk suspends her. With 47 of the 48 hours gone she would come back to a
///   laptop that is in before she sees the notice.
/// - Those that he alone had begun. Example: a program on Bob's laptop makes a stranger an admin, and that waits for a day.
///   Carl sees it after an hour and suspends Bob, clears up the laptop, and brings him back at noon. In the night the
///   stranger would be an admin.
/// - An older order that brings him back. Otherwise it would end the next suspension.
fn member_resume(state: &mut TeamState, member: &MemberId, mark: Mark) -> Option<Out> {
    let found = state.members.get_mut(member)?;
    if found.state != MemberState::Suspended || found.away.len() >= MOST_AWAY {
        return None;
    }
    let from = LogMoment {
        place: found.out_from?,
        at: found.out_at?,
    };
    let to = LogMoment {
        place: mark.place,
        at: mark.stamp,
    };
    found.out_from = None;
    found.out_at = None;
    found.away.push(Away { from, to });
    found.state = MemberState::Active;
    if is_admin_class(found.role) {
        found.in_role = InRole::Since(mark.stamp);
        found.admin_since = InRole::Since(mark.stamp);
    }
    found.log_seq = mark.seq;
    let mut registry = vec![RegistryDelta::Member(found.clone())];
    let of_before = waits(state, |waiting| {
        let he_could_not_stop = matches!(&waiting.order,
            Op::DeviceAdd { member: about, .. }
            | Op::PasskeysSet { member: about, .. }
            | Op::RecoverySet { member: about, .. }
            | Op::MemberRole { member: about, .. }
            | Op::MemberSuspend { member: about }
            | Op::MemberRemove { member: about }
            | Op::EscrowOpen { member: about, .. } if about == member);
        let he_began_it = waiting.by.member() == Some(*member) && waiting.began_alone();
        he_could_not_stop || he_began_it
    });
    for asked in of_before {
        end_wait(
            state,
            asked,
            WaitEnd::NotAllowedAnyMore,
            mark,
            &mut registry,
        );
    }
    end_older_resumes(state, member, WaitEnd::Replaced, mark, &mut registry);
    Out::rows(registry)
}

fn end_older_resumes(
    state: &mut TeamState,
    of: &MemberId,
    how: WaitEnd,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let older = waits(
        state,
        |waiting| matches!(&waiting.order, Op::MemberResume { member } if member == of),
    );
    for asked in older {
        end_wait(state, asked, how, mark, registry);
    }
}

/// Somebody who stands higher has stopped what a way back in had begun, alone or beside a device. Everything else that
/// this way has waiting ends too, and until [`BARRED_AFTER_A_STOP`] is over it signs no order but `stop`.
///
/// A new set of ways that the person made with her phone and this very paper ends with the rest. The thief may have both,
/// so nobody can tell her order from his. She makes the set again, and somebody above signs it along.
///
/// `admit` has made sure that he stands higher ([`Bars::TheWays`]).
fn bar_the_ways(
    state: &mut TeamState,
    stopped: &Waiting,
    by: &Actor,
    mark: Mark,
    registry: &mut Vec<RegistryDelta>,
) {
    let Some(member) = whom_it_is_about(state, &stopped.order) else {
        return;
    };
    let ways = stopped.ways();
    let Some(mine) = standing_of(by, &member) else {
        return;
    };
    if ways.is_empty() {
        return;
    }
    let until = mark.stamp.checked_add(BARRED_AFTER_A_STOP);
    let until = until.unwrap_or(Stamp::from_secs(u64::MAX));
    if let Some(found) = state.members.get_mut(&member) {
        if let Some(set) = &mut found.recovery {
            let there = ways.iter().filter(|way| set.ways.contains_key(*way));
            let there: Vec<Way> = there.copied().collect();
            set.barred.extend(there.into_iter().map(|way| (way, until)));
            found.log_seq = mark.seq;
            registry.push(RegistryDelta::Member(found.clone()));
        }
    }
    let of_these_ways = waits(state, |waiting| {
        whom_it_is_about(state, &waiting.order) == Some(member)
            && !waiting.ways().is_disjoint(&ways)
            && who_wins(mine, waiting.standing()) == Wins::First
    });
    for asked in of_these_ways {
        end_wait(state, asked, WaitEnd::Stopped, mark, registry);
    }
}

/// `recovery_set`: the set counts from now on, wraps and all, in the place of the one before. What a way had begun
/// that is not in it any more ends: whoever has the old paper is out with it. A way that stays goes on.
fn recovery_set(
    state: &mut TeamState,
    member: &MemberId,
    mut set: WaySet,
    mark: Mark,
) -> Option<Out> {
    let found = state.members.get_mut(member)?;
    let before = found.recovery.iter().flat_map(|set| &set.ways);
    let gone: Vec<Way> = before
        .filter(|(way, keys)| set.ways.get(*way) != Some(*keys))
        .map(|(way, _)| *way)
        .collect();
    // A stop from above holds for the key of the way. Whoever made the new set does not take it back.
    let barred = found.recovery.iter().flat_map(|set| &set.barred);
    let stays = barred.filter(|(way, _)| !gone.contains(way));
    set.barred = stays.map(|(way, until)| (*way, *until)).collect();
    let signs = set.ways.iter().map(|(way, keys)| (*way, keys.sign.clone()));
    let ways = signs.collect();
    found.recovery = Some(set);
    found.log_seq = mark.seq;
    let mut registry = vec![
        RegistryDelta::Member(found.clone()),
        RegistryDelta::RecoveryWays {
            member: *member,
            ways,
        },
    ];
    // Whoever has the old paper may have opened the key of the person with it. A second way beside the paper takes
    // nothing from anybody.
    let is_a_loss = !gone.is_empty();
    if is_a_loss {
        key_is_due(state, member, mark, &mut registry);
    }
    let of_old_ways = waits(state, |waiting| {
        matches!(waiting.by, Actor::Recovery { member: whose, way }
            if whose == *member && gone.contains(&way))
    });
    for asked in of_old_ways {
        end_wait(
            state,
            asked,
            WaitEnd::NotAllowedAnyMore,
            mark,
            &mut registry,
        );
    }
    end_older_sets(state, member, mark, &mut registry);
    Some(Out {
        registry,
        new_ways: is_a_loss.then_some(*member),
        ..Out::default()
    })
}

/// `device_remove`: the devices are out at once, and each of them has a row and a revocation of its own.
fn device_remove(
    state: &mut TeamState,
    which: &Which,
    wipe: Wipe,
    by: &Actor,
    mark: Mark,
) -> Option<Out> {
    let hit = state.devices_hit_by(which, by, mark.stamp);
    if hit.is_empty() {
        return None;
    }
    let mut registry = Vec::with_capacity(hit.len().saturating_mul(2).saturating_add(1));
    match which {
        Which::One { .. } => {}
        Which::AllBut { member, .. } | Which::All { member } => {
            let found = state.members.get_mut(member)?;
            found.locked_at = Some(mark.stamp);
            found.log_seq = mark.seq;
            registry.push(RegistryDelta::Member(found.clone()));
        }
    }
    for id in &hit {
        take_device_out(state, id, wipe, mark, &mut registry);
    }
    Out::rows(registry)
}

/// `member_remove`: the member is removed, every device of it is revoked, it leaves every group, and
/// its open invitation and its ways back in go. The rows come out in this order: the member, each device (in the order of
/// the ids), each group membership that ended, the revocation of the member.
fn member_remove(state: &mut TeamState, member: &MemberId, mark: Mark) -> Option<Out> {
    let Mark { stamp, seq, .. } = mark;
    let found = state.members.get_mut(member)?;
    if found.state == MemberState::Removed {
        return None;
    }
    found.state = MemberState::Removed;
    found.removed_at = Some(stamp);
    found.out_from = found.out_from.or(Some(mark.place));
    found.out_at = found.out_at.or(Some(stamp));
    found.invite = None;
    let had_ways = found.recovery.take().is_some();
    found.log_seq = seq;
    let mut registry = vec![RegistryDelta::Member(found.clone())];
    end_older_resumes(
        state,
        member,
        WaitEnd::NotAllowedAnyMore,
        mark,
        &mut registry,
    );
    if had_ways {
        registry.push(RegistryDelta::RecoveryWays {
            member: *member,
            ways: BTreeMap::new(),
        });
    }
    let mut out = Vec::new();
    for device in state.devices.values_mut() {
        if device.member == *member && device.state != DeviceState::Revoked {
            device.state = DeviceState::Revoked;
            device.revoked_at = Some(stamp);
            device.out_from = Some(mark.place);
            device.log_seq = seq;
            out.push(device.id);
            registry.push(RegistryDelta::Device(device.clone()));
        }
    }
    for id in &out {
        end_waits_of(state, id, mark, &mut registry);
    }
    for group in state.groups.remove_all_memberships(member) {
        registry.push(RegistryDelta::GroupMember {
            group,
            member: *member,
            present: false,
        });
    }
    registry.push(RegistryDelta::Revocation {
        subject: RevocationSubject::Member(*member),
        at: stamp,
        reason: RevocationReason::MemberRemoved,
        wipe: Wipe::Keep,
    });
    Out::rows(registry)
}

/// `policy_set`: a patch of the account's policy or of one group's. The policy epoch moves exactly
/// when the effective policy of the subject changed (`azlin_policy::next_epoch`), and then every
/// credential of an older epoch is invalid.
fn policy_set(
    state: &mut TeamState,
    scope: &PolicyScope,
    patch: &PolicyPatch,
    mark: Mark,
) -> Option<Out> {
    match scope {
        PolicyScope::Account => {
            let after = apply_patch(&state.policy, patch);
            let epoch = match next_epoch(state.policy_epoch, &state.policy, &after) {
                Ok(epoch) => epoch,
                Err(_) => return None,
            };
            let moved = epoch != state.policy_epoch;
            state.policy = after;
            state.policy_epoch = epoch;
            let mut registry = vec![RegistryDelta::AccountPolicy {
                policy: state.policy.clone(),
                epoch,
            }];
            if state.policy.device_approval == DeviceApproval::SelfOnly {
                // Administrators bring in no device any more, so what they had begun ends.
                let by_admins = waits(state, |waiting| {
                    matches!(
                        (&waiting.order, waiting.by),
                        (Op::DeviceAdd { member, .. }, Actor::Device { member: signer, .. })
                            if *member != signer
                    )
                });
                for asked in by_admins {
                    end_wait(
                        state,
                        asked,
                        WaitEnd::NotAllowedAnyMore,
                        mark,
                        &mut registry,
                    );
                }
            }
            Some(Out {
                registry,
                credentials_invalidated: moved,
                ..Out::default()
            })
        }
        PolicyScope::Group(group) => {
            let before = state.effective_policy_of(group)?;
            let after = state.effective_with_patch(group, patch)?;
            let epoch = match next_epoch(state.policy_epoch, &before, &after) {
                Ok(epoch) => epoch,
                Err(_) => return None,
            };
            let moved = epoch != state.policy_epoch;
            let stored = if patch.is_empty() {
                state.group_patches.remove(group);
                None
            } else {
                state.group_patches.insert(*group, patch.clone());
                Some(patch.clone())
            };
            state.policy_epoch = epoch;
            let mut registry = vec![RegistryDelta::GroupPolicy {
                group: *group,
                patch: stored,
            }];
            if moved {
                registry.push(RegistryDelta::PolicyEpoch(epoch));
            }
            Some(Out {
                registry,
                credentials_invalidated: moved,
                ..Out::default()
            })
        }
    }
}
