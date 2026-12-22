//! X-DELTA-EDGE2-2, X-DELTA-EDGE2-1: `creds::revocation_at` is the only constructor of a revocation
//! row, and a writer that holds this computer's clock does not stamp one with it.
//!
//! The lead (`creds::REVOCATION_LEAD_SECS`, X-DELTA-EDGE-1) is added in `revocation_at`; a writer that
//! built `Revocation { not_before: now, .. }` by hand reopened the E12 interleave on its path with
//! every test green, and one that stamped it with the operator's computer's second (the clock of
//! the machine that runs azctl, not the Workers') cut credentials the Workers had minted a
//! few seconds ago too late. The gate reads the production code of every crate and the Workers (the
//! shared gate's reading, `crate::pins::gate`: tests blanked, a file it cannot read failing it) and
//! counts, per file and exactly:
//! - a `Revocation { .. }` struct literal: the constructor and the row reader only;
//! - a call of `revocation_insert(`: the signed insert, from the three writers that exist
//!   (the token server's `drives::revocation`, azctl's `plan_cut` and `Ctl::revoke`);
//! - a function that takes an `OperatorClock` and writes a revocation: azctl's `plan_cut`, which
//!   takes this computer's reading only to compare it with the database's second for the note.
//!
//! A count that moves is a new writer or a stale allowance: the commit that adds a writer reads
//! `iso/docs`'s revocation rule first (the lead, the clock it is stamped from) and lists the writer
//! here with its reason.

use crate::pins::gate::{self, Allow, Needle, Root};
use crate::pins::source::{self, Tok};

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

/// The tokens of a file's code (comments and test items blanked) with their line numbers.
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

/// `Revocation {` where a struct is built: not its declaration, not an `impl .. for Revocation {`,
/// not a return type (`-> crate::control::Revocation {` is a signature, its brace the body's).
fn revocation_literal(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for (i, (tok, line)) in t.iter().enumerate() {
        if !tok.is_ident("Revocation") || !t.get(i + 1).is_some_and(|(n, _)| n.is_punct('{')) {
            continue;
        }
        // back over the path in front of it (`crate::control::`)
        let mut k = i;
        while k >= 3
            && t[k - 1].0.is_punct(':')
            && t[k - 2].0.is_punct(':')
            && matches!(t[k - 3].0, Tok::Ident(_))
        {
            k -= 3;
        }
        let before = k.checked_sub(1).map(|b| &t[b].0);
        let is_type_position = match before {
            Some(Tok::Ident(w)) => {
                matches!(
                    w.as_str(),
                    "struct" | "enum" | "for" | "impl" | "dyn" | "mod"
                )
            }
            // `->` ends in `>`; a type annotation `x: Revocation {` is no literal either
            Some(Tok::Punct('>' | ':')) => true,
            _ => false,
        };
        if !is_type_position {
            out.push(*line);
        }
    }
    out
}

/// A call of `revocation_insert(`: the signed insert of a row (its definition, `fn
/// revocation_insert(`, is not one).
fn revocation_insert_call(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for (i, (tok, line)) in t.iter().enumerate() {
        if tok.is_ident("revocation_insert")
            && t.get(i + 1).is_some_and(|(n, _)| n.is_punct('('))
            && !(i > 0 && t[i - 1].0.is_ident("fn"))
        {
            out.push(*line);
        }
    }
    out
}

/// A function that names `OperatorClock` - in its signature or its body - and writes a revocation
/// (`revocation_at` or `revocation_insert`): the line of its `fn`.
fn operator_clock_writer(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if !t[i].0.is_ident("fn") {
            i += 1;
            continue;
        }
        let line = t[i].1;
        // the signature, up to the `{` that opens the body (or a `;`: a declaration)
        let mut j = i + 1;
        let (mut paren, mut angle) = (0i32, 0i32);
        let mut operator = false;
        while j < t.len() {
            match &t[j].0 {
                Tok::Punct('(') => paren += 1,
                Tok::Punct(')') => paren -= 1,
                Tok::Punct('<') => angle += 1,
                Tok::Punct('>') if !(j > 0 && t[j - 1].0.is_punct('-')) => angle -= 1,
                Tok::Punct('{') if paren == 0 && angle <= 0 => break,
                Tok::Punct(';') if paren == 0 && angle <= 0 => break,
                Tok::Ident(w) if w == "OperatorClock" => operator = true,
                _ => {}
            }
            j += 1;
        }
        if j >= t.len() || !t[j].0.is_punct('{') {
            i = j.max(i + 1);
            continue;
        }
        // the body, to its matching brace
        let mut depth = 0i32;
        let mut writes = false;
        let mut k = j;
        while k < t.len() {
            match &t[k].0 {
                Tok::Punct('{') => depth += 1,
                Tok::Punct('}') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Ident(w) if w == "revocation_at" || w == "revocation_insert" => writes = true,
                Tok::Ident(w) if w == "OperatorClock" => operator = true,
                _ => {}
            }
            k += 1;
        }
        if operator && writes {
            out.push(line);
        }
        // the next function after this one's signature: nested functions are read too
        i = j + 1;
    }
    out
}

fn needles() -> Vec<Needle> {
    let planted = |s: &str| vec![s.to_string()];
    vec![
        Needle::spanning(
            "a Revocation built by hand",
            revocation_literal,
            &[
                "let r = Revocation { drive, member, not_before: now, created_at: now };"
                    .to_string(),
                "tx.push(crate::control::Revocation { drive: d, member: None, not_before: 0, created_at: 0 });"
                    .to_string(),
            ],
            &[
                "pub struct Revocation { pub drive: String }".to_string(),
                "let r: Revocation = make();".to_string(),
            ],
        ),
        Needle::spanning(
            "revocation_insert(",
            revocation_insert_call,
            &planted("let stmt = rowsig::revocation_insert(&master, &r);"),
            &planted("pub fn revocation_insert_unrelated() {}"),
        ),
        Needle::spanning(
            "an operator-clock function that writes a revocation",
            operator_clock_writer,
            &[
                "async fn cut(at: UnixSecs<OperatorClock>) { let r = creds::revocation_at(d, m, at); }"
                    .to_string(),
                "async fn cut() { let at = UnixSecs::<OperatorClock>::new(now()); let r = creds::revocation_at(d, m, at); }"
                    .to_string(),
            ],
            &[
                "async fn cut(at: UnixSecs<DbClock>) { let r = creds::revocation_at(d, m, at); }"
                    .to_string(),
                "fn plan(at: UnixSecs<OperatorClock>) { let n = note(at); }".to_string(),
            ],
        ),
    ]
}

/// Where the needles may occur, each file exactly.
const ALLOWED: &[Allow] = &[
    Allow::exactly(
        "iso/crates/azlin-proto/src/creds.rs",
        "a Revocation built by hand",
        1,
        "`revocation_at`: the one constructor, which adds the lead (X-DELTA-EDGE-1)",
    ),
    Allow::exactly(
        "iso/crates/azlin-proto/src/control.rs",
        "a Revocation built by hand",
        1,
        "`rows::row_revocation`: the reader of a stored row, which keeps what was written",
    ),
    Allow::exactly(
        "iso/crates/azlin-token/src/drives.rs",
        "revocation_insert(",
        1,
        "`drives::revocation`: every row of the token server (removals, reuses, lockdowns, hand-overs, bans, share cuts), on the clock its caller names",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/incident.rs",
        "revocation_insert(",
        1,
        "`plan_cut`: the operator's cut, dated by the control database's clock (X-DELTA-EDGE2-1)",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/control.rs",
        "revocation_insert(",
        1,
        "`Ctl::revoke`: dev drive delete and the suites' revocations, dated by the control database's clock (X-DELTA-EDGE2-1)",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/incident.rs",
        "an operator-clock function that writes a revocation",
        1,
        "`plan_cut`: takes this computer's reading only to compare it with the database's second for the note; the row is the database's (X-DELTA-EDGE2-1: `Ctl::revoke` and `drives ban` held the operator's second and were the second hit)",
    ),
];

/// X-DELTA-EDGE2-2: every writer of a revocation is one the table above names, and none builds the
/// row by hand or stamps it with the operator's computer's clock.
#[test]
fn edge2_2_the_revocation_has_one_constructor_and_the_writers_are_counted() {
    let needles = needles();
    gate::self_test(&needles);
    let files = gate::files(&ALL);
    let found = gate::hits(&files, &needles);
    let wrong = gate::judge(&found, ALLOWED);
    assert!(
        wrong.is_empty(),
        "a revocation is built outside `creds::revocation_at` or stamped from the operator's clock \
         ({} finding(s)):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The gate catches what it names: a file that builds the row by hand, calls the signed insert, or
/// stamps it from an operator clock is found by the needles (their own planted cases ran in the
/// test above; this one runs them over a whole planted file).
#[test]
fn edge2_2_a_writer_that_builds_the_row_by_hand_is_found() {
    let planted = "\
        fn remove(now: i64) -> Stmt {\n\
            let r = Revocation { drive: d, member: m, not_before: now, created_at: now };\n\
            rowsig::revocation_insert(&master, &r)\n\
        }\n\
        fn cut(at: UnixSecs<OperatorClock>) -> Stmt {\n\
            rowsig::revocation_insert(&master, &creds::revocation_at(d, m, at))\n\
        }\n\
        fn revoke() -> Stmt {\n\
            let at = UnixSecs::<OperatorClock>::new(now());\n\
            creds::revocation_at(d, m, at)\n\
        }\n";
    let code = gate::code(planted);
    let n = needles();
    let find = |name: &str| {
        n.iter()
            .find(|n| n.name == name)
            .map(|n| n.find(&code))
            .unwrap_or_default()
    };
    assert_eq!(find("a Revocation built by hand"), [2]);
    assert_eq!(find("revocation_insert("), [3, 6]);
    assert_eq!(
        find("an operator-clock function that writes a revocation"),
        [5, 8],
        "the operator's clock in a signature, and in a body"
    );
}
