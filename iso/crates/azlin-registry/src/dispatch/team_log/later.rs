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

use azlin_keys::{Epoch, KeyId};
use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, UserGroupId};
use azlin_teamlog::{Claim, KeysNow, NewestKey, SealsTo, TeamState};
use azlin_wire::verbs::{WrapAdded, WrapKind, WrapPlace, WrappedKey};

use super::keys::{id_of, id_of_group_key};
use super::outside::context;
use crate::dispatch::spaces::sealed::outside;
use crate::error::StoreError;
use crate::store::RegistryRead;
use crate::team_rows::{TeamKey, TeamKeyOf, TeamRowKey};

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
    let brings = team
        .device(by)
        .filter(|device| device.state.is_active_at(now))
        .map(|device| device.member);
    let place = wrap.place();
    let keys_now = || {
        let keys = team.keys_now(now);
        keys.map_err(|_| StoreError::Corrupt("the state of a team without its past"))
    };
    let claims = match (of, brings) {
        (_, None) => Err(WrapAdded::NoClaim),
        (TeamKeyOf::Member(member), Some(brings)) => of_person(team, &member, &brings, &place, now),
        (TeamKeyOf::Group(group), Some(brings)) => {
            of_group(team, &keys_now()?, &group, &brings, &place)
        }
        (TeamKeyOf::Names, Some(brings)) => of_names(team, &keys_now()?, &brings, &place),
    };
    if let Err(why) = claims {
        return Ok((why, None));
    }
    let Some(context) = context(team, wrap) else {
        return Ok((WrapAdded::NotNewest, None));
    };
    if let Err(why) = outside(by, wrap, &context) {
        return Ok((WrapAdded::Unsound { why }, None));
    }
    if rows
        .team_row(account, &TeamRowKey::Key { of, place })?
        .is_some()
    {
        return Ok((WrapAdded::AlreadyThere, None));
    }
    let row = TeamKey {
        of,
        place,
        envelope: wrap.envelope.clone(),
    };
    Ok((WrapAdded::Stored, Some(row)))
}

/// The key of a person is brought by one of his own devices: nobody else has it.
fn of_person(
    team: &TeamState,
    id: &MemberId,
    brings: &MemberId,
    place: &WrapPlace,
    now: LeaderTime,
) -> Result<(), WrapAdded> {
    let member = team.member(id).ok_or(WrapAdded::NotNewest)?;
    let keys = member.keys.as_ref().ok_or(WrapAdded::NotNewest)?;
    if brings != id {
        return Err(WrapAdded::NoClaim);
    }
    let newest = place.epoch == member.key_epoch;
    let has_claim = match place.kind {
        WrapKind::MemberKey if newest => team
            .devices_of(id)
            .filter(|device| device.state.is_active_at(now))
            .any(|device| id_of(&device.keys) == place.recipient),
        WrapKind::Recovery if newest => team
            .ways_of(id)
            .iter()
            .flat_map(|set| set.ways.values())
            .any(|way| id_of_group_key(&way.seal) == place.recipient),
        WrapKind::Escrow if newest => {
            let escrow = team.escrow_pub().map(id_of_group_key);
            member.managed && escrow == Some(place.recipient)
        }
        // Any earlier key, and not only the last one: the link that a stolen device made may open nothing.
        WrapKind::Older if place.epoch < member.key_epoch => id_of(keys) == place.recipient,
        WrapKind::MemberKey | WrapKind::Recovery | WrapKind::Escrow | WrapKind::Older => {
            return Err(WrapAdded::NotNewest);
        }
        WrapKind::GroupKey | WrapKind::SpaceKey | WrapKind::Names | WrapKind::RequestAddress => {
            return Err(WrapAdded::NoClaim);
        }
    };
    if has_claim {
        Ok(())
    } else {
        Err(WrapAdded::NoClaim)
    }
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
) -> Result<(), WrapAdded> {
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
) -> Result<(), WrapAdded> {
    if keys.claim_to_names(brings) == Claim::No {
        return Err(WrapAdded::NoClaim);
    }
    if place.kind != WrapKind::Names || place.epoch != Epoch::FIRST {
        return Err(WrapAdded::NotNewest);
    }
    let receivers = keys.receivers_of_names().map(SealsTo::Member);
    may_get_it(team, keys, receivers, place)
}

/// Whether the wrap is for one of these, and he has a key to which something may be sealed now.
fn may_get_it(
    team: &TeamState,
    keys: &KeysNow<'_>,
    receivers: impl IntoIterator<Item = SealsTo>,
    place: &WrapPlace,
) -> Result<(), WrapAdded> {
    let is_his = |whom: &SealsTo| last_key(team, whom) == Some(place.recipient);
    let whom = receivers.into_iter().find(is_his);
    match whom.map(|whom| keys.of(whom)) {
        Some(NewestKey::Good { .. }) => Ok(()),
        Some(NewestKey::Due) => Err(WrapAdded::KeyDue),
        Some(NewestKey::NoneYet | NewestKey::Nobody) | None => Err(WrapAdded::NoClaim),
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
