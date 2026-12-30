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
        size: crate::units::ByteSize::new(4196),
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
        size: crate::units::ByteSize::new(5_242_880),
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
        (
            "piece_missing",
            RaftRequest::PieceMissing {
                chunk_id: [4; 16],
                slot: 2,
                k: 3,
            },
        ),
        (
            "batch",
            RaftRequest::Batch {
                requests: vec![
                    RaftRequest::Proposed {
                        id: [6; 16],
                        from: 2,
                        at: AT,
                        inner: Box::new(put()),
                    },
                    RaftRequest::Noop,
                ],
            },
        ),
        (
            "registry",
            RaftRequest::Registry {
                from: OrderFrom::Somebody,
                at: AT,
                sure: Sure::Agreed,
                order: vec![4, 5],
                objects: Some(Box::new(put())),
            },
        ),
        (
            "asked",
            RaftRequest::Asked {
                by: vec![6, 7, 8],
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

/// The line `raft_golden.txt` holds for an example: `name protocol hex`, computed here.
fn line(name: &str, req: &RaftRequest) -> String {
    let bytes = postcard::to_allocvec(req).unwrap();
    format!("{name} {} {}", req.protocol(), crate::hex(&bytes))
}

/// What the golden lines say of `examples`: the lines of the examples whose bytes changed (a
/// changed encoding), and the lines of those that have none (a new variant), both computed here.
fn against(
    examples: &[(&str, RaftRequest)],
    golden: &[(String, u32, Vec<u8>)],
) -> (Vec<String>, Vec<String>) {
    let (mut changed, mut missing) = (Vec::new(), Vec::new());
    for (name, req) in examples {
        let got = postcard::to_allocvec(req).unwrap();
        match golden.iter().find(|(n, _, _)| n == name) {
            None => missing.push(line(name, req)),
            Some((_, _, bytes)) if *bytes != got => changed.push(line(name, req)),
            Some(_) => {}
        }
    }
    (changed, missing)
}

/// `text` with `lines` after it, one per line.
fn appended(text: &str, lines: &[String]) -> String {
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    for l in lines {
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// A golden file of this directory.
fn golden_file(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/tests")
        .join(name)
}

/// The missing lines of golden file `file`: under `UPDATE_PINS=1` appended to it (computed by the
/// code, never by hand), else a failure that prints them.
fn add_or_print(file: &str, missing: &[String]) {
    if missing.is_empty() {
        return;
    }
    let path = golden_file(file);
    if !crate::pins::updating() {
        panic!(
            "{file} has no line for these examples; the lines, computed here (regenerate: {}):\n{}",
            crate::pins::REGENERATE,
            missing.join("\n")
        );
    }
    let text = std::fs::read_to_string(&path).unwrap();
    crate::pins::file(&path, &appended(&text, missing));
}

/// The pin (M48, ARCH27 RF12): every variant still encodes to its pinned bytes, the pinned bytes
/// still read back as the example, and each variant keeps its protocol. A variant without a line
/// fails with the line it needs, and `UPDATE_PINS=1` appends it; a pinned line is never rewritten
/// (a changed shape is a new variant with a higher protocol).
#[test]
fn rf12_pin_raft_golden() {
    let updating = crate::pins::updating();
    let golden = golden();
    let examples = examples();
    let (changed, missing) = against(&examples, &golden);
    assert!(
        changed.is_empty(),
        "an entry's bytes changed: a changed shape is a new variant with a higher protocol, and \
         UPDATE_PINS never rewrites a pinned line (a line written by hand for a variant no release \
         carried yet may be deleted, then regenerated). Their bytes now:\n{}",
        changed.join("\n")
    );
    add_or_print("raft_golden.txt", &missing);
    if updating && !missing.is_empty() {
        // written: the next run reads them back
        return;
    }
    for (name, req) in &examples {
        let (_, protocol, bytes) = golden.iter().find(|(n, _, _)| n == name).unwrap();
        let back: RaftRequest = postcard::from_bytes(bytes).unwrap();
        assert_eq!(&back, req, "{name}");
        assert_eq!(req.protocol(), *protocol, "{name}");
        assert!(req.protocol() <= PROTOCOL, "{name}");
    }
    assert_eq!(golden.len(), examples.len(), "one line per example");
}

/// ARCH27 K9 (the golden hex was written by hand: a new variant panicked without printing its
/// bytes): a variant without a line is named with the line it needs, computed from the example;
/// a changed one is told apart; and the line is appended after the file's own text.
#[test]
fn rf12_a_variant_without_a_golden_line_gets_its_line_computed() {
    let examples = examples();
    let golden = golden();
    let last = examples.last().unwrap();
    let without_last: Vec<_> = golden
        .iter()
        .filter(|(n, _, _)| n != last.0)
        .cloned()
        .collect();
    let (changed, missing) = against(&examples, &without_last);
    assert!(changed.is_empty(), "{changed:?}");
    assert_eq!(missing.len(), 1);
    let (_, protocol, bytes) = golden.iter().find(|(n, _, _)| n == last.0).unwrap();
    assert_eq!(
        missing[0],
        format!("{} {protocol} {}", last.0, crate::hex(bytes)),
        "the printed line is the pinned one"
    );
    let mut tampered = golden.clone();
    tampered[0].2.push(0);
    let (changed, missing) = against(&examples, &tampered);
    assert_eq!(
        (changed.len(), missing.len()),
        (1, 0),
        "a changed line is no missing one"
    );
    assert_eq!(
        appended("# head\nput 1 00", &["x 2 01".to_string()]),
        "# head\nput 1 00\nx 2 01\n"
    );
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

/// TESTREVIEW27 raft_golden_tests.rs:344: the enums inside the entries are pinned as the entry
/// enum is. Every variant of `QuotaCheck`, `ExemptReason`, `LiveSubject` and `LiveState` (the
/// matches below have no wildcard, so a new one does not compile until it is listed) encodes
/// as its index, the indexes run 0..=last, no index after the last decodes (a variant appended
/// without a fixture and a protocol bump fails here), and every one is in an example of
/// raft_golden.txt.
#[test]
fn every_nested_raft_enum_variant_has_a_fixture() {
    fn indexes<T: serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug>(
        name: &str,
        all: &[T],
    ) {
        let seen: Vec<u8> = all
            .iter()
            .map(|v| postcard::to_allocvec(v).unwrap()[0])
            .collect();
        let want: Vec<u8> = (0..all.len() as u8).collect();
        assert_eq!(seen, want, "{name}: the variants in their order");
        let next = all.len() as u8;
        match postcard::from_bytes::<T>(&[next]) {
            Err(postcard::Error::SerdeDeCustom) => {}
            other => panic!("{name}: variant {next} exists and is not listed here: {other:?}"),
        }
    }
    let from = |f: OrderFrom| match f {
        OrderFrom::Somebody | OrderFrom::Leader => f,
    };
    indexes(
        "OrderFrom",
        &[from(OrderFrom::Somebody), from(OrderFrom::Leader)],
    );
    let quota = |q: QuotaCheck| match q {
        QuotaCheck::Enforce(_) | QuotaCheck::Exempt(_) => q,
    };
    let exempt = |e: ExemptReason| match e {
        ExemptReason::OffsiteRestore => e,
    };
    let subject = |s: LiveSubject| match s {
        LiveSubject::Disk(_) | LiveSubject::Server(_) | LiveSubject::Dc(_) => s,
    };
    let state = |s: LiveState| match s {
        LiveState::Up | LiveState::Down { .. } | LiveState::Maintenance { .. } => s,
    };
    indexes(
        "QuotaCheck",
        &[
            quota(QuotaCheck::Enforce(StoredBytes(1))),
            quota(QuotaCheck::Exempt(ExemptReason::OffsiteRestore)),
        ],
    );
    indexes("ExemptReason", &[exempt(ExemptReason::OffsiteRestore)]);
    indexes(
        "LiveSubject",
        &[
            subject(LiveSubject::Disk(1)),
            subject(LiveSubject::Server(1)),
            subject(LiveSubject::Dc(1)),
        ],
    );
    indexes(
        "LiveState",
        &[
            state(LiveState::Up),
            state(LiveState::Down {
                since: 1,
                io_errors: false,
            }),
            state(LiveState::Maintenance { until: 1 }),
        ],
    );
    // every one of them is in an example the golden file pins
    let shown = format!("{:?}", examples());
    for v in [
        "Enforce(",
        "Exempt(OffsiteRestore)",
        "Disk(",
        "Server(",
        "Dc(",
        "state: Up",
        "Down {",
        "Maintenance {",
    ] {
        assert!(shown.contains(v), "no example of raft_golden.txt has {v}");
    }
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
        // any reader marks a piece missing; the leader keeps k locators per chunk, whoever asks
        ("piece_missing", "member"),
        ("batch", "leader"),
        ("registry", "member"),
        ("asked", "member"),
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
    // the leader's ticks: their time is part of what they ask, not stamped. The entries of a batch
    // were stamped before they were put together
    let own_time = ["retention", "retention_page", "batch"];
    let no_time = [
        "piece_relocated",
        "piece_missing",
        "cold_moved",
        "noop",
        "found_group",
        "gc_done",
    ];
    for (name, req) in examples() {
        let mut stamped = req.clone();
        stamped.stamp(T, Sure::Agreed);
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
    again.stamp(AT + 99, Sure::Agreed);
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

/// One example of every [`RaftResponse`] variant, by the name `raft_response_golden.txt` gives it.
fn response_examples() -> Vec<(&'static str, RaftResponse)> {
    vec![
        ("ok", RaftResponse::Ok),
        (
            "written",
            RaftResponse::Written {
                version: 7,
                etag: "etag".into(),
                last_modified: AT,
                size: 4196,
            },
        ),
        ("deleted", RaftResponse::Deleted { existed: true }),
        ("precondition_failed", RaftResponse::PreconditionFailed),
        ("quota_exceeded", RaftResponse::QuotaExceeded),
        ("not_found", RaftResponse::NotFound),
        ("no_such_upload", RaftResponse::NoSuchUpload),
        ("invalid_part", RaftResponse::InvalidPart),
        ("entity_too_small", RaftResponse::EntityTooSmall),
        ("restored", RaftResponse::Restored { objects: 3 }),
        (
            "purged",
            RaftResponse::Purged {
                objects: 3,
                bytes: 1 << 20,
            },
        ),
        ("error", RaftResponse::Error("no room".into())),
        ("no_such_session", RaftResponse::NoSuchSession),
        (
            "purged_page",
            RaftResponse::PurgedPage {
                objects: 1000,
                bytes: 1 << 30,
                more: true,
            },
        ),
        (
            "restored_page",
            RaftResponse::RestoredPage {
                objects: 1000,
                next: Some("p/a".into()),
            },
        ),
        (
            "batch",
            RaftResponse::Batch(vec![
                RaftResponse::Ok,
                RaftResponse::Error("no room".into()),
            ]),
        ),
        (
            "registry",
            RaftResponse::Registry {
                answer: vec![1, 2, 3],
                objects: Some(Box::new(RaftResponse::Ok)),
            },
        ),
        ("right_gone", RaftResponse::RightGone),
    ]
}

/// `raft_response_golden.txt`: (name, bytes).
fn response_golden() -> Vec<(String, Vec<u8>)> {
    include_str!("raft_response_golden.txt")
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut f = l.split_whitespace();
            let name = f.next().unwrap().to_string();
            let bytes = crate::hex_decode(f.next().unwrap()).unwrap();
            (name, bytes)
        })
        .collect()
}

/// The pin (TESTREVIEW27 raft_golden_tests.rs:316, ARCH27 RF12): a [`RaftResponse`] is stored
/// postcard-encoded with its request id (meta.db's `requests`) and read back when the entry comes
/// again, so a variant's bytes never change either: reordering them would stop every replica at
/// its next repeated entry. Every variant has its line (`UPDATE_PINS=1` appends a missing one,
/// computed here), the pinned bytes read back as the example, and the index after the last
/// variant is none.
#[test]
fn rf12_pin_raft_response_golden() {
    let updating = crate::pins::updating();
    let golden = response_golden();
    let examples = response_examples();
    let (mut changed, mut missing) = (Vec::new(), Vec::new());
    for (name, resp) in &examples {
        let got = postcard::to_allocvec(resp).unwrap();
        let line = format!("{name} {}", crate::hex(&got));
        match golden.iter().find(|(n, _)| n == name) {
            None => missing.push(line),
            Some((_, bytes)) if *bytes != got => changed.push(line),
            Some(_) => {}
        }
    }
    assert!(
        changed.is_empty(),
        "a response's bytes changed: a changed shape is a new variant, appended last. Now:\n{}",
        changed.join("\n")
    );
    add_or_print("raft_response_golden.txt", &missing);
    if !(updating && !missing.is_empty()) {
        for (name, resp) in &examples {
            let (_, bytes) = golden.iter().find(|(n, _)| n == name).unwrap();
            let back: RaftResponse = postcard::from_bytes(bytes).unwrap();
            assert_eq!(&back, resp, "{name}");
        }
        assert_eq!(golden.len(), examples.len(), "one line per example");
    }
    let mut seen: Vec<u8> = examples
        .iter()
        .map(|(_, r)| postcard::to_allocvec(r).unwrap()[0])
        .collect();
    seen.sort_unstable();
    seen.dedup();
    let last = *seen.last().unwrap();
    assert_eq!(seen, (0..=last).collect::<Vec<u8>>());
    match postcard::from_bytes::<RaftResponse>(&[last + 1]) {
        Err(postcard::Error::SerdeDeCustom) => {}
        other => panic!(
            "RaftResponse variant {} exists and has no example here: {other:?}",
            last + 1
        ),
    }
}

/// TESTREVIEW27 (raft_golden_tests.rs:344): the variants nested in an entry are pinned as the
/// entry's are. The examples hold every variant of [`QuotaCheck`], [`ExemptReason`],
/// [`LiveSubject`] and [`LiveState`], and the index after the last is none: a variant appended to
/// one without its example (and a higher protocol, or old nodes stop on it) fails here.
#[test]
fn rf12_every_variant_nested_in_an_entry_has_an_example() {
    fn none_at<T: serde::de::DeserializeOwned + std::fmt::Debug>(what: &str, index: u8) {
        match postcard::from_bytes::<T>(&[index, 0, 0, 0, 0, 0, 0, 0, 0, 0]) {
            Err(postcard::Error::SerdeDeCustom) => {}
            other => panic!(
                "{what} has a variant {index} the examples of raft_golden_tests.rs do not hold: {other:?}"
            ),
        }
    }
    none_at::<QuotaCheck>("QuotaCheck", 2);
    none_at::<ExemptReason>("ExemptReason", 1);
    none_at::<LiveSubject>("LiveSubject", 3);
    none_at::<LiveState>("LiveState", 3);
    let all: String = examples().iter().map(|(_, r)| format!("{r:?}")).collect();
    for variant in [
        "quota: Enforce(",
        "quota: Exempt(OffsiteRestore)",
        "subject: Disk(",
        "subject: Server(",
        "subject: Dc(",
        "state: Up",
        "state: Down {",
        "state: Maintenance {",
    ] {
        assert!(all.contains(variant), "no example holds {variant}");
    }
}

/// A batch speaks for its entries: it needs the protocol of the newest of them, carries the latest of their times,
/// and nobody but the leader may send one, whoever sent the entries in it.
#[test]
fn a_batch_says_of_itself_what_its_entries_say() {
    let at = |at| RaftRequest::Retention {
        at,
        uploads_before: 0,
        cold_before: 0,
        purge: Vec::new(),
    };
    let batch = |requests| RaftRequest::Batch { requests };
    let empty = batch(Vec::new());
    assert_eq!((empty.protocol(), empty.time()), (BATCH_PROTOCOL, None));
    assert!(empty.each().is_empty());
    assert!(!empty.is_user_write());

    let mixed = batch(vec![at(7), put(), at(5)]);
    assert_eq!(mixed.protocol(), BATCH_PROTOCOL);
    assert_eq!(mixed.time(), put().time().max(Some(7)));
    assert_eq!(batch(vec![at(5), at(9), at(7)]).time(), Some(9));
    assert!(mixed.is_user_write());
    assert!(!batch(vec![at(5)]).is_user_write());
    assert_eq!(put().origin(), Origin::Member);
    assert_eq!(mixed.origin(), Origin::Leader);
    assert_eq!((mixed.bucket(), mixed.key()), (None, None));

    // one entry alone is a list of itself
    assert_eq!(mixed.each(), [at(7), put(), at(5)]);
    assert_eq!(put().each(), [put()]);
}

/// An order of the registry with a commit beside it is one entry for whoever looks at the commit: the same server has
/// to send it, the leader checks the same receipts and stamps the same quota. Without a commit it writes no file.
#[test]
fn an_order_of_the_registry_shows_the_change_of_objects_beside_it() {
    let commit = || {
        let mut all = examples().into_iter();
        all.find(|(name, _)| *name == "commit").unwrap().1
    };
    let order = |from, objects: Option<RaftRequest>| RaftRequest::Registry {
        from,
        at: 0,
        sure: Sure::NotAgreed,
        order: vec![1],
        objects: objects.map(Box::new),
    };
    let asked = |inner| RaftRequest::Asked {
        by: vec![2],
        inner: Box::new(inner),
    };
    let mut both = asked(order(OrderFrom::Somebody, Some(commit())));
    assert_eq!(both.origin(), commit().origin());
    assert_eq!(both.bucket(), commit().bucket());
    assert_eq!(both.key(), commit().key());
    assert_eq!(both.uncharged(), &commit());
    assert!(both.is_user_write());
    assert_eq!(both.quota_mut(), commit().quota_mut());
    assert_eq!(both.proof_mut(), commit().proof_mut());
    // what another server says about the time counts for nobody: the leader writes it each time
    both.stamp(76, Sure::NotAgreed);
    assert_eq!((both.time(), both.agreed_time()), (Some(76), None));
    both.stamp(77, Sure::Agreed);
    assert_eq!((both.time(), both.agreed_time()), (Some(77), Some(77)));
    let numbered = |at, inner| RaftRequest::Proposed {
        id: [1; 16],
        from: 1,
        at,
        inner: Box::new(inner),
    };
    let mut unsure = both.clone();
    unsure.stamp(99, Sure::NotAgreed);
    let batch = RaftRequest::Batch {
        requests: vec![numbered(77, both.clone()), numbered(99, unsure), put()],
    };
    assert_eq!(batch.agreed_time(), Some(77), "the latest that is agreed");
    assert_eq!(both.uncharged().time(), Some(77));
    assert_eq!(both.protocol(), REGISTRY_PROTOCOL);

    // another right, another order or another commit is another entry; another time is the same one
    let one = asked(order(OrderFrom::Somebody, Some(commit())));
    assert_eq!(one.fingerprint(), both.fingerprint());
    let alone = order(OrderFrom::Somebody, None);
    assert_ne!(one.fingerprint(), asked(alone.clone()).fingerprint());
    let by_another = RaftRequest::Asked {
        by: vec![3],
        inner: Box::new(alone.clone()),
    };
    assert_ne!(by_another.fingerprint(), asked(alone.clone()).fingerprint());

    assert_eq!(alone.origin(), Origin::Member);
    assert!(!alone.is_user_write());
    assert_eq!((alone.bucket(), alone.key()), (None, None));
    assert_eq!(alone.uncharged(), &alone);
    // the leader's own work is never taken from another server, whatever stands beside it
    let own = order(OrderFrom::Leader, Some(put()));
    assert_eq!(asked(own).origin(), Origin::Leader);
}
