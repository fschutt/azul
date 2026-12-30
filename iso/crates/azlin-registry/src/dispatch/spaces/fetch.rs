//! Which keys of a space, and which entries of its member list, somebody gets when he asks.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::{ChainSeq, Epoch, KeyId, MemberId};
use azlin_spaces::{
    chain_visible_to, EpochChainView, Grant, GrantRole, Grantee, Source, SpaceState,
};
use azlin_teamlog::{KeysNow, NewestKey, TeamState};
use azlin_wire::verbs::{MissingWrap, Rest, WrapKind, WrapPlace, WrappedKey};

use super::keys::seals_to;
use super::sealed::Inside;
use crate::error::StoreError;
use crate::space_rows::{each_space_row, Further, KeyFor, SpaceFact, SpacePart, SpaceRowKey};
use crate::store::RegistryRead;

/// The most keys in one answer. A sealed key has up to 8 KiB.
pub const KEYS_PART: usize = 128;

/// Who asks: the person or the app behind the credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reader {
    pub account: AccountId,
    pub member: MemberId,
}

/// He may not read this space, or is not in the team any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("he may not read this space")]
pub struct NoRight;

/// Which keys of a space somebody gets: those that are wrapped to him or to a group in which he is now, and the older ones that his rights
/// reach back to. Whoever only sends files gets the address of his file request and no key.
#[derive(Clone, Debug)]
pub struct MayFetch {
    reads: BTreeSet<Grantee>,
    sends: BTreeSet<Grantee>,
    older: Vec<EpochChainView>,
}

/// # Errors
///
/// See [`NoRight`]. It does not say which of the two it is, so nobody learns which spaces there are.
pub fn may_fetch(
    by: &Reader,
    list: &SpaceState,
    team: &TeamState,
    now: LeaderTime,
) -> Result<MayFetch, NoRight> {
    if by.account != list.account() || by.account != team.account() {
        return Err(NoRight);
    }
    let newest = team.head().ok_or(NoRight)?.seq;
    let then = team.at_place(newest).map_err(|_| NoRight)?;
    // A credential counts for hours, and a removal at once.
    if !then.is_active(&by.member, now) {
        return Err(NoRight);
    }
    let groups = then.groups_of(&by.member, now).into_iter();
    let names = groups
        .map(Grantee::Group)
        .chain([Grantee::Member(by.member)]);
    let rights: Vec<&Grant> = names
        .filter_map(|name| list.grant(&name))
        .filter(|grant| grant.is_active())
        .collect();
    if rights.is_empty() {
        return Err(NoRight);
    }
    let (reads, sends): (Vec<&Grant>, Vec<&Grant>) =
        rights.into_iter().partition(|grant| grant.reads());
    let since = reads.iter().filter_map(|grant| match grant.source {
        Source::Chain(place) => Some(place),
        // The holder of a link has no older keys by the list.
        Source::Share(_) => None,
    });
    Ok(MayFetch {
        older: since.map(|place| chain_visible_to(list, place)).collect(),
        reads: reads.iter().map(|grant| grant.grantee).collect(),
        sends: sends.iter().map(|grant| grant.grantee).collect(),
    })
}

impl MayFetch {
    /// Whoever may read key 6 and not key 5 gets key 6 itself, and not key 5 wrapped to it.
    fn reaches(&self, to: KeyFor, place: &WrapPlace) -> bool {
        match to {
            KeyFor::Somebody(to) => match place.kind {
                WrapKind::RequestAddress => self.reads.contains(&to) || self.sends.contains(&to),
                WrapKind::MemberKey
                | WrapKind::GroupKey
                | WrapKind::SpaceKey
                | WrapKind::Escrow
                | WrapKind::Older
                | WrapKind::Names
                | WrapKind::Recovery => self.reads.contains(&to),
            },
            KeyFor::LaterKey => self.older.iter().any(|view| view.contains(place.epoch)),
        }
    }
}

/// Where a part of the keys begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Begin {
    /// The oldest key that the device needs.
    pub oldest: Epoch,
    /// The last one that came with the part before.
    pub after: Option<WrapPlace>,
}

impl Begin {
    /// The first place that can be in the part.
    const fn place(&self) -> WrapPlace {
        match self.after {
            Some(after) if after.epoch.get() >= self.oldest.get() => after,
            Some(_) | None => WrapPlace {
                epoch: self.oldest,
                kind: WrapKind::MemberKey,
                recipient: KeyId::from_bytes([0; KeyId::LEN]),
            },
        }
    }

    fn holds(&self, place: &WrapPlace) -> bool {
        place.epoch >= self.oldest && self.after.is_none_or(|after| *place > after)
    }
}

/// A part of the keys that somebody gets, in the order of their places.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub keys: Vec<WrappedKey>,
    /// [`Rest::More`] only when a key that he gets follows, so a part that says so is never empty.
    pub rest: Rest,
}

/// The next part of the keys of a space, at most `most` of them.
///
/// The rows are in the order "for whom, then which key", and the answer goes by the key alone. So the keys of the person, those of each of his
/// groups and the older ones are read one after the other, and of all of them the first ones stay. Rows for others are never read. Example: a
/// space has 20,000 readers. Bob gets his two keys with two short reads, and not after a look at 20,000 rows.
///
/// # Errors
///
/// A row cannot be read. Then there is no part at all, because a part without this key would say that there is none.
pub fn part(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    may: &MayFetch,
    from: Begin,
    most: usize,
) -> Result<Part, StoreError> {
    let most = most.max(1);
    let (account, space) = (list.account(), list.id());
    let whose = may.reads.iter().chain(&may.sends).copied();
    let whose = whose.map(KeyFor::Somebody);
    let mut first: BTreeMap<WrapPlace, WrappedKey> = BTreeMap::new();
    for to in whose.chain([KeyFor::LaterKey]) {
        let mut found = 0usize;
        each_key(rows, &account, &space, to, from.place(), |key| {
            let place = key.place();
            let is_behind = first.len() > most
                && first
                    .last_key_value()
                    .is_some_and(|(last, _)| place > *last);
            if found > most || is_behind {
                return ControlFlow::Break(());
            }
            if from.holds(&place) && may.reaches(to, &place) {
                found = found.saturating_add(1);
                first.insert(place, key);
            }
            ControlFlow::Continue(())
        })?;
        // One more than the part has room for, so that it can say whether more follows.
        while first.len() > most.saturating_add(1) {
            first.pop_last();
        }
    }
    let rest = if first.len() > most {
        first.pop_last();
        Rest::More
    } else {
        Rest::End
    };
    Ok(Part {
        keys: first.into_values().collect(),
        rest,
    })
}

/// Gives the keys for `to` from `place` on, in the order of their places, until `each` has enough.
fn each_key(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    to: KeyFor,
    place: WrapPlace,
    mut each: impl FnMut(WrappedKey) -> ControlFlow<()>,
) -> Result<(), StoreError> {
    let from = SpaceRowKey::Of(*space, SpacePart::Key { to, place });
    each_space_row(rows, account, from, |row| match row.fact {
        SpaceFact::Key(of, row) if of == *space && row.to == to => Ok(match each(row.key) {
            ControlFlow::Continue(()) => Further::Yes,
            ControlFlow::Break(()) => Further::Enough,
        }),
        SpaceFact::Root(_)
        | SpaceFact::Now(_)
        | SpaceFact::Grant(..)
        | SpaceFact::Key(..)
        | SpaceFact::Took(..)
        | SpaceFact::Moved(..) => Ok(Further::Enough),
    })
}

/// Everybody who should have the newest key of a space and has no wrap of it, and everybody who sends to a file request and does not have its
/// address. They come in the order of [`MissingWrap`], from the one behind `after` on. Whoever has no good public key at the moment is not among
/// them: nobody could seal to him.
///
/// # Errors
///
/// A row cannot be read.
pub fn missing(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    now: &KeysNow<'_>,
    after: Option<&MissingWrap>,
    most: usize,
) -> Result<(Vec<MissingWrap>, Rest), StoreError> {
    let Some(newest) = list.key_epoch() else {
        return Ok((Vec::new(), Rest::End));
    };
    let mut should: BTreeMap<MissingWrap, (Grantee, Inside)> = BTreeMap::new();
    for grant in list.active_grants() {
        let inside = should_have(grant, newest);
        if let Some(NewestKey::Good { id }) = seals_to(&grant.grantee).map(|to| now.of(to)) {
            let WrapPlace {
                kind, recipient, ..
            } = inside.place(id);
            should.insert(MissingWrap { kind, recipient }, (grant.grantee, inside));
        }
    }
    let mut wraps = Vec::new();
    for (wrap, (to, inside)) in should {
        if after.is_some_and(|after| wrap <= *after) || has(rows, list, to, inside, wrap.recipient)?
        {
            continue;
        }
        if wraps.len() >= most.max(1) {
            return Ok((wraps, Rest::More));
        }
        wraps.push(wrap);
    }
    Ok((wraps, Rest::End))
}

/// What somebody with this right should have: the newest key of the space, or the address of his file request.
pub(super) const fn should_have(grant: &Grant, newest: Epoch) -> Inside {
    match grant.role {
        GrantRole::Manager | GrantRole::Editor | GrantRole::Viewer => Inside::Key(newest),
        GrantRole::Uploader { request } => Inside::Address(request),
    }
}

/// Whether this key lies there for somebody, sealed to this public key of his.
pub(super) fn has(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    to: Grantee,
    inside: Inside,
    recipient: KeyId,
) -> Result<bool, StoreError> {
    let part = SpacePart::Key {
        to: KeyFor::Somebody(to),
        place: inside.place(recipient),
    };
    let key = SpaceRowKey::Of(list.id(), part);
    let row = rows.space_row(&list.account(), &key)?;
    match (row.map(|row| row.fact), inside) {
        (None, _) => Ok(false),
        // The number of a key stands in its place. The address of every file request has the same place.
        (Some(SpaceFact::Key(..)), Inside::Key(_) | Inside::Older(_)) => Ok(true),
        (Some(SpaceFact::Key(_, row)), Inside::Address(_)) => Ok(inside.is_in(&row.key, list)),
        (
            Some(
                SpaceFact::Root(_)
                | SpaceFact::Now(_)
                | SpaceFact::Grant(..)
                | SpaceFact::Took(..)
                | SpaceFact::Moved(..),
            ),
            _,
        ) => Err(StoreError::Corrupt("a key of a space")),
    }
}

/// The most entries of a member list in one answer.
pub const LIST_PART: u64 = 256;

/// Which entries of a member list go into one answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entries {
    /// The device has read the whole list.
    None,
    Some {
        first: ChainSeq,
        last: ChainSeq,
        rest: Rest,
    },
}

/// The entries from `from` on, at most `most` and at most [`LIST_PART`]. `newest` is the newest entry of the list.
#[must_use]
pub fn entries(newest: ChainSeq, from: ChainSeq, most: u64) -> Entries {
    if from > newest {
        return Entries::None;
    }
    let further = most.clamp(1, LIST_PART).saturating_sub(1);
    let end = ChainSeq::new(from.get().saturating_add(further));
    if end < newest {
        Entries::Some {
            first: from,
            last: end,
            rest: Rest::More,
        }
    } else {
        Entries::Some {
            first: from,
            last: newest,
            rest: Rest::End,
        }
    }
}

#[cfg(test)]
#[path = "fetch_test.rs"]
mod tests;
