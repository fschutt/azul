//! Makes the answer to `member_get`: the entries, the rows and their ways to the root.
//!
//! It answers what was asked. Whether somebody may ask it does not know. That is the question of the node.

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{CosignedBy, SignerId, Way};
use azlin_seams::{ChainSeq, DeviceId, GroupId, MemberId, Stamp};
use azlin_teamlog::rows::{is_in, is_in_everyone, GroupRow, NoRow, RowId, RowWay, Shown, TeamRows};
use azlin_teamlog::{
    GroupKind, MemberKeyNow, MemberState, Op, OpName, RawEntry, Role, Signer, TeamState, WaySet,
    MAX_GROUP_DEPTH,
};
use azlin_wire::limits::{PROOF_ENTRIES_MOST, PROOF_MOST, PROOF_ROWS_MOST};
use azlin_wire::values::{List, Setting, TeamStateRow, TreePlace, TreeRows};
use azlin_wire::verbs::{Cosigner, MemberProof, Neighbours, ProvenRow, TeamEntry, WhoIs};

use crate::entries::read as read_entry;
use crate::order::signs_beside;
use crate::refuse::NoProof;

/// How many entries are read backwards to find one that is known to be there.
///
/// Example: an order takes the role of an administrator away, and it counts two days later. The state has the
/// place at which it counted, and the signed entry stands before that.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `show`.
pub const LOOK_BACK_MOST: u32 = 4096;

/// Bytes that an entry or a row needs in the answer besides its own (est.).
const AROUND: usize = 64;

/// Why there is no answer. None of these says that somebody is not in the team, so the node answers "not now"
/// or "this proof is too large", and never "no".
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `show`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotShown<E> {
    /// An entry could not be read.
    #[error("an entry of the log could not be read")]
    Entry(E),
    /// The bytes that are kept at this place are no entry of a team log.
    #[error("the bytes at place {place} are no entry")]
    NotAnEntry {
        /// The place.
        place: ChainSeq,
    },
    /// The state has something of which no entry was found.
    #[error("no entry was found for {what:?}")]
    NoEntry {
        /// What the entry would be about. For the key of a service it is the state.
        what: RowId,
    },
    /// The tree could not be made.
    #[error("the tree could not be made: {0}")]
    Row(#[from] NoRow),
    /// The way back to the first entry of the account has more entries than one answer holds. That happens
    /// when about ten administrators have let in one another in a row.
    #[error("the proof is larger than an answer")]
    TooLong,
    /// The entries are there, and whoever checks them would not take them. Example: the project of a file request is
    /// managed by a guest, and the log of his company is not in this one.
    #[error("the entries do not show it: {0}")]
    ProvesNothing(NoProof),
}

/// Makes the answer to a question about `who`.
///
/// `team` is the state at the head of the log, settled to `signed`, the time of the signed head. `rows` is the
/// tree over exactly this state, and its root stands in the head. `read` gives the entry at a place.
///
/// The names in the entries and what passkeys said are left out. A guest has no key for the names, and nobody
/// needs the rest to check who belongs to the account.
///
/// # Errors
///
/// [`NotShown`].
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: the node (`native/guests.rs`), after it has checked that the asker may ask about this one.
pub fn show<E>(
    team: &TeamState,
    rows: &TeamRows,
    who: &WhoIs,
    signed: Stamp,
    read: &mut dyn FnMut(ChainSeq) -> Result<TeamEntry, E>,
) -> Result<MemberProof, NotShown<E>> {
    let mut answer = Answer {
        team,
        until: None,
        read,
        has: Has::default(),
    };
    match who {
        WhoIs::Device { device } => {
            if team.device(device).is_some() {
                answer.needs([Need::Device(*device)])?;
            } else {
                answer.has.nobody = Some(RowId::Device(*device));
            }
        }
        WhoIs::Member { member } => {
            if team.member(member).is_some() {
                answer.needs([Need::Member(*member)])?;
                answer.his_key(rows, *member)?;
            } else {
                answer.has.nobody = Some(RowId::Member(*member));
            }
        }
        WhoIs::InGroup { member, group } => answer.in_group(rows, *member, *group, signed)?,
    }
    answer.proof(rows)
}

/// Something that has to be shown.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Need {
    /// Who somebody is, how he came, and every role that he had.
    Member(MemberId),
    /// Whose device it is, and who let it in.
    Device(DeviceId),
    /// What an administrator let this key sign, before that place.
    Key { id: SignerId, before: ChainSeq },
    /// The way back in with which a member signed at that place and time.
    Way {
        member: MemberId,
        way: Way,
        before: ChainSeq,
        at: Stamp,
    },
}

/// What stands in the answer so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct Has {
    pub(crate) entries: BTreeMap<ChainSeq, (TeamEntry, RawEntry)>,
    members: BTreeSet<MemberId>,
    devices: BTreeSet<DeviceId>,
    /// Rows of groups and of memberships.
    others: BTreeSet<RowId>,
    /// The row that is not there, for its neighbours.
    nobody: Option<RowId>,
}

/// Whether something still fitted into the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Room {
    Taken,
    Full,
}

pub(crate) struct Answer<'a, E> {
    pub(crate) team: &'a TeamState,
    /// The answer is a proof without rows, about an entry at this place. Roles that somebody got later are left out, and the
    /// entries show too why somebody may order something about a group. `None`: the answer is about the team as it is now.
    pub(crate) until: Option<ChainSeq>,
    pub(crate) read: &'a mut dyn FnMut(ChainSeq) -> Result<TeamEntry, E>,
    pub(crate) has: Has,
}

impl<E> Answer<'_, E> {
    /// Gathers what is needed, and what that needs, until it goes back to the first entry of the account.
    pub(crate) fn needs(
        &mut self,
        first: impl IntoIterator<Item = Need>,
    ) -> Result<(), NotShown<E>> {
        let mut open: Vec<Need> = first.into_iter().collect();
        while let Some(need) = open.pop() {
            match need {
                Need::Member(id) if self.has.members.insert(id) => {
                    self.how_he_came(id, &mut open)?;
                }
                Need::Device(id) if self.has.devices.insert(id) => {
                    let what = RowId::Device(id);
                    let device = self.team.device(&id).ok_or(NotShown::NoEntry { what })?;
                    let mut places = self.team.places_of_device(&id);
                    let (came, _) = places.next().ok_or(NotShown::NoEntry { what })?;
                    open.push(Need::Member(device.member));
                    self.back_from(came, what, &mut open, |entry| {
                        brings_device(entry.op.order_in_it(), id)
                    })?;
                }
                Need::Member(_) | Need::Device(_) => {}
                Need::Key { id, before } => self.what_a_key_may(id, before, &mut open)?,
                Need::Way {
                    member,
                    way,
                    before,
                    at,
                } => self.his_way((member, way), before, at, &mut open)?,
            }
        }
        Ok(())
    }

    /// The entries that brought a member in and gave him his roles.
    fn how_he_came(&mut self, id: MemberId, open: &mut Vec<Need>) -> Result<(), NotShown<E>> {
        let what = RowId::Member(id);
        let team = self.team;
        let member = team.member(&id).ok_or(NotShown::NoEntry { what })?;
        let mut role: Option<Role> = None;
        let mut has_joined = false;
        for (place, then) in team.places_of_member(&id) {
            if self.until.is_some_and(|until| place > until) {
                break;
            }
            let is_new = role.is_none();
            if is_new {
                self.back_from(place, what, open, |entry| {
                    brings_member(entry.op.order_in_it(), id)
                })?;
            }
            if !has_joined && then.state == MemberState::Active {
                has_joined = true;
                // Whoever opened the account joined with its first entry.
                if place != ChainSeq::MIN {
                    let joins = |entry: &RawEntry| matches!(&entry.op, Op::MemberJoin { member, .. } if *member == id);
                    self.back_from(place, what, open, joins)?;
                }
            }
            if !is_new && role != Some(then.role) {
                self.role_from(place, id, then.role, open)?;
            }
            role = Some(then.role);
        }
        let role = role.ok_or(NotShown::NoEntry { what })?;
        if role != member.role && self.until.is_none() {
            // An order that waited: it counted without an entry of its own.
            self.role_from(member.role_from, id, member.role, open)?;
        }
        Ok(())
    }

    /// The entry that names his newest key, for whoever wants to seal something to him.
    ///
    /// When there is no room for it, it is left out. The answer then still says whether he is there, and to the one who asks
    /// his key is not known. An older key or one that is due is of no use to anybody, so those are not shown.
    fn his_key(&mut self, rows: &TeamRows, id: MemberId) -> Result<(), NotShown<E>> {
        let from = match self.team.member_key_now(&id) {
            MemberKeyNow::Good { at, .. } => at,
            MemberKeyNow::Due(_) | MemberKeyNow::NobodyThere => return Ok(()),
        };
        // The keys with which he joined stand in the entry that is there already.
        if self.has.entries.contains_key(&from) {
            return Ok(());
        }
        let (sent, entry) = self.entry(from)?;
        if !names_keys(entry.op.order_in_it(), id) {
            let what = RowId::Member(id);
            return Err(NotShown::NoEntry { what });
        }
        match self.if_there_is_room(rows, sent, entry)? {
            Room::Taken | Room::Full => Ok(()),
        }
    }

    /// The order that gave a member a role that he has from `place` on.
    fn role_from(
        &mut self,
        place: ChainSeq,
        id: MemberId,
        role: Role,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        let gives_it = |entry: &RawEntry| matches!(entry.op.order_in_it(), Op::MemberRole { member, role: new, .. } if *member == id && *new == role);
        self.back_from(place, RowId::Member(id), open, gives_it)
    }

    fn what_a_key_may(
        &mut self,
        id: SignerId,
        before: ChainSeq,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        let from = self.team.delegation(&id).map(|given| given.log_seq);
        let from = from.filter(|place| *place < before);
        let Some(from) = from.or_else(|| earlier(before)) else {
            return Err(NotShown::NoEntry { what: RowId::State });
        };
        let gives_it = |entry: &RawEntry| matches!(entry.op.order_in_it(), Op::Delegate { key, .. } if key.id() == id);
        self.back_from(from, RowId::State, open, gives_it)
    }

    fn his_way(
        &mut self,
        (id, way): (MemberId, Way),
        before: ChainSeq,
        at: Stamp,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        let what = RowId::Member(id);
        open.push(Need::Member(id));
        let newest: Option<&WaySet> = self.team.member(&id).and_then(|it| it.recovery.as_ref());
        let newest = newest.filter(|set| set.log_seq < before);
        // A new set can wait, and until then the one before it is good.
        let (from, waited) = match newest {
            Some(set) if set.since <= at => (Some(set.log_seq), None),
            Some(set) => (earlier(set.log_seq), Some(set.log_seq)),
            None => (earlier(before), None),
        };
        let from = from.ok_or(NotShown::NoEntry { what })?;
        let sets_it = |entry: &RawEntry| {
            matches!(entry.op.order_in_it(), Op::RecoverySet { member, ways, .. }
                if *member == id && ways.contains_key(&way) && Some(entry.seq) != waited)
        };
        self.back_from(from, what, open, sets_it)
    }

    /// Takes the newest entry up to `place` that is the one that is looked for.
    pub(crate) fn back_from(
        &mut self,
        place: ChainSeq,
        what: RowId,
        open: &mut Vec<Need>,
        is_it: impl Fn(&RawEntry) -> bool,
    ) -> Result<(), NotShown<E>> {
        match self.find(place, what, is_it)? {
            Some((sent, entry)) => self.take(sent, entry, open),
            None => Ok(()),
        }
    }

    /// The newest entry up to `place` that is the one that is looked for. `None`: it is in the answer already.
    pub(crate) fn find(
        &mut self,
        place: ChainSeq,
        what: RowId,
        is_it: impl Fn(&RawEntry) -> bool,
    ) -> Result<Option<(TeamEntry, RawEntry)>, NotShown<E>> {
        // A place behind the head: an order that waited came to its end after the newest entry.
        let head = self.team.head().map(|head| head.seq);
        let mut next = head.map(|head| place.min(head));
        for _ in 0..LOOK_BACK_MOST {
            let Some(place) = next else {
                break;
            };
            if let Some((_, known)) = self.has.entries.get(&place) {
                if is_it(known) {
                    return Ok(None);
                }
            } else {
                let (sent, entry) = self.entry(place)?;
                if is_it(&entry) {
                    return Ok(Some((sent, entry)));
                }
            }
            next = earlier(place);
        }
        Err(NotShown::NoEntry { what })
    }

    pub(crate) fn entry(&mut self, place: ChainSeq) -> Result<(TeamEntry, RawEntry), NotShown<E>> {
        let sent = (self.read)(place).map_err(NotShown::Entry)?;
        let entry = read_entry(&sent).map_err(|_| NotShown::NotAnEntry { place })?;
        if entry.seq == place {
            Ok((sent, entry))
        } else {
            Err(NotShown::NotAnEntry { place })
        }
    }

    /// Puts an entry into the answer, without what a guest does not need, and asks for whoever signed it.
    pub(crate) fn take(
        &mut self,
        sent: TeamEntry,
        entry: RawEntry,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        if self.has.entries.len() >= PROOF_ENTRIES_MOST as usize {
            return Err(NotShown::TooLong);
        }
        let place = entry.seq;
        open.extend(who_signed(&entry));
        if self.until.is_some() {
            self.why_he_may(&entry, open)?;
        }
        let mut cosigners = self.of_a_carried(&sent, &entry, open)?;
        if let Op::MemberJoin { member, .. } = &entry.op {
            let (device, cosigner) = self.confirmed(&sent, place, *member)?;
            open.push(Need::Device(device));
            cosigners.push(cosigner);
        }
        let sent = TeamEntry {
            cosigners: List::new(cosigners).ok_or(NotShown::TooLong)?,
            passkeys: List::new(Vec::new()).ok_or(NotShown::TooLong)?,
            names: Setting::Unset,
            ..sent
        };
        self.has.entries.insert(place, (sent, entry));
        Ok(())
    }

    /// The signatures beside an entry that carries an order, as far as somebody needs them to check it: the one of whoever gave the
    /// order, and when somebody else has put it in, his. Of every other entry the signer stands in it, and there is none.
    pub(crate) fn of_a_carried(
        &self,
        sent: &TeamEntry,
        entry: &RawEntry,
        open: &mut Vec<Need>,
    ) -> Result<Vec<Cosigner>, NotShown<E>> {
        let (Op::OrderCarry { order }, Signer::Device(carrier)) = (&entry.op, entry.signer) else {
            return Ok(Vec::new());
        };
        let place = entry.seq;
        let not_there = || NotShown::NotAnEntry { place };
        let owner_of = |device: &DeviceId| self.team.device(device).map(|device| device.member);
        let signer = order.says().signer;
        let giver = match signer {
            Signer::Device(device) => owner_of(&device),
            Signer::Recovery { member, .. } => Some(member),
            Signer::DelegateKey(_) | Signer::PaymentsKey => None,
        };
        let first = signs_beside(&signer).ok_or_else(not_there)?;
        let all = sent.cosigners.as_slice();
        let given = all.iter().find(|cosigner| cosigner.by == first);
        let mut needed = vec![given.ok_or_else(not_there)?.clone()];
        let carrier = owner_of(&carrier).ok_or_else(not_there)?;
        if giver != Some(carrier) {
            let his = all.iter().find_map(|cosigner| match cosigner.by {
                CosignedBy::Device { device } if owner_of(&device) == Some(carrier) => {
                    Some((device, cosigner.clone()))
                }
                CosignedBy::Device { .. } | CosignedBy::Recovery { .. } => None,
            });
            let (device, his) = his.ok_or_else(not_there)?;
            open.push(Need::Device(device));
            needed.push(his);
        }
        Ok(needed)
    }

    /// The device that confirmed a join: one of whoever invited, or of an owner or administrator when a
    /// service invited.
    fn confirmed(
        &mut self,
        sent: &TeamEntry,
        place: ChainSeq,
        who: MemberId,
    ) -> Result<(DeviceId, Cosigner), NotShown<E>> {
        let what = RowId::Member(who);
        let (invited, _) = self
            .team
            .places_of_member(&who)
            .next()
            .ok_or(NotShown::NoEntry { what })?;
        let (_, invitation) = self.entry(invited)?;
        let team = self.team;
        let owner_of = |device: &DeviceId| team.device(device).map(|device| device.member);
        let inviter = match invitation.order_in_it().signer {
            Signer::Device(device) => Some(owner_of(&device).ok_or(NotShown::NoEntry { what })?),
            Signer::DelegateKey(_) | Signer::PaymentsKey | Signer::Recovery { .. } => None,
        };
        let is_his = |device: &DeviceId| match (owner_of(device), inviter) {
            (Some(owner), Some(inviter)) => owner == inviter,
            (Some(owner), None) => {
                let mut until = team.places_of_member(&owner).rev();
                let then = until.find(|(at, _)| *at < place);
                then.is_some_and(|(_, then)| matches!(then.role, Role::Owner | Role::Admin))
            }
            (None, Some(_) | None) => false,
        };
        let mut all = sent.cosigners.as_slice().iter();
        let found = all.find_map(|cosigner| match cosigner.by {
            CosignedBy::Device { device } if is_his(&device) => Some((device, cosigner.clone())),
            CosignedBy::Device { .. } | CosignedBy::Recovery { .. } => None,
        });
        found.ok_or(NotShown::NoEntry { what })
    }

    /// Whether somebody is in a group: the group that he is in himself, and the groups from there up to the
    /// one that was asked for. When he is not, the group that he was in last.
    fn in_group(
        &mut self,
        rows: &TeamRows,
        id: MemberId,
        group: GroupId,
        now: Stamp,
    ) -> Result<(), NotShown<E>> {
        let team = self.team;
        let Some(member) = team.member_row(&id) else {
            self.has.nobody = Some(RowId::Member(id));
            return Ok(());
        };
        self.needs([Need::Member(id)])?;
        let whole = team.group_row(&group);
        if let Some(everyone) = whole.filter(|group| group.kind == GroupKind::Everyone) {
            // Nobody has a row in this one: his own row says whether he is in it, and since when he is not.
            self.has.others.insert(RowId::Group(group));
            if !is_in_everyone(&member, &everyone, now) {
                self.has.nobody = Some(RowId::InGroup { group, member: id });
            }
            return Ok(());
        }
        let mut best: Option<(bool, ChainSeq, GroupId, Vec<GroupRow>)> = None;
        for direct in team.groups().iter().map(|group| group.id) {
            let Some(newest) = team.places_in_group(&id, &direct).next_back() else {
                continue;
            };
            let Some(way) = way_up(team, direct, group) else {
                continue;
            };
            let row = team.in_group_row(&direct, &id);
            let is_there = row.is_some_and(|row| is_in(&member, &row, &way, now));
            let is_better = best
                .as_ref()
                .is_none_or(|(there, place, ..)| (*there, *place) < (is_there, newest));
            if is_better {
                best = Some((is_there, newest, direct, way));
            }
        }
        let Some((_, _, direct, way)) = best else {
            self.has.nobody = Some(RowId::InGroup { group, member: id });
            return Ok(());
        };
        let itself = RowId::InGroup {
            group: direct,
            member: id,
        };
        if team.in_group_row(&direct, &id).is_some() {
            self.has.others.insert(itself);
        } else {
            self.has.nobody = Some(itself);
        }
        let mut places: BTreeSet<ChainSeq> = team.places_in_group(&id, &direct).collect();
        for above in &way {
            self.has.others.insert(RowId::Group(above.id));
            places.extend(team.places_of_group(&above.id));
        }
        self.while_there_is_room(rows, places)
    }

    /// The entries about groups say how it was at an earlier place. The rows say how it is now, so these are
    /// not needed for that, and the newest ones go in first while there is room.
    fn while_there_is_room(
        &mut self,
        rows: &TeamRows,
        places: BTreeSet<ChainSeq>,
    ) -> Result<(), NotShown<E>> {
        let head = self.team.head().map(|head| head.seq);
        for place in places.into_iter().rev() {
            if self.has.entries.contains_key(&place) || head.is_none_or(|head| place > head) {
                continue;
            }
            let (sent, entry) = self.entry(place)?;
            // A guest does not go by one that a service signed.
            let order = entry.order_in_it();
            if !is_about_a_group(order.op.name()) || !matches!(order.signer, Signer::Device(_)) {
                continue;
            }
            match self.if_there_is_room(rows, sent, entry)? {
                Room::Taken => {}
                Room::Full => break,
            }
        }
        Ok(())
    }

    /// Takes an entry with everything that shows who signed it, or takes none of it.
    fn if_there_is_room(
        &mut self,
        rows: &TeamRows,
        sent: TeamEntry,
        entry: RawEntry,
    ) -> Result<Room, NotShown<E>> {
        let before = self.has.clone();
        let mut open = Vec::new();
        let taken = self
            .take(sent, entry, &mut open)
            .and_then(|()| self.needs(open));
        match taken {
            Ok(()) if self.fits(rows) => Ok(Room::Taken),
            Ok(()) | Err(NotShown::TooLong) => {
                self.has = before;
                Ok(Room::Full)
            }
            Err(other) => Err(other),
        }
    }

    /// Whether the answer still has room (est.: the rows are counted with the longest way that this tree has).
    fn fits(&self, tree: &TeamRows) -> bool {
        let Has {
            entries,
            members,
            devices,
            others,
            ..
        } = &self.has;
        let rows = members.len() + devices.len() + others.len();
        let steps = tree.size().checked_ilog2().unwrap_or(0) as usize + 1;
        let way = 50 * steps;
        let entries: usize = entries.values().map(|(sent, _)| length(sent)).sum();
        rows <= PROOF_ROWS_MOST as usize
            && entries + (rows + 2) * (way + 256) <= PROOF_MOST as usize
    }

    fn proof(self, tree: &TeamRows) -> Result<MemberProof, NotShown<E>> {
        if !self.fits(tree) {
            return Err(NotShown::TooLong);
        }
        let Has {
            entries,
            members,
            devices,
            others,
            nobody,
        } = self.has;
        let members = members.into_iter().map(RowId::Member);
        let devices = devices.into_iter().map(RowId::Device);
        let mut rows = Vec::new();
        for id in members.chain(devices).chain(others) {
            match tree.show(&id)? {
                Shown::There(way) => rows.push(proven(way)?),
                // The tree was made from another state than the one that was handed over with it.
                Shown::NotThere { .. } => return Err(NotShown::Row(NoRow::NotBeside)),
            }
        }
        rows.sort_by_key(|row| row.place);
        let neighbours = match nobody {
            None => Setting::Unset,
            Some(id) => match tree.show(&id)? {
                Shown::There(_) => return Err(NotShown::Row(NoRow::NotBeside)),
                Shown::NotThere { before, after } => Setting::Is(Neighbours {
                    before: beside(before)?,
                    after: beside(after)?,
                }),
            },
        };
        let entries = entries.into_values().map(|(sent, _)| sent).collect();
        Ok(MemberProof {
            entries: List::new(entries).ok_or(NotShown::TooLong)?,
            size: TreeRows::new(tree.size()).ok_or(NotShown::TooLong)?,
            rows: List::new(rows).ok_or(NotShown::TooLong)?,
            neighbours,
        })
    }
}

/// Whoever has to be shown because he gave the order of this entry, and whoever has put it in when that is another device. The
/// payment service says what is paid for, and its key stands in no log.
pub(crate) fn who_signed(entry: &RawEntry) -> Vec<Need> {
    let giver = entry.order_in_it().signer;
    let carrier = Some(entry.signer).filter(|carrier| *carrier != giver);
    let signers = std::iter::once(giver).chain(carrier);
    signers.filter_map(|signer| signs(entry, signer)).collect()
}

fn signs(entry: &RawEntry, signer: Signer) -> Option<Need> {
    let place = entry.seq;
    match signer {
        Signer::Device(device) => Some(Need::Device(device)),
        Signer::DelegateKey(id) => Some(Need::Key { id, before: place }),
        Signer::Recovery { member, way } => Some(Need::Way {
            member,
            way,
            before: place,
            at: entry.at,
        }),
        Signer::PaymentsKey => None,
    }
}

pub(crate) fn earlier(place: ChainSeq) -> Option<ChainSeq> {
    place.get().checked_sub(1).map(ChainSeq::new)
}

fn brings_member(op: &Op, id: MemberId) -> bool {
    matches!(op, Op::Genesis { owner: member, .. } | Op::MemberInvite { member, .. } if *member == id)
}

fn names_keys(op: &Op, id: MemberId) -> bool {
    matches!(
        op,
        Op::Genesis { owner: member, .. }
            | Op::MemberJoin { member, .. }
            | Op::MemberRekey { member, .. }
            if *member == id
    )
}

fn brings_device(op: &Op, id: DeviceId) -> bool {
    matches!(
        op,
        Op::Genesis { device, .. } | Op::MemberJoin { device, .. } | Op::DeviceAdd { device, .. }
            if *device == id
    )
}

pub(crate) fn is_about_a_group(op: OpName) -> bool {
    matches!(
        op,
        OpName::GroupCreate
            | OpName::GroupMember
            | OpName::GroupMove
            | OpName::GroupKind
            | OpName::GroupState
            | OpName::GroupRole
    )
}

/// The groups from `first` up to `last`, when `first` stands somewhere below it now.
pub(crate) fn way_up(team: &TeamState, first: GroupId, last: GroupId) -> Option<Vec<GroupRow>> {
    let mut way = vec![team.group_row(&first)?];
    for _ in 0..=MAX_GROUP_DEPTH {
        let highest = way.last()?;
        if highest.id == last {
            return Some(way);
        }
        way.push(team.group_row(&highest.parent?)?);
    }
    None
}

pub(crate) fn length(sent: &TeamEntry) -> usize {
    let cosigners = sent.cosigners.as_slice().iter();
    let cosigners = cosigners.map(|cosigner| cosigner.signatures.as_bytes().len() + AROUND);
    sent.entry.as_bytes().len()
        + sent.signatures.as_bytes().len()
        + cosigners.sum::<usize>()
        + AROUND
}

fn proven<E>(way: RowWay) -> Result<ProvenRow, NotShown<E>> {
    let RowWay { row, place, path } = way;
    Ok(ProvenRow {
        row: TeamStateRow::new(row).ok_or(NotShown::TooLong)?,
        place: TreePlace::new(place).ok_or(NotShown::TooLong)?,
        path: List::new(path).ok_or(NotShown::TooLong)?,
    })
}

fn beside<E>(way: Option<RowWay>) -> Result<Setting<ProvenRow>, NotShown<E>> {
    match way {
        None => Ok(Setting::Unset),
        Some(way) => proven(way).map(Setting::Is),
    }
}
