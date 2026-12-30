//! The events that follow from the rows which an order writes.
//!
//! Example: the head of a space moves when a device has saved a file, when an operator restores the space, and when somebody
//! brings an old state back. These are different orders, and each of them writes the same row. So the event is made here, out
//! of that row, and an order that is written next year cannot forget it.
//!
//! | what is written | who hears it |
//! |---|---|
//! | another newest head of a space | whoever listens to the space |
//! | an entry of a member list, or of a log in the space | whoever listens to the space |
//! | a right for somebody who had none, or another role | he, or for a group everybody who may read there now |
//! | the end of a right | he: the last thing that he hears of the space |
//! | another key of a space | everybody of the account who may read there |
//! | a key that somebody gets later, and each key of a guest | he |
//! | a good key in the place of one that he called damaged | he |
//! | a key of a group that somebody gets later | every device of the account: the row does not say whose key it is sealed to |
//!
//! What the team log says is not in here: its own orders know the words for it. A key of a person, or of the names in the log, that comes later
//! has no word in the news ([`KeyOwner`](azlin_wire::verbs::KeyOwner)), so whoever waits for one asks for it.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::Epoch;
use azlin_regbase::{AccountId, LogIndex, MemberId, RecordPlace, SpaceId, UserGroupId};
use azlin_spaces::{Grant, Grantee, SpaceRow};

use super::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::entries::{EntryRow, LogOf};
use crate::error::StoreError;
use crate::space_rows::{KeyFor, KeyRow, SpaceFact, SpaceRowOf};
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{HeadPlace, SyncFact, SyncRow};
use crate::team_rows::{TeamFact, TeamKey, TeamKeyOf, TeamRowOf};

/// The events of `changes`, which are not in `view` yet: only then can both say what is new.
///
/// `index` is the entry of the order. Every server of the group makes the same events of the same entry.
///
/// # Errors
/// The rows from before cannot be read. The caller gives up the whole entry, as for its own rows.
pub fn from_changes(
    view: &impl RegistryRead,
    changes: &[Change],
    index: LogIndex,
) -> Result<Vec<DerivedEvent>, StoreError> {
    let mut found = Found {
        index,
        events: Vec::new(),
    };
    let mut all_hear = BTreeSet::new();
    for change in changes {
        if let Change::PutSpaceRow(SpaceRowOf {
            account,
            fact: SpaceFact::Now(row),
        }) = change
        {
            if has_another_key(view, account, row)? {
                all_hear.insert(row.space);
                found.tell(
                    *account,
                    EventKind::KeyEpoch,
                    EventSubject::SpaceKey {
                        space: row.space,
                        epoch: row.key_epoch,
                    },
                    Audience::AllDevicesOfAccount,
                );
            }
        }
    }
    // whoever is let in gets the older keys too, in one order. He is told of the newest
    let mut keys = BTreeMap::<(AccountId, SpaceId, KeyFor), Epoch>::new();
    // every device of an account hears of an entry of its team log, and with it of the keys that came with it
    let mut with_an_entry = BTreeSet::new();
    let mut of_groups = BTreeSet::new();
    for change in changes {
        match change {
            Change::PutSyncRow(row) => found.files(view, row)?,
            Change::AddEntry(row) => match row.key.log {
                LogOf::Team => {
                    with_an_entry.insert(row.account);
                }
                LogOf::Space(space) => found.entry(row, space),
            },
            Change::PutSpaceRow(row) => match &row.fact {
                SpaceFact::Grant(space, grant) => found.right(view, row, *space, grant)?,
                SpaceFact::Key(space, key) => {
                    let old = view.space_row(&row.account, &row.key())?;
                    if is_a_new_key(old, key) {
                        let newest = keys.entry((row.account, *space, key.to));
                        let newest = newest.or_insert(key.key.epoch);
                        *newest = key.key.epoch.max(*newest);
                    }
                }
                SpaceFact::Root(_)
                | SpaceFact::Now(_)
                | SpaceFact::Took(_, _)
                | SpaceFact::Moved(_, _) => {}
            },
            Change::PutTeamRow(row) => {
                if let Some((group, epoch)) = key_of_a_group(row) {
                    if view.team_row(&row.account, &row.key())?.is_none() {
                        of_groups.insert((row.account, group, epoch));
                    }
                }
            }
            Change::PutAccount(_)
            | Change::PutMember(_)
            | Change::PutDevice(_)
            | Change::PutRevocation(_)
            | Change::DeleteRevocation(_)
            | Change::PutInvitation(_)
            | Change::DeleteInvitation(_)
            | Change::AppendLog(_)
            | Change::PutAnchors(_)
            | Change::PutVoters(_)
            | Change::PutIssuer(_)
            | Change::PutTakenMap(_)
            | Change::AddMapKey(_)
            | Change::PutKeyEpoch(_)
            | Change::DeleteKeyEpoch(_)
            | Change::PutGroup(_)
            | Change::PutGroupMember(_)
            | Change::DeleteGroupMember { .. }
            | Change::PutGroupPolicy(_)
            | Change::DeleteGroupPolicy { .. }
            | Change::PutLogMark(_)
            | Change::DropSpaceRow { .. }
            | Change::DropTeamRow { .. }
            | Change::PutShareRow(_)
            | Change::DropShareRow { .. }
            | Change::DropSyncRow { .. }
            | Change::ChangeObject(_)
            // the devices of an erased account were taken out before, so nobody hears of it any more
            | Change::PutEraseRow(_)
            | Change::DropEraseRow { .. }
            | Change::TakeOut(_) => {}
        }
    }
    for ((owner, space, to), epoch) in keys {
        let subject = EventSubject::SpaceKey { space, epoch };
        found.key(owner, &to, subject, all_hear.contains(&space));
    }
    of_groups.retain(|(account, _, _)| !with_an_entry.contains(account));
    for (account, group, epoch) in of_groups {
        found.tell(
            account,
            EventKind::KeyEpoch,
            EventSubject::GroupKey { group, epoch },
            Audience::AllDevicesOfAccount,
        );
    }
    Ok(found.events)
}

/// Whether somebody gets a key with this row that he did not have.
///
/// Example: Mallory's laptop has sealed rubbish to Anna, and her phone calls it damaged. Then Bob's laptop leaves a good one in the same place. Were
/// only the first row in a place told, Anna would hear of it only when she asks again. The word that a key is damaged gives nobody a key, so it is
/// no news to her.
fn is_a_new_key(old: Option<SpaceRowOf>, new: &KeyRow) -> bool {
    let had_one = match old.map(|old| old.fact) {
        Some(SpaceFact::Key(_, old)) => !old.called.is_missing(),
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Grant(_, _)
            | SpaceFact::Took(_, _)
            | SpaceFact::Moved(_, _),
        )
        | None => false,
    };
    !had_one && !new.called.is_missing()
}

/// The group and the number of its key, if this row is a key of a group that is sealed to somebody.
fn key_of_a_group(row: &TeamRowOf) -> Option<(UserGroupId, Epoch)> {
    match &row.fact {
        // Every field has its name here. When a row says one day that its key is damaged, as `KeyRow` does, this no longer compiles, and the good
        // key that comes for it is not forgotten
        TeamFact::Key(TeamKey {
            of,
            place,
            envelope: _,
        }) => match of {
            TeamKeyOf::Group(group) => Some((*group, place.epoch)),
            TeamKeyOf::Member(_) | TeamKeyOf::Names => None,
        },
        TeamFact::Note(_, _) | TeamFact::Way(_) => None,
    }
}

/// Whether the space had another key before. A space that is made now had none, and nobody has to be told of its first one.
fn has_another_key(
    view: &impl RegistryRead,
    account: &AccountId,
    new: &SpaceRow,
) -> Result<bool, StoreError> {
    let key = SpaceFact::Now(new.clone()).key();
    let old = view.space_row(account, &key)?;
    Ok(match old.map(|old| old.fact) {
        Some(SpaceFact::Now(old)) => old.key_epoch != new.key_epoch,
        Some(
            SpaceFact::Root(_)
            | SpaceFact::Grant(_, _)
            | SpaceFact::Key(_, _)
            | SpaceFact::Took(_, _)
            | SpaceFact::Moved(_, _),
        )
        | None => false,
    })
}

struct Found {
    index: LogIndex,
    events: Vec<DerivedEvent>,
}

impl Found {
    fn tell(
        &mut self,
        account: AccountId,
        kind: EventKind,
        subject: EventSubject,
        audience: Audience,
    ) {
        self.events.push(DerivedEvent {
            kind,
            account,
            subject,
            audience,
            index: self.index,
        });
    }

    fn files(&mut self, view: &impl RegistryRead, row: &SyncRow) -> Result<(), StoreError> {
        let Some((space, new)) = newest(&row.fact) else {
            return Ok(());
        };
        let old = view.sync_row(&row.account, &row.key())?;
        if old.and_then(|old| newest(&old.fact)) == Some((space, new)) {
            return Ok(());
        }
        let (kind, subject) = match new {
            Newest::Head(head) => {
                let number = head.number;
                let subject = EventSubject::Head { space, number };
                (EventKind::HeadChanged, subject)
            }
            Newest::Record(_) => (EventKind::LogAppended, EventSubject::Space(space)),
        };
        self.tell(row.account, kind, subject, Audience::AllDevicesOfAccount);
        Ok(())
    }

    fn entry(&mut self, row: &EntryRow, space: SpaceId) {
        self.tell(
            row.account,
            EventKind::LogAppended,
            EventSubject::Space(space),
            Audience::AllDevicesOfAccount,
        );
    }

    fn right(
        &mut self,
        view: &impl RegistryRead,
        row: &SpaceRowOf,
        space: SpaceId,
        new: &Grant,
    ) -> Result<(), StoreError> {
        // somebody who only sends files there gets no news of the space
        let role = |grant: &Grant| (grant.is_active() && grant.reads()).then_some(grant.role);
        let old = view.space_row(&row.account, &row.key())?;
        let old = old.and_then(|old| match old.fact {
            SpaceFact::Grant(_, old) => role(&old),
            SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Key(_, _)
            | SpaceFact::Took(_, _)
            | SpaceFact::Moved(_, _) => None,
        });
        let whose = whose(row.account, &new.grantee);
        match (old, role(new)) {
            (old, Some(new)) if old != Some(new) => {
                let (home, audience) = match whose {
                    Whose::One { home, member } => (home, Audience::MemberDevices(member)),
                    Whose::Group => (row.account, Audience::AllDevicesOfAccount),
                    Whose::NoDevice => return Ok(()),
                };
                let let_in = EventSubject::LetIn(space);
                self.tell(home, EventKind::LogAppended, let_in, audience);
            }
            (Some(_), None) => match whose {
                Whose::One { home, member } => {
                    let out = EventSubject::Space(space);
                    let audience = Audience::MemberDevices(member);
                    self.tell(home, EventKind::Revoked, out, audience);
                }
                // who of the account may know that there is such a space cannot be said any more. The devices of the
                // group are refused with their next question
                Whose::Group | Whose::NoDevice => {}
            },
            (_, Some(_)) | (None, None) => {}
        }
        Ok(())
    }

    /// Somebody has a new wrapped key. `all_hear`: the space got another key with the same order, and everybody of its
    /// account hears of that already.
    fn key(&mut self, owner: AccountId, to: &KeyFor, subject: EventSubject, all_hear: bool) {
        let to = match to {
            KeyFor::Somebody(to) => to,
            // it lies there for people who hear of the later key
            KeyFor::LaterKey => return,
        };
        match whose(owner, to) {
            Whose::One { home, .. } if home == owner && all_hear => {}
            Whose::One { home, member } => self.tell(
                home,
                EventKind::KeyEpoch,
                subject,
                Audience::MemberDevices(member),
            ),
            Whose::Group if all_hear => {}
            Whose::Group => self.tell(
                owner,
                EventKind::KeyEpoch,
                subject,
                Audience::AllDevicesOfAccount,
            ),
            Whose::NoDevice => {}
        }
    }
}

/// The newest thing of its kind in a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Newest {
    Head(HeadPlace),
    /// The last record of a log.
    Record(RecordPlace),
}

/// The space and what is the newest there, if this row says that.
fn newest(fact: &SyncFact) -> Option<(SpaceId, Newest)> {
    match fact {
        SyncFact::Now(space, now) => now.heads.map(|heads| (*space, Newest::Head(heads.newest))),
        SyncFact::LogEnd(space, log) => Some((*space, Newest::Record(log.end))),
        SyncFact::Account(_)
        | SyncFact::Person(_)
        | SyncFact::Head(_, _)
        | SyncFact::Object(_, _)
        | SyncFact::Record(_, _)
        | SyncFact::Same(_, _)
        | SyncFact::Packed(_, _)
        | SyncFact::Hold(_, _)
        | SyncFact::Waits(_, _)
        | SyncFact::Restore(_, _)
        | SyncFact::Ends(_, _)
        | SyncFact::SetsBack(_, _)
        | SyncFact::Restores(_)
        | SyncFact::Signed(_)
        | SyncFact::OfTeam(_) => None,
    }
}

/// Who the devices of somebody with a right belong to.
enum Whose {
    One {
        home: AccountId,
        member: MemberId,
    },
    /// The members of a group of the account that has the space.
    Group,
    /// A secret in a link. Whoever opens it has no device here.
    NoDevice,
}

fn whose(owner: AccountId, grantee: &Grantee) -> Whose {
    match grantee {
        Grantee::Member(member) => Whose::One {
            home: owner,
            member: *member,
        },
        Grantee::External { account, member } => Whose::One {
            home: *account,
            member: *member,
        },
        Grantee::Group(_) => Whose::Group,
        Grantee::Capability(_) => Whose::NoDevice,
    }
}

#[cfg(test)]
#[path = "from_changes_test.rs"]
mod tests;
