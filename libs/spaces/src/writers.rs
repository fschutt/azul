//! Who could write in a space at an earlier moment (planning/architecture.md section 5.9 "The team log and
//! the space chains" and section 5.13).
//!
//! Every entry of a space's log names two places: how far its author had read the member list of the space
//! (the space chain), and how far the log of the team. [`Writers`] looks both up and says whether the
//! author could write there. [`azlin_space_log::check`] asks it for each entry.
//!
//! Example: Bob is in the group "sales", and "sales" has the role editor in the space since place 3 of the
//! member list. He leaves the group with entry 41 of the team log. An entry of his that names "place 5 and
//! place 40" counts, and one that names "place 5 and place 41" does not.
//!
//! ## At which place of the team log somebody is looked up
//!
//! At the later one of two: the one that he names himself, and the highest one that any entry of the member
//! list names, up to the entry that he names.
//!
//! Example: Bob was in "sales" until entry 41 of the team log. Today, at entry 60, "sales" becomes editor of a
//! folder that he can read. He names that entry of the member list and place 40 of the team log: there "sales"
//! is an editor, and here he is in "sales". The entry that made it an editor names place 60, so he is looked
//! up at 60. He may be an editor in his own name, and his device had not read on; then his work counts at 60
//! as well. So nobody is refused for an old place.
//!
//! It is the highest one and not the one of that single entry. Example: after that a manager whose phone was
//! off takes somebody else out, and his entry honestly names place 30.
//!
//! A place that was lost when a server was set back to a copy is forgotten. The log has another entry there
//! now, or none.
//!
//! The same for a guest and the log of his own account, whose place stands in his grant.
//!
//! ## What counts
//!
//! - The member had joined and was neither suspended nor removed.
//! - The device belonged to that member and was not taken out. When administrators let it in, its hold
//!   (section 7.5) is over by the clock of whoever asks, and nobody took it out before that.
//! - The member, or a group that it was in, had a role that reads and writes. An uploader has none: what he
//!   sends comes in on another way, through a file request.
//!
//! ## What the two places cannot say
//!
//! They say how much the author had read, and not what time it was. The latest of the two stamps is the
//! earliest time that fits. So a membership with an end counts until one of the two lists has an entry from
//! after that day, and whoever wants to can go on naming a place from before it. Only a new key of the space
//! ends that.
//!
//! ## When a new key is due
//!
//! Three things make it due, and [`Writers::key_is_due`] looks at all of them: an entry of the member list
//! of the space, an entry of the log of a team, and a day on which something ends without any entry. The
//! device that takes somebody out of the team may be switched off right after that, and a node cannot make a
//! key. So the devices of the managers and the key agent ask whenever they have read the lists.
//!
//! Example: Bob is in the project "fair" until Friday. On Saturday Anna's computer reads the lists, sees
//! that Bob's right has ended since the last key, and makes a new one. An entry that Bob makes on Sunday and
//! that names a place from Thursday is refused.
//!
//! The end of a right to manage makes a new key due as well, also when the person goes on reading and writing.
//! Example: Eve managed the space through the group "leads" and is an editor now. The log of the team says so,
//! and the member list says nothing. A hacked server could take a grant from her with a time of last week. After
//! the new key no entry can have such a time.
//!
//! ## What was not read
//!
//! A place that these copies have not come to gives "not known" and never "no". The same goes for the log
//! of another account, when a guest wrote the entry and this device does not have it.

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{ChainId, Common, Restores};
use azlin_known::{Read, Why};
use azlin_regbase::Place;
use azlin_seams::{mutant, AccountId, ChainSeq, DeviceId, MemberId, UnixTime};
use azlin_space_log::{Author, Home, KeyChange, MayWrite, Members, Position, WithTheKey, Writer};
use azlin_teamlog::{Counts, DeviceState, LostBy, NotReadSoFar, TeamState, Then};

use crate::grant::Grantee;
use crate::ops::{GrantTo, RekeyReason, SpaceOp};
use crate::role::{role_caps, union, Caps, SpaceRole};
use crate::state::{EntryRecord, SpaceState};

/// For each entry of the member list that named a later place of a team log than all before it: that entry, and
/// the place.
type Highest = Vec<(ChainSeq, Place)>;

/// The checked member list of a space together with the checked team logs that it speaks of.
///
/// Implements planning/architecture.md section 5.9 (an entry of a space's log is looked up at two places)
/// and section 5.13 (what a device refuses).
///
/// Caller: the client and the node, for `azlin_space_log::Space::members`.
#[derive(Debug)]
pub struct Writers<'a> {
    space: &'a SpaceState,
    teams: &'a [&'a TeamState],
    now: UnixTime,
    /// For each grantee the places of the member list at which its role changed, and what it was from
    /// there on.
    roles: BTreeMap<Grantee, Vec<(ChainSeq, Option<SpaceRole>)>>,
    /// How far the authors of the entries had read the log of a team: that of the own account, and those of the
    /// guests. An account is missing when the record of one of its restores was not read.
    named: BTreeMap<AccountId, Highest>,
}

impl<'a> Writers<'a> {
    /// `teams` are the logs of the account of the space and of the accounts of its guests, as far as they
    /// are at hand, in any order. `restores` are the signed restores that were read.
    ///
    /// `now` is the time by the clock of this device or node. It decides whether the hold of a new device is
    /// over, so it is no stamp that came with a list: a hacked server could end the hold with one.
    pub fn new(
        space: &'a SpaceState,
        teams: &'a [&'a TeamState],
        restores: &Restores,
        now: UnixTime,
    ) -> Writers<'a> {
        let mut roles: BTreeMap<Grantee, Vec<(ChainSeq, Option<SpaceRole>)>> = BTreeMap::new();
        for record in space.chain.entries() {
            let (grantee, role) = match &record.op {
                SpaceOp::Create { first_manager, .. } => {
                    (Grantee::Member(*first_manager), Some(SpaceRole::Manager))
                }
                SpaceOp::Grant { to, role, .. } => (to.grantee(), Some(role.word())),
                SpaceOp::Revoke { grantee } => (*grantee, None),
                SpaceOp::Rekey { .. }
                | SpaceOp::History { .. }
                | SpaceOp::Keep(_)
                | SpaceOp::RequestSet(_)
                | SpaceOp::RequestEnd { .. }
                | SpaceOp::LogEndAdd { .. }
                | SpaceOp::Stop { .. } => continue,
            };
            roles.entry(grantee).or_default().push((record.seq, role));
        }
        let of_a_team = |team: &&TeamState| {
            let highest = highest_places(space, team, restores)?;
            Some((team.account(), highest))
        };
        Writers {
            space,
            teams,
            now,
            roles,
            named: teams.iter().filter_map(of_a_team).collect(),
        }
    }

    /// The place of a team log at which somebody is looked up who names `own` himself, and `place` of the
    /// member list. See the module documentation.
    fn looked_up_at(&self, account: AccountId, own: ChainSeq, place: ChainSeq) -> Read<ChainSeq> {
        if mutant!("spaces_writer_at_his_own_place") {
            return Read::Known(own);
        }
        let Some(highest) = self.named.get(&account) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        let until = highest.partition_point(|(entry, _)| *entry <= place);
        let named = highest.iter().take(until).next_back();
        Read::Known(named.map_or(own, |(_, named)| named.seq.max(own)))
    }

    /// What the grantee's own grant allowed after the entry at `place` of the member list.
    fn caps_at(&self, grantee: &Grantee, place: ChainSeq) -> Caps {
        let changes = self.roles.get(grantee).into_iter().flatten();
        match changes.rev().find(|(since, _)| *since <= place) {
            Some((_, Some(role))) => role_caps(*role),
            Some((_, None)) | None => Caps::NONE,
        }
    }

    /// The entry of the member list at this place.
    fn entry_at(&self, place: ChainSeq) -> Read<&'a EntryRecord> {
        let entries = self.space.chain.entries();
        let found = entries.partition_point(|entry| entry.seq < place);
        match entries.get(found) {
            Some(entry) if entry.seq == place => Read::Known(entry),
            Some(_) | None => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// The log of the team of this account.
    fn team(&self, account: AccountId) -> Option<&'a TeamState> {
        let mut teams = self.teams.iter().copied();
        teams.find(|team| team.account() == account)
    }

    /// The team of this account as it stood at `place` of its log.
    fn team_at(&self, account: AccountId, place: ChainSeq) -> Read<(&'a TeamState, Then<'a>)> {
        let Some(team) = self.team(account) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        match team.at_place(place) {
            Ok(then) => Read::Known((team, then)),
            Err(_not_read_so_far) => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// What a member could do in the space at `place` of the member list and at this time, with the team of
    /// its account as `then`.
    fn caps(
        &self,
        (account, member): (AccountId, &MemberId),
        then: &Then<'_>,
        place: ChainSeq,
        time: UnixTime,
    ) -> Caps {
        if !then.is_active(member, time) {
            return Caps::NONE;
        }
        let member = *member;
        if account != self.space.account {
            return self.caps_at(&Grantee::External { account, member }, place);
        }
        then.groups_of(&member, time)
            .into_iter()
            .map(Grantee::Group)
            .chain([Grantee::Member(member)])
            .map(|grantee| self.caps_at(&grantee, place))
            .fold(Caps::NONE, union)
    }

    /// The last place of the member list and the team as they stood at this time by the stamps of the
    /// entries; `None` before the first one of either.
    fn lists_on(&self, team: &'a TeamState, time: UnixTime) -> Option<(ChainSeq, Then<'a>)> {
        let entries = self.space.chain.entries();
        let read = entries.partition_point(|entry| entry.at <= time);
        let newest = entries.get(read.checked_sub(1)?)?;
        let then = match team.at_place(team.last_place_before(a_second_after(time))?) {
            Ok(then) => then,
            Err(_not_read_so_far) => return None,
        };
        Some((newest.seq, then))
    }

    fn caps_on(&self, team: &'a TeamState, member: &MemberId, time: UnixTime) -> Caps {
        match self.lists_on(team, time) {
            Some((place, then)) => self.caps((team.account(), member), &then, place, time),
            None => Caps::NONE,
        }
    }

    /// Whether somebody may write by everything that the lists say now, and since when not.
    ///
    /// - [`Read::NotThere`]: the lists do not have this member with this device.
    /// - [`Read::NotKnown`]: the member list, or the log of the author's account, is not at hand.
    ///
    /// Implements planning/architecture.md section 5.6 ("What a new key says").
    ///
    /// Caller: whoever makes a new key, for `azlin_space_log::to_name`.
    pub fn still(&self, author: &Author) -> Read<MayWrite> {
        let account = match author.home {
            Home::Here => self.space.account,
            Home::Elsewhere { account, .. } => account,
        };
        let team = match self.team(account) {
            Some(team) if self.space.is_created() => team,
            Some(_) | None => return Read::NotKnown(Why::NoAnswer),
        };
        let member = &author.member;
        let its_device = team.device(&author.device);
        if !its_device.is_some_and(|device| device.member == *member) {
            return Read::NotThere;
        }
        let could = |time: UnixTime| {
            self.lists_on(team, time).is_some_and(|(place, then)| {
                let device = then.device(&author.device);
                let caps = self.caps((account, member), &then, place, time);
                device.is_some_and(|device| device.state != DeviceState::Revoked)
                    && caps.can_make_entries()
            })
        };
        // His right can only have changed at one of these times.
        let entries = self.space.chain.entries().iter().map(|entry| entry.at);
        let mut times: BTreeSet<UnixTime> = entries.chain(team.stamps()).collect();
        let newest = times.last().copied().into_iter();
        let latest = newest.fold(self.now, UnixTime::max);
        if could(latest) {
            return Read::Known(MayWrite::Still);
        }
        times.extend(team.ends_of(member));
        let mut since = latest;
        for time in times.range(..=latest).rev() {
            if could(*time) {
                break;
            }
            since = *time;
        }
        Read::Known(MayWrite::NoMore { since })
    }

    /// Whether an entry of this author counts with a new key that does not name it. `team` is the place of the
    /// team log that the key names.
    ///
    /// The devices look the author up at that place, and at the stamp that the entry of the key gets. So the
    /// `now` of these lists has to be that stamp, and the node asks this in the same step in which it takes
    /// the key. With a clock that is a second behind it would say "yes" on the last day of a membership, and
    /// every device "no".
    ///
    /// Example: Carol wrote entry 101, was taken out of a group at place 50 of the team log, and is in it
    /// again since place 55. With a key that names place 52 her entry does not count, although she may write
    /// now. The manager's device reads the log again, and with place 55 it does.
    ///
    /// Implements planning/architecture.md section 5.6 ("What a new key says").
    ///
    /// Caller: the node, for `azlin_space_log::HeadMove` (SPACES-APPLY).
    pub fn with_a_new_key(&self, author: &Author, team: &Place) -> Read<WithTheKey> {
        let now = self.still(author);
        now.and_then(|now| match (now, author.home) {
            (MayWrite::NoMore { .. }, _) => Read::Known(WithTheKey::Falls),
            // The key names no place in the log of a guest's own account.
            (MayWrite::Still, Home::Elsewhere { .. }) => Read::Known(WithTheKey::Counts),
            (MayWrite::Still, Home::Here) => {
                let account = self.space.account;
                let newest = self.space.chain.entries().last();
                let place = newest.map_or(ChainSeq::MIN, |entry| entry.seq);
                let looked_up = self.looked_up_at(account, team.seq, place);
                let then = looked_up.and_then(|looked_up| self.team_at(account, looked_up));
                then.map(|(_, then)| {
                    let caps = self.caps((account, &author.member), &then, place, self.now);
                    let device = then.device(&author.device);
                    let is_there = device.is_some_and(|it| it.state != DeviceState::Revoked);
                    if is_there && caps.can_make_entries() {
                        WithTheKey::Counts
                    } else {
                        WithTheKey::Falls
                    }
                })
            }
        })
    }

    /// Why the space needs a new key, the first reason first. Empty when it needs none.
    ///
    /// Somebody who had the key lost the right to read, to write or to manage since the newest one. He still
    /// has it, and under a place from before that his entries would count for ever. An end that lies ahead
    /// is no reason yet, and an archived space needs no key, because nobody writes there any more.
    ///
    /// Somebody who lost a right and has it again is among them. In between he had none, and only the new
    /// key says so.
    ///
    /// [`Read::NotKnown`]: the member list or the log of the team is not at hand, or the log was not read as
    /// far back as this needs. Of a guest whose team's log is not at hand nothing is said.
    ///
    /// Implements planning/architecture.md section 5.6 ("When a new key is due").
    ///
    /// Caller: a manager's device, the key agent (KEYSEPOCH).
    pub fn key_is_due(&self) -> Read<Vec<Due>> {
        if self.space.archived().is_some() {
            return Read::Known(Vec::new());
        }
        let Some(own) = self.team(self.space.account) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        let newest_key = self.space.key_changes().last();
        let place = newest_key.map_or(ChainSeq::MIN, |change| change.at.space_chain);
        self.entry_at(place).and_then(|key| {
            let by_the_list = self.space.due.iter().map(|raised| Due {
                since: raised.since,
                reason: DueReason::Grant {
                    grantee: raised.grantee,
                    reason: raised.reason,
                },
            });
            let mut due: BTreeSet<Due> = by_the_list.collect();
            for team in self.teams.iter().copied() {
                match self.taken_out(team, key) {
                    Ok(out) => due.extend(out),
                    Err(NotReadSoFar { .. }) if team.account() != own.account() => {}
                    Err(NotReadSoFar { .. }) => return Read::NotKnown(Why::NoAnswer),
                }
                due.extend(self.ended_on_a_day(team, key));
            }
            Read::Known(due.into_iter().collect())
        })
    }

    /// Everybody who lost a right in the space with an entry of the team's log since this key.
    fn taken_out(&self, team: &'a TeamState, key: &EntryRecord) -> Result<Vec<Due>, NotReadSoFar> {
        let account = team.account();
        let head = team.head().map_or(ChainSeq::MIN, |head| head.seq);
        let newest = team.at_place(head)?;
        let mut due = Vec::new();
        for loss in newest.taken_out_after(ChainSeq::MIN) {
            let after = team.at_place(loss.at)?;
            // The key says how far its author had read the log of the team. For the log of a guest, and for
            // the first key of the space, only the time says it. Of two things in the same second nobody
            // knows which was first, and one key more does no harm.
            let is_known_to_the_key = match self.space.key_changes().last() {
                Some(change) if account == self.space.account => loss.at <= change.at.team_log,
                Some(_) | None => after.stamp() < key.at,
            };
            if is_known_to_the_key {
                continue;
            }
            // Before the first entry there was no team.
            let Some(earlier) = place_before(loss.at) else {
                continue;
            };
            let before = team.at_place(earlier)?;
            // Whoever made the key can have missed an entry from before it. Then the space needs the next
            // one from the moment on at which it had this one, for what the lists said at that moment.
            let since = after.stamp().max(key.at);
            let Some((place, _)) = self.lists_on(team, since) else {
                return Err(NotReadSoFar { asked: loss.at });
            };
            let caps = |then: &Then<'_>, member: &MemberId| {
                self.caps((account, member), then, place, since)
            };
            let out = |member: MemberId| Due {
                since,
                reason: DueReason::Member { account, member },
            };
            match loss.by {
                LostBy::Member(member) | LostBy::InGroups(member) => {
                    if lost_a_right(caps(&before, &member), caps(&after, &member)) {
                        due.push(out(member));
                    }
                }
                // The member goes on with another device, so its rights are the same as before.
                LostBy::Device { member, device } => {
                    if caps(&before, &member).can_read() {
                        due.push(Due {
                            since,
                            reason: DueReason::Device {
                                account,
                                member,
                                device,
                            },
                        });
                    }
                }
                LostBy::Ways(member) => {
                    if caps(&before, &member).can_read() {
                        due.push(Due {
                            since,
                            reason: DueReason::Ways { account, member },
                        });
                    }
                }
                LostBy::Below(_) => {
                    let all = team.members().map(|member| member.id);
                    let lost = all.filter(|id| lost_a_right(caps(&before, id), caps(&after, id)));
                    due.extend(lost.map(out));
                }
            }
        }
        Ok(due)
    }

    /// Everybody whose right in the space has ended on its day since this key. No entry says so.
    fn ended_on_a_day(&self, team: &'a TeamState, key: &EntryRecord) -> Vec<Due> {
        let mut due = Vec::new();
        for member in team.members() {
            let ends = team.ends_of(&member.id).into_iter();
            for on in ends.filter(|on| *on > key.at && *on <= self.now) {
                let before = self.caps_on(team, &member.id, a_second_before(on));
                let after = self.caps_on(team, &member.id, on);
                if lost_a_right(before, after) {
                    due.push(Due {
                        since: on,
                        reason: DueReason::Member {
                            account: team.account(),
                            member: member.id,
                        },
                    });
                }
            }
        }
        due
    }
}

/// Why a space needs a new key.
///
/// Implements planning/architecture.md section 5.6 ("When a new key is due").
///
/// Caller: `Writers::key_is_due`; the window that says why there is a new key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Due {
    /// The first second at which it needed one for this reason.
    pub since: UnixTime,
    /// The reason.
    pub reason: DueReason,
}

/// What made a new key due, and with whom.
///
/// Implements planning/architecture.md section 5.6 ("When a new key is due").
///
/// Caller: `Due::reason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DueReason {
    /// An entry of the member list of the space.
    Grant {
        /// Whose grant it changed.
        grantee: Grantee,
        /// What that did: the grantee lost a right, or came into a space that shows newcomers nothing
        /// older.
        reason: RekeyReason,
    },
    /// This member lost the right to read, to write or to manage by an entry of the log of its team, or on
    /// a day on which its membership, or the project that it was in, came to its end.
    Member {
        /// The account of the member.
        account: AccountId,
        /// The member.
        member: MemberId,
    },
    /// This device was taken out, and its member could read in the space. Whoever has the device has the
    /// key.
    Device {
        /// The account of the member.
        account: AccountId,
        /// The member, who may go on with other devices.
        member: MemberId,
        /// The device.
        device: DeviceId,
    },
    /// This member can read in the space and has other ways back in now. Whoever has the old paper may have his
    /// key.
    Ways {
        /// The account of the member.
        account: AccountId,
        /// The member.
        member: MemberId,
    },
}

/// Whether the right to read, to write or to manage is gone.
fn lost_a_right(before: Caps, after: Caps) -> bool {
    let lost = |right: fn(Caps) -> bool| right(before) && !right(after);
    let managed = lost(Caps::can_manage) && !mutant!("spaces_lost_manager_needs_no_key");
    lost(Caps::can_read) || lost(Caps::can_make_entries) || managed
}

/// The places of this team log that the entries of the member list name, each one that is later than all
/// before it. `None` when the record of a restore is missing: then nobody can say which places were lost.
fn highest_places(space: &SpaceState, team: &TeamState, restores: &Restores) -> Option<Highest> {
    let account = team.account();
    let list = ChainId::team_log(account);
    let mut highest = Highest::new();
    for record in space.chain.entries() {
        let named = if account == space.account {
            record.team
        } else {
            match guest_place(&record.op, account) {
                Some(place) => place,
                None => continue,
            }
        };
        let is_there = match restores.common_chain(&list, named.restores, team.tip().epoch()) {
            Common::Whole => true,
            Common::UpTo(last) => named.seq <= last.seq,
            Common::NotRead(_) | Common::NotShown(_) => return None,
        };
        let is_later = highest
            .last()
            .is_none_or(|(_, before)| before.seq < named.seq);
        if is_there && is_later {
            highest.push((record.seq, named));
        }
    }
    Some(highest)
}

/// The place in the log of this other account that an entry names, when it gives a guest of there a role.
fn guest_place(op: &SpaceOp, of: AccountId) -> Option<Place> {
    match op {
        SpaceOp::Grant {
            to: GrantTo::Guest { account, log, .. },
            ..
        } => (*account == of).then_some(*log),
        SpaceOp::Grant {
            to:
                GrantTo::Member(_)
                | GrantTo::ClearingApp(_)
                | GrantTo::Group(_)
                | GrantTo::Capability(_),
            ..
        }
        | SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => None,
    }
}

/// The place before this one; `None` before the first entry.
fn place_before(place: ChainSeq) -> Option<ChainSeq> {
    place.get().checked_sub(1).map(ChainSeq::new)
}

fn a_second_after(time: UnixTime) -> UnixTime {
    UnixTime::from_secs(time.as_secs().saturating_add(1))
}

fn a_second_before(time: UnixTime) -> UnixTime {
    UnixTime::from_secs(time.as_secs().saturating_sub(1))
}

impl Members for Writers<'_> {
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer> {
        let here = self.space.account;
        let (account, place) = match author.home {
            Home::Here => (here, at.team_log),
            // A guest comes from another account. Somebody of the team is never one.
            Home::Elsewhere { account, .. } if account == here => {
                return Read::Known(Writer::MayNot);
            }
            Home::Elsewhere { account, log } => (account, log),
        };
        // A guest names a place of the team's log as well. No later entry may name an older one, so with a
        // made-up number he would keep everybody else from writing.
        let team_here = self.team_at(here, at.team_log);
        team_here
            .and_then(|_| self.entry_at(at.space_chain))
            .and_then(|entry| {
                let looked_up = self.looked_up_at(account, place, at.space_chain);
                let then = looked_up.and_then(|looked_up| self.team_at(account, looked_up));
                then.and_then(|(team, then)| {
                    let Some(device) = then.device(&author.device) else {
                        return match team.device(&author.device) {
                            Some(_came_later) => Read::Known(Writer::MayNot),
                            None => Read::NotThere,
                        };
                    };
                    let earliest = then.stamp().max(entry.at);
                    let who = (account, &author.member);
                    let caps = self.caps(who, &then, at.space_chain, earliest);
                    if device.member != author.member || !caps.can_make_entries() {
                        return Read::Known(Writer::MayNot);
                    }
                    match device.counts(self.now) {
                        Counts::Yes => Read::Known(Writer::May(device.keys.signer().clone())),
                        Counts::NotBefore(until) => Read::Known(Writer::NotYet { until }),
                        Counts::No => Read::Known(Writer::MayNot),
                    }
                })
            })
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        // Without the first entry nobody can say that there was no new key.
        if self.space.is_created() {
            Read::Known(self.space.key_changes())
        } else {
            Read::NotKnown(Why::NoAnswer)
        }
    }
}
