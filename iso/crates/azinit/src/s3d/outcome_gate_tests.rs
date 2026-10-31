//! RF2's gate (ARCH27 K5, "Acceptance"): no read that a destructive, safety or money decision
//! rests on turns a failure into a default (0, none, empty, "orphan") in s3d. The reads return
//! [`azlin_proto::outcome::Read`], which has no `unwrap_or`; this test keeps them that way, finds
//! the ways around it, and wants a policy comment at every `failed_is`. Its bypass count is 0.

use std::path::{Path, PathBuf};

/// meta.db's reads that a decision rests on (RF2): each returns `Read<..>`, so a failure cannot
/// read as 0 or none at its call sites.
const DECISION_READS: &[&str] = &[
    "chunk",
    "chunk_shards",
    "liveness",
    "drain_advice",
    "group_id",
    "held",
    "share_held",
    "charged_size",
    "retained",
    "shares_of",
    "usage",
    "missing_count",
    "missing_bytes",
    "garbage_for_slot",
    "totals",
    "tombstone_count",
];

/// The node's own reads over them ([`super::Node::held`] and its neighbours), which return
/// `Result<_, ReadFailed>`: their callers answer 503 or refuse, never a default.
const NODE_READS: &[&str] = &[
    "held",
    "share_held",
    "charged_size",
    "orphaned_share_bytes",
    "retained_over",
    "uploads_list",
    "usage",
];

/// Receivers of the node's reads.
const NODE_RECEIVERS: &[&str] = &["node.", "self.node.", "self."];

/// What turns a failed `Result` (or the result of a `Read` exit) into a default.
const DEFAULTING: &[&str] = &[
    ".ok()",
    ".unwrap_or(",
    ".unwrap_or_default()",
    ".unwrap_or_else(",
    ".map_or(",
    ".map_or_else(",
    ".is_ok_and(",
    ".is_err_and(",
];

/// Receivers of meta.db reads in s3d: the state machine's lock, and the names its guard and its
/// reader connection go by.
const META_RECEIVERS: &[&str] = &["sm.lock().", "db.", "meta.", "reader."];

fn s3d_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("s3d")
}

/// The production source files of s3d: no test files, no REVIEW27 regression files.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if name != "review27" && name != "tests" {
                sources(&p, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
            out.push(p);
        }
    }
}

/// The file without its inline test module(s): everything from a `#[cfg(test)]` that opens a
/// `mod` on.
fn production(src: &str) -> String {
    let mut out = String::new();
    let mut lines = src.lines().peekable();
    while let Some(l) = lines.next() {
        if l.trim() == "#[cfg(test)]" {
            let next = lines.peek().map(|n| n.trim()).unwrap_or("");
            if next.starts_with("mod ") && next.ends_with('{') {
                break;
            }
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// The end of the call whose `(` is at `open` in `s`: the index after its `)`.
fn call_end(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in s[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The calls of `.{method}(` in `flat` (whitespace removed) whose result is defaulted at once:
/// `(offset, what follows)`.
fn defaulted_after(flat: &str, needle: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = flat[from..].find(needle) {
        let start = from + at;
        let open = start + needle.len() - 1;
        from = start + needle.len();
        let Some(end) = call_end(flat, open) else {
            continue;
        };
        let rest = &flat[end..];
        if let Some(d) = DEFAULTING.iter().find(|d| rest.starts_with(**d)) {
            found.push((start, format!("{needle}..){d}")));
        }
    }
    found
}

fn line_of(src: &str, flat_offset: usize) -> usize {
    // the offset counts non-whitespace characters: find the line holding that many
    let mut seen = 0usize;
    for (n, l) in src.lines().enumerate() {
        let k = l.chars().filter(|c| !c.is_whitespace()).count();
        if seen + k > flat_offset {
            return n + 1;
        }
        seen += k;
    }
    0
}

/// Every way around `Read` the gate knows, in s3d's production code.
fn bypasses() -> Vec<String> {
    let mut files = Vec::new();
    sources(&s3d_dir(), &mut files);
    assert!(
        files.len() > 50,
        "the gate found s3d's sources: {}",
        files.len()
    );
    let mut out = Vec::new();
    for p in files {
        let src = std::fs::read_to_string(&p).unwrap();
        let code = production(&src);
        let flat: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        let name = p
            .strip_prefix(s3d_dir())
            .unwrap_or(&p)
            .display()
            .to_string();
        // 1. a meta.db read defaulted at its call site
        for recv in META_RECEIVERS {
            for m in DECISION_READS {
                let needle = format!("{recv}{m}(");
                for (at, what) in defaulted_after(&flat, &needle) {
                    out.push(format!("{name}:{}: {what}", line_of(&code, at)));
                }
            }
        }
        for recv in NODE_RECEIVERS {
            for m in NODE_READS {
                let needle = format!("{recv}{m}(");
                for (at, what) in defaulted_after(&flat, &needle) {
                    out.push(format!("{name}:{}: {what}", line_of(&code, at)));
                }
            }
        }
        // 2. a Read exit defaulted again: the failure a Read kept becomes a default after all
        for exit in [".required(", ".absent_is("] {
            for (at, what) in defaulted_after(&flat, exit) {
                out.push(format!("{name}:{}: {what}", line_of(&code, at)));
            }
        }
        // 3. a stated failure value without its reason
        let lines: Vec<&str> = code.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            if !l.contains(".failed_is(") {
                continue;
            }
            let commented = (i.saturating_sub(2)..=i).any(|j| lines[j].contains("//"));
            if !commented {
                out.push(format!(
                    "{name}:{}: failed_is without a policy comment",
                    i + 1
                ));
            }
        }
    }
    out
}

/// K5 (RF2 acceptance): the bypass count is 0. A hit names the file and line; the fix is a match
/// on the `Read` (or `absent_is` / `required` / `failed_is` with a comment saying why), never a
/// default for a failure.
#[test]
fn k5_no_meta_db_or_state_read_in_s3d_defaults_a_failure() {
    let found = bypasses();
    assert!(
        found.is_empty(),
        "{} read(s) turn a failure into a default:\n{}",
        found.len(),
        found.join("\n")
    );
}

/// K5 (RF2 acceptance): each of meta.db's decision reads returns `Read`, so a call site cannot
/// default a failure without the gate above or the compiler seeing it.
#[test]
fn k5_every_decision_read_of_meta_db_returns_read() {
    let db = std::fs::read_to_string(s3d_dir().join("meta").join("db.rs")).unwrap();
    let flat: String = db.chars().filter(|c| !c.is_whitespace()).collect();
    let mut wrong = Vec::new();
    for m in DECISION_READS {
        let sig = format!("pubfn{m}(&self");
        let Some(at) = flat.find(&sig) else {
            wrong.push(format!("{m}: not found"));
            continue;
        };
        let head = &flat[at..flat[at..].find('{').map_or(flat.len(), |e| at + e)];
        if !head.contains("->Read<") {
            wrong.push(format!("{m}: {head}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "decision reads that do not return Read: {wrong:#?}"
    );
}

/// The gate finds what it is for: the shapes it forbids, written into a scratch source, are
/// counted (so an empty result above is not a gate that sees nothing).
#[test]
fn k5_the_gate_counts_the_shapes_it_forbids() {
    for bad in [
        "let n = node.sm.lock().missing_count(Some(slot)).unwrap_or(0);",
        "let c = db.chunk(&id).ok().flatten();",
        "let h = self.sm.lock().held(bucket).required(\"x\").unwrap_or(0);",
        "let g = db.group_id().absent_is(String::new()).ok();",
        "let l = meta.liveness().unwrap_or_default();",
        "let h = self.node.held(&bucket).unwrap_or(0);",
    ] {
        let flat: String = bad.chars().filter(|c| !c.is_whitespace()).collect();
        let mut hits = 0;
        for recv in META_RECEIVERS {
            for m in DECISION_READS {
                hits += defaulted_after(&flat, &format!("{recv}{m}(")).len();
            }
        }
        for recv in NODE_RECEIVERS {
            for m in NODE_READS {
                hits += defaulted_after(&flat, &format!("{recv}{m}(")).len();
            }
        }
        for exit in [".required(", ".absent_is("] {
            hits += defaulted_after(&flat, exit).len();
        }
        assert!(hits > 0, "the gate misses: {bad}");
    }
    let fine =
        "let n = match node.sm.lock().missing_count(Some(slot)) { Read::Found(n) => n, _ => -1 };";
    let flat: String = fine.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(defaulted_after(&flat, "sm.lock().missing_count(").is_empty());
}
