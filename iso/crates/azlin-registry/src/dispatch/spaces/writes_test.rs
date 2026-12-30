//! The rows that follow from a change of a member list.

use std::num::NonZeroU32;

use azlin_regbase::AccountId;
use azlin_requests::Counted;
use azlin_seams::ByteCount;
use azlin_spaces::{FileRequest, HistoryMode, SpaceOp};

use super::super::bed::*;
use super::super::Refused;
use crate::share_rows::{RequestNow, RequestPart, ShareFact, ShareRowKey, ShareRowOf};
use crate::store::{Change, RegistryRead};

fn inbox(most: u32) -> SpaceOp {
    SpaceOp::RequestSet(FileRequest {
        request: INBOX,
        key: seal_public(DAVE),
        writer: None,
        expires: None,
        most_files: NonZeroU32::new(most).expect("more than none"),
        most_bytes: FileRequest::START_SIZE,
    })
}

/// The request as the node looks it up when somebody sends a file.
fn now(bed: &Bed) -> RequestNow {
    let key = ShareRowKey::Request(INBOX, RequestPart::Now);
    let row = bed.reg.share_row(&account(), &key);
    match row.expect("a registry that answers").map(|row| row.fact) {
        Some(ShareFact::Request(now)) => now,
        other => panic!("{other:?}"),
    }
}

/// Alice opens a request for a scan station and gives it more room later. What came in before counts on, else each change would give it all of its room once
/// more.
#[test]
fn a_file_request_has_its_row_and_counts_on() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.does(ALICE, inbox(50), Vec::new());
    let first = now(&bed);
    assert_eq!((first.space, first.counted), (SPACE, Counted::default()));
    assert_eq!(first.row.request.most_files.get(), 50);

    let counted = Counted {
        files: 40,
        bytes: ByteCount::new(4_000),
    };
    let account = account();
    let fact = ShareFact::Request(RequestNow { counted, ..first });
    bed.commits(&[Change::PutShareRow(ShareRowOf { account, fact })]);
    bed.does(ALICE, inbox(80), Vec::new());
    let more = now(&bed);
    assert_eq!(more.row.request.most_files.get(), 80);
    assert_eq!(more.counted, counted);

    bed.does(ALICE, SpaceOp::RequestEnd { request: INBOX }, Vec::new());
    let over = now(&bed);
    assert!(over.row.ended_at.is_some());
    assert_eq!(over.counted, counted);
}

/// The address of a request stands in mails, and Mallory reads it there. If she could make a request with the same number, the next scans would come to her.
#[test]
fn nobody_makes_a_file_request_with_the_number_of_another_one() {
    let mut bed = Bed::new(HistoryMode::Full);
    let fact = {
        let mut theirs = Bed::new(HistoryMode::Full);
        theirs.does(ALICE, inbox(50), Vec::new());
        ShareFact::Request(now(&theirs))
    };
    let account = AccountId::from_bytes([0x99; 16]);
    bed.commits(&[Change::PutShareRow(ShareRowOf { account, fact })]);
    let refused = bed.is_refused(ALICE, inbox(50), Vec::new());
    assert_eq!(refused, Refused::NumberTaken);
}
