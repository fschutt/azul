//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The node (`s3d/mod.rs`) and the S3 front's body writes: R29 (`/rpc/propose` takes leader-only entries from
//! any pinned peer), R39 (an empty or unknown-length PUT opened a session sized for 5 TiB; fixed).
//!
//! Both are checks of the code itself: the `/rpc/propose` arm and the session's size are only reachable
//! through a whole `Node` (TLS, control plane, stores), which no unit test builds. A fix that moves the logic
//! elsewhere should move these checks with it.

/// A source file with its `//` comments taken out (lines kept).
fn strip(src: &str) -> String {
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The code of `src` as the shared source gate reads it (`azlin_proto::pins::gate::code`: its
/// test items and comments left out by the lexer, wherever they are, every line kept).
fn code(src: &str) -> String {
    azlin_proto::pins::gate::code(src)
}

/// Every call of `call` (ending in its `(`) in `code`, as the text from that `(` to its matching `)`.
fn call_args<'a>(code: &'a str, call: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = code[from..].find(call) {
        let open = from + i + call.len() - 1;
        let mut depth = 0i32;
        let mut end = code.len();
        for (j, c) in code[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + j + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        out.push(&code[open..end]);
        from = open + 1;
    }
    out
}

/// R29: `/rpc/propose` (mod.rs `dispatch`) checked only that a slot claim or a Liveness report
/// speaks for its caller. Every map server's key is pinned, other blocks' and non-voters'
/// included, so any of them (or a buggy node, or an old leader whose clock runs ahead) could have
/// the leader apply `Retention { purge: [(bucket, i64::MAX)] }`, which purges every deleted
/// version now although no API purges early, or a `BucketPurge` that wipes a live bucket. The arm
/// checks the authority table (`cluster::caller::authorize`) before it proposes (mod.rs's RF4
/// gate holds that); here the table itself refuses each of them from a member of the group.
/// (TESTREVIEW27 report 2: the source scan this replaced passed through `kind()`'s names.)
#[test]
fn r29_the_propose_rpc_refuses_leader_only_entries_from_a_peer() {
    use azlin_proto::raft::RaftRequest;
    let leader_only = [
        RaftRequest::Retention {
            at: 0,
            uploads_before: 0,
            cold_before: 0,
            purge: vec![("b".into(), i64::MAX)],
        },
        RaftRequest::BucketPurge {
            bucket: "b".into(),
            at: 0,
        },
        RaftRequest::FoundGroup { id: "g".into() },
    ];
    for req in &leader_only {
        let r = super::cluster::caller::authorize(
            &super::cluster::caller::Refusals::default(),
            Some(2),
            true,
            req,
            |_| true,
            |_| None,
        );
        assert!(
            matches!(r, Err((http::StatusCode::FORBIDDEN, _))),
            "R29: /rpc/propose applies {} from a member of the group: {r:?}",
            req.kind()
        );
    }
}

/// R39: placed.rs `write_body` sizes a session's chunk ids by the declared length, and a body of
/// unknown length (or a declared 0) by `max_size`; the S3 front passed `MAX_OBJECT_SIZE` (5 TiB)
/// for PutObject and UploadPart, although s3s refuses either above 5 GiB. Each such session that
/// is aborted leaves an orphan whose possible chunk ids the GC must derive: 1,310,720 of them
/// instead of at most 1280. Fixed by f5abb8f3 (ST-19): both pass `MAX_PUT_SIZE` (5 GiB).
#[test]
fn r39_an_unknown_length_put_opens_a_session_sized_for_5_gib_at_most() {
    use azlin_proto::raft::{MAX_OBJECT_SIZE, MAX_PUT_SIZE};
    let s3 = strip(include_str!("../s3/mod.rs"));
    let placed = code(include_str!("../placed.rs"));
    assert_eq!(
        super::ingest::chunk_limit(MAX_PUT_SIZE.get()),
        1280,
        "5 GiB in 4 MiB chunks"
    );
    let object_cap = super::ingest::chunk_limit(MAX_OBJECT_SIZE.get());
    let writes = call_args(&s3, "placed::write_body(");
    assert!(
        !writes.is_empty(),
        "the S3 front writes PutObject and UploadPart bodies through placed::write_body"
    );
    let unbounded: Vec<&&str> = writes
        .iter()
        .filter(|c| !c.contains("MAX_PUT_SIZE"))
        .collect();
    let limits = call_args(&placed, "ingest::chunk_limit(");
    let unknown_takes_max_size = limits.iter().any(|c| c.contains("else { max_size }"));
    assert!(
        unbounded.is_empty() || !unknown_takes_max_size,
        "R39: a PutObject or UploadPart of unknown (or zero) declared length opens a session sized \
         by write_body's max_size (placed.rs), and these calls do not pass MAX_PUT_SIZE (a session \
         of up to chunk_limit(MAX_OBJECT_SIZE) = {object_cap} chunk ids where a body s3s caps at \
         5 GiB needs at most 1280): {unbounded:?}"
    );
}
