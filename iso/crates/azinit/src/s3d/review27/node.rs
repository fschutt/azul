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

/// [`strip`] of the code before the file's first `#[cfg(test)]` (its inline tests).
fn code(src: &str) -> String {
    strip(src.split("#[cfg(test)]").next().unwrap_or(src))
}

/// The text of function `name` in `src`, from its line to its closing brace at the same
/// indentation, if `src` defines one.
fn fn_text<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    for pat in [format!("fn {name}("), format!("fn {name}<")] {
        if let Some(at) = src.find(&pat) {
            let line = src[..at].rfind('\n').map_or(0, |i| i + 1);
            let indent: String = src[line..].chars().take_while(|c| *c == ' ').collect();
            let close = format!("\n{indent}}}");
            let end = src[at..]
                .find(&close)
                .map_or(src.len(), |e| at + e + close.len());
            return Some(&src[line..end]);
        }
    }
    None
}

/// The names `code` calls (`name(`, `.name(`, `path::name(`), lower case only (no enum variants).
fn called(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, c) in code.char_indices() {
        if c != '(' {
            continue;
        }
        let head = &code[..i];
        let start = head
            .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .map_or(0, |p| p + 1);
        let name = &head[start..];
        if name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch == '_')
        {
            out.push(name.to_string());
        }
    }
    out.sort();
    out.dedup();
    out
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

/// R29: `/rpc/propose` (mod.rs `dispatch`) checks only that a slot claim or a Liveness report
/// speaks for its caller. Every map server's key is pinned, other blocks' and non-voters'
/// included, so any of them (or a buggy node, or an old leader whose clock runs ahead) can have
/// the leader apply `Retention { purge: [(bucket, i64::MAX)] }`, which purges every deleted
/// version now although no API purges early, or a `BucketPurge` that wipes a live bucket; and
/// `RaftRequest::stamp` keeps a Retention's windows as sent. Only the leader's own ticks may
/// propose Retention, BucketPurge and FoundGroup: the propose arm (or a function it calls) must
/// refuse them from a peer.
#[test]
fn r29_the_propose_rpc_refuses_leader_only_entries_from_a_peer() {
    let sources = [
        code(include_str!("../mod.rs")),
        code(include_str!("../cluster/caller.rs")),
        code(include_str!("../../../../azlin-proto/src/raft.rs")),
    ];
    let node = &sources[0];
    let start = node
        .find("(\"POST\", \"/rpc/propose\")")
        .expect("the /rpc/propose arm of Node::dispatch");
    let rest = &node[start + 1..];
    let end = ["(\"POST\", \"", "(\"GET\", \"", "(\"PUT\", \""]
        .iter()
        .filter_map(|p| rest.find(p))
        .min()
        .unwrap_or(rest.len());
    let arm = &rest[..end];
    // the functions the arm calls count as the arm's code, and the ones they call (RF4 moved
    // the leader-only list into the authority table, `RaftRequest::origin`, which the arm's
    // `authorize` reads)
    let mut seen = arm.to_string();
    let mut frontier = arm.to_string();
    let mut expanded: Vec<String> = Vec::new();
    for _ in 0..3 {
        let mut next = String::new();
        for name in called(&frontier) {
            if expanded.contains(&name) {
                continue;
            }
            expanded.push(name.clone());
            for src in &sources {
                if let Some(text) = fn_text(src, &name) {
                    next.push_str(text);
                }
            }
        }
        seen.push_str(&next);
        frontier = next;
    }
    let unchecked: Vec<&str> = ["Retention", "BucketPurge", "FoundGroup"]
        .into_iter()
        .filter(|v| !seen.contains(v))
        .collect();
    assert!(
        unchecked.is_empty(),
        "R29: /rpc/propose applies {unchecked:?} from any pinned peer (it checks only slot claims \
         and Liveness reporters): a forwarded Retention {{ purge: [(b, i64::MAX)] }} purges every \
         deleted version now, a BucketPurge wipes a live bucket"
    );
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
        super::ingest::chunk_limit(MAX_PUT_SIZE),
        1280,
        "5 GiB in 4 MiB chunks"
    );
    let object_cap = super::ingest::chunk_limit(MAX_OBJECT_SIZE);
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
