//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The Raft node (`raft/mod.rs`) on its real log store and state machine, one node, no peers: R04 (a core
//! stopped by a storage error comes back by itself; fixed), R37 (a voter that lost its log voted at once; fixed).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use openraft::BasicNode;

use super::{earlier_group, mark_group, network, ProposeError, RaftNode, Voters};
use crate::s3d::meta::{LogStore, StateMachine};

/// A Raft node `id` on a log and a meta.db in `dir`, with no peers to reach.
async fn start(id: u64, dir: &Path) -> Arc<RaftNode> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let control = crate::s3d::control::Control::new(
        id as i64,
        None,
        None,
        azlin_proto::keys::BoxKey::generate(),
        Duration::from_secs(3600),
        86_400,
    );
    let client = Arc::new(crate::s3d::cluster::Client::new(Arc::new(control), None));
    let log = LogStore::open(&dir.join("raft.db")).unwrap();
    let sm = StateMachine::open(&dir.join("meta.db"), &dir.join("snapshots")).unwrap();
    RaftNode::start(
        id,
        RaftNode::config(true),
        network::Factory {
            client,
            sends: network::SnapshotSends::new(Arc::new(
                crate::s3d::pg::budget::Budgets::unlimited(),
            )),
        },
        log,
        sm,
    )
    .await
    .unwrap()
}

fn put(key: &str) -> RaftRequest {
    RaftRequest::Put {
        bucket: "b".into(),
        key: key.into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(1),
            etag: "e".into(),
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    }
}

/// One proposal, given at most 5 s.
async fn propose(node: &RaftNode, key: &str) -> Result<RaftResponse, String> {
    match tokio::time::timeout(Duration::from_secs(5), node.propose_to_log(put(key))).await {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(ProposeError::NotLeader(l))) => Err(format!("not the leader ({l:?})")),
        Ok(Err(ProposeError::NotProposed(e))) => Err(format!("not proposed: {e}")),
        Ok(Err(ProposeError::MaybeApplied(e))) => Err(format!("may still apply: {e}")),
        Ok(Err(ProposeError::Fatal(e))) => Err(format!("fatal: {e}")),
        Err(_) => Err("no answer within 5 s".into()),
    }
}

/// R04: an append that no log copy takes (ENOSPC or EIO on raft.db: logstore.rs `write`, "no
/// copy took a write") is a StorageError, and openraft 0.9 shuts its core down for good, keeping
/// `current_leader`. The node stayed broken (and `/health` 200) until someone restarted it, even
/// after the space came back: the copy was left out and openraft kept its fatal error. Fixed by
/// abd59771 (M57: `keep_running` starts a new core over `LogStore::reopen`) and 54951a79; the
/// `/health` half (mod.rs `readiness` looks at `running_state`) needs a whole `Node`: here the
/// core is seen stopped (`running_state` an error) and running again. The fix lane's own test
/// (raft/mod.rs `a_full_meta_disk_freed_again_lets_the_node_go_on_without_a_restart`) fills
/// meta.db; this one takes the log path REVIEW27 names: the one log copy refuses every new entry
/// for a moment (a trigger stands in for the full file system), then takes them again, and
/// within a minute the node takes writes again without an operator.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r04_a_raft_core_stopped_by_a_full_log_disk_serves_again_once_it_has_space() {
    let dir = tempfile::tempdir().unwrap();
    let node = start(1, dir.path()).await;
    node.initialize(BTreeMap::from([(
        1,
        BasicNode {
            addr: "127.0.0.1:9".into(),
        },
    )]))
    .await
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut first = propose(&node, "before").await;
    while first.is_err() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
        first = propose(&node, "before").await;
    }
    assert!(
        matches!(first, Ok(RaftResponse::Written { .. })),
        "a single-node group takes writes: {first:?}"
    );
    // the log's file system is full: no copy takes the next entry
    let raw = rusqlite::Connection::open(dir.path().join("raft.db")).unwrap();
    raw.execute_batch(
        "create trigger r04_full before insert on log begin select raise(abort, 'database or disk is full'); end;",
    )
    .unwrap();
    let during = propose(&node, "while-full").await;
    assert!(
        !matches!(during, Ok(RaftResponse::Written { .. })),
        "a write while the log is full is not acknowledged: {during:?}"
    );
    // the core stopped on the storage error; a new core may run already (keep_running), and the
    // next entry stops it again while the log is full
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut stopped = node.metrics();
    while stopped.running_state.is_ok() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
        let again = propose(&node, "while-full").await;
        assert!(
            !matches!(again, Ok(RaftResponse::Written { .. })),
            "a write while the log is full is not acknowledged: {again:?}"
        );
        stopped = node.metrics();
    }
    assert!(
        stopped.running_state.is_err(),
        "the refused entry stops the core (leader {:?})",
        stopped.current_leader
    );
    // the space comes back
    raw.execute_batch("drop trigger r04_full").unwrap();
    drop(raw);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut last = propose(&node, "after").await;
    while !matches!(last, Ok(RaftResponse::Written { .. })) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(1)).await;
        last = propose(&node, "after").await;
    }
    let metrics = node.metrics();
    node.shutdown().await;
    assert!(
        matches!(last, Ok(RaftResponse::Written { .. })),
        "R04: one minute after the log's space came back the node still refuses every write (the \
         core stopped on the storage error and no new core took over; leader {:?}): {last:?}; \
         running state {:?}",
        metrics.current_leader,
        metrics.running_state
    );
    assert!(
        metrics.running_state.is_ok(),
        "the core that serves again runs: {:?}",
        metrics.running_state
    );
}

/// The vote as the `/raft/vote` handler asks for it: through [`RaftNode::vote`], which holds
/// back the votes of a node that lost its own (2b718559).
async fn vote(
    node: &RaftNode,
    req: openraft::raft::VoteRequest<u64>,
) -> openraft::raft::VoteResponse<u64> {
    node.vote(req).await.unwrap()
}

/// A core that knows of no voters runs on a new node and on one whose log is gone: the data disks tell them apart. A removed server is
/// let in by the first alone, because the second would vote for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_node_that_lost_its_log_is_no_newcomer() {
    let (log, disk) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let disks = [disk.path().to_path_buf()];
    let node = start(1, log.path()).await;
    let new = node.voters(&earlier_group(&disks, 1));
    assert!(!node.knows_voters());
    mark_group(&disks, 1);
    let lost = node.voters(&earlier_group(&disks, 1));
    let alone = BTreeMap::from([(1, BasicNode::default())]);
    node.initialize(alone).await.unwrap();
    let mut metrics = node.handle().unwrap().metrics();
    let said = metrics.wait_for(|m| m.membership_config.voter_ids().next().is_some());
    tokio::time::timeout(Duration::from_secs(5), said)
        .await
        .unwrap()
        .unwrap();
    let are = node.voters(&earlier_group(&disks, 1));
    assert!(node.knows_voters());
    node.shutdown().await;
    assert_eq!(new, Voters::Newcomer);
    assert_eq!(lost, Voters::NotSaid);
    assert_eq!(are, Voters::Are(vec![[1].into()]), "the log is there");
}

/// R37: a voter whose raft.db and its mirror are both gone (with R01's layout one HDD is
/// enough) starts on an empty log with vote term 0 and rejoins through bootstrap Join. It voted
/// for node 2 in term 5 before the loss; now node 3, a candidate in the same term 5, asks, and
/// openraft grants it at once (the leader lease applies only to a committed vote): one voter's
/// two votes in one term can make two leaders. It must not grant a vote before an election
/// timeout has passed or a leader has been heard from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r37_a_voter_that_lost_its_log_grants_no_vote_before_an_election_timeout() {
    let dir = tempfile::tempdir().unwrap();
    // both log copies are gone: the node starts on an empty log, waiting to be added back
    let node = start(1, dir.path()).await;
    let candidate = openraft::raft::VoteRequest::new(
        openraft::Vote::new(5, 3),
        Some(openraft::LogId::new(
            openraft::CommittedLeaderId::new(4, 2),
            10,
        )),
    );
    let resp = vote(&node, candidate).await;
    node.shutdown().await;
    assert!(
        !resp.vote_granted,
        "R37: a voter that lost its log (vote term 0) granted node 3 a vote in term 5 right after \
         its start; before the loss it may have voted for another candidate in that term: {:?}",
        resp.vote
    );
}

/// R37's other half: the hold ends. A voter that lost its log and hears no leader grants the
/// same request once two election timeouts have passed since its start; a hold that never ends
/// leaves a group that lost one voter's log unable to elect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r37_votes_are_granted_after_two_election_timeouts() {
    let dir = tempfile::tempdir().unwrap();
    let node = start(1, dir.path()).await;
    let started = tokio::time::Instant::now();
    let candidate = || {
        openraft::raft::VoteRequest::new(
            openraft::Vote::new(5, 3),
            Some(openraft::LogId::new(
                openraft::CommittedLeaderId::new(4, 2),
                10,
            )),
        )
    };
    let held = vote(&node, candidate()).await;
    assert!(
        !held.vote_granted,
        "held back right after the start: {:?}",
        held.vote
    );
    // two election timeouts of the test timings, and a margin
    let hold = Duration::from_millis(2 * RaftNode::config(true).election_timeout_max);
    tokio::time::sleep_until(started + hold + Duration::from_millis(300)).await;
    let leader = node.metrics().current_leader;
    let resp = vote(&node, candidate()).await;
    node.shutdown().await;
    assert_eq!(
        leader, None,
        "no leader was heard: the hold ends by its time"
    );
    assert!(
        resp.vote_granted,
        "R37: the voter still refuses node 3 two election timeouts after its start: {:?}",
        resp.vote
    );
    assert_eq!(resp.vote, openraft::Vote::new(5, 3), "it voted for node 3");
}
