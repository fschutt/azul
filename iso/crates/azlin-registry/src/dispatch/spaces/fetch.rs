//! Which keys of a space, and which entries of its member list, somebody gets when he asks.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::ops::ControlFlow;

use azlin_chain::{LastEntry, SpaceHead, SpaceLog};
use azlin_regbase::{AccountId, LeaderTime, Place, RequestId, SpaceId};
use azlin_seams::{ChainSeq, Epoch, KeyId, MemberId};
use azlin_space_log::EntryRef;
use azlin_spaces::{
    chain_visible_to, EpochChainView, Grant, GrantRole, Grantee, Source, SpaceRole, SpaceState,
};
use azlin_teamlog::{KeysNow, NewestKey, TeamState};
use azlin_wire::head::Header;
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::{
    HeadNow, MissingWrap, Rest, SpaceRow as ListedEntry, WrapKind, WrapPlace, WrappedKey,
};

use super::keys::seals_to;
use super::lists::list_now;
use super::sealed::Inside;
use crate::damaged::Called;
use crate::dispatch::sync::read::head_now;
use crate::dispatch::team_log::{team_now, NoTeam};
use crate::dispatch::Checks;
use crate::entries::{EntryKey, LogOf};
use crate::error::StoreError;
use crate::space_rows::{
    each_space_row, Further, KeyFor, KeyRow, SpaceFact, SpacePart, SpaceRowKey,
};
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
    manages: BTreeSet<Grantee>,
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
    let manages = reads.iter();
    let manages = manages.filter(|grant| grant.role.word() == SpaceRole::Manager);
    Ok(MayFetch {
        manages: manages.map(|grant| grant.grantee).collect(),
        older: since.map(|place| chain_visible_to(list, place)).collect(),
        reads: reads.iter().map(|grant| grant.grantee).collect(),
        sends: sends.iter().map(|grant| grant.grantee).collect(),
    })
}

impl MayFetch {
    /// Whether he may have the key of the space himself, and not only the address of a file request.
    pub(super) fn has_the_key(&self) -> bool {
        !self.reads.is_empty()
    }

    /// What they are in the list: they themselves and their groups. A wrap for one of these is a wrap for them.
    pub(super) fn names(&self) -> impl Iterator<Item = &Grantee> {
        self.reads.iter().chain(&self.sends)
    }

    /// Whether they may give the space a new key at any time.
    pub(super) fn manages(&self) -> bool {
        !self.manages.is_empty()
    }

    /// Whether he may send files to this request.
    pub(super) fn sends_to(&self, list: &SpaceState, request: &RequestId) -> bool {
        let mut roles = self.sends.iter().filter_map(|to| list.grant(to));
        roles.any(|grant| grant.role == GrantRole::Uploader { request: *request })
    }

    /// Whether he may seal this older key to the newest one: he may change the key of the space, and by the list he may read that far back himself.
    pub(super) fn links(&self, older: Epoch) -> bool {
        self.manages() && self.older.iter().any(|view| view.contains(older))
    }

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
    pub(super) const fn place(&self) -> WrapPlace {
        match self.after {
            Some(after) if after.epoch.get() >= self.oldest.get() => after,
            Some(_) | None => WrapPlace {
                epoch: self.oldest,
                kind: WrapKind::MemberKey,
                recipient: KeyId::from_bytes([0; KeyId::LEN]),
            },
        }
    }

    pub(super) fn holds(&self, place: &WrapPlace) -> bool {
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
        each_key(
            rows,
            &account,
            &space,
            to,
            from.place(),
            |KeyRow { key, .. }| {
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
            },
        )?;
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
    mut each: impl FnMut(KeyRow) -> ControlFlow<()>,
) -> Result<(), StoreError> {
    let from = SpaceRowKey::Of(*space, SpacePart::Key { to, place });
    each_space_row(rows, account, from, |row| match row.fact {
        SpaceFact::Key(of, row) if of == *space && row.to == to => Ok(match each(row) {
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

/// The same from the key with this number on, with what the group noted beside each one.
pub(super) fn each_key_from(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    to: KeyFor,
    oldest: Epoch,
    each: impl FnMut(KeyRow) -> ControlFlow<()>,
) -> Result<(), StoreError> {
    let begin = Begin {
        oldest,
        after: None,
    };
    each_key(rows, account, space, to, begin.place(), each)
}

/// Everybody who should have the newest key of a space and has no wrap of it, or one that does not open, and everybody who sends to a file request
/// and does not have its address. They come in the order of [`MissingWrap`], from the one behind `after` on. Whoever has no good public key at the moment is not among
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
        if after.is_some_and(|after| wrap <= *after) {
            continue;
        }
        match lies_there(rows, list, to, inside, wrap.recipient)? {
            Lies::Here(called) if !called.is_missing() => continue,
            // It is given out, and somebody says that it does not open.
            Lies::Here(_) | Lies::Nowhere => {}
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

/// Whether a wrap lies at the place where somebody looks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lies {
    Nowhere,
    /// One is there, and this stands beside it.
    Here(Called),
}

/// Whether this key lies there for somebody, sealed to this public key of his.
pub(super) fn lies_there(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    to: Grantee,
    inside: Inside,
    recipient: KeyId,
) -> Result<Lies, StoreError> {
    let Some(row) = wrap_at(rows, list, to, inside.place(recipient))? else {
        return Ok(Lies::Nowhere);
    };
    let is_this_one = match inside {
        // The number of a key stands in its place. The address of every file request has the same place.
        Inside::Key(_) | Inside::Older(_) => true,
        Inside::Address(_) => inside.is_in(&row.key, list),
    };
    Ok(if is_this_one {
        Lies::Here(row.called)
    } else {
        Lies::Nowhere
    })
}

/// What lies at this place for somebody.
pub(super) fn wrap_at(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    to: Grantee,
    place: WrapPlace,
) -> Result<Option<KeyRow>, StoreError> {
    let to = KeyFor::Somebody(to);
    let key = SpaceRowKey::Of(list.id(), SpacePart::Key { to, place });
    let row = rows.space_row(&list.account(), &key)?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(SpaceFact::Key(_, row)) => Ok(Some(row)),
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Grant(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..),
        ) => Err(StoreError::Corrupt("a key of a space")),
    }
}

/// The most entries of a member list in one answer.
pub const LIST_PART: u64 = 256;

/// The most bytes of them. One entry can have the signatures of 16 administrators, and 256 of these would be 40 megabytes.
const LIST_BYTES: usize = 4 << 20;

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

/// A part of a member list, as `space_chain_get` answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListPart {
    pub rows: Vec<ListedEntry>,
    pub rest: Rest,
}

/// The entries of a member list from `from` on, at most `most`, with the times at which they came. A part ends early when it gets too long, and says
/// so.
///
/// # Errors
///
/// A row cannot be read, or one is missing. That is never "the list ends here".
///
/// Caller: `space_chain_get`.
pub fn list_part(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
    newest: ChainSeq,
    from: ChainSeq,
    most: u64,
) -> Result<ListPart, StoreError> {
    let (first, last, rest) = match entries(newest, from, most) {
        Entries::None => {
            return Ok(ListPart {
                rows: Vec::new(),
                rest: Rest::End,
            })
        }
        Entries::Some { first, last, rest } => (first, last, rest),
    };
    let log = LogOf::Space(*space);
    let mut part = Vec::new();
    let mut bytes = 0_usize;
    for seq in first.get()..=last.get() {
        let seq = ChainSeq::new(seq);
        let row = rows.log_entry(account, &EntryKey { log, seq })?;
        let row = row.ok_or(StoreError::Corrupt("a member list with a gap"))?;
        bytes = bytes.saturating_add(row.entry.len());
        if bytes > LIST_BYTES && !part.is_empty() {
            let rest = Rest::More;
            return Ok(ListPart { rows: part, rest });
        }
        part.push(ListedEntry {
            seq,
            time: row.time,
            entry: Header::decode(&row.entry)
                .map_err(|_| StoreError::Corrupt("an entry of a member list"))?,
        });
    }
    Ok(ListPart { rows: part, rest })
}

/// The head of a space, which the metadata group signs: the end of its member list, and how far its files are. `None`: the account has no such
/// space.
///
/// `now` is the clock of this server before it has read as far as the leader. The clocks of two servers never show the same second, and the time of
/// the leader stands in the entries, so the head is at least as late as the rows. Example: the leader took an entry at 12:00:03, and the clock here
/// says 12:00:02. With that time each device would report a head that is older than its newest entry.
///
/// # Errors
///
/// A row cannot be read. A head that says "no files" for that reason would empty a new laptop's folder.
///
/// Caller: `space_chain_get`, and `head_get` for a space without files.
pub fn space_head_of(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    account: &AccountId,
    space: &SpaceId,
    now: LeaderTime,
) -> Result<Option<SpaceHead>, StoreError> {
    let Some(mark) = rows.log_mark(account, &LogOf::Space(*space))? else {
        return Ok(None);
    };
    let list = list_now(rows, checks.spaces, account, space)?;
    let end = list.as_ref().and_then(|list| list.chain_head());
    let end = end.ok_or(StoreError::Corrupt("the mark of a list without an entry"))?;
    let team = team_now(rows, checks.teams, account, now).map_err(|why| match why {
        NoTeam::NotBegun => StoreError::Corrupt("a space of an account without a team log"),
        NoTeam::Unreadable(why) => why,
    })?;
    Ok(Some(SpaceHead {
        account: *account,
        space: *space,
        place: Place {
            seq: end.seq,
            hash: end.hash,
            // The metadata is set back as a whole, so all lists have the number of the team log.
            restores: team.tip().epoch(),
        },
        log: files_now(rows, account, space)?,
        signed: now.max(mark.settled),
    }))
}

/// How far the files of a space are. The number and the hash are those of the entry in the log of the space, which the head names.
fn files_now(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<SpaceLog, StoreError> {
    const DAMAGED: StoreError = StoreError::Corrupt("a head that names no entry");
    let (now, value) = head_now(rows, account, space)?;
    match now {
        HeadNow::Never { restores } => Ok(SpaceLog::Never {
            next: NEXT_WITHOUT_FILES,
            restores,
        }),
        HeadNow::At { restores, .. } => {
            let entry = EntryRef::from_head_value(&value).map_err(|_| DAMAGED)?;
            Ok(SpaceLog::At {
                entry: LastEntry {
                    number: NonZeroU64::new(entry.number().get()).ok_or(DAMAGED)?,
                    hash: entry.hash(),
                },
                restores,
            })
        }
    }
}

/// The number of the next entry in a space without files. `head_set` gives the first head this number, also after the servers were set back to a copy
/// in which the space was empty.
const NEXT_WITHOUT_FILES: NonZeroU64 = HeadNumber::FIRST.non_zero();

#[cfg(test)]
#[path = "fetch_test.rs"]
mod tests;
