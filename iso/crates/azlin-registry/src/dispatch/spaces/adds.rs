//! Sealed keys that come later and without an entry (`keys_add`).
//!
//! Example: Anna's laptop is stolen. The group "sales" gets a new key, and nobody can seal it to Anna, because her own key is due. An hour later her
//! phone makes her new one. From then on every member of "sales" can leave her the key of the group, and no entry is needed for that: she had the
//! right all the time.
//!
//! So such a key gives nobody a right. Each one is looked at by itself, and what became of it stands at its place in the answer:
//!
//! | asked | else |
//! |---|---|
//! | may whoever brings it have this key himself? | [`WrapAdded::NoClaim`] |
//! | does the list name this key as the newest one? | [`WrapAdded::NotNewest`] |
//! | should somebody with this public key have it now? | [`WrapAdded::NoClaim`], or [`WrapAdded::KeyDue`] for the old key of somebody who lost a device |
//! | does the envelope say the same as the list? | [`WrapAdded::Unsound`] |
//! | does no other one lie there? | [`WrapAdded::AlreadyThere`] |
//!
//! **What lies there stays.** Otherwise a thief with a phone could put rubbish in the place of the only good key.
//!
//! **Except for one that does not open.** The same message says which ones: only the person to whom a key is sealed can, or somebody of the group. What
//! lies there is still given out, and counts as missing until another device brings a new one. The rule is in [`crate::damaged`].
//!
//! **Older keys** come this way too. Key 1 lies there sealed to key 2, and the phone that made this link was already stolen, so rubbish may be inside. A
//! manager whose laptop has the good key 1 seals it to the newest key. For each pair of an older key and a newest key there is one place. So however
//! many a manager sends under invented receivers, no more than one stays for each new key of the space.
//!
//! **For a guest** a colleague of the space's own account brings the wrap. The guest brings none himself. When his does not open he says so here, and his
//! word is noted in the space of the other account.
//!
//! The rules for the keys of people and groups are in [`later`]. Whether the signatures hold was looked at before the order
//! ([`Sealer::signed`](super::sealed::Sealer::signed)).

use std::collections::btree_map::Entry as MapEntry;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, SpaceId};
use azlin_seams::Epoch;
use azlin_spaces::{Grantee, SpaceState};
use azlin_teamlog::{SealsTo, TeamState};
use azlin_wire::body::Body as _;
use azlin_wire::values::List;
use azlin_wire::verbs::{
    CalledDamaged, KeyOf, NewWraps, WrapAdded, WrapKind, WrapPlace, WrappedKey, WrapsAdded,
};

use super::fetch::{each_key_from, may_fetch, who_should_have, wrap_at, Bringer, MayFetch, Reader};
use super::keys::KeyRefused;
use super::receivers::{last_public_key, Receivers, Sealing};
use super::sealed::Inside;
use super::take::{broken, failed, Stop};
use super::{list_now, Refused, SpacesReply};
use crate::apply::Applied;
use crate::check::Who;
use crate::damaged::{Called, Room, Word};
use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::team_log::{later, team_now, NoTeam};
use crate::dispatch::{account_takes, AccountNeeds, Entry, Halt};
use crate::erase_rows::Owner;
use crate::error::StoreError;
use crate::space_rows::{KeyFor, KeyRow, SpaceFact, SpaceRowOf};
use crate::store::{Change, RegistryRead};
use crate::team_rows::{TeamFact, TeamKey, TeamRowOf};

/// Sealed keys that a device brings for others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewKeys {
    /// The account of whoever brings them. All of them are keys of this account. In a space of another account he is a guest, and there he can only say
    /// that his own wrap does not open.
    pub account: AccountId,
    pub member: MemberId,
    /// The device that brings them, and that sealed every one of them.
    pub device: DeviceId,
    pub keys: NewWraps,
}

impl NewKeys {
    /// Who brings them. It has to be the one who asked the server.
    #[must_use]
    pub const fn sent_by(&self) -> Who {
        Who {
            account: self.account,
            member: self.member,
            device: Some(self.device),
        }
    }
}

/// What becomes of the keys, each for itself.
pub(super) fn add(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    new: &NewKeys,
) -> Result<Applied<SpacesReply>, Stop> {
    let now = entry.ctx.now;
    let account = new.account;
    let keys = new.keys.keys.as_slice();
    let damaged = new.keys.damaged.as_slice();
    if new.keys.check().is_err() {
        // Every server looks at this before it orders. A place that stands there twice is named by the first number.
        let first = keys.first().map(|key| key.epoch);
        let first = first.or_else(|| damaged.first().map(|at| at.place.epoch));
        let epoch = first.unwrap_or(Epoch::FIRST);
        return Err(Refused::Key(KeyRefused::NotNeeded { epoch }).into());
    }
    let team = team_now(view, entry.checks.teams, &account, now).map_err(|why| match why {
        NoTeam::NotBegun => Stop::Refused(Refused::NoTeam),
        NoTeam::Unreadable(why) => failed(why),
    })?;
    let looks = Looks {
        view,
        entry,
        new,
        team: &team,
        now,
    };
    let mut spaces = Spaces {
        looks: &looks,
        read: BTreeMap::new(),
    };
    let mut changes = Vec::new();
    let mut outcomes = Vec::new();
    for key in keys {
        let outcome = match key.of {
            KeyOf::Space { space } => {
                let (outcome, rows) = match spaces.one(space).map_err(failed)? {
                    Some(of) => looks.one(of, key).map_err(failed)?,
                    None => (WrapAdded::NoClaim, Vec::new()),
                };
                changes.extend(rows);
                outcome
            }
            KeyOf::Member { .. } | KeyOf::Group { .. } | KeyOf::Names => {
                let added = later::one(view, &team, &account, &new.device, key, now);
                let (outcome, row) = added.map_err(failed)?;
                changes.extend(row.map(|key| of_the_team(account, key)));
                outcome
            }
        };
        outcomes.push(outcome);
    }
    // No place stands in both lists, so none of these rows is one of those above.
    let mut called = Vec::new();
    for at in damaged {
        called.push(match at.of {
            KeyOf::Space { space } => {
                let (said, rows) = match spaces.one(space).map_err(failed)? {
                    Some(of) => looks.called(of, &at.place).map_err(failed)?,
                    None => (CalledDamaged::NotYours, Vec::new()),
                };
                changes.extend(rows);
                said
            }
            KeyOf::Member { .. } | KeyOf::Group { .. } | KeyOf::Names => {
                let said = later::damaged(view, &team, &account, &new.device, at, now);
                let (said, row) = said.map_err(failed)?;
                changes.extend(row.map(|key| of_the_team(account, key)));
                said
            }
        });
    }
    let too_many = || broken("an_answer_with_too_many_outcomes");
    let outcomes = List::new(outcomes).ok_or_else(too_many)?;
    let damaged = List::new(called).ok_or_else(too_many)?;
    Ok(Applied {
        changes,
        // They follow from the rows (`events::from_changes`).
        events: Vec::new(),
        effects: Vec::new(),
        reply: SpacesReply::Keys(WrapsAdded { outcomes, damaged }),
    })
}

/// The row of a key of a person, a group or the names.
fn of_the_team(account: AccountId, key: TeamKey) -> Change {
    let fact = TeamFact::Key(key);
    Change::PutTeamRow(TeamRowOf { account, fact })
}

/// What all keys of one message are compared with.
struct Looks<'a, R> {
    view: &'a R,
    entry: &'a Entry<'a>,
    new: &'a NewKeys,
    /// The team of whoever brings the keys.
    team: &'a TeamState,
    now: LeaderTime,
}

/// As whom somebody brings keys of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comes {
    /// The space belongs to his account.
    FromHere,
    AsAGuest,
}

/// A space of which keys come, as it is before the message.
struct OneSpace {
    list: Arc<SpaceState>,
    comes: Comes,
    newest: Epoch,
    /// What whoever brings the keys may have themselves.
    brings: MayFetch,
    /// Who should have a key at which place.
    should: BTreeMap<WrapPlace, Vec<Grantee>>,
    /// The same for the last key of somebody who has to make a new one first.
    due: BTreeSet<WrapPlace>,
    /// The older keys that came with this message, sealed to the newest one.
    linked: BTreeSet<Epoch>,
}

/// The spaces of one message. Each one is read once: a message can have 1,000 keys, and a space 20,000 readers.
struct Spaces<'a, R> {
    looks: &'a Looks<'a, R>,
    read: BTreeMap<SpaceId, Option<OneSpace>>,
}

impl<R: RegistryRead> Spaces<'_, R> {
    /// `None`: see [`Looks::space`].
    fn one(&mut self, space: SpaceId) -> Result<Option<&mut OneSpace>, StoreError> {
        let of = match self.read.entry(space) {
            MapEntry::Occupied(read) => read.into_mut(),
            MapEntry::Vacant(new) => new.insert(self.looks.space(&space)?),
        };
        Ok(of.as_mut())
    }
}

impl<R: RegistryRead> Looks<'_, R> {
    /// The account that has this space. `None`: there is no such space, or its account is closed.
    fn owner(&self, space: &SpaceId) -> Result<Option<AccountId>, StoreError> {
        let owner = self.view.space_owner(space)?;
        let Some(owner) = owner.and_then(Owner::account) else {
            return Ok(None);
        };
        if owner == self.new.account {
            return Ok(Some(owner));
        }
        // The account of whoever brings the keys was asked before the order. This is another one.
        match account_takes(self.view, &owner, AccountNeeds::Open, self.now) {
            Ok(()) => Ok(Some(owner)),
            Err(Halt::Stopped(_)) => Ok(None),
            Err(Halt::Failed(why)) => Err(why),
        }
    }

    /// `None`: there is no such space, or whoever brings the keys may not have the key of it.
    fn space(&self, space: &SpaceId) -> Result<Option<OneSpace>, StoreError> {
        let spaces = self.entry.checks.spaces;
        let Some(owner) = self.owner(space)? else {
            return Ok(None);
        };
        let Some(list) = list_now(self.view, spaces, &owner, space)? else {
            return Ok(None);
        };
        let device = self.team.device(&self.new.device);
        let device = device.filter(|device| device.state.is_active_at(self.now));
        let brings = device.and_then(|device| {
            let by = Reader {
                account: self.new.account,
                member: device.member,
            };
            may_fetch(&by, &list, self.team, self.now).ok()
        });
        let brings = brings.filter(MayFetch::has_the_key);
        let (Some(brings), Some(newest)) = (brings, list.key_epoch()) else {
            return Ok(None);
        };
        let mut of = OneSpace {
            list,
            comes: if owner == self.new.account {
                Comes::FromHere
            } else {
                Comes::AsAGuest
            },
            newest,
            brings,
            should: BTreeMap::new(),
            due: BTreeSet::new(),
            linked: BTreeSet::new(),
        };
        match of.comes {
            Comes::FromHere => self.looks_who_should_have(&mut of)?,
            Comes::AsAGuest => {}
        }
        Ok(Some(of))
    }

    fn looks_who_should_have(&self, of: &mut OneSpace) -> Result<(), StoreError> {
        let whom = who_should_have(&of.list, of.newest).map(|grant| grant.grantee);
        let whom: Vec<Grantee> = whom.collect();
        let teams = self.entry.checks.teams;
        let guests = OtherAccounts::new(self.view, teams, self.new.account, self.now);
        let receivers = Receivers::of(whom.iter().copied(), self.team, &guests, self.now)?;
        let inside = Inside::Key(of.newest);
        for to in whom {
            match receivers.sealing(&to) {
                Sealing::To(id) => of.should.entry(inside.place(id)).or_default().push(to),
                Sealing::Due { last } => of.due.extend(last.map(|id| inside.place(id))),
                Sealing::Nobody { .. } | Sealing::NotHere | Sealing::InTheLink => {}
            }
        }
        Ok(())
    }

    /// What becomes of a key of a space, and its rows. There is one, or two when it is for two who have the same public key.
    fn one(
        &self,
        of: &mut OneSpace,
        key: &WrappedKey,
    ) -> Result<(WrapAdded, Vec<Change>), StoreError> {
        let no = |why| Ok((why, Vec::new()));
        let whose = match of.whose(key) {
            Ok(whose) => whose,
            Err(why) => return no(why),
        };
        let mut rows = Vec::new();
        for (to, inside) in whose {
            if let Err(why) = inside.fits(key, &of.list, &self.new.device) {
                return no(WrapAdded::Unsound { why });
            }
            let called = match to {
                KeyFor::Somebody(whom) => match wrap_at(self.view, &of.list, whom, key.place())? {
                    None => Called::Never,
                    Some(lies) => match self.brings(of).room_beside(&whom, &lies) {
                        Room::Open(called) => called,
                        Room::Taken => continue,
                    },
                },
                KeyFor::LaterKey => {
                    if of.linked.contains(&key.epoch) || self.is_linked(of, key.epoch)? {
                        continue;
                    }
                    of.linked.insert(key.epoch);
                    Called::Never
                }
            };
            rows.push(of.puts(KeyRow {
                to,
                newest: of.newest,
                called,
                key: key.clone(),
            }));
        }
        if rows.is_empty() {
            no(WrapAdded::AlreadyThere)
        } else {
            Ok((WrapAdded::Stored, rows))
        }
    }

    /// The device that brings the keys, in this space.
    const fn brings<'b>(&'b self, of: &'b OneSpace) -> Bringer<'b> {
        Bringer {
            team: self.team,
            device: self.new.device,
            may: &of.brings,
            now: self.now,
        }
    }

    /// What becomes of the word that the wrap at this place does not open, and its rows.
    ///
    /// Whether it is theirs comes before the look whether one lies there. Else a stranger would learn who has which key.
    fn called(
        &self,
        of: &OneSpace,
        place: &WrapPlace,
    ) -> Result<(CalledDamaged, Vec<Change>), StoreError> {
        let mut said = CalledDamaged::NotYours;
        let mut rows = Vec::new();
        for name in of.brings.names() {
            let public = reads_with(name).and_then(|whom| last_public_key(self.team, whom));
            if public != Some(place.recipient) {
                continue;
            }
            let row = wrap_at(self.view, &of.list, *name, *place)?;
            let here = match row {
                None => CalledDamaged::NotThere,
                Some(row) => match row.called.damaged(self.new.device, self.now) {
                    Word::Noted(called) => {
                        rows.push(of.puts(KeyRow { called, ..row }));
                        CalledDamaged::Noted
                    }
                    Word::StandsAlready => CalledDamaged::Noted,
                    Word::TooOften => CalledDamaged::TooOften,
                },
            };
            // Two of their names can have the same public key. What was written down is said first, and "there is none" last.
            said = match (said, here) {
                (CalledDamaged::Noted, _) | (_, CalledDamaged::Noted) => CalledDamaged::Noted,
                (CalledDamaged::TooOften, _) | (_, CalledDamaged::TooOften) => {
                    CalledDamaged::TooOften
                }
                (
                    CalledDamaged::NotYours | CalledDamaged::NotThere,
                    CalledDamaged::NotYours | CalledDamaged::NotThere,
                ) => CalledDamaged::NotThere,
            };
        }
        Ok((said, rows))
    }

    /// Whether this older key lies there, sealed to the newest one.
    fn is_linked(&self, of: &OneSpace, older: Epoch) -> Result<bool, StoreError> {
        let mut is_there = false;
        let (account, space) = (of.list.account(), of.list.id());
        let later = KeyFor::LaterKey;
        each_key_from(self.view, &account, &space, later, older, |row| {
            if row.key.epoch != older {
                return ControlFlow::Break(());
            }
            is_there |= row.newest == of.newest;
            if is_there {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        Ok(is_there)
    }
}

/// Whose key opens a wrap for one of the names under which the person who asks reads in the space. It stands in the log of their own team, also for a guest.
const fn reads_with(name: &Grantee) -> Option<SealsTo> {
    match name {
        Grantee::Member(member) | Grantee::External { member, .. } => {
            Some(SealsTo::Member(*member))
        }
        Grantee::Group(group) => Some(SealsTo::Group(*group)),
        Grantee::Capability(_) => None,
    }
}

impl OneSpace {
    /// The change that writes this row of the space.
    fn puts(&self, row: KeyRow) -> Change {
        let account = self.list.account();
        let fact = SpaceFact::Key(self.list.id(), row);
        Change::PutSpaceRow(SpaceRowOf { account, fact })
    }

    /// For whom the key is, and what has to be inside.
    fn whose(&self, key: &WrappedKey) -> Result<Vec<(KeyFor, Inside)>, WrapAdded> {
        match self.comes {
            Comes::FromHere => {}
            // Whoever wants to know who sealed a wrap reads the log of this account, and a guest does not stand there.
            Comes::AsAGuest => return Err(WrapAdded::NoClaim),
        }
        match key.kind {
            WrapKind::SpaceKey if key.epoch != self.newest => Err(WrapAdded::NotNewest),
            WrapKind::SpaceKey => {
                let place = key.place();
                match self.should.get(&place) {
                    Some(whose) => Ok(whose
                        .iter()
                        .map(|to| (KeyFor::Somebody(*to), Inside::Key(self.newest)))
                        .collect()),
                    None if self.due.contains(&place) => Err(WrapAdded::KeyDue),
                    None => Err(WrapAdded::NoClaim),
                }
            }
            WrapKind::Older => {
                if key.epoch >= self.newest || self.list.commitment(key.epoch).is_none() {
                    Err(WrapAdded::NotNewest)
                } else if self.brings.links(key.epoch) {
                    Ok(vec![(KeyFor::LaterKey, Inside::Older(key.epoch))])
                } else {
                    Err(WrapAdded::NoClaim)
                }
            }
            // They belong to a person, a group or the log of the team.
            WrapKind::MemberKey
            | WrapKind::GroupKey
            | WrapKind::Escrow
            | WrapKind::Names
            | WrapKind::Recovery => Err(WrapAdded::NoClaim),
        }
    }
}

#[cfg(test)]
#[path = "adds_test.rs"]
mod tests;
