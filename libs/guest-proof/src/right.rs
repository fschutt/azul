//! Whether a right has ended, and who ended it (planning/architecture.md section 7.5).
//!
//! A server says to Anna's laptop "you are out, delete everything". On the word of a server the laptop closes and keeps
//! what it has. It deletes only when it reads this in the signed entry of somebody who may order it. So behind `revoked`
//! comes a [`RightProof`]:
//!
//! ```text
//!  the first entry ──► Carl is invited ──► Carl joins with his phone ──► Carl becomes an administrator ──► Carl takes
//!  of the account                                                                                       the laptop out
//! ```
//!
//! Each entry is signed with a key that an entry before it has brought in, and whoever signed it had the right to do so.
//! The number of the account is made of the key in the first entry, so nobody can begin with an account of his own.
//!
//! The rights are asked of the same tables as everywhere (`azlin_teamlog::authority`), in the same check as for a guest
//! (`entries.rs`).
//!
//! ## What the device knows itself
//!
//! Nearly every device that is taken out has read the log before. [`OwnLog`] holds that, and it counts for every place up
//! to which it was read. Example: Eve was an administrator until March, and the laptop was online in April. An order that
//! Eve signs in May with her old phone does nothing, whatever a hacked server leaves out of the proof.
//!
//! What the log has asked about an entry, the entry alone does not show. So for an entry that the device has not read, it
//! asks more:
//!
//! - **An order against an administrator needs people whom the device knows.** Where the rules ask for two, it counts only
//!   owners and administrators of its own log. Example: Eve makes a friend an administrator, and both sign.
//! - **A device belongs to whoever has brought it.** Eve lets in "a new telephone of Carl". What it signs is not Carl's
//!   word, unless he says yes with a passkey that this device knows ([`Brought`]).
//! - **Whoever takes a role gets its power after seven days**, as in the log (`azlin_teamlog::counts_in_the_order`).
//! - **Whoever signs writes any time into his entry.** An entry that the device has not read came after the newest signed
//!   head that it has seen, whatever stands in it.
//!
//! ## What a proof cannot show
//!
//! A server that somebody has taken over can leave out an entry that the device has not read either. Alone it achieves
//! nothing with that, because it cannot sign one of the entries. Together with somebody else it can:
//!
//! - **with a former administrator:** it hides that he was let go, when the device was offline since then;
//! - **with one administrator, where the rules ask for two:** when the device has read nothing of the log. The administrator
//!   can also give the role to a friend, and a week after the last signed head that the device has seen the friend takes out
//!   somebody who is no administrator. He could do that himself;
//! - **with an order that somebody stopped before it counted:** it hides the `stop`;
//! - **with a program on the computer of an administrator:** it gives an order the time of yesterday. So an order to delete
//!   without a passkey that this device knows counts a day after the device has read it, by its own clock ([`Disk`]).
//!   In that day everybody can see it;
//! - **with an administrator of one group:** he takes somebody out who is in none of his groups, or into one of them who
//!   belongs to another department. The groups of that person are not shown. No file is deleted by the one, and by the
//!   other he gets nothing that the administrator could not give away himself.
//!
//! In every other doubt the answer is "not shown". Then the device stays closed and keeps everything.

use std::collections::BTreeSet;
use std::fmt;

use azlin_chain::{Fresh, Proven, SeenHead, SpaceHead, TeamHead};
use azlin_regbase::{Beside, CosignedBy, EntryRead, Place, ReadList};
use azlin_seams::{
    AccountId, ChainSeq, DeviceId, Hash48, MemberId, MemberKind, SignatureVerifier, SpaceId, Stamp,
};
use azlin_spaces::SpaceState;
use azlin_teamlog::authority::row;
use azlin_teamlog::roles::{at_most, is_admin_class};
use azlin_teamlog::{
    Counts, Member, MemberState, Op, PasskeyParty, RawEntry, Role, TeamState, Which, Wipe,
    AN_OWNER_CAN_SAY_NO, BEFORE_THE_ACCOUNT_IS_DELETED,
};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{RightProof, TeamEntry};

use crate::account::{Account, Brought};
use crate::entries::{as_read, is_long_enough, read, signs, By, Check, Orders, RolesBy};
use crate::order::order_of;
use crate::refuse::NoProof;

/// Whom a proof has to be about.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Reader::out_of_the_account`, `show_out`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Me {
    /// The device that asks.
    pub device: DeviceId,
    /// Whose device it is.
    pub member: MemberId,
}

/// The two signed heads of a proof about a space. A [`Fresh`] one was checked against the keys of the metadata group and
/// is at most 10 minutes old, and there is no other way to get one.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `Reader::who_made`, `Reader::out_of_a_space`.
#[derive(Clone, Copy, Debug)]
pub struct Heads<'a> {
    /// The end of the log of the team.
    pub team: Fresh<'a, TeamHead>,
    /// The end of the member list of the space.
    pub space: Fresh<'a, SpaceHead>,
}

/// The log of the team as this device has read and checked it.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Reader`.
#[derive(Clone, Copy)]
pub struct OwnLog<'a> {
    /// The team after the last entry that was read.
    pub team: &'a TeamState,
    /// The hashes of the entries.
    pub log: &'a dyn ReadList,
    /// When the servers signed the newest head with which it was read. Every entry that is not in it came later.
    pub signed: Stamp,
}

/// The member list of a space as this device has read and checked it.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Reader`.
#[derive(Clone, Copy)]
pub struct OwnList<'a> {
    /// The list after the last entry that was read.
    pub space: &'a SpaceState,
    /// The hashes of the entries.
    pub log: &'a dyn ReadList,
}

/// Whoever checks a proof, and what he knows without the server.
///
/// Example: a laptop hears `revoked`. It checks the signature under the head, and then
/// `reader.out_of_the_account(&me, &proof, head)`. The answer names who took it out, and what happens to the disk.
///
/// Implements planning/architecture.md section 7.5 and section 5.12.
///
/// Caller: the client (`libs/storage-client/src/proof.rs`), and the node before it sends a proof.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    /// The account of the team, or the one that has the space. A guest is of another one.
    pub account: AccountId,
    /// The signatures of people and devices.
    pub signatures: &'a dyn SignatureVerifier,
    /// `None`: this device may not read the log of the team, or never did.
    pub own: Option<OwnLog<'a>>,
    /// The member list of the space as this device has read it. `None`: as above.
    pub list: Option<OwnList<'a>>,
    /// For which programs our passkeys are made. `None`: this program cannot check one.
    pub passkeys: Option<&'a PasskeyParty>,
}

impl fmt::Debug for Reader<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Reader({}, own log: {}, own list: {})",
            self.account,
            self.own.is_some(),
            self.list.is_some()
        )
    }
}

/// Who gave an order.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Out`; the window that says who took this device out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderedBy {
    /// This member, with one of his devices.
    Member(MemberId),
    /// The person herself, with the code on her paper or with her contacts.
    WayBack,
    /// A service that got a key for it. Example: the program for the staff of the company locks Bob.
    Service,
}

/// What a device does with the files on its disk.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `What::Device`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disk {
    /// It keeps them, closed.
    Keep,
    /// It deletes them. A person has ordered that with a passkey that this device has read about before.
    Erase,
    /// It deletes them a day after it has read this order for the first time, by its own clock, when a new proof still
    /// says so then. Nobody has shown this device that a person gave the order: it came without a passkey, or with one
    /// that is newer than what the device has read. A program on the computer of an administrator can do that too.
    EraseInADay,
}

/// What has ended.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Out`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// This device was taken out.
    Device {
        /// What happens to the files.
        disk: Disk,
    },
    /// The member was taken out, with every device.
    Member,
    /// The member was locked out. That can be taken back, so the device keeps its files and its keys and asks again.
    Suspended,
    /// The whole account was deleted.
    Account,
}

/// Somebody was taken out of an account, and that is shown.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Out {
    /// The signed entry that says so.
    pub entry: Place,
    /// Who ordered it.
    pub by: OrderedBy,
    /// When, by the clock of whoever ordered it.
    pub at: Stamp,
    /// What it says.
    pub what: What,
}

/// Where the lists end. A device has it from the signed heads, and the node from what it has read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ends {
    pub(crate) team: Place,
    pub(crate) space: Option<Place>,
    /// The time of the head.
    pub(crate) now: Stamp,
}

/// The entries of a proof about the team, once each was checked.
pub(crate) struct ReadTeam<'a> {
    pub(crate) account: Account,
    pub(crate) check: Check<'a>,
    out: Option<Out>,
}

/// The entries of one list in their order. Each stands before the head, and none beside another one.
pub(crate) struct Walk<'a> {
    pub(crate) end: Place,
    /// What the device has read of this list.
    pub(crate) own: Option<&'a dyn ReadList>,
    pub(crate) before: Option<(ChainSeq, Hash48)>,
}

impl Walk<'_> {
    /// `place` is where the next entry says that it stands, and `prev` the hash of the one before it.
    pub(crate) fn next(&mut self, place: Place, prev: Hash48) -> Result<(), NoProof> {
        let Place {
            seq,
            hash,
            restores,
        } = place;
        let goes_up = self.before.is_none_or(|(before, _)| before < seq);
        if !goes_up || seq > self.end.seq || restores > self.end.restores {
            return Err(NoProof::OutOfOrder { place: seq });
        }
        let two_histories = NoProof::TwoHistories { place: seq };
        let follows =
            |(before, hash): (ChainSeq, Hash48)| before.next() != Some(seq) || hash == prev;
        if !self.before.is_none_or(follows) || (seq == self.end.seq && hash != self.end.hash) {
            return Err(two_histories);
        }
        if let Some(own) = self.own {
            match own.entry(seq) {
                EntryRead::Hash(known) if known == hash => {}
                // After a restore the same numbers are given again, and this device has not read that yet.
                EntryRead::Hash(_) if restores > own.restores() => {}
                EntryRead::Hash(_) => return Err(two_histories),
                EntryRead::NotReadYet => {}
                EntryRead::NotKnown => return Err(NoProof::OwnLogNotRead),
            }
        }
        self.before = Some((seq, hash));
        Ok(())
    }
}

impl<'a> Reader<'a> {
    /// Checks the proof behind `revoked`: this device, its member or the whole account was taken out by somebody who may
    /// do that.
    ///
    /// Example: a hacked server tells all computers of a company in one night to delete everything. It has no entry that an
    /// administrator signed, so each of them hears an error here and keeps its files.
    ///
    /// How old the head is does not matter. A device that is out gets no other answer than `revoked`, so it can ask nobody
    /// what time it is. And an old head says the same as a new one: no device that was taken out ever comes back. An order
    /// that waits is counted by the time of the head, so an old one makes a wait longer and never shorter.
    ///
    /// Only a member who was locked out ([`What::Suspended`]) can be let in again, and an old head does not say that. So
    /// this device closes, throws no file and no key away, and asks again when it starts the next time.
    ///
    /// # Errors
    ///
    /// [`NoProof`]. The device closes, keeps everything and asks another server. [`NoProof::who_is_wrong`] says whether
    /// this one has lied.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: the client, after `revoked`.
    pub fn out_of_the_account(
        &self,
        me: &Me,
        proof: &RightProof,
        head: Proven<'_, TeamHead>,
    ) -> Result<Out, NoProof> {
        let ends = self.end_of_the_team(proof, &head)?;
        self.out(me, proof.team.as_slice(), &ends)
    }

    pub(crate) fn out(&self, me: &Me, sent: &[TeamEntry], ends: &Ends) -> Result<Out, NoProof> {
        let team = self.team(sent, ends, Some(me))?;
        team.out.ok_or(NoProof::NotAsked)
    }

    /// Where the log of the team ends by the head. It has to be the one of this proof, about this account, and not older than
    /// what this device has read.
    fn end_of_the_team(&self, proof: &RightProof, head: &TeamHead) -> Result<Ends, NoProof> {
        if head != proof.team_head.told() {
            return Err(NoProof::HeadNotSigned);
        }
        if head.account != self.account {
            return Err(NoProof::OtherAccount);
        }
        if let Some(read) = self.own.and_then(|own| own_place(own.team)) {
            goes_on(read, head.place)?;
        }
        Ok(Ends {
            team: head.place,
            space: None,
            now: head.signed,
        })
    }

    /// The same for both lists.
    pub(crate) fn ends(
        &self,
        proof: &RightProof,
        heads: &Heads<'_>,
        space: SpaceId,
    ) -> Result<Ends, NoProof> {
        let ends = self.end_of_the_team(proof, &heads.team)?;
        let Setting::Is(sent) = &proof.space_head else {
            return Err(NoProof::NotAsked);
        };
        let head = *heads.space;
        if head != *sent.told() {
            return Err(NoProof::HeadNotSigned);
        }
        if head.account != self.account || head.space != space {
            return Err(NoProof::OtherAccount);
        }
        let own = self.list.filter(|own| own.space.id() == space);
        if let Some((own, newest)) = own.and_then(|own| Some((own, own.space.chain_head()?))) {
            let read = Place {
                seq: newest.seq,
                hash: newest.hash,
                restores: own.log.restores(),
            };
            goes_on(read, head.place)?;
        }
        Ok(Ends {
            space: Some(head.place),
            ..ends
        })
    }

    /// Checks the entries of the log of the team, from the first one of the account on. With `me` it looks for the order
    /// that took this one out.
    pub(crate) fn team(
        &self,
        sent: &[TeamEntry],
        ends: &Ends,
        me: Option<&Me>,
    ) -> Result<ReadTeam<'a>, NoProof> {
        let mut entries = Vec::with_capacity(sent.len());
        for (number, sent) in sent.iter().enumerate() {
            entries.push(read(sent).map_err(|_not_an_entry| NoProof::NotAnEntry { number })?);
        }
        // The number of the account is made of the key in its first entry, and `Account` compares that.
        let first = entries.first().ok_or(NoProof::NotAsked)?;
        let mut team = ReadTeam {
            account: Account::new(self.account, first.hash),
            check: Check {
                signatures: self.signatures,
                roles: RolesBy::Orders(self.orders(ends)),
                hands: Vec::new(),
            },
            out: None,
        };
        let mut walk = Walk {
            end: ends.team,
            own: self.own.map(|own| own.log),
            before: None,
        };
        for entry in &entries {
            if entry.account != self.account {
                return Err(NoProof::AnotherAccount { came: entry.hash });
            }
            walk.next(place_of(entry), entry.prev)?;
            match (me, entry.op.order_in_it()) {
                (Some(me), op) if what_ends(op, me).is_some() => {
                    team.out = Some(self.ended(&mut team, entry, me, ends)?);
                }
                (Some(_), Op::Stop { entry: stopped }) => {
                    self.stopped(&mut team, entry, stopped)?
                }
                (Some(_) | None, _) => team.account.entry(entry, &mut team.check)?,
            }
        }
        for hand in &team.check.hands {
            let by = (hand.device, hand.place);
            self.was_there(&team.account, by, Some(hand.at), ends)?;
        }
        Ok(team)
    }

    /// The own log, when it speaks of the same places as the head. After a restore the numbers of the entries that it took
    /// away are given again, and somebody whose removal was among them is there again.
    pub(crate) fn own_until(&self, ends: &Ends) -> Option<OwnLog<'a>> {
        self.own
            .filter(|own| own.team.tip().epoch() == ends.team.restores)
    }

    fn orders(&self, ends: &Ends) -> Orders<'a> {
        let own = self.own_until(ends);
        let seen = |own: OwnLog<'a>| {
            let place = own_place(own.team)?;
            Some(SeenHead {
                place,
                times: own.team.tip().times(),
                signed: own.signed,
            })
        };
        Orders {
            own: own.and_then(|own| Some((own.team, own.team.head()?.seq))),
            seen: self.own.and_then(seen),
            now: ends.now,
        }
    }

    /// The order that took this one out. It counts when its signer may give it.
    fn ended(
        &self,
        team: &mut ReadTeam<'_>,
        entry: &RawEntry,
        me: &Me,
        ends: &Ends,
    ) -> Result<Out, NoProof> {
        let ReadTeam { account, check, .. } = team;
        let (place, came) = check.at(entry);
        let order = entry.order_in_it();
        let what = what_ends(order.op, me).ok_or(NoProof::NotAsked)?;
        let by = account.signed_by(entry, check)?;
        let device = account.devices.get(&me.device);
        if device.is_none_or(|device| device.member != me.member) {
            return Err(NoProof::NotAsked);
        }
        let person = account.members.get(&me.member).ok_or(NoProof::NotAsked)?;
        let stands = check
            .role_at(person, &me.member, (place, came))
            .ok_or(NoProof::NotAsked)?;
        let op = order.op.name();
        let is_above = |role: Role| signs(op, role) && at_most(stands, role);
        let may = match (&what, &by) {
            (Ended::Device(_), By::Member { member, role, .. }) => {
                *member == me.member || is_above(*role)
            }
            (Ended::Member | Ended::Suspended, By::Member { role, .. }) => is_above(*role),
            (Ended::Account, By::Member { role, .. }) => signs(op, *role),
            (Ended::Device(_), By::Way(member, _)) => *member == me.member,
            (Ended::Member | Ended::Suspended, By::Service) => {
                row(op).delegable && stands != Role::Owner
            }
            (Ended::Device(_) | Ended::Account, By::Service)
            | (Ended::Member | Ended::Suspended | Ended::Account, By::Way(..)) => false,
        };
        // Whose role has to be above that of the one whom it is about.
        let subject = match what {
            Ended::Account => None,
            Ended::Device(_) | Ended::Member | Ended::Suspended => Some((me.member, stands)),
        };
        if !may || !is_long_in_the_role(account, check, (entry, what, &by), subject) {
            return Err(NoProof::NoRight { place });
        }
        let by_himself = match by {
            By::Member { member, device, .. } => {
                member == me.member && self.is_his_word(&member, device, entry)
            }
            By::Way(member, way) => member == me.member && way == Brought::ByHimself,
            By::Service => false,
        };
        let asks_for_more = match what {
            Ended::Account => true,
            Ended::Device(_) | Ended::Member | Ended::Suspended => {
                !by_himself && is_admin_class(stands)
            }
        };
        let mut people = self.people(account, check, (entry, what, &by), (subject, ends))?;
        let needed = if asks_for_more {
            let read_it = check.has_read(place);
            people.retain(|id| read_it || self.is_known_above(id, subject, (place, came)));
            self.needed(subject)
        } else {
            1
        };
        if asks_for_more && people.len() < needed {
            return Err(NoProof::NoRight { place });
        }
        // Some orders wait, and until then somebody can stop them.
        let waits = match what {
            Ended::Account => Some(BEFORE_THE_ACCOUNT_IS_DELETED),
            Ended::Member | Ended::Suspended if stands == Role::Owner => Some(AN_OWNER_CAN_SAY_NO),
            Ended::Device(_) | Ended::Member | Ended::Suspended => None,
        };
        let gone = ends.now.elapsed_since(came);
        if waits.is_some_and(|wait| gone.is_none_or(|gone| gone < wait)) {
            return Err(NoProof::NoRight { place });
        }
        Ok(Out {
            entry: place_of(entry),
            by: match by {
                By::Member { member, .. } => OrderedBy::Member(member),
                By::Way(..) => OrderedBy::WayBack,
                By::Service => OrderedBy::Service,
            },
            at: order.at,
            what: match what {
                Ended::Device(Wipe::Keep) => What::Device { disk: Disk::Keep },
                Ended::Device(Wipe::Erase) => {
                    let seen = people.iter().filter(|id| self.used_a_passkey(id, entry));
                    What::Device {
                        disk: if seen.count() >= needed {
                            Disk::Erase
                        } else {
                            Disk::EraseInADay
                        },
                    }
                }
                Ended::Member => What::Member,
                Ended::Suspended => What::Suspended,
                Ended::Account => What::Account,
            },
        })
    }

    /// Whether this is the word of the member himself: he has brought the device that signed, or he said yes with a passkey
    /// that this device knows.
    ///
    /// Example: Carl has lost his laptop, and an administrator let in a new one for him. With that he orders the lost one to
    /// delete everything. His finger says that it is Carl.
    fn is_his_word(&self, member: &MemberId, device: Brought, entry: &RawEntry) -> bool {
        match device {
            Brought::ByHimself => true,
            Brought::ByAnother => self.used_a_passkey(member, entry),
        }
    }

    /// Whether this device has read in the log that somebody is an owner or an administrator who stands above the one whom an
    /// order is about. A device that has read nothing goes by the proof alone.
    fn is_known_above(
        &self,
        id: &MemberId,
        subject: Option<(MemberId, Role)>,
        at: (ChainSeq, Stamp),
    ) -> bool {
        let Some(own) = self.own else {
            return true;
        };
        as_read(own.team, id, at).is_some_and(|(_, read)| {
            read.state == MemberState::Active
                && is_admin_class(read.role)
                && subject.is_none_or(|(_, stands)| at_most(stands, read.role))
        })
    }

    /// The people whose signatures count for an order: whoever signed it, and every owner or administrator beside him who
    /// stands above the one whom it is about, for long enough.
    fn people(
        &self,
        account: &Account,
        check: &Check<'_>,
        (entry, what, by): (&RawEntry, Ended, &By),
        (subject, ends): (Option<(MemberId, Role)>, &Ends),
    ) -> Result<BTreeSet<MemberId>, NoProof> {
        let is_person = |id: &MemberId| {
            let person = account.members.get(id);
            person.is_some_and(|person| person.kind == MemberKind::Person)
        };
        let at = check.at(entry);
        let mut people = BTreeSet::new();
        if let By::Member { member, device, .. } = by {
            let is_he = |id: &MemberId| is_person(id) && self.is_his_word(id, *device, entry);
            people.extend(Some(*member).filter(is_he));
        }
        let order = order_of(entry)?;
        for (who, set) in &order.beside {
            let CosignedBy::Device { device } = who else {
                continue;
            };
            let Some(found) = account.devices.get(device) else {
                continue;
            };
            let (member, brought) = (found.member, found.brought);
            let role = account.members.get(&member);
            let role = role.and_then(|person| check.role_at(person, &member, at));
            let is_above = role.is_some_and(|role| {
                let he = By::Member {
                    member,
                    role,
                    device: brought,
                };
                is_admin_class(role)
                    && subject.is_none_or(|(id, stands)| id != member && at_most(stands, role))
                    && is_long_in_the_role(account, check, (entry, what, &he), subject)
            });
            let was_there = || self.was_there(account, (*device, at.0), Some(at.1), ends);
            if is_above
                && is_person(&member)
                && self.is_his_word(&member, brought, entry)
                && check.signed(&found.key, order.text, set)
                && was_there().is_ok()
            {
                people.insert(member);
            }
        }
        Ok(people)
    }

    /// How many people have to sign an order that is about this one, by what this device has read last: as many as the
    /// rules of the account say, and never more than there were who could sign.
    ///
    /// When the rule was made softer since then, an order that counts is not shown here. The device stays closed then and
    /// keeps its files.
    fn needed(&self, subject: Option<(MemberId, Role)>) -> usize {
        let Some(own) = self.own else {
            return 1;
        };
        let could = |member: &&Member| {
            member.kind == MemberKind::Person
                && member.state == MemberState::Active
                && is_admin_class(member.role)
                && subject.is_none_or(|(id, stands)| {
                    member.id != id && (stands != Role::Owner || member.role == Role::Owner)
                })
        };
        let could = own.team.members().filter(could).count().max(1);
        usize::from(own.team.policy().admin_quorum.get()).min(could)
    }

    /// Whether this member said yes to the entry with a passkey that the own log lists for him.
    fn used_a_passkey(&self, member: &MemberId, entry: &RawEntry) -> bool {
        let (Some(own), Some(party)) = (self.own, self.passkeys) else {
            return false;
        };
        let Some(member) = own.team.member(member) else {
            return false;
        };
        // Also when somebody else has put the order in: they said yes to the order.
        let order = entry.order_in_it().hash;
        entry.passkeys.iter().any(|answer| {
            let key = member.passkeys.get(&answer.passkey);
            key.is_some_and(|key| key.said_yes(answer, order.as_bytes(), party).is_ok())
        })
    }

    /// Somebody has stopped an order before it counted. That a device is out is never stopped, and that it deletes its
    /// files is.
    fn stopped(
        &self,
        team: &mut ReadTeam<'_>,
        entry: &RawEntry,
        stopped: &Place,
    ) -> Result<(), NoProof> {
        match team.account.signed_by(entry, &mut team.check)? {
            By::Member { .. } | By::Way(..) => {}
            By::Service => return Err(NoProof::NoRight { place: entry.seq }),
        }
        if let Some(out) = &mut team.out {
            let is_this = out.entry.seq == stopped.seq && out.entry.hash == stopped.hash;
            if let (true, What::Device { disk }) = (is_this, &mut out.what) {
                *disk = Disk::Keep;
            }
        }
        Ok(())
    }

    /// Whoever signed was there before the entry at `place`, as far as this device has read the log itself. `at` is the time
    /// at which it came; an entry of a space has none, and `place` is then the one after the last that its signer had read.
    pub(crate) fn was_there(
        &self,
        account: &Account,
        (device, place): (DeviceId, ChainSeq),
        at: Option<Stamp>,
        ends: &Ends,
    ) -> Result<(), NoProof> {
        let not_shown = NoProof::SignerNotShown { place };
        let Some(machine) = account.devices.get(&device) else {
            return Err(not_shown);
        };
        if machine.came >= place {
            return Err(not_shown);
        }
        let own = self.own_until(ends);
        let Some((own, newest)) = own.and_then(|own| Some((own, own.team.head()?.seq))) else {
            return Ok(());
        };
        let before = place.get().checked_sub(1).map(ChainSeq::new);
        let until = before.map_or(newest, |before| before.min(newest));
        let Ok(then) = own.team.at_place(until) else {
            return Err(NoProof::OwnLogNotRead);
        };
        match then.device(&device) {
            Some(found) if found.member != machine.member => {
                return Err(NoProof::TwoHistories {
                    place: machine.came,
                })
            }
            Some(found) if *found.keys.signer() != machine.key => {
                return Err(NoProof::TwoHistories {
                    place: machine.came,
                })
            }
            Some(found) => match found.counts(ends.now) {
                Counts::Yes => {}
                Counts::NotBefore(_) => return Err(NoProof::NoRight { place }),
                Counts::No => return Err(NoProof::SignerWasOut { place }),
            },
            // The device has read further than the entry that is said to have brought it in.
            None if machine.came <= until => {
                return Err(NoProof::TwoHistories {
                    place: machine.came,
                })
            }
            None => {}
        }
        // The entry came after the one at that place, whatever time it gives itself. When its signer had read more than this
        // device, it came after the newest head that this device has seen, too.
        let has_read_more = before.is_some_and(|before| before > newest);
        let earliest = if has_read_more {
            own.signed.max(then.stamp())
        } else {
            then.stamp()
        };
        let at = at.map_or(earliest, |at| at.max(earliest));
        match then.member_at(&machine.member, at).map(|it| it.state) {
            Some(MemberState::Suspended | MemberState::Removed) => {
                Err(NoProof::SignerWasOut { place })
            }
            // Invited when this device read the log, and he can have joined since then.
            Some(MemberState::Invited | MemberState::Pending | MemberState::Active) | None => {
                Ok(())
            }
        }
    }
}

/// Whether the signer has his role for long enough, by the same rules as in the log. Whoever takes out a device of somebody
/// else has it for seven days. Whoever takes out or locks an administrator has it for seven days, or for longer than that one.
/// `subject` is whom the order is about, with his role.
fn is_long_in_the_role(
    account: &Account,
    check: &Check<'_>,
    (entry, what, by): (&RawEntry, Ended, &By),
    subject: Option<(MemberId, Role)>,
) -> bool {
    // As many people as the rules ask for sign that the account is deleted, and then it waits for two weeks.
    let Some((id, stands)) = subject else {
        return true;
    };
    match what {
        Ended::Device(_) => {
            return account.is_long_in_the_role(entry, by, (id, Some(stands)), check);
        }
        Ended::Member | Ended::Suspended if is_admin_class(stands) => {}
        Ended::Member | Ended::Suspended | Ended::Account => return true,
    }
    let (place, came) = check.at(entry);
    match (&check.roles, by) {
        (RolesBy::Orders(orders), By::Member { member, .. }) if !check.has_read(place) => {
            let his = account.since_when(orders, &id, (stands, place));
            let since = account.since_when(orders, member, (stands, place));
            since.is_some_and(|since| {
                is_long_enough(since, came) || his.is_some_and(|his| since <= his)
            })
        }
        (RolesBy::Orders(_) | RolesBy::Rows(_), _) => true,
    }
}

/// What an order ends for this one, by its words alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    Device(Wipe),
    Member,
    Suspended,
    Account,
}

/// Whether an order takes this one out.
pub(crate) fn what_ends(op: &Op, me: &Me) -> Option<Ended> {
    let is_me = |member: &MemberId| *member == me.member;
    match op {
        Op::DeviceRemove { which, wipe } => {
            let is_hit = match which {
                Which::One { device } => *device == me.device,
                Which::AllBut { member, device } => is_me(member) && *device != me.device,
                Which::All { member } => is_me(member),
            };
            is_hit.then_some(Ended::Device(*wipe))
        }
        Op::MemberRemove { member } => is_me(member).then_some(Ended::Member),
        Op::MemberSuspend { member } => is_me(member).then_some(Ended::Suspended),
        Op::AccountDelete => Some(Ended::Account),
        Op::OrderCarry { order } => what_ends(&order.says().op, me),
        Op::Genesis { .. }
        | Op::DeviceAdd { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberRole { .. }
        | Op::MemberResume { .. }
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
        | Op::Stop { .. } => None,
    }
}

/// A head goes on from what this device has read of the list.
fn goes_on(read: Place, head: Place) -> Result<(), NoProof> {
    match read.beside(&head) {
        Beside::Same | Beside::Before | Beside::EarlierRestore => Ok(()),
        Beside::After | Beside::LaterRestore => Err(NoProof::TooEarly {
            named: read,
            shown: head,
        }),
        Beside::OtherHash => Err(NoProof::TwoHistories { place: read.seq }),
    }
}

/// The last place of a log that was read.
pub(crate) fn own_place(team: &TeamState) -> Option<Place> {
    let head = team.head()?;
    Some(Place {
        seq: head.seq,
        hash: head.hash,
        restores: team.tip().epoch(),
    })
}

pub(crate) fn place_of(entry: &RawEntry) -> Place {
    Place {
        seq: entry.seq,
        hash: entry.hash,
        restores: entry.epoch,
    }
}
