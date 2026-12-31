//! What a device knows of the team of one other account.

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{Signed, TeamHead, HEAD_AGE_MOST};
use azlin_known::{Read, Why};
use azlin_regbase::{Beside, Fits, Place, SignerId, SignerPublic, Way};
use azlin_seams::{
    AccountId, ChainSeq, DeviceId, GroupId, Hash48, MemberId, MemberKind, RestoreEpoch, Stamp,
};
use azlin_spaces::{Belongs, InGroup, Moment, OtherTeam, Stood, Whose};
use azlin_teamlog::rows::{
    is_in, is_in_everyone, seal_id, DeviceRow, GroupRow, InGroupRow, KeyIs, MemberKeyRow,
    MemberRow, RowId,
};
use azlin_teamlog::{GroupKind, GroupRole, MemberState, OpName, PublicKeys, Role, MAX_GROUP_DEPTH};

use crate::line::{Held, Line};

/// A row, and the signed head that it was shown under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seen<T> {
    pub(crate) row: T,
    pub(crate) head: ChainSeq,
    pub(crate) signed: Stamp,
}

/// An invitation that somebody signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Invitation {
    pub(crate) secret: Hash48,
    /// `None` when a service invited him, with a key that an administrator gave it.
    pub(crate) inviter: Option<MemberId>,
}

/// The keys of a member out of an entry that a device of his has signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NamedKeys {
    /// The place of the entry.
    pub(crate) place: ChainSeq,
    pub(crate) keys: PublicKeys,
}

impl NamedKeys {
    /// Whether these are the keys that the row names.
    fn are(&self, row: &MemberKeyRow) -> bool {
        self.place == row.from && seal_id(&self.keys) == row.id
    }
}

/// To which key something may be sealed for a member of another account.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: whoever makes the next key of a space, and whoever lets somebody of another account into one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyNow<'a> {
    /// To this one. A device of his has signed the entry that names it.
    Good {
        /// The keys.
        keys: &'a PublicKeys,
        /// The place of that entry in the log of his account.
        from: ChainSeq,
    },
    /// To none until a device of his has made the next one. Example: Carol's phone was stolen, and she has taken it out with
    /// her laptop. The phone still has her old key.
    Due,
}

/// A member, as his entries and his row show him.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Person {
    pub(crate) kind: MemberKind,
    /// `None` for the owner who opened the account.
    pub(crate) invitation: Option<Invitation>,
    /// The place of the entry with which he joined.
    pub(crate) joined: Option<ChainSeq>,
    pub(crate) roles: BTreeMap<ChainSeq, Role>,
    /// The group below which he administrates, since that place. Example: Dora looks after "sales" and all groups in it.
    pub(crate) scopes: BTreeMap<ChainSeq, Option<GroupId>>,
    /// The newest keys of his that an entry has shown. Whoever has not joined has none.
    pub(crate) keys: Option<NamedKeys>,
    pub(crate) row: Option<Seen<MemberRow>>,
}

/// A device, as its entry and its row show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Machine {
    pub(crate) member: MemberId,
    pub(crate) key: SignerPublic,
    pub(crate) came: ChainSeq,
    pub(crate) brought: Brought,
    pub(crate) row: Option<Seen<DeviceRow>>,
}

/// Who has shown that a device, or a way back in, belongs to its member.
///
/// Example: an administrator lets in "a new telephone of Carl". Perhaps he has it in his own pocket. What it signs does not
/// count for more than what the administrator signs himself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Brought {
    /// The member himself: with his invitation, with another device of his, or with his way back in. Or the device that
    /// checks this has read the entry in the log, where every rule was asked.
    ByHimself,
    /// An owner or an administrator, or a device that one of them has let in.
    ByAnother,
}

/// How a member or a device was at one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Was {
    There,
    Waits { until: Stamp },
    Out { since: Stamp },
    NotYet,
    NotKnown,
}

impl Person {
    /// Whether a row can name this key, as far as his entries are known. `None`: the row names none.
    ///
    /// Example: Carol made her key number 2 with entry 45. A row that goes on naming the key of entry 5 would let others seal
    /// to the one that her stolen phone has. A row that names entry 60 may be right: that entry is not known here yet.
    pub(crate) fn can_have(&self, key: Option<&MemberKeyRow>, newest: ChainSeq) -> bool {
        match (key, &self.keys) {
            (None, None) => true,
            (None, Some(_)) | (Some(_), None) => false,
            (Some(key), Some(known)) => {
                known.are(key) || (known.place < key.from && key.from <= newest)
            }
        }
    }

    /// The group below which he administrated before the entry at `place`.
    pub(crate) fn scope_before(&self, place: ChainSeq) -> Option<GroupId> {
        let (_, scope) = self.scopes.range(..place).next_back()?;
        *scope
    }

    /// How he was at a place that he names. The time is the earliest one that it can have been.
    ///
    /// Example: Bob was suspended with entry 40 on Monday, and entry 45 took that back on Thursday. A file names entry 45
    /// or a later one: he was there. Or it names entry 41, and the member list beside it is the one of Tuesday: he may have
    /// signed it on Tuesday, when somebody else had his laptop, or on Friday, before the laptop had read on. Nobody can
    /// say which.
    fn was(&self, at: &Moment) -> Was {
        let mut away = self.row.iter().flat_map(|seen| &seen.row.away);
        // Whoever names a later place has read the log after he came back.
        if away.any(|away| away.covers(at.place, at.time) && at.place < away.to.place) {
            return Was::NotKnown;
        }
        self.was_but_for(at)
    }

    /// How he was when he signed the entry at this place of the log of his own account.
    fn was_right_at(&self, at: &Moment) -> Was {
        let away = self.row.iter().flat_map(|seen| &seen.row.away);
        let mut out = away.filter(|away| away.from.place <= at.place && at.place < away.to.place);
        match out.next() {
            Some(away) => Was::Out {
                since: away.from.at,
            },
            None => self.was_but_for(at),
        }
    }

    /// The same without the times in which he was suspended and which are over.
    fn was_but_for(&self, at: &Moment) -> Was {
        let Some(Seen { row, head, signed }) = &self.row else {
            return Was::NotKnown;
        };
        // Somebody who was suspended can have come back after the head of this row. Whoever was removed never does.
        if row.state == MemberState::Suspended && at.place > *head {
            return Was::NotKnown;
        }
        if row.out_from.is_some_and(|out| at.place >= out) {
            return Was::Out {
                since: row.out_at.unwrap_or(*signed),
            };
        }
        if row.out_from.is_none() && at.place > *head {
            return Was::NotKnown;
        }
        match (self.joined, row.ends) {
            (None, _) => Was::NotYet,
            (Some(joined), _) if at.place < joined => Was::NotYet,
            (Some(_), Some(ends)) if at.time >= ends => Was::Out { since: ends },
            (Some(_), Some(_) | None) => Was::There,
        }
    }

    /// How he was right before `time`, by his newest row.
    fn before(&self, time: Stamp) -> Was {
        let Some(Seen { row, signed, .. }) = &self.row else {
            return Was::NotKnown;
        };
        let mut away = row.away.iter();
        if let Some(away) = away.find(|away| away.from.at < time && time <= away.to.at) {
            return Was::Out {
                since: away.from.at,
            };
        }
        match (row.out_at, row.ends) {
            // He can have come back between this row and that time.
            (Some(_), _) if row.state == MemberState::Suspended && *signed < time => Was::NotKnown,
            (Some(out), _) if out < time => Was::Out { since: out },
            (None, _) if *signed < time => Was::NotKnown,
            (_, Some(ends)) if ends <= time => Was::Out { since: ends },
            (Some(_) | None, Some(_) | None) => match self.joined {
                Some(_) => Was::There,
                None => Was::NotYet,
            },
        }
    }

    /// The role that he had after the entry at `place`, when `row` is his row now.
    ///
    /// A signed order has to have given him the role that the row says. Since when he has it is said by the row,
    /// because an order can wait. What he was before that is said by the entries before that order. `to_come` are orders about
    /// him that stand further back in the answer which is being read.
    pub(crate) fn role_after(
        &self,
        place: ChainSeq,
        row: &MemberRow,
        to_come: Option<&BTreeMap<ChainSeq, Role>>,
    ) -> Option<Role> {
        let gave_it = |(at, role): &(&ChainSeq, &Role)| **at <= row.role_from && **role == row.role;
        let read = self.roles.iter().rev().find(gave_it).map(|(at, _)| *at);
        if row.role_from <= place {
            return read.map(|_| row.role);
        }
        let comes = to_come.and_then(|orders| orders.iter().rev().find(gave_it));
        let given = read.max(comes.map(|(at, _)| *at))?;
        let mut before = self.roles.range(..=place).rev();
        before.find(|(at, _)| **at < given).map(|(_, role)| *role)
    }
}

impl Machine {
    fn was(&self, at: &Moment) -> Was {
        let Some(Seen { row, head, signed }) = &self.row else {
            return Was::NotKnown;
        };
        if at.place < self.came {
            return Was::NotYet;
        }
        if row.out_from.is_some_and(|out| at.place >= out) {
            return Was::Out {
                since: row.taken_out.unwrap_or(*signed),
            };
        }
        if row.out_from.is_none() && at.place > *head {
            return Was::NotKnown;
        }
        match (row.hold, row.taken_out) {
            // Taken out before its hold was over. What it signed until then never counts, at no place.
            (Some(hold), Some(taken_out)) if taken_out <= hold => Was::Out { since: taken_out },
            (Some(hold), _) if at.now < hold => Was::Waits { until: hold },
            // Somebody can have said no between this row and the end of the hold.
            (Some(hold), None) if *signed < hold => Was::NotKnown,
            (Some(_) | None, _) => Was::There,
        }
    }

    /// How it was right before `time`, by its newest row.
    fn before(&self, time: Stamp) -> Was {
        let Some(Seen { row, signed, .. }) = &self.row else {
            return Was::NotKnown;
        };
        match (row.hold, row.taken_out) {
            (_, Some(out)) if out < time => Was::Out { since: out },
            // What it signed in its hold never counts, for it was taken out before the end.
            (Some(hold), Some(out)) if out <= hold => Was::Out { since: out },
            (_, None) if *signed < time => Was::NotKnown,
            (Some(hold), _) if time < hold => Was::Waits { until: hold },
            (Some(_) | None, _) => Was::There,
        }
    }

    /// The same as an answer about the device.
    fn stood(&self, was: Was) -> Read<Stood> {
        match was {
            Was::There => Read::Known(Stood::Is(self.key.clone())),
            Was::Waits { until } => Read::Known(Stood::NotYet { until }),
            Was::Out { since } => Read::Known(Stood::Out { since }),
            Was::NotYet => Read::Known(Stood::IsNot),
            Was::NotKnown => Read::NotKnown(Why::NoAnswer),
        }
    }
}

/// Of the device and its member together.
fn of_both(device: Was, member: Was) -> Was {
    match (device, member) {
        (Was::Out { since }, Was::Out { since: also }) => Was::Out {
            since: since.min(also),
        },
        (Was::Out { since }, _) | (_, Was::Out { since }) => Was::Out { since },
        (Was::NotYet, _) | (_, Was::NotYet) => Was::NotYet,
        (Was::NotKnown, _) | (_, Was::NotKnown) => Was::NotKnown,
        (Was::Waits { until }, _) | (_, Was::Waits { until }) => Was::Waits { until },
        (Was::There, Was::There) => Was::There,
    }
}

/// A direct membership of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direct {
    In {
        role: GroupRole,
        ends: Option<Stamp>,
    },
    Out,
}

/// A group, without its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GroupHeld {
    pub(crate) parent: Option<GroupId>,
    pub(crate) kind: GroupKind,
    pub(crate) ends: Option<Stamp>,
}

/// What an administrator let a service sign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Delegate {
    pub(crate) key: SignerPublic,
    pub(crate) ops: BTreeSet<OpName>,
    pub(crate) expires: Option<Stamp>,
}

/// An entry that was checked: its hash, the hash of the one before it, the time at which it came (`Check::at`), and the hash of
/// the order in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) hash: Hash48,
    pub(crate) prev: Hash48,
    pub(crate) time: Stamp,
    pub(crate) order: Hash48,
}

/// What this device knows of one other account, out of answers to `member_get` that it has checked.
///
/// It begins with the hash of the first entry of the account, which the invitation or the signed grant names,
/// and it takes only what goes back to that entry ([`Account::take`]). It never says "no" for something that was
/// only left out.
///
/// It is kept in memory. A program that wants to keep it on the disk keeps the answers, and takes them again
/// when it starts ([`crate::Head::Kept`]); so a file that somebody has changed is noticed.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: the client, one for each account that has a share in a space, for `Writers::with_others`.
#[derive(Clone, Debug)]
pub struct Account {
    pub(crate) account: AccountId,
    pub(crate) first_entry: Hash48,
    /// The newest signed head that was taken.
    pub(crate) newest: Option<Signed<TeamHead>>,
    /// The highest place of this log that something signed has named.
    pub(crate) least: Option<Place>,
    pub(crate) entries: BTreeMap<ChainSeq, Link>,
    pub(crate) members: BTreeMap<MemberId, Person>,
    pub(crate) devices: BTreeMap<DeviceId, Machine>,
    pub(crate) groups: BTreeMap<GroupId, Line<GroupHeld>>,
    pub(crate) in_groups: BTreeMap<MemberId, BTreeMap<GroupId, Line<Direct>>>,
    pub(crate) delegates: BTreeMap<SignerId, BTreeMap<ChainSeq, Delegate>>,
    pub(crate) ways: BTreeMap<(MemberId, Way), BTreeMap<ChainSeq, (SignerPublic, Brought)>>,
    /// Members and devices that the account does not have, and the head that has shown it.
    pub(crate) nobody: BTreeMap<RowId, Seen<()>>,
    /// About which groups of whom somebody has asked, and the newest head with which the answer came.
    pub(crate) asked: BTreeMap<(MemberId, GroupId), ChainSeq>,
}

impl Account {
    /// An account of which nobody has shown anything yet. `first_entry` is the hash that the invitation, or the
    /// grant in the member list of the space, names for it. It must not come from the storage.
    #[must_use]
    pub fn new(account: AccountId, first_entry: Hash48) -> Account {
        Account {
            account,
            first_entry,
            newest: None,
            least: None,
            entries: BTreeMap::new(),
            members: BTreeMap::new(),
            devices: BTreeMap::new(),
            groups: BTreeMap::new(),
            in_groups: BTreeMap::new(),
            delegates: BTreeMap::new(),
            ways: BTreeMap::new(),
            nobody: BTreeMap::new(),
            asked: BTreeMap::new(),
        }
    }

    /// Forgets what was known before a restore. The numbers of the entries that it took away are given a second
    /// time, so nobody can say which of the old answers still hold.
    pub(crate) fn forget(&mut self) {
        let least = self.least;
        *self = Account {
            least,
            ..Account::new(self.account, self.first_entry)
        };
    }

    /// The newest signed head that was taken, to show it to somebody else.
    #[must_use]
    pub fn head(&self) -> Option<&Signed<TeamHead>> {
        self.newest.as_ref()
    }

    /// Something signed names this place of the log: an entry of the space, the grant of a guest, the table of
    /// a new key. From now on an answer with an older head is refused.
    ///
    /// Example: Carol leaves her company at entry 40. A hacked storage goes on sending the head of entry 39 to
    /// the other side. The next key of the folder names entry 40, so from then on nobody there takes the old
    /// head.
    ///
    /// Implements planning/architecture.md section 5.12.
    ///
    /// Caller: the client, for every place of this log that it reads in a checked entry.
    pub fn must_reach(&mut self, place: Place) {
        let is_later = self.least.is_none_or(|least| match place.beside(&least) {
            Beside::After | Beside::LaterRestore => true,
            Beside::Same | Beside::Before | Beside::EarlierRestore | Beside::OtherHash => false,
        });
        if is_later {
            self.least = Some(place);
        }
    }

    /// The highest place of this log that something signed has shown: the end of the newest head that was taken, or a later
    /// place that somebody has named since. [`None`]: neither has come yet.
    ///
    /// Example: whoever makes the next key of a space writes the place into it that he knows of the company of each guest. From
    /// then on every device of the space refuses an older answer about that company ([`Account::must_reach`]).
    ///
    /// Caller: `azlin-storage-client`, for the table of a new key.
    #[must_use]
    pub fn known_place(&self) -> Option<Place> {
        let shown = self.newest.as_ref().map(|newest| newest.told().place);
        if self.is_behind() {
            self.least
        } else {
            shown
        }
    }

    /// Whether the newest head that was taken comes up to everything that was named. When it does not, ask
    /// again before somebody is judged by it.
    #[must_use]
    pub fn is_behind(&self) -> bool {
        match (&self.least, &self.newest) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(least), Some(newest)) => match least.beside(&newest.told().place) {
                Beside::After | Beside::LaterRestore => true,
                Beside::Same | Beside::Before | Beside::EarlierRestore | Beside::OtherHash => false,
            },
        }
    }

    /// To which key something may be sealed for this member. `now` is the time that the servers have signed, moved on by the
    /// clock that only runs forward.
    ///
    /// [`Read::NotKnown`]: ask the servers for him (`WhoIs::Member`), give the answer to [`Account::take`], and ask here once
    /// more. That happens too when his row is older than a head may be, or when somebody has named a later place: he can have
    /// left since, or have a new key. When it stays like that, he gets no key and the others do.
    /// [`Read::NotThere`]: nobody seals anything to him. He was removed or suspended, his time as an app is over, or the
    /// account has nobody with this number.
    ///
    /// The metadata group of his account can hold back his newest key as long as it can hold back that he has left. It cannot
    /// name one that no device of his has signed.
    ///
    /// Implements planning/architecture.md section 5.12.
    ///
    /// Caller: whoever makes the next key of a space (`azlin-storage-client`, `new_keys`), for each guest in it.
    pub fn key_now(&self, member: &MemberId, now: Stamp) -> Read<KeyNow<'_>> {
        let not_known = Read::NotKnown(Why::NoAnswer);
        let person = self.members.get(member);
        let found = person.and_then(|person| Some((person, person.row.as_ref()?)));
        // His row can have come before the newest head, with an answer about somebody else in between. An order that waited can
        // have taken him out since.
        let newest = || self.newest.as_ref().map(|newest| newest.told().signed);
        let shown = found.map_or_else(newest, |(_, seen)| Some(seen.signed));
        let age = shown.map(|shown| now.as_secs().saturating_sub(shown.as_secs()));
        if age.is_none_or(|age| age > HEAD_AGE_MOST.as_secs()) || self.is_behind() {
            return not_known;
        }
        match self.member(member) {
            Read::Known(Belongs::Yes) => {}
            Read::Known(Belongs::NoMore { .. }) | Read::NotThere => return Read::NotThere,
            Read::NotKnown(why) => return Read::NotKnown(why),
        }
        let Some((person, seen)) = found else {
            return not_known;
        };
        if seen.row.ends.is_some_and(|ends| ends <= now) {
            return Read::NotThere;
        }
        let Some(key) = &seen.row.key else {
            return not_known;
        };
        match (key.state, &person.keys) {
            (KeyIs::Due, _) => Read::Known(KeyNow::Due),
            (KeyIs::Good, _) if self.lost_a_device_after(member, key.from) => not_known,
            (KeyIs::Good, Some(known)) if known.are(key) => Read::Known(KeyNow::Good {
                keys: &known.keys,
                from: known.place,
            }),
            (KeyIs::Good, Some(_) | None) => not_known,
        }
    }

    /// Whether this device knows that one of this member's devices was taken out behind that place. It had the key of that place,
    /// so whatever a server says, the key is not good any more.
    ///
    /// A device that was refused before the end of its wait never had a key.
    fn lost_a_device_after(&self, member: &MemberId, place: ChainSeq) -> bool {
        let mut his = self
            .devices
            .values()
            .filter(|device| device.member == *member);
        his.any(|device| {
            let row = device.row.as_ref().map(|seen| &seen.row);
            row.is_some_and(|row| {
                let had_the_key = match (row.hold, row.taken_out) {
                    (Some(hold), Some(taken_out)) => hold < taken_out,
                    (Some(_) | None, _) => true,
                };
                had_the_key && row.out_from.is_some_and(|out| out > place)
            })
        })
    }

    /// How a device and its member were at a place that something signed names.
    fn both(&self, device: &Machine, at: &Moment) -> Was {
        let Some(person) = self.members.get(&device.member) else {
            return Was::NotKnown;
        };
        of_both(device.was(at), person.was(at))
    }

    /// The same for an entry of the log of this account, at its own place.
    pub(crate) fn both_right_at(&self, device: &Machine, at: &Moment) -> Was {
        let Some(person) = self.members.get(&device.member) else {
            return Was::NotKnown;
        };
        of_both(device.was(at), person.was_right_at(at))
    }

    /// Whether the row came with the newest head, or with one of the same place that is at most as much older as a head
    /// may be. In between an order that waited can have counted, without an entry of its own.
    ///
    /// When something signed names a later place than that head, no row is of now.
    fn is_of_now<T>(&self, seen: &Seen<T>) -> bool {
        !self.is_behind()
            && self.newest.as_ref().is_some_and(|newest| {
                let newest = newest.told();
                let behind = newest
                    .signed
                    .as_secs()
                    .saturating_sub(seen.signed.as_secs());
                newest.place.seq == seen.head && behind <= HEAD_AGE_MOST.as_secs()
            })
    }

    fn is_nobody(&self, id: RowId, place: ChainSeq) -> bool {
        // A row is never taken away, so whoever has none now had none before.
        self.nobody.get(&id).is_some_and(|seen| place <= seen.head)
    }

    /// The group as its row was at that place.
    fn group_at(&self, id: GroupId, place: ChainSeq) -> Option<GroupRow> {
        match self.groups.get(&id)?.at(place, None) {
            Held::Was(held) => Some(GroupRow {
                id,
                parent: held.parent,
                kind: held.kind,
                ends: held.ends,
                changed: place,
            }),
            Held::NotYet | Held::NotKnown => None,
        }
    }

    /// The groups from `first` up to `last`, as they stood above each other at that place.
    fn way_up(&self, first: GroupId, last: GroupId, place: ChainSeq) -> Option<Vec<GroupRow>> {
        let mut way = vec![self.group_at(first, place)?];
        for _ in 0..=MAX_GROUP_DEPTH {
            let highest = way.last()?;
            if highest.id == last {
                return Some(way);
            }
            let above = highest.parent?;
            way.push(self.group_at(above, place)?);
        }
        None
    }

    fn shows_in_group(&self, member: &MemberRow, group: GroupId, at: &Moment) -> bool {
        let everyone = self.group_at(group, at.place);
        if everyone.is_some_and(|everyone| is_in_everyone(member, &everyone, at.time)) {
            return true;
        }
        let direct = self.in_groups.get(&member.id).into_iter().flatten();
        direct.into_iter().any(|(of, line)| {
            let (role, ends) = match line.at(at.place, member.out_from) {
                Held::Was(Direct::In { role, ends }) => (*role, *ends),
                Held::Was(Direct::Out) | Held::NotYet | Held::NotKnown => return false,
            };
            let row = InGroupRow {
                group: *of,
                member: member.id,
                role,
                ends,
            };
            let way = self.way_up(*of, group, at.place);
            way.is_some_and(|way| is_in(member, &row, &way, at.time))
        })
    }
}

impl OtherTeam for Account {
    fn account(&self) -> AccountId {
        self.account
    }

    fn restores(&self) -> Read<RestoreEpoch> {
        match &self.newest {
            Some(head) => Read::Known(head.told().place.restores),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn newest(&self) -> Read<ChainSeq> {
        match &self.newest {
            Some(head) => Read::Known(head.told().place.seq),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn device(&self, device: &DeviceId, member: &MemberId, at: &Moment) -> Read<Stood> {
        let Some(found) = self.devices.get(device) else {
            return if self.is_nobody(RowId::Device(*device), at.place) {
                Read::NotThere
            } else {
                Read::NotKnown(Why::NoAnswer)
            };
        };
        if found.member != *member {
            return Read::Known(Stood::IsNot);
        }
        found.stood(self.both(found, at))
    }

    fn first_entry(&self) -> Hash48 {
        self.first_entry
    }

    fn fits(&self, place: &Place) -> Fits {
        let Some(newest) = &self.newest else {
            return Fits::NotReadYet;
        };
        match place.beside(&newest.told().place) {
            Beside::Same => Fits::Same,
            Beside::OtherHash => Fits::OtherHash,
            Beside::After | Beside::LaterRestore => Fits::NotReadYet,
            Beside::Before => match self.entries.get(&place.seq) {
                Some(known) if known.hash != place.hash => Fits::OtherHash,
                Some(_) | None => Fits::Same,
            },
            // Which entries a restore took away is said by its record, and the metadata group of this device may be
            // another one.
            Beside::EarlierRestore => Fits::Same,
        }
    }

    fn whose(&self, device: &DeviceId, time: Stamp) -> Read<Whose> {
        let Some(found) = self.devices.get(device) else {
            let nobody = self.nobody.get(&RowId::Device(*device));
            return if nobody.is_some_and(|seen| seen.signed >= time) {
                Read::NotThere
            } else {
                Read::NotKnown(Why::NoAnswer)
            };
        };
        match self.members.get(&found.member) {
            Some(person) => Read::Known(Whose {
                member: found.member,
                kind: person.kind,
                key: found.key.clone(),
            }),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn at_time(&self, device: &DeviceId, member: &MemberId, time: Stamp) -> Read<Stood> {
        let Some(found) = self.devices.get(device) else {
            return self.whose(device, time).and_then(|_| Read::NotThere);
        };
        if found.member != *member {
            return Read::Known(Stood::IsNot);
        }
        match self.members.get(member) {
            Some(person) => found.stood(of_both(found.before(time), person.before(time))),
            None => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// Whoever was removed stays out, so that can be from any head. That he is still there, that he is suspended, or that
    /// nobody has his number, is an answer only when it came with the newest head.
    ///
    /// Example: Carol's row came with the head of entry 30, and she leaves with entry 35. Then an answer about Dora
    /// brings the head of entry 40. Nobody has said since whether Carol is there, so somebody has to ask. The same holds when
    /// the table of a new key names entry 40.
    fn member(&self, member: &MemberId) -> Read<Belongs> {
        let not_known = Read::NotKnown(Why::NoAnswer);
        let person = self.members.get(member);
        let Some(seen) = person.and_then(|person| person.row.as_ref()) else {
            let newest = self.newest.as_ref().map(|head| head.told().place.seq);
            let nobody = self.nobody.get(&RowId::Member(*member));
            let nobody = nobody.map(|seen| seen.head);
            return if nobody.is_some() && nobody == newest && !self.is_behind() {
                Read::NotThere
            } else {
                not_known
            };
        };
        let Seen { row, head, signed } = seen;
        match (row.out_from, row.state) {
            (Some(_), MemberState::Suspended) if !self.is_of_now(seen) => not_known,
            (Some(from), _) => Read::Known(Belongs::NoMore {
                from,
                since: row.out_at.unwrap_or(*signed),
            }),
            (None, MemberState::Active) if self.is_of_now(seen) => Read::Known(Belongs::Yes),
            (None, MemberState::Active) => not_known,
            // He never came, so nobody has given him a role with right.
            (None, MemberState::Invited | MemberState::Pending) => not_known,
            // `take` refuses such a row.
            (None, MemberState::Suspended | MemberState::Removed) => Read::Known(Belongs::NoMore {
                from: *head,
                since: *signed,
            }),
        }
    }

    fn rank(&self, member: &MemberId, at: &Moment) -> Read<Role> {
        let not_shown = Read::NotKnown(Why::NoAnswer);
        let Some(person) = self.members.get(member) else {
            return if self.is_nobody(RowId::Member(*member), at.place) {
                Read::NotThere
            } else {
                not_shown
            };
        };
        match (person.was(at), &person.row) {
            (Was::There, Some(seen)) => person
                .role_after(at.place, &seen.row, None)
                .map_or(not_shown, Read::Known),
            // Only a device waits.
            (Was::There | Was::Waits { .. } | Was::NotKnown, _) => not_shown,
            (Was::Out { .. } | Was::NotYet, _) => Read::NotThere,
        }
    }

    fn in_group(&self, member: &MemberId, group: &GroupId, at: &Moment) -> Read<InGroup> {
        let not_shown = Read::NotKnown(Why::NoAnswer);
        let Some(person) = self.members.get(member) else {
            return not_shown;
        };
        let (Was::There, Some(seen)) = (person.was(at), &person.row) else {
            return not_shown;
        };
        let Some(role) = person.role_after(at.place, &seen.row, None) else {
            return not_shown;
        };
        // The member as he was at that place: active, and in the role that he had there.
        let then = MemberRow {
            role,
            state: MemberState::Active,
            ..seen.row.clone()
        };
        if self.shows_in_group(&then, *group, at) {
            return Read::Known(InGroup::Yes);
        }
        match self.asked.get(&(*member, *group)) {
            Some(head) if at.place <= *head => Read::Known(InGroup::NotShown),
            Some(_) | None => not_shown,
        }
    }
}
