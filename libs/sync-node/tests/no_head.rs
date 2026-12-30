//! A space without a head, and a restore that only the server speaks of.
//!
//! Implements planning/architecture.md section 5.13 (a head never goes backwards) and section 6.10
//! V3 (a restore is healed from when it is announced, and refused when it is not).

mod common;

use azlin_chain::{
    verify_record, LogEnd, RestoreNotice, RestoreRow, RestoreRows, StrictTrust, VerifiedRestore,
};
use azlin_sync_node::{judge, judge_none, NoHead, Seen, Served, Standing};
use common::*;

/// The space under test.
const S: u8 = 1;

/// A device that has seen version 5 of the head and accepted one restore.
fn knows_a_head() -> Seen {
    Seen {
        version: Some(version(5)),
        restore_epoch: epoch(1),
    }
}

/// The signed restore with this number, from a copy in which the space `of` had no entry yet.
fn set_back_to_nothing(number: u64, of: u8) -> VerifiedRestore {
    let rows = RestoreRows::new([RestoreRow::Log {
        space: space(of),
        end: LogEnd::Empty,
        before: epoch(0),
    }])
    .unwrap();
    let notice = map_signed(RestoreNotice {
        record: rows.record(epoch(number), at(500)).unwrap(),
        rows: rows.show(|_| true).unwrap(),
    });
    verify_record(&notice, &StrictTrust::new(&FakeRestoreVerifier)).unwrap()
}

#[test]
fn no_head_where_there_was_one_is_vanished_and_not_new() {
    assert_eq!(
        judge_none(&knows_a_head(), epoch(1), None, space(S)),
        NoHead::Vanished
    );
    let new = Seen::fresh(None, space(S));
    assert_eq!(
        judge_none(&new, epoch(0), None, space(S)),
        NoHead::NeverSeen
    );
}

#[test]
fn only_an_announced_restore_of_this_space_explains_that_the_head_is_gone() {
    let seen = knows_a_head();
    let said = |restores, notice: &VerifiedRestore| {
        judge_none(&seen, epoch(restores), Some(notice), space(S))
    };
    let of_this = set_back_to_nothing(2, S);
    assert_eq!(said(2, &of_this), NoHead::Restored { epoch: epoch(2) });
    // An answer from before the restore, and one that speaks of a restore after it.
    assert_eq!(said(1, &of_this), NoHead::Rollback);
    assert_eq!(said(3, &of_this), NoHead::UnannouncedEpoch);

    let of_another = set_back_to_nothing(2, 2);
    assert_eq!(said(1, &of_another), NoHead::Vanished);
    assert_eq!(said(2, &of_another), NoHead::UnannouncedEpoch);
    // The copy had an entry of this space, so there has to be a head.
    let to_an_entry = verified(2, 500, &[S]);
    assert_eq!(said(2, &to_an_entry), NoHead::Vanished);
    // The device has accepted this restore already, and the head is gone since then.
    let old = set_back_to_nothing(1, S);
    assert_eq!(said(1, &old), NoHead::Vanished);
}

#[test]
fn a_restore_without_an_announcement_does_not_explain_a_missing_head() {
    let seen = knows_a_head();
    let said = |seen: &Seen, restores| judge_none(seen, epoch(restores), None, space(S));
    assert_eq!(said(&seen, 2), NoHead::UnannouncedEpoch);
    assert_eq!(said(&seen, 0), NoHead::Rollback);
    // It is the same for a device that sees the space for the first time.
    let new = Seen::fresh(None, space(S));
    assert_eq!(said(&new, 1), NoHead::UnannouncedEpoch);
}

#[test]
fn a_higher_epoch_without_an_announcement_is_refused_at_the_first_look() {
    let new = Seen::fresh(None, space(S));
    let served = Served {
        version: version(3),
        restore_epoch: epoch(7),
        value_hash: hash_of_fill(7),
    };
    let standing = judge(&new, &served, None, None, space(S));
    assert_eq!(standing, Standing::UnannouncedEpoch);
    assert_eq!(
        new.after(&standing, &served),
        new,
        "a refusal changes nothing"
    );
    // With the announcement it is a restore.
    let notice = verified(7, 500, &[S]);
    assert_eq!(
        judge(&new, &served, None, Some(&notice), space(S)),
        Standing::Restored { epoch: epoch(7) }
    );
}
