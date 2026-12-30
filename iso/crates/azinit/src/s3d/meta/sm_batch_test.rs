//! An entry that holds several entries: each of them counts, and is answered, as if it stood alone in the log.

use azlin_proto::raft::{ObjectMeta, QuotaCheck, StoredBytes};

use super::*;

/// The server that writes the log in these tests.
const LEADER: u64 = 1;

fn put(key: &str, etag: &str) -> RaftRequest {
    RaftRequest::Put {
        bucket: "b".into(),
        key: key.into(),
        meta: ObjectMeta {
            etag: etag.into(),
            created_at: 100,
            ..ObjectMeta::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
    }
}

/// `put`, only while nobody has written the key.
fn put_new(key: &str) -> RaftRequest {
    RaftRequest::PutIfAbsent {
        inner: Box::new(put(key, "new")),
    }
}

fn delete(key: &str) -> RaftRequest {
    RaftRequest::Delete {
        bucket: "b".into(),
        key: key.into(),
        at: 200,
        if_match: None,
    }
}

/// `inner` as the leader logs it: under a request id, from the server that sent it.
fn sent(id: u8, from: u64, inner: RaftRequest) -> RaftRequest {
    RaftRequest::Proposed {
        id: [id; 16],
        from,
        at: 100,
        inner: Box::new(inner),
    }
}

fn entry(index: u64, req: RaftRequest) -> Entry {
    Entry {
        log_id: LogId::new(openraft::CommittedLeaderId::new(1, LEADER), index),
        payload: EntryPayload::Normal(req),
    }
}

fn batch(requests: Vec<RaftRequest>) -> RaftRequest {
    RaftRequest::Batch { requests }
}

/// The answers to a batch that applied.
fn answers(db: &MetaDb, index: u64, requests: Vec<RaftRequest>) -> Vec<RaftResponse> {
    let many = requests.len();
    match apply_entry(db, &entry(index, batch(requests)), None).unwrap() {
        RaftResponse::Batch(answers) => {
            assert_eq!(answers.len(), many, "one answer for each entry");
            answers
        }
        other => panic!("not the answer to a batch: {other:?}"),
    }
}

fn etag(db: &MetaDb, key: &str) -> Option<String> {
    db.object("b", key, false).unwrap().map(|meta| meta.etag)
}

/// Three people write in the same millisecond. One of them is refused, and the other two hear nothing of it.
#[test]
fn a_batch_gives_each_entry_its_own_answer() {
    let db = MetaDb::open_memory().unwrap();
    apply_entry(&db, &entry(1, put("taken", "old")), None).unwrap();
    let said = answers(
        &db,
        2,
        vec![
            sent(1, 2, put("a", "ea")),
            sent(2, 3, put_new("taken")),
            sent(3, 2, put("c", "ec")),
            sent(4, 2, delete("nothing here")),
        ],
    );
    assert!(
        matches!(
            said.as_slice(),
            [
                RaftResponse::Written { version: 2, etag: first, .. },
                RaftResponse::PreconditionFailed,
                RaftResponse::Written { version: 2, etag: third, .. },
                RaftResponse::Deleted { existed: false },
            ] if first == "ea" && third == "ec"
        ),
        "{said:?}"
    );
    assert_eq!(etag(&db, "a").as_deref(), Some("ea"));
    assert_eq!(etag(&db, "taken").as_deref(), Some("old"));
    assert_eq!(etag(&db, "c").as_deref(), Some("ec"));
}

/// An answer got lost, so the entry is sent once more, now in another batch and with other neighbours. It gets the
/// first answer again and is not written a second time.
#[test]
fn an_entry_that_comes_again_in_another_batch_gets_its_first_answer() {
    let db = MetaDb::open_memory().unwrap();
    let first = answers(&db, 1, vec![sent(1, 2, put("a", "ea"))]);
    let again = answers(
        &db,
        2,
        vec![sent(2, 2, put("b", "eb")), sent(1, 2, put("a", "ea"))],
    );
    assert_eq!(again.get(1), first.first());
    assert_eq!(db.versions("b", "a").unwrap().len(), 1);
}

/// What may not be in a batch is refused by every server in the same way. If the database refused it instead, all
/// servers of the group would stop at this entry.
#[test]
fn a_batch_with_two_writes_of_one_object_or_a_batch_in_it_stops_nobody() {
    let db = MetaDb::open_memory().unwrap();
    let said = answers(
        &db,
        1,
        vec![
            sent(1, 2, put("a", "first")),
            sent(2, 3, put("a", "second")),
            batch(vec![put("inside", "e")]),
            sent(3, 2, batch(vec![put("inside", "e")])),
            sent(4, 2, put("b", "eb")),
        ],
    );
    assert!(
        matches!(
            said.as_slice(),
            [
                RaftResponse::Written { .. },
                RaftResponse::Error(_),
                RaftResponse::Error(_),
                RaftResponse::Error(_),
                RaftResponse::Written { .. },
            ]
        ),
        "{said:?}"
    );
    assert_eq!(etag(&db, "a").as_deref(), Some("first"));
    assert_eq!(etag(&db, "inside"), None);
    apply_entry(&db, &entry(2, put("a", "later")), None).unwrap();
    assert_eq!(etag(&db, "a").as_deref(), Some("later"));
}

/// Only the leader may delete a whole bucket. Another server cannot bring that in as one entry among others either.
#[test]
fn an_entry_in_a_batch_needs_the_same_sender_as_one_alone() {
    let db = MetaDb::open_memory().unwrap();
    apply_entry(&db, &entry(1, put("a", "ea")), None).unwrap();
    let purge = |from| {
        let purge = RaftRequest::BucketPurge {
            bucket: "b".into(),
            at: 300,
        };
        sent(from as u8, from, purge)
    };
    let said = answers(&db, 2, vec![purge(2)]);
    assert!(
        matches!(said.as_slice(), [RaftResponse::Error(why)] if why.contains("only the leader")),
        "{said:?}"
    );
    assert_eq!(etag(&db, "a").as_deref(), Some("ea"));
    let said = answers(&db, 3, vec![purge(LEADER)]);
    assert!(
        matches!(said.as_slice(), [RaftResponse::Purged { objects: 1, .. }]),
        "{said:?}"
    );
}

/// The database fails at the second entry. Nothing of the batch stays, also not the first one, which was fine: the
/// server applies the whole entry again after it was repaired.
#[test]
fn a_batch_that_the_database_stops_leaves_nothing_behind() {
    let db = MetaDb::open_memory().unwrap();
    apply_entry(&db, &entry(1, put("a", "ea")), None).unwrap();
    db.conn
        .execute_batch("alter table uploads rename to uploads_away")
        .unwrap();
    let upload = RaftRequest::MultipartCreate {
        bucket: "b".into(),
        key: "large".into(),
        upload_id: "u".into(),
        content_type: None,
        user_meta: Vec::new(),
        at: 100,
    };
    let both = entry(2, batch(vec![put("b", "eb"), upload]));
    let (said, stopped) = apply_entries(&db, std::slice::from_ref(&both), None, None, None);
    assert!(said.is_empty());
    let stopped = stopped.expect("it stops at the batch");
    assert_eq!(stopped.what, "a batch of 2");
    assert_eq!(etag(&db, "b"), None);

    db.conn
        .execute_batch("alter table uploads_away rename to uploads")
        .unwrap();
    let (said, stopped) = apply_entries(&db, &[both], None, None, None);
    assert!(stopped.is_none());
    assert_eq!(said.len(), 1);
    assert_eq!(etag(&db, "b").as_deref(), Some("eb"));
}
