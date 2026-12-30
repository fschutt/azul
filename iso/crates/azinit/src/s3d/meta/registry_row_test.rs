//! The leader gives somebody the row of an object by the rights that stand beside it.

use azlin_proto::contract4::native::Right;
use azlin_proto::raft::RaftRequest;
use azlin_regbase::{LogIndex, MemberId, MetaGroupId};
use azlin_registry::check::{About, Asker};
use azlin_registry::{ApplyCtx, RegistryStore, Sure};

use super::super::bed_tests::{opened_by, put, take_out, Opened, DEVICE, NOW, TEN_MINUTES};
use super::super::SqlRegistry;
use super::*;

const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);

/// The leader. He has the rows of `anna`, and her file.
fn leader(anna: &Opened) -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    SqlRegistry::new(&db.conn).commit(&anna.rows).unwrap();
    let mut photo = put("photo", NOW);
    if let RaftRequest::Put { bucket, .. } = &mut photo {
        *bucket = bucket_of(anna);
    }
    let tx = db.conn.unchecked_transaction().unwrap();
    MetaDb::apply_logged(&tx, 1, Some(1), &photo, &db.checker).unwrap();
    tx.commit().unwrap();
    db
}

fn bucket_of(anna: &Opened) -> String {
    Bucket::of(&anna.owner.who.account).as_str().to_string()
}

/// What the leader says to Anna's laptop, `at` this time.
fn asks(
    db: &MetaDb,
    anna: &Opened,
    bucket: &str,
    key: &str,
    at: u64,
) -> Result<RowSays, MetaError> {
    let whether = Whether {
        asker: Asker::Known(Box::new(anna.owner.clone())),
        right: Right::Own,
        about: About::Account,
    };
    let state = db.conn.unchecked_transaction().unwrap();
    let said = in_the_state(db, &whether, bucket, key, LeaderTime::from_secs(at));
    state.commit().unwrap();
    said
}

/// Anna takes her stolen laptop out. The server that the laptop talks to has not heard of it and asks the leader for a file. RED when the
/// leader gives out the row because the other server has let the question in.
#[test]
fn whoever_was_taken_out_gets_no_row_from_the_leader() {
    let anna = opened_by(ANNA);
    let db = leader(&anna);
    let hers = bucket_of(&anna);
    let said = asks(&db, &anna, &hers, "photo", NOW + 1).unwrap();
    assert!(matches!(said, RowSays::There(_)), "{said:?}");
    let said = asks(&db, &anna, &hers, "another", NOW + 1).unwrap();
    assert_eq!(said, RowSays::NotThere);

    let at = LeaderTime::from_secs(NOW + 2);
    let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(2), at, Sure::Agreed);
    take_out(&db.conn, &ctx, DEVICE);
    for key in ["photo", "another"] {
        let said = asks(&db, &anna, &hers, key, NOW + 3).unwrap();
        assert_eq!(said, RowSays::RightGone, "{key}");
    }
}

/// Her credential is good until ten past, and the group has heard a later time. RED when a leader whose clock is slow goes by his clock.
#[test]
fn a_slow_clock_gives_no_right_back() {
    let anna = opened_by(ANNA);
    let db = leader(&anna);
    let hers = bucket_of(&anna);
    let late = asks(&db, &anna, &hers, "photo", NOW + TEN_MINUTES).unwrap();
    assert_eq!(late, RowSays::RightGone);

    let tx = db.conn.unchecked_transaction().unwrap();
    let later = put("later", NOW + TEN_MINUTES);
    MetaDb::apply_logged(&tx, 2, Some(1), &later, &db.checker).unwrap();
    tx.commit().unwrap();
    let slow = asks(&db, &anna, &hers, "photo", NOW + 1).unwrap();
    assert_eq!(slow, RowSays::RightGone);
}

/// RED when a right about one account opens a file of another one, and when a question that cannot be answered counts as "there is no such file".
#[test]
fn a_right_opens_no_file_of_another_account() {
    let anna = opened_by(ANNA);
    let db = leader(&anna);
    let said = asks(&db, &anna, "b", "photo", NOW + 1);
    assert!(matches!(said, Err(MetaError::Unread(_))), "{said:?}");
    db.conn.execute_batch("drop table reg_device").unwrap();
    let said = asks(&db, &anna, &bucket_of(&anna), "photo", NOW + 1);
    assert!(said.is_err(), "{said:?}");
}
