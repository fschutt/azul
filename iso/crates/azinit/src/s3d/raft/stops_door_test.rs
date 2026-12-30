//! A server that stands at an entry goes on by the operator's order, from the start of its Raft core to the next write.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_metasafety::{EntryHash, SignedSkip, SkipPlace, SkipRecord};
use azlin_proto::admin_doc::{GroupState, LogEntryName, MetaLog, MetaRetryAnswer, MetaSkipAnswer};
use azlin_proto::placement::fixture;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_regbase::{DayStart, LeaderTime, LogIndex, MetaGroupId};
use openraft::BasicNode;
use serde_json::json;

use super::super::stops::files;
use super::super::tests::{put, test_net};
use super::{guarded, retry, skip, NoStops};
use crate::s3d::map::MapState;
use crate::s3d::meta::{LogStore, StateMachine};
use crate::s3d::raft::RaftNode;
use crate::s3d::BuildKind;

/// Some time in 2026.
const NOW: i64 = 1_798_700_000;

/// What the other servers would wait for as well.
const LONG: Duration = Duration::from_secs(30);

/// The map of a server that knows the map key of the operator since an earlier start.
fn map() -> MapState {
    let root = Some(fixture::issuer().root);
    let map = MapState::load(fixture::CLUSTER, root, BuildKind::Release, None);
    map.trust(&[fixture::vouched(&fixture::map_key(1), 0)]);
    map
}

fn state_machine(dir: &Path) -> StateMachine {
    StateMachine::open(&dir.join("meta.db"), &dir.join("snapshots")).unwrap()
}

/// A group of one server, which leads it.
async fn server(dir: &Path, map: &MapState) -> (Arc<RaftNode>, StateMachine) {
    let log = LogStore::open(&dir.join("raft.db")).unwrap();
    let sm = state_machine(dir);
    let sm = guarded(sm, dir, fixture::CLUSTER, Some(map), "release-1").unwrap();
    let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm.clone())
        .await
        .unwrap();
    node.initialize(BTreeMap::from([(1, BasicNode::new("127.0.0.1:1"))]))
        .await
        .unwrap();
    leads(&node).await;
    (node, sm)
}

async fn leads(node: &RaftNode) {
    let led = tokio::time::timeout(LONG, async {
        while !node.is_leader().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    led.await.expect("the server leads its group");
}

/// The status, once `there` holds in it.
async fn until(node: &RaftNode, there: impl Fn(&MetaLog) -> bool) -> MetaLog {
    let seen = tokio::time::timeout(LONG, async {
        loop {
            let status = node.meta_log().await.expect("the server keeps notes");
            if there(&status) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    seen.await.expect("the status comes to this")
}

/// meta.db takes no object with this key: an entry that applies on no server.
fn refuse(sm: &StateMachine, key: &str) {
    let sql = format!(
        "create trigger no_{key} before insert on objects when new.key = '{key}'
         begin select raise(abort, 'this object (test)'); end;"
    );
    sm.lock().conn.execute_batch(&sql).unwrap();
}

/// Logs `request` without a trial, as the leader of an older release would. The server stops at it three times and leaves it alone.
async fn stops_at(node: &RaftNode, request: RaftRequest) -> LogEntryName {
    leads(node).await;
    let answer = node.log_entry(request).await;
    assert!(
        !matches!(answer, Ok(RaftResponse::Written { .. })),
        "{answer:?}"
    );
    let status = until(node, |status| status.stuck.is_some()).await;
    let stuck = status.stuck.unwrap();
    assert_eq!(stuck.index, status.applied + 1);
    stuck
}

/// The body that `azctl meta skip` sends.
fn word_for(at: &LogEntryName) -> Vec<u8> {
    let key = fixture::map_key(1);
    let record = SkipRecord {
        place: SkipPlace {
            cluster: fixture::issuer().cluster,
            group: MetaGroupId::FIRST,
        },
        index: LogIndex::new(at.index),
        entry: EntryHash::parse(&at.entry).unwrap(),
        day: DayStart::of(LeaderTime::from_secs(NOW as u64)),
    }
    .to_bytes();
    let signed = SignedSkip {
        signature: key.sign_skip(&record).unwrap(),
        key: key.public().map_key_id(),
        record,
    };
    let signed = String::from_utf8(signed.to_bytes()).unwrap();
    json!({ "signed": signed }).to_string().into_bytes()
}

/// What stands in the meta.db of the one server: itself, and the entries that it passed over.
fn passed<const N: usize>(entries: [LogEntryName; N]) -> Option<GroupState> {
    Some(GroupState {
        servers: vec![1],
        passed_over: entries.into(),
    })
}

fn has(sm: &StateMachine, key: &str) -> bool {
    sm.lock().object("b", key, false).unwrap().is_some()
}

/// Object "bad" stops the server. Its status names the entry. The operator signs that it is passed over, and the server goes on by itself:
/// it takes the next write, and it has no object "bad".
#[tokio::test]
async fn a_server_goes_on_behind_an_entry_that_the_operator_passes_over() {
    let dir = tempfile::tempdir().unwrap();
    let map = map();
    let (node, sm) = server(dir.path(), &map).await;
    refuse(&sm, "bad");
    let stuck = stops_at(&node, put("bad", 1)).await;
    let line = node.explained("not in sync".into());
    let named = format!("entry {}", stuck.index);
    assert!(
        line.starts_with("not in sync") && line.contains(&named),
        "{line}"
    );

    let answer = skip(&node, Some(&map), NOW, &word_for(&stuck)).await;
    assert_eq!(answer, Ok(MetaSkipAnswer::Waits));
    let status = until(&node, |status| status.applied >= stuck.index).await;
    assert_eq!(status.stuck, None);
    assert_eq!(status.skips, []);
    assert_eq!(status.state, passed([stuck.clone()]));
    assert_eq!(node.explained("serving".into()), "serving");

    leads(&node).await;
    let answer = node.propose_to_log(put("good", 1)).await;
    assert!(
        matches!(answer, Ok(RaftResponse::Written { .. })),
        "{answer:?}"
    );
    assert!(has(&sm, "good") && !has(&sm, "bad"));
    assert!(node.meta_log().await.unwrap().writes.requests >= 1);

    // the operator sends the word again, because the first answer was lost
    let again = skip(&node, Some(&map), NOW, &word_for(&stuck)).await;
    let Ok(MetaSkipAnswer::BehindUs { applied }) = again else {
        panic!("the entry is behind the server: {again:?}");
    };
    assert!(applied > stuck.index);
    node.shutdown().await;
}

/// The fault was the server's, and it is gone. The operator has the entry tried again, and it applies.
#[tokio::test]
async fn a_server_tries_an_entry_again_when_the_operator_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let map = map();
    let (node, sm) = server(dir.path(), &map).await;
    refuse(&sm, "bad");
    let stuck = stops_at(&node, put("bad", 1)).await;
    sm.lock().conn.execute_batch("drop trigger no_bad").unwrap();

    let body = |at: &LogEntryName| serde_json::to_vec(at).unwrap();
    // an order for another entry changes nothing
    let other = LogEntryName {
        index: stuck.index + 1,
        ..stuck.clone()
    };
    let answer = retry(&node, &body(&other)).await;
    let applied = stuck.index - 1;
    assert_eq!(answer, Ok(MetaRetryAnswer::NotStuck { applied }));
    assert!(node.meta_log().await.unwrap().stuck.is_some());

    let answer = retry(&node, &body(&stuck)).await;
    assert_eq!(answer, Ok(MetaRetryAnswer::TriesAgain));
    let status = until(&node, |status| status.applied >= stuck.index).await;
    assert_eq!(status.stuck, None);
    assert_eq!(status.state, passed([]));
    assert!(has(&sm, "bad"));
    node.shutdown().await;
}

/// An order that is none is said to be none, and one that nobody signed for this server does not count.
#[tokio::test]
async fn an_order_that_does_not_count_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (node, _) = server(dir.path(), &map()).await;
    let at = LogEntryName {
        index: 900,
        entry: EntryHash::of(b"an entry").to_string(),
    };
    let code = |answer: Result<MetaSkipAnswer, (u16, String)>| answer.unwrap_err().0;
    for body in [b"".as_slice(), b"[]", b"{}", br#"{"signed": "a word"}"#] {
        assert_eq!(code(skip(&node, Some(&map()), NOW, body).await), 400);
    }
    let word = word_for(&at);
    // this server has no map, so it knows no key that may sign
    assert_eq!(code(skip(&node, None, NOW, &word).await), 409);
    // its clock stands before 1970
    assert_eq!(code(skip(&node, Some(&map()), -1, &word).await), 500);
    assert_eq!(node.meta_log().await.unwrap().skips, []);
    let answer = skip(&node, Some(&map()), NOW, &word).await;
    assert_eq!(answer, Ok(MetaSkipAnswer::Waits));
    assert_eq!(node.meta_log().await.unwrap().skips, [at]);
    let answer = skip(&node, Some(&map()), NOW, &word).await;
    assert_eq!(answer, Ok(MetaSkipAnswer::WaitedAlready));

    let no_hash = json!({ "index": 1, "entry": "ab" }).to_string();
    let answer = retry(&node, no_hash.as_bytes()).await;
    assert_eq!(answer.unwrap_err().0, 400);
    node.shutdown().await;
}

/// A server that cannot read its notes does not start: it might apply an entry that the others have passed over.
#[test]
fn a_server_does_not_start_over_notes_that_do_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let start = |cluster: &str| {
        let sm = state_machine(dir.path());
        guarded(sm, dir.path(), cluster, Some(&map()), "release-1").map(|_| ())
    };
    assert!(start(fixture::CLUSTER).is_ok());
    assert!(matches!(start("EU 1"), Err(NoStops::Cluster(_))));
    for file in files(dir.path()) {
        std::fs::write(&file, b"half a no").unwrap();
        let answer = start(fixture::CLUSTER);
        assert!(matches!(answer, Err(NoStops::Notes(_))), "{answer:?}");
        std::fs::remove_file(&file).unwrap();
    }
}

/// A row about a passed-over entry that does not read is "not known". An empty list would tell AzCtl that the entry was applied.
#[tokio::test]
async fn rows_that_do_not_read_are_no_empty_list() {
    let dir = tempfile::tempdir().unwrap();
    let (node, sm) = server(dir.path(), &map()).await;
    let state = || async { node.meta_log().await.unwrap().state };
    assert_eq!(state().await, passed([]));
    sm.lock().meta_set("passed_over 7", b"no hash").unwrap();
    assert_eq!(state().await, None);
    let entry = EntryHash::of(b"an entry").to_string();
    sm.lock()
        .meta_set("passed_over 7", entry.as_bytes())
        .unwrap();
    assert_eq!(state().await, passed([LogEntryName { index: 7, entry }]));
    sm.lock().meta_set("membership", b"no list").unwrap();
    assert_eq!(state().await, None);
    node.shutdown().await;
}
