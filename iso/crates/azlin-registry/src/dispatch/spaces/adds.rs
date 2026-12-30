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
//! The rules for the keys of people and groups are in [`later`]. Whether the signatures hold was looked at before the order
//! ([`Sealer::signed`](super::sealed::Sealer::signed)).

use std::collections::btree_map::Entry as MapEntry;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, SpaceId};
use azlin_seams::Epoch;
use azlin_spaces::{Grantee, SpaceState};
use azlin_teamlog::{KeysNow, NewestKey, TeamState};
use azlin_wire::body::Body as _;
use azlin_wire::values::List;
use azlin_wire::verbs::{
    CalledDamaged, KeyOf, NewWraps, WrapAdded, WrapKind, WrapPlace, WrappedKey, WrapsAdded,
};

use super::fetch::{
    each_key_from, lies_there, may_fetch, should_have, wrap_at, Lies, MayFetch, Reader,
};
use super::keys::{last_public_key, seals_to, KeyRefused};
use super::sealed::Inside;
use super::take::{broken, failed, Stop};
use super::{list_now, Refused, SpacesReply};
use crate::apply::Applied;
use crate::check::Who;
use crate::damaged::{Brings, Called, Room, Whose, Word};
use crate::dispatch::team_log::{later, team_now, NoTeam};
use crate::dispatch::Entry;
use crate::error::StoreError;
use crate::space_rows::{KeyFor, KeyRow, SpaceFact, SpaceRowOf};
use crate::store::{Change, RegistryRead};
use crate::team_rows::{TeamFact, TeamRowOf};

/// Sealed keys that a device brings for others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewKeys {
    /// The account of whoever brings them. All of them are keys of this account.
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
        keys: team
            .keys_now(now)
            .map_err(|_| broken("team_not_read_so_far"))?,
        now,
    };
    let mut spaces = Spaces {
        looks: &looks,
        read: BTreeMap::new(),
    };
    let put = |space: SpaceId, row: KeyRow| {
        let fact = SpaceFact::Key(space, row);
        Change::PutSpaceRow(SpaceRowOf { account, fact })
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
                changes.extend(rows.into_iter().map(|row| put(space, row)));
                outcome
            }
            KeyOf::Member { .. } | KeyOf::Group { .. } | KeyOf::Names => {
                let added = later::one(view, &team, &account, &new.device, key, now);
                let (outcome, row) = added.map_err(failed)?;
                let row = row.map(|key| TeamRowOf {
                    account,
                    fact: TeamFact::Key(key),
                });
                changes.extend(row.map(Change::PutTeamRow));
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
                changes.extend(rows.into_iter().map(|row| put(space, row)));
                said
            }
            // The rows of the team have no place for it yet, so nobody hears that it was written down.
            KeyOf::Member { .. } | KeyOf::Group { .. } | KeyOf::Names => CalledDamaged::NotYours,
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

/// What all keys of one message are compared with.
struct Looks<'a, R> {
    view: &'a R,
    entry: &'a Entry<'a>,
    new: &'a NewKeys,
    team: &'a TeamState,
    keys: KeysNow<'a>,
    now: LeaderTime,
}

/// A space of which keys come, as it is before the message.
struct OneSpace {
    list: Arc<SpaceState>,
    newest: Epoch,
    /// What whoever brings the keys may have themselves.
    brings: MayFetch,
    /// Who should have a key at which place.
    should: BTreeMap<WrapPlace, Vec<(Grantee, Inside)>>,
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
    /// `None`: there is no such space in this account, or whoever brings the keys has no right in it.
    fn space(&self, space: &SpaceId) -> Result<Option<OneSpace>, StoreError> {
        let spaces = self.entry.checks.spaces;
        let list = list_now(self.view, spaces, &self.new.account, space)?;
        let Some(list) = list else {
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
        let (Some(brings), Some(newest)) = (brings, list.key_epoch()) else {
            return Ok(None);
        };
        let mut should: BTreeMap<WrapPlace, Vec<(Grantee, Inside)>> = BTreeMap::new();
        let mut due = BTreeSet::new();
        for grant in list.active_grants() {
            let inside = should_have(grant, newest);
            let Some(whom) = seals_to(&grant.grantee) else {
                continue;
            };
            match self.keys.of(whom) {
                NewestKey::Good { id } => {
                    let there = should.entry(inside.place(id)).or_default();
                    there.push((grant.grantee, inside));
                }
                NewestKey::Due => {
                    let old = last_public_key(self.team, whom);
                    due.extend(old.map(|id| inside.place(id)));
                }
                NewestKey::NoneYet | NewestKey::Nobody => {}
            }
        }
        Ok(Some(OneSpace {
            list,
            newest,
            brings,
            should,
            due,
            linked: BTreeSet::new(),
        }))
    }

    /// What becomes of a key of a space, and its rows. There is one, or two when it is for two who have the same public key.
    fn one(
        &self,
        of: &mut OneSpace,
        key: &WrappedKey,
    ) -> Result<(WrapAdded, Vec<KeyRow>), StoreError> {
        let no = |why| Ok((why, Vec::new()));
        // Whoever only sends files to a request has its address and no key.
        if !of.brings.has_the_key() {
            return no(WrapAdded::NoClaim);
        }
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
                KeyFor::Somebody(whom) => {
                    match lies_there(self.view, &of.list, whom, inside, key.recipient)? {
                        Lies::Nowhere => Called::Never,
                        Lies::Here(called) => {
                            match called.room_for(self.new.device, of.whose_wrap(&whom)) {
                                Room::Open(called) => called,
                                Room::Taken => continue,
                            }
                        }
                    }
                }
                KeyFor::LaterKey => {
                    if of.linked.contains(&key.epoch) || self.is_linked(of, key.epoch)? {
                        continue;
                    }
                    of.linked.insert(key.epoch);
                    Called::Never
                }
            };
            rows.push(KeyRow {
                to,
                newest: of.newest,
                called,
                key: key.clone(),
            });
        }
        if rows.is_empty() {
            no(WrapAdded::AlreadyThere)
        } else {
            Ok((WrapAdded::Stored, rows))
        }
    }

    /// What becomes of the word that the wrap at this place does not open, and its rows.
    ///
    /// Whether it is theirs comes before the look whether one lies there. Else a stranger would learn who has which key.
    fn called(
        &self,
        of: &OneSpace,
        place: &WrapPlace,
    ) -> Result<(CalledDamaged, Vec<KeyRow>), StoreError> {
        let mut said = CalledDamaged::NotYours;
        let mut rows = Vec::new();
        for name in of.brings.names() {
            let public = seals_to(name).and_then(|whom| last_public_key(self.team, whom));
            if public != Some(place.recipient) {
                continue;
            }
            let row = wrap_at(self.view, &of.list, *name, *place)?;
            let here = match row {
                None => CalledDamaged::NotThere,
                Some(row) => match row.called.damaged(self.new.device, self.now) {
                    Word::Noted(called) => {
                        rows.push(KeyRow { called, ..row });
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

impl OneSpace {
    /// Who opens a wrap for this name of the list, and what whoever brings a new one may do with the key.
    fn whose_wrap(&self, whom: &Grantee) -> Whose {
        match whom {
            Grantee::Member(_) | Grantee::External { .. } => Whose::OfAPerson,
            // Everybody who has the link opens the same one.
            Grantee::Group(_) | Grantee::Capability(_) => {
                Whose::OfAGroup(if self.brings.manages() {
                    Brings::MayChangeTheKey
                } else {
                    Brings::HasTheKey
                })
            }
        }
    }

    /// For whom the key is, and what has to be inside.
    fn whose(&self, key: &WrappedKey) -> Result<Vec<(KeyFor, Inside)>, WrapAdded> {
        match key.kind {
            WrapKind::SpaceKey if key.epoch != self.newest => Err(WrapAdded::NotNewest),
            // The key of a file request has always the first number.
            WrapKind::RequestAddress if key.epoch != Epoch::FIRST => Err(WrapAdded::NotNewest),
            WrapKind::SpaceKey | WrapKind::RequestAddress => {
                let place = key.place();
                match self.should.get(&place) {
                    Some(whose) => Ok(whose
                        .iter()
                        .map(|(to, inside)| (KeyFor::Somebody(*to), *inside))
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
