use azlin_proto::raft::{RaftResponse, StoredBytes};
use azlin_registry::sync_rows::Gone;

use super::super::bed::{at, lies_there, object, pack, part, rows_are_back, written_back, ALICE};
use super::*;
use crate::s3d::meta::db::moves::show;
use crate::s3d::meta::db::MetaDb;

const MONDAY: i64 = 1_800_000_000;

fn since_monday() -> Gone {
    Gone::Hidden {
        since: time(MONDAY),
        until: at(1_802_592_000),
    }
}

/// The new storage. Its rows say this about the file.
fn back(file: &Named, gone: Gone) -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    rows_are_back(&db, ALICE, &[(file, gone)]);
    db
}

/// Anna deleted a picture on Monday and has 30 days to bring it back. The building burnt down on Friday. RED when the restore leaves the picture
/// out, or shows it to everybody again.
#[test]
fn a_deleted_file_comes_back_deleted_and_can_be_brought_back() {
    let bytes = [7; 100];
    let picture = pack(&bytes);
    let mut db = back(&picture, since_monday());
    let meta = ObjectMeta {
        deleted_at: Some(MONDAY),
        ..object(&picture, bytes.len())
    };
    let said = db.apply_for_test(5, &written_back(ALICE, &picture, meta));
    assert!(
        matches!(said, RaftResponse::Written { version: 5, .. }),
        "{said:?}"
    );
    let there = lies_there(&db, ALICE, &picture).unwrap();
    assert_eq!((there.version, there.deleted_at), (5, Some(MONDAY)));

    let place = super::super::bed::place(ALICE, &picture);
    show(
        &db.conn,
        6,
        place.bucket().as_str(),
        place.key(),
        MONDAY + 9,
    )
    .unwrap();
    let there = lies_there(&db, ALICE, &picture).unwrap();
    assert_eq!((there.version, there.deleted_at), (6, None));
}

/// The copy is older than the last word about the file. RED when the word of the copy counts more than the one of the rows.
#[test]
fn a_file_that_was_erased_after_the_copy_is_not_written_back() {
    let bytes = [8; 100];
    let picture = pack(&bytes);
    for gone in [Gone::Erased { at: at(5) }, Gone::Purged { at: at(5) }] {
        let mut db = back(&picture, gone);
        let entry = written_back(ALICE, &picture, object(&picture, bytes.len()));
        let said = db.apply_for_test(5, &entry);
        assert_eq!(said, RaftResponse::PreconditionFailed, "{gone:?}");
        assert_eq!(lies_there(&db, ALICE, &picture), None);
    }
}

/// Somebody erased a picture, and puts the same one into the folder a year later. That is no restore, and nobody asks the row about the old one.
#[test]
fn a_device_can_send_an_erased_file_again() {
    let bytes = [9; 100];
    let picture = pack(&bytes);
    let db = back(&picture, Gone::Erased { at: at(5) });
    let mut entry = written_back(ALICE, &picture, object(&picture, bytes.len()));
    let (_, quota) = entry.quota_mut().unwrap();
    *quota = QuotaCheck::Enforce(StoredBytes(u64::MAX));
    assert_eq!(comes(&db.conn, &entry).unwrap(), Comes::There);
}

/// The mark is the only word about which bytes these are. Without it an erased file could come back under its name.
#[test]
fn a_file_without_its_mark_does_not_come_back() {
    let bytes = [1; 100];
    let config = part("config", &bytes);
    let db = back(&config, Gone::No);
    let good = object(&config, bytes.len());
    let entry = written_back(ALICE, &config, good.clone());
    assert_eq!(comes(&db.conn, &entry).unwrap(), Comes::There);
    let bad = ObjectMeta {
        etag: "0cc175b9c0f1b6a831c399e269772661".into(),
        ..good
    };
    let entry = written_back(ALICE, &config, bad);
    assert_eq!(comes(&db.conn, &entry).unwrap(), Comes::Not);
}

/// No rows about the files of the old door exist.
#[test]
fn for_a_file_of_the_old_door_the_word_of_the_copy_counts() {
    let db = MetaDb::open_memory().unwrap();
    let all = [
        (None, Comes::There),
        (
            Some(MONDAY),
            Comes::Hidden {
                since: time(MONDAY),
            },
        ),
        (Some(GIVEN_UP), Comes::Not),
    ];
    for (deleted_at, expected) in all {
        let entry = RaftRequest::Put {
            bucket: "photos".into(),
            key: "a.jpg".into(),
            meta: ObjectMeta {
                deleted_at,
                ..ObjectMeta::default()
            },
            if_match: None,
            if_none_match_any: true,
            quota: QuotaCheck::Exempt(ExemptReason::OffsiteRestore),
        };
        assert_eq!(comes(&db.conn, &entry).unwrap(), expected);
    }
}
