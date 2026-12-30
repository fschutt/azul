//! A server that leads its group, with clocks and time servers of the test: what it deletes, and when it waits.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_proto::time_doc::{ClockDoubt, ClockState, Deletions};
use azlin_timeguard::Sure;
use openraft::BasicNode;

use super::stamps::in_an_entry;
use super::testing::{keeper, tick, wait_until_certain, Speaks, World, DAY, FAR_AHEAD};
use super::{ClockWord, TimeKeeper};
use crate::s3d::meta::{LogStore, StateMachine};
use crate::s3d::raft::tests::{put, test_net};
use crate::s3d::raft::{ProposeError, RaftNode};

/// Server 1, which leads a group of its own, over what is in `dir`.
async fn leads(dir: &Path, time: Arc<TimeKeeper>) -> Arc<RaftNode> {
    crate::util::install_crypto_provider();
    let log = LogStore::open(&dir.join("raft.db")).unwrap();
    let sm = StateMachine::open(&dir.join("meta.db"), &dir.join("snapshots")).unwrap();
    let config = RaftNode::config(true);
    let node = RaftNode::start_with(1, config, test_net(), log, sm, time)
        .await
        .unwrap();
    if !node.is_initialized().await.unwrap() {
        let alone = BTreeMap::from([(1, BasicNode::new("127.0.0.1:1"))]);
        node.initialize(alone).await.unwrap();
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !node.is_leader().await {
        assert!(tokio::time::Instant::now() < deadline, "no leader");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    node
}

/// Uploads the file `k`, which its owner deletes at `at`.
async fn deleted_at(node: &RaftNode, at: i64) {
    let written = node.propose_to_log(put("k", 0)).await;
    assert!(
        matches!(written, Ok(RaftResponse::Written { .. })),
        "{written:?}"
    );
    let delete = RaftRequest::Delete {
        bucket: "b".into(),
        key: "k".into(),
        at,
        if_match: None,
    };
    let deleted = node.propose_to_log(delete).await;
    assert!(
        matches!(deleted, Ok(RaftResponse::Deleted { existed: true })),
        "{deleted:?}"
    );
}

/// Whether the deleted file can still be restored.
fn can_be_restored(node: &RaftNode) -> bool {
    node.sm.lock().object("b", "k", true).unwrap().is_some()
}

/// Why the deletion waits. A test that hears anything else fails.
fn waits(answer: Result<RaftResponse, ProposeError>) -> String {
    match answer {
        Err(ProposeError::NotProposed(why)) if why.contains("the time is not certain") => why,
        other => panic!("the deletion did not wait for the time: {other:?}"),
    }
}

/// How many files a tick ended for good.
fn purged(answer: Result<RaftResponse, ProposeError>) -> u64 {
    match answer {
        Ok(RaftResponse::Purged { objects, .. }) => objects,
        other => panic!("the tick was not logged: {other:?}"),
    }
}

/// A file was deleted a minute ago, and the clock of the server jumps 400 days ahead. By that clock the thirty days are long over. RED when
/// the entry gets into the log without the gate (iso/mutants/TIME-GATE-OPEN.patch): the file is gone for good.
#[tokio::test]
async fn a_server_whose_clock_runs_ahead_deletes_nothing() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let dir = tempfile::tempdir().unwrap();
    let node = leads(dir.path(), keeper(1, &clock)).await;
    node.time().begin(world.clone());
    wait_until_certain(node.time()).await;
    deleted_at(&node, clock.secs() - 60).await;

    clock.set_ahead(FAR_AHEAD);
    let now = clock.secs();
    waits(node.propose_to_log(tick(now)).await);
    let every_other = [
        RaftRequest::BucketPurge {
            bucket: "b".into(),
            at: now,
        },
        RaftRequest::GcDone { before: now },
        RaftRequest::Proposed {
            id: [7; 16],
            from: 1,
            at: now,
            inner: Box::new(tick(now)),
        },
    ];
    for request in every_other {
        waits(node.propose_to_log(request).await);
    }
    assert!(can_be_restored(&node), "a file of today was purged");
    // it says so to the leader, and to whoever reads its status
    assert_eq!(node.time().word(), ClockWord::Wrong);
    let status = node.time().status();
    assert!(
        matches!(
            status.clock,
            ClockState::NotCertain {
                why: ClockDoubt::TooFarOff,
                ..
            }
        ),
        "{status:?}"
    );
    assert!(
        matches!(&status.deletions, Deletions::Waiting { why, .. } if why == "clock-untrusted"),
        "{status:?}"
    );
    // everything else goes on
    let upload = node.propose_to_log(put("another", 0)).await;
    assert!(
        matches!(upload, Ok(RaftResponse::Written { .. })),
        "{upload:?}"
    );

    // somebody sets the clock right: the file has its thirty days, and then it goes
    clock.set_ahead(0);
    assert_eq!(purged(node.propose_to_log(tick(clock.secs())).await), 0);
    assert!(can_be_restored(&node));
    assert_eq!(node.time().status().deletions, Deletions::Allowed);
    world.pass(Duration::from_secs(31 * u64::try_from(DAY).unwrap()));
    assert_eq!(purged(node.propose_to_log(tick(clock.secs())).await), 1);
    assert!(!can_be_restored(&node));
    node.shutdown().await;
}

/// The same with one day, which nobody sees at once: the file was deleted twenty-nine and a half days ago. RED when it goes half a day too
/// early.
#[tokio::test]
async fn a_server_whose_clock_is_a_day_ahead_deletes_nothing() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let dir = tempfile::tempdir().unwrap();
    let node = leads(dir.path(), keeper(1, &clock)).await;
    node.time().begin(world.clone());
    wait_until_certain(node.time()).await;
    deleted_at(&node, clock.secs() - 29 * DAY - DAY / 2).await;

    clock.set_ahead(DAY);
    waits(node.propose_to_log(tick(clock.secs())).await);
    clock.set_ahead(0);
    assert_eq!(purged(node.propose_to_log(tick(clock.secs())).await), 0);
    assert!(can_be_restored(&node));
    world.pass(Duration::from_secs(u64::try_from(DAY).unwrap()));
    assert_eq!(purged(node.propose_to_log(tick(clock.secs())).await), 1);
    node.shutdown().await;
}

/// A server knew the time, purged, and was started again. What it knew is gone with the program. RED when it deletes before it has asked, or
/// when too few answers do (iso/mutants/TIME-KNOWN-AT-START.patch holds the first answers against no earlier ones).
#[tokio::test]
async fn after_a_restart_the_gate_is_closed_until_the_time_is_known() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let dir = tempfile::tempdir().unwrap();
    let node = leads(dir.path(), keeper(1, &clock)).await;
    node.time().begin(world.clone());
    wait_until_certain(node.time()).await;
    deleted_at(&node, clock.secs() - 40 * DAY).await;
    node.shutdown().await;
    drop(node);

    let node = leads(dir.path(), keeper(1, &clock)).await;
    let now = clock.secs();
    waits(node.propose_to_log(tick(now)).await);
    let status = node.time().status();
    assert!(
        matches!(
            status.clock,
            ClockState::NotCertain {
                why: ClockDoubt::NotAsked,
                ..
            }
        ),
        "{status:?}"
    );
    // the way to the time servers is broken: one of three is not enough
    world.servers(&[Speaks::Truth, Speaks::Silent, Speaks::Silent]);
    node.time().begin(world.clone());
    let rounds = world.rounds();
    while world.rounds() == rounds {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let why = waits(node.propose_to_log(tick(now)).await);
    assert!(why.contains("1 operators of signed time answered"), "{why}");
    assert!(
        can_be_restored(&node),
        "it is due, and the time is not known"
    );

    // the way is there again. One round alone has no earlier one to be compared with
    world.servers(&[Speaks::Truth; 3]);
    let why = waits(node.propose_to_log(tick(now)).await);
    assert!(why.contains("the first check"), "{why}");
    assert_eq!(purged(node.propose_to_log(tick(now)).await), 1);
    assert!(!can_be_restored(&node));
    node.shutdown().await;
}

/// The clock of the server was three seconds ahead when it wrote an entry. It is started again, and by then its clock is right. RED when the
/// next entry is earlier than the last one: whoever restores the state of a moment would take the older of two files for the newer one.
#[tokio::test]
async fn after_a_restart_no_entry_is_earlier_than_the_last_one() {
    let world = World::at_noon();
    let clock = world.clock(3);
    let dir = tempfile::tempdir().unwrap();
    let node = leads(dir.path(), keeper(1, &clock)).await;
    node.time().begin(world.clone());
    wait_until_certain(node.time()).await;
    let last = node.stamp().await.unwrap();
    assert_eq!(in_an_entry(last.time), world.secs() + 3);
    let mut entry = put("k", 0);
    entry.stamp(in_an_entry(last.time), last.sure);
    node.propose_to_log(entry).await.unwrap();
    node.shutdown().await;
    drop(node);

    clock.set_ahead(0);
    let node = leads(dir.path(), keeper(1, &clock)).await;
    node.time().begin(world.clone());
    wait_until_certain(node.time()).await;
    let next = node.stamp().await.unwrap();
    assert_eq!((next.time, next.sure), (last.time, Sure::NotAgreed));
    // the time goes on when the clock has caught up with the log
    world.pass(Duration::from_secs(4));
    let next = node.stamp().await.unwrap();
    assert_eq!(in_an_entry(next.time), world.secs());
    assert_eq!(next.sure, Sure::Agreed);
    node.shutdown().await;
}

/// The servers of a cluster say how late it is while one of them is away, and only the leader asks them. A server that does not lead hears
/// who does, and makes no round of questions for it.
#[tokio::test]
async fn a_server_that_does_not_lead_asks_nobody() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let dir = tempfile::tempdir().unwrap();
    let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
    let sm =
        StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
    let config = RaftNode::config(true);
    let node = RaftNode::start_with(1, config, test_net(), log, sm, keeper(1, &clock))
        .await
        .unwrap();
    node.time().begin(world.clone());
    wait_until_certain(node.time()).await;
    let answer = node.propose_to_log(tick(clock.secs())).await;
    assert!(
        matches!(answer, Err(ProposeError::NotLeader(None))),
        "{answer:?}"
    );
    assert_eq!(world.rounds(), 1, "the one of its start");
    assert_eq!(node.time().status().deletions, Deletions::NoneDue);
    node.shutdown().await;
}
