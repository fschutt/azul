//! How far each log of a space had come when a new key was made.
//!
//! A space has up to 20,000 logs with a name: conversations, comments, the text of a document. When Carol is taken out, the next key says where each
//! of them ended. What she wrote before counts, and a message that somebody puts behind it in her name does not. The device that makes the key asks
//! a server for the table of the ends. The metadata group has signed it, the device puts it beside its entry, and the entry names its hash.
//!
//! Here the table is compared with the rows, in the same step that takes the key. Carol may have written one more message in the second before, or
//! somebody has begun a new conversation. Then the device hears which logs are not right and asks for a new table.

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{
    CredentialKey, DocumentRefusal, DocumentVerifier, GroupsOfMap, Home, NotByTheGroup, Signed,
    SignedEnds, HEAD_AGE_MOST,
};
use azlin_known::Read;
use azlin_regbase::{AccountId, LeaderTime, LogName, MemberId, MetaGroupId, RecordPlace, SpaceId};
use azlin_seams::{Epoch, SignatureVerifier};
use azlin_spaces::{check_tables, union, Caps, Grantee, SpaceOp, SpaceState};
use azlin_sync_node::{DeviceAuthor, RecordAuthor, WhichLog};
use azlin_teamlog::{TeamState, Then};
use azlin_wire::body::Body;
use azlin_wire::limits::LOGS_NAMED_MOST;
use azlin_wire::refuse::LogNames;
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::SpaceChange;

use super::guest_places;
use super::refused::{by_the_rules, ListSays, Refused};
use super::take::{broken, failed, Stop};
use crate::apply::TimeNotAgreed;
use crate::check::Places;
use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::sync::read;
use crate::error::StoreError;
use crate::rows::{KeyEpochRow, KeyKind, KeyState};
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{EndsRow, SyncFact, SyncPart, SyncRowKey};

/// What the check of the tables goes by.
pub(super) struct Now<'a, R: ?Sized> {
    /// The list with the change in it. Whoever may not write by it loses his right with this key.
    pub list: &'a SpaceState,
    pub team: &'a TeamState,
    pub places: Places,
    pub now: LeaderTime,
    /// The metadata group that takes the entry.
    pub group: MetaGroupId,
    /// The accounts of the guests.
    pub guests: &'a OtherAccounts<'a, R>,
    pub signatures: &'a dyn SignatureVerifier,
}

/// The tables that come with a change are the ones that its entry names, and they are right. Returns the row that keeps them.
pub(super) fn check<R: RegistryRead>(
    view: &R,
    by: &Now<'_, R>,
    op: &SpaceOp,
    change: &SpaceChange,
) -> Result<Option<Change>, Stop> {
    let (table, bytes) = match &change.ends {
        Setting::Is(table) => {
            let bytes = Body::write(table).map_err(|_| no_entry())?;
            (Some(table), Some(bytes))
        }
        Setting::Unset => (None, None),
    };
    let guests = match &change.guests {
        Setting::Is(guests) => Some(Body::write(guests).map_err(|_| no_entry())?),
        Setting::Unset => None,
    };
    check_tables(op, bytes.as_deref(), guests.as_deref())
        .map_err(|why| by_the_rules(&why, by.places))?;
    match op {
        SpaceOp::Rekey { epoch, .. } => {
            let wrong = match table {
                Some(table) => not_right(view, by, table)?,
                None => gone_on(view, by.list, *epoch).map_err(failed)?,
            };
            if !wrong.is_empty() {
                return Err(Refused::Ends(first_of(wrong)?).into());
            }
            if let Setting::Is(places) = &change.guests {
                guest_places::check(by, places)?;
            }
            let (account, space) = (by.list.account(), by.list.id());
            let row = EndsRow {
                key_epoch: *epoch,
                ends: bytes,
                guests,
            };
            Ok(read::keep_tables(account, space, row))
        }
        SpaceOp::LogEndAdd { epoch, log, end } => {
            if may_be_added(view, by.list, *epoch, *log, end)? {
                Ok(None)
            } else {
                Err(no_entry())
            }
        }
        SpaceOp::Create { .. }
        | SpaceOp::Grant { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::Stop { .. } => Ok(None),
    }
}

pub(super) fn no_entry() -> Stop {
    Refused::List(ListSays::NoEntry).into()
}

/// The first of these logs, as many as an answer has room for.
fn first_of(wrong: BTreeSet<LogName>) -> Result<LogNames, Stop> {
    let most = usize::try_from(LOGS_NAMED_MOST).unwrap_or(usize::MAX);
    let logs = List::new(wrong.into_iter().take(most).collect());
    let logs = logs.ok_or_else(|| broken("wrong_logs_without_a_name"))?;
    Ok(LogNames { logs })
}

/// Whether a table can be compared with the rows at all.
enum Comes {
    /// The metadata group has signed it a moment ago.
    Good,
    /// The device asks for a new one.
    Again,
}

/// The device that brings the entry has the table from a server, and it could have written it itself. The entry stands for ever, and every device looks
/// for the signature of the group later. Without it the devices know for none of the logs where it ended, and `log_end_add` adds no end where a table
/// has one. So a table that the group has not signed does not get in.
fn comes<R: RegistryRead>(
    view: &R,
    by: &Now<'_, R>,
    table: &Signed<SignedEnds>,
) -> Result<Comes, Stop> {
    let at = table.told().at;
    // Whoever reads the entry a year later has to know that nobody held a table back until it suited him, and the rows do not tell him.
    if by
        .now
        .elapsed_since(at)
        .is_some_and(|age| age > HEAD_AGE_MOST)
    {
        return Ok(Comes::Again);
    }
    // The server that signed it and the one that takes the entry have a clock each, so a table from two seconds later is good. One from an hour later:
    // the servers do not know the time, and a wait of this list ends at noon. The entry would get the time 11:59:59. The device tries again when there
    // is a time.
    let ahead = at.elapsed_since(by.now);
    if ahead.is_some_and(|by| by > HEAD_AGE_MOST) {
        return Err(Refused::TimeNotAgreed(TimeNotAgreed).into());
    }
    let keys = OwnKeys::read(view, by.group).map_err(failed)?;
    let group = DocumentVerifier {
        groups: &keys,
        signatures: by.signatures,
    };
    match table.check(by.list.account(), by.list.id(), group) {
        Ok(_) => Ok(Comes::Good),
        // The key was taken back since then, because somebody else may have it.
        Err(DocumentRefusal::NotSigned(NotByTheGroup::KeyNotKnown)) => Ok(Comes::Again),
        // A server signed it for another space, or a device has changed it.
        Err(
            DocumentRefusal::OtherList | DocumentRefusal::NotSigned(NotByTheGroup::BadSignature(_)),
        ) => Err(no_entry()),
    }
}

/// The keys with which the metadata group that takes the entry signs its documents. It has the account, so no other group signs for it.
struct OwnKeys {
    group: MetaGroupId,
    keys: Vec<CredentialKey>,
}

impl OwnKeys {
    fn read(view: &impl RegistryRead, group: MetaGroupId) -> Result<OwnKeys, StoreError> {
        let rows = view.key_epochs(group)?.into_iter();
        let keys = rows.filter(|row| signs(row)).map(|row| CredentialKey {
            public: row.public,
            from: row.not_before,
            until: row.not_after,
        });
        Ok(OwnKeys {
            group,
            keys: keys.collect(),
        })
    }
}

/// Whether the signatures of this key count, each in its time.
fn signs(row: &KeyEpochRow) -> bool {
    match row.kind {
        KeyKind::Identity => false,
        KeyKind::Credential => match row.state {
            KeyState::Staged
            | KeyState::Probed
            | KeyState::Active
            | KeyState::Previous
            | KeyState::Retired => true,
            KeyState::Revoked => false,
        },
    }
}

impl GroupsOfMap for OwnKeys {
    fn group_of(&self, _account: &AccountId) -> Option<MetaGroupId> {
        Some(self.group)
    }

    fn keys_of(&self, group: MetaGroupId) -> &[CredentialKey] {
        if group == self.group {
            &self.keys
        } else {
            &[]
        }
    }
}

/// The logs that this table does not have as they are. When the device has to ask for a new one anyway, these are all of its logs.
fn not_right<R: RegistryRead>(
    view: &R,
    by: &Now<'_, R>,
    signed: &Signed<SignedEnds>,
) -> Result<BTreeSet<LogName>, Stop> {
    let table = signed.told();
    let named = table.ends.iter().map(|row| row.log);
    match comes(view, by, signed)? {
        Comes::Good => {}
        // The answer names at least one log, and here there is none.
        Comes::Again if table.ends.is_empty() => {
            return Err(Refused::ReadOn(by.places).into());
        }
        Comes::Again => return Ok(named.collect()),
    }
    let (account, space) = (by.list.account(), by.list.id());
    let there = read::ends(view, &account, &space).map_err(failed)?;
    let there: BTreeSet<LogName> = there.iter().map(|row| row.log).collect();
    let mut wrong: BTreeSet<LogName> = named.filter(|log| !there.contains(log)).collect();
    let writers = Writers::of(by)?;
    let loses = |author: &RecordAuthor| match author {
        RecordAuthor::Device(device) => !writers.may_write(device),
        // The group writes down who opened a file, and the right of a visitor hangs on his link.
        RecordAuthor::Group | RecordAuthor::Visitor { .. } => false,
    };
    let others = read::not_in_the_table(view, &account, &space, table, &loses);
    wrong.extend(others.map_err(failed)?);
    match by.guests.failure() {
        Some(why) => Err(failed(why)),
        None => Ok(wrong),
    }
}

/// The logs that got a record since the last table. An entry without a table says that there is none, and then the last one still counts.
fn gone_on(
    view: &impl RegistryRead,
    list: &SpaceState,
    key: Epoch,
) -> Result<BTreeSet<LogName>, StoreError> {
    let there = read::ends(view, &list.account(), &list.id())?;
    if there.is_empty() {
        return Ok(BTreeSet::new());
    }
    let last = match key.prev() {
        Some(before) => table_of(view, list, before)?,
        None => None,
    };
    let end = |log: &LogName| last.as_ref().and_then(|last| last.told().end(log));
    let moved = there.iter().filter(|row| end(&row.log) != Some(row.end));
    Ok(moved.map(|row| row.log).collect())
}

/// The table that counts for this key: its own one, or the one of the newest key before it that has one.
fn table_of(
    view: &impl RegistryRead,
    list: &SpaceState,
    key: Epoch,
) -> Result<Option<Signed<SignedEnds>>, StoreError> {
    let (account, space) = (list.account(), list.id());
    let mut key = Some(key);
    while let Some(epoch) = key {
        if let Some(bytes) = read::kept_ends(view, &account, &space, epoch)? {
            let table = <Signed<SignedEnds> as Body>::read(&bytes);
            let table = table.map_err(|_| StoreError::Corrupt("the ends of the logs"))?;
            return Ok(Some(table));
        }
        key = epoch.prev();
    }
    Ok(None)
}

/// Whether an entry may name this end of a log for a key. The table counts always, so it may not when the log stands there. And a record that this
/// group never had is the end of nothing.
fn may_be_added(
    view: &impl RegistryRead,
    list: &SpaceState,
    key: Epoch,
    log: LogName,
    end: &RecordPlace,
) -> Result<bool, Stop> {
    let table = table_of(view, list, key).map_err(failed)?;
    if table.is_some_and(|table| table.told().end(&log).is_some()) {
        return Ok(false);
    }
    let (account, space) = (list.account(), list.id());
    let row = |part| {
        let row = view.sync_row(&account, &SyncRowKey::Of(space, part));
        row.map(|row| row.map(|row| row.fact)).map_err(failed)
    };
    let log = WhichLog::Named { log };
    let goes_so_far = match row(SyncPart::LogEnd(log))? {
        Some(SyncFact::LogEnd(_, newest)) => end.number <= newest.end.number,
        Some(_) => return Err(failed(StoreError::Corrupt("the end of a log"))),
        None => false,
    };
    let is_this_one = match row(SyncPart::Record(log, end.number))? {
        Some(SyncFact::Record(_, record)) => record.place == *end,
        Some(_) => return Err(failed(StoreError::Corrupt("a record of a log"))),
        // It is only in a pack by now, and whoever reads the pack compares the hash.
        None => true,
    };
    Ok(goes_so_far && is_this_one)
}

/// Who may write in the space with the new key.
struct Writers<'a, R: ?Sized> {
    by: &'a Now<'a, R>,
    then: Then<'a>,
    /// What each writer of the logs may do. One conversation has few writers and many records.
    may: std::cell::RefCell<BTreeMap<MemberId, bool>>,
}

impl<'a, R: RegistryRead + ?Sized> Writers<'a, R> {
    fn of(by: &'a Now<'a, R>) -> Result<Writers<'a, R>, Stop> {
        let newest = by.team.head().ok_or(Refused::NoTeam)?.seq;
        let then = by.team.at_place(newest);
        Ok(Writers {
            by,
            then: then.map_err(|_| broken("team_not_read_so_far"))?,
            may: std::cell::RefCell::default(),
        })
    }

    fn may_write(&self, author: &DeviceAuthor) -> bool {
        match author.home {
            Home::Here => {
                let device = self.by.team.device(&author.device);
                device.is_some_and(|device| {
                    device.member == author.member && device.state.is_active_at(self.by.now)
                }) && self.person_may(author.member)
            }
            Home::Elsewhere { account, .. } => {
                let member = author.member;
                self.has(&[Grantee::External { account, member }]) && self.is_there(account, author)
            }
        }
    }

    /// Whether the log of a guest's own company still has him and his device. What cannot be read here says nothing against him: [`not_right`] asks for the
    /// failure of the store behind it.
    fn is_there(&self, account: AccountId, author: &DeviceAuthor) -> bool {
        let Read::Known(team) = self.by.guests.team(account) else {
            return true;
        };
        let newest = team.head().map(|newest| team.at_place(newest.seq));
        let is_active = match newest {
            Some(Ok(then)) => then.is_active(&author.member, self.by.now),
            Some(Err(_)) | None => return true,
        };
        let device = team.device(&author.device);
        is_active
            && device.is_some_and(|device| {
                device.member == author.member && device.state.is_active_at(self.by.now)
            })
    }

    fn person_may(&self, member: MemberId) -> bool {
        let known = self.may.borrow().get(&member).copied();
        known.unwrap_or_else(|| {
            let groups = self.then.groups_of(&member, self.by.now).into_iter();
            let mut names: Vec<Grantee> = groups.map(Grantee::Group).collect();
            names.push(Grantee::Member(member));
            let may = self.then.is_active(&member, self.by.now) && self.has(&names);
            self.may.borrow_mut().insert(member, may);
            may
        })
    }

    fn has(&self, names: &[Grantee]) -> bool {
        let grants = names.iter().filter_map(|name| self.by.list.grant(name));
        let active = grants.filter(|grant| grant.is_active());
        let caps = active.fold(Caps::NONE, |all, grant| union(all, grant.caps()));
        caps.can_make_entries()
    }
}

#[cfg(test)]
#[path = "ends_test.rs"]
mod tests;
