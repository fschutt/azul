//! Whether a space really has no head yet.
//!
//! A new laptop asks for the head of a space and hears "it never had one". It would begin with an empty folder, and the person would
//! believe that her files are gone. So the word of a server is not enough here. It counts together with a head of the space that the
//! metadata group has signed in the last ten minutes, and that says the same.

use azlin_chain::{DocumentRefusal, LastEntry, NotFresh, Signed, SpaceHead, SpaceLog};
use azlin_seams::{AccountId, RestoreEpoch, SpaceId};
use azlin_space_log::EntryNumber;

use crate::{
    clock::Now,
    group::{GroupKey, NoGroupKey},
};

/// Why "this space has no head yet" does not count. The app says that it does not know, shows no empty folder, and asks again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoWord {
    #[error("no signed head came with it")]
    NotSigned,
    #[error(transparent)]
    NoKey(NoGroupKey),
    /// The group signs with another key than the one in the credential of this device. A new credential has it.
    #[error("it is signed with a new key, and this device needs a new credential")]
    OtherKey,
    #[error(transparent)]
    Refused(DocumentRefusal),
    /// This device has no signed time, so it cannot say how old the signed head is.
    #[error("this device does not know the time")]
    NoTime,
    /// It is more than ten minutes old, or it was signed more than ten minutes after the time that the storage has told this device.
    #[error(transparent)]
    NotFresh(NotFresh),
    /// The signed head names an entry. The server holds something back, or it has lost it.
    #[error("the metadata group has signed that entry {number} is there")]
    ThereIsOne { number: EntryNumber },
    /// The server and the signed head name another number of restores. The next question gets a head that was signed after both.
    #[error("the server and the signed head contradict each other")]
    Contradicts,
}

/// By what a signed head is measured.
pub(crate) struct Measure<'a> {
    /// The account that the space belongs to.
    pub(crate) account: AccountId,
    pub(crate) space: SpaceId,
    pub(crate) key: Result<&'a GroupKey, NoGroupKey>,
    /// The time by a signature.
    pub(crate) now: Option<Now>,
}

/// Whether the word of a server counts that a space has no head, after `restores` restores. Then this is the number of the first entry
/// that somebody writes there. It is above 1 in a space that was set back to a copy from before its first entry: there the numbers go on.
pub(crate) fn counts(
    restores: RestoreEpoch,
    signed: Option<&Signed<SpaceHead>>,
    by: &Measure<'_>,
) -> Result<EntryNumber, NoWord> {
    let signed = signed.ok_or(NoWord::NotSigned)?;
    let key = by.key.map_err(NoWord::NoKey)?;
    key.signs_for(by.account).map_err(NoWord::NoKey)?;
    if !key.is_named_by(signed) {
        return Err(NoWord::OtherKey);
    }
    let head = key
        .checks(|group| signed.check(by.account, by.space, group))
        .map_err(NoWord::Refused)?;
    // The clock of another group says nothing about the age of this one.
    let now = by.now.filter(|now| now.group() == key.group());
    let now = now.ok_or(NoWord::NoTime)?;
    let head = now.fresh(head).map_err(NoWord::NotFresh)?;
    match head.log {
        SpaceLog::Never {
            next,
            restores: signed,
        } if restores == signed => EntryNumber::new(next.get()).ok_or(NoWord::Contradicts),
        SpaceLog::Never { .. } => Err(NoWord::Contradicts),
        SpaceLog::At {
            entry: LastEntry { number, .. },
            ..
        } => match EntryNumber::new(number.get()) {
            Some(number) => Err(NoWord::ThereIsOne { number }),
            None => Err(NoWord::Contradicts),
        },
    }
}

#[cfg(test)]
#[path = "never_test.rs"]
mod tests;
