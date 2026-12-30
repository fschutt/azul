//! What everybody who writes counts on: an answer of their own, a turn beside a customer with thousands of writes, and a
//! true word on whether a write that got no answer may still apply.
//!
//! The first tests have a log that is a list and a clock that only moves when all wait. The last ones have a real node.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_metabatch::BatchLimits;
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::raft::{
    ChunkRef, LiveFact, Locator, ObjectMeta, OrderFrom, QuotaCheck, RaftRequest, RaftResponse,
    StoredBytes, Sure,
};
use azlin_proto::units::{ByteSize, Millis};
use azlin_regbase::{AccountId, SignedBytes};
use azlin_registry::account::EntitlementPut;
use azlin_registry::dispatch::Command;
use futures::future::join_all;
use tokio::sync::Notify;

use super::super::tests::group_of;
use super::{deal, way_of, Answer, Log, Place, Queue, Way, ENTRY_MAX, SERVERS};
use crate::s3d::meta::registry::order;
use crate::s3d::raft::clock::testing::certain;
use crate::s3d::raft::{entry_fits, ProposeError, RaftNode, MAX_CHUNKS_PER_ENTRY};

/// Longer than the log of a test takes, on a clock that moves by itself.
const LONG: Duration = Duration::from_secs(10);

fn put(drive: &str, key: &str) -> RaftRequest {
    put_with(drive, key, 1)
}

/// A write of `key` whose ETag is the key, so an answer says whose it is.
fn put_with(drive: &str, key: &str, size: u64) -> RaftRequest {
    RaftRequest::Put {
        bucket: drive.into(),
        key: key.into(),
        meta: ObjectMeta {
            size: ByteSize::new(size),
            etag: key.into(),
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(1_000)),
    }
}

/// The key that a request of these tests writes.
fn key_of(request: &RaftRequest) -> String {
    request.key().expect("a write of one object").to_string()
}

/// A log that is a list. It answers a write of a key with that key, and refuses the writes of keys that begin with "full".
#[derive(Default)]
struct List {
    entries: Mutex<Vec<Vec<String>>>,
    /// No entry gets through while it is set.
    stuck: AtomicBool,
    freed: Notify,
    /// It leaves out the answer of the last request.
    forgets: AtomicBool,
}

impl List {
    fn entries(&self) -> Vec<Vec<String>> {
        self.entries.lock().unwrap().clone()
    }
}

impl List {
    /// The answers to one entry with writes of `keys`.
    fn answer(&self, keys: Vec<String>, version: u64) -> Vec<Answer> {
        let mut answers: Vec<Answer> = keys
            .into_iter()
            .map(|key| {
                Ok(if key.starts_with("full") {
                    RaftResponse::QuotaExceeded
                } else {
                    RaftResponse::Written {
                        version,
                        etag: key,
                        last_modified: 0,
                        size: 1,
                    }
                })
            })
            .collect();
        if self.forgets.load(Ordering::SeqCst) {
            answers.pop();
        }
        answers
    }
}

impl Log for List {
    async fn append(&self, entries: Vec<Vec<RaftRequest>>) -> Vec<Vec<Answer>> {
        let keys = |entry: Vec<RaftRequest>| entry.iter().map(key_of).collect::<Vec<_>>();
        let entries: Vec<Vec<String>> = entries.into_iter().map(keys).collect();
        let first = {
            let mut list = self.entries.lock().unwrap();
            list.extend(entries.iter().cloned());
            (list.len() - entries.len() + 1) as u64
        };
        if self.stuck.load(Ordering::SeqCst) {
            self.freed.notified().await;
        }
        entries
            .into_iter()
            .zip(first..)
            .map(|(keys, version)| self.answer(keys, version))
            .collect()
    }
}

fn started(limits: Option<BatchLimits>) -> (Queue, Arc<List>) {
    let queue = match limits {
        Some(limits) => Queue::with(limits),
        None => Queue::new().unwrap(),
    };
    let list = Arc::new(List::default());
    queue.start(Arc::downgrade(&list));
    (queue, list)
}

async fn write(queue: &Queue, request: RaftRequest, wait: Duration) -> Answer {
    match way_of(&request)? {
        Way::Together(place) => queue.write(request, place, wait).await,
        Way::Alone => panic!("{request:?} goes alone"),
    }
}

fn etag(answer: &Answer) -> &str {
    match answer {
        Ok(RaftResponse::Written { etag, .. }) => etag,
        other => panic!("not written: {other:?}"),
    }
}

/// Fifty people save something in the same moment, and one of them has a full drive. It is one entry. Each hears of their
/// own file, and only the one with the full drive hears that it is full.
#[tokio::test(start_paused = true)]
async fn a_batch_gives_each_question_its_own_answer() {
    let (queue, list) = started(None);
    let writes = (0..50).map(|n| {
        let key = if n == 17 {
            "full-17".to_string()
        } else {
            format!("file-{n}")
        };
        let request = put(&format!("drive-{n}"), &key);
        let queue = &queue;
        async move { (key, write(queue, request, LONG).await) }
    });
    for (n, (key, answer)) in join_all(writes).await.into_iter().enumerate() {
        if n == 17 {
            assert!(
                matches!(answer, Ok(RaftResponse::QuotaExceeded)),
                "{answer:?}"
            );
        } else {
            assert_eq!(etag(&answer), key, "somebody else's answer");
        }
    }
    let entries = list.entries();
    assert_eq!(entries.len(), 1, "one entry for all of them: {entries:?}");
    assert_eq!(entries[0].len(), 50);
}

/// The version of an object is the number of its entry. Two writes of one object in one entry would have the same version,
/// and the second one could not be stored.
#[tokio::test(start_paused = true)]
async fn no_entry_writes_an_object_twice() {
    let (queue, list) = started(None);
    let requests = vec![
        put("d", "a"),
        put("d", "b"),
        put("d", "a"),
        // the same name in another drive is another object
        put("e", "a"),
        put("d", "a"),
        put("d", "b"),
    ];
    let answers = join_all(requests.into_iter().map(|r| write(&queue, r, LONG))).await;
    assert!(answers.iter().all(Result::is_ok), "{answers:?}");
    let mut entries = list.entries();
    entries.iter_mut().for_each(|e| e.sort());
    assert_eq!(
        entries,
        vec![vec!["a", "a", "b"], vec!["a", "b"], vec!["a"]],
        "the first has the a of both drives"
    );
    // the versions of the three writes of d/a
    let version = |n: usize| match &answers[n] {
        Ok(RaftResponse::Written { version, .. }) => *version,
        other => panic!("{other:?}"),
    };
    assert_eq!(version(0), version(3), "two objects may share an entry");
    assert_ne!(version(0), version(2));
    assert_ne!(version(2), version(4));
    assert_ne!(version(0), version(4));
}

/// Where a request stands that may share its entry with others.
fn place(request: &RaftRequest) -> Place {
    match way_of(request).unwrap() {
        Way::Together(place) => place,
        Way::Alone => panic!("{request:?} goes alone"),
    }
}

/// The rule of the entries holds for every way in which a write is wrapped: through a share, under a request id, or only
/// while the object is not there.
#[test]
fn a_wrapped_write_is_a_write_of_the_same_object() {
    let plain = place(&put("d", "a"));
    assert!(plain.target.is_some());
    let wrapped = [
        RaftRequest::Charged {
            share: "s".into(),
            cap_bytes: 1,
            inner: Box::new(put("d", "a")),
        },
        RaftRequest::PutIfMoved {
            inner: Box::new(put("d", "a")),
        },
        RaftRequest::PutIfAbsent {
            inner: Box::new(put("d", "a")),
        },
        RaftRequest::Proposed {
            id: [1; 16],
            from: 1,
            at: 1,
            inner: Box::new(RaftRequest::Charged {
                share: "s".into(),
                cap_bytes: 1,
                inner: Box::new(put("d", "a")),
            }),
        },
        RaftRequest::Asked {
            by: vec![1],
            inner: Box::new(put("d", "a")),
        },
        RaftRequest::Registry {
            from: OrderFrom::Somebody,
            at: 1,
            sure: Sure::Agreed,
            order: vec![1],
            objects: Some(Box::new(put("d", "a"))),
        },
        RaftRequest::Delete {
            bucket: "d".into(),
            key: "a".into(),
            at: 1,
            if_match: None,
        },
        RaftRequest::DeleteMoved {
            bucket: "d".into(),
            key: "a".into(),
            at: 1,
        },
    ];
    for request in &wrapped {
        let place = place(request);
        assert_eq!(place.target, plain.target, "{request:?}");
        assert_eq!(place.line, plain.line, "{request:?}");
    }
    assert_ne!(place(&put("e", "a")).line, plain.line, "another drive");
}

/// The orders of an account wait behind its files, and not behind the orders of everybody. An order about no account goes
/// alone, and so do bytes that do not read: the servers' line is not theirs.
#[test]
fn an_order_stands_in_the_line_of_its_account() {
    let account = AccountId::from_bytes([7; 16]);
    let paid = Command::Entitlement(EntitlementPut {
        account,
        signed: SignedBytes::new(vec![1]).unwrap(),
    });
    let order = place(&order::request(&paid));
    assert_eq!(order.line, place(&put(&account.to_string(), "a")).line);
    assert_eq!(order.target, None);
    let unread = RaftRequest::Registry {
        from: OrderFrom::Somebody,
        at: 1,
        sure: Sure::Agreed,
        order: vec![0xff; 40],
        objects: None,
    };
    assert_eq!(way_of(&unread).unwrap(), Way::Alone);
}

/// A purge of a drive with a million files takes as long as it takes. Nobody who saves a file shares its entry.
#[test]
fn what_changes_many_objects_goes_alone() {
    let many = [
        RaftRequest::BucketPurge {
            bucket: "d".into(),
            at: 1,
        },
        RaftRequest::Restore {
            bucket: "d".into(),
            prefix: String::new(),
            as_of: 1,
            at: 2,
        },
        RaftRequest::Retention {
            at: 1,
            uploads_before: 0,
            cold_before: 0,
            purge: Vec::new(),
        },
        RaftRequest::PurgeBucketPage {
            bucket: "d".into(),
            at: 1,
            limit: 10,
        },
        RaftRequest::RetentionPage {
            at: 1,
            uploads_before: 0,
            cold_before: 0,
            purge: Vec::new(),
            limit: 10,
        },
        RaftRequest::RestorePage {
            bucket: "d".into(),
            prefix: String::new(),
            as_of: 1,
            at: 2,
            after: None,
            limit: 10,
        },
        RaftRequest::GcDone { before: 1 },
        // the regular work of the registry
        RaftRequest::Registry {
            from: OrderFrom::Leader,
            at: 1,
            sure: Sure::Agreed,
            order: vec![1],
            objects: None,
        },
    ];
    for request in many {
        // the leader puts a request id around it, which changes nothing
        let wrapped = RaftRequest::Proposed {
            id: [1; 16],
            from: 1,
            at: 1,
            inner: Box::new(request.clone()),
        };
        assert_eq!(way_of(&request).unwrap(), Way::Alone, "{request:?}");
        assert_eq!(way_of(&wrapped).unwrap(), Way::Alone, "{wrapped:?}");
    }
}

/// A request that is as big as a whole entry goes alone, and is not refused.
#[test]
fn a_request_bigger_than_an_entry_goes_alone() {
    let named = |bytes: ByteSize| put("d", &"k".repeat(bytes.to_usize()));
    assert_eq!(way_of(&named(ENTRY_MAX)).unwrap(), Way::Alone);
    let half = way_of(&named(ByteSize::kib(512))).unwrap();
    assert!(
        matches!(half, Way::Together(_)),
        "half an entry has company"
    );
}

/// The pieces of a file are counted in every way in which its write can be wrapped, so that no entry gets bigger than the
/// messages between the servers may be.
#[test]
fn the_pieces_of_a_wrapped_write_are_counted() {
    let write = |chunks: usize| {
        let mut write = put("d", "a");
        if let RaftRequest::Put { meta, .. } = &mut write {
            let piece = ChunkRef {
                id: [1; 16],
                len: 1,
                piece_len: 1,
                rot: 0,
                pieces: Vec::new(),
                blake3: [0; 32],
                epoch: 1,
            };
            meta.chunks = vec![piece; chunks];
        }
        write
    };
    let wrapped = |chunks: usize| {
        [
            write(chunks),
            RaftRequest::Asked {
                by: vec![1],
                inner: Box::new(write(chunks)),
            },
            RaftRequest::Registry {
                from: OrderFrom::Somebody,
                at: 1,
                sure: Sure::Agreed,
                order: vec![1],
                objects: Some(Box::new(write(chunks))),
            },
            RaftRequest::Batch {
                requests: vec![write(chunks - 1), write(1)],
            },
        ]
    };
    for request in wrapped(MAX_CHUNKS_PER_ENTRY) {
        assert!(entry_fits(&request), "{}", request.kind());
    }
    for request in wrapped(MAX_CHUNKS_PER_ENTRY + 1) {
        assert!(!entry_fits(&request), "{}", request.kind());
    }
}

/// The servers' own reports stand in one line. A cluster in which many disks fail reports a lot, and gets one turn in each
/// round like any customer.
#[test]
fn the_servers_share_one_line() {
    let own = [
        RaftRequest::Liveness {
            reporter: 1,
            at: 1,
            entries: Vec::<LiveFact>::new(),
        },
        RaftRequest::DrainAdvice {
            reporter: 2,
            at: 1,
            disks: vec![7],
        },
        RaftRequest::PieceMissing {
            chunk_id: [1; 16],
            slot: 1,
            k: 4,
        },
        RaftRequest::ColdMoved {
            slot: 1,
            moves: Vec::<([u8; 16], Locator)>::new(),
        },
        RaftRequest::SessionAbort {
            session: [1; 16],
            at: 1,
        },
    ];
    for request in own {
        match way_of(&request).unwrap() {
            Way::Together(place) => {
                assert_eq!(place.line, SERVERS, "{request:?}");
                assert_eq!(place.target, None, "{request:?}");
            }
            Way::Alone => panic!("{request:?} goes alone"),
        }
    }
}

/// A laptop commits sixty things and is first. A phone saves one picture after that. With ten requests in an entry, the
/// picture is in the first entry and not in the seventh.
#[tokio::test(start_paused = true)]
async fn one_drive_with_many_writes_does_not_delay_another() {
    let limits =
        BatchLimits::new(Millis::new(2), 10, ByteSize::mib(1), 1_000, 10_000).expect("limits");
    let (queue, list) = started(Some(limits));
    let mut writes: Vec<RaftRequest> = (0..60)
        .map(|n| put("laptop", &format!("part-{n}")))
        .collect();
    writes.push(put("phone", "picture"));
    let answers = join_all(writes.into_iter().map(|r| write(&queue, r, LONG))).await;
    assert!(answers.iter().all(Result::is_ok));
    let entries = list.entries();
    assert!(
        entries[0].contains(&"picture".to_string()),
        "the picture waited: {entries:?}"
    );
    assert!(entries.iter().all(|e| e.len() <= 10), "{entries:?}");
    assert_eq!(entries.iter().map(Vec::len).sum::<usize>(), 61);
}

/// The leader is cut off from the others. The write that is on its way may still apply when they are back, and says so. The
/// one behind it was never logged: it says that, and it does not turn up later either.
#[tokio::test(start_paused = true)]
async fn a_write_that_never_left_the_queue_says_so_and_is_never_logged() {
    let (queue, list) = started(None);
    list.stuck.store(true, Ordering::SeqCst);
    let second = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        write(&queue, put("d", "second"), Duration::from_secs(3)).await
    };
    let first = write(&queue, put("d", "first"), Duration::from_secs(10));
    let (first, second) = tokio::join!(first, second);
    let first = first.unwrap_err();
    assert!(first.may_have_applied(), "{first:?}");
    let second = second.unwrap_err();
    assert!(matches!(second, ProposeError::NotProposed(_)), "{second:?}");
    assert!(!second.may_have_applied(), "{second:?}");

    list.stuck.store(false, Ordering::SeqCst);
    list.freed.notify_one();
    let third = write(&queue, put("d", "third"), LONG).await;
    assert_eq!(etag(&third), "third");
    assert_eq!(list.entries(), vec![vec!["first"], vec!["third"]]);
}

/// While one entry is on its way, everything that comes in makes up the next one.
#[tokio::test(start_paused = true)]
async fn what_comes_in_meanwhile_is_the_next_entry() {
    let (queue, list) = started(None);
    list.stuck.store(true, Ordering::SeqCst);
    let later = join_all((0..5u64).map(|n| {
        let queue = &queue;
        async move {
            tokio::time::sleep(Duration::from_millis(100 * (n + 1))).await;
            write(queue, put("d", &format!("later-{n}")), LONG).await
        }
    }));
    let free = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        list.stuck.store(false, Ordering::SeqCst);
        list.freed.notify_one();
    };
    let (first, later, ()) = tokio::join!(write(&queue, put("d", "first"), LONG), later, free);
    assert_eq!(etag(&first), "first");
    assert!(later.iter().all(Result::is_ok), "{later:?}");
    let entries = list.entries();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[1].len(), 5, "{entries:?}");
}

/// The log gave three answers to four questions. The fourth hears that nobody knows, and never "saved" or "refused".
#[tokio::test(start_paused = true)]
async fn a_question_without_an_answer_may_have_applied() {
    let (queue, list) = started(None);
    list.forgets.store(true, Ordering::SeqCst);
    let keys = ["a", "b", "c", "d"];
    let answers = join_all(keys.iter().map(|key| write(&queue, put(key, key), LONG))).await;
    let without: Vec<&ProposeError> = answers.iter().filter_map(|a| a.as_ref().err()).collect();
    assert_eq!(without.len(), 1, "{answers:?}");
    assert!(without[0].may_have_applied(), "{without:?}");
    for (key, answer) in keys.iter().zip(&answers) {
        if let Ok(RaftResponse::Written { etag, .. }) = answer {
            assert_eq!(etag, key, "somebody else's answer");
        }
    }
}

/// A drive with a full line is told to come back, and another drive still gets in.
#[tokio::test(start_paused = true)]
async fn a_full_line_refuses_its_own_drive_only() {
    let limits =
        BatchLimits::new(Millis::new(2), 100, ByteSize::mib(1), 2, 10_000).expect("limits");
    let (queue, list) = started(Some(limits));
    let requests = vec![
        put("d", "1"),
        put("d", "2"),
        put("d", "3"),
        put("e", "other"),
    ];
    let answers = join_all(requests.into_iter().map(|r| write(&queue, r, LONG))).await;
    assert_eq!(etag(&answers[0]), "1");
    assert_eq!(etag(&answers[1]), "2");
    let refused = answers[2].as_ref().unwrap_err();
    assert!(
        matches!(refused, ProposeError::NotProposed(why) if why.contains("of this drive")),
        "{refused:?}"
    );
    assert_eq!(etag(&answers[3]), "other");
    assert_eq!(
        list.entries().concat().len(),
        3,
        "the refused one is not logged"
    );
}

/// The task that logs ends with the queue, also while nobody writes.
#[tokio::test(start_paused = true)]
async fn the_task_ends_with_the_queue() {
    let (queue, _list) = started(None);
    assert!(write(&queue, put("d", "a"), LONG).await.is_ok());
    let book = queue.book.clone();
    drop(queue);
    tokio::time::timeout(LONG, async {
        while Arc::strong_count(&book) > 1 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("the task still holds the queue");
}

/// The answers of an entry are dealt out in the order of its requests. An entry that answers fewer things than it was asked
/// says of none of them whose answer it is: all hear that nobody knows. And what the log says of the whole entry holds for
/// each request in it.
#[test]
fn an_entry_with_too_few_answers_answers_nobody() {
    let two = || vec![RaftResponse::QuotaExceeded, RaftResponse::Ok];
    let dealt = deal(2, Ok(RaftResponse::Batch(two())));
    assert!(
        matches!(
            dealt.as_slice(),
            [Ok(RaftResponse::QuotaExceeded), Ok(RaftResponse::Ok)]
        ),
        "{dealt:?}"
    );
    for wrong in [
        Ok(RaftResponse::Batch(two())),
        Ok(RaftResponse::Batch(Vec::new())),
        Ok(RaftResponse::Ok),
    ] {
        let dealt = deal(3, wrong);
        assert_eq!(dealt.len(), 3);
        for answer in dealt {
            assert!(answer.unwrap_err().may_have_applied());
        }
    }
    let dealt = deal(3, Err(ProposeError::NotLeader(Some(2))));
    assert_eq!(dealt.len(), 3);
    for answer in dealt {
        assert!(
            matches!(answer, Err(ProposeError::NotLeader(Some(2)))),
            "{answer:?}"
        );
    }
}

/// A server that leads a group of one.
async fn leader(dir: &std::path::Path) -> Arc<RaftNode> {
    crate::util::install_crypto_provider();
    let node = group_of(dir, &[(1, "127.0.0.1:1")]).await;
    tokio::time::timeout(Duration::from_secs(20), async {
        while !node.is_leader().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("no leader");
    node
}

/// Forty writes at once on a real log and a real database, seven of them of the same object. Every answer is that of its own
/// request, and the seven have seven versions.
#[tokio::test]
async fn a_node_answers_each_of_many_writes_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let node = leader(dir.path()).await;
    let writes = (0..40u64).map(|n| {
        let same = n < 7;
        let key = if same {
            "same".into()
        } else {
            format!("file-{n}")
        };
        // drive 39 has room for 1,000 bytes
        let size = if n == 39 { 1_001 } else { n + 1 };
        let drive = if same {
            "d".into()
        } else {
            format!("drive-{n}")
        };
        let node = &node;
        async move {
            let answer = node.propose_to_log(put_with(&drive, &key, size)).await;
            (n, key, size, answer)
        }
    });
    let mut versions = Vec::new();
    for (n, key, size, answer) in join_all(writes).await {
        match answer {
            Ok(RaftResponse::Written {
                version,
                etag,
                size: stored,
                ..
            }) => {
                assert_eq!((etag, stored), (key, size), "write {n}");
                if n < 7 {
                    versions.push(version);
                }
            }
            Ok(RaftResponse::QuotaExceeded) => assert_eq!(n, 39),
            other => panic!("write {n}: {other:?}"),
        }
    }
    versions.sort_unstable();
    versions.dedup();
    assert_eq!(versions.len(), 7, "each write of the object is a version");
    assert_eq!(node.queue_stats().requests, 40);
    node.shutdown().await;
}

/// A sender that got no answer sends the same request again while the first one still waits. Both hear the same, and the
/// object has one version.
#[tokio::test]
async fn the_same_request_twice_is_written_once_and_answered_twice() {
    let dir = tempfile::tempdir().unwrap();
    let node = leader(dir.path()).await;
    let request = RaftRequest::Proposed {
        id: [7; 16],
        from: 1,
        at: 5,
        inner: Box::new(put("d", "a")),
    };
    let (first, second) = tokio::join!(
        node.propose_to_log(request.clone()),
        node.propose_to_log(request)
    );
    let (first, second) = (first.unwrap(), second.unwrap());
    assert!(matches!(first, RaftResponse::Written { .. }), "{first:?}");
    assert_eq!(first, second);
    node.shutdown().await;
}

/// Forty writes of forty files at once, and the entry of each.
async fn entries_of_forty(node: &RaftNode, round: &str) -> Vec<u64> {
    let writes = (0..40).map(|n| node.propose_to_log(put("d", &format!("{round}-{n}"))));
    let answers = join_all(writes).await;
    // the version of an object is the number of its entry
    answers
        .into_iter()
        .map(|answer| match answer {
            Ok(RaftResponse::Written { version, .. }) => version,
            other => panic!("{round}: {other:?}"),
        })
        .collect()
}

/// Forty people save a file in the same moment: that is one entry, so one write to the disk and not forty. While a server
/// of the group may still go back to a release that cannot read such an entry, each of them has its own.
#[tokio::test]
async fn forty_files_saved_at_once_are_one_entry() {
    let dir = tempfile::tempdir().unwrap();
    let node = leader(dir.path()).await;
    let mut entries = entries_of_forty(&node, "together").await;
    entries.dedup();
    assert_eq!(entries.len(), 1, "one entry: {entries:?}");

    node.set_upgrade_pending(true);
    let mut entries = entries_of_forty(&node, "alone").await;
    entries.sort_unstable();
    entries.dedup();
    assert_eq!(entries.len(), 40, "an entry each: {entries:?}");
    node.shutdown().await;
}

/// The name of the file whose row the database of [`refusing`] does not take.
const POISON: &str = "poison";

/// A server that leads a group of one, and whose database does not take one name. An entry with that name would stop it, as
/// it would stop every server of a bigger group.
async fn refusing(dir: &std::path::Path) -> Arc<RaftNode> {
    let node = leader(dir).await;
    node.sm
        .lock()
        .conn
        .execute_batch(&format!(
            "create trigger no_poison before insert on objects when new.key = '{POISON}'
             begin select raise(abort, 'this name (test)'); end;"
        ))
        .unwrap();
    node
}

/// Nine people save something, and one of the requests is one that no server of the group can apply. Its sender hears that,
/// it is never in the log, and the other eight are saved. Without the trial the entry would be in the log, and the group would
/// stop there.
#[tokio::test]
async fn a_request_that_stops_every_server_is_not_logged() {
    let dir = tempfile::tempdir().unwrap();
    let node = refusing(dir.path()).await;
    let keys: Vec<String> = (0..9)
        .map(|n| {
            if n == 4 {
                POISON.into()
            } else {
                format!("file-{n}")
            }
        })
        .collect();
    let answers = join_all(keys.iter().map(|key| node.propose_to_log(put("d", key)))).await;
    for (key, answer) in keys.iter().zip(&answers) {
        if key == POISON {
            assert!(matches!(answer, Ok(RaftResponse::Error(_))), "{answer:?}");
        } else {
            assert_eq!(etag(answer), key);
        }
    }
    // alone in its entry it is refused as well
    let alone = node.propose_to_log(put("d", POISON)).await;
    assert!(matches!(alone, Ok(RaftResponse::Error(_))), "{alone:?}");
    let after = node.propose_to_log(put("d", "after")).await;
    assert_eq!(etag(&after), "after", "the group goes on");
    assert!(node.metrics().running_state.is_ok());
    let stored = node.sm.lock().object("d", POISON, false).unwrap();
    assert!(stored.is_none(), "{stored:?}");
    node.shutdown().await;
}

/// What may not share an entry is tried as well.
#[tokio::test]
async fn what_goes_alone_is_tried_too() {
    let dir = tempfile::tempdir().unwrap();
    let node = leader(dir.path()).await;
    assert!(node.propose_to_log(put("d", "a")).await.is_ok());
    node.sm
        .lock()
        .conn
        .execute_batch(
            "create trigger no_purge before delete on objects
             begin select raise(abort, 'no purge (test)'); end;",
        )
        .unwrap();
    certain(&node).await;
    let purge = RaftRequest::BucketPurge {
        bucket: "d".into(),
        at: 1,
    };
    let answer = node.propose_to_log(purge).await;
    assert!(matches!(answer, Ok(RaftResponse::Error(_))), "{answer:?}");
    let after = node.propose_to_log(put("d", "after")).await;
    assert_eq!(etag(&after), "after", "the group goes on");
    node.shutdown().await;
}

/// The disk of the leader is full. That is no fault of the request: its sender hears that it was not logged and may send it
/// again, and it is saved once there is room.
#[tokio::test]
async fn a_full_disk_refuses_nobody_for_good() {
    let dir = tempfile::tempdir().unwrap();
    let node = leader(dir.path()).await;
    assert!(node.propose_to_log(put("d", "first")).await.is_ok());
    let sql = |sql: &str| node.sm.lock().conn.execute_batch(sql).unwrap();
    let pages: i64 = node
        .sm
        .lock()
        .conn
        .query_row("pragma page_count", [], |row| row.get(0))
        .unwrap();
    sql(&format!("pragma max_page_count = {pages}"));
    let long = "k".repeat(ByteSize::kib(256).to_usize());
    let full = node.propose_to_log(put("d", &long)).await;
    assert!(
        matches!(full, Err(ProposeError::NotProposed(_))),
        "{full:?}"
    );
    assert!(node.metrics().running_state.is_ok(), "no entry stopped it");
    sql("pragma max_page_count = 1073741823");
    let room = node.propose_to_log(put("d", &long)).await;
    assert_eq!(etag(&room), long);
    node.shutdown().await;
}

/// A server that does not lead tries no entry: it says who leads.
#[tokio::test]
async fn a_server_that_does_not_lead_says_so() {
    crate::util::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    // the other server is not there, so nobody has a majority
    let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
    let answer = node.propose_to_log(put("d", "a")).await;
    assert!(
        matches!(answer, Err(ProposeError::NotLeader(None))),
        "{answer:?}"
    );
    node.shutdown().await;
}
