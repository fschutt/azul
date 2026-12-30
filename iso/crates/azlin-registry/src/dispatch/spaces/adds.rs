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
use azlin_wire::verbs::{KeyOf, NewWraps, WrapAdded, WrapKind, WrapPlace, WrappedKey, WrapsAdded};

use super::fetch::{each_key_from, has, may_fetch, should_have, MayFetch, Reader};
use super::keys::{last_public_key, seals_to, KeyRefused};
use super::sealed::Inside;
use super::take::{broken, failed, Stop};
use super::{list_now, Refused, SpacesReply};
use crate::apply::Applied;
use crate::check::Who;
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
    if let (Err(_), Some(first)) = (new.keys.check(), keys.first()) {
        let twice = KeyRefused::NotNeeded { epoch: first.epoch };
        return Err(Refused::Key(twice).into());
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
    // Each space is read once. The keys of a message can be 1,000, and a space can have 20,000 readers.
    let mut spaces: BTreeMap<SpaceId, Option<OneSpace>> = BTreeMap::new();
    let mut changes = Vec::new();
    let mut outcomes = Vec::new();
    for key in keys {
        let outcome = match key.of {
            KeyOf::Space { space } => {
                let of = match spaces.entry(space) {
                    MapEntry::Occupied(read) => read.into_mut(),
                    MapEntry::Vacant(new) => new.insert(looks.space(&space).map_err(failed)?),
                };
                let (outcome, rows) = match of {
                    Some(of) => looks.one(of, key).map_err(failed)?,
                    None => (WrapAdded::NoClaim, Vec::new()),
                };
                let rows = rows.into_iter().map(|row| {
                    let fact = SpaceFact::Key(space, row);
                    Change::PutSpaceRow(SpaceRowOf { account, fact })
                });
                changes.extend(rows);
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
    let outcomes = List::new(outcomes).ok_or_else(|| broken("an_answer_without_an_outcome"))?;
    Ok(Applied {
        changes,
        // They follow from the rows (`events::from_changes`).
        events: Vec::new(),
        effects: Vec::new(),
        reply: SpacesReply::Keys(WrapsAdded { outcomes }),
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
    /// What whoever brings the keys may have himself.
    brings: MayFetch,
    /// Who should have a key at which place.
    should: BTreeMap<WrapPlace, Vec<(Grantee, Inside)>>,
    /// The same for the last key of somebody who has to make a new one first.
    due: BTreeSet<WrapPlace>,
    /// The older keys that came with this message, sealed to the newest one.
    linked: BTreeSet<Epoch>,
}

impl<R: RegistryRead> Looks<'_, R> {
    /// `None`: there is no such space in this account, or whoever brings the keys has no key of it himself.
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
        let brings = brings.filter(MayFetch::has_the_key);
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
        let whose = match of.whose(key) {
            Ok(whose) => whose,
            Err(why) => return no(why),
        };
        let mut rows = Vec::new();
        for (to, inside) in whose {
            if let Err(why) = inside.fits(key, &of.list, &self.new.device) {
                return no(WrapAdded::Unsound { why });
            }
            let is_there = match to {
                KeyFor::Somebody(to) => has(self.view, &of.list, to, inside, key.recipient)?,
                KeyFor::LaterKey => {
                    of.linked.contains(&key.epoch) || self.is_linked(of, key.epoch)?
                }
            };
            if is_there {
                continue;
            }
            if to == KeyFor::LaterKey {
                of.linked.insert(key.epoch);
            }
            rows.push(KeyRow {
                to,
                newest: of.newest,
                key: key.clone(),
            });
        }
        if rows.is_empty() {
            no(WrapAdded::AlreadyThere)
        } else {
            Ok((WrapAdded::Stored, rows))
        }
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
