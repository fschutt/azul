//! Which entries wait for a certain time.

use azlin_proto::raft::{QuotaCheck, StoredBytes, Sure};
use azlin_regbase::{AccountId, KeyEpoch};
use azlin_registry::dispatch::tick::TickCmd;
use azlin_registry::erase::EraseCmd;
use azlin_registry::keys::KeyCmd;
use azlin_registry::store::PageLimit;

use super::super::testing::{tick, DAY, NOON};
use super::*;
use crate::s3d::meta::registry::order;
use crate::s3d::raft::tests::put;

fn up_to(kind: MassKind, date: i64) -> Deletes {
    Deletes::ByTime {
        kind,
        up_to: LeaderTime::from_secs(u64::try_from(date).unwrap()),
    }
}

/// `request` as it stands in the log of a group: under the number of its question.
fn numbered(request: RaftRequest) -> RaftRequest {
    RaftRequest::Proposed {
        id: [1; 16],
        from: 1,
        at: NOON,
        inner: Box::new(request),
    }
}

/// An order of the leader himself, with the time that he wrote into it.
fn at_noon(order: &Command) -> RaftRequest {
    let mut request = order::request(order);
    request.stamp(NOON, Sure::Agreed);
    request
}

fn retention_page() -> RaftRequest {
    RaftRequest::RetentionPage {
        at: NOON,
        uploads_before: 0,
        cold_before: 0,
        purge: Vec::new(),
        limit: 10,
    }
}

/// RED when one of them is logged without a look at the clocks (iso/mutants/TIME-PAGES-PASS.patch lets the pages through).
#[test]
fn what_goes_by_time_waits_for_it() {
    let bucket = || "b".to_string();
    let regular_work = at_noon(&Command::Tick(TickCmd {
        limit: PageLimit::MAX,
    }));
    let account_goes = at_noon(&Command::Erase(EraseCmd::GoOn {
        account: AccountId::from_bytes([0xa0; 16]),
    }));
    for (request, kind) in [
        (tick(NOON), MassKind::Purge),
        (retention_page(), MassKind::Purge),
        (
            RaftRequest::BucketPurge {
                bucket: bucket(),
                at: NOON,
            },
            MassKind::Purge,
        ),
        (
            RaftRequest::PurgeBucketPage {
                bucket: bucket(),
                at: NOON,
                limit: 10,
            },
            MassKind::Purge,
        ),
        (
            RaftRequest::GcDone { before: NOON },
            MassKind::LongDeleteQueue,
        ),
        (regular_work, MassKind::Purge),
        // the leader has a permit of this kind already, so nobody is asked a second time
        (account_goes, MassKind::AccountErase),
    ] {
        assert_eq!(deletes(&request), up_to(kind, NOON), "{request:?}");
        let batch = RaftRequest::Batch {
            requests: vec![put("k", 0), request.clone()],
        };
        assert_eq!(deletes(&batch), up_to(kind, NOON), "{batch:?}");
        let numbered = numbered(request);
        assert_eq!(deletes(&numbered), up_to(kind, NOON), "{numbered:?}");
    }
}

/// The window of one bucket ends tomorrow, although the entry is stamped today. RED when only the stamp is looked at.
#[test]
fn the_latest_date_of_an_entry_counts() {
    let request = RaftRequest::Retention {
        at: NOON,
        uploads_before: NOON - 7 * DAY,
        cold_before: NOON - 30 * DAY,
        purge: vec![("a".into(), NOON - 30 * DAY), ("b".into(), NOON + DAY)],
    };
    assert_eq!(deletes(&request), up_to(MassKind::Purge, NOON + DAY));
}

/// What people do goes on while the time is not certain, and so does what keeps the files whole. RED when a delete of one file waits: it can
/// be restored for thirty days, so no clock can make it too early.
#[test]
fn everything_else_goes_on() {
    // the keys of the group go on: only an order of the regular work ends something because its day has come
    let key = order::request(&Command::GroupKey(KeyCmd::Retire {
        epoch: KeyEpoch::new(1),
    }));
    for request in [
        put("k", 0),
        RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: NOON,
            if_match: None,
        },
        RaftRequest::SessionOpen {
            bucket: "b".into(),
            session: [1; 16],
            nonce: [1; 32],
            reserved: 1,
            chunk_limit: 1,
            ttl_secs: 60,
            at: NOON,
            quota: QuotaCheck::Enforce(StoredBytes(1)),
            replaces: None,
        },
        RaftRequest::PieceMissing {
            chunk_id: [1; 16],
            slot: 1,
            k: 4,
        },
        RaftRequest::Noop,
        key,
    ] {
        assert_eq!(deletes(&request), Deletes::NotByTime, "{request:?}");
        let numbered = numbered(request);
        assert_eq!(deletes(&numbered), Deletes::NotByTime, "{numbered:?}");
    }
}
