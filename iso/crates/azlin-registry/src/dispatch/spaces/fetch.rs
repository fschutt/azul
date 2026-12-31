//! Which keys of a space, and which entries of its member list, somebody gets when he asks.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::ops::ControlFlow;

use azlin_chain::{LastEntry, SpaceHead, SpaceLog};
use azlin_regbase::{AccountId, DeviceId, LeaderTime, Place, RequestId, SpaceId};
use azlin_seams::{ChainSeq, Epoch, KeyId, MemberId, Span};
use azlin_space_log::EntryRef;
use azlin_spaces::{
    chain_visible_to, EpochChainView, Grant, GrantRole, Grantee, Source, SpaceRole, SpaceState,
};
use azlin_teamlog::TeamState;
use azlin_wire::head::Header;
use azlin_wire::verbs::{
    HeadNow, MissingWrap, Rest, SpaceRow as ListedEntry, WrapKind, WrapPlace, WrappedKey,
};

use super::lists::list_now;
use super::receivers::{Receivers, Sealing};
use super::sealed::{before, Inside, Opens};
use super::writes::next_end;
use crate::apply::settles_to;
use crate::damaged::{Brings, Next, Room, Whose};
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
/// reach back to. Whoever only sends files gets no key: the key of his file request stands in the entry that made it.
#[derive(Clone, Debug)]
pub struct MayFetch {
    manages: BTreeSet<Grantee>,
    reads: BTreeSet<Grantee>,
    sends: BTreeSet<Grantee>,
    older: Vec<EpochChainView>,
}

/// `own` is the team of the account to which whoever asks belongs. A guest has no right through a group of his own company, so for him only his own name
/// counts.
///
/// # Errors
///
/// See [`NoRight`]. It does not say which of the two it is, so nobody learns which spaces there are.
pub fn may_fetch(
    by: &Reader,
    list: &SpaceState,
    own: &TeamState,
    now: LeaderTime,
) -> Result<MayFetch, NoRight> {
    if by.account != own.account() {
        return Err(NoRight);
    }
    let newest = own.head().ok_or(NoRight)?.seq;
    let then = own.at_place(newest).map_err(|_| NoRight)?;
    // A credential counts for hours, and a removal at once.
    if !then.is_active(&by.member, now) {
        return Err(NoRight);
    }
    let names = if by.account == list.account() {
        let groups = then.groups_of(&by.member, now).into_iter();
        let mut names: Vec<Grantee> = groups.map(Grantee::Group).collect();
        names.push(Grantee::Member(by.member));
        names
    } else {
        vec![Grantee::External {
            account: by.account,
            member: by.member,
        }]
    };
    let rights: Vec<&Grant> = names
        .into_iter()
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
    /// Whether they may have the key of the space, and do not only send files.
    pub(super) fn has_the_key(&self) -> bool {
        !self.reads.is_empty()
    }

    /// The names under which they read in the space: their own and those of their groups. A wrap for one of these is a wrap for them.
    pub(super) const fn names(&self) -> &BTreeSet<Grantee> {
        &self.reads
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
            KeyFor::Somebody(to) => self.reads.contains(&to),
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
    let whose = may.reads.iter().copied().map(KeyFor::Somebody);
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

/// A device that brings keys of a space, or asks who misses one.
pub(super) struct Bringer<'a> {
    pub team: &'a TeamState,
    pub device: DeviceId,
    pub may: &'a MayFetch,
    pub now: LeaderTime,
}

impl Bringer<'_> {
    /// Whether a new wrap from this device can take the place of the one that lies there for this name of the list.
    ///
    /// Caller: the step that takes a new wrap, and the list of those who miss one. Both ask here, so no device hears of a place for which it would
    /// bring a wrap in vain.
    pub(super) fn room_beside(&self, whom: &Grantee, lies: &KeyRow) -> Room {
        // A space can have 20,000 readers, and nearly every wrap of theirs is good. So nobody reads who sealed one before it is called damaged.
        if !lies.called.is_missing() {
            return Room::Taken;
        }
        let group = || {
            Whose::OfAGroup(if self.may.manages() {
                Brings::MayChangeTheKey
            } else {
                Brings::HasTheKey
            })
        };
        let (whose, opens) = match whom {
            Grantee::Member(member) => (Whose::OfAPerson, Opens::ThisPerson(*member)),
            Grantee::External { .. } => (Whose::OfAPerson, Opens::Others),
            // Everybody who has the link opens the same one.
            Grantee::Group(_) | Grantee::Capability(_) => (group(), Opens::Others),
        };
        let next = Next {
            by: self.device,
            whose,
            before: before(self.team, &lies.key.envelope, &self.device, opens),
        };
        lies.called.takes(&next, self.now)
    }
}

/// Everybody who should have the newest key of a space and has no wrap of it, or one that does not open. They come in the order of [`MissingWrap`],
/// from the one behind `after` on. Whoever has no good public key at the moment is not among them: nobody could seal to them.
///
/// `receivers` are those of [`who_should_have`].
///
/// `asks` is the device that wants to seal it for them. A wrap that does not open is only named to a device that may bring the next one: else it would
/// do so again and again. `None`: whoever asks has no device, so they bring none at all.
///
/// # Errors
///
/// A row cannot be read.
pub(super) fn missing(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    receivers: &Receivers<'_>,
    asks: Option<&Bringer<'_>>,
    after: Option<&MissingWrap>,
    most: usize,
) -> Result<(Vec<MissingWrap>, Rest), StoreError> {
    let Some(newest) = list.key_epoch() else {
        return Ok((Vec::new(), Rest::End));
    };
    // Two of them can have the same public key: a guest's company writes into its log what it wants, also the key of Bob. So all of them are looked at, and
    // the wrap of the guest does not hide that Bob has none.
    let mut should: BTreeMap<MissingWrap, (WrapPlace, Vec<Grantee>)> = BTreeMap::new();
    for grant in who_should_have(list, newest) {
        let id = match receivers.sealing(&grant.grantee) {
            Sealing::To(id) => id,
            Sealing::Due { .. }
            | Sealing::Nobody { .. }
            | Sealing::NotHere
            | Sealing::InTheLink => continue,
        };
        let place = Inside::Key(newest).place(id);
        let wrap = MissingWrap {
            kind: place.kind,
            recipient: place.recipient,
        };
        let (_, whose) = should.entry(wrap).or_insert_with(|| (place, Vec::new()));
        whose.push(grant.grantee);
    }
    let is_missing = |to: Grantee, place: WrapPlace| -> Result<bool, StoreError> {
        let Some(lies) = wrap_at(rows, list, to, place)? else {
            return Ok(true);
        };
        Ok(match asks.map(|asks| asks.room_beside(&to, &lies)) {
            // Somebody calls it damaged. It is given out, and counts as missing.
            Some(Room::Open(_)) => true,
            Some(Room::Taken) | None => false,
        })
    };
    let mut wraps = Vec::new();
    for (wrap, (place, whose)) in should {
        if after.is_some_and(|after| wrap <= *after) {
            continue;
        }
        let mut misses_one = false;
        for to in whose {
            misses_one = misses_one || is_missing(to, place)?;
        }
        if !misses_one {
            continue;
        }
        if wraps.len() >= most.max(1) {
            return Ok((wraps, Rest::More));
        }
        wraps.push(wrap);
    }
    Ok((wraps, Rest::End))
}

/// The grants of a list that give this key, the newest one of the space.
///
/// Example: in a space without a look back Bob was let in today, and the key is from yesterday. Files that he may not read are sealed to it, so he gets the
/// next one and not this one.
pub(super) fn who_should_have(list: &SpaceState, newest: Epoch) -> impl Iterator<Item = &Grant> {
    let gives = move |grant: &&Grant| match grant.source {
        Source::Chain(since) => chain_visible_to(list, since).contains(newest),
        // It names no entry since which they are in.
        Source::Share(_) => true,
    };
    let readers = list.active_grants().filter(|grant| grant.reads());
    readers.filter(gives)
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
/// says 12:00:02. With that time each device would report a head that is older than its newest entry. While the servers do not agree on the time it can
/// be earlier than `now`: [`right_until`].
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
    const NO_ENTRY: StoreError = StoreError::Corrupt("the mark of a list without an entry");
    let list = list.ok_or(NO_ENTRY)?;
    let end = list.chain_head().ok_or(NO_ENTRY)?;
    let times = list.chain().tip().times().ok_or(NO_ENTRY)?;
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
        times,
        log: files_now(rows, account, space)?,
        signed: right_until(rows, &list, now.max(mark.settled))?,
    }))
}

/// The time up to which a member list is right as it stands, for whoever looks at `now`, which is at least as late as the rows. The next entry of the
/// list would get this time too.
///
/// As a rule that is `now`. While the servers cannot agree how late it is, no wait ends, and it is the last second before the end of the first one.
/// Example: Carol becomes a manager at noon, the servers lost the time at eleven, and somebody asks at three. The head says 11:59:59. Then Anna stops
/// the order, and her entry says 11:59:59 as well. A head of three o'clock would make her entry look like one that a server has put back: each device
/// refuses a new entry that is older than a head without it.
///
/// Such a head is good for ten minutes at most. No server signs a time that is further from its clock, and no device takes an older head. So from ten
/// past twelve on this list has no head, and the devices hear "ask again" until the servers agree on the time.
///
/// Caller: [`space_head_of`].
fn right_until(
    rows: &(impl RegistryRead + ?Sized),
    list: &SpaceState,
    now: LeaderTime,
) -> Result<LeaderTime, StoreError> {
    let until = settles_to(rows, now)?;
    if until == now {
        return Ok(now);
    }
    let before_the_end = next_end(list, until).and_then(|end| end.checked_sub(Span::secs(1)));
    Ok(before_the_end.map_or(now, |last| now.min(last)))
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
        HeadNow::Never { restores } => Ok(SpaceLog::Never { restores }),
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

#[cfg(test)]
#[path = "fetch_test.rs"]
mod tests;
