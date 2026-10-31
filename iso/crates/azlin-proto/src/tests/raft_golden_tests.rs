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
        (
            "proposed",
            RaftRequest::Proposed {
                id: [4; 16],
                from: 2,
                at: AT,
                inner: Box::new(RaftRequest::Delete {
                    bucket: b(),
                    key: "k".into(),
                    at: AT,
                    if_match: None,
                }),
            },
        ),
        (
            "purge_bucket_page",
            RaftRequest::PurgeBucketPage {
                bucket: b(),
                at: AT,
                limit: 1000,
            },
        ),
        (
            "retention_page",
            RaftRequest::RetentionPage {
                at: AT,
                uploads_before: 1_699_500_000,
                cold_before: 1_699_600_000,
                purge: vec![(b(), 1_698_000_000)],
                limit: 1000,
            },
        ),
        (
            "restore_page",
            RaftRequest::RestorePage {
                bucket: b(),
                prefix: "p/".into(),
                as_of: 1_699_000_000,
                at: AT,
                after: Some("p/a".into()),
                limit: 1000,
            },
        ),
        (
            "put_if_absent",
            RaftRequest::PutIfAbsent {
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

/// The authority table's row of `req` as this test names it.
fn authority(req: &RaftRequest) -> String {
    match req.origin() {
        Origin::Leader => "leader".into(),
        Origin::Operator => "operator".into(),
        Origin::Reporter(Speaker::Slot(s)) => format!("slot {s}"),
        Origin::Reporter(Speaker::Server(n)) => format!("server {n}"),
        Origin::Opener(session) => format!("opener {}", crate::hex(&session[..2])),
        Origin::Member => "member".into(),
    }
}

/// RF4 (K12-1): every Raft entry variant has its row in the authority table
/// ([`RaftRequest::origin`]), as this list pins it. Every variant has an example above (the
/// fixture test checks that), so a variant added without a row here fails. Only the leader's
/// own ticks and the operator's orders are leader-only; a report speaks for the server it
/// names; a session's commit and abort belong to the server that opened it.
#[test]
fn k12_1_every_raft_entry_variant_has_an_authority_row() {
    let rows: &[(&str, &str)] = &[
        ("put", "member"),
        ("delete", "member"),
        ("multipart_create", "member"),
        ("part_put", "member"),
        ("multipart_complete", "member"),
        ("multipart_abort", "member"),
        ("piece_relocated", "slot 1"),
        ("bucket_purge", "leader"),
        ("restore", "operator"),
        ("retention", "leader"),
        ("cold_moved", "slot 2"),
        ("noop", "leader"),
        ("session_open", "member"),
        ("session_abort", "opener 0303"),
        ("commit", "opener 0303"),
        ("part_commit", "opener 0303"),
        ("liveness", "server 2"),
        ("found_group", "leader"),
        ("charged", "member"),
        ("gc_done", "leader"),
        ("drain_advice", "server 2"),
        ("delete_moved", "member"),
        ("put_if_moved", "member"),
        ("proposed", "member"),
        ("purge_bucket_page", "leader"),
        ("retention_page", "leader"),
        ("restore_page", "operator"),
        ("put_if_absent", "member"),
    ];
    let mut wrong = Vec::new();
    for (name, req) in examples() {
        let Some((_, want)) = rows.iter().find(|(n, _)| *n == name) else {
            panic!("{name} has no row in the authority table this test pins");
        };
        let got = authority(&req);
        if got != *want {
            wrong.push(format!("{name}: {got}, the table says {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(rows.len(), examples().len(), "one row per variant");
    // a missing mark is any reader's, a rebuilt piece only its slot's server's
    let missing = RaftRequest::PieceRelocated {
        chunk_id: [1; 16],
        slot: 4,
        locator: None,
    };
    assert_eq!(authority(&missing), "member");
    // a share's write and a move's late write are the write's
    let charged_commit = RaftRequest::Charged {
        share: "s".into(),
        cap_bytes: 1,
        inner: Box::new(
            examples()
                .into_iter()
                .find(|(n, _)| *n == "commit")
                .unwrap()
                .1,
        ),
    };
    assert_eq!(authority(&charged_commit), "opener 0303");
}

/// Every variant has a name of its own ([`RaftRequest::kind`]), which refusals and events use.
#[test]
fn every_raft_entry_variant_has_a_name_of_its_own() {
    let mut names: Vec<&str> = examples().iter().map(|(_, r)| r.kind()).collect();
    let n = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), n, "{names:?}");
}

/// K8-8 (TESTREVIEW27, report 2): every variant whose time the leader stamps reports that time
/// ([`RaftRequest::time`]), so the group's leader time follows every stamped entry; the leader's
/// own ticks carry the time they were made with, and the rest carry none.
#[test]
fn k8_8_every_stamped_variant_reports_its_time() {
    const T: i64 = 1_800_000_000;
    // the leader's ticks: their time is part of what they ask, not stamped
    let own_time = ["retention", "retention_page"];
    let no_time = [
        "piece_relocated",
        "cold_moved",
        "noop",
        "found_group",
        "gc_done",
    ];
    for (name, req) in examples() {
        let mut stamped = req.clone();
        stamped.stamp(T);
        let got = stamped.time();
        if own_time.contains(&name) {
            assert_eq!(got, req.time(), "{name} keeps its own time");
            assert!(got.is_some(), "{name}");
        } else if no_time.contains(&name) {
            assert_eq!(got, None, "{name} carries no time");
        } else {
            assert_eq!(got, Some(T), "K8-8: {name} stamped at {T} reports {got:?}");
        }
    }
}

/// RF4 (TESTREVIEW27, report 2): an entry's fingerprint leaves out what the leader fills in (its
/// time, the quota, a share's cap, the checked receipts), so the same entry proposed again has
/// the same one; another entry has another.
#[test]
fn rf4_the_fingerprint_is_what_the_entry_asks_for() {
    let mut again = put();
    again.stamp(AT + 99);
    if let Some((_, q)) = again.quota_mut() {
        *q = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    }
    assert_eq!(again.fingerprint(), put().fingerprint(), "stamped again");
    let mut other = put();
    if let RaftRequest::Put { key, .. } = &mut other {
        *key = "other".into();
    }
    assert_ne!(other.fingerprint(), put().fingerprint(), "another key");
    let charged = |cap: u64| RaftRequest::Charged {
        share: "s1".into(),
        cap_bytes: cap,
        inner: Box::new(put()),
    };
    assert_eq!(
        charged(1).fingerprint(),
        charged(2).fingerprint(),
        "the cap"
    );
    let commit = examples()
        .into_iter()
        .find(|(n, _)| *n == "commit")
        .unwrap()
        .1;
    let mut unchecked = commit.clone();
    if let Some((_, _, proof)) = unchecked.proof_mut() {
        proof.checked = false;
        proof.missing.clear();
        proof.shards.clear();
    }
    assert_eq!(
        unchecked.fingerprint(),
        commit.fingerprint(),
        "the leader's check"
    );
    // every example differs from every other
    let mut fps: Vec<[u8; 32]> = examples().iter().map(|(_, r)| r.fingerprint()).collect();
    let n = fps.len();
    fps.sort_unstable();
    fps.dedup();
    assert_eq!(fps.len(), n);
}
