//! The latest time on which the servers agreed, as the database of the metadata group keeps it.

use azlin_proto::raft::Sure;
use azlin_registry::dispatch::tick::TickCmd;
use azlin_registry::dispatch::Command;
use azlin_registry::{PageLimit, RegistryRead, StoreError};

use super::*;
use crate::s3d::meta::registry::{order, SqlRegistry};

/// The regular work of a cluster in which nobody has an account: it changes no row, and its entry has a time.
fn entry(at: i64, sure: Sure) -> RaftRequest {
    let mut entry = order::request(&Command::Tick(TickCmd {
        limit: PageLimit::MAX,
    }));
    entry.stamp(at, sure);
    entry
}

/// Example: the paper with Anna's code lets a new device in at 5,000. The clock of the leader jumps there, and the voters do not agree.
///
/// RED when the time of every entry counts (iso/mutants/TIME-EVERY-ENTRY-AGREED.patch).
#[test]
fn an_entry_that_the_servers_do_not_agree_on_moves_no_wait() {
    let mut db = MetaDb::open_memory().unwrap();
    let known = |db: &MetaDb| {
        let for_the_registry = SqlRegistry::new(&db.conn).agreed_time().unwrap();
        assert_eq!(for_the_registry, db.agreed_time().unwrap());
        for_the_registry.as_secs()
    };
    assert_eq!(known(&db), 0, "nobody has agreed on a time yet");
    db.apply_for_test(1, &entry(1_000, Sure::Agreed));
    assert_eq!(known(&db), 1_000);
    db.apply_for_test(2, &entry(5_000, Sure::NotAgreed));
    assert_eq!(known(&db), 1_000);
    assert_eq!(
        db.leader_time().unwrap(),
        5_000,
        "the next leader still writes no earlier time than the log has"
    );
    // an entry with an earlier time comes late, and the time does not go back
    db.apply_for_test(3, &entry(900, Sure::Agreed));
    assert_eq!(known(&db), 1_000);
    let under_its_id = RaftRequest::Proposed {
        id: [7; 16],
        from: 1,
        at: 1_100,
        inner: Box::new(entry(1_100, Sure::Agreed)),
    };
    db.apply_for_test(4, &under_its_id);
    assert_eq!(known(&db), 1_100);
}

#[test]
fn a_damaged_time_is_an_error_and_ends_no_wait() {
    let db = MetaDb::open_memory().unwrap();
    for damaged in [&[1_u8, 2, 3][..], &(-1_i64).to_be_bytes()[..]] {
        db.conn
            .execute(
                "insert or replace into sm_meta(key, value) values(?1, ?2)",
                params![AGREED_TIME, damaged],
            )
            .unwrap();
        assert!(matches!(db.agreed_time(), Err(MetaError::Encoding(_))));
        let registry = SqlRegistry::new(&db.conn);
        assert_eq!(registry.agreed_time(), Err(StoreError::Corrupt("sm_meta")));
    }
}
