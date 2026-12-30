//! The leader gives somebody the row of an object by the rights that stand beside it.

use azlin_chain::{RestoreSig, RestoreSigner};
use azlin_content::PackId;
use azlin_proto::contract4::native::Right;
use azlin_proto::raft::RaftRequest;
use azlin_regbase::{AccountId, LogIndex, MemberId, MetaGroupId, SpaceId};
use azlin_registry::check::{About, Asker};
use azlin_registry::restore::Plan;
use azlin_registry::sync_rows::{FilesBack, RestoreRow, SyncFact, SyncRow, SyncRowKey, CLUSTER};
use azlin_registry::{ApplyCtx, Change, MemRegistry, RegistryRead, RegistryStore, Sure};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_wire::ids::ObjectName;

use super::super::bed_tests::{opened_by, put, take_out, Opened, DEVICE, NOW, TEN_MINUTES};
use super::super::SqlRegistry;
use super::*;

const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);
const PHOTOS: SpaceId = SpaceId::from_bytes([3; 16]);

/// Where a file of Anna lies.
fn file(anna: &Opened, number: u8) -> Place {
    let id = PackId::from_bytes([number; 16]);
    let name = ObjectName::Pack { id };
    Place::object(&anna.owner.who.account, &PHOTOS, &name)
}

/// Somebody writes something there, and nobody asks who he is.
fn writes(db: &MetaDb, index: u64, place: &Place, at: u64) {
    let mut request = put(place.key(), at);
    if let RaftRequest::Put { bucket, .. } = &mut request {
        *bucket = place.bucket().as_str().to_string();
    }
    let tx = db.conn.unchecked_transaction().unwrap();
    MetaDb::apply_logged(&tx, index, Some(1), &request, &db.checker).unwrap();
    tx.commit().unwrap();
}

/// The leader. He has the rows of `anna`, and her first file.
fn leader(anna: &Opened) -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    SqlRegistry::new(&db.conn).commit(&anna.rows).unwrap();
    writes(&db, 1, &file(anna, 1), NOW);
    db
}

/// What the leader says to Anna's laptop `at` this time.
fn asks(db: &MetaDb, anna: &Opened, place: &Place, at: u64) -> Result<RowSays, MetaError> {
    let whether = Whether {
        asker: Asker::Known(Box::new(anna.owner.clone())),
        right: Right::Own,
        about: About::Account,
    };
    let (bucket, key) = (place.bucket().as_str(), place.key());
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
    let said = asks(&db, &anna, &file(&anna, 1), NOW + 1).unwrap();
    assert!(matches!(said, RowSays::There(_)), "{said:?}");
    let said = asks(&db, &anna, &file(&anna, 2), NOW + 1).unwrap();
    assert_eq!(said, RowSays::NotThere);

    let at = LeaderTime::from_secs(NOW + 2);
    let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(2), at, Sure::Agreed);
    take_out(&db.conn, &ctx, DEVICE);
    for number in [1, 2] {
        let said = asks(&db, &anna, &file(&anna, number), NOW + 3).unwrap();
        assert_eq!(said, RowSays::RightGone, "{number}");
    }
}

/// Her credential is good until ten past, and the group has heard a later time. RED when a leader whose clock is slow goes by his clock.
#[test]
fn a_slow_clock_gives_no_right_back() {
    let anna = opened_by(ANNA);
    let db = leader(&anna);
    let late = asks(&db, &anna, &file(&anna, 1), NOW + TEN_MINUTES).unwrap();
    assert_eq!(late, RowSays::RightGone);
    writes(&db, 2, &file(&anna, 2), NOW + TEN_MINUTES);
    let slow = asks(&db, &anna, &file(&anna, 1), NOW + 1).unwrap();
    assert_eq!(slow, RowSays::RightGone);
}

/// RED when a right about one account opens a file of another one, and when a question that cannot be answered counts as "there is no such file".
#[test]
fn a_right_opens_no_file_of_another_account() {
    let anna = opened_by(ANNA);
    let db = leader(&anna);
    let name = ObjectName::Pack {
        id: PackId::from_bytes([1; 16]),
    };
    let of_bob = Place::object(&AccountId::from_bytes([0xb; 16]), &PHOTOS, &name);
    writes(&db, 2, &of_bob, NOW);
    let said = asks(&db, &anna, &of_bob, NOW + 1);
    assert!(matches!(said, Err(MetaError::Unread(_))), "{said:?}");
    db.conn.execute_batch("drop table reg_device").unwrap();
    let said = asks(&db, &anna, &file(&anna, 2), NOW + 1);
    assert!(said.is_err(), "{said:?}");
}

/// The storage was lost. Its rows are back, and its files come one by one. RED when the leader says of a file that comes in an hour that it is not
/// there.
#[test]
fn a_file_that_is_still_on_its_way_is_not_called_gone() {
    let anna = opened_by(ANNA);
    let db = leader(&anna);
    let number = RestoreEpoch::new(NOW);
    let mut copy = MemRegistry::new();
    copy.commit(&anna.rows).unwrap();
    let plan = Plan::read(&copy, number, LeaderTime::from_secs(NOW)).unwrap();
    let signed = RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::ZERO,
        sig: vec![1; 48],
    };
    plan.write(&mut copy, vec![signed]).unwrap();
    let record = copy.sync_row(&CLUSTER, &SyncRowKey::Signed(number));
    let record = record.unwrap().unwrap();
    let account = anna.owner.who.account;
    let says = |files, asked| {
        let row = RestoreRow {
            number,
            document: Vec::new(),
            head: None,
            files,
        };
        let fact = SyncFact::Restore(PHOTOS, row);
        let rows = [
            Change::PutSyncRow(record.clone()),
            Change::PutSyncRow(SyncRow { account, fact }),
        ];
        SqlRegistry::new(&db.conn).commit(&rows).unwrap();
        asks(&db, &anna, &file(&anna, asked), NOW + 1).unwrap()
    };
    assert_eq!(says(FilesBack::OnTheWay, 2), RowSays::StillComing);
    let here = says(FilesBack::OnTheWay, 1);
    assert!(matches!(here, RowSays::There(_)), "{here:?}");
    assert_eq!(says(FilesBack::All, 2), RowSays::NotThere);
}
