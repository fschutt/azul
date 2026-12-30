//! Wrapped keys of persons and groups that come without an entry of the log (`keys_add`).
//!
//! | example | the wrap |
//! |---|---|
//! | an admin has let Bob's new laptop in, and Bob's phone was off | the phone seals Bob's key for the laptop as soon as it is on |
//! | Carl has made a new key, and "Sales" is not sealed to it yet | somebody of "Sales" seals the key of the group to Carl's new key |
//! | the company has a new recovery key | each device of somebody whose files it may open seals his key to it |
//! | Bob has joined, and knows his colleagues only by their numbers | a device of somebody who works here seals the key of the names to Bob |
//! | whoever had Anna's phone sealed rubbish as "key 1" to key 2 | her laptop has key 1 and seals it to key 3 |
//!
//! It gives nobody a right: the one for whom a wrap is meant has to have a claim to the key already, and so has the one who brings it. A wrap
//! that lies there stays, or somebody with a stolen device could replace the only good one with rubbish.
//!
//! One that does not open is called damaged by whoever should open it ([`damaged`]). It stays too, until another device brings a good one
//! ([`crate::damaged`]).

use azlin_keys::{Epoch, KeyId};
use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, UserGroupId};
use azlin_teamlog::{Claim, Device, KeysNow, NewestKey, Role, SealsTo, TeamState};
use azlin_wire::verbs::{CalledDamaged, WrapAdded, WrapAt, WrapKind, WrapPlace, WrappedKey};

use super::keys::{id_of, id_of_group_key};
use super::outside::context;
use crate::damaged::{Brings, Called, Next, Room, Whose, Word};
use crate::dispatch::spaces::sealed::{before, outside, Opens};
use crate::error::StoreError;
use crate::store::RegistryRead;
use crate::team_rows::{TeamFact, TeamKey, TeamKeyOf, TeamRowKey};

/// What becomes of one wrap, and its row when it is new. `by` is the device that brings it and has sealed it. Its signature was looked at
/// before.
///
/// # Errors
///
/// The store did not answer, or this state of the team began without its past.
///
/// Caller: the order `keys_add`, for every key that is none of a space.
pub(crate) fn one(
    rows: &impl RegistryRead,
    team: &TeamState,
    account: &AccountId,
    by: &DeviceId,
    wrap: &WrappedKey,
    now: LeaderTime,
) -> Result<(WrapAdded, Option<TeamKey>), StoreError> {
    let Ok(of) = TeamKeyOf::try_from(wrap.of) else {
        return Ok((WrapAdded::NoClaim, None));
    };
    let Some(brings) = on_now(team, by, now) else {
        return Ok((WrapAdded::NoClaim, None));
    };
    let place = wrap.place();
    let to = match belongs_there(team, of, &brings.member, &place, now)? {
        Ok(to) => to,
        Err(why) => return Ok((why, None)),
    };
    let Some(context) = context(team, wrap) else {
        return Ok((WrapAdded::NotNewest, None));
    };
    if let Err(why) = outside(by, wrap, &context) {
        return Ok((WrapAdded::Unsound { why }, None));
    }
    let called = match lies_there(rows, account, of, place)? {
        None => Called::Never,
        Some(there) => match room_beside(team, to, &there, brings, now) {
            Room::Open(called) => called,
            Room::Taken => return Ok((WrapAdded::AlreadyThere, None)),
        },
    };
    let row = TeamKey {
        of,
        place,
        envelope: wrap.envelope.clone(),
        called,
    };
    Ok((WrapAdded::Stored, Some(row)))
}

/// Whether a new wrap from this device would take the place of the one that lies there. The step that takes one asks the same ([`one`]), so nobody
/// hears of a place for which they would bring a wrap in vain.
///
/// # Errors
///
/// This state of the team began without its past.
///
/// Caller: `space_key_get`, when a device asks who misses a key.
pub(crate) fn may_replace(
    team: &TeamState,
    by: &DeviceId,
    there: &TeamKey,
    now: LeaderTime,
) -> Result<Room, StoreError> {
    // Nobody called it damaged. That is the case for nearly every wrap of a list, so nothing is decoded for it.
    if !there.called.is_missing() {
        return Ok(Room::Taken);
    }
    let Some(brings) = on_now(team, by, now) else {
        return Ok(Room::Taken);
    };
    let to = belongs_there(team, there.of, &brings.member, &there.place, now)?;
    Ok(match to {
        Ok(to) => room_beside(team, to, there, brings, now),
        Err(_) => Room::Taken,
    })
}

/// What becomes of the word that the wrap at this place does not open, and its row when that is written down. `by` is the device that says it.
///
/// Only the one for whom the wrap is can say it. That is asked before the look whether one lies there: else a stranger would learn who has which key.
///
/// # Errors
///
/// The store did not answer, or this state of the team began without its past.
///
/// Caller: the order `keys_add`, for every key that is none of a space.
pub(crate) fn damaged(
    rows: &impl RegistryRead,
    team: &TeamState,
    account: &AccountId,
    by: &DeviceId,
    at: &WrapAt,
    now: LeaderTime,
) -> Result<(CalledDamaged, Option<TeamKey>), StoreError> {
    const NOT_THEIRS: (CalledDamaged, Option<TeamKey>) = (CalledDamaged::NotYours, None);
    let (Ok(of), Some(says)) = (TeamKeyOf::try_from(at.of), on_now(team, by, now)) else {
        return Ok(NOT_THEIRS);
    };
    // The wrap would be taken now, so there is somebody who can bring a good one.
    let Ok(to) = belongs_there(team, of, &says.member, &at.place, now)? else {
        return Ok(NOT_THEIRS);
    };
    let is_theirs = match to {
        For::Device(id) => id == says.id,
        For::Whom(SealsTo::Member(member)) => member == says.member,
        For::Whom(SealsTo::Group(group)) => {
            keys_now(team, now)?.claim_to_group(&says.member, &group) == Claim::Yes
        }
        For::WayBack | For::Company => false,
    };
    if !is_theirs {
        return Ok(NOT_THEIRS);
    }
    let Some(there) = lies_there(rows, account, of, at.place)? else {
        return Ok((CalledDamaged::NotThere, None));
    };
    Ok(match there.called.damaged(*by, now) {
        Word::Noted(called) => (CalledDamaged::Noted, Some(TeamKey { called, ..there })),
        Word::StandsAlready => (CalledDamaged::Noted, None),
        Word::TooOften => (CalledDamaged::TooOften, None),
    })
}

/// Who opens a wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum For {
    /// One device of a person, with its own key.
    Device(DeviceId),
    /// Whoever has the newest key of this person or this group.
    Whom(SealsTo),
    /// A person who has lost all devices, with the paper or with the help of two others.
    WayBack,
    /// The company, on the day on which the person leaves.
    Company,
}

/// Whether a wrap that this device brings can take the place of the one that lies there for `to`.
fn room_beside(
    team: &TeamState,
    to: For,
    there: &TeamKey,
    brings: &Device,
    now: LeaderTime,
) -> Room {
    let next = Next {
        by: brings.id,
        whose: whose(team, to, &brings.member),
        before: before(team, &there.envelope, &brings.id, opens(there.of, to)),
    };
    there.called.takes(&next, now)
}

/// Whether one person alone opens this wrap.
const fn opens(of: TeamKeyOf, to: For) -> Opens {
    match (to, of) {
        (For::Whom(SealsTo::Member(member)), _)
        | (For::Device(_) | For::WayBack, TeamKeyOf::Member(member)) => Opens::ThisPerson(member),
        (For::Device(_) | For::WayBack, TeamKeyOf::Group(_) | TeamKeyOf::Names)
        | (For::Whom(SealsTo::Group(_)) | For::Company, _) => Opens::Others,
    }
}

/// Who may put another wrap into the place of one that was called damaged.
fn whose(team: &TeamState, to: For, brings: &MemberId) -> Whose {
    match to {
        For::Device(_) | For::Whom(SealsTo::Member(_)) | For::WayBack | For::Company => {
            Whose::OfAPerson
        }
        For::Whom(SealsTo::Group(_)) => {
            let role = team.member(brings).map(|member| member.role);
            Whose::OfAGroup(match role {
                Some(Role::Owner | Role::Admin) => Brings::MayChangeTheKey,
                Some(Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest) | None => {
                    Brings::HasTheKey
                }
            })
        }
    }
}

/// The device, when it counts now.
fn on_now<'a>(team: &'a TeamState, id: &DeviceId, now: LeaderTime) -> Option<&'a Device> {
    let device = team.device(id)?;
    device.state.is_active_at(now).then_some(device)
}

fn lies_there(
    rows: &impl RegistryRead,
    account: &AccountId,
    of: TeamKeyOf,
    place: WrapPlace,
) -> Result<Option<TeamKey>, StoreError> {
    let row = rows.team_row(account, &TeamRowKey::Key { of, place })?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(TeamFact::Key(key)) => Ok(Some(key)),
        Some(TeamFact::Note(..) | TeamFact::Way(_) | TeamFact::Newest(_) | TeamFact::Gone(_)) => {
            Err(StoreError::Corrupt(
                "a row of the team under the key of another one",
            ))
        }
    }
}

fn keys_now(team: &TeamState, now: LeaderTime) -> Result<KeysNow<'_>, StoreError> {
    team.keys_now(now)
        .map_err(|_| StoreError::Corrupt("the state of a team without its past"))
}

/// For whom a wrap at this place is, when it may lie there now and somebody of this member may bring it.
fn belongs_there(
    team: &TeamState,
    of: TeamKeyOf,
    brings: &MemberId,
    place: &WrapPlace,
    now: LeaderTime,
) -> Result<Result<For, WrapAdded>, StoreError> {
    Ok(match of {
        TeamKeyOf::Member(member) => of_person(team, &member, brings, place, now),
        TeamKeyOf::Group(group) => of_group(team, &keys_now(team, now)?, &group, brings, place),
        TeamKeyOf::Names => of_names(team, &keys_now(team, now)?, brings, place),
    })
}

/// The key of a person is brought by one of his own devices: nobody else has it.
fn of_person(
    team: &TeamState,
    id: &MemberId,
    brings: &MemberId,
    place: &WrapPlace,
    now: LeaderTime,
) -> Result<For, WrapAdded> {
    let member = team.member(id).ok_or(WrapAdded::NotNewest)?;
    let keys = member.keys.as_ref().ok_or(WrapAdded::NotNewest)?;
    if brings != id {
        return Err(WrapAdded::NoClaim);
    }
    let newest = place.epoch == member.key_epoch;
    let to = match place.kind {
        WrapKind::MemberKey if newest => team
            .devices_of(id)
            .filter(|device| device.state.is_active_at(now))
            .find(|device| id_of(&device.keys) == place.recipient)
            .map(|device| For::Device(device.id)),
        WrapKind::Recovery if newest => team
            .ways_of(id)
            .iter()
            .flat_map(|set| set.ways.values())
            .any(|way| id_of_group_key(&way.seal) == place.recipient)
            .then_some(For::WayBack),
        WrapKind::Escrow if newest => {
            let escrow = team.escrow_pub().map(id_of_group_key);
            (member.managed && escrow == Some(place.recipient)).then_some(For::Company)
        }
        // Any earlier key, and not only the last one: the link that a stolen device made may open nothing.
        WrapKind::Older if place.epoch < member.key_epoch => {
            (id_of(keys) == place.recipient).then_some(For::Whom(SealsTo::Member(*id)))
        }
        WrapKind::MemberKey | WrapKind::Recovery | WrapKind::Escrow | WrapKind::Older => {
            return Err(WrapAdded::NotNewest);
        }
        WrapKind::GroupKey | WrapKind::SpaceKey | WrapKind::Names => {
            return Err(WrapAdded::NoClaim);
        }
    };
    to.ok_or(WrapAdded::NoClaim)
}

/// The key of a group is brought by somebody who is in it, or in a group below it.
///
/// When somebody was taken out of the group and there is no new key yet, whoever is in it gets the old one all the same: his files of before
/// are sealed to it.
fn of_group(
    team: &TeamState,
    keys: &KeysNow<'_>,
    group: &UserGroupId,
    brings: &MemberId,
    place: &WrapPlace,
) -> Result<For, WrapAdded> {
    if keys.claim_to_group(brings, group) == Claim::No {
        return Err(WrapAdded::NoClaim);
    }
    let newest = team.group_key(group).map(|key| key.epoch);
    if place.kind != WrapKind::GroupKey || newest != Some(place.epoch) {
        return Err(WrapAdded::NotNewest);
    }
    may_get_it(team, keys, keys.receivers_of_group(group), place)
}

/// The key of the names in the log is brought by anybody who works here, for anybody else who does.
fn of_names(
    team: &TeamState,
    keys: &KeysNow<'_>,
    brings: &MemberId,
    place: &WrapPlace,
) -> Result<For, WrapAdded> {
    if keys.claim_to_names(brings) == Claim::No {
        return Err(WrapAdded::NoClaim);
    }
    if place.kind != WrapKind::Names || place.epoch != Epoch::FIRST {
        return Err(WrapAdded::NotNewest);
    }
    let receivers = keys.receivers_of_names().map(SealsTo::Member);
    may_get_it(team, keys, receivers, place)
}

/// For which of these the wrap is, when they have a key to which something may be sealed now.
fn may_get_it(
    team: &TeamState,
    keys: &KeysNow<'_>,
    receivers: impl IntoIterator<Item = SealsTo>,
    place: &WrapPlace,
) -> Result<For, WrapAdded> {
    let theirs = |whom: &SealsTo| last_key(team, whom) == Some(place.recipient);
    let whom = receivers
        .into_iter()
        .find(theirs)
        .ok_or(WrapAdded::NoClaim)?;
    match keys.of(whom) {
        NewestKey::Good { .. } => Ok(For::Whom(whom)),
        NewestKey::Due => Err(WrapAdded::KeyDue),
        NewestKey::NoneYet | NewestKey::Nobody => Err(WrapAdded::NoClaim),
    }
}

/// The last public key that the log names for somebody, also when nothing may be sealed to it any more.
fn last_key(team: &TeamState, whom: &SealsTo) -> Option<KeyId> {
    match whom {
        SealsTo::Member(member) => team.member(member)?.keys.as_ref().map(id_of),
        SealsTo::Group(group) => team
            .group_key(group)
            .map(|key| id_of_group_key(&key.public)),
    }
}

#[cfg(test)]
#[path = "later_test.rs"]
mod tests;

#[cfg(test)]
#[path = "later_damaged_test.rs"]
mod damaged_tests;
