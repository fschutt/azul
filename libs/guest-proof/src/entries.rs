//! The first proof: the signed entries that brought somebody into an account, back to its first one.
//!
//! This is no replay of the log. Whoever may not read the log gets the few entries that he needs, with gaps
//! between them. So each entry is checked by itself: its signature with a key that an earlier entry of the
//! answer has brought in, and the right of whoever signed it, with the tables of `azlin_teamlog::authority`.
//!
//! What a few entries cannot show, and what stands for it:
//!
//! - **That nobody had taken the signer out before.** His row says it, under the signed root (`take.rs`).
//! - **How many administrators the rules of the account ask for.** The metadata group and every member check
//!   that for each entry. One administrator alone who works together with a hacked storage could show a guest
//!   a device that the members refuse. Then the row of that device is in the root that the members compare.
//! - **Whether a group administrator had the right to exactly this group.** The same.

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{CosignedBy, SignerPublic, Way};
use azlin_seams::{
    ChainSeq, DeviceId, GroupId, MemberId, MemberKind, SigAlg, SignatureVerifier, Stamp,
};
use azlin_teamlog::authority::{role_assignable, row};
use azlin_teamlog::rows::MemberRow;
use azlin_teamlog::{
    account_number, invite_hash, read_entry, GroupKind, GroupRole, InviteSecret, NotAnEntry, Op,
    OpName, RawEntry, Role, SentEntry, Signer,
};
use azlin_wire::values::Setting;
use azlin_wire::verbs::TeamEntry;

use crate::account::{Account, Delegate, Direct, GroupHeld, Invitation, Link, Machine, Person};
use crate::line::Line;
use crate::refuse::NoProof;

/// Somebody signed an entry with a device that belonged to the account before it. Whether he was still there
/// is asked once the rows are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hand {
    pub(crate) device: DeviceId,
    /// The place of the entry.
    pub(crate) place: ChainSeq,
    /// The time that he gave himself.
    pub(crate) at: Stamp,
}

/// Who signed an entry.
enum By {
    /// A member with this role, by a device of his.
    Member { member: MemberId, role: Role },
    /// A key that an administrator gave to a service.
    Service,
    /// The way back in of this member.
    Way(MemberId),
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

/// What is known while the entries of one answer are read.
pub(crate) struct Check<'a> {
    pub(crate) signatures: &'a dyn SignatureVerifier,
    /// The members of this answer by their rows.
    pub(crate) rows: BTreeMap<MemberId, MemberRow>,
    /// Who signed the entries.
    pub(crate) hands: Vec<Hand>,
}

impl Check<'_> {
    fn holds(&self, key: &SignerPublic, entry: &RawEntry, set: &[u8]) -> bool {
        let alg = SigAlg::Set(key.suite());
        let checked = self
            .signatures
            .verify(alg, key.keys(), &entry.preimage, set);
        checked.is_ok()
    }

    /// The role with which a member signed the entry at `place`. `None` when his row was never shown.
    ///
    /// The entry is not about himself, so a role that he has from this very place on is one that had to wait. It
    /// counted before the entry came.
    fn role_at(&self, person: &Person, id: &MemberId, place: ChainSeq) -> Option<Role> {
        let known = || person.row.map(|seen| seen.row);
        let row = self.rows.get(id).copied().or_else(known)?;
        person.role_after(place, &row)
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
        if self.apply(entry, check)? == Use::Used {
            self.entries.insert(
                place,
                Link {
                    hash: entry.hash,
                    prev: entry.prev,
                },
            );
        }
        Ok(())
    }

    fn apply(&mut self, entry: &RawEntry, check: &mut Check<'_>) -> Result<Use, NoProof> {
        let place = entry.seq;
        match &entry.op {
            Op::Genesis {
                owner,
                device,
                device_keys,
                random,
                ..
            } => {
                self.opened_by(entry, check, *owner, *device, device_keys.signer())?;
                if account_number(device_keys.signer(), random) != self.account {
                    return Err(NoProof::AnotherAccount { came: entry.hash });
                }
            }
            Op::MemberJoin {
                member,
                device,
                device_keys,
                secret,
                ..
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
                    row: None,
                };
                self.invite(place, &who, *member, person, groups)?;
            }
            Op::DeviceAdd {
                member,
                device,
                keys,
                ..
            } => {
                let who = self.signed_by(entry, check)?;
                self.may_let_in(place, &who, *member, *device, keys.signer())?;
                if !self.devices.contains_key(device) {
                    self.machine(place, *member, *device, keys.signer());
                }
            }
            Op::MemberRole { member, role, .. } => {
                let who = self.signed_by(entry, check)?;
                self.give_role(place, &who, *member, *role)?;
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
                let who = self.signed_by(entry, check)?;
                if !matches!(who, By::Member { member: by, .. } if by == *member) {
                    return Err(NoProof::NoRight { place });
                }
                for (way, keys) in ways {
                    let of_way = self.ways.entry((*member, *way)).or_default();
                    of_way.insert(place, keys.sign.clone());
                }
            }
            Op::GroupCreate { group, parent } => {
                self.by_a_member(entry, check)?;
                let made = GroupHeld {
                    parent: *parent,
                    kind: GroupKind::Department,
                    ends: None,
                };
                self.groups.entry(*group).or_default().made(place, made);
            }
            Op::GroupMove { group, new_parent } => {
                self.by_a_member(entry, check)?;
                self.group_changed(place, *group, |held| held.parent = Some(*new_parent));
            }
            Op::GroupKind { group, kind } => {
                self.by_a_member(entry, check)?;
                self.group_changed(place, *group, |held| held.kind = *kind);
            }
            Op::GroupState { group, ends, .. } => {
                self.by_a_member(entry, check)?;
                self.group_changed(place, *group, |held| held.ends = *ends);
            }
            Op::GroupMember {
                group,
                member,
                present: false,
            } => {
                self.by_a_member(entry, check)?;
                self.direct(*member, *group).changed(place, Direct::Out);
            }
            Op::GroupMember {
                group,
                member,
                present: true,
            } => {
                self.by_a_member(entry, check)?;
                self.direct(*member, *group).changed(place, PLAIN_MEMBER);
            }
            Op::GroupRole {
                group,
                member,
                role,
                ends,
            } => {
                self.by_a_member(entry, check)?;
                let there = Direct::In {
                    role: *role,
                    ends: *ends,
                };
                self.direct(*member, *group).changed(place, there);
            }
            // Orders that say nothing about who belongs to whom. Their signatures were not looked at, so they
            // are not kept either.
            //
            // The ones that take somebody out are among them: an order can wait, and only his row says from
            // which place on it counts.
            Op::DeviceRemove { .. }
            | Op::MemberSuspend { .. }
            | Op::MemberRemove { .. }
            | Op::MemberManaged { .. }
            | Op::MemberRekey { .. }
            | Op::PolicySet { .. }
            | Op::EscrowSet { .. }
            | Op::EscrowOpen { .. }
            | Op::AuditKeySet { .. }
            | Op::AdminQuorumSet { .. }
            | Op::Entitlement { .. }
            | Op::App { .. }
            | Op::GroupRename { .. }
            | Op::GroupRekey { .. }
            | Op::DeviceRefuse { .. }
            | Op::PasskeysSet { .. }
            | Op::Stop { .. }
            | Op::AccountDelete => return Ok(Use::NotNeeded),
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
        self.machine(place, member, device, key);
    }

    fn machine(&mut self, came: ChainSeq, member: MemberId, device: DeviceId, key: &SignerPublic) {
        let machine = Machine {
            member,
            key: key.clone(),
            came,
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
        let place = entry.seq;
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
                    person.and_then(|person| check.role_at(person, &found.member, place)),
                    Some(Role::Owner | Role::Admin)
                ),
            };
            if is_the_one && check.holds(&found.key, entry, set) {
                return Ok(Hand {
                    device: *device,
                    place,
                    at: entry.at,
                });
            }
        }
        Err(NoProof::SignerNotShown { place })
    }

    /// Checks the signature of an entry whose signer has to be there already.
    fn signed_by(&self, entry: &RawEntry, check: &mut Check<'_>) -> Result<By, NoProof> {
        let place = entry.seq;
        let not_shown = || NoProof::SignerNotShown { place };
        let (key, who) = match entry.signer {
            Signer::Device(device) => {
                let found = self.devices.get(&device).ok_or_else(not_shown)?;
                let person = self.members.get(&found.member).ok_or_else(not_shown)?;
                check.hands.push(Hand {
                    device,
                    place,
                    at: entry.at,
                });
                let who = By::Member {
                    member: found.member,
                    role: check
                        .role_at(person, &found.member, place)
                        .ok_or_else(not_shown)?,
                };
                (&found.key, who)
            }
            Signer::DelegateKey(id) => {
                let given = self.delegates.get(&id).ok_or_else(not_shown)?;
                let (_, given) = given.range(..place).next_back().ok_or_else(not_shown)?;
                let is_over = given.expires.is_some_and(|expires| entry.at >= expires);
                if is_over || !given.ops.contains(&entry.op.name()) {
                    return Err(NoProof::NoRight { place });
                }
                (&given.key, By::Service)
            }
            Signer::Recovery { member, way } => {
                // A new set of ways can wait, and until it counts the one before it is good. Which one was good
                // the storage has to choose, and the members check it.
                let sets = self.ways.get(&(member, way)).ok_or_else(not_shown)?;
                let mut sets = sets.range(..place).rev().peekable();
                if sets.peek().is_none() {
                    return Err(not_shown());
                }
                let is_his =
                    |(_, key): &(&ChainSeq, &SignerPublic)| check.holds(key, entry, &entry.sig);
                return match sets.find(is_his) {
                    Some(_) => Ok(By::Way(member)),
                    None => Err(NoProof::BadSignature { place }),
                };
            }
            // The payment service says what is paid for and lets nobody in.
            Signer::PaymentsKey => return Err(NoProof::NoRight { place }),
        };
        if check.holds(key, entry, &entry.sig) {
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
            By::Member { member, role } => {
                // Whoever administrates single groups brings somebody into one of them.
                let is_scoped = *role == Role::GroupAdmin;
                if !signs(OpName::MemberInvite, *role) || (is_scoped && groups.is_empty()) {
                    return Err(no_right);
                }
                Some(*member)
            }
            By::Service => None,
            By::Way(_) => return Err(no_right),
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

    fn may_let_in(
        &self,
        place: ChainSeq,
        who: &By,
        member: MemberId,
        device: DeviceId,
        key: &SignerPublic,
    ) -> Result<(), NoProof> {
        let may = match who {
            By::Member { member: by, role } => *by == member || signs(OpName::DeviceAdd, *role),
            By::Way(of) => *of == member,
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
        member: MemberId,
        new: Role,
    ) -> Result<(), NoProof> {
        let may = match who {
            By::Member { member: by, role } => {
                *by != member && signs(OpName::MemberRole, *role) && role_assignable(*role, new)
            }
            By::Service | By::Way(_) => false,
        };
        if !may {
            return Err(NoProof::NoRight { place });
        }
        let person = self.members.get_mut(&member);
        let person = person.ok_or(NoProof::DoesNotFit { place })?;
        person.roles.insert(place, new);
        Ok(())
    }

    /// An order about a group. It is enough that a member of the account has signed it: whether it holds is
    /// said by the row under the root, and the entry only says since when.
    fn by_a_member(&self, entry: &RawEntry, check: &mut Check<'_>) -> Result<(), NoProof> {
        match self.signed_by(entry, check)? {
            By::Member { .. } => Ok(()),
            By::Service | By::Way(_) => Err(NoProof::NoRight { place: entry.seq }),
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
fn signs(op: OpName, role: Role) -> bool {
    row(op).signers.iter().any(|grant| grant.role == role)
}
