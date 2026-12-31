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
//! When a server was set back to a copy, a place can be lost. Then the last entry before it that the copy still
//! had counts instead. Example: an entry names place 75, and the copy ends with entry 45. The log has another
//! entry 75 now, or none, and the author had read the first 45.
//!
//! The same for a guest and the log of his own account, whose place stands in his grant.
//!
//! ## A grant that had to wait
//!
//! It gives its role from the end of the wait on, and one that was stopped gives none ([`crate::settle`] says
//! which). Until the next entry of the member list comes, the new editor has no other place to name than one from
//! before the end of the wait. So for somebody who names such a place the waited role counts on top of what he
//! had there. A device that asks too early hears [`Writer::NotYet`].
//!
//! A guest is looked up at the end of the wait too: if he left his own account while the grant waited, it gives
//! him no role.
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
//! of another account, when a guest wrote the entry and this device does not have it. Whether he is a guest at all
//! stands in the member list. Somebody of another account whom no entry of it has let in may not write, and his
//! account is not asked.

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{ChainId, Common, Restores, RowName};
use azlin_known::{Read, Why};
use azlin_regbase::Place;
use azlin_seams::{mutant, AccountId, ChainSeq, DeviceId, MemberId, RestoreEpoch, UnixTime};
use azlin_space_log::{Author, Home, KeyChange, MayWrite, Members, Position, WithTheKey, Writer};
use azlin_teamlog::{Counts, DeviceState, LostBy, NotReadSoFar, TeamState, Then};

use crate::apply::WaitEnd;
use crate::grant::Grantee;
use crate::guests::OtherTeam;
use crate::ops::{GrantTo, RekeyReason, SpaceOp};
use crate::role::{role_caps, union, Caps, SpaceRole};
use crate::state::{EntryRecord, SpaceState};

/// For each entry of the member list whose author had read more of a team log than all before him: that entry,
/// and how far he had read.
pub(crate) type Highest = Vec<(ChainSeq, ChainSeq)>;

/// A role that a grantee got, or the end of one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Role {
    /// The entry of the member list that says so.
    pub(crate) entry: ChainSeq,
    /// The first place of the member list at which nothing older counts beside it. It is the entry itself. For
    /// one that had to wait it is the first entry after the end of the wait, and `None` as long as there is
    /// none.
    pub(crate) alone_from: Option<ChainSeq>,
    /// The time from which it counts.
    pub(crate) counts_from: UnixTime,
    /// The role; `None` for the end of it.
    pub(crate) role: Option<SpaceRole>,
}

impl Role {
    fn caps(&self) -> Caps {
        self.role.map_or(Caps::NONE, role_caps)
    }

    /// Whether it had to wait.
    fn waited(&self) -> bool {
        self.alone_from != Some(self.entry)
    }

    /// Whether it counts beside an older role for somebody who names this place.
    fn counts_beside(&self, place: ChainSeq) -> bool {
        self.entry <= place && self.alone_from.is_none_or(|alone| alone > place)
    }
}

/// Which moment of the member list is meant.
#[derive(Clone, Copy, Debug)]
pub(crate) enum When {
    /// The place that an author names, and the earliest time that fits.
    At { place: ChainSeq, earliest: UnixTime },
    /// This time.
    On(UnixTime),
}

/// The checked member list of a space together with the checked team logs that it speaks of.
///
/// Implements planning/architecture.md section 5.9 (an entry of a space's log is looked up at two places)
/// and section 5.13 (what a device refuses).
///
/// Caller: the client and the node, for `azlin_space_log::Space::members`.
#[derive(Debug)]
pub struct Writers<'a> {
    pub(crate) space: &'a SpaceState,
    teams: &'a [&'a TeamState],
    /// What proofs have shown of accounts whose log is not at hand.
    pub(crate) others: &'a [&'a dyn OtherTeam],
    /// The signed restores that were read, for the logs in `teams`.
    restores: &'a Restores,
    /// The same for the logs in `others`.
    pub(crate) restores_of_others: &'a Restores,
    pub(crate) now: UnixTime,
    /// For each grantee its roles, in the order in which they began to count.
    pub(crate) roles: BTreeMap<Grantee, Vec<Role>>,
    /// How far the authors of the entries had read the log of a team: that of the own account, and those of the
    /// guests. An account is missing when the record of one of its restores was not read.
    pub(crate) named: BTreeMap<AccountId, Highest>,
    /// How far the author of the newest key had read the log of the own team. `None` when the space has only
    /// its first key, or when nobody can say it.
    key_read_to: Option<ChainSeq>,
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
        restores: &'a Restores,
        now: UnixTime,
    ) -> Writers<'a> {
        let of_a_team = |team: &&TeamState| {
            let known = team.tip().epoch();
            let highest = highest_places(space, team.account(), known, restores)?;
            Some((team.account(), highest))
        };
        let key = space.key_changes().last();
        let key = key.and_then(|change| space.chain.get(change.at.space_chain.seq));
        let own = teams.iter().find(|team| team.account() == space.account);
        let key_read_to = key.zip(own).and_then(|(key, own)| {
            let known = own.tip().epoch();
            still_there(
                restores,
                &ChainId::team_log(space.account),
                &key.team,
                known,
            )
        });
        Writers {
            space,
            teams,
            others: &[],
            restores,
            restores_of_others: restores,
            now,
            roles: roles_of(space),
            named: teams.iter().filter_map(of_a_team).collect(),
            key_read_to,
        }
    }

    /// The number of this place in the log of today. A place that went with a restore is the last entry of that time which is still there.
    ///
    /// Example: the newest key of a space names place 75 of the team log, and later the servers were set back to a copy that ends with
    /// entry 45. Every author is looked up once more at the place of that key. Without this nobody could write before the log has 75
    /// entries again.
    ///
    /// [`Read::NotKnown`]: the log or the signed record of a restore is not at hand.
    pub(crate) fn today(&self, account: AccountId, place: &Place) -> Read<ChainSeq> {
        let (now, restores) = match (self.team(account), self.other(account)) {
            (Some(team), _) => (Read::Known(team.tip().epoch()), self.restores),
            (None, Some(other)) => (other.restores(), self.restores_of_others),
            (None, None) => return Read::NotKnown(Why::NoAnswer),
        };
        let log = ChainId::team_log(account);
        now.and_then(|now| match still_there(restores, &log, place, now) {
            Some(place) => Read::Known(place),
            None => Read::NotKnown(Why::NoAnswer),
        })
    }

    /// The same for a place of the member list. A state of the list names a restore only from the first entry after it on, so the
    /// record says it before that.
    fn today_in_the_list(&self, place: &Place) -> Read<ChainSeq> {
        let list = ChainId::space(self.space.id);
        let read = self.space.chain.epoch();
        let newest = self.restores.newest(&RowName::Chain(list));
        let now = newest.map_or(read, |restore| read.max(restore.epoch()));
        match still_there(self.restores, &list, place, now) {
            Some(place) => Read::Known(place),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// The place of a team log at which somebody is looked up who names `own` himself, and `place` of the
    /// member list. See the module documentation.
    pub(crate) fn looked_up_at(
        &self,
        account: AccountId,
        own: ChainSeq,
        place: ChainSeq,
    ) -> Read<ChainSeq> {
        if mutant!("spaces_writer_at_his_own_place") {
            return Read::Known(own);
        }
        let Some(highest) = self.named.get(&account) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        let until = highest.partition_point(|(entry, _)| *entry <= place);
        let named = highest.iter().take(until).next_back();
        Read::Known(named.map_or(own, |(_, named)| own.max(*named)))
    }

    /// The roles of this grantee that count for somebody who names `place` of the member list.
    fn roles_at(&self, grantee: &Grantee, place: ChainSeq) -> impl Iterator<Item = &Role> {
        let roles = self.roles.get(grantee).map_or(&[][..], Vec::as_slice);
        let is_there = move |role: &&Role| role.alone_from.is_some_and(|alone| alone <= place);
        let newest = roles.iter().rev().find(is_there);
        let beside = roles.iter().filter(move |role| role.counts_beside(place));
        newest.into_iter().chain(beside)
    }

    /// What the grantee's own grant allows somebody who names `place` of the member list.
    pub(crate) fn caps_at(&self, grantee: &Grantee, place: ChainSeq) -> Caps {
        let roles = self.roles_at(grantee, place);
        roles.map(Role::caps).fold(Caps::NONE, union)
    }

    /// The same for somebody who left his account at `left`. A role that had to wait gave him no right when the wait
    /// was over only after that.
    pub(crate) fn caps_of_who_left(
        &self,
        grantee: &Grantee,
        place: ChainSeq,
        left: UnixTime,
    ) -> Caps {
        let roles = self.roles_at(grantee, place);
        let in_time = roles.filter(|role| !role.waited() || left >= role.counts_from);
        in_time.map(Role::caps).fold(Caps::NONE, union)
    }

    /// What the grantee's own grant allowed at this time.
    fn caps_then(&self, grantee: &Grantee, time: UnixTime) -> Caps {
        let roles = self.roles.get(grantee).into_iter().flatten();
        let newest = roles.rev().find(|role| role.counts_from <= time);
        newest.map_or(Caps::NONE, Role::caps)
    }

    /// The entry of the member list at this place.
    pub(crate) fn entry_at(&self, place: ChainSeq) -> Read<&'a EntryRecord> {
        let entries = self.space.chain.entries();
        let found = entries.partition_point(|entry| entry.seq < place);
        match entries.get(found) {
            Some(entry) if entry.seq == place => Read::Known(entry),
            Some(_) | None => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// The log of the team of this account.
    pub(crate) fn team(&self, account: AccountId) -> Option<&'a TeamState> {
        let mut teams = self.teams.iter().copied();
        teams.find(|team| team.account() == account)
    }

    /// The team of this account as it stood at `place` of its log.
    pub(crate) fn team_at(
        &self,
        account: AccountId,
        place: ChainSeq,
    ) -> Read<(&'a TeamState, Then<'a>)> {
        let Some(team) = self.team(account) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        match team.at_place(place) {
            Ok(then) => Read::Known((team, then)),
            Err(_not_read_so_far) => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// What a member could do in the space at this moment of the member list, with the team of its account as
    /// `then`.
    pub(crate) fn caps(
        &self,
        (account, member): (AccountId, &MemberId),
        then: &Then<'_>,
        when: When,
    ) -> Caps {
        let time = match when {
            When::At { earliest, .. } => earliest,
            When::On(time) => time,
        };
        if !then.is_active(member, time) {
            return Caps::NONE;
        }
        let member = *member;
        let caps = |grantee: Grantee| match when {
            When::At { place, .. } => {
                let roles = self.roles_at(&grantee, place);
                let roles = roles.filter(|role| self.was_there((account, &member), then, role));
                roles.map(Role::caps).fold(Caps::NONE, union)
            }
            When::On(time) => self.caps_then(&grantee, time),
        };
        if account != self.space.account {
            return caps(Grantee::External { account, member });
        }
        then.groups_of(&member, time)
            .into_iter()
            .map(Grantee::Group)
            .chain([Grantee::Member(member)])
            .map(caps)
            .fold(Caps::NONE, union)
    }

    /// Whether a guest still belonged to his account when his grant began to count. [`crate::settle`] asks this
    /// for the members of the own account, and nobody has to be asked again when the grant did not wait.
    fn was_there(
        &self,
        (account, member): (AccountId, &MemberId),
        then: &Then<'_>,
        role: &Role,
    ) -> bool {
        if account == self.space.account || !role.waited() {
            return true;
        }
        let team = self.team(account);
        let last = team.and_then(|team| Some((team, team.last_place_before(role.counts_from)?)));
        match last {
            Some((team, place)) if place > then.place() => match team.at_place(place) {
                Ok(at_its_end) => at_its_end.is_active(member, role.counts_from),
                Err(_not_read_so_far) => false,
            },
            Some(_) | None => true,
        }
    }

    /// Whether every entry whose time has come was settled. After that the roles are complete for `now`.
    pub(crate) fn is_settled(&self) -> bool {
        let mut waiting = self.space.waiting.values();
        waiting.all(|waiting| waiting.counts_from > self.now)
    }

    /// Whether the author comes from another account and no entry of the member list up to `place` gives him a role.
    /// Then he was no guest there, and the list itself says so. Nobody has to ask his account.
    ///
    /// Example: Eve may write in the folder. Her program signs an entry as somebody of an account that does not
    /// exist. No server can show that account. A device that waited until one does would never go past the entry,
    /// and nobody could write any more.
    pub(crate) fn is_a_stranger(&self, author: &Author, place: ChainSeq) -> bool {
        let account = match author.home {
            Home::Here => return false,
            Home::Elsewhere { account, .. } => account,
        };
        let guest = Grantee::External {
            account,
            member: author.member,
        };
        let roles = self.roles.get(&guest).into_iter().flatten();
        let mut roles = roles.filter(|role| role.entry <= place);
        let mut waiting = self.space.waiting.range(..=place);
        let is_his = |entry: &EntryRecord| {
            new_role(&entry.op).is_some_and(|(to, role)| to == guest && role.is_some())
        };
        let was_let_in = roles.any(|role| role.role.is_some())
            || waiting.any(|(entry, _)| self.space.chain.get(*entry).is_some_and(is_his));
        !was_let_in && !mutant!("spaces_stranger_is_waited_for")
    }

    /// Until when a grant waits that will let this member write, when it stands in the list at or before
    /// `place`.
    fn waits_until(
        &self,
        (account, member): (AccountId, &MemberId),
        then: &Then<'_>,
        (place, time): (ChainSeq, UnixTime),
    ) -> Option<UnixTime> {
        let is_his = |grantee: &Grantee| match grantee {
            Grantee::Member(id) => account == self.space.account && id == member,
            Grantee::Group(group) => {
                account == self.space.account && then.groups_of(member, time).contains(group)
            }
            Grantee::External {
                account: of,
                member: id,
            } => *of == account && id == member,
            Grantee::Capability(_) => false,
        };
        let waiting = self.space.waiting.range(..=place);
        let his = waiting.filter(|(entry, _)| {
            let change = self
                .space
                .chain
                .get(**entry)
                .and_then(|it| new_role(&it.op));
            change.is_some_and(|(grantee, role)| {
                role.is_some_and(|role| role_caps(role).can_make_entries()) && is_his(&grantee)
            })
        });
        his.map(|(_, waiting)| waiting.counts_from).min()
    }

    /// The team as it stood at this time by the stamps of the entries; `None` before the first entry of its log
    /// or of the member list.
    fn team_on(&self, team: &'a TeamState, time: UnixTime) -> Option<Then<'a>> {
        let first = self.space.chain.entries().first()?;
        if first.at > time {
            return None;
        }
        match team.at_place(team.last_place_before(a_second_after(time))?) {
            Ok(then) => Some(then),
            Err(_not_read_so_far) => None,
        }
    }

    fn caps_on(&self, team: &'a TeamState, member: &MemberId, time: UnixTime) -> Caps {
        match self.team_on(team, time) {
            Some(then) => self.caps((team.account(), member), &then, When::On(time)),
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
    /// Caller: `Writers::still_at`, `Writers::with_a_new_key`.
    pub fn still(&self, author: &Author) -> Read<MayWrite> {
        let account = match author.home {
            Home::Here => self.space.account,
            Home::Elsewhere { account, .. } => account,
        };
        let team = match self.team(account) {
            Some(team) if self.space.is_created() => team,
            None if self.space.is_created() => return self.still_by_proofs(author),
            Some(_) | None => return Read::NotKnown(Why::NoAnswer),
        };
        let member = &author.member;
        let its_device = team.device(&author.device);
        if !its_device.is_some_and(|device| device.member == *member) {
            return Read::NotThere;
        }
        let (times, latest) = self.changes(team, member);
        if self.could(team, author, latest) {
            return Read::Known(MayWrite::Still);
        }
        let mut since = latest;
        for time in times.iter().rev() {
            if self.could(team, author, *time) {
                break;
            }
            since = *time;
        }
        Read::Known(MayWrite::NoMore { since })
    }

    /// The same for an entry of this author that names the place `at`. Somebody can have been out since the newest key
    /// and be back. An entry of his that names a place from before he came back can be from the time in between: then
    /// the answer is [`MayWrite::WasOut`], and the managers get to see the entry.
    ///
    /// Example: Bob was suspended on Monday, because his laptop was gone, and resumed on Wednesday. An entry that
    /// names a place from Friday comes on Thursday. Bob may have made it in the train, or the thief on Tuesday. An
    /// entry that names a place from Wednesday or later was made after he was back.
    ///
    /// When whoever made the newest key knew already that he was out, the key looks after that: with it an entry that
    /// names an older place is refused. Of a guest whose team's log is not at hand the proofs say only how he stands
    /// now.
    ///
    /// Implements planning/architecture.md section 5.6 ("What a new key says").
    ///
    /// Caller: whoever makes a new key, for `azlin_space_log::to_name`.
    pub fn still_at(&self, author: &Author, at: &Position) -> Read<MayWrite> {
        let account = match author.home {
            Home::Here => self.space.account,
            Home::Elsewhere { account, .. } => account,
        };
        self.still(author).and_then(|still| match still {
            MayWrite::NoMore { .. } | MayWrite::WasOut { .. } => Read::Known(still),
            MayWrite::Still => match self.team(account) {
                Some(team) if !mutant!("spaces_was_out_unseen") => {
                    self.was_out(team, author, at).map(|out| match out {
                        Some(since) => MayWrite::WasOut { since },
                        None => MayWrite::Still,
                    })
                }
                Some(_) | None => Read::Known(still),
            },
        })
    }

    /// Since when this author, who may write now, was out for a while after the newest key, when `at` is a place
    /// from before he came back.
    fn was_out(
        &self,
        team: &'a TeamState,
        author: &Author,
        at: &Position,
    ) -> Read<Option<UnixTime>> {
        let newest_key = self.space.key_changes().last();
        let place = newest_key.map_or(ChainSeq::MIN, |change| change.at.space_chain.seq);
        let named = self.stamp_of(team, author, at);
        let key = self.entry_at(place);
        named.and_then(|named| {
            key.map(|key| {
                // Whoever made the key had read the log of the team up to there, and knew of nobody who left later.
                let read_to = self
                    .key_read_to
                    .filter(|_| team.account() == self.space.account);
                let read_to = read_to.map(|read_to| team.at_place(read_to));
                let from = match read_to {
                    Some(Ok(then)) => then.stamp().min(key.at),
                    Some(Err(NotReadSoFar { .. })) | None => key.at,
                };
                let (times, latest) = self.changes(team, &author.member);
                // From this time on he could write without a break.
                let mut back = latest;
                let mut out = None;
                for time in times.into_iter().rev() {
                    match (self.could(team, author, time), out) {
                        (false, _) => out = Some(time),
                        (true, None) if time <= from => return None,
                        (true, None) => back = time,
                        // He could before it as well, so he was out in between.
                        (true, Some(since)) => {
                            return (since > from && named < back).then_some(since);
                        }
                    }
                }
                // He had no right before the one that he has now.
                None
            })
        })
    }

    /// The earliest time at which an entry of this author can have been made that names the place `at`: the later one
    /// of the stamps in both lists, and for a guest the one in the log of his own team. When a restore took the place
    /// away, it is the stamp of the last entry before it that is still there. So nobody waits for a place that never
    /// comes back.
    fn stamp_of(&self, team: &'a TeamState, author: &Author, at: &Position) -> Read<UnixTime> {
        let in_the_team = match author.home {
            Home::Here => at.team_log,
            Home::Elsewhere { log, .. } => log,
        };
        let in_the_team = self.today(team.account(), &in_the_team);
        let in_the_team = in_the_team.and_then(|place| match team.at_place(place) {
            Ok(then) => Read::Known(then.stamp()),
            Err(_not_read_so_far) => Read::NotKnown(Why::NoAnswer),
        });
        in_the_team.and_then(|in_the_team| {
            let place = self.today_in_the_list(&at.space_chain);
            let entry = place.and_then(|place| self.entry_at(place));
            entry.map(|entry| entry.at.max(in_the_team))
        })
    }

    /// Whether this author could write at this time.
    fn could(&self, team: &'a TeamState, author: &Author, time: UnixTime) -> bool {
        self.team_on(team, time).is_some_and(|then| {
            let who = (team.account(), &author.member);
            let device = then.device(&author.device);
            device.is_some_and(|device| device.state != DeviceState::Revoked)
                && self.caps(who, &then, When::On(time)).can_make_entries()
        })
    }

    /// The times at which the right of this member can have changed, and the newest one that anything here is from, which
    /// is now or later.
    fn changes(&self, team: &'a TeamState, member: &MemberId) -> (BTreeSet<UnixTime>, UnixTime) {
        let entries = self.space.chain.entries().iter().map(|entry| entry.at);
        let waited = self.roles.values().flatten().map(|role| role.counts_from);
        let mut times: BTreeSet<UnixTime> = entries.chain(team.stamps()).chain(waited).collect();
        let newest = times.last().copied().into_iter();
        let latest = newest.fold(self.now, UnixTime::max);
        // The others lie before it.
        let mut more = team.ends_of(member);
        let away = team.member(member).map(|member| &member.away);
        more.extend(away.into_iter().flatten().map(|away| away.to.at));
        times.extend(more.range(..=latest));
        (times, latest)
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
            (MayWrite::Still | MayWrite::WasOut { .. }, Home::Elsewhere { .. }) => {
                Read::Known(WithTheKey::Counts)
            }
            (MayWrite::Still | MayWrite::WasOut { .. }, Home::Here) => {
                let account = self.space.account;
                let newest = self.space.chain.entries().last();
                let place = newest.map_or(ChainSeq::MIN, |entry| entry.seq);
                let own = self.today(account, team);
                let looked_up = own.and_then(|own| self.looked_up_at(account, own, place));
                let then = looked_up.and_then(|looked_up| self.team_at(account, looked_up));
                then.map(|(_, then)| {
                    let caps = self.caps((account, &author.member), &then, When::On(self.now));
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
    /// far back as this needs, or the time of a waiting entry has come and [`crate::settle`] was not called. Of
    /// a guest whose team's log is not at hand nothing is said.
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
        if !self.is_settled() {
            return Read::NotKnown(Why::NoAnswer);
        }
        let newest_key = self.space.key_changes().last();
        let place = newest_key.map_or(ChainSeq::MIN, |change| change.at.space_chain.seq);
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
            let has_a_new_key = !self.space.key_changes().is_empty();
            let is_known_to_the_key = if has_a_new_key && account == self.space.account {
                let Some(read_to) = self.key_read_to else {
                    return Err(NotReadSoFar { asked: loss.at });
                };
                loss.at <= read_to
            } else {
                after.stamp() < key.at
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
            if self.team_on(team, since).is_none() {
                return Err(NotReadSoFar { asked: loss.at });
            }
            let caps = |then: &Then<'_>, member: &MemberId| {
                self.caps((account, member), then, When::On(since))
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
            // A right that ends at midnight is over at midnight. A key of that very second was made for the
            // people of the second before.
            for on in ends.filter(|on| *on >= key.at && *on <= self.now) {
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

impl Writers<'_> {
    /// Whether an author may write whose account's log is at hand. He is looked up at `place` of that log.
    /// `entry` is the entry of the member list that he names.
    pub(crate) fn by_the_log(
        &self,
        account: AccountId,
        place: ChainSeq,
        author: &Author,
        at: &Position,
        entry: &EntryRecord,
    ) -> Read<Writer> {
        self.team_at(account, place).and_then(|(team, then)| {
            let Some(device) = then.device(&author.device) else {
                return match team.device(&author.device) {
                    Some(_came_later) => Read::Known(Writer::MayNot),
                    None => Read::NotThere,
                };
            };
            if device.member != author.member {
                return Read::Known(Writer::MayNot);
            }
            let earliest = then.stamp().max(entry.at);
            let who = (account, &author.member);
            let place = at.space_chain.seq;
            let caps = self.caps(who, &then, When::At { place, earliest });
            if !caps.can_make_entries() {
                return match self.waits_until(who, &then, (place, earliest)) {
                    Some(until) if until > self.now => Read::Known(Writer::NotYet { until }),
                    // Its time has come, and nobody has settled the list yet.
                    Some(_) => Read::NotKnown(Why::NoAnswer),
                    None => Read::Known(Writer::MayNot),
                };
            }
            match device.counts(self.now) {
                Counts::Yes => Read::Known(Writer::May(device.keys.signer().clone())),
                Counts::NotBefore(until) => Read::Known(Writer::NotYet { until }),
                Counts::No => Read::Known(Writer::MayNot),
            }
        })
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

/// Whose role an entry changes, and which one it has then.
fn new_role(op: &SpaceOp) -> Option<(Grantee, Option<SpaceRole>)> {
    match op {
        SpaceOp::Create { first_manager, .. } => {
            Some((Grantee::Member(*first_manager), Some(SpaceRole::Manager)))
        }
        SpaceOp::Grant { to, role, .. } => Some((to.grantee(), Some(role.word()))),
        SpaceOp::Revoke { grantee } => Some((*grantee, None)),
        SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => None,
    }
}

/// The roles of every grantee, in the order in which they began to count. A grant that waits is not among them,
/// and one that was stopped never is.
fn roles_of(space: &SpaceState) -> BTreeMap<Grantee, Vec<Role>> {
    let mut roles: BTreeMap<Grantee, Vec<Role>> = BTreeMap::new();
    let mut begins = |entry: &EntryRecord, alone_from, counts_from| {
        if let Some((grantee, role)) = new_role(&entry.op) {
            roles.entry(grantee).or_default().push(Role {
                entry: entry.seq,
                alone_from,
                counts_from,
                role,
            });
        }
    };
    let over = space.waits_over.iter();
    let counts = over.filter(|(_, over)| over.how == WaitEnd::Counts);
    let mut waited: Vec<(UnixTime, ChainSeq)> = counts
        .map(|(entry, over)| (over.counts_from, *entry))
        .collect();
    waited.sort_unstable();
    let entry_of = |(time, entry): (UnixTime, ChainSeq)| Some((time, space.chain.get(entry)?));
    let mut waited = waited.into_iter().filter_map(entry_of).peekable();
    for entry in space.chain.entries() {
        while let Some((time, earlier)) = waited.next_if(|(time, _)| *time <= entry.at) {
            begins(earlier, Some(entry.seq), time);
        }
        let had_to_wait =
            space.waiting.contains_key(&entry.seq) || space.waits_over.contains_key(&entry.seq);
        if !had_to_wait || mutant!("spaces_writer_ignores_the_wait") {
            begins(entry, Some(entry.seq), entry.at);
        }
    }
    for (time, entry) in waited {
        begins(entry, None, time);
    }
    roles
}

/// How much of what somebody had read is still in this list after `known` restores, when he names `named`: that
/// place, or the last entry that the copies had. `None` when the record of a restore is missing.
fn still_there(
    restores: &Restores,
    list: &ChainId,
    named: &Place,
    known: RestoreEpoch,
) -> Option<ChainSeq> {
    match restores.common_chain(list, named.restores, known) {
        Common::Whole => Some(named.seq),
        Common::UpTo(last) => Some(last.seq.min(named.seq)),
        Common::NotRead(_) | Common::NotShown(_) => None,
    }
}

/// How far the authors of the member list had read the log of `account`, for each one who had read more than all
/// before him. `known` is how many restores this log went through. `None` when the record of a restore is
/// missing: then nobody can say which places were lost.
pub(crate) fn highest_places(
    space: &SpaceState,
    account: AccountId,
    known: RestoreEpoch,
    restores: &Restores,
) -> Option<Highest> {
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
        let read = still_there(restores, &ChainId::team_log(account), &named, known)?;
        if highest.last().is_none_or(|(_, before)| *before < read) {
            highest.push((record.seq, read));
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
        let (account, named) = match author.home {
            Home::Here => (here, at.team_log),
            // A guest comes from another account. Somebody of the team is never one.
            Home::Elsewhere { account, .. } if account == here => {
                return Read::Known(Writer::MayNot);
            }
            Home::Elsewhere { account, log } => (account, log),
        };
        if self.team(here).is_none() || self.team(account).is_none() {
            return self.writer_by_proofs(author, at);
        }
        // A guest names a place of the team's log as well. No later entry may name an older one, so with a
        // made-up number he would keep everybody else from writing.
        let list = at.space_chain.seq;
        self.today(here, &at.team_log)
            .and_then(|team_log| self.team_at(here, team_log))
            .and_then(|_| self.entry_at(list))
            .and_then(|entry| {
                if self.is_a_stranger(author, list) {
                    return Read::Known(Writer::MayNot);
                }
                self.today(account, &named)
                    .and_then(|own| self.looked_up_at(account, own, list))
                    .and_then(|place| self.by_the_log(account, place, author, at, entry))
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
