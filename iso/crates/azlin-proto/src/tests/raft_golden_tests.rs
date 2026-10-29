//! M48: every Raft entry variant's encoding, pinned in `raft_golden.txt`. An entry a node logged
//! is read back by every member of its group, and by the node itself after an upgrade or a
//! rollback, so the bytes of a variant never change. A new shape is a new variant, appended last,
//! with a higher [`PROTOCOL`] ([`RaftRequest::protocol`]): leaders propose it only once every
//! node of the group speaks it ([`protocol_gate`]).

use crate::placement::liveness::{Liveness, Subject};
use crate::raft::*;

fn locator() -> Locator {
    Locator {
        disk: "d1".into(),
        volume: 3,
        offset: 4096,
        len: 1024,
        blake3: [9; 32],
    }
}

fn chunk_block() -> ChunkRef {
    ChunkRef {
        id: [1; 16],
        len: 4096,
        piece_len: 1024,
        rot: 2,
        pieces: vec![Some(locator()), None],
        blake3: [0; 32],
        epoch: 0,
    }
}

fn chunk_placed() -> ChunkRef {
    ChunkRef {
        id: [2; 16],
        len: 100,
        piece_len: 32,
        rot: 0,
        pieces: vec![],
        blake3: [5; 32],
        epoch: 3,
    }
}

const AT: i64 = 1_700_000_002;

fn meta() -> ObjectMeta {
    ObjectMeta {
        version: 0,
        size: 4196,
        etag: "etag".into(),
        content_type: Some("text/plain".into()),
        user_meta: vec![("k".into(), "v".into())],
        created_at: 1_700_000_000,
        chunks: vec![chunk_block(), chunk_placed()],
        cache_control: Some("no-cache".into()),
        content_disposition: None,
        content_encoding: Some("gzip".into()),
        deleted_at: None,
    }
}

fn part() -> PartMeta {
    PartMeta {
        number: 2,
        size: 5_242_880,
        etag: "pe".into(),
        chunks: vec![chunk_placed()],
        at: 1_700_000_001,
    }
}

fn proof() -> Proof {
    Proof {
        session: [3; 16],
        object: 1,
        receipts: vec![],
        missing: vec![([2; 16], 0b100)],
        shards: vec![([2; 16], vec![(0, 7, [4; 32])])],
        checked: true,
    }
}

const QUOTA: QuotaCheck = QuotaCheck::Enforce(StoredBytes(1 << 40));

fn put() -> RaftRequest {
    RaftRequest::Put {
        bucket: "b".into(),
        key: "k".into(),
        meta: meta(),
        if_match: Some("\"etag\"".into()),
        if_none_match_any: false,
        quota: QUOTA,
    }
}

/// One example of every variant, by the name `raft_golden.txt` gives it.
fn examples() -> Vec<(&'static str, RaftRequest)> {
    let b = || "b".to_string();
    vec![
        ("put", put()),
        (
            "delete",
            RaftRequest::Delete {
                bucket: b(),
                key: "k".into(),
                at: AT,
                if_match: None,
            },
        ),
        (
            "multipart_create",
            RaftRequest::MultipartCreate {
                bucket: b(),
                key: "k".into(),
                upload_id: "u1".into(),
                content_type: Some("text/plain".into()),
                user_meta: vec![("a".into(), "b".into())],
                at: AT,
            },
        ),
        (
            "part_put",
            RaftRequest::PartPut {
                bucket: b(),
                upload_id: "u1".into(),
                part: part(),
                quota: QuotaCheck::Exempt(ExemptReason::OffsiteRestore),
            },
        ),
        (
            "multipart_complete",
            RaftRequest::MultipartComplete {
                bucket: b(),
                key: "k".into(),
                upload_id: "u1".into(),
                parts: vec![(1, "e1".into()), (2, "e2".into())],
                at: AT,
                if_match: None,
                if_none_match_any: true,
                quota: QuotaCheck::Enforce(StoredBytes(5)),
            },
        ),
        (
            "multipart_abort",
            RaftRequest::MultipartAbort {
                bucket: b(),
                upload_id: "u1".into(),
                at: AT,
            },
        ),
        (
            "piece_relocated",
            RaftRequest::PieceRelocated {
                chunk_id: [1; 16],
                slot: 1,
                locator: Some(locator()),
            },
        ),
        (
            "bucket_purge",
            RaftRequest::BucketPurge {
                bucket: b(),
                at: AT,
            },
        ),
        (
            "restore",
            RaftRequest::Restore {
                bucket: b(),
                prefix: "p/".into(),
                as_of: 1_699_000_000,
                at: AT,
            },
        ),
        (
            "retention",
            RaftRequest::Retention {
                at: AT,
                uploads_before: 1_699_500_000,
                cold_before: 1_699_600_000,
                purge: vec![(b(), 1_698_000_000)],
            },
        ),
        (
            "cold_moved",
            RaftRequest::ColdMoved {
                slot: 2,
                moves: vec![([1; 16], locator())],
            },
        ),
        ("noop", RaftRequest::Noop),
        (
            "session_open",
            RaftRequest::SessionOpen {
                bucket: b(),
                session: [3; 16],
                nonce: [6; 32],
                reserved: 1 << 20,
                chunk_limit: 4,
                ttl_secs: 3600,
                at: AT,
                quota: QUOTA,
                replaces: Some("k".into()),
            },
        ),
        (
            "session_abort",
            RaftRequest::SessionAbort {
                session: [3; 16],
                at: AT,
            },
        ),
        (
            "commit",
            RaftRequest::Commit {
                bucket: b(),
                key: "k".into(),
                meta: meta(),
                if_match: None,
                if_none_match_any: false,
                quota: QUOTA,
                proof: proof(),
            },
        ),
        (
            "part_commit",
            RaftRequest::PartCommit {
                bucket: b(),
                upload_id: "u1".into(),
                part: part(),
                quota: QUOTA,
                proof: proof(),
            },
        ),
        (
            "liveness",
            RaftRequest::Liveness {
                reporter: 2,
                at: AT,
                entries: vec![
                    LiveFact::from((
                        Subject::Disk(4),
                        Liveness::Down {
                            since: 1_700_000_000,
                            io_errors: true,
                        },
                    )),
                    LiveFact::from((Subject::Server(1), Liveness::Up)),
                    LiveFact::from((
                        Subject::Dc(1),
                        Liveness::Maintenance {
                            until: 1_700_086_400,
                        },
                    )),
                ],
            },
        ),
        ("found_group", RaftRequest::FoundGroup { id: "g-1".into() }),
        (
            "charged",
            RaftRequest::Charged {
                share: "s1".into(),
                cap_bytes: 1 << 30,
                inner: Box::new(put()),
            },
        ),
        (
            "gc_done",
            RaftRequest::GcDone {
                before: 1_699_913_600,
            },
        ),
        (
            "drain_advice",
            RaftRequest::DrainAdvice {
                reporter: 2,
                at: AT,
                disks: vec![4, 7],
            },
        ),
        (
            "delete_moved",
            RaftRequest::DeleteMoved {
                bucket: b(),
                key: "k".into(),
                at: AT,
            },
        ),
        (
            "put_if_moved",
            RaftRequest::PutIfMoved {
                inner: Box::new(put()),
            },
        ),
    ]
}

/// `raft_golden.txt`: (name, protocol, bytes).
fn golden() -> Vec<(String, u32, Vec<u8>)> {
    include_str!("raft_golden.txt")
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut f = l.split_whitespace();
            let name = f.next().unwrap().to_string();
            let protocol = f.next().unwrap().parse().unwrap();
            let bytes = crate::hex_decode(f.next().unwrap()).unwrap();
            (name, protocol, bytes)
        })
        .collect()
}

/// Every variant still encodes to its pinned bytes, the pinned bytes still read back as the
/// example, and each variant keeps its protocol.
#[test]
fn every_raft_entry_variant_keeps_its_encoding_and_its_protocol() {
    let golden = golden();
    let mut changed = Vec::new();
    for (name, req) in examples() {
        let (_, protocol, bytes) = golden
            .iter()
            .find(|(n, _, _)| n == name)
            .unwrap_or_else(|| panic!("{name} has no line in raft_golden.txt"));
        let got = postcard::to_allocvec(&req).unwrap();
        if &got != bytes {
            changed.push(format!("{name} {protocol} {}", crate::hex(&got)));
        }
        let back: RaftRequest = postcard::from_bytes(bytes).unwrap();
        assert_eq!(back, req, "{name}");
        assert_eq!(req.protocol(), *protocol, "{name}");
        assert!(req.protocol() <= PROTOCOL, "{name}");
    }
    assert!(
        changed.is_empty(),
        "an entry's bytes changed (a changed shape is a new variant with a higher protocol):\n{}",
        changed.join("\n")
    );
    assert_eq!(golden.len(), examples().len(), "one line per example");
}

/// Every variant has its example: the fixtures cover the variant indexes 0 to the last one, and
/// the index after it is no variant (a variant added without a fixture is one).
#[test]
fn every_raft_entry_variant_has_a_fixture() {
    let mut seen: Vec<u8> = examples()
        .iter()
        .map(|(_, r)| postcard::to_allocvec(r).unwrap()[0])
        .collect();
    seen.sort_unstable();
    seen.dedup();
    let last = *seen.last().unwrap();
    assert_eq!(seen, (0..=last).collect::<Vec<u8>>());
    match postcard::from_bytes::<RaftRequest>(&[last + 1]) {
        Err(postcard::Error::SerdeDeCustom) => {}
        other => panic!(
            "variant {} exists and has no fixture in raft_golden.txt: {other:?}",
            last + 1
        ),
    }
    // the newest protocol is one an example speaks
    assert_eq!(
        examples().iter().map(|(_, r)| r.protocol()).max(),
        Some(PROTOCOL)
    );
}
