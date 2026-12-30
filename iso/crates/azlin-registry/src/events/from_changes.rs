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
//! | another key of a space | everybody of the account who may read there, and each guest |
//! | a sealed key for somebody who had none, or only one that does not open | he |
//! | the word that a sealed key does not open | whoever may bring another one |
//!
//! What the team log says is not in here: its own orders know the words for it. The keys of persons, of groups and of the names are in
//! [`keys`](super::keys).

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::Epoch;
use azlin_regbase::{AccountId, LogIndex, MemberId, RecordPlace, SpaceId, UserGroupId};
use azlin_spaces::{Grant, Grantee, SpaceRow};
use azlin_wire::verbs::KeysAt;

use super::keys::{arrived, awaited, became, Became, Circle, KeyPeople};
use super::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::damaged::Called;
use crate::entries::{EntryRow, LogOf};
use crate::error::StoreError;
use crate::space_rows::{KeyFor, SpaceFact, SpaceRowOf};
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{HeadPlace, SyncFact, SyncRow};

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
    // whoever is let in gets the older keys too, in one order. He is told once
    let mut came = BTreeMap::<(AccountId, SpaceId, KeyFor), Epoch>::new();
    let mut waits = BTreeSet::new();
    for change in changes {
        match change {
            Change::PutSyncRow(row) => found.files(view, row)?,
            Change::AddEntry(row) => match row.key.log {
                LogOf::Team => {}
                LogOf::Space(space) => found.entry(row, space),
            },
            Change::PutSpaceRow(row) => match &row.fact {
                SpaceFact::Grant(space, grant) => found.right(view, row, *space, grant)?,
                SpaceFact::Key(space, key) => {
                    let before = view.space_row(&row.account, &row.key())?;
                    match became(before.and_then(called), key.called) {
                        Became::Good => {
                            let newest = came.entry((row.account, *space, key.to)).or_insert(key.key.epoch);
                            *newest = key.key.epoch.max(*newest);
                        }
                        Became::Damaged => {
                            waits.insert((row.account, *space, may_bring(*space, &key.to)));
                        }
                        Became::AsBefore => {}
                    }
                }
                SpaceFact::Root(_)
                | SpaceFact::Now(_)
                | SpaceFact::Took(_, _)
                | SpaceFact::Moved(_, _) => {}
            },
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
            | Change::PutTeamRow(_)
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
    for ((owner, space, to), epoch) in came {
        let with = if all_hear.contains(&space) {
            ComesWith::AnotherKey(epoch)
        } else {
            ComesWith::NoOtherKey
        };
        found.key(owner, space, &to, with);
    }
    let waits = waits.into_iter().map(|(owner, space, from)| {
        let at = KeysAt::Space { space };
        awaited(owner, at, from, index)
    });
    found.events.extend(waits);
    Ok(found.events)
}

/// What stood beside the key of a space that lay in this place.
fn called(old: SpaceRowOf) -> Option<Called> {
    match old.fact {
        SpaceFact::Key(_, old) => Some(old.called),
        SpaceFact::Root(_)
        | SpaceFact::Now(_)
        | SpaceFact::Grant(_, _)
        | SpaceFact::Took(_, _)
        | SpaceFact::Moved(_, _) => None,
    }
}

/// Whether the space itself got another key in the order that brings a sealed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComesWith {
    /// It did. This is the newest that the reader gets.
    AnotherKey(Epoch),
    /// It did not: somebody only gets what he missed.
    NoOtherKey,
}

/// Who may put another key of a space into the place of one that does not open. The rule is the one by which it is taken
/// (`dispatch/spaces/adds.rs`).
const fn may_bring(space: SpaceId, to: &KeyFor) -> KeyPeople {
    match to {
        KeyFor::Somebody(Grantee::Member(_) | Grantee::External { .. }) => {
            KeyPeople::Readers(space)
        }
        KeyFor::Somebody(Grantee::Group(_) | Grantee::Capability(_)) | KeyFor::LaterKey => {
            KeyPeople::Managers(space)
        }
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
                    Whose::Group(_) | Whose::Readers => {
                        (row.account, Audience::AllDevicesOfAccount)
                    }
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
                Whose::Group(_) | Whose::Readers | Whose::NoDevice => {}
            },
            (_, Some(_)) | (None, None) => {}
        }
        Ok(())
    }

    /// Somebody has a sealed key that he did not have.
    fn key(&mut self, owner: AccountId, space: SpaceId, to: &KeyFor, with: ComesWith) {
        let whose = match to {
            KeyFor::Somebody(to) => whose(owner, to),
            // whoever has the later key opens it, a guest too
            KeyFor::LaterKey => Whose::Readers,
        };
        let (home, to) = match whose {
            Whose::One { home, member } => (home, KeyPeople::Person(member)),
            Whose::Group(group) => (owner, KeyPeople::Circle(Circle::Group(group))),
            Whose::Readers => (owner, KeyPeople::Readers(space)),
            Whose::NoDevice => return,
        };
        match with {
            // everybody of the account hears of the other key already
            ComesWith::AnotherKey(_) if home == owner => {}
            ComesWith::AnotherKey(epoch) => self.tell(
                home,
                EventKind::KeyEpoch,
                EventSubject::SpaceKey { space, epoch },
                to.audience(),
            ),
            ComesWith::NoOtherKey => {
                let at = KeysAt::Space { space };
                self.events.push(arrived(home, at, to, self.index));
            }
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

/// Whose devices they are that may do something in a space, or open a key of it.
enum Whose {
    One {
        home: AccountId,
        member: MemberId,
    },
    /// The members of a group of the account that has the space.
    Group(UserGroupId),
    /// Whoever may read in the space.
    Readers,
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
        Grantee::Group(group) => Whose::Group(*group),
        Grantee::Capability(_) => Whose::NoDevice,
    }
}

#[cfg(test)]
#[path = "from_changes_test.rs"]
mod tests;
