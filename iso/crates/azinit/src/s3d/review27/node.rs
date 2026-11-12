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

/// The arguments of a call as `call_args` gives it (`(a, f(b, c), d)`): each argument's text,
/// split at the commas of the call's own level and trimmed.
fn split_args(call: &str) -> Vec<String> {
    let inner = call
        .strip_prefix('(')
        .and_then(|c| c.strip_suffix(')'))
        .unwrap_or(call);
    let (mut out, mut depth, mut from) = (Vec::new(), 0i32, 0usize);
    for (i, c) in inner.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(inner[from..i].trim().to_string());
                from = i + 1;
            }
            _ => {}
        }
    }
    let last = inner[from..].trim();
    if !last.is_empty() {
        out.push(last.to_string());
    }
    out
}

/// R39: placed.rs `write_body` sizes a session's chunk ids by the declared length, and a body of
/// unknown length (or a declared 0) by `max_size`; the S3 front passed `MAX_OBJECT_SIZE` (5 TiB)
/// for PutObject and UploadPart, although s3s refuses either above 5 GiB. Each such session that
/// is aborted leaves an orphan whose possible chunk ids the GC must derive: 1,310,720 of them
/// instead of at most 1280. Fixed by f5abb8f3 (ST-19): both pass `MAX_PUT_SIZE` (5 GiB).
///
/// REVIEW28 B6-TS2: the scan this was passed whenever the text of each `write_body(` call mentioned
/// `MAX_PUT_SIZE` anywhere, and never called `session_chunk_limit(0, MAX_PUT_SIZE)`, the function
/// that gives the behaviour. Now the behaviour is run - the SessionOpen that `write_body` proposes
/// for a body of unknown length holds at most 1280 chunk ids with `MAX_PUT_SIZE`, and does not with
/// the object cap - and the wiring is read by position: the argument that is `max_size`, in each of
/// exactly two calls (PutObject, UploadPart), is `MAX_PUT_SIZE` itself.
#[test]
fn r39_an_unknown_length_put_opens_a_session_sized_for_5_gib_at_most() {
    use azlin_proto::raft::{QuotaCheck, RaftRequest, MAX_OBJECT_SIZE, MAX_PUT_SIZE};
    assert_eq!(
        super::ingest::chunk_limit(MAX_PUT_SIZE.get()),
        1280,
        "5 GiB in 4 MiB chunks"
    );
    // the behaviour, through the function `write_body` opens its session with
    let session = |max| {
        let opened = super::placed::session_open(
            "b",
            None,
            None,
            max,
            QuotaCheck::of_quota(None),
            [0; 16],
            [0; 32],
        );
        let RaftRequest::SessionOpen { chunk_limit, .. } = opened else {
            panic!("session_open makes a SessionOpen");
        };
        chunk_limit
    };
    assert_eq!(
        session(MAX_PUT_SIZE),
        1280,
        "a body of unknown length: 5 GiB of ids"
    );
    assert_eq!(super::placed::session_chunk_limit(0, MAX_PUT_SIZE), 1280);
    assert!(
        session(MAX_OBJECT_SIZE) > 1280,
        "the object cap is not the bound R39 needs (the entry limit only caps the damage)"
    );
    assert_eq!(
        super::placed::session_chunk_limit(10 << 20, MAX_PUT_SIZE),
        3,
        "a declared length sizes the session by itself"
    );
    // the wiring, by position: write_body(node, bucket, replaces, declared, quota, body, max_size, share)
    let s3 = code(include_str!("../s3/mod.rs"));
    let writes = call_args(&s3, "placed::write_body(");
    assert_eq!(
        writes.len(),
        2,
        "the S3 front writes PutObject and UploadPart bodies through placed::write_body: {writes:?}"
    );
    for call in &writes {
        let args = split_args(call);
        assert_eq!(args.len(), 8, "write_body's eight arguments: {call}");
        assert_eq!(
            args.get(6).map(String::as_str),
            Some("MAX_PUT_SIZE"),
            "R39: a PutObject or UploadPart of unknown (or zero) declared length opens a session \
             sized by write_body's max_size, and it must be MAX_PUT_SIZE (a body s3s caps at 5 GiB \
             needs at most 1280 ids): {call}"
        );
    }
}
