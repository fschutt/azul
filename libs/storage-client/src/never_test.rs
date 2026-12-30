use std::num::NonZeroU64;

use azlin_chain::{DocumentRefusal, LastEntry, Signed, SpaceHead, SpaceLog, HEAD_AGE_MOST};
use azlin_regbase::Place;
use azlin_seams::{hash48, AccountId, ChainSeq, RestoreEpoch, SpaceId, Span, Stamp, VerifyError};
use azlin_space_log::EntryNumber;

use super::{counts, Measure, NoWord, Nothing};
use crate::group::{
    tests::{Group, GROUP, NOW},
    GroupKey, NoGroupKey,
};

const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([2; 16]);

/// A new space, as a server tells of it.
const NEW: Nothing = nothing(EntryNumber::FIRST, 0);

const fn nothing(next: EntryNumber, restores: u64) -> Nothing {
    Nothing {
        next,
        restores: RestoreEpoch::new(restores),
    }
}

fn never(next: u64, restores: u64) -> SpaceLog {
    SpaceLog::Never {
        next: NonZeroU64::new(next).unwrap(),
        restores: RestoreEpoch::new(restores),
    }
}

fn at(number: u64, restores: u64) -> SpaceLog {
    SpaceLog::At {
        entry: LastEntry {
            number: NonZeroU64::new(number).unwrap(),
            hash: hash48("azlin-test-v1", &[b"entry"]),
        },
        restores: RestoreEpoch::new(restores),
    }
}

fn head(log: SpaceLog, signed: Stamp) -> SpaceHead {
    SpaceHead {
        account: ACCOUNT,
        space: SPACE,
        place: Place {
            seq: ChainSeq::new(3),
            hash: hash48("azlin-test-v1", &[b"list"]),
            restores: RestoreEpoch::new(0),
        },
        log,
        signed,
    }
}

fn weigh(
    told: &Nothing,
    signed: Option<&Signed<SpaceHead>>,
    key: Result<&GroupKey, NoGroupKey>,
    now: Option<Stamp>,
) -> Result<(), NoWord> {
    let by = Measure {
        account: ACCOUNT,
        space: SPACE,
        key,
        now,
    };
    counts(told, signed, &by)
}

/// A new laptop begins with an empty folder only when the metadata group says the same as the server, and has said it just now.
#[test]
fn never_counts_only_with_a_fresh_signed_head_that_says_it_too() {
    let group = Group::new(GROUP, 3);
    let key = group.key();
    let weigh = |told: &Nothing, head| weigh(told, Some(&group.sign(head)), Ok(&key), Some(NOW));
    assert_eq!(weigh(&NEW, head(never(1, 0), NOW)), Ok(()));
    let oldest = NOW.checked_sub(HEAD_AGE_MOST).unwrap();
    assert_eq!(weigh(&NEW, head(never(1, 0), oldest)), Ok(()));
    // An hour ago it had none. Since then somebody has put files there.
    let by = Span::hours(1);
    let old = head(never(1, 0), NOW.checked_sub(by).unwrap());
    assert_eq!(weigh(&NEW, old), Err(NoWord::TooOld { by }));
    // The server hides entry 40.
    let number = EntryNumber::new(40).unwrap();
    let there = Err(NoWord::ThereIsOne { number });
    assert_eq!(weigh(&NEW, head(at(40, 0), NOW)), there);
    // The head of another space, and of another account.
    let other = Err(NoWord::Refused(DocumentRefusal::OtherList));
    let space = SpaceHead {
        space: SpaceId::from_bytes([9; 16]),
        ..head(never(1, 0), NOW)
    };
    assert_eq!(weigh(&NEW, space), other);
    let account = SpaceHead {
        account: AccountId::from_bytes([9; 16]),
        ..head(never(1, 0), NOW)
    };
    assert_eq!(weigh(&NEW, account), other);
}

/// A space was set back to a copy from before its first entry, after it had 40 entries. The next one is 41.
#[test]
fn a_space_that_was_set_back_to_nothing_counts_on() {
    let group = Group::new(GROUP, 3);
    let key = group.key();
    let weigh = |told: &Nothing, log| {
        let signed = group.sign(head(log, NOW));
        weigh(told, Some(&signed), Ok(&key), Some(NOW))
    };
    let next = EntryNumber::new(41).unwrap();
    let after = nothing(next, 1);
    assert_eq!(weigh(&after, never(41, 1)), Ok(()));
    // The group signed a minute ago, before the restore. The look asks for the notice of restore 1.
    assert_eq!(weigh(&after, at(40, 0)), Ok(()));
    // The server gives numbers a second time.
    assert_eq!(
        weigh(&nothing(EntryNumber::FIRST, 1), never(41, 1)),
        Err(NoWord::Contradicts)
    );
    // It keeps the restore to itself.
    assert_eq!(weigh(&NEW, never(41, 1)), Err(NoWord::Contradicts));
}

/// Without a signature that this device can check it does not know, and it does not blame the server.
#[test]
fn what_cannot_be_checked_is_not_known() {
    let group = Group::new(GROUP, 3);
    let key = group.key();
    let signed = group.sign(head(never(1, 0), NOW));
    let signed = Some(&signed);
    assert_eq!(
        weigh(&NEW, None, Ok(&key), Some(NOW)),
        Err(NoWord::NotSigned)
    );
    let no_map = NoGroupKey::NoMap;
    assert_eq!(
        weigh(&NEW, signed, Err(no_map), Some(NOW)),
        Err(NoWord::NoKey(no_map))
    );
    assert_eq!(weigh(&NEW, signed, Ok(&key), None), Err(NoWord::NoTime));
    let next = Group::new(GROUP, 4);
    assert_eq!(
        weigh(&NEW, signed, Ok(&next.key()), Some(NOW)),
        Err(NoWord::OtherKey)
    );
    let mut changed = group.sign(head(at(40, 0), NOW));
    changed.says.log = never(1, 0);
    let bad = Err(NoWord::Refused(DocumentRefusal::BadSignature(
        VerifyError::BadSignature,
    )));
    assert_eq!(weigh(&NEW, Some(&changed), Ok(&key), Some(NOW)), bad);
}
