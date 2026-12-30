//! The same changes in SQLite and in memory: both answer the same.

use azlin_content::{PackId, PackName};
use azlin_proto::raft::{ChunkRef, ObjectMeta};
use azlin_proto::units::ByteSize;
use azlin_regbase::{LogIndex, Named, ObjectName, RecordNumber, RecordPlace, SpaceId};
use azlin_registry::sync_rows::{
    ByHead, Gone, LogEndRow, ObjectRow, RecordRow, SyncFact, SyncPart,
};
use azlin_registry::{Change, MemRegistry, RegistryRead, RegistryStore};
use azlin_seams::Hash48;
use azlin_sync_node::WhichLog;

use super::super::super::db::{insert_object, MetaDb};
use super::super::SCHEMA;
use crate::s3d::native::mark::Holds;
use super::*;

const LOWEST: AccountId = AccountId::from_bytes([0; 16]);
const HIGHEST: AccountId = AccountId::from_bytes([0xff; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([4; 16]);

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(1_800_000_000 + seconds)
}

fn pack(id: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([id; 16]),
    }
}

fn object(account: AccountId, id: u8) -> ObjectAt {
    ObjectAt {
        account,
        space: SPACE,
        name: pack(id),
    }
}

fn place_of(number: u64) -> RecordPlace {
    RecordPlace {
        number: RecordNumber::new(number).unwrap(),
        running: Hash48::from_bytes([7; 48]),
    }
}

fn records(account: AccountId, numbers: std::ops::RangeInclusive<u64>) -> Vec<Change> {
    numbers
        .map(|number| {
            Change::PutSyncRow(SyncRow {
                account,
                fact: SyncFact::Record(
                    SPACE,
                    RecordRow {
                        log: WhichLog::Orders,
                        place: place_of(number),
                        time: at(number),
                        record: vec![1; 40],
                    },
                ),
            })
        })
        .collect()
}

fn hidden(account: AccountId, id: u8, until: u64) -> Change {
    let row = ObjectRow {
        by_head: ByHead::Never,
        gone: Gone::Hidden {
            since: at(0),
            until: at(until),
        },
        ..ObjectRow::new(Named {
            name: pack(id),
            hash: PackName::from_bytes([id; 32]),
        })
    };
    Change::PutSyncRow(SyncRow {
        account,
        fact: SyncFact::Object(SPACE, row),
    })
}

fn database() -> MetaDb {
    let db = MetaDb::open_memory().unwrap();
    db.conn.execute_batch(SCHEMA).unwrap();
    db
}

fn answers_are_the_same(sql: &SqlRegistry<'_>, mem: &MemRegistry) {
    let limit = |most| PageLimit::new(most).unwrap();
    for account in [LOWEST, HIGHEST] {
        let everything = mem
            .sync_rows_page(&account, &SyncRowKey::Account, PageLimit::MAX)
            .unwrap();
        for row in &everything {
            let key = row.key();
            assert_eq!(sql.sync_row(&account, &key), Ok(Some(row.clone())));
            for most in [1, 3] {
                assert_eq!(
                    sql.sync_rows_page(&account, &key, limit(most)),
                    mem.sync_rows_page(&account, &key, limit(most))
                );
            }
        }
        assert_eq!(
            sql.sync_rows_page(&account, &SyncRowKey::Account, PageLimit::MAX),
            Ok(everything)
        );
    }
    for now in [0, 5, 100] {
        assert_eq!(
            sql.sync_due(at(now), PageLimit::MAX),
            mem.sync_due(at(now), PageLimit::MAX)
        );
    }
}

#[test]
fn every_question_about_these_rows_gets_the_answer_of_the_registry_in_memory() {
    let db = database();
    let mut sql = SqlRegistry::new(&db.conn);
    let mut mem = MemRegistry::default();
    let ends = Change::PutSyncRow(SyncRow {
        account: LOWEST,
        fact: SyncFact::LogEnd(
            SPACE,
            LogEndRow {
                log: WhichLog::Orders,
                end: place_of(300),
                time: at(3),
                packed: None,
                gone: None,
            },
        ),
    });
    let mut changes = records(LOWEST, 250..=300);
    changes.extend(records(HIGHEST, 1..=9));
    changes.extend([ends, hidden(LOWEST, 1, 5), hidden(HIGHEST, 2, 4)]);
    sql.commit(&changes).unwrap();
    mem.commit(&changes).unwrap();
    answers_are_the_same(&sql, &mem);

    let gone = [
        Change::DropSyncRow {
            account: LOWEST,
            key: SyncRowKey::Of(SPACE, SyncPart::Object(pack(1))),
        },
        hidden(HIGHEST, 2, 90),
    ];
    sql.commit(&gone).unwrap();
    mem.commit(&gone).unwrap();
    assert_eq!(sql.sync_due(at(5), PageLimit::MAX), Ok(Vec::new()));
    answers_are_the_same(&sql, &mem);
}

/// A pack of 100 bytes, as its commit writes it.
fn put_pack(db: &MetaDb, id: u8, created: i64) {
    let lies = place(&object(LOWEST, id));
    let mark = Mark {
        holds: Holds::Files,
        hash: PackName::from_bytes([id; 32]),
    };
    let object = ObjectMeta {
        version: 1,
        size: ByteSize::new(100),
        etag: mark.to_string(),
        content_type: None,
        user_meta: Vec::new(),
        created_at: created,
        chunks: vec![ChunkRef::placed([9; 16], 100, [1; 32], 1)],
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
        deleted_at: None,
    };
    insert_object(&db.conn, 1, lies.bucket().as_str(), lies.key(), &object).unwrap();
}

#[test]
fn an_object_is_hidden_and_comes_back_and_goes() {
    let db = database();
    put_pack(&db, 1, 1_700_000_000);
    let mut sql = SqlRegistry::new(&db.conn);
    let here = object(LOWEST, 1);
    let there = sql.object(&here).unwrap().unwrap();
    assert_eq!(there.hash, PackName::from_bytes([1; 32]));
    assert_eq!(there.length, ByteCount::new(100));
    assert_eq!(there.seen, ObjectSeen::There);
    // the same pack in another account is another object
    assert_eq!(sql.object(&object(HIGHEST, 1)), Ok(None));
    assert_eq!(sql.object(&object(LOWEST, 2)), Ok(None));

    let moves = [
        ObjectMove::Hide { since: at(1) },
        ObjectMove::Show {
            entry: LogIndex::new(7),
            time: at(2),
        },
        ObjectMove::Hide { since: at(3) },
        ObjectMove::Purge,
    ];
    let mut was = Some(there);
    for to in moves {
        let change = ObjectChange {
            at: here.clone(),
            was: was.unwrap(),
            to,
        };
        sql.commit(&[Change::ChangeObject(change.clone())]).unwrap();
        was = change.after();
        assert_eq!(sql.object(&here), Ok(was));
    }
    assert_eq!(was, None);
}

/// The order looked at the object as it was a moment ago. Another pack has its name by now, and that one stays.
#[test]
fn an_object_that_is_another_one_by_now_stays_as_it_is() {
    let db = database();
    put_pack(&db, 1, 1_700_000_000);
    let mut sql = SqlRegistry::new(&db.conn);
    let here = object(LOWEST, 1);
    let there = sql.object(&here).unwrap().unwrap();
    let change = ObjectChange {
        at: here.clone(),
        was: ObjectFact {
            hash: PackName::from_bytes([2; 32]),
            ..there
        },
        to: ObjectMove::Hide { since: at(1) },
    };
    let row = hidden(LOWEST, 1, 5);
    let answer = sql.commit(&[row, Change::ChangeObject(change)]);
    assert_eq!(answer, Err(OTHER_OBJECT));
    assert_eq!(sql.object(&here), Ok(Some(there)));
    // the row beside it is not there either
    let key = SyncRowKey::Of(SPACE, SyncPart::Object(pack(1)));
    assert_eq!(sql.sync_row(&LOWEST, &key), Ok(None));
}
