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
//! What is not in the file: somebody who was suspended, a role that became smaller, a guest who was taken out of one space, a link that was
//! closed. After a restore these are as they were in the copy, until a device of the owner sends the entry again.

use azlin_erasure::{Journal, Out, Who};
use azlin_regbase::{AccountId, CosignedBy, DayStart, DeviceId, MemberId};
use azlin_teamlog::{Op, RawEntry, Signer};

use crate::devices::{revoke_device, Cut};
use crate::erase_rows::{carry_lines, journal};
use crate::error::StoreError;
use crate::rows::{
    DeviceRow, DeviceState, MemberRow, MemberState, RevocationRow, RevocationSubject, RevokeReason,
};
use crate::store::{Change, PageLimit, RegistryRead, RegistryStore};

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
            return Ok(all);
        };
        for row in &page {
            if let Some(line) = line_of(rows, row)? {
                all.add_out(line);
            }
        }
        after = Some(last);
    }
}

/// All who were taken out of one account.
///
/// # Errors
///
/// As [`list`].
///
/// Caller: the server that takes an order which takes somebody out. It writes their lines before it says that they are out.
pub fn of_account(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<Vec<Out>, StoreError> {
    let mut out = Vec::new();
    let mut add = |subject| -> Result<(), StoreError> {
        if let Some(row) = rows.revocation(&subject)? {
            out.extend(line_of(rows, &row)?);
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
            return Ok(out);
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
        | RevokeReason::Lockdown
        | RevokeReason::DeviceRemoved
        | RevokeReason::MemberRemoved
        | RevokeReason::Operator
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
        // A credential counts for a few hours, and none from before a restore counts after it. Which keys the servers have, the map says.
        RevocationSubject::CredentialNonce(_) | RevocationSubject::KeyEpoch(..) => None,
    })
}

/// Writes the file that lay beside the copies into `store`, the registry of an older copy. The erased accounts are closed after that, and
/// whoever is in the list gets no credential, no wrapped key and no entry into the team log. A second time it changes nothing.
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
    for entry in entries {
        let signer = match &entry.signer {
            Signer::Device(by) => device(by)?,
            Signer::Recovery { member, .. } => person(member)?,
            Signer::DelegateKey(_) | Signer::PaymentsKey => false,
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
                CosignedBy::Recovery { member, .. } => person(member)?,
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
