//! The first proof: the signed entries that brought somebody into an account, back to its first one.
//!
//! This is no replay of the log. Whoever may not read the log gets the few entries that he needs, with gaps
//! between them. So each entry is checked by itself: its signature with a key that an earlier entry of the
//! answer has brought in, and the right of whoever signed it, with the tables of `azlin_teamlog::authority`.
//!
//! What a few entries cannot show, and what stands for it:
//!
//! - **That nobody had taken the signer out before.** His row says it, under the signed root (`take.rs`). A proof that a
//!   right ended has no rows: there the log says it that the device has read itself (`right.rs`).
//! - **How many administrators the rules of the account ask for.** The metadata group and every member check
//!   that for each entry. One administrator alone who works together with a hacked storage could show a guest
//!   a device that the members refuse. Then the row of that device is in the root that the members compare.
//! - **Whether a group administrator had the right to exactly this group.** The same. Where there are no rows, the
//!   entries have to show that too (`by_orders.rs`).
//! - **When an entry came.** Its signer writes any time into it, and the time of the servers is signed by nobody. So where
//!   there are no rows, a device goes by what it knows of the time itself ([`Check::at`]).

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::SeenHead;
use azlin_regbase::{CosignedBy, SignerPublic, Way};
use azlin_seams::{
    ChainSeq, DeviceId, GroupId, MemberId, MemberKind, SigAlg, SignatureVerifier, Stamp,
};
use azlin_teamlog::authority::{role_assignable, role_touchable, row};
use azlin_teamlog::roles::{at_most, is_admin_class};
use azlin_teamlog::rows::MemberRow;
use azlin_teamlog::{
    account_number, invite_hash, read_entry, DecodedEntry, GroupKind, GroupRole, InRole,
    InviteSecret, MemberThen, NotAnEntry, Op, OpName, PublicKeys, RawEntry, Role, SentEntry,
    Signer, TeamState, WaySet, NEW_IN_THE_ROLE,
};
use azlin_wire::values::Setting;
use azlin_wire::verbs::TeamEntry;

use crate::account::{
    Account, Brought, Delegate, Direct, GroupHeld, Invitation, Link, Machine, NamedKeys, Person,
};
use crate::by_orders::{Asks, At};
use crate::line::Line;
use crate::order::{order_of, was_too_old, Comes, Order};
use crate::refuse::NoProof;

/// Somebody signed an entry with a device that belonged to the account before it. Whether he was still there
/// is asked once the rows are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hand {
    pub(crate) device: DeviceId,
    /// The place of the entry.
    pub(crate) place: ChainSeq,
    /// The time at which it came ([`Check::at`]).
    pub(crate) at: Stamp,
}

/// Who signed an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    /// A member with this role, by a device of his.
    Member {
        member: MemberId,
        role: Role,
        device: Brought,
    },
    /// A key that an administrator gave to a service.
    Service,
    /// The way back in of this member.
    Way(MemberId, Brought),
}

/// The entry of a message, as the reader of the log takes it.
pub(crate) fn read(entry: &TeamEntry) -> Result<RawEntry, NotAnEntry> {
    let TeamEntry {
        entry,
        signatures,
        cosigners,
        passkeys,
        names,
    } = entry;
    let beside = cosigners.as_slice().iter();
    read_entry(SentEntry {
        entry: entry.as_bytes().to_vec(),
        signatures: signatures.as_bytes().to_vec(),
        cosigners: beside
            .map(|cosigner| (cosigner.by, cosigner.signatures.as_bytes().to_vec()))
            .collect(),
        passkeys: passkeys.as_slice().to_vec(),
        names: match names {
            Setting::Unset => None,
            Setting::Is(names) => Some(names.as_bytes().to_vec()),
        },
    })
}

/// Where the role stands that somebody had when he signed.
#[derive(Debug)]
pub(crate) enum RolesBy<'a> {
    /// In the rows of this answer, under the root in the signed head (`member_get`).
    Rows(Rows),
    /// In the orders about him. A proof that a right ended has no rows.
    Orders(Orders<'a>),
}

/// The members in the rows of an answer, and the orders in its entries that gave somebody a role.
///
/// The orders are looked up before the entries are checked. Example: Dave was made an administrator, let Eve in, and is an
/// employee again. His row says "employee", so whoever checks the entry about Eve has to know that the order which made him
/// one comes later. An order that is not rightly signed is refused when its turn comes, and the whole answer with it.
#[derive(Debug)]
pub(crate) struct Rows {
    members: BTreeMap<MemberId, MemberRow>,
    orders: BTreeMap<MemberId, BTreeMap<ChainSeq, Role>>,
}

impl Rows {
    pub(crate) fn new(members: BTreeMap<MemberId, MemberRow>, entries: &[RawEntry]) -> Rows {
        let mut orders: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
        for entry in entries {
            if let Op::MemberRole { member, role, .. } = entry.op.order_in_it() {
                orders.entry(*member).or_default().insert(entry.seq, *role);
            }
        }
        Rows { members, orders }
    }

    fn role_at(&self, person: &Person, id: &MemberId, place: ChainSeq) -> Option<Role> {
        let known = || person.row.as_ref().map(|seen| &seen.row);
        let row = self.members.get(id).or_else(known)?;
        person.role_after(place, row, self.orders.get(id))
    }
}

/// What a device knows beside the entries of a proof that has no rows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Orders<'a> {
    /// The log of the team as this device has read it, when it speaks of the same places. It counts for every place up to
    /// its newest entry.
    pub(crate) own: Option<(&'a TeamState, ChainSeq)>,
    /// The newest signed head with which it was read, also when a restore came after it.
    pub(crate) seen: Option<SeenHead>,
    /// The time of the head that came with the proof. It covers every entry.
    pub(crate) now: Stamp,
}

impl<'a> Orders<'a> {
    /// The ways back in of a member as this device has read them last, and the time of the head with which it did.
    fn ways_of(&self, member: &MemberId) -> Option<(&'a WaySet, Stamp)> {
        let (team, _) = self.own?;
        Some((team.member(member)?.recovery.as_ref()?, self.seen?.signed))
    }

    /// Whether this device has read the entry at this place itself. It has asked every rule of the log about it then, and
    /// the check of the places has compared the hash.
    fn has_read(&self, place: ChainSeq) -> bool {
        self.own.is_some_and(|(_, newest)| place <= newest)
    }

    /// When an entry came, as far as this device can say it.
    ///
    /// Example: Eve was thrown out on Friday, and that waited until Sunday noon. The laptop has read the log on Monday. In
    /// May Eve signs an order and writes "Saturday" into it. The laptop has never seen this entry, so it is not older than
    /// that Monday, and by then she was gone.
    fn time_of(&self, entry: &RawEntry) -> Stamp {
        let read = self.own.filter(|_| self.has_read(entry.seq));
        if let Some(then) = read.and_then(|(team, _)| team.at_place(entry.seq).ok()) {
            return then.stamp();
        }
        let is_later =
            |seen: &SeenHead| entry.seq > seen.place.seq || entry.epoch > seen.place.restores;
        let earliest = self.seen.filter(is_later).map(|seen| seen.signed);
        let said = entry.at.min(self.now);
        earliest.map_or(said, |earliest| said.max(earliest))
    }
}

/// What is known while the entries of one answer are read.
pub(crate) struct Check<'a> {
    pub(crate) signatures: &'a dyn SignatureVerifier,
    pub(crate) roles: RolesBy<'a>,
    /// Who signed the entries.
    pub(crate) hands: Vec<Hand>,
}

impl Check<'_> {
    /// The place of an entry, and when it came. With rows it is the time that its signer has given it.
    pub(crate) fn at(&self, entry: &RawEntry) -> At {
        let time = match &self.roles {
            RolesBy::Rows(_) => entry.at,
            RolesBy::Orders(orders) => orders.time_of(entry),
        };
        (entry.seq, time)
    }

    /// Whether the device has read this entry in the log itself, with every rule that belongs to it.
    pub(crate) fn has_read(&self, place: ChainSeq) -> bool {
        match &self.roles {
            RolesBy::Rows(_) => false,
            RolesBy::Orders(orders) => orders.has_read(place),
        }
    }

    pub(crate) fn holds(&self, key: &SignerPublic, entry: &RawEntry, set: &[u8]) -> bool {
        self.signed(key, &entry.preimage, set)
    }

    /// Whether `set` is a signature of this key under `text`.
    pub(crate) fn signed(&self, key: &SignerPublic, text: &[u8], set: &[u8]) -> bool {
        let alg = SigAlg::Set(key.suite());
        let checked = self.signatures.verify(alg, key.keys(), text, set);
        checked.is_ok()
    }

    /// The role with which a member signed the entry at `place`. `None` when nobody has shown it.
    ///
    /// The entry is not about himself, so a role that he has from this very place on is one that had to wait. It
    /// counted before the entry came. `at` is the time at which the entry came.
    pub(crate) fn role_at(&self, person: &Person, id: &MemberId, (place, at): At) -> Option<Role> {
        match &self.roles {
            RolesBy::Rows(rows) => rows.role_at(person, id, place),
            RolesBy::Orders(orders) => {
                let (given, ordered) = person.roles.range(..place).next_back()?;
                let read = orders
                    .own
                    .and_then(|(team, _)| as_read(team, id, (place, at)));
                Some(match read {
                    Some((until, read)) if *given <= until => read.role,
                    Some(_) | None => *ordered,
                })
            }
        }
    }
}

/// A member before the entry at `place`, as this device has read it, and the last place that it went by.
///
/// An order that waited is among them once its time has come. Example: Carl was made an administrator with the newest entry
/// that this laptop knows, and it counted a day later. A week later he signs something.
pub(crate) fn as_read(
    team: &TeamState,
    id: &MemberId,
    (place, at): At,
) -> Option<(ChainSeq, MemberThen)> {
    let before = ChainSeq::new(place.get().checked_sub(1)?);
    let until = before.min(team.head()?.seq);
    let then = team.at_place(until).ok()?;
    let member = then.member_at(id, at.max(then.stamp()))?;
    Some((until, member))
}

/// Whether somebody had stopped what this way back in began, when this device read the log last (`signed`). A paper that was
/// made since then has another key and is good.
///
/// The time that the entry gives itself does not end the bar. Example: a thief has a copy of Anna's paper, and an
/// administrator has stopped him. With the help of a hacked server he orders Anna's laptop to delete everything, and writes
/// next month into it.
fn is_barred(read: &WaySet, way: Way, key: &SignerPublic, signed: Stamp) -> bool {
    let is_the_same = read.ways.get(&way).is_some_and(|keys| keys.sign == *key);
    is_the_same && read.barred_until(way, signed).is_some()
}

/// Whether somebody with this role stands above somebody with the role `against`: an owner above an owner, and an owner or an
/// administrator above everybody else.
fn stands_above(role: Role, against: Role) -> bool {
    match against {
        Role::Owner => role == Role::Owner,
        Role::Admin | Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => {
            is_admin_class(role)
        }
    }
}

/// Whether the seven days have gone by after which an owner or an administrator counts
/// (`azlin_teamlog::counts_in_the_order`).
pub(crate) fn is_long_enough(since: InRole, time: Stamp) -> bool {
    match since {
        InRole::FromTheStart => true,
        InRole::Since(at) => at
            .checked_add(NEW_IN_THE_ROLE)
            .is_some_and(|from| from <= time),
    }
}

impl Account {
    /// Takes one entry, after all that have a lower place.
    pub(crate) fn entry(&mut self, entry: &RawEntry, check: &mut Check<'_>) -> Result<(), NoProof> {
        let place = entry.seq;
        let two_histories = NoProof::TwoHistories { place };
        if let Some(known) = self.entries.get(&place) {
            // It was checked with an earlier answer.
            return if known.hash == entry.hash {
                Ok(())
            } else {
                Err(two_histories)
            };
        }
        let before = place
            .get()
            .checked_sub(1)
            .and_then(|before| self.entries.get(&ChainSeq::new(before)));
        let after = place.next().and_then(|after| self.entries.get(&after));
        if before.is_some_and(|before| before.hash != entry.prev)
            || after.is_some_and(|after| after.prev != entry.hash)
        {
            return Err(two_histories);
        }
        // An order counts once. Nobody gives the same one again: a second one has another place or another time in it.
        let order = entry.order_in_it().hash;
        if self.entries.values().any(|known| known.order == order) {
            return Err(NoProof::DoesNotFit { place });
        }
        if self.apply(entry, check)? == Use::Used {
            self.entries.insert(
                place,
                Link {
                    hash: entry.hash,
                    prev: entry.prev,
                    time: check.at(entry).1,
                    order,
                },
            );
        }
        Ok(())
    }

    fn apply(&mut self, entry: &RawEntry, check: &mut Check<'_>) -> Result<Use, NoProof> {
        let place = entry.seq;
        match entry.op.order_in_it() {
            Op::Genesis {
                owner,
                device,
                member_keys,
                device_keys,
                random,
                ..
            } => {
                self.opened_by(entry, check, *owner, *device, device_keys.signer())?;
                self.brings_keys(place, *owner, member_keys);
                if account_number(device_keys.signer(), random) != self.account {
                    return Err(NoProof::AnotherAccount { came: entry.hash });
                }
            }
            Op::MemberJoin {
                member,
                device,
                member_keys,
                device_keys,
                secret,
            } => {
                let inviter = self.invited(place, *member, *device, secret)?;
                if entry.signer != Signer::Device(*device) {
                    return Err(NoProof::NoRight { place });
                }
                if !check.holds(device_keys.signer(), entry, &entry.sig) {
                    return Err(NoProof::BadSignature { place });
                }
                let hand = self.let_in_by(entry, check, inviter)?;
                check.hands.push(hand);
                self.joined(place, *member, *device, device_keys.signer());
                self.brings_keys(place, *member, member_keys);
            }
            Op::MemberRekey { member, keys } => {
                // Nobody makes the keys of somebody else, not even the owner of the account: whoever does could open what
                // others seal to her.
                match self.signed_by(entry, check)? {
                    By::Member { member: by, .. } if by == *member => {}
                    By::Member { .. } | By::Service | By::Way(..) => {
                        return Err(NoProof::NoRight { place })
                    }
                }
                self.brings_keys(place, *member, &keys.keys);
            }
            Op::MemberInvite {
                member,
                kind,
                role,
                invite_hash,
                groups,
                ..
            } => {
                let who = self.signed_by(entry, check)?;
                let person = Person {
                    kind: *kind,
                    invitation: Some(Invitation {
                        secret: *invite_hash,
                        inviter: None,
                    }),
                    joined: None,
                    roles: [(place, *role)].into(),
                    scopes: BTreeMap::new(),
                    keys: None,
                    row: None,
                };
                if !self.may_bring_into(groups, &who, entry, check) {
                    return Err(NoProof::NoRight { place });
                }
                self.invite(place, &who, *member, person, groups)?;
            }
            Op::DeviceAdd {
                member,
                device,
                keys,
                ..
            } => {
                let who = self.signed_by(entry, check)?;
                let stands = self.stands(*member, check.at(entry), check);
                self.may_let_in(place, &who, (*member, stands), *device, keys.signer())?;
                if !self.is_long_in_the_role(entry, &who, (*member, stands), check) {
                    return Err(NoProof::NoRight { place });
                }
                if !self.devices.contains_key(device) {
                    let brought = match who {
                        _ if check.has_read(place) => Brought::ByHimself,
                        By::Member {
                            member: by, device, ..
                        } if by == *member => device,
                        By::Way(of, way) if of == *member => way,
                        By::Member { .. } | By::Way(..) | By::Service => Brought::ByAnother,
                    };
                    self.machine(place, (*member, brought), *device, keys.signer());
                }
            }
            Op::MemberRole {
                member,
                role,
                admin_scope,
            } => {
                let who = self.signed_by(entry, check)?;
                let stands = self.stands(*member, check.at(entry), check);
                self.give_role(place, &who, (*member, stands), (*role, *admin_scope))?;
            }
            Op::Delegate { key, ops, expires } => {
                let who = self.signed_by(entry, check)?;
                if !matches!(who, By::Member { role, .. } if signs(OpName::Delegate, role)) {
                    return Err(NoProof::NoRight { place });
                }
                let given = Delegate {
                    key: key.clone(),
                    ops: ops.clone(),
                    expires: *expires,
                };
                let of_key = self.delegates.entry(key.id()).or_default();
                of_key.insert(place, given);
            }
            Op::RecoverySet { member, ways, .. } => {
                let brought = match self.signed_by(entry, check)? {
                    By::Member {
                        member: by, device, ..
                    } if by == *member => device,
                    By::Member { .. } | By::Service | By::Way(..) => {
                        return Err(NoProof::NoRight { place })
                    }
                };
                for (way, keys) in ways {
                    let of_way = self.ways.entry((*member, *way)).or_default();
                    of_way.insert(place, (keys.sign.clone(), brought));
                }
            }
            Op::GroupCreate { group, parent } => {
                self.by_a_member(entry, check, parent.map_or(Asks::Everything, Asks::People))?;
                let made = GroupHeld {
                    parent: *parent,
                    kind: GroupKind::Department,
                    ends: None,
                };
                self.groups.entry(*group).or_default().made(place, made);
            }
            Op::GroupMove { group, new_parent } => {
                self.by_a_member(entry, check, Asks::Both(*group, *new_parent))?;
                self.group_changed(place, *group, |held| held.parent = Some(*new_parent));
            }
            Op::GroupKind { group, kind } => {
                let asks = match kind {
                    GroupKind::Everyone => Asks::Everything,
                    GroupKind::Department | GroupKind::Team | GroupKind::Project => {
                        Asks::People(*group)
                    }
                };
                self.by_a_member(entry, check, asks)?;
                self.group_changed(place, *group, |held| held.kind = *kind);
            }
            Op::GroupState { group, ends, .. } => {
                self.by_a_member(entry, check, Asks::Full(*group))?;
                self.group_changed(place, *group, |held| held.ends = *ends);
            }
            Op::GroupMember {
                group,
                member,
                present: false,
            } => {
                self.by_a_member(entry, check, Asks::People(*group))?;
                self.direct(*member, *group).changed(place, Direct::Out);
            }
            Op::GroupMember {
                group,
                member,
                present: true,
            } => {
                self.by_a_member(entry, check, Asks::People(*group))?;
                self.direct(*member, *group).changed(place, PLAIN_MEMBER);
            }
            Op::GroupRole {
                group,
                member,
                role,
                ends,
            } => {
                let asks = self.asks_for_a_role(place, (*group, *member), *role);
                self.by_a_member(entry, check, asks)?;
                let there = Direct::In {
                    role: *role,
                    ends: *ends,
                };
                self.direct(*member, *group).changed(place, there);
            }
            // Orders that are not about who belongs to whom. Their signatures were not looked at, so they
            // are not kept either.
            //
            // The ones that take somebody out are among them: an order can wait, and only his row says from
            // which place on it counts.
            Op::DeviceRemove { .. }
            | Op::MemberSuspend { .. }
            | Op::MemberResume { .. }
            | Op::MemberRemove { .. }
            | Op::MemberManaged { .. }
            | Op::PolicySet { .. }
            | Op::EscrowSet { .. }
            | Op::EscrowOpen { .. }
            | Op::AuditKeySet { .. }
            | Op::AdminQuorumSet { .. }
            | Op::Entitlement { .. }
            | Op::App { .. }
            | Op::GroupRename { .. }
            | Op::Rename { .. }
            | Op::GroupRekey { .. }
            | Op::DeviceRefuse { .. }
            | Op::PasskeysSet { .. }
            | Op::Stop { .. }
            | Op::AccountDelete => return Ok(Use::NotNeeded),
            // There is no order in an order.
            Op::OrderCarry { .. } => return Err(NoProof::DoesNotFit { place }),
        }
        Ok(Use::Used)
    }

    /// Checks a join against the invitation, and says who invited.
    fn invited(
        &self,
        place: ChainSeq,
        member: MemberId,
        device: DeviceId,
        secret: &InviteSecret,
    ) -> Result<Option<MemberId>, NoProof> {
        let does_not_fit = || NoProof::DoesNotFit { place };
        let person = self.members.get(&member).ok_or_else(does_not_fit)?;
        let invitation = person.invitation.as_ref().ok_or_else(does_not_fit)?;
        let is_new = person.joined.is_none() && !self.devices.contains_key(&device);
        if is_new && invite_hash(secret) == invitation.secret {
            Ok(invitation.inviter)
        } else {
            Err(does_not_fit())
        }
    }

    /// The first entry of the account.
    fn opened_by(
        &mut self,
        entry: &RawEntry,
        check: &Check<'_>,
        owner: MemberId,
        device: DeviceId,
        key: &SignerPublic,
    ) -> Result<(), NoProof> {
        let place = entry.seq;
        if place != ChainSeq::MIN || !entry.prev.is_zero() || entry.signer != Signer::Device(device)
        {
            return Err(NoProof::DoesNotFit { place });
        }
        if entry.hash != self.first_entry {
            return Err(NoProof::AnotherAccount { came: entry.hash });
        }
        if !check.holds(key, entry, &entry.sig) {
            return Err(NoProof::BadSignature { place });
        }
        self.members.insert(
            owner,
            Person {
                kind: MemberKind::Person,
                invitation: None,
                joined: None,
                roles: [(place, Role::Owner)].into(),
                scopes: BTreeMap::new(),
                keys: None,
                row: None,
            },
        );
        self.joined(place, owner, device, key);
        Ok(())
    }

    fn joined(&mut self, place: ChainSeq, member: MemberId, device: DeviceId, key: &SignerPublic) {
        if let Some(person) = self.members.get_mut(&member) {
            person.joined = Some(place);
        }
        self.machine(place, (member, Brought::ByHimself), device, key);
    }

    /// This entry names the keys of a member. The newest ones stay: nobody seals anything to an older key.
    fn brings_keys(&mut self, place: ChainSeq, member: MemberId, keys: &PublicKeys) {
        let Some(person) = self.members.get_mut(&member) else {
            return;
        };
        if person.keys.as_ref().is_none_or(|known| known.place < place) {
            person.keys = Some(NamedKeys {
                place,
                keys: keys.clone(),
            });
        }
    }

    fn machine(
        &mut self,
        came: ChainSeq,
        (member, brought): (MemberId, Brought),
        device: DeviceId,
        key: &SignerPublic,
    ) {
        let machine = Machine {
            member,
            key: key.clone(),
            came,
            brought,
            row: None,
        };
        self.devices.insert(device, machine);
    }

    /// The device that confirmed a join: one of the member who invited, or, when a service did, one of an owner
    /// or an administrator.
    fn let_in_by(
        &self,
        entry: &RawEntry,
        check: &Check<'_>,
        inviter: Option<MemberId>,
    ) -> Result<Hand, NoProof> {
        let (place, at) = check.at(entry);
        for (who, set) in &entry.cosigs {
            let CosignedBy::Device { device } = who else {
                continue;
            };
            let Some(found) = self.devices.get(device) else {
                continue;
            };
            let person = self.members.get(&found.member);
            let is_the_one = match inviter {
                Some(inviter) => inviter == found.member,
                None => matches!(
                    person.and_then(|person| check.role_at(person, &found.member, (place, at))),
                    Some(Role::Owner | Role::Admin)
                ),
            };
            if is_the_one && check.holds(&found.key, entry, set) {
                return Ok(Hand {
                    device: *device,
                    place,
                    at,
                });
            }
        }
        Err(NoProof::SignerNotShown { place })
    }

    /// Checks the signature of whoever gave the order of an entry. He has to be there already. When somebody else has put the
    /// order in, that device is checked as well.
    pub(crate) fn signed_by(&self, entry: &RawEntry, check: &mut Check<'_>) -> Result<By, NoProof> {
        let order = order_of(entry)?;
        let who = self.given_by(&order, check.at(entry), check)?;
        match order.comes {
            Comes::ByItself => {}
            Comes::Carried { by, says } => {
                self.carried_by((entry, &order), (by, says), &who, check)?
            }
        }
        Ok(who)
    }

    /// The device that has put an order into an entry of its own: it has signed the entry, and it belongs to somebody whose word
    /// the order is.
    ///
    /// Example: Anna and Bob have signed that Carol becomes an administrator, and then they gave it up. A hacked server has kept
    /// the text. It cannot put it in, because neither of their devices signs an entry with it any more.
    fn carried_by(
        &self,
        (entry, order): (&RawEntry, &Order<'_>),
        (by, says): (DeviceId, &DecodedEntry),
        first: &By,
        check: &mut Check<'_>,
    ) -> Result<(), NoProof> {
        let (place, at) = check.at(entry);
        let found = self.devices.get(&by);
        let found = found.ok_or(NoProof::SignerNotShown { place })?;
        if !check.holds(&found.key, entry, &entry.sig) {
            return Err(NoProof::BadSignature { place });
        }
        check.hands.push(Hand {
            device: by,
            place,
            at,
        });
        let before = says.seq.get().checked_sub(1).map(ChainSeq::new);
        let before = before.and_then(|before| self.entries.get(&before));
        if before.is_some_and(|before| before.hash != says.prev) {
            return Err(NoProof::DoesNotFit { place });
        }
        let is_the_first = match first {
            By::Member { member, .. } | By::Way(member, _) => *member == found.member,
            By::Service => false,
        };
        if was_too_old(says.at, at) {
            return Err(NoProof::NoRight { place });
        }
        if is_the_first {
            return Ok(());
        }
        let along = self.signed_along(found.member, order, (place, at), check);
        let device = along.ok_or(NoProof::NoRight { place })?;
        check.hands.push(Hand { device, place, at });
        Ok(())
    }

    /// The device with which this owner or administrator has signed an order beside the first signer. `None`: he has not, or he is
    /// neither. Whoever gets hold of a text can put his signature beside it, and only theirs is ever needed.
    fn signed_along(
        &self,
        member: MemberId,
        order: &Order<'_>,
        at: At,
        check: &Check<'_>,
    ) -> Option<DeviceId> {
        let role = check.role_at(self.members.get(&member)?, &member, at)?;
        let mut his = order.beside.iter().filter_map(|(by, set)| match by {
            CosignedBy::Device { device } => {
                let found = self.devices.get(device)?;
                (found.member == member).then_some((*device, &found.key, *set))
            }
            CosignedBy::Recovery { .. } => None,
        });
        let (device, ..) = his.find(|(_, key, set)| check.signed(key, order.text, set))?;
        is_admin_class(role).then_some(device)
    }

    /// Checks the signature of the first one who signed an order.
    fn given_by(
        &self,
        order: &Order<'_>,
        (place, at): At,
        check: &mut Check<'_>,
    ) -> Result<By, NoProof> {
        let not_shown = || NoProof::SignerNotShown { place };
        let (key, who) = match order.signer {
            Signer::Device(device) => {
                let found = self.devices.get(&device).ok_or_else(not_shown)?;
                let person = self.members.get(&found.member).ok_or_else(not_shown)?;
                check.hands.push(Hand { device, place, at });
                let role = check.role_at(person, &found.member, (place, at));
                let who = By::Member {
                    member: found.member,
                    role: role.ok_or_else(not_shown)?,
                    device: found.brought,
                };
                (&found.key, who)
            }
            Signer::DelegateKey(id) => {
                let given = self.delegates.get(&id).ok_or_else(not_shown)?;
                let (_, given) = given.range(..place).next_back().ok_or_else(not_shown)?;
                let is_over = given.expires.is_some_and(|expires| at >= expires);
                if is_over || !given.ops.contains(&order.op.name()) {
                    return Err(NoProof::NoRight { place });
                }
                (&given.key, By::Service)
            }
            Signer::Recovery { member, way } => {
                // A new set of ways can wait, and until it counts the one before it is good. Which one was good
                // the storage has to choose, and the members check it. For an entry that this device has not read, the set
                // that it has read last says more: an older set is good for nothing, and neither is a way that is barred.
                let read = match &check.roles {
                    RolesBy::Orders(orders) if !orders.has_read(place) => orders.ways_of(&member),
                    RolesBy::Orders(_) | RolesBy::Rows(_) => None,
                };
                let is_stop = matches!(order.op, Op::Stop { .. });
                let is_good_for_nothing = |set: ChainSeq, key: &SignerPublic| {
                    read.is_some_and(|(read, signed)| {
                        set < read.log_seq || (!is_stop && is_barred(read, way, key, signed))
                    })
                };
                let sets = self.ways.get(&(member, way)).ok_or_else(not_shown)?;
                let mut sets = sets.range(..place).rev().peekable();
                if sets.peek().is_none() {
                    return Err(not_shown());
                }
                let mut his =
                    sets.filter(|(_, (key, _))| check.signed(key, order.text, order.first));
                return match his.next() {
                    Some((set, (key, _))) if is_good_for_nothing(*set, key) => {
                        Err(NoProof::NoRight { place })
                    }
                    Some((_, (_, brought))) => Ok(By::Way(member, *brought)),
                    None => Err(NoProof::BadSignature { place }),
                };
            }
            // The payment service says what is paid for and lets nobody in.
            Signer::PaymentsKey => return Err(NoProof::NoRight { place }),
        };
        if check.signed(key, order.text, order.first) {
            Ok(who)
        } else {
            Err(NoProof::BadSignature { place })
        }
    }

    fn invite(
        &mut self,
        place: ChainSeq,
        who: &By,
        member: MemberId,
        mut person: Person,
        groups: &BTreeSet<GroupId>,
    ) -> Result<(), NoProof> {
        let no_right = NoProof::NoRight { place };
        let inviter = match who {
            By::Member { member, role, .. } => {
                // Whoever administrates single groups brings somebody into one of them.
                let is_scoped = *role == Role::GroupAdmin;
                if !signs(OpName::MemberInvite, *role) || (is_scoped && groups.is_empty()) {
                    return Err(no_right);
                }
                Some(*member)
            }
            By::Service => None,
            By::Way(..) => return Err(no_right),
        };
        let is_plain = |role: &Role| matches!(role, Role::Member | Role::Guest);
        if !person.roles.values().all(is_plain) {
            return Err(no_right);
        }
        if self.members.contains_key(&member) {
            return Err(NoProof::DoesNotFit { place });
        }
        if let Some(invitation) = &mut person.invitation {
            invitation.inviter = inviter;
        }
        self.members.insert(member, person);
        for group in groups {
            self.direct(member, *group).made(place, PLAIN_MEMBER);
        }
        Ok(())
    }

    /// The role of a member against whom an order is checked, where no row says how it ended.
    ///
    /// Example: an administrator lets a second laptop in for the owner. The members refuse that, so the laptop has no row.
    /// Where there are no rows, this is the only thing that keeps such a laptop out.
    fn stands(&self, member: MemberId, at: At, check: &Check<'_>) -> Option<Role> {
        match &check.roles {
            RolesBy::Rows(_) => None,
            RolesBy::Orders(_) => check.role_at(self.members.get(&member)?, &member, at),
        }
    }

    /// Since when somebody has had, without a break, a role that stands above `against`. `None`: before the entry at `place`
    /// he had none, or nobody has shown it.
    ///
    /// The log keeps the same as `Member::in_role` and `Member::admin_since`. What this device has not read of it is taken out
    /// of the orders. An order without a passkey waits for a day, and here its seven days begin with the order itself.
    pub(crate) fn since_when(
        &self,
        orders: &Orders<'_>,
        id: &MemberId,
        (against, place): (Role, ChainSeq),
    ) -> Option<InRole> {
        let read = orders
            .own
            .and_then(|(team, newest)| Some((team.member(id)?, newest)));
        let known = read.filter(|(member, _)| stands_above(member.role, against));
        let mut since = known.map(|(member, _)| match against {
            Role::Owner => member.in_role,
            Role::Admin | Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => {
                member.admin_since
            }
        });
        let is_later = |at: ChainSeq| read.is_none_or(|(_, newest)| newest < at) && at < place;
        for (at, role) in &self.members.get(id)?.roles {
            if !is_later(*at) {
                continue;
            }
            since = match since {
                _ if !stands_above(*role, against) => None,
                Some(since) => Some(since),
                None if *at == ChainSeq::MIN => Some(InRole::FromTheStart),
                None => self.entries.get(at).map(|link| InRole::Since(link.time)),
            };
        }
        since
    }

    /// Whether the signer of an order about somebody else's devices has his role for long enough. He is asked only where no
    /// row says how the order ended, and not about an entry that this device has read in the log.
    pub(crate) fn is_long_in_the_role(
        &self,
        entry: &RawEntry,
        who: &By,
        (member, stands): (MemberId, Option<Role>),
        check: &Check<'_>,
    ) -> bool {
        let (place, time) = check.at(entry);
        match (&check.roles, who, stands) {
            (RolesBy::Orders(orders), By::Member { member: by, .. }, Some(stands))
                if *by != member && !orders.has_read(place) =>
            {
                let since = self.since_when(orders, by, (stands, place));
                since.is_some_and(|since| is_long_enough(since, time))
            }
            (RolesBy::Orders(_) | RolesBy::Rows(_), _, _) => true,
        }
    }

    fn may_let_in(
        &self,
        place: ChainSeq,
        who: &By,
        (member, stands): (MemberId, Option<Role>),
        device: DeviceId,
        key: &SignerPublic,
    ) -> Result<(), NoProof> {
        let may = match who {
            By::Member {
                member: by, role, ..
            } => {
                let is_above = stands.is_none_or(|stands| at_most(stands, *role));
                *by == member || (signs(OpName::DeviceAdd, *role) && is_above)
            }
            By::Way(of, _) => *of == member,
            By::Service => false,
        };
        if !may {
            return Err(NoProof::NoRight { place });
        }
        let has_joined = |person: &Person| person.joined.is_some();
        // A device that waits is let in a second time when somebody higher says yes to it.
        let is_the_same = |known: &Machine| known.member == member && known.key == *key;
        if self.members.get(&member).is_some_and(has_joined)
            && self.devices.get(&device).is_none_or(is_the_same)
        {
            Ok(())
        } else {
            Err(NoProof::DoesNotFit { place })
        }
    }

    fn give_role(
        &mut self,
        place: ChainSeq,
        who: &By,
        (member, stands): (MemberId, Option<Role>),
        (new, scope): (Role, Option<GroupId>),
    ) -> Result<(), NoProof> {
        let may = match who {
            By::Member {
                member: by, role, ..
            } => {
                *by != member
                    && signs(OpName::MemberRole, *role)
                    && role_assignable(*role, new)
                    && stands.is_none_or(|stands| role_touchable(*role, stands))
            }
            By::Service | By::Way(..) => false,
        };
        if !may {
            return Err(NoProof::NoRight { place });
        }
        let person = self.members.get_mut(&member);
        let person = person.ok_or(NoProof::DoesNotFit { place })?;
        person.roles.insert(place, new);
        person.scopes.insert(place, scope);
        Ok(())
    }

    /// An order about a group. With rows it is enough that a member of the account has signed it: whether it holds is
    /// said by the row under the root, and the entry only says since when. Without rows he needs the right to it.
    fn by_a_member(
        &self,
        entry: &RawEntry,
        check: &mut Check<'_>,
        asks: Asks,
    ) -> Result<(), NoProof> {
        let may = match (self.signed_by(entry, check)?, &check.roles) {
            (By::Member { .. }, RolesBy::Rows(_)) => true,
            (By::Member { member, role, .. }, RolesBy::Orders(_)) => {
                let order = (entry.op.order_in_it().name(), check.at(entry));
                self.may_order(order, (&member, role), asks)
            }
            (By::Service | By::Way(..), RolesBy::Rows(_) | RolesBy::Orders(_)) => false,
        };
        if may {
            Ok(())
        } else {
            Err(NoProof::NoRight { place: entry.seq })
        }
    }

    fn group_changed(
        &mut self,
        place: ChainSeq,
        group: GroupId,
        change: impl FnOnce(&mut GroupHeld),
    ) {
        let line = self.groups.entry(group).or_default();
        // Without an entry before it nobody knows the rest of the group, and the row says it as it is now.
        if let Some(mut held) = line.before(place).copied() {
            change(&mut held);
            line.changed(place, held);
        }
    }

    pub(crate) fn direct(&mut self, member: MemberId, group: GroupId) -> &mut Line<Direct> {
        let of_member = self.in_groups.entry(member).or_default();
        of_member.entry(group).or_default()
    }
}

/// What an invitation and `group_member` give.
const PLAIN_MEMBER: Direct = Direct::In {
    role: GroupRole::Member,
    ends: None,
};

/// Whether an entry was looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    Used,
    NotNeeded,
}

/// Whether the table of the team log lets somebody with this role sign the order for other members at all.
pub(crate) fn signs(op: OpName, role: Role) -> bool {
    row(op).signers.iter().any(|grant| grant.role == role)
}
