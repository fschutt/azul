//! A server gets its vote in the metadata group only when it is there and holds the log.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::raft::RaftResponse;
use openraft::{BasicNode, CommittedLeaderId, LogId};

use super::tests::{put, test_net};
use super::{all_hold, Earlier, Membership, Metrics, RaftNode, Voters, VotersStay};
use crate::s3d::meta::{LogStore, StateMachine};

/// The servers `ids` as members of a group.
fn servers(ids: &[u64]) -> BTreeMap<u64, BasicNode> {
    ids.iter()
        .map(|id| (*id, BasicNode::new(format!("127.0.0.1:{id}"))))
        .collect()
}

/// Server 1, which leads a group of its own.
async fn alone(dir: &Path) -> Arc<RaftNode> {
    let log = LogStore::open(&dir.join("raft.db")).unwrap();
    let sm = StateMachine::open(&dir.join("meta.db"), &dir.join("snapshots")).unwrap();
    let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm)
        .await
        .unwrap();
    node.initialize(servers(&[1])).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !node.is_leader().await {
        assert!(tokio::time::Instant::now() < deadline, "no leader");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    node
}

/// A change to servers 1, 2 and 3 that waits half a second for the new ones. It ends by itself in any case: a change that waits for the
/// answer of a server that is not there fails here instead of hanging.
async fn to_three(node: &RaftNode) -> Result<(), VotersStay> {
    let change = node.change_voters(servers(&[1, 2, 3]), Duration::from_millis(500));
    tokio::time::timeout(Duration::from_secs(20), change)
        .await
        .expect("the change of the voters ends")
}

async fn writes(node: &RaftNode, key: &str) {
    let r = node.propose_to_log(put(key, 10)).await;
    assert!(
        matches!(r, Ok(RaftResponse::Written { .. })),
        "{key}: {r:?}"
    );
}

fn votes(node: &RaftNode) -> Voters {
    node.voters(&Earlier::Never)
}

fn only(id: u64) -> Voters {
    Voters::Are(vec![BTreeSet::from([id])])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_is_not_there_takes_no_vote() {
    let dir = tempfile::tempdir().unwrap();
    let node = alone(dir.path()).await;
    writes(&node, "before").await;
    // server 2 is there, server 3 is not
    node.set_asker(|id| (id == 2).then_some(azlin_proto::raft::PROTOCOL));
    assert_eq!(to_three(&node).await, Err(VotersStay::NoAnswer(vec![3])));
    assert_eq!(votes(&node), only(1));
    // nor is one of them a member without a vote
    let Membership::Read(members) = node.membership() else {
        panic!("the leader knows its group");
    };
    assert_eq!(members.into_keys().collect::<Vec<_>>(), [1]);
    writes(&node, "meanwhile").await;
    node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_answers_and_holds_no_log_takes_no_vote() {
    let dir = tempfile::tempdir().unwrap();
    let node = alone(dir.path()).await;
    // both answer, and no log entry reaches them
    node.set_asker(|_| Some(azlin_proto::raft::PROTOCOL));
    for round in ["first", "second"] {
        assert_eq!(to_three(&node).await, Err(VotersStay::Behind(vec![2, 3])));
        assert_eq!(votes(&node), only(1), "{round}");
        writes(&node, round).await;
        // they are members now, so the list of members does not say that the change is done
        assert!(!node.is_made_of(&servers(&[1, 2, 3])), "{round}");
    }
    // the map names server 1 alone again: the other two go, without being asked
    node.set_asker(|_| None);
    assert_eq!(node.change_membership(servers(&[1])).await, Ok(()));
    assert!(node.is_made_of(&servers(&[1])));
    writes(&node, "after").await;
    node.shutdown().await;
}

#[test]
fn a_new_voter_holds_the_log_up_to_the_entry_that_was_written_for_it() {
    let at = |index| Some(LogId::new(CommittedLeaderId::new(1, 1), index));
    let mut m = Metrics::new_initial(1);
    assert_eq!(all_hold(&m, &[2, 3], 7), Err(VotersStay::NotLeader));
    m.replication = Some(BTreeMap::from([(1, at(9)), (2, at(7)), (3, at(6))]));
    assert_eq!(all_hold(&m, &[2, 3], 7), Err(VotersStay::Behind(vec![3])));
    m.replication = Some(BTreeMap::from([(1, at(9)), (2, None)]));
    assert_eq!(
        all_hold(&m, &[2, 3], 7),
        Err(VotersStay::Behind(vec![2, 3]))
    );
    m.replication = Some(BTreeMap::from([(1, at(9)), (2, at(7)), (3, at(8))]));
    assert_eq!(all_hold(&m, &[2, 3], 7), Ok(()));
}
