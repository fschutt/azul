//! The gates of ARCH28's AR3 (failure classification, silent loss, oracles) that read the source:
//! the code of every crate is read as `pins::gate` reads it (comments and test items blanked by the
//! lexer, never by text), each rule is a needle with its own planted and clean cases, and the
//! violations of today are allowances with a count that only goes down, so a fix lowers its count
//! in the commit that makes it and a new violation anywhere fails here.
//!
//! - RF13 `ar3_1_no_second_classifier`: a failure is classified once, in its type's module.
//! - RF14 step 7 `ar3_2_no_decision_read_is_defaulted`: no statement reads (an await, a file, a
//!   keychain, a query, a decision read of the node) and then turns the failure into a default in
//!   the same chain; `ar3_2_failed_is_states_its_policy`, `ar3_2_every_decision_read_of_meta_db_returns_read`.
//!   These replace azinit's `outcome_gate_tests.rs`, which cut a file at its first test module and
//!   whose node half could not fire (REVIEW28 B1-8).
//! - RF15 `ar3_3_no_gate_cuts_a_file_at_its_first_cfg_test` (X-AR3-NE1) and
//!   `ar3_3_every_compile_fail_doctest_names_its_error_code` (P1-TS2).
//! - RF16 `ar3_4_*`: the mutation registry (sites, killers, no shipped build).
//! - RF34 `ar3_5_*`: a restore is whole only through `RestoreReport::passes`.
//!
//! The allowance tables are in `ar3_baselines.rs`. To measure a table again (after a gate's needle
//! changed), run with `AR3_BASELINES=1 --nocapture`: each gate prints its allowances as source
//! before it judges. Lowering a count is the commit that fixes the site; raising one is refused in
//! review (rule 12, rule 30).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::pins::gate::{self, Allow, Code, Hit, Needle, Root};
use crate::pins::source::{self, Tok};

#[path = "ar3_baselines.rs"]
mod baselines;

/// Every crate of the backend, production code: the directory of crates and the two Workers.
const ALL: [Root; 2] = [
    Root {
        dir: "iso/crates",
        min_files: 300,
    },
    Root {
        dir: "iso/azworker",
        min_files: 2,
    },
];

// ---- helpers -----------------------------------------------------------------------------------

/// The tokens of a file's code with their line numbers.
fn tokens(code: &str) -> Vec<(Tok, usize)> {
    let (spans, _) = source::lex_spans(code);
    let mut line = 1usize;
    let mut at = 0usize;
    spans
        .into_iter()
        .map(|(t, r)| {
            line += code
                .get(at..r.start)
                .unwrap_or_default()
                .matches('\n')
                .count();
            at = r.start;
            (t, line)
        })
        .collect()
}

fn hits_of(file: &Code, name: &str, lines: Vec<usize>) -> Vec<Hit> {
    lines
        .into_iter()
        .map(|line| Hit {
            rel: file.rel.clone(),
            line,
            needle: name.to_string(),
            text: file.source_line(line).to_string(),
        })
        .collect()
}

/// The hits' allowances as source, grouped by file and needle (`AR3_BASELINES=1`).
fn baseline_source(name: &str, found: &[Hit], why: &str) -> String {
    let mut groups: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for h in found {
        *groups.entry((&h.rel, &h.needle)).or_default() += 1;
    }
    let mut out = format!(
        "// ---- {name}: {} hits in {} places\n",
        found.len(),
        groups.len()
    );
    for ((rel, needle), n) in groups {
        out.push_str(&format!(
            "Allow::exactly({rel:?}, {needle:?}, {n}, {why:?}),\n"
        ));
    }
    out
}

/// Judges `found` against `allows`; with `AR3_BASELINES` set it prints the table first.
fn judge_or_print(name: &str, found: &[Hit], allows: &[Allow], why: &str) {
    if std::env::var_os("AR3_BASELINES").is_some() {
        println!("{}", baseline_source(name, found, why));
    }
    let wrong = gate::judge(found, allows);
    assert!(
        wrong.is_empty(),
        "{name}: {} finding(s):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Every function name of the repository's Rust, test code included (the pair tests, the killers
/// and the tests a registry names live in `#[cfg(test)]` modules, which the code gates blank).
pub(crate) fn all_fn_names() -> BTreeSet<String> {
    fn walk(dir: &Path, out: &mut BTreeSet<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    walk(&p, out);
                }
            } else if name.ends_with(".rs") {
                let Ok(src) = std::fs::read_to_string(&p) else {
                    continue;
                };
                for w in source::lex(&src).windows(2) {
                    if w[0].is_ident("fn") {
                        if let Some(n) = w[1].ident() {
                            out.insert(n.to_string());
                        }
                    }
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    for dir in ["iso/crates", "iso/azworker"] {
        walk(&gate::repo().join(dir), &mut out);
    }
    out
}

// ---- RF13: one failure classifier --------------------------------------------------------------

/// `Stmt(msg, _) .. if msg.contains(..)`: a statement failure classified by its English.
fn stmt_message_search(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for (i, (tok, line)) in t.iter().enumerate() {
        if !tok.is_ident("Stmt") || !t.get(i + 1).is_some_and(|(n, _)| n.is_punct('(')) {
            continue;
        }
        let Some(Tok::Ident(bound)) = t.get(i + 2).map(|(n, _)| n.clone()) else {
            continue;
        };
        // the `)` that closes `Stmt(`
        let mut depth = 0i32;
        let mut j = i + 1;
        while j < t.len() {
            if t[j].0.is_punct('(') {
                depth += 1;
            } else if t[j].0.is_punct(')') {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            j += 1;
        }
        // an `Err(..)` or `Some(..)` around it closes too
        let mut k = j + 1;
        while t.get(k).is_some_and(|(n, _)| n.is_punct(')')) {
            k += 1;
        }
        let guard = t.get(k).is_some_and(|(n, _)| n.is_ident("if"))
            && t.get(k + 1)
                .is_some_and(|(n, _)| n.ident() == Some(bound.as_str()))
            && t.get(k + 2).is_some_and(|(n, _)| n.is_punct('.'))
            && t.get(k + 3).is_some_and(|(n, _)| n.is_ident("contains"));
        if guard {
            out.push(*line);
        }
    }
    out
}

/// `Ty::Variant(` or `Ty::Variant {` outside the module that classifies `Ty`'s failures.
fn variant_use(code: &str, ty: &str, variant: &str, open: char) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for w in t.windows(5) {
        if w[0].0.is_ident(ty)
            && w[1].0.is_punct(':')
            && w[2].0.is_punct(':')
            && w[3].0.is_ident(variant)
            && w[4].0.is_punct(open)
        {
            out.push(w[0].1);
        }
    }
    out
}

fn hrana_http(code: &str) -> Vec<usize> {
    variant_use(code, "HranaError", "Http", '(')
}

fn cluster_remote(code: &str) -> Vec<usize> {
    variant_use(code, "ClusterError", "Remote", '(')
}

fn dav_status(code: &str) -> Vec<usize> {
    variant_use(code, "DavError", "Status", '{')
}

/// `status >= 500`, `status == 429|503|401|403`, `status < 500`: a status number decided on.
fn status_compare(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for (i, (tok, line)) in t.iter().enumerate() {
        let Tok::Ident(name) = tok else { continue };
        if !(name == "status" || name.ends_with("_status")) {
            continue;
        }
        let mut k = i + 1;
        // `status()`
        if t.get(k).is_some_and(|(n, _)| n.is_punct('('))
            && t.get(k + 1).is_some_and(|(n, _)| n.is_punct(')'))
        {
            k += 2;
        }
        let at = |n: usize| t.get(n).map(|(x, _)| x);
        let number = |n: usize| match at(n) {
            Some(Tok::Ident(s)) => Some(s.as_str()),
            _ => None,
        };
        let next_is = |n: usize, c: char| at(n).is_some_and(|x| x.is_punct(c));
        let hit = match at(k) {
            Some(Tok::Punct('>')) => next_is(k + 1, '=') && number(k + 2) == Some("500"),
            Some(Tok::Punct('<')) => !next_is(k + 1, '=') && number(k + 1) == Some("500"),
            Some(Tok::Punct('=')) => {
                next_is(k + 1, '=') && matches!(number(k + 2), Some("429" | "503" | "401" | "403"))
            }
            _ => false,
        };
        if hit {
            out.push(*line);
        }
    }
    out
}

/// A string naming the `x-azlin-outcome` header: a compensation decision that travels as a header.
fn outcome_header(code: &str) -> Vec<usize> {
    tokens(code)
        .into_iter()
        .filter_map(|(t, line)| match t {
            Tok::Str(s) if s.to_ascii_lowercase().contains("x-azlin-outcome") => Some(line),
            _ => None,
        })
        .collect()
}

fn classifier_needles() -> Vec<Needle> {
    let planted = |s: &str| vec![s.to_string()];
    vec![
        Needle::spanning(
            "a statement failure classified by its message",
            stmt_message_search,
            &planted(r#"Err(HranaError::Stmt(msg, _)) if msg.contains("no such table") => 0,"#),
            &planted(r#"Err(HranaError::Stmt(msg, _)) => Err(msg),"#),
        ),
        Needle::spanning(
            "HranaError::Http(",
            hrana_http,
            &planted("let e = HranaError::Http(502, body);"),
            &planted("let e = HranaError::Transport(why);"),
        ),
        Needle::spanning(
            "ClusterError::Remote(",
            cluster_remote,
            &planted("let e = ClusterError::Remote(404, why);"),
            &planted("let e = ClusterError::Unreachable;"),
        ),
        Needle::spanning(
            "DavError::Status {",
            dav_status,
            &planted("let e = DavError::Status { code, what };"),
            &planted("let e = DavError::Unusable;"),
        ),
        Needle::spanning(
            "a status number decided on",
            status_compare,
            &[
                "if status >= 500 { retry(); }".to_string(),
                "if r.status == 429 { wait(); }".to_string(),
                "if resp_status() < 500 { ok(); }".to_string(),
            ],
            &[
                "if status == 200 { ok(); }".to_string(),
                "let status = 500;".to_string(),
                "if statuses >= 500 { f(); }".to_string(),
            ],
        ),
        Needle::spanning(
            "x-azlin-outcome",
            outcome_header,
            &planted(r#"h.push(("X-Azlin-Outcome".into(), v));"#),
            &planted(r#"h.push(("content-type".into(), v));"#),
        ),
    ]
}

/// RF13 `ar3_1_no_second_classifier`: a failure is sorted into `Failure` once, by the exhaustive
/// match of its type's `Classified` impl (RF13 steps 2 to 5 move every site below there). The
/// allowances are the sites of today: the classifiers themselves and the second classifiers that
/// RF13 deletes. The count of each only goes down.
#[test]
fn ar3_1_no_second_classifier() {
    let needles = classifier_needles();
    gate::self_test(&needles);
    let files = gate::files(&ALL);
    let found = gate::hits(&files, &needles);
    judge_or_print(
        "ar3_1_no_second_classifier",
        &found,
        baselines::CLASSIFIER,
        "RF13: a second classifier of a failure (Failure/Classified replaces it)",
    );
}

// ---- X-AR3-N6: a schema gap is read from its kind, never from SQLite's English ---------------------

/// The words SQLite uses for a table or a column the database lacks (lowercased: a search of
/// `msg.to_ascii_lowercase()` names the same words).
const SCHEMA_GAP_WORDS: [&str; 3] = ["no such table", "no such column", "has no column named"];

/// A string literal of code that names a schema gap's English: a search of an error's text for it
/// (`contains`, `find`, `starts_with`, `matches!`). The typed ask is `HranaError::is_schema_gap` or
/// `kind()` (`StmtKind::NoSuchTable`), or `hrana::optional_table`; the one place that reads the
/// words is `StmtKind::of_message` (azlin-proto's hrana.rs).
fn schema_gap_english(code: &str) -> Vec<usize> {
    tokens(code)
        .into_iter()
        .filter_map(|(t, line)| match t {
            Tok::Str(s) => {
                let s = s.to_ascii_lowercase();
                SCHEMA_GAP_WORDS
                    .iter()
                    .any(|w| s.contains(w))
                    .then_some(line)
            }
            _ => None,
        })
        .collect()
}

fn schema_gap_needles() -> Vec<Needle> {
    let planted = |s: &str| vec![s.to_string()];
    vec![Needle::spanning(
        "a schema gap's English searched for",
        schema_gap_english,
        &[
            r#"Err(HranaError::Stmt(msg, _)) if msg.contains("no such table") => Ok(Vec::new()),"#
                .to_string(),
            r#"let gap = e.to_string().to_ascii_lowercase().contains("no such column");"#
                .to_string(),
            r#"let gap = msg.contains("table drives has no column named ban_mac");"#.to_string(),
        ],
        &planted(r#"Err(e) if e.is_schema_gap() => Ok(Vec::new()),"#),
    )]
}

/// The one file that reads a database's words for what is missing: `StmtKind::of_message`, which
/// every other file asks through [`HranaError::kind`](crate::hrana::HranaError::kind) and
/// [`HranaError::is_schema_gap`](crate::hrana::HranaError::is_schema_gap).
const SCHEMA_GAP_CLASSIFIER: &[Allow] = &[Allow::file(
    "iso/crates/azlin-proto/src/hrana.rs",
    "the one classifier of an error by its text: StmtKind::of_message",
)];

/// A file as a gate reads it, from source text (a fixture: the gate's own cases, not the tree's).
fn fixture(rel: &str, source: &str) -> Code {
    Code {
        rel: rel.to_string(),
        path: std::path::PathBuf::from(rel),
        source: source.to_string(),
        text: gate::code(source),
    }
}

/// X-AR3-N6: no code outside the classifier searches an error for "no such table" or "no such
/// column". The sweep found fifty-one such arms; each was an error sorted by its English and a
/// missing table taken for "no rows" (a guard off, a count of 0, an empty journal); the arms are
/// gone and this keeps them gone, with no allowance but the classifier's own file and no counted
/// table - the ratchet is the tree. The needle's own cases run through the lexer (a planted case
/// found in code, never in a test module or a comment); the fixtures show the gate itself: a planted
/// violation fails it, a clean file and a test module pass, the classifier's file is allowed.
#[test]
fn x_ar3_n6_no_code_outside_the_classifier_searches_an_error_for_a_missing_table_or_column() {
    let needles = schema_gap_needles();
    gate::self_test(&needles);
    // the fixtures
    let planted = fixture(
        "iso/crates/azctl/src/ctl/planted.rs",
        "fn read(r: R) {\n    match r {\n        Err(HranaError::Stmt(msg, _)) if msg.contains(\"no such table\") => Ok(Vec::new()),\n        Err(e) => Err(e),\n    }\n}\n",
    );
    let clean = fixture(
        "iso/crates/azctl/src/ctl/clean.rs",
        "fn read(r: R) {\n    match r {\n        Err(e) if e.is_schema_gap() => Ok(Vec::new()),\n        Err(e) => Err(e),\n    }\n}\n// the old arm said \"no such table\" in a comment\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = \"no such column: x\"; }\n}\n",
    );
    let found = gate::hits(std::slice::from_ref(&planted), &needles);
    assert_eq!(found.len(), 1, "the planted violation is found: {found:?}");
    assert_eq!(found[0].line, 3, "at its line: {found:?}");
    let wrong = gate::judge(&found, &[]);
    assert_eq!(wrong.len(), 1, "and it fails the gate: {wrong:?}");
    assert!(
        gate::hits(&[clean], &needles).is_empty(),
        "a clean file, a comment and a test module pass"
    );
    // the classifier's own file may name the words
    let classifier = fixture(
        "iso/crates/azlin-proto/src/hrana.rs",
        "fn of_message(m: &str) -> K {\n    if m.contains(\"no such table\") { K::T } else { K::O }\n}\n",
    );
    let found = gate::hits(&[classifier], &needles);
    assert_eq!(found.len(), 1);
    assert!(gate::judge(&found, SCHEMA_GAP_CLASSIFIER).is_empty());
    // the tree
    let files = gate::files(&ALL);
    let found = gate::hits(&files, &needles);
    let wrong = gate::judge(&found, SCHEMA_GAP_CLASSIFIER);
    assert!(
        wrong.is_empty(),
        "x_ar3_n6: {} finding(s) - ask `HranaError::is_schema_gap()` or `kind()`, never the engine's English:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

// ---- RF14 step 7: no decision read is defaulted -------------------------------------------------

/// What reads something that can fail: an await, a file, a keychain, a database.
const IO_METHODS: [&str; 3] = ["query", "rows", "execute"];
/// The node's reads that return a `Read`/`Result<_, ReadFailed>` a decision rests on (azinit's
/// s3d): meta.db's (RF2) and the node's own over them, by their CURRENT names (B1-8: the old list
/// named methods that no longer exist).
const DECISION_READS: [&str; 23] = [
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
    "quota_count",
    "held_in",
    "orphaned_share_bytes",
    "orphaned_share_bytes_in",
    "retained_over",
    "retained_over_in",
    "uploads_list",
];
/// What turns a failure into a default (`.ok()` and the `unwrap_or` family, `map_or`, `is_ok_and`).
const DEFAULTING: [&str; 8] = [
    "ok",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
    "map_or",
    "map_or_else",
    "is_ok_and",
    "is_err_and",
];

/// Whether `t[i]` starts an I/O marker; `s3d`: the node's decision reads count too.
fn marker_at(t: &[(Tok, usize)], i: usize, s3d: bool) -> bool {
    let tok = |n: usize| t.get(n).map(|(x, _)| x);
    let dot_before = i > 0 && tok(i - 1).is_some_and(|x| x.is_punct('.'));
    match tok(i) {
        // `.await`
        Some(Tok::Ident(w)) if w == "await" && dot_before => true,
        // `.query(` `.rows(` `.execute(`
        Some(Tok::Ident(w)) if IO_METHODS.contains(&w.as_str()) && dot_before => {
            tok(i + 1).is_some_and(|x| x.is_punct('('))
        }
        // `fs::read..` `read_to_string` `keychain::`
        Some(Tok::Ident(w)) if w == "read_to_string" => true,
        Some(Tok::Ident(w)) if w == "fs" => {
            tok(i + 1).is_some_and(|x| x.is_punct(':'))
                && tok(i + 2).is_some_and(|x| x.is_punct(':'))
                && matches!(tok(i + 3), Some(Tok::Ident(f)) if f.starts_with("read"))
        }
        Some(Tok::Ident(w)) if w == "keychain" => {
            tok(i + 1).is_some_and(|x| x.is_punct(':'))
                && tok(i + 2).is_some_and(|x| x.is_punct(':'))
        }
        // the Read exits: `.required(..)` and `.absent_is(..)` keep the failure; defaulting them again loses it
        Some(Tok::Ident(w)) if (w == "required" || w == "absent_is") && dot_before => true,
        // the node's decision reads
        Some(Tok::Ident(w)) if s3d && DECISION_READS.contains(&w.as_str()) => {
            tok(i + 1).is_some_and(|x| x.is_punct('('))
        }
        _ => false,
    }
}

/// The start of the receiver chain that ends just before the `.` at `dot`: back over the
/// identifiers, paths, calls and indexing of one expression, to the token after the delimiter that
/// opened it (`=`, `,`, `(`, `;`, an operator or a keyword).
fn chain_start(t: &[(Tok, usize)], dot: usize) -> usize {
    let mut depth = 0i32;
    let mut i = dot;
    while i > 0 {
        let prev = &t[i - 1].0;
        match prev {
            Tok::Punct(')') | Tok::Punct(']') | Tok::Punct('}') => depth += 1,
            Tok::Punct('(') | Tok::Punct('[') | Tok::Punct('{') => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            Tok::Punct(',')
            | Tok::Punct(';')
            | Tok::Punct('=')
            | Tok::Punct('|')
            | Tok::Punct('&')
                if depth == 0 =>
            {
                break
            }
            Tok::Ident(w)
                if depth == 0
                    && matches!(
                        w.as_str(),
                        "let"
                            | "return"
                            | "in"
                            | "if"
                            | "match"
                            | "while"
                            | "for"
                            | "else"
                            | "move"
                            | "break"
                    ) =>
            {
                break
            }
            _ => {}
        }
        i -= 1;
    }
    i
}

/// Each defaulting call whose receiver chain holds an I/O marker: the line of the defaulting call.
fn defaulted_reads(code: &str, s3d: bool) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for i in 1..t.len() {
        let Tok::Ident(w) = &t[i].0 else { continue };
        if !DEFAULTING.contains(&w.as_str()) || !t[i - 1].0.is_punct('.') {
            continue;
        }
        if !t.get(i + 1).is_some_and(|(n, _)| n.is_punct('(')) {
            continue;
        }
        let start = chain_start(&t, i - 1);
        // the last read of the chain; a `?` after it has already carried the failure out, and what
        // the default replaces is an absence, not a failed read
        let last = (start..i - 1).rev().find(|k| marker_at(&t, *k, s3d));
        if let Some(k) = last {
            if !t[k..i - 1].iter().any(|(x, _)| x.is_punct('?')) {
                out.push(t[i].1);
            }
        }
    }
    out
}

fn defaulted_read_in_any(code: &str) -> Vec<usize> {
    defaulted_reads(code, false)
}

fn defaulted_read_of_the_node(code: &str) -> Vec<usize> {
    defaulted_reads(code, true)
}

fn decision_needles(s3d: bool) -> Vec<Needle> {
    let find: fn(&str) -> Vec<usize> = if s3d {
        defaulted_read_of_the_node
    } else {
        defaulted_read_in_any
    };
    let planted: Vec<String> = [
        "let n = node.quota_count(b).await.unwrap_or(0);",
        "let n = tokio::fs::read(p).await.ok();",
        "let s = std::fs::read_to_string(p).unwrap_or_default();",
        "let k = keychain::get(name).unwrap_or_default();",
        "let r = db.query(sql, args).await.unwrap_or_else(|_| empty());",
        "let c = kv.rows().map_or(0, |r| r.len());",
        "let h = held.required(\"held\").unwrap_or(0);",
        "let x = reply\n    .await\n    .ok();",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut clean: Vec<String> = [
        "let n = node.quota_count(b).await?;",
        "let n = match node.quota_count(b).await { Ok(n) => n, Err(e) => return Err(e) };",
        "let a = f(reply.await, other.unwrap_or(0));",
        "let v = other.unwrap_or(1);",
        "let r = db.query(sql, args).await?.first().cloned().unwrap_or_default();",
        "let s = format!(\"{}\", x.await);\nlet d = y.unwrap_or_default();",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if !s3d {
        // the node's reads are markers only in s3d
        clean.push("let n = db.held(b).unwrap_or(0);".to_string());
    }
    let name = if s3d {
        "a defaulted decision read of the node (s3d)"
    } else {
        "a defaulted read"
    };
    vec![Needle::spanning(name, find, &planted, &clean)]
}

/// The hits of both needles over `files`, minus the ones that state `// policy:` on the line or the
/// one above (the only exit: the site says why a failure may read as a default).
fn decision_hits(files: &[Code]) -> Vec<Hit> {
    let mut out = Vec::new();
    for f in files {
        let s3d = f.rel.starts_with("iso/crates/azinit/src/s3d/");
        let name = if s3d {
            "a defaulted decision read of the node (s3d)"
        } else {
            "a defaulted read"
        };
        let lines = if s3d {
            defaulted_read_of_the_node(&f.text)
        } else {
            defaulted_read_in_any(&f.text)
        };
        let src: Vec<&str> = f.source.lines().collect();
        let stated = |line: usize| {
            [line, line.saturating_sub(1)].iter().any(|l| {
                l.checked_sub(1)
                    .and_then(|i| src.get(i))
                    .is_some_and(|text| text.contains("// policy:"))
            })
        };
        let kept: Vec<usize> = lines.into_iter().filter(|l| !stated(*l)).collect();
        out.extend(hits_of(f, name, kept));
    }
    out
}

/// RF14 step 7 `ar3_2_no_decision_read_is_defaulted`: no statement of any crate reads something
/// that can fail and, in the same chain, defaults the failure. A site that means it says
/// `// policy: <why>` on its line or the one above. The allowances are the debt of today (the
/// first run measured it; `AR3_BASELINES=1` measures again); they only go down.
#[test]
fn ar3_2_no_decision_read_is_defaulted() {
    for s3d in [false, true] {
        gate::self_test(&decision_needles(s3d));
    }
    let files = gate::files(&ALL);
    assert!(
        files.len() > 300,
        "the gate read the crates: {}",
        files.len()
    );
    let found = decision_hits(&files);
    judge_or_print(
        "ar3_2_no_decision_read_is_defaulted",
        &found,
        baselines::DECISION_READS,
        "AR3-2: a read defaulted in its chain: match the Read, or state `// policy:`",
    );
}

/// The `// policy:` exit works, and only on the line of the call or the one above.
#[test]
fn ar3_2_a_stated_policy_is_the_only_exit() {
    let src = "fn f() {\n    // policy: a missing file is an empty list here, said in the docs\n    let a = std::fs::read(p).ok();\n    let b = std::fs::read(q).ok();\n}\n";
    let file = Code {
        rel: "iso/crates/x/src/lib.rs".into(),
        path: Default::default(),
        source: src.into(),
        text: src.into(),
    };
    let found = decision_hits(&[file]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].line, 4, "the unstated one");
}

/// `failed_is` states a failure value, with a comment saying why on its line or the four above (a
/// chain of calls over several lines carries its comment above the statement).
#[test]
fn ar3_2_failed_is_states_its_policy() {
    let files = gate::files(&ALL);
    let mut wrong = Vec::new();
    for f in &files {
        let lines: Vec<&str> = f.source.lines().collect();
        for (n, l) in f.text.lines().enumerate() {
            if !l.contains(".failed_is(") {
                continue;
            }
            let commented =
                (n.saturating_sub(4)..=n).any(|j| lines.get(j).is_some_and(|x| x.contains("//")));
            if !commented {
                wrong.push(format!(
                    "{}:{}: failed_is without a policy comment",
                    f.rel,
                    n + 1
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// K5 (RF2 acceptance, moved from azinit's outcome_gate_tests): each of meta.db's decision reads
/// returns `Read`, so a call site cannot default a failure without the gate above or the compiler
/// seeing it.
#[test]
fn ar3_2_every_decision_read_of_meta_db_returns_read() {
    let db =
        std::fs::read_to_string(gate::repo().join("iso/crates/azinit/src/s3d/meta/db.rs")).unwrap();
    let flat: String = db.chars().filter(|c| !c.is_whitespace()).collect();
    let mut wrong = Vec::new();
    for m in [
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
    ] {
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

// ---- RF15: gates that read source ---------------------------------------------------------------

/// A string that is the marker of a test module, passed to a search or compared with: a gate that
/// cuts its file there reads nothing after the first test module (X-AR3-NE1: `pins::gate::code`
/// blanks test items by the lexer and reads what follows them).
fn cfg_test_cut(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for (i, (tok, line)) in t.iter().enumerate() {
        let Tok::Str(s) = tok else { continue };
        if !s.starts_with("#[cfg(test)]") || i < 1 {
            continue;
        }
        let prev = &t[i - 1].0;
        let call = matches!(prev, Tok::Punct('('))
            && i >= 2
            && matches!(&t[i - 2].0, Tok::Ident(f) if matches!(
                f.as_str(),
                "find" | "rfind" | "split" | "splitn" | "rsplit" | "match_indices" | "rmatch_indices" | "split_once"
            ));
        let compared = matches!(prev, Tok::Punct('='))
            && i >= 2
            && matches!(&t[i - 2].0, Tok::Punct('=' | '!'));
        if call || compared {
            out.push(*line);
        }
    }
    out
}

/// Every Rust file of the backend, test files included: the gates that cut a file live in them.
fn all_rust_files() -> Vec<(String, String)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    walk(&p, root, out);
                }
            } else if name.ends_with(".rs") {
                if let Ok(src) = std::fs::read_to_string(&p) {
                    let rel = p
                        .strip_prefix(root)
                        .unwrap_or(&p)
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((rel, src));
                }
            }
        }
    }
    let root = gate::repo();
    let mut out = Vec::new();
    for dir in ["iso/crates", "iso/azworker"] {
        walk(&root.join(dir), &root, &mut out);
    }
    out
}

/// X-AR3-NE1 `ar3_3_no_gate_cuts_a_file_at_its_first_cfg_test`: no source gate finds or splits at
/// `#[cfg(test)]` as text. The files of `pins/` and the gates' own planted sources pass the marker
/// to the lexer, not to a search. The allowances are the gates that still cut (each moves to
/// `pins::gate` with its owner lane); the count only goes down.
#[test]
fn ar3_3_no_gate_cuts_a_file_at_its_first_cfg_test() {
    let needle = Needle::spanning(
        "a source cut at #[cfg(test)] as text",
        cfg_test_cut,
        &[
            r##"let code = &src[..src.find("#[cfg(test)]\nmod ").unwrap_or(src.len())];"##
                .to_string(),
        ],
        &[r##"let planted = "#[cfg(test)]\nmod t;\nfn later() {}";"##.to_string()],
    );
    gate::self_test(std::slice::from_ref(&needle));
    let mut all = Vec::new();
    for (rel, src) in all_rust_files() {
        for line in cfg_test_cut(&src) {
            all.push(Hit {
                rel: rel.clone(),
                line,
                needle: needle.name.clone(),
                text: src.lines().nth(line - 1).unwrap_or("").trim().to_string(),
            });
        }
    }
    judge_or_print(
        "ar3_3_no_gate_cuts_a_file_at_its_first_cfg_test",
        &all,
        baselines::CFG_TEST_CUTS,
        "X-AR3-NE1: a gate that cuts its file at the first test module (pins::gate::code reads what follows)",
    );
}

/// P1-TS2 `ar3_3_every_compile_fail_doctest_names_its_error_code`: a `compile_fail` doctest without
/// an error code also passes when the example stops compiling for another reason (a renamed type).
/// Every one in azlin-proto says which error it expects.
#[test]
fn ar3_3_every_compile_fail_doctest_names_its_error_code() {
    let mut wrong = Vec::new();
    let mut seen = 0;
    for (rel, src) in all_rust_files() {
        if !rel.starts_with("iso/crates/azlin-proto/src/") {
            continue;
        }
        for (n, line) in src.lines().enumerate() {
            let l = line.trim_start();
            let Some(fence) = l.strip_prefix("///").or_else(|| l.strip_prefix("//!")) else {
                continue;
            };
            let fence = fence.trim();
            if let Some(attrs) = fence.strip_prefix("```") {
                if attrs.split(',').any(|a| a.trim() == "compile_fail") {
                    seen += 1;
                    let coded = attrs.split(',').any(|a| {
                        let a = a.trim();
                        a.len() == 5
                            && a.starts_with('E')
                            && a[1..].chars().all(|c| c.is_ascii_digit())
                    });
                    if !coded {
                        wrong.push(format!(
                            "{rel}:{}: ```compile_fail without an error code",
                            n + 1
                        ));
                    }
                }
            }
        }
    }
    assert!(
        seen >= 4,
        "the scan found the compile_fail doctests: {seen}"
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- RF16: the mutation registry ----------------------------------------------------------------

/// The ids of the `mutant!("id")` sites in a file's code.
fn mutant_sites(code: &str) -> Vec<(String, usize)> {
    let t = tokens(code);
    let mut out = Vec::new();
    for w in t.windows(4) {
        if w[0].0.is_ident("mutant") && w[1].0.is_punct('!') && w[2].0.is_punct('(') {
            if let Tok::Str(id) = &w[3].0 {
                out.push((id.clone(), w[0].1));
            }
        }
    }
    out
}

/// `ar3_4_mutant_sites_match_the_registry`: every `mutant!` line of the product is a row of
/// `MUTANTS` and every row has its line, once. A mutant that nothing marks, or a mark that nothing
/// registers, is a guard no runner can turn off.
#[test]
fn ar3_4_mutant_sites_match_the_registry() {
    // the lexer finds a site, and a comment or a test module is no site
    assert_eq!(
        mutant_sites("fn f() { if !azlin_proto::mutant!(\"a_b\") { g(); } }"),
        vec![("a_b".to_string(), 1)]
    );
    let code = gate::code(
        "// mutant!(\"x\")\n#[cfg(test)]\nmod t { fn f() { mutant!(\"y\"); } }\nfn g() { mutant!(\"z\"); }\n",
    );
    assert_eq!(
        mutant_sites(&code),
        vec![("z".to_string(), 4)],
        "a comment and a test module mark nothing"
    );
    let files = gate::files(&ALL);
    let mut sites: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in &files {
        for (id, line) in mutant_sites(&f.text) {
            sites
                .entry(id)
                .or_default()
                .push(format!("{}:{line}", f.rel));
        }
    }
    let registered: BTreeSet<&str> = crate::mutants::MUTANTS.iter().map(|m| m.id).collect();
    assert_eq!(
        registered.len(),
        crate::mutants::MUTANTS.len(),
        "an id twice in MUTANTS"
    );
    for (id, at) in &sites {
        assert!(
            registered.contains(id.as_str()),
            "mutant!({id:?}) at {at:?} has no row in MUTANTS"
        );
        assert_eq!(
            at.len(),
            1,
            "mutant!({id:?}) marks more than one line: {at:?}"
        );
    }
    for id in &registered {
        assert!(
            sites.contains_key(*id),
            "MUTANTS names {id:?} but no mutant!({id:?}) marks a guard"
        );
    }
}

/// `ar3_4_every_mutant_has_a_killer_that_exists`: each killer is a function of the repository (a
/// unit test or a gate), or a chaos scenario of the catalogue.
#[test]
fn ar3_4_every_mutant_has_a_killer_that_exists() {
    use crate::mutants::{Killer, MUTANTS};
    let fns = all_fn_names();
    assert!(
        fns.contains("ar3_4_every_mutant_has_a_killer_that_exists"),
        "the scan reads this file"
    );
    let scenarios: BTreeSet<String> = all_rust_files()
        .into_iter()
        .filter(|(rel, _)| rel.starts_with("iso/crates/azctl/src/ctl/testing/"))
        .flat_map(|(_, src)| {
            source::lex(&src)
                .into_iter()
                .filter_map(|t| match t {
                    Tok::Str(s) => Some(s),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect();
    for m in MUTANTS {
        assert!(!m.killers.is_empty(), "{}: a mutant nothing kills", m.id);
        for k in m.killers {
            match k {
                Killer::Test(path) => {
                    let name = path.rsplit("::").next().unwrap_or(path);
                    assert!(
                        fns.contains(name),
                        "{}: killer test {path} does not exist",
                        m.id
                    );
                }
                Killer::Gate(name) => assert!(
                    fns.contains(*name),
                    "{}: killer gate {name} does not exist",
                    m.id
                ),
                Killer::Chaos(scenario) => {
                    assert!(
                        scenarios.contains(*scenario),
                        "{}: chaos scenario {scenario} is not in the catalogue",
                        m.id
                    )
                }
            }
        }
    }
    // the ids to place only shrink
    assert!(
        crate::mutants::UNPLACED.len() <= 30,
        "UNPLACED only shrinks (30 at the start of round 30)"
    );
}

/// `ar3_4_no_shipped_build_has_mutants`: the feature `mutants` is turned on by azlin-proto's own
/// feature of that name and by the `dev` features of azinit and azctl, and by nothing else; no
/// `default` feature reaches it, and no image command line names it.
#[test]
fn ar3_4_no_shipped_build_has_mutants() {
    let root = gate::repo();
    let mut manifests = Vec::new();
    fn find(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') && name != "node_modules" {
                    find(&p, out);
                }
            } else if name == "Cargo.toml" {
                out.push(p);
            }
        }
    }
    find(&root.join("iso"), &mut manifests);
    assert!(manifests.len() >= 8, "{manifests:?}");
    let mut turns_on = Vec::new();
    for m in &manifests {
        let text = std::fs::read_to_string(m).unwrap();
        let doc: toml::Table = toml::from_str(&text).unwrap_or_default();
        let rel = m.strip_prefix(&root).unwrap_or(m).display().to_string();
        let package = doc
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("");
        let features = doc.get("features").and_then(|f| f.as_table());
        if let Some(features) = features {
            for (name, list) in features {
                let items: Vec<&str> = list
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                    .unwrap_or_default();
                if items.iter().any(|i| i.ends_with("mutants")) {
                    turns_on.push((package.to_string(), name.clone(), rel.clone()));
                }
            }
            // `default` reaches the feature, directly or through another feature
            let reaches = |start: &str| -> bool {
                let mut todo = vec![start.to_string()];
                let mut seen = BTreeSet::new();
                while let Some(f) = todo.pop() {
                    if !seen.insert(f.clone()) {
                        continue;
                    }
                    let Some(list) = features.get(&f).and_then(|l| l.as_array()) else {
                        continue;
                    };
                    for i in list.iter().filter_map(|v| v.as_str()) {
                        if i.ends_with("mutants") {
                            return true;
                        }
                        todo.push(i.to_string());
                    }
                }
                false
            };
            assert!(
                !reaches("default"),
                "{rel}: the default features reach `mutants`"
            );
        }
        // a dependency declared with `features = ["mutants"]` outside dev-dependencies
        for table in ["dependencies", "build-dependencies"] {
            if let Some(deps) = doc.get(table).and_then(|d| d.as_table()) {
                for (dep, spec) in deps {
                    let on = spec
                        .get("features")
                        .and_then(|f| f.as_array())
                        .is_some_and(|a| {
                            a.iter()
                                .any(|v| v.as_str().is_some_and(|s| s.ends_with("mutants")))
                        });
                    assert!(
                        !on,
                        "{rel}: [{table}] {dep} enables `mutants` in a shipped build"
                    );
                }
            }
        }
    }
    // only azlin-proto's own feature and the dev features turn it on
    for (package, feature, rel) in &turns_on {
        let own = package == "azlin-proto" && feature == "mutants";
        let dev = feature == "dev" && matches!(package.as_str(), "azinit" | "azctl");
        assert!(own || dev, "{rel}: feature {feature:?} of {package} turns `mutants` on; only a `dev` feature of azinit or azctl may");
    }
    // the image is built without it: no build script, workflow or image command names the feature
    for rel in ["iso/image", ".github/workflows", "iso/scripts"] {
        let dir = root.join(rel);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() || p.file_name().is_some_and(|n| n == "mutants.sh") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            for (n, l) in text.lines().enumerate() {
                let code = l.trim_start();
                if !code.starts_with('#')
                    && (code.contains("--features") || code.contains(" -F "))
                    && code.contains("mutants")
                {
                    panic!(
                        "{}:{}: an image or workflow command line turns `mutants` on: {l}",
                        p.display(),
                        n + 1
                    );
                }
            }
        }
    }
}

// ---- RF34: a restore is whole only through passes() ----------------------------------------------

/// `": done\n"` as a closure's whole answer: an action prints that it is done and drops its steps
/// and warnings (a partial delete exits 0).
fn done_closure(code: &str) -> Vec<usize> {
    tokens(code)
        .into_iter()
        .filter_map(|(t, line)| match t {
            Tok::Str(s)
                if s.ends_with(": done\n") || (s.ends_with(": done") && s.contains("{}")) =>
            {
                Some(line)
            }
            _ => None,
        })
        .collect()
}

/// Reading a restore report's lists as the verdict: `report.failed.is_empty()`, `report.failed.len()`.
fn report_failed_read(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for w in t.windows(5) {
        if matches!(&w[0].0, Tok::Ident(r) if matches!(r.as_str(), "report" | "rep"))
            && w[1].0.is_punct('.')
            && w[2].0.is_ident("failed")
            && w[3].0.is_punct('.')
            && matches!(&w[4].0, Tok::Ident(m) if m == "is_empty" || m == "len")
        {
            out.push(w[0].1);
        }
    }
    out
}

fn done_needle() -> Needle {
    Needle::spanning(
        "a done line made by hand",
        done_closure,
        &["let t = |s| format!(\"{}: done\\n\", s);".to_string()],
        &["let t = |s| format!(\"{}: failed\\n\", s);".to_string()],
    )
}

fn report_exit_needle() -> Needle {
    Needle::spanning(
        "a restore report's list read as the verdict",
        report_failed_read,
        &["if report.failed.is_empty() { ok(); }".to_string()],
        &[
            "if report.passes().is_ok() { ok(); }".to_string(),
            "if other.failed.is_empty() { ok(); }".to_string(),
        ],
    )
}

/// RF34 `ar3_5_done_comes_from_passes`: an action's "done" line is `action_text`'s, which prints
/// its warnings after it; a closure that answers `"<summary>: done\n"` by hand drops them (a partial
/// delete exits 0). The sites of today are allowances that only go down.
#[test]
fn ar3_5_done_comes_from_passes() {
    let needles = vec![done_needle()];
    gate::self_test(&needles);
    let files = gate::files(&ALL);
    let found = gate::hits(&files, &needles);
    judge_or_print(
        "ar3_5_done_comes_from_passes",
        &found,
        baselines::DONE_FROM_PASSES,
        "RF34: the done line is action_text's, with its warnings",
    );
}

/// RF34 `ar3_5_restore_report_has_one_exit`: whether a restore is whole is `RestoreReport::passes`
/// and nothing else; no code reads the report's lists as the verdict. The sites of today are
/// allowances that only go down.
#[test]
fn ar3_5_restore_report_has_one_exit() {
    let needles = vec![report_exit_needle()];
    gate::self_test(&needles);
    let files = gate::files(&ALL);
    let found = gate::hits(&files, &needles);
    judge_or_print(
        "ar3_5_restore_report_has_one_exit",
        &found,
        baselines::REPORT_EXIT,
        "RF34: the verdict is RestoreReport::passes",
    );
}
