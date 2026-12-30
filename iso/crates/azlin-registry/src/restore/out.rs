//! Whoever was taken out stays out, also when the storage comes back from a copy that was made before.
//!
//! ```text
//!  noon      a copy                                       in it the phone is one of Anna's devices
//!  one       Anna throws the phone out                    its line goes beside the copies, and only then she hears "it is out"
//!  three     all servers burn. New ones take the copy of noon, and the lines beside it    -> [`keep_out`]
//!            the phone asks: no credential, no wrapped key, no entry in the team log
//!  Monday    Anna's laptop wakes up and sends its order again. Now the team log says it too
//! ```
//!
//! The lines are no second list: the registry has a [`RevocationRow`] for each device and each person that is out, and the file is written from
//! them ([`list`], [`of_account`]). After a restore such a row has the reason [`RevokeReason::BeforeRestore`], and as long as the team log calls
//! somebody active who has one, the rows go by the revocation.
//!
//! Nothing here can bring somebody back. The number of a device is never used again, so whoever lets a lost phone in once more makes a new
//! device out of it.
//!
//! # Ways back
//!
//! Anna's printed code lay in the bag that was stolen, so at one o'clock she prints a new one. The team log of the copy of noon knows only the
//! stolen code. With the line about her ways nobody comes in with it: neither signs it an entry nor does it give a credential. The new code is
//! in no log here either, so it opens nothing until her laptop has sent the entry of one o'clock again, or she prints one more. Somebody who
//! has no device left and only this new code needs an admin of the account. The other way round would be worse: the thief would be in.
//!
//! A person has one row that says which set of ways counted last ([`TeamFact::Newest`]), and the line is written from it. The same is true for a
//! key that signed for the account without a person ([`TeamFact::Gone`]).
//!
//! # What is not in the file
//!
//! - Somebody who was suspended, a role that became smaller, a guest who was taken out of one space, a link that was closed.
//! - A way back that is barred for 30 days, because somebody above has stopped what it had ordered.
//! - A `stop`. Example: a thief orders at noon that the account is deleted, and at one o'clock Anna stops that. In the copy of noon the order
//!   waits, and it counts at the end of its 14 days.
//!
//! After a restore these are as they were in the copy, until a device of the account sends the entry again. Every device that was on the network
//! between the copy and the fire has it.

use azlin_erasure::{Journal, KeyHalf, Out, Ways, Who};
use azlin_regbase::{AccountId, CosignedBy, DayStart, DeviceId, MemberId, Way};
use azlin_teamlog::{Op, RawEntry, Signer};

use crate::devices::{revoke_device, Cut};
use crate::erase_rows::{carry_lines, journal};
use crate::error::StoreError;
use crate::rows::{
    DeviceRow, DeviceState, MemberRow, MemberState, RevocationRow, RevocationSubject, RevokeReason,
};
use crate::space_rows::Further;
use crate::store::{Change, PageLimit, RegistryRead, RegistryStore};
use crate::team_rows::{
    each_team_row, GoneBy, GoneKey, NewestWays, TeamFact, TeamRowKey, TeamRowOf, WaysStand,
};

/// How many lines go into one step.
const AT_ONCE: usize = 1_000;

/// Everything that has to lie beside the copies: the erased accounts, and all who were taken out.
///
/// # Errors
///
/// The rows cannot be read. Half of a list would bring stolen devices back.
///
/// Caller: the leader, which writes the whole file from time to time.
pub fn list(rows: &(impl RegistryRead + ?Sized)) -> Result<Journal, StoreError> {
    let mut all = journal(rows)?;
    let mut after: Option<RevocationSubject> = None;
    loop {
        let page = rows.revocations_page(after.as_ref(), PageLimit::MAX)?;
        let Some(last) = page.last().map(|row| row.subject) else {
            break;
        };
        for row in &page {
            if let Some(line) = line_of(rows, row)? {
                all.add_out(line);
            }
        }
        after = Some(last);
    }
    let mut after: Option<AccountId> = None;
    loop {
        let page = rows.accounts_page(after.as_ref(), PageLimit::MAX)?;
        let Some(last) = page.last().map(|row| row.account) else {
            return Ok(all);
        };
        for row in &page {
            beside_the_log(rows, &row.account, &mut all)?;
        }
        after = Some(last);
    }
}

/// The lines that come out of the rows beside the team log: the ways back, and the keys that signed without a person.
fn beside_the_log(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    all: &mut Journal,
) -> Result<(), StoreError> {
    each_team_row(rows, account, TeamRowKey::FIRST_FOR_THE_LIST, |row| {
        match row.fact {
            TeamFact::Newest(newest) => all.add_ways(Ways {
                account: *account,
                member: newest.member,
                set: newest.set,
                day: newest.day,
            }),
            TeamFact::Gone(gone) => all.add_out(Out {
                account: *account,
                who: Who::Delegate(gone.key),
                entry: gone.entry,
                day: gone.day,
            }),
            TeamFact::Key(_) | TeamFact::Note(..) | TeamFact::Way(_) => return Err(OTHER_ROW),
        }
        Ok(Further::Yes)
    })
}

const OTHER_ROW: StoreError = StoreError::Corrupt("a row of the team under the key of another one");

/// The lines of one account: all who were taken out of it, and which ways back count.
///
/// # Errors
///
/// As [`list`].
///
/// Caller: the server that takes an order which takes somebody out. It writes their lines before it says that they are out.
pub fn of_account(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<Journal, StoreError> {
    let mut all = Journal::default();
    beside_the_log(rows, account, &mut all)?;
    let mut add = |subject| -> Result<(), StoreError> {
        if let Some(row) = rows.revocation(&subject)? {
            if let Some(line) = line_of(rows, &row)? {
                all.add_out(line);
            }
        }
        Ok(())
    };
    let mut after: Option<DeviceId> = None;
    loop {
        let page = rows.devices_page(account, after.as_ref(), PageLimit::MAX)?;
        let Some(last) = page.last().map(|row| row.device) else {
            break;
        };
        for row in page {
            match row.state {
                DeviceState::Revoked => add(RevocationSubject::Device(row.device))?,
                DeviceState::Active | DeviceState::Pending => {}
            }
        }
        after = Some(last);
    }
    let mut after: Option<MemberId> = None;
    loop {
        let page = rows.members_page(account, after.as_ref(), PageLimit::MAX)?;
        let Some(last) = page.last().map(|row| row.member) else {
            return Ok(all);
        };
        for row in page {
            match row.state {
                MemberState::Removed => add(RevocationSubject::Member(*account, row.member))?,
                MemberState::Invited
                | MemberState::Pending
                | MemberState::Active
                | MemberState::Suspended => {}
            }
        }
        after = Some(last);
    }
}

/// The line of a revocation, when there is one about somebody who was in.
fn line_of(
    rows: &(impl RegistryRead + ?Sized),
    row: &RevocationRow,
) -> Result<Option<Out>, StoreError> {
    match row.reason {
        // It asked to be let in, and nobody answered for weeks. In the copy it still waits for an answer, and gets none there either.
        RevokeReason::NeverApproved => return Ok(None),
        RevokeReason::Cancelled
        | RevokeReason::DeviceRemoved
        | RevokeReason::MemberRemoved
        | RevokeReason::Compromised
        | RevokeReason::BeforeRestore => {}
    }
    Ok(match row.subject {
        RevocationSubject::Device(device) => rows.device(&device)?.map(|held| Out {
            account: held.account,
            who: Who::Device(device),
            entry: held.removed_seq,
            day: row.at,
        }),
        RevocationSubject::Member(account, member) => {
            let held = rows.member(&account, &member)?;
            held.map(|held| Out {
                account,
                who: Who::Member(member),
                entry: match held.state {
                    MemberState::Removed => Some(held.log_seq),
                    MemberState::Invited
                    | MemberState::Pending
                    | MemberState::Active
                    | MemberState::Suspended => None,
                },
                day: row.at,
            })
        }
        // Which keys the servers have, the map says.
        RevocationSubject::KeyEpoch(..) => None,
    })
}

/// Writes the file that lay beside the copies into `store`, the registry of an older copy. The erased accounts are closed after that, and
/// whoever is in the list gets no credential, no wrapped key and no entry into the team log. The same is true for a way back that was replaced. A
/// second time it changes nothing.
///
/// # Errors
///
/// The rows cannot be read or written.
///
/// Caller: the server that begins the new storage, before the first question is answered.
pub fn keep_out<S: RegistryStore>(store: &mut S, beside: &Journal) -> Result<(), StoreError> {
    let closed = carry_lines(&*store, beside)?;
    store.commit(&closed)?;
    let lines: Vec<&Out> = beside.outs().collect();
    for lines in lines.chunks(AT_ONCE) {
        let mut changes = Vec::new();
        for line in lines {
            one_out(&*store, line, &mut changes)?;
        }
        store.commit(&changes)?;
    }
    let lines: Vec<&Ways> = beside.ways().collect();
    for lines in lines.chunks(AT_ONCE) {
        let mut changes = Vec::new();
        for line in lines {
            older_ways_go(&*store, line, &mut changes)?;
        }
        store.commit(&changes)?;
    }
    Ok(())
}

/// Nobody comes in with a set of ways that is older than the one of the line.
fn older_ways_go(
    rows: &impl RegistryRead,
    line: &Ways,
    changes: &mut Vec<Change>,
) -> Result<(), StoreError> {
    let held = newest_ways(rows, &line.account, &line.member)?;
    if held.is_some_and(|held| held.set >= line.set) {
        return Ok(());
    }
    for way in [Way::Code, Way::Contacts] {
        let key = TeamRowKey::Way {
            member: line.member,
            way,
        };
        if rows.team_row(&line.account, &key)?.is_some() {
            changes.push(Change::DropTeamRow {
                account: line.account,
                key,
            });
        }
    }
    let newest = TeamFact::Newest(NewestWays {
        member: line.member,
        set: line.set,
        day: line.day,
        stand: WaysStand::Closed,
    });
    changes.push(Change::PutTeamRow(TeamRowOf {
        account: line.account,
        fact: newest,
    }));
    Ok(())
}

fn one_out(
    rows: &impl RegistryRead,
    line: &Out,
    changes: &mut Vec<Change>,
) -> Result<(), StoreError> {
    match line.who {
        Who::Device(device) => match rows.device(&device)? {
            Some(held) if held.account != line.account => Err(StoreError::Corrupt(
                "the list beside the copies names a device of another account",
            )),
            Some(held) => {
                out_since_then(&held, line.day, line.entry, changes);
                Ok(())
            }
            // The copy does not know it. Its people will send the entry again that brought it in, and it is out then too.
            None => {
                changes.push(note(RevocationSubject::Device(device), line.day));
                Ok(())
            }
        },
        Who::Member(member) => {
            let subject = RevocationSubject::Member(line.account, member);
            if rows.revocation(&subject)?.is_none() {
                changes.push(note(subject, line.day));
            }
            if let Some(held) = rows.member(&line.account, &member)? {
                changes.push(Change::PutMember(removed(held, line.day)));
            }
            for held in rows.devices_of_member(&line.account, &member)? {
                out_since_then(&held, line.day, None, changes);
            }
            Ok(())
        }
        Who::Delegate(key) => {
            if gone_by(rows, &line.account, &key)?.is_some() {
                return Ok(());
            }
            changes.push(Change::PutTeamRow(TeamRowOf {
                account: line.account,
                fact: TeamFact::Gone(GoneKey {
                    key,
                    entry: line.entry,
                    day: line.day,
                    by: GoneBy::TheList,
                }),
            }));
            Ok(())
        }
    }
}

const fn note(subject: RevocationSubject, day: DayStart) -> Change {
    Change::PutRevocation(RevocationRow {
        subject,
        at: day,
        reason: RevokeReason::BeforeRestore,
        prune_after: None,
    })
}

/// The row of a device says that it is out since `day`, by the list beside the copies. One that is out in the copy too stays as it is.
pub(crate) fn out_since_then(
    row: &DeviceRow,
    day: DayStart,
    entry: Option<u64>,
    changes: &mut Vec<Change>,
) -> Cut {
    revoke_device(row, day, RevokeReason::BeforeRestore, entry, changes)
}

/// The row of a person who is out since `day`, whatever the team log of the copy says about him.
pub(crate) fn removed(row: MemberRow, day: DayStart) -> MemberRow {
    MemberRow {
        state: MemberState::Removed,
        removed_at: row.removed_at.or(Some(day)),
        ..row
    }
}

/// Since when somebody is out by the list beside the copies. The team log can still call him active.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: whoever writes the rows after an entry of the team log.
pub(crate) fn stays_out(
    rows: &(impl RegistryRead + ?Sized),
    subject: &RevocationSubject,
) -> Result<Option<DayStart>, StoreError> {
    let row = rows.revocation(subject)?;
    Ok(row
        .filter(|row| row.reason == RevokeReason::BeforeRestore)
        .map(|row| row.at))
}

/// Which set of ways back of a person counted last. `None`: she never had one.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: whoever writes the rows after an entry of the team log.
pub(crate) fn newest_ways(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    member: &MemberId,
) -> Result<Option<NewestWays>, StoreError> {
    let row = rows.team_row(account, &TeamRowKey::Newest(*member))?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(TeamFact::Newest(row)) => Ok(Some(row)),
        Some(TeamFact::Key(_) | TeamFact::Note(..) | TeamFact::Way(_) | TeamFact::Gone(_)) => {
            Err(OTHER_ROW)
        }
    }
}

/// Who says that a key does not sign for the account any more. `None`: nobody does.
///
/// # Errors
///
/// As [`newest_ways`].
///
/// Caller: the same.
pub(crate) fn gone_by(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    key: &KeyHalf,
) -> Result<Option<GoneBy>, StoreError> {
    let row = rows.team_row(account, &TeamRowKey::Gone(*key))?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(TeamFact::Gone(row)) => Ok(Some(row.by)),
        Some(TeamFact::Key(_) | TeamFact::Note(..) | TeamFact::Way(_) | TeamFact::Newest(_)) => {
            Err(OTHER_ROW)
        }
    }
}

/// Whether one of these entries needs the word of somebody who is out. The team log of an older copy would take it.
///
/// *Example.* The thief has a friend in the account. The friend sends an entry that the stolen phone has signed, and with it a new device.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: the order that adds entries to a team log, and the server that takes them.
pub(crate) fn needs_somebody_out(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    entries: &[RawEntry],
) -> Result<bool, StoreError> {
    let device = |device: &DeviceId| -> Result<bool, StoreError> {
        Ok(match rows.device(device)? {
            Some(row) => row.state == DeviceState::Revoked,
            None => stays_out(rows, &RevocationSubject::Device(*device))?.is_some(),
        })
    };
    let person = |member: &MemberId| -> Result<bool, StoreError> {
        Ok(stays_out(rows, &RevocationSubject::Member(*account, *member))?.is_some())
    };
    let way = |member: &MemberId| -> Result<bool, StoreError> {
        let newest = newest_ways(rows, account, member)?;
        let closed = newest.is_some_and(|newest| newest.stand == WaysStand::Closed);
        Ok(closed || person(member)?)
    };
    for entry in entries {
        let signer = match &entry.signer {
            Signer::Device(by) => device(by)?,
            Signer::Recovery { member, .. } => way(member)?,
            Signer::DelegateKey(key) => {
                gone_by(rows, account, &KeyHalf::from(key))? == Some(GoneBy::TheList)
            }
            Signer::PaymentsKey => false,
        };
        let joins = match &entry.op {
            Op::MemberJoin { member, .. } => person(member)?,
            _ => false,
        };
        if signer || joins {
            return Ok(true);
        }
        for (by, _) in &entry.cosigs {
            let out = match by {
                CosignedBy::Device { device: by } => device(by)?,
                CosignedBy::Recovery { member, .. } => way(member)?,
            };
            if out {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "out_test.rs"]
mod tests;
