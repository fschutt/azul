//! A server gets its vote in the metadata group only when it is there and holds the log.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::raft::RaftResponse;
use openraft::raft::{AppendEntriesRequest, AppendEntriesResponse};
use openraft::{BasicNode, CommittedLeaderId, LogId, Vote};

use super::clock::ClockWord;
use super::network::Appended;
use super::tests::{group_of, put, test_net};
use super::{all_hold, Earlier, Group, Membership, Metrics, OwnCopy, RaftNode, Voters, VotersStay};
use crate::s3d::meta::{LogStore, StateMachine};

/// The servers `ids` as members of a group.
fn servers(ids: &[u64]) -> BTreeMap<u64, BasicNode> {
    ids.iter()
        .map(|id| (*id, BasicNode::new(format!("127.0.0.1:{id}"))))
        .collect()
}

fn all_vote(ids: &[u64]) -> Group {
    Group::all_vote(servers(ids)).unwrap()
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
    let three = all_vote(&[1, 2, 3]);
    let change = node.change_group(&three, Duration::from_millis(500));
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
    // server 2 is sent the log already; of server 3 nobody knows what it reads
    assert_eq!(members(&node).into_keys().collect::<Vec<_>>(), [1, 2]);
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
        assert!(!node.is_made_of(&all_vote(&[1, 2, 3])), "{round}");
    }
    // the map names server 1 alone again: the other two go, without being asked
    node.set_asker(|_| None);
    assert_eq!(node.change_membership(&all_vote(&[1])).await, Ok(()));
    assert!(node.is_made_of(&all_vote(&[1])));
    writes(&node, "after").await;
    node.shutdown().await;
}

fn members(node: &RaftNode) -> BTreeMap<u64, String> {
    match node.membership() {
        Membership::Read(members) => members,
        Membership::Unread(why) => panic!("the leader knows its group: {why:?}"),
    }
}

/// All servers lost power, and a new leader does not know yet how much was saved. RED when a server takes the old number
/// that the leader begins with, or none at all, for the end of what was saved: it would call its copy up to date and say
/// that a file is not there which only has not arrived. iso/mutants/EARLIER-COMMIT.patch takes the old number.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_leader_says_how_much_was_saved_only_after_an_entry_of_its_own_counts() {
    let dir = tempfile::tempdir().unwrap();
    let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
    let sm =
        StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
    let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm)
        .await
        .unwrap();
    // server 2 leads in term 5
    let at = |term, index| Some(LogId::new(CommittedLeaderId::new(term, 2), index));
    for (leader_commit, copy) in [
        (None, OwnCopy::NotKnown),
        (at(4, 0), OwnCopy::NotKnown),
        (at(5, 1_000), OwnCopy::Behind),
    ] {
        let word = AppendEntriesRequest {
            vote: Vote::new_committed(5, 2),
            prev_log_id: None,
            entries: vec![],
            leader_commit,
        };
        let answer = node.append(word).await.unwrap();
        // it has asked no time server yet, so it does not say what its clock shows
        let taken = Appended {
            raft: AppendEntriesResponse::Success,
            clock: ClockWord::NotTrusted,
        };
        assert_eq!(answer, taken, "{leader_commit:?}");
        assert_eq!(node.own_copy(), copy, "{leader_commit:?}");
    }
    node.shutdown().await;
}

/// Server 2 votes, and this server still has its word from before the last release. Server 3 runs that old one. RED when it
/// comes in because of the old word: the log holds entries that it cannot read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_word_of_a_voter_lets_nobody_in() {
    use azlin_proto::raft::{PROPOSED_PROTOCOL, PROTOCOL};
    let dir = tempfile::tempdir().unwrap();
    let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
    let old = PROPOSED_PROTOCOL - 1;
    node.set_asker(move |_| Some(old));
    assert!(node.ask_members().await);
    assert_eq!(node.words.word(2, "127.0.0.1:2"), Some(old), "setup");
    let want = Group::new([1, 2].into(), servers(&[1, 2, 3])).unwrap();
    // the silent one first: an answer replaces the old word
    for voter in [None, Some(PROTOCOL)] {
        node.set_asker(move |id| if id == 2 { voter } else { Some(old) });
        // nobody comes in, so nothing is written, and this needs no majority
        let change = node.change_membership(&want);
        let done = tokio::time::timeout(Duration::from_secs(20), change).await;
        assert_eq!(done, Ok(Err(VotersStay::TooOld(vec![3]))), "{voter:?}");
    }
    node.shutdown().await;
}

/// Server 2 has no vote. RED when it comes in with a release that cannot read the log, when it is asked at an address that
/// the map does not give it any more, or when the machine that took its place counts by what the old one said.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_without_a_vote_comes_in_at_its_address_when_it_reads_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let node = alone(dir.path()).await;
    let at = |addr: &str| {
        let mut both = servers(&[1]);
        both.insert(2, BasicNode::new(addr));
        Group::new([1].into(), both).unwrap()
    };
    let change = |want: Group| {
        let node = node.clone();
        async move {
            let change = node.change_membership(&want);
            let done = tokio::time::timeout(Duration::from_secs(20), change).await;
            (done.expect("it ends"), members(&node).get(&2).cloned())
        }
    };
    node.set_asker(|_| Some(azlin_proto::raft::PROTOCOL - 1));
    let old = (Err(VotersStay::TooOld(vec![2])), None);
    assert_eq!(change(at("10.0.0.2:1")).await, old);

    node.set_asker(|_| Some(azlin_proto::raft::PROTOCOL));
    let there = (Ok(()), Some("10.0.0.2:1".to_string()));
    assert_eq!(change(at("10.0.0.2:1")).await, there);
    assert!(node.is_made_of(&at("10.0.0.2:1")));
    assert_eq!(votes(&node), only(1));

    // another machine takes the place and is not up yet, and then it is
    node.set_asker(|_| None);
    let silent = (Err(VotersStay::NoAnswer(vec![2])), None);
    assert_eq!(change(at("10.0.0.9:1")).await, silent);
    node.set_asker(|_| Some(azlin_proto::raft::PROTOCOL));
    let moved = (Ok(()), Some("10.0.0.9:1".to_string()));
    assert_eq!(change(at("10.0.0.9:1")).await, moved);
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
