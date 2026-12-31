//! What an entry of the team log changes in the tables, and who hears of it.
//!
//! The library of the log says what changed ([`Effects`]), in order, and each change is the whole new row. Here it is put into the
//! columns of the registry. The columns that the log does not know stay as they are. Example: Anna gets another role, and the token of
//! her phone at its push service stays in the row of the phone.
//!
//! Every change sees the ones before it ([`Overlay`]), so one entry can make a group and the next one of the same change can put
//! somebody into it.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use azlin_erasure::{KeyHalf, SetOfWays};
use azlin_regbase::{
    AccountId, DayStart, DeviceId, LeaderTime, MemberId, SealedBlob, SignerId, SmallText, Way,
};
use azlin_seams::{ChainSeq, RestoreEpoch};
use azlin_teamlog as log;
use azlin_teamlog::{Actor, Effects, Op, RegistryDelta, TeamState, WaitEnd, Waiting};
use azlin_wire::values::SealedNote;

use crate::account::{apply_delete, AccountOutcome, AccountRefusal, DeleteFacts};
use crate::apply::{Applied, ApplyCtx};
use crate::devices::{
    device_event, device_revoked_events, log_change, revoke_device, revoke_member, Cut,
    DeviceOutcome,
};
use crate::entries::{EntryRow, LogMark};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::events::{Audience, DerivedEvent, Effect, EventKind, EventSubject, LogSubject};
use crate::groups::{day_not_before, group_changes, GroupWrite};
use crate::policy::of_team::min_client;
use crate::policy::{AccountPolicy, PolicyRest};
use crate::restore::out::{gone_by, newest_ways, out_since_then, removed, stays_out};
use crate::rows::{
    AccountRow, AppFacts, AppScopes, DeviceRow, DeviceState, EnrolledBy, GroupKind, GroupRole,
    GroupState, LogAction, LogActor, MemberRow, MemberState, RevocationSubject, RevokeReason,
};
use crate::store::{Change, Overlay, RegistryRead};
use crate::team_rows::{
    GoneBy, GoneKey, NewestWays, TeamFact, TeamKey, TeamRowKey, TeamRowOf, WayRow, WaysStand,
};

/// Why the rows of an entry cannot be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotTaken {
    /// The registry has this device already, in another account, with another person or with other keys, or it was taken out. The log
    /// cannot see that, because it knows one account only.
    Device(DeviceId),
    /// The account does not take it. Example: the owner of a banned account asks for its deletion.
    Account(AccountRefusal),
    /// The store did not answer, or the tables contradict the log.
    Failed(ApplyError),
}

impl From<ApplyError> for NotTaken {
    fn from(why: ApplyError) -> NotTaken {
        NotTaken::Failed(why)
    }
}

impl From<StoreError> for NotTaken {
    fn from(why: StoreError) -> NotTaken {
        NotTaken::Failed(why.into())
    }
}

/// The tables and the log say different things. The name goes into the log of the server.
pub(super) const fn broken(name: &'static str) -> ApplyError {
    ApplyError::Invariant(Invariant::new(name))
}

/// The orders that wait in a state, by the number of their entry. Whoever changes the state looks at them first, because an order whose
/// wait is over is not in it any more.
pub(super) type Waits = BTreeMap<ChainSeq, Waiting>;

pub(super) fn waits(state: &TeamState) -> Waits {
    let all = state.waiting().cloned();
    all.map(|waiting| (waiting.place.seq, waiting)).collect()
}

/// What made something count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cause {
    /// An entry that has just come.
    Entry {
        seq: ChainSeq,
        by: log::Signer,
        /// The newest restore that it names.
        restore: RestoreEpoch,
    },
    /// The time: these effects are those of orders that waited, and each of them begins with its [`RegistryDelta::WaitingOver`].
    Time,
}

/// Who did it, and with which entry.
#[derive(Clone, Copy)]
struct Done {
    seq: ChainSeq,
    by: LogActor,
    member: Option<MemberId>,
    /// The newest restore that the entry names.
    restore: RestoreEpoch,
    asked: Asked,
    /// Until when it had to wait, `None` when it counted at once.
    waited_until: Option<LeaderTime>,
}

/// Whether the one who signed the entry was in when it began to count.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    BySomebodyWhoIsIn,
    /// The list beside the off-site copies says that he is out, and the log of the copy does not know that. No server takes an entry from him, but
    /// one of his can have waited in the copy.
    BySomebodyWhoIsOut,
}

/// The order whose effects begin here. An order that ends because another one counts is in the middle of the effects of that one.
fn its_wait_is_over<'w>(delta: &RegistryDelta, before: &'w Waits) -> Option<&'w Waiting> {
    match delta {
        RegistryDelta::WaitingOver {
            seq,
            how: WaitEnd::Counts | WaitEnd::NotAllowedAnyMore,
        } => before.get(seq),
        _ => None,
    }
}

/// Whether a line beside the copies says that nobody comes in with the set `this`.
fn stays_closed(held: &NewestWays, this: SetOfWays, done: &Done) -> bool {
    match held.stand {
        WaysStand::Open => false,
        WaysStand::Closed => match held.set.cmp(&this) {
            Ordering::Greater => true,
            Ordering::Less => false,
            // Two sets can have one number. Example: in the copy an order for set 2 waits for thirty days, which came from Alice's phone. She did not
            // want it, and made her own set 2 with her laptop and her old code. That one counted two days later, and it is the one of the line. In the
            // log of the copy the order waits on. The set of the line counted on the day of the line, so an order that has to wait longer is not it.
            Ordering::Equal => {
                let until = done.waited_until.map(DayStart::of);
                until.is_some_and(|until| until > held.day)
            }
        },
    }
}

fn by_signer(state: &TeamState, signer: &log::Signer) -> (LogActor, Option<MemberId>) {
    match signer {
        log::Signer::Device(device) => (
            LogActor::Device(*device),
            state.device(device).map(|device| device.member),
        ),
        log::Signer::Recovery { member, .. } => (LogActor::Member(*member), Some(*member)),
        log::Signer::DelegateKey(key) => by_delegate(state, key),
        log::Signer::PaymentsKey => (LogActor::System, None),
    }
}

fn by_actor(state: &TeamState, actor: &Actor) -> (LogActor, Option<MemberId>) {
    match actor {
        Actor::Device { device, member } => (LogActor::Device(*device), Some(*member)),
        Actor::Recovery { member, .. } => (LogActor::Member(*member), Some(*member)),
        Actor::Delegate(key) => by_delegate(state, key),
        Actor::Payments => (LogActor::System, None),
    }
}

/// A program that signs for the account acts for the person who gave it that right.
fn by_delegate(state: &TeamState, key: &SignerId) -> (LogActor, Option<MemberId>) {
    match state.delegation(key) {
        Some(row) => (LogActor::Member(row.granted_by), Some(row.granted_by)),
        None => (LogActor::System, None),
    }
}

/// The changes of one order, as they grow.
pub(super) struct Rows<'a, V: RegistryRead> {
    seen: Overlay<'a, V>,
    ctx: ApplyCtx,
    account: AccountId,
    events: Vec<DerivedEvent>,
    effects: Vec<Effect>,
    /// Whose keys, devices or ways back have changed, so that an old wrap may be of no use any more.
    people: BTreeSet<MemberId>,
}

impl<'a, V: RegistryRead> Rows<'a, V> {
    pub(super) fn new(view: &'a V, ctx: ApplyCtx, account: AccountId) -> Rows<'a, V> {
        Rows {
            seen: Overlay::new(view),
            ctx,
            account,
            events: Vec::new(),
            effects: Vec::new(),
            people: BTreeSet::new(),
        }
    }

    /// The time of everything that is written from here on.
    pub(super) fn goes_on_at(&mut self, now: LeaderTime) {
        self.ctx.now = now;
    }

    pub(super) fn account(&self) -> AccountId {
        self.account
    }

    /// Whose keys, devices or ways back have changed.
    pub(super) fn people(&self) -> BTreeSet<MemberId> {
        self.people.clone()
    }

    /// The tables with all changes so far.
    pub(super) fn seen(&self) -> &Overlay<'a, V> {
        &self.seen
    }

    /// Takes over what the log says. `before` are the orders that waited before it, `state` is the state after it.
    pub(super) fn take(
        &mut self,
        effects: &Effects,
        before: &Waits,
        state: &TeamState,
        cause: Cause,
    ) -> Result<(), NotTaken> {
        let mut done = match cause {
            Cause::Entry { seq, by, restore } => {
                let (by, member) = by_signer(state, &by);
                Some(Done {
                    seq,
                    by,
                    member,
                    restore,
                    asked: Asked::BySomebodyWhoIsIn,
                    waited_until: None,
                })
            }
            Cause::Time => None,
        };
        for delta in &effects.registry {
            if let (Cause::Time, Some(waited)) = (cause, its_wait_is_over(delta, before)) {
                let (by, member) = by_actor(state, &waited.by);
                done = Some(Done {
                    seq: waited.place.seq,
                    by,
                    member,
                    restore: waited.place.restores,
                    asked: self.who_asked(&waited.by)?,
                    waited_until: Some(waited.counts_from),
                });
            }
            let done = done.ok_or(broken("team_log_change_without_an_order"))?;
            self.delta(delta, before, state, &done)?;
        }
        self.tell(effects, before, state)
    }

    fn delta(
        &mut self,
        delta: &RegistryDelta,
        before: &Waits,
        state: &TeamState,
        done: &Done,
    ) -> Result<(), NotTaken> {
        let account = self.account;
        match delta {
            RegistryDelta::AccountGenesis { genesis_hash } => self.edit_account(|row| {
                row.genesis_hash = Some(*genesis_hash);
            }),
            RegistryDelta::AccountPolicy { policy, epoch } => self.edit_account(|row| {
                row.policy = AccountPolicy::from(policy);
                row.min_client = min_client(policy);
                row.policy_epoch = *epoch;
            }),
            RegistryDelta::PolicyEpoch(epoch) => self.edit_account(|row| {
                row.policy_epoch = *epoch;
            }),
            // Who holds a share of the escrow key stands in the state of the log, and only there.
            RegistryDelta::AccountEscrow { escrow_pub, .. } => self.edit_account(|row| {
                row.escrow_pub = Some(escrow_pub.clone());
            }),
            RegistryDelta::AccountAudit { audit_pub } => self.edit_account(|row| {
                row.audit_pub = Some(audit_pub.clone());
            }),
            RegistryDelta::Member(member) => self.member(member),
            RegistryDelta::Device(device) => self.device(device, state, done),
            RegistryDelta::DeviceName { device, name } => self.device_name(device, name),
            RegistryDelta::Group(group) => self.group(&GroupWrite::Group {
                account,
                group: group.id,
                parent: group.parent,
                name_sealed: sealed(group.name.as_ref())?,
                log_seq: group.log_seq.get(),
            }),
            RegistryDelta::GroupFacts {
                group,
                kind,
                state,
                ends,
                log_seq,
            } => self.group(&GroupWrite::Facts {
                account,
                group: *group,
                kind: match kind {
                    log::GroupKind::Team => GroupKind::Team,
                    log::GroupKind::Department => GroupKind::Department,
                    log::GroupKind::Project => GroupKind::Project,
                    log::GroupKind::Everyone => GroupKind::Everyone,
                },
                state: match state {
                    log::GroupState::Active => GroupState::Active,
                    log::GroupState::Archived => GroupState::Archived,
                },
                ends_at: ends.and_then(day_not_before),
                log_seq: log_seq.get(),
            }),
            RegistryDelta::GroupMember {
                group,
                member,
                present,
            } => {
                let added_by = done.member.ok_or(broken("group_member_added_by_nobody"))?;
                self.group(&GroupWrite::Member {
                    account,
                    group: *group,
                    member: *member,
                    present: *present,
                    added_by,
                    added_at: self.today(),
                    log_seq: done.seq.get(),
                })
            }
            RegistryDelta::GroupRole {
                group,
                member,
                role,
                ends,
            } => self.group(&GroupWrite::Role {
                account,
                group: *group,
                member: *member,
                role: match role {
                    log::GroupRole::Member => GroupRole::Member,
                    log::GroupRole::Admin => GroupRole::Admin,
                    log::GroupRole::Owner => GroupRole::Owner,
                },
                expires_at: ends.and_then(day_not_before),
                log_seq: done.seq.get(),
            }),
            RegistryDelta::GroupPolicy { group, patch } => self.group(&GroupWrite::Policy {
                account,
                group: *group,
                patch: patch.as_ref().map(PolicyRest::from),
                log_seq: done.seq.get(),
            }),
            RegistryDelta::GroupKey {
                group,
                key,
                log_seq,
            } => {
                self.group(&GroupWrite::Key {
                    account,
                    group: *group,
                    key: key.public.clone(),
                    key_epoch: key.epoch,
                    log_seq: log_seq.get(),
                })?;
                self.event(
                    EventKind::KeyEpoch,
                    EventSubject::GroupKey {
                        group: *group,
                        epoch: key.epoch,
                    },
                    Audience::AllDevicesOfAccount,
                );
                Ok(())
            }
            RegistryDelta::Revocation { subject, wipe, .. } => match subject {
                log::RevocationSubject::Device(device) => self.device_out(device, *wipe),
                log::RevocationSubject::Member(member) => self.member_out(member),
            },
            RegistryDelta::RecoveryWays { member, .. } => self.ways(member, state, done),
            RegistryDelta::Delegation { key, delegation } => {
                self.delegate(key, delegation.as_ref(), done)
            }
            RegistryDelta::DeviceRefused(refused) => self.device_refused(refused),
            RegistryDelta::Waiting(waiting) => self.begins_to_wait(waiting),
            RegistryDelta::WaitingOver { seq, how } => self.waited(before.get(seq), *how),
            // Two things that the log says and that no column repeats: when the files of a former member may be opened, and what the account
            // has paid for, which comes to the registry with a paper of its own.
            RegistryDelta::EscrowOpen(_)
            | RegistryDelta::EscrowOpenStopped(_)
            | RegistryDelta::AccountEntitlement(_) => Ok(()),
            // The row is `Deleting` since the order came, and the regular work names it when its day is there. Whoever erases the files
            // asks the log once more (`TeamState::may_be_erased`).
            RegistryDelta::AccountDeleted { .. } => Ok(()),
        }
    }

    // ---- the account and its people ----

    fn edit_account(&mut self, edit: impl FnOnce(&mut AccountRow)) -> Result<(), NotTaken> {
        let mut row = self
            .seen
            .account(&self.account)?
            .ok_or(broken("team_log_without_account"))?;
        edit(&mut row);
        self.put(Change::PutAccount(row));
        Ok(())
    }

    fn member(&mut self, member: &log::Member) -> Result<(), NotTaken> {
        self.people.insert(member.id);
        let held = self.seen.member(&self.account, &member.id)?;
        let row = MemberRow {
            account: self.account,
            member: member.id,
            kind: member.kind,
            role: member.role,
            admin_scope: member.admin_scope,
            managed: member.managed,
            state: match member.state {
                log::MemberState::Invited => MemberState::Invited,
                log::MemberState::Pending => MemberState::Pending,
                log::MemberState::Active => MemberState::Active,
                log::MemberState::Suspended => MemberState::Suspended,
                log::MemberState::Removed => MemberState::Removed,
            },
            keys: member.keys.as_ref().map(|keys| keys.columns().clone()),
            key_epoch: member.key_epoch,
            quota_cap: held.as_ref().and_then(|held| held.quota_cap),
            log_seq: member.log_seq.get(),
            added_at: DayStart::of(member.added_at),
            removed_at: member.removed_at.map(DayStart::of),
            app: match &member.app {
                Some(app) => Some(app_facts(app, held.and_then(|held| held.app))?),
                None => None,
            },
        };
        let subject = RevocationSubject::Member(self.account, member.id);
        let row = match stays_out(&self.seen, &subject)? {
            Some(day) => removed(row, day),
            None => row,
        };
        self.put(Change::PutMember(row));
        Ok(())
    }

    /// The public keys of the ways back that count now. The row of a way that is not in the set any more goes.
    ///
    /// After a restore an older set can begin to count in the log of the copy. Then nobody comes in with it.
    fn ways(&mut self, member: &MemberId, state: &TeamState, done: &Done) -> Result<(), NotTaken> {
        let set = state.member(member).and_then(|row| row.recovery.as_ref());
        let Some(set) = set else {
            // The person is out, and that has a line of its own beside the copies.
            self.no_way(member)?;
            self.drop(TeamRowKey::Newest(*member))?;
            return Ok(());
        };
        let this = SetOfWays::new(done.restore, set.number);
        let held = newest_ways(&self.seen, &self.account, member)?;
        let stand = match (&held, done.asked) {
            (_, Asked::BySomebodyWhoIsOut) => WaysStand::Closed,
            (Some(held), Asked::BySomebodyWhoIsIn) if stays_closed(held, this, done) => {
                WaysStand::Closed
            }
            (Some(_) | None, Asked::BySomebodyWhoIsIn) => WaysStand::Open,
        };
        match stand {
            WaysStand::Closed => self.no_way(member)?,
            WaysStand::Open => self.these_ways(member, set)?,
        }
        let newest = match held {
            // the day of the line stays with a set that is still closed
            Some(held) if held.set > this || (held.set == this && stand == WaysStand::Closed) => {
                NewestWays { stand, ..held }
            }
            Some(_) | None => NewestWays {
                member: *member,
                set: this,
                day: self.today(),
                stand,
            },
        };
        self.fact(TeamFact::Newest(newest));
        Ok(())
    }

    fn these_ways(&mut self, member: &MemberId, set: &log::WaySet) -> Result<(), StoreError> {
        for way in [Way::Code, Way::Contacts] {
            match set.ways.get(&way) {
                Some(keys) => self.fact(TeamFact::Way(WayRow {
                    member: *member,
                    way,
                    number: set.number,
                    keys: keys.clone(),
                    log_seq: set.log_seq,
                })),
                None => self.drop(TeamRowKey::Way {
                    member: *member,
                    way,
                })?,
            }
        }
        Ok(())
    }

    fn no_way(&mut self, member: &MemberId) -> Result<(), StoreError> {
        for way in [Way::Code, Way::Contacts] {
            self.drop(TeamRowKey::Way {
                member: *member,
                way,
            })?;
        }
        Ok(())
    }

    /// Whether somebody whose order has waited is out by the list beside the copies.
    fn who_asked(&self, actor: &Actor) -> Result<Asked, StoreError> {
        let is_out = |subject| Ok::<bool, StoreError>(stays_out(&self.seen, &subject)?.is_some());
        let person = |member: &MemberId| is_out(RevocationSubject::Member(self.account, *member));
        let out = match actor {
            Actor::Device { device, member } => {
                is_out(RevocationSubject::Device(*device))? || person(member)?
            }
            Actor::Recovery { member, .. } => {
                let ways = newest_ways(&self.seen, &self.account, member)?;
                ways.is_some_and(|ways| ways.stand == WaysStand::Closed) || person(member)?
            }
            // Neither of them brings a way back.
            Actor::Delegate(_) | Actor::Payments => false,
        };
        Ok(if out {
            Asked::BySomebodyWhoIsOut
        } else {
            Asked::BySomebodyWhoIsIn
        })
    }

    /// A key signs for the account, or it does so no more. The log says which ones do. The row is only for those that are out, because the list
    /// beside the copies is written from it.
    fn delegate(
        &mut self,
        key: &SignerId,
        delegation: Option<&log::Delegation>,
        done: &Done,
    ) -> Result<(), NotTaken> {
        let half = KeyHalf::from(key);
        let row = TeamRowKey::Gone(half);
        match (delegation, gone_by(&self.seen, &self.account, &half)?) {
            // It was out before the storage came back, and stays so.
            (_, Some(GoneBy::TheList)) => {}
            (Some(_), Some(GoneBy::TheLog) | None) => self.drop(row)?,
            (None, Some(GoneBy::TheLog) | None) => self.fact(TeamFact::Gone(GoneKey {
                key: half,
                entry: Some(done.seq.get()),
                day: self.today(),
                by: GoneBy::TheLog,
            })),
        }
        Ok(())
    }

    // ---- devices ----

    fn device(
        &mut self,
        device: &log::Device,
        state: &TeamState,
        done: &Done,
    ) -> Result<(), NotTaken> {
        self.people.insert(device.member);
        let held = self.seen.device(&device.id)?;
        let was_out = self.was_out(device)?;
        if let Some(held) = &held {
            let the_same = held.account == self.account
                && held.member == device.member
                && held.keys == *device.keys.columns();
            let goes_out = device.state == log::DeviceState::Revoked;
            let comes_back = held.state == DeviceState::Revoked && !goes_out && was_out.is_none();
            if !the_same || comes_back {
                return Err(NotTaken::Device(device.id));
            }
        }
        let taken_out_by = held.as_ref().and_then(|held| held.removed_seq);
        let row = self.device_row(device, held)?;
        if device.state == log::DeviceState::Revoked {
            return self.revoke(device, &row, state, done);
        }
        if let Some(day) = was_out {
            // The entry counts in the log, and the next one of its people takes the device out there too. Nobody is told that a device came.
            let mut changes = Vec::new();
            out_since_then(&row, day, taken_out_by, &mut changes);
            self.seen.push(&changes);
            return Ok(());
        }
        let line = log_change(
            self.account,
            self.today(),
            LogAction::DeviceAdd,
            Some(done.by),
            row.enrolled_by.as_str(),
        )?;
        self.put(Change::PutDevice(row));
        self.put(line);
        Ok(())
    }

    /// Since when this device is out by the list beside the copies: it was thrown out itself, or its person was.
    fn was_out(&self, device: &log::Device) -> Result<Option<DayStart>, StoreError> {
        let itself = stays_out(&self.seen, &RevocationSubject::Device(device.id))?;
        let person = RevocationSubject::Member(self.account, device.member);
        Ok(match itself {
            Some(day) => Some(day),
            None => stays_out(&self.seen, &person)?,
        })
    }

    fn device_row(
        &self,
        device: &log::Device,
        held: Option<DeviceRow>,
    ) -> Result<DeviceRow, NotTaken> {
        let (state, hold_until) = match device.state {
            log::DeviceState::Active => (DeviceState::Active, None),
            log::DeviceState::Pending { hold_until } => (DeviceState::Pending, Some(hold_until)),
            // `revoke` writes the row with this state, and takes the credentials of the device with it.
            log::DeviceState::Revoked => match &held {
                Some(held) => (held.state, held.hold_until),
                None => (DeviceState::Pending, None),
            },
        };
        let label_sealed = sealed(device.label.as_ref())?;
        let enrolled_by = match device.enrolled_by {
            log::EnrolledBy::Genesis => EnrolledBy::Genesis,
            log::EnrolledBy::Invite => EnrolledBy::Invite,
            log::EnrolledBy::OwnDevice => EnrolledBy::OwnDevice,
            log::EnrolledBy::Quorum => EnrolledBy::Quorum,
            log::EnrolledBy::Recovery(Way::Code) => EnrolledBy::Code,
            log::EnrolledBy::Recovery(Way::Contacts) => EnrolledBy::Contacts,
        };
        Ok(match held {
            Some(held) => DeviceRow {
                state,
                enrolled_by,
                hold_until,
                label_sealed: label_sealed.or(held.label_sealed),
                // A device that has asked and that nobody had let in yet has no entry in its row.
                added_seq: match held.state {
                    DeviceState::Pending => device.log_seq.get(),
                    DeviceState::Active | DeviceState::Revoked => held.added_seq,
                },
                ..held
            },
            None => DeviceRow {
                device: device.id,
                account: self.account,
                member: device.member,
                keys: device.keys.columns().clone(),
                hardware: None,
                state,
                enrolled_by,
                hold_until,
                evidence: None,
                label_sealed,
                push_sealed: None,
                p2p_id: None,
                wipe_requested_at: None,
                last_seen: self.today(),
                last_given: None,
                twice_on: None,
                added_seq: device.log_seq.get(),
                removed_seq: None,
            },
        })
    }

    /// A device is called something else. It came in with an older entry, and its row goes on naming that one.
    fn device_name(&mut self, device: &DeviceId, name: &log::Names) -> Result<(), NotTaken> {
        let row = self
            .seen
            .device(device)?
            .ok_or(broken("renamed_device_without_row"))?;
        self.put(Change::PutDevice(DeviceRow {
            label_sealed: sealed(Some(name))?,
            ..row
        }));
        Ok(())
    }

    /// Takes a device out: its row, its credentials, and the note that it has not read yet.
    fn revoke(
        &mut self,
        device: &log::Device,
        row: &DeviceRow,
        state: &TeamState,
        done: &Done,
    ) -> Result<(), NotTaken> {
        let person_goes = state
            .member(&device.member)
            .is_some_and(|member| member.state == log::MemberState::Removed);
        let reason = match (person_goes, row.state) {
            (true, _) => RevokeReason::MemberRemoved,
            // It was waiting, and somebody said no.
            (false, DeviceState::Pending) => RevokeReason::Cancelled,
            (false, DeviceState::Active | DeviceState::Revoked) => RevokeReason::DeviceRemoved,
        };
        let mut changes = Vec::new();
        let cut = revoke_device(
            row,
            self.today(),
            reason,
            Some(device.log_seq.get()),
            &mut changes,
        );
        self.seen.push(&changes);
        self.drop(TeamRowKey::Note(device.id))?;
        match cut {
            Cut::Now => {}
            Cut::Before => return Ok(()),
        }
        if person_goes {
            // The admins hear one thing, that the person is out. Each of the devices hears it for itself.
            self.events.push(device_event(&self.ctx, row));
            return Ok(());
        }
        self.events.extend(device_revoked_events(&self.ctx, row));
        let line = log_change(
            self.account,
            self.today(),
            LogAction::DeviceRemove,
            Some(done.by),
            reason.as_str(),
        )?;
        self.put(line);
        Ok(())
    }

    /// A device is out already ([`Rows::revoke`]). When it was lost, it also deletes its files as soon as it is on the network.
    fn device_out(&mut self, device: &DeviceId, wipe: log::Wipe) -> Result<(), NotTaken> {
        match wipe {
            log::Wipe::Keep => return Ok(()),
            log::Wipe::Erase => {}
        }
        let row = self
            .seen
            .device(device)?
            .ok_or(broken("revoked_device_without_row"))?;
        if row.wipe_requested_at.is_some() {
            return Ok(());
        }
        self.put(Change::PutDevice(DeviceRow {
            wipe_requested_at: Some(self.today()),
            ..row
        }));
        self.event(
            EventKind::WipeRequested,
            EventSubject::Device(*device),
            Audience::Device(*device),
        );
        Ok(())
    }

    fn member_out(&mut self, member: &MemberId) -> Result<(), NotTaken> {
        let account = self.account;
        let out = revoke_member(
            &self.seen,
            &self.ctx,
            &account,
            member,
            RevokeReason::MemberRemoved,
        )?;
        match self.over(out) {
            DeviceOutcome::Done(_) => Ok(()),
            DeviceOutcome::Refused(_) => Err(broken("removed_member_without_row").into()),
        }
    }

    /// A device that had asked and is in no log yet. The key of its row is compared, because somebody else can ask with the same id.
    fn device_refused(&mut self, refused: &log::RefusedKey) -> Result<(), NotTaken> {
        let Some(row) = self.seen.device(&refused.device)? else {
            return Ok(());
        };
        let its_key = row.keys.signer().is_ok_and(|key| key.id() == refused.key);
        if row.account != self.account || row.state != DeviceState::Pending || !its_key {
            return Ok(());
        }
        let mut changes = Vec::new();
        revoke_device(
            &row,
            self.today(),
            RevokeReason::Cancelled,
            Some(refused.log_seq.get()),
            &mut changes,
        );
        self.seen.push(&changes);
        self.events.extend(device_revoked_events(&self.ctx, &row));
        Ok(())
    }

    // ---- orders that wait ----

    fn begins_to_wait(&mut self, waiting: &Waiting) -> Result<(), NotTaken> {
        match what_the_rows_show(&waiting.order) {
            Shows::Nothing => Ok(()),
            // Nothing is written into the account from now on, and everybody is told.
            Shows::Deleting => {
                let account = self.account;
                let asked = DeleteFacts::Requested { account };
                let out = apply_delete(&self.seen, &self.ctx, &asked)?;
                match self.over(out) {
                    AccountOutcome::Done(_) => Ok(()),
                    AccountOutcome::Refused(why) => Err(NotTaken::Account(why)),
                    AccountOutcome::Stale { .. } => {
                        Err(broken("deletion_without_a_number_is_stale").into())
                    }
                }
            }
        }
    }

    fn waited(&mut self, waited: Option<&Waiting>, how: WaitEnd) -> Result<(), NotTaken> {
        let waited = waited.ok_or(broken("team_log_wait_that_nobody_knows"))?;
        if let Op::RecoverySet { member, .. } = &waited.order {
            // Her key was wrapped to these ways already, and now they may never count.
            self.people.insert(*member);
        }
        match (what_the_rows_show(&waited.order), how) {
            (Shows::Nothing, _) | (Shows::Deleting, WaitEnd::Counts) => Ok(()),
            (
                Shows::Deleting,
                WaitEnd::Stopped
                | WaitEnd::DeviceOut
                | WaitEnd::NotAllowedAnyMore
                | WaitEnd::Replaced,
            ) => {
                let account = self.account;
                let stopped = DeleteFacts::Cancelled { account };
                let out = apply_delete(&self.seen, &self.ctx, &stopped)?;
                match self.over(out) {
                    // A ban has ended the deletion before, so there is none to stop.
                    AccountOutcome::Done(_) | AccountOutcome::Refused(_) => Ok(()),
                    AccountOutcome::Stale { .. } => {
                        Err(broken("deletion_without_a_number_is_stale").into())
                    }
                }
            }
        }
    }

    // ---- who hears of it ----

    fn tell(
        &mut self,
        effects: &Effects,
        before: &Waits,
        state: &TeamState,
    ) -> Result<(), NotTaken> {
        // Several orders can begin to count in one moment. Their numbers are old, so the event names how far the log goes: whoever has
        // read up to there works out the rest himself.
        let Some(head) = state.head() else {
            return Ok(());
        };
        for notice in &effects.notices {
            let subject = match &notice.subject {
                // Somebody has stopped an order: whoever it was about hears it.
                log::Subject::Entry(place) => match before.get(&place.seq) {
                    Some(waited) => log::subject_of(&waited.order).0,
                    None => log::Subject::None,
                },
                subject => subject.clone(),
            };
            let (subject, person) = match subject {
                log::Subject::Member(member) => (LogSubject::Member(member), Some(member)),
                log::Subject::Device(device) => (
                    LogSubject::Device(device),
                    match self.seen.device(&device)? {
                        Some(row) if row.account == self.account => Some(row.member),
                        Some(_) | None => None,
                    },
                ),
                log::Subject::None
                | log::Subject::Group(_)
                | log::Subject::Key(_)
                | log::Subject::App(_)
                | log::Subject::Entry(_) => (LogSubject::Account, None),
            };
            let audience = match (notice.audience, person) {
                (log::Audience::Everybody, _) => Audience::AllDevicesOfAccount,
                (log::Audience::Both, Some(person)) => Audience::AdminsAndMemberDevices(person),
                (log::Audience::SubjectDevices, Some(person)) => Audience::MemberDevices(person),
                (log::Audience::AllAdmins, _)
                | (log::Audience::Both | log::Audience::SubjectDevices, None) => {
                    Audience::AccountAdmins
                }
            };
            self.appended(head.seq, notice.op, subject, audience)?;
        }
        for person in &effects.persons {
            self.appended(
                head.seq,
                person.op,
                LogSubject::Member(person.member),
                Audience::MemberDevices(person.member),
            )?;
        }
        if effects.credentials_invalidated {
            self.event(
                EventKind::PolicyChanged,
                EventSubject::Policy(state.policy_epoch()),
                Audience::AllDevicesOfAccount,
            );
        }
        Ok(())
    }

    fn appended(
        &mut self,
        seq: ChainSeq,
        op: log::OpName,
        subject: LogSubject,
        audience: Audience,
    ) -> Result<(), NotTaken> {
        let op = SmallText::new(op.as_str()).map_err(|_| broken("team_log_op_without_a_word"))?;
        self.event(
            EventKind::LogAppended,
            EventSubject::TeamLog { seq, op, subject },
            audience,
        );
        Ok(())
    }

    fn event(&mut self, kind: EventKind, subject: EventSubject, audience: Audience) {
        self.events.push(DerivedEvent {
            kind,
            account: self.account,
            subject,
            audience,
            index: self.ctx.index,
        });
    }

    // ---- the log itself, the wrapped keys, the note ----

    pub(super) fn entry(&mut self, row: EntryRow) {
        self.put(Change::AddEntry(row));
    }

    pub(super) fn mark(&mut self, mark: LogMark) {
        self.put(Change::PutLogMark(mark));
    }

    pub(super) fn key(&mut self, key: TeamKey) {
        self.fact(TeamFact::Key(key));
    }

    pub(super) fn note(&mut self, device: DeviceId, note: SealedNote) {
        self.fact(TeamFact::Note(device, note));
    }

    fn fact(&mut self, fact: TeamFact) {
        self.put(Change::PutTeamRow(TeamRowOf {
            account: self.account,
            fact,
        }));
    }

    /// Takes a row away, if it is there.
    pub(super) fn drop(&mut self, key: TeamRowKey) -> Result<(), StoreError> {
        if self.seen.team_row(&self.account, &key)?.is_some() {
            self.put(Change::DropTeamRow {
                account: self.account,
                key,
            });
        }
        Ok(())
    }

    // ---- the end ----

    pub(super) fn finish<T>(self, reply: T) -> Applied<T> {
        Applied {
            changes: self.seen.into_changes(),
            events: self.events,
            effects: self.effects,
            reply,
        }
    }

    fn put(&mut self, change: Change) {
        self.seen.push(&[change]);
    }

    fn group(&mut self, write: &GroupWrite) -> Result<(), NotTaken> {
        let changes = group_changes(&self.seen, write)?;
        self.seen.push(&changes);
        Ok(())
    }

    /// Takes over what another part of the registry worked out.
    fn over<T>(&mut self, applied: Applied<T>) -> T {
        self.seen.push(&applied.changes);
        self.events.extend(applied.events);
        self.effects.extend(applied.effects);
        applied.reply
    }

    fn today(&self) -> DayStart {
        DayStart::of(self.now())
    }

    fn now(&self) -> LeaderTime {
        self.ctx.now
    }
}

/// Whether the tables show an order while it waits.
enum Shows {
    /// The device has a row of its own ([`RegistryDelta::Device`]), and the rest stands in the log alone.
    Nothing,
    /// The account takes no change any more.
    Deleting,
}

/// Every order has its name here, so nobody adds one without saying what the tables show while it waits.
fn what_the_rows_show(order: &Op) -> Shows {
    match order {
        Op::AccountDelete => Shows::Deleting,
        Op::OrderCarry { order } => what_the_rows_show(&order.says().op),
        Op::Genesis { .. }
        | Op::DeviceAdd { .. }
        | Op::DeviceRemove { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::MemberManaged { .. }
        | Op::MemberRekey { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupMove { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::GroupRekey { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::EscrowOpen { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::PasskeysSet { .. }
        | Op::RecoverySet { .. }
        | Op::Stop { .. } => Shows::Nothing,
    }
}

/// A sealed name as a column has it. An entry with an empty one has no name.
fn sealed(names: Option<&log::Names>) -> Result<Option<SealedBlob>, ApplyError> {
    match names.and_then(log::Names::sealed) {
        None | Some([]) => Ok(None),
        Some(bytes) => match SealedBlob::from_slice(bytes) {
            Ok(blob) => Ok(Some(blob)),
            // The rules of the log let 4 KiB in, and a column holds more.
            Err(_) => Err(broken("sealed_name_too_long")),
        },
    }
}

/// `held` is what the row says until now. What a device has to prove about itself is no part of the log, so that stays.
fn app_facts(app: &log::AppSpec, held: Option<AppFacts>) -> Result<AppFacts, ApplyError> {
    let mut names = Vec::new();
    for name in &app.scopes {
        names.extend_from_slice(name.as_str().as_bytes());
        names.push(b'\n');
    }
    Ok(AppFacts {
        apps: AppScopes::new(names).map_err(|_| broken("names_of_apps_too_long"))?,
        expires_at: app.expires_at.map(DayStart::of),
        attestation_policy: held.and_then(|held| held.attestation_policy),
    })
}
