//! Whether a space really has no head yet.
//!
//! A new laptop asks for the head of a space and hears "it never had one". It would begin with an empty folder, and the person would
//! believe that her files are gone. So the word of a server is not enough here. It counts together with a head of the space that the
//! metadata group has signed in the last ten minutes, and that says the same.

use azlin_chain::{
    DocumentRefusal, HeadAge, LastEntry, Signed, SpaceHead, SpaceLog, HEAD_AGE_MOST,
};
use azlin_seams::{AccountId, RestoreEpoch, SpaceId, Span, Stamp};
use azlin_space_log::EntryNumber;

use crate::group::{GroupKey, NoGroupKey};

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
    #[error("the signed head is older than {} minutes", HEAD_AGE_MOST.as_secs() / 60)]
    TooOld { by: Span },
    /// The signed head names an entry. The server holds something back, or it has lost it.
    #[error("the metadata group has signed that entry {number} is there")]
    ThereIsOne { number: EntryNumber },
    /// The server and the signed head name another number for the next entry, or the signed head knows a restore that the server does not.
    #[error("the server and the signed head contradict each other")]
    Contradicts,
}

/// What a server says about a space without a head.
#[allow(
    dead_code,
    reason = "a head without an entry comes signed with the next form of the messages"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Nothing {
    /// The number of the next entry. It is above 1 in a space that was set back to a copy from before its first entry: there the numbers go
    /// on.
    pub(crate) next: EntryNumber,
    pub(crate) restores: RestoreEpoch,
}

/// By what a signed head is measured.
#[allow(
    dead_code,
    reason = "a head without an entry comes signed with the next form of the messages"
)]
pub(crate) struct Measure<'a> {
    /// The account that the space belongs to.
    pub(crate) account: AccountId,
    pub(crate) space: SpaceId,
    pub(crate) key: Result<&'a GroupKey, NoGroupKey>,
    /// The time by a signature.
    pub(crate) now: Option<Stamp>,
}

/// Whether the word of the server counts.
#[allow(
    dead_code,
    reason = "a head without an entry comes signed with the next form of the messages"
)]
pub(crate) fn counts(
    told: &Nothing,
    signed: Option<&Signed<SpaceHead>>,
    by: &Measure<'_>,
) -> Result<(), NoWord> {
    let signed = signed.ok_or(NoWord::NotSigned)?;
    let key = by.key.map_err(NoWord::NoKey)?;
    if !key.is_named_by(signed) {
        return Err(NoWord::OtherKey);
    }
    let head = signed
        .check(by.account, by.space, key)
        .map_err(NoWord::Refused)?;
    match HeadAge::of(head.signed, by.now.ok_or(NoWord::NoTime)?) {
        HeadAge::Fresh => {}
        HeadAge::TooOld { by } => return Err(NoWord::TooOld { by }),
    }
    match head.log {
        // The space can have been set back to nothing since the group signed. Then the server says a higher number of restores, and that
        // one needs the signed notice of the restore like every other.
        SpaceLog::Never { restores, .. } | SpaceLog::At { restores, .. }
            if told.restores > restores =>
        {
            Ok(())
        }
        SpaceLog::Never { next, restores }
            if told.restores == restores && told.next.get() == next.get() =>
        {
            Ok(())
        }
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
