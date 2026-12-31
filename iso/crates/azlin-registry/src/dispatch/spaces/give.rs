//! What somebody gets who asks for sealed keys (`space_key_get`).
//!
//! | he asks for | he gets |
//! |---|---|
//! | the keys of a space | those that are sealed to him, to a group in which he is, and the older ones that his rights reach back to ([`fetch`]). A guest gets his own there too |
//! | his own keys | his key for the device that asks and for his ways back, his older keys, and the key of the names in the team log |
//! | the keys of a group | those that are sealed to him, or to a group below it in which he is |
//! | the note | what the device that let this one in has left for it |
//! | who has no wrap | everybody who should have the newest key and cannot open it yet, when he has that key himself. An admin hears of each person whether the company can open his files |
//! | the key of a file request | the word that he may see who made it: he sends files to it, or reads in the space |
//!
//! No sealed key says more to somebody else than that it is there, so what is held back is held back for another reason: a company has 10,000
//! people, and nobody loads the wraps of all of them to find his own.
//!
//! [`fetch`]: super::fetch

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azlin_regbase::{AccountId, DeviceId, LeaderTime, RequestId, SpaceId, UserGroupId};
use azlin_seams::{ChainSeq, Epoch, KeyId, MemberId};
use azlin_spaces::SpaceState;
use azlin_teamlog::{Claim, Device, KeysNow, NewestKey, Role, SealsTo, TeamState};
use azlin_wire::refuse::Missing;
use azlin_wire::values::{SealedNote, Setting};
use azlin_wire::verbs::{
    KeyOf, KeysOf, MissingWrap, Rest, SpaceKeyGet, WrapKind, WrapPlace, WrappedKey,
};

use super::fetch::{
    self, may_fetch, who_should_have, Begin, Bringer, MayFetch, NoRight, Part, Reader, KEYS_PART,
};
use super::keys::id_of;
use super::list_now;
use super::receivers::Receivers;
use crate::check::Who;
use crate::damaged::Room;
use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::team_log::{later, team_now, NoTeam};
use crate::dispatch::Checks;
use crate::entries::EntriesLimit;
use crate::error::StoreError;
use crate::rows::{DeviceState, MemberState};
use crate::space_rows::Further;
use crate::store::RegistryRead;
use crate::team_rows::{each_team_row, TeamFact, TeamKey, TeamKeyOf, TeamRowKey};

/// The most names in one answer about who has no wrap.
const MISSING_PART: usize = azlin_wire::limits::ENVELOPES_MOST as usize;

/// What somebody gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Given {
    Keys(Part),
    Note(SealedNote),
    /// Who should have the key and has no wrap of it.
    Missing {
        wraps: Vec<MissingWrap>,
        rest: Rest,
    },
    /// He may see the signed entry with the key of this file request, and the entries that made its signer a manager. The request is open.
    RequestProof {
        space: SpaceId,
        request: RequestId,
    },
    Not(NotGiven),
}

/// Why he gets nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotGiven {
    /// He may not have this key. A group that does not exist gives the same answer, so nobody finds out which there are.
    #[error("he may not have this key")]
    NoRight,
    #[error("there is no {0:?}")]
    NoSuch(Missing),
    /// He asked who has no wrap of a key, and a newer one is there.
    #[error("the newest key is {newest}")]
    OtherKey { newest: Epoch },
}

/// What this one gets of the account that has the space, or of his own account.
///
/// # Errors
///
/// A row cannot be read. That is never "there is no key": a device that hears that says so to its person.
///
/// Caller: `space_key_get`.
pub fn given(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    by: &Who,
    account: &AccountId,
    ask: &SpaceKeyGet,
    now: LeaderTime,
) -> Result<Given, StoreError> {
    let from = Begin {
        oldest: ask.from,
        after: match ask.after {
            Setting::Unset => None,
            Setting::Is(after) => Some(after),
        },
    };
    let team = match team_now(rows, checks.teams, account, now) {
        Ok(team) => team,
        Err(NoTeam::NotBegun) => return Ok(Given::Not(NotGiven::NoRight)),
        Err(NoTeam::Unreadable(why)) => return Err(why),
    };
    // A guest is asked for in the log of his own company.
    let own = if by.account == *account {
        Arc::clone(&team)
    } else {
        match team_now(rows, checks.teams, &by.account, now) {
            Ok(own) => own,
            Err(NoTeam::NotBegun) => return Ok(Given::Not(NotGiven::NoRight)),
            Err(NoTeam::Unreadable(why)) => return Err(why),
        }
    };
    let asked = Asked {
        rows,
        checks,
        by,
        account: *account,
        team: &team,
        own: &own,
        now,
    };
    if !asked.is_in_by_his_row()? {
        return Ok(Given::Not(NotGiven::NoRight));
    }
    let given = match ask.of {
        KeysOf::Space { space } => asked.keys_of_the_space(&space, from),
        KeysOf::Owner => asked.own_keys(from),
        KeysOf::Group { group } => asked.keys_of_the_group(&group, from),
        KeysOf::Note => asked.note(),
        KeysOf::Missing { of } => asked.missing(of, from),
        KeysOf::Request { space, request } => asked.request(space, request),
    };
    match given {
        Ok(given) => Ok(given),
        Err(No::Is(why)) => Ok(Given::Not(why)),
        Err(No::NotRead(why)) => Err(why),
    }
}

/// Why there is no answer with keys.
enum No {
    Is(NotGiven),
    NotRead(StoreError),
}

impl From<StoreError> for No {
    fn from(why: StoreError) -> No {
        No::NotRead(why)
    }
}

impl From<NotGiven> for No {
    fn from(why: NotGiven) -> No {
        No::Is(why)
    }
}

/// One question.
struct Asked<'a, R: ?Sized> {
    rows: &'a R,
    checks: &'a Checks<'a>,
    by: &'a Who,
    /// The account that has the keys.
    account: AccountId,
    team: &'a TeamState,
    /// The team of whoever asks. For everybody but a guest it is the same one.
    own: &'a TeamState,
    now: LeaderTime,
}

impl<R: RegistryRead + ?Sized> Asked<'_, R> {
    fn keys_now(&self) -> Result<KeysNow<'_>, StoreError> {
        self.team.keys_now(self.now).map_err(|_| NOT_ALL_READ)
    }

    /// The member of this account who asks, when he is still in the team.
    fn own_member(&self) -> Result<MemberId, No> {
        let newest = self.team.head().ok_or(NotGiven::NoRight)?.seq;
        let then = self.team.at_place(newest).map_err(|_| NOT_ALL_READ)?;
        if self.by.account == self.account && then.is_active(&self.by.member, self.now) {
            Ok(self.by.member)
        } else {
            Err(NotGiven::NoRight.into())
        }
    }

    /// Whether the row of whoever asks says that he is in his account. The log is asked for each kind of key.
    ///
    /// Example: Bob was taken out on Friday, and on Saturday an older copy came back. The log in it still has Bob, and only his row says that he
    /// is out. The key of "Sales" is sealed to his own key, and his laptop still has that one.
    fn is_in_by_his_row(&self) -> Result<bool, StoreError> {
        let row = self.rows.member(&self.by.account, &self.by.member)?;
        Ok(row.is_some_and(|row| match row.state {
            MemberState::Active => true,
            MemberState::Pending
            | MemberState::Invited
            | MemberState::Suspended
            | MemberState::Removed => false,
        }))
    }

    /// Whether a device counts: the log and its row both say so. The row changes with the order that ends the wait, on every server at the same
    /// place of the orders.
    ///
    /// Example: Anna's paper was stolen, and the thief's laptop waits for 48 hours. One server has a clock that runs two days ahead. By the log
    /// alone the laptop would count there at once, and the thief would get the keys that her paper opens.
    fn counts(&self, device: &Device) -> Result<bool, StoreError> {
        if !device.state.is_active_at(self.now) {
            return Ok(false);
        }
        let row = self.rows.device(&device.id)?;
        Ok(row.is_some_and(|row| match row.state {
            DeviceState::Active => true,
            DeviceState::Pending | DeviceState::Revoked => false,
        }))
    }

    // ---- a space ----

    /// What whoever asks may have of the keys of this space.
    fn may_fetch(&self, list: &SpaceState) -> Result<MayFetch, NoRight> {
        let by = Reader {
            account: self.by.account,
            member: self.by.member,
        };
        may_fetch(&by, list, self.own, self.now)
    }

    fn keys_of_the_space(&self, space: &SpaceId, from: Begin) -> Result<Given, No> {
        let list = list_now(self.rows, self.checks.spaces, &self.account, space)?;
        let list = list.ok_or(NotGiven::NoSuch(Missing::Space))?;
        let may = self.may_fetch(&list).map_err(|_| NotGiven::NoRight)?;
        // Whoever only sends files hears that no key is for them. An empty list would say that one is still to come.
        if !may.has_the_key() {
            return Err(NotGiven::NoRight.into());
        }
        let part = fetch::part(self.rows, &list, &may, from, KEYS_PART)?;
        Ok(Given::Keys(part))
    }

    /// Who may see the entry with the key of a file request: whoever reads in the space, and whoever may send files to this request. There is one
    /// answer for a request that never was, one that has ended and one that is somebody else's.
    fn request(&self, space: SpaceId, request: RequestId) -> Result<Given, No> {
        const NONE: NotGiven = NotGiven::NoSuch(Missing::Request);
        let list = list_now(self.rows, self.checks.spaces, &self.account, &space)?;
        let list = list.ok_or(NONE)?;
        let may = self.may_fetch(&list).map_err(|_| NONE)?;
        let row = list.request(&request);
        let is_open = row.is_some_and(|row| row.ended_at.is_none());
        if is_open && (may.has_the_key() || may.sends_to(&list, &request)) {
            Ok(Given::RequestProof { space, request })
        } else {
            Err(NONE.into())
        }
    }

    // ---- his own keys ----

    /// The keys of the person who asks.
    ///
    /// Example: Anna's old phone gets key 3 of hers as it is sealed to that phone, and nothing that is sealed to her laptop. A telephone that came
    /// back with the printed code has no wrap of its own yet, and opens the one for the code.
    fn own_keys(&self, from: Begin) -> Result<Given, No> {
        let me = self.own_member()?;
        let device = match self.by.device.and_then(|id| self.team.device(&id)) {
            Some(device) if self.counts(device)? => Some(id_of(&device.keys)),
            Some(_) | None => None,
        };
        let is_for_me = |place: &WrapPlace| match place.kind {
            WrapKind::MemberKey => device == Some(place.recipient),
            WrapKind::Recovery => device.is_some(),
            WrapKind::Older => true,
            // The company opens this one.
            WrapKind::Escrow => false,
            WrapKind::GroupKey | WrapKind::SpaceKey | WrapKind::Names => false,
        };
        let mut first = First::new(from);
        let of = TeamKeyOf::Member(me);
        let start = TeamRowKey::Key {
            of,
            place: from.place(),
        };
        each_team_row(
            self.rows,
            &self.account,
            start,
            |row| -> Result<Further, StoreError> {
                let TeamFact::Key(key) = row.fact else {
                    return Ok(Further::Enough);
                };
                if key.of != of || first.is_full() {
                    return Ok(Further::Enough);
                }
                if is_for_me(&key.place) {
                    first.take(&key);
                }
                Ok(Further::Yes)
            },
        )?;
        let mut names = First::new(from);
        self.sealed_to(TeamKeyOf::Names, &self.keys_of_person(&me), &mut names)?;
        first.join(names);
        Ok(Given::Keys(first.part()))
    }

    /// The ids of all keys that a person ever had.
    fn keys_of_person(&self, member: &MemberId) -> BTreeSet<KeyId> {
        let keys = self.team.keys_of(member).iter();
        keys.map(|key| id_of(&key.keys)).collect()
    }

    // ---- a group ----

    fn keys_of_the_group(&self, group: &UserGroupId, from: Begin) -> Result<Given, No> {
        let me = self.own_member()?;
        if self.keys_now()?.claim_to_group(&me, group) == Claim::No {
            return Err(NotGiven::NoRight.into());
        }
        let mut mine = self.keys_of_person(&me);
        // The key of "Sales" is sealed to "Sales Berlin", and Bob is only in that one.
        let newest = self.team.head().ok_or(NOT_ALL_READ)?.seq;
        let then = self.team.at_place(newest).map_err(|_| NOT_ALL_READ)?;
        for in_it in then.groups_of(&me, self.now) {
            let row = self.team.groups().get(&in_it);
            if row.and_then(|row| row.parent) == Some(*group) {
                mine.extend(self.keys_of_group(&in_it)?);
            }
        }
        let mut first = First::new(from);
        self.sealed_to(TeamKeyOf::Group(*group), &mine, &mut first)?;
        Ok(Given::Keys(first.part()))
    }

    /// The ids of all keys that a group ever had. A key of last year is sealed to one of last year.
    fn keys_of_group(&self, group: &UserGroupId) -> Result<Vec<KeyId>, StoreError> {
        let mut ids = Vec::new();
        let mut place = self.team.head().map(|head| head.seq);
        while let Some(at) = place {
            let named = self.team.group_key_at(group, at);
            let Some(named) = named.map_err(|_| NOT_ALL_READ)? else {
                break;
            };
            let public = &named.key.public;
            ids.push(KeyId::of_sealing(public.suite(), public.keys()));
            place = named.at.get().checked_sub(1).map(ChainSeq::new);
        }
        Ok(ids)
    }

    /// Reads the wraps of a key for a few receivers. A group can have 10,000 members, so the others are never read: for each number of the key one
    /// look says that there is such a number, and one for each receiver whether his wrap lies there.
    fn sealed_to(
        &self,
        of: TeamKeyOf,
        mine: &BTreeSet<KeyId>,
        first: &mut First,
    ) -> Result<(), StoreError> {
        let kind = match of {
            TeamKeyOf::Group(_) => WrapKind::GroupKey,
            TeamKeyOf::Names => WrapKind::Names,
            TeamKeyOf::Member(_) => return Ok(()),
        };
        let mut from = Some(first.from.place().epoch);
        while let Some(at) = from {
            let Some(epoch) = self.next_number(of, at)? else {
                break;
            };
            for recipient in mine {
                let place = WrapPlace {
                    epoch,
                    kind,
                    recipient: *recipient,
                };
                let key = TeamRowKey::Key { of, place };
                match self.rows.team_row(&self.account, &key)?.map(|row| row.fact) {
                    None => {}
                    Some(TeamFact::Key(key)) => first.take(&key),
                    Some(
                        TeamFact::Note(..)
                        | TeamFact::Way(_)
                        | TeamFact::Newest(_)
                        | TeamFact::Gone(_),
                    ) => return Err(OTHER_ROW),
                }
            }
            if first.is_full() {
                break;
            }
            from = epoch.next();
        }
        Ok(())
    }

    /// The first number from `at` on under which a wrap of this key lies here.
    fn next_number(&self, of: TeamKeyOf, at: Epoch) -> Result<Option<Epoch>, StoreError> {
        let from = TeamRowKey::first_wrap(of, at);
        let one = EntriesLimit::new(1)?;
        let page = self.rows.team_rows_page(&self.account, &from, one)?;
        Ok(page.into_iter().next().and_then(|row| match row.fact {
            TeamFact::Key(key) if key.of == of => Some(key.place.epoch),
            TeamFact::Key(_)
            | TeamFact::Note(..)
            | TeamFact::Way(_)
            | TeamFact::Newest(_)
            | TeamFact::Gone(_) => None,
        }))
    }

    // ---- the note ----

    fn note(&self) -> Result<Given, No> {
        // The protocol has no word of its own for a note that nobody left. The client asks for nothing else with this question.
        const NONE: NotGiven = NotGiven::NoSuch(Missing::Person);
        self.own_member()?;
        let device: DeviceId = self.by.device.ok_or(NONE)?;
        let row = self
            .rows
            .team_row(&self.account, &TeamRowKey::Note(device))?;
        match row.map(|row| row.fact) {
            None => Err(NONE.into()),
            Some(TeamFact::Note(_, note)) => Ok(Given::Note(note)),
            Some(TeamFact::Key(_) | TeamFact::Way(_) | TeamFact::Newest(_) | TeamFact::Gone(_)) => {
                Err(OTHER_ROW.into())
            }
        }
    }

    // ---- who has no wrap ----

    /// Everybody who should have this key and has no wrap of it. Only somebody who may have the key himself is told: he can seal it for them.
    fn missing(&self, of: KeyOf, from: Begin) -> Result<Given, No> {
        let after = from.after.map(|after| MissingWrap {
            kind: after.kind,
            recipient: after.recipient,
        });
        let (wraps, rest) = match of {
            KeyOf::Space { space } => {
                let list = list_now(self.rows, self.checks.spaces, &self.account, &space)?;
                let list = list.ok_or(NotGiven::NoSuch(Missing::Space))?;
                // A guest brings no keys for others (`adds`), so he hears of nobody who has none.
                self.own_member()?;
                let may = self.may_fetch(&list).ok();
                let may = may.filter(MayFetch::has_the_key);
                let may = may.ok_or(NotGiven::NoRight)?;
                let newest = list.key_epoch();
                is_newest(from.oldest, newest)?;
                let grants = newest.map(|newest| who_should_have(&list, newest));
                let whom = grants.into_iter().flatten().map(|grant| grant.grantee);
                let (rows, teams) = (self.rows, self.checks.teams);
                let guests = OtherAccounts::new(rows, teams, self.account, self.now);
                let receivers = Receivers::of(whom, self.team, &guests, self.now)?;
                let asks = self.by.device.map(|device| Bringer {
                    team: self.team,
                    device,
                    may: &may,
                    now: self.now,
                });
                let after = after.as_ref();
                fetch::missing(rows, &list, &receivers, asks.as_ref(), after, MISSING_PART)?
            }
            KeyOf::Member { member } => {
                let should = self.should_have_the_key_of(&member, from.oldest)?;
                self.without(TeamKeyOf::Member(member), from.oldest, should, after)?
            }
            KeyOf::Group { group } => {
                let should = self.should_have_the_key_of_the_group(&group, from.oldest)?;
                self.without(TeamKeyOf::Group(group), from.oldest, should, after)?
            }
            KeyOf::Names => {
                let should = self.should_have_the_key_of_the_names(from.oldest)?;
                self.without(TeamKeyOf::Names, from.oldest, should, after)?
            }
        };
        Ok(Given::Missing { wraps, rest })
    }

    /// Those to whom the newest key of a person has to be sealed: his devices, his ways back, and his company when it opens his files.
    ///
    /// An admin hears about the company alone. Example: it has a new recovery key since Monday, and Bob's app has not sealed his key to it yet.
    /// On the day on which he leaves it would be too late to notice.
    fn should_have_the_key_of(
        &self,
        member: &MemberId,
        asked: Epoch,
    ) -> Result<BTreeSet<MissingWrap>, No> {
        let me = self.own_member()?;
        if me != *member {
            match self.team.member(&me).map(|asks| asks.role) {
                Some(Role::Owner | Role::Admin) => {}
                Some(Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest) | None => {
                    return Err(NotGiven::NoRight.into());
                }
            }
        }
        let row = self.team.member(member).ok_or(NotGiven::NoRight)?;
        is_newest(asked, row.keys.as_ref().map(|_| row.key_epoch))?;
        let company = self.team.escrow_pub().filter(|_| row.managed);
        let company = company.map(|key| MissingWrap {
            kind: WrapKind::Escrow,
            recipient: KeyId::of_sealing(key.suite(), key.keys()),
        });
        if me != *member {
            return Ok(company.into_iter().collect());
        }
        let mut should = BTreeSet::new();
        for device in self.team.devices_of(member) {
            if self.counts(device)? {
                should.insert(MissingWrap {
                    kind: WrapKind::MemberKey,
                    recipient: id_of(&device.keys),
                });
            }
        }
        let sets = self.team.ways_of(member);
        let ways = sets.iter().flat_map(|set| set.ways.values());
        let ways = ways.map(|way| MissingWrap {
            kind: WrapKind::Recovery,
            recipient: KeyId::of_sealing(way.seal.suite(), way.seal.keys()),
        });
        should.extend(ways.chain(company));
        Ok(should)
    }

    /// Everybody who works here: the names of the colleagues are sealed to his newest key. There is one key of the names, and its number is always 1.
    fn should_have_the_key_of_the_names(&self, asked: Epoch) -> Result<BTreeSet<MissingWrap>, No> {
        let me = self.own_member()?;
        let keys = self.keys_now()?;
        if keys.claim_to_names(&me) == Claim::No {
            return Err(NotGiven::NoRight.into());
        }
        is_newest(asked, self.team.names_key().map(|_| Epoch::FIRST))?;
        let ids = keys
            .receivers_of_names()
            .filter_map(|id| match keys.of(SealsTo::Member(id)) {
                NewestKey::Good { id } => Some(id),
                // Nobody can seal to him now.
                NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => None,
            });
        let kind = WrapKind::Names;
        Ok(ids
            .map(|recipient| MissingWrap { kind, recipient })
            .collect())
    }

    fn should_have_the_key_of_the_group(
        &self,
        group: &UserGroupId,
        asked: Epoch,
    ) -> Result<BTreeSet<MissingWrap>, No> {
        let me = self.own_member()?;
        let keys = self.keys_now()?;
        if keys.claim_to_group(&me, group) == Claim::No {
            return Err(NotGiven::NoRight.into());
        }
        is_newest(asked, self.team.group_key(group).map(|key| key.epoch))?;
        let receivers = keys.receivers_of_group(group).into_iter();
        let ids = receivers.filter_map(|whom| match keys.of(whom) {
            NewestKey::Good { id } => Some(id),
            // Nobody can seal to him now.
            NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => None,
        });
        let kind = WrapKind::GroupKey;
        Ok(ids
            .map(|recipient| MissingWrap { kind, recipient })
            .collect())
    }

    /// Whether the device that asks could put a new wrap into this place. Whoever asks without a device brings none.
    fn room_beside(&self, lies: &TeamKey) -> Result<Room, StoreError> {
        match &self.by.device {
            Some(device) => later::may_replace(self.team, device, lies, self.now),
            None => Ok(Room::Taken),
        }
    }

    /// Those of them for whom no wrap lies here, from the one behind `after` on. Of one that does not open only a device hears that may bring the next
    /// one: else it would do so again and again.
    fn without(
        &self,
        of: TeamKeyOf,
        epoch: Epoch,
        should: BTreeSet<MissingWrap>,
        after: Option<MissingWrap>,
    ) -> Result<(Vec<MissingWrap>, Rest), StoreError> {
        let mut wraps = Vec::new();
        for wrap in should {
            if after.is_some_and(|after| wrap <= after) {
                continue;
            }
            let place = WrapPlace {
                epoch,
                kind: wrap.kind,
                recipient: wrap.recipient,
            };
            let key = TeamRowKey::Key { of, place };
            match self.rows.team_row(&self.account, &key)?.map(|row| row.fact) {
                Some(TeamFact::Key(lies)) => match self.room_beside(&lies)? {
                    // Somebody calls it damaged. It is given out, and counts as missing.
                    Room::Open(_) => {}
                    Room::Taken => continue,
                },
                None => {}
                Some(
                    TeamFact::Note(..) | TeamFact::Way(_) | TeamFact::Newest(_) | TeamFact::Gone(_),
                ) => return Err(OTHER_ROW),
            }
            if wraps.len() >= MISSING_PART {
                return Ok((wraps, Rest::More));
            }
            wraps.push(wrap);
        }
        Ok((wraps, Rest::End))
    }
}

const NOT_ALL_READ: StoreError = StoreError::Corrupt("the state of a team without its past");
const OTHER_ROW: StoreError = StoreError::Corrupt("a row of the team in another place");

/// Only the newest key is sealed for others. Whoever asks about another one hears which it is.
fn is_newest(asked: Epoch, newest: Option<Epoch>) -> Result<(), No> {
    match newest {
        Some(newest) if newest == asked => Ok(()),
        Some(newest) => Err(NotGiven::OtherKey { newest }.into()),
        None => Err(NotGiven::NoRight.into()),
    }
}

/// The first keys of an answer in the order of their places: one more than it has room for, so that it can say whether more follow.
struct First {
    from: Begin,
    keys: BTreeMap<WrapPlace, WrappedKey>,
}

impl First {
    const fn new(from: Begin) -> First {
        First {
            from,
            keys: BTreeMap::new(),
        }
    }

    fn take(&mut self, key: &TeamKey) {
        if self.from.holds(&key.place) {
            self.keys.insert(key.place, key.wrapped());
        }
    }

    /// The keys come in the order of their numbers, so after this many none comes that belongs before them.
    fn is_full(&self) -> bool {
        self.keys.len() > KEYS_PART
    }

    fn join(&mut self, other: First) {
        self.keys.extend(other.keys);
    }

    fn part(self) -> Part {
        let rest = if self.keys.len() > KEYS_PART {
            Rest::More
        } else {
            Rest::End
        };
        Part {
            keys: self.keys.into_values().take(KEYS_PART).collect(),
            rest,
        }
    }
}

#[cfg(test)]
#[path = "give_test.rs"]
mod tests;
