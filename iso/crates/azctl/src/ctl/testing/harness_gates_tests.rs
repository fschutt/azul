//! The gates over the harness's own sources (ARCH28 RF15, class K30): what makes a check able to
//! fail. The harness is test code that ships (`azctl test ...`), so its sources are read as every
//! source gate reads them (`azlin_proto::pins::gate`: comments and test items blanked by the lexer,
//! each needle with its own planted and clean cases, allowances with a count that only falls).
//!
//! - `ar3_3_legacy_passes_only_shrink`: a check that passes on a sentence ([`Suite::run_text`],
//!   [`Suite::add`] with a result that may be `Ok`) is the legacy form. Each file counts its calls;
//!   a new one fails until it is `Suite::run` (with the evidence it looked at), and a count that
//!   went down must be edited down in the commit that migrated the scenario.
//! - `rf11_no_harness_observation_defaults_to_empty` (AR6 G4, X-AR3-NE6): an observation that is
//!   missing must not read as a default (`unwrap_or_default`; a literal, an empty value or `Null`
//!   in `unwrap_or` / `map_or` / `unwrap_or_else`; `.ok().flatten()`; `Err(_) =>`). The first
//!   version knew one spelling and cut each file at its first test module; this one reads the
//!   lexer's code of every harness file, tells an answer's field, a header, an answer that reads
//!   as `Null`, an empty value and a literal written as a closure from any other read, and counts
//!   the debt per file and kind (a count that only goes down); a site states
//!   `// collapse-ok: <why>` to leave it.
//! - `chaos_coverage_counts_are_the_tables_and_a_dagger_is_a_finding_still_open` (X-AR3-NE5): the
//!   chaos coverage matrix counts the cells that name a scenario, says how many of them have a
//!   killer, and marks the named scenarios that cannot fail, each for a finding still open.
//! - `ar3_3_no_source_text_for_behaviour` (O6): a test that includes a `.rs` file as text and
//!   judges its words is a row of a table that only goes down; a gate that reads the code through
//!   `pins::gate` is the exception.

use std::collections::BTreeSet;

use azlin_proto::mutants::{Killer, MUTANTS};
use azlin_proto::pins::gate::{self, Allow, Code, Gate, Hit, Needle, Root};
use azlin_proto::pins::source::{self, Tok};

/// azctl, where the harness and the few suites outside it are.
const AZCTL: Root = Root {
    dir: "iso/crates/azctl/src",
    min_files: 100,
};

/// The tokens of a file's code with the line each starts on.
pub(crate) fn tokens(code: &str) -> Vec<(Tok, usize)> {
    let (spans, _) = source::lex_spans(code);
    let mut line = 1usize;
    let mut at = 0usize;
    spans
        .into_iter()
        .map(|(t, r)| {
            // the lexer's spans start on a char and never go back: a range that cannot be sliced
            // is a broken lexer, and every line number after it would be wrong
            line += code
                .get(at..r.start)
                .unwrap_or_else(|| {
                    panic!(
                        "a token span out of order or inside a char: {at}..{}",
                        r.start
                    )
                })
                .matches('\n')
                .count();
            at = r.start;
            (t, line)
        })
        .collect()
}

/// The token ranges of the arguments of the call whose `(` is `t[open]`: split at the commas
/// that stand outside any bracket. Empty when the call is not closed.
fn call_args(t: &[(Tok, usize)], open: usize) -> Vec<std::ops::Range<usize>> {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut from = open + 1;
    for (i, (tok, _)) in t.iter().enumerate().skip(open) {
        match tok {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if from < i {
                        args.push(from..i);
                    }
                    return args;
                }
            }
            Tok::Punct(',') if depth == 1 => {
                args.push(from..i);
                from = i + 1;
            }
            _ => {}
        }
    }
    Vec::new()
}

/// The lines of the legacy free-text passes of `code`: a call of `.run_text(`, and a call of
/// `.add(` with three arguments whose third is not an `Err(..)` written out (a failure costs no
/// pass). `.add_evidence(` and `.run(` are the evidence forms and are not found.
fn legacy_passes(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for i in 0..t.len() {
        if !t[i].0.is_punct('.') || !t.get(i + 2).is_some_and(|x| x.0.is_punct('(')) {
            continue;
        }
        match t.get(i + 1).and_then(|x| x.0.ident()) {
            Some("run_text") => out.push(t[i + 1].1),
            Some("add") => {
                let args = call_args(&t, i + 2);
                let failure = args.get(2).is_some_and(|a| {
                    t.get(a.start).is_some_and(|x| x.0.is_ident("Err"))
                        && t.get(a.start + 1).is_some_and(|x| x.0.is_punct('('))
                });
                if args.len() == 3 && !failure {
                    out.push(t[i + 1].1);
                }
            }
            _ => {}
        }
    }
    out
}

/// The needle's name.
const LEGACY: &str = "a free-text pass (run_text, or add with a result that may be Ok)";

fn legacy_needle() -> Needle {
    Needle::spanning(
        LEGACY,
        legacy_passes,
        &[
            "    suite.run_text(\"a\", || async { Ok(\"fine\".to_string()) }).await;".to_string(),
            "    s.add(\"a\", started, verdict);".to_string(),
            "    suite.add(\"a\", Instant::now(), Ok(format!(\"b\")));".to_string(),
            "    suite\n        .run_text(\"a\", || x)\n        .await;".to_string(),
        ],
        &[
            "    suite.run(\"a\", || async { Evidence::looked(1, \"disks\", \"ok\") }).await;"
                .to_string(),
            "    suite.add(\"a\", started, Err(format!(\"b\")));".to_string(),
            "    roots.add(c.unwrap()).unwrap();".to_string(),
            "    suite.add_evidence(\"a\", started, ev);".to_string(),
        ],
    )
}

/// Why a file still holds free-text passes.
const WHY: &str = "the scenarios of this file return a sentence; they move to Suite::run (B30-ORACLES-A, B30-ORACLES-B) and the count falls";

/// The free-text passes of today, per file (measured with the gate's own needle, 2026-11-05).
/// A migration edits its file's count down in its own commit; a file whose count reaches 0 loses
/// its row.
const LEGACY_ALLOWS: &[Allow] = &[
    Allow::exactly(
        "iso/crates/azctl/src/ctl/mod.rs",
        LEGACY,
        2,
        "the store catalogue's stage 0 and stage 1' set-up steps (setup.run_text)",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/providers/adapters/suite.rs",
        LEGACY,
        9,
        "the provider adapters' suite",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/mod.rs",
        LEGACY,
        1,
        "Suite::run_text records through add (the legacy form's own recorder)",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos.rs",
        LEGACY,
        159,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos_ops.rs",
        LEGACY,
        7,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos_tls.rs",
        LEGACY,
        25,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos_v1.rs",
        LEGACY,
        304,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos_v1/ops.rs",
        LEGACY,
        54,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos_v1/review27.rs",
        LEGACY,
        80,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos_v1/review27_offsite.rs",
        LEGACY,
        27,
        WHY,
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli.rs", LEGACY, 20, WHY),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/cli_dev.rs",
        LEGACY,
        6,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/contract.rs",
        LEGACY,
        16,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/differential.rs",
        LEGACY,
        4,
        WHY,
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e.rs", LEGACY, 46, WHY),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/e2e_archive.rs",
        LEGACY,
        11,
        WHY,
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/gui.rs", LEGACY, 2, WHY),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/image_store.rs",
        LEGACY,
        2,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/invariants.rs",
        LEGACY,
        13,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/isolation.rs",
        LEGACY,
        9,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/kernel.rs",
        LEGACY,
        15,
        WHY,
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/money.rs", LEGACY, 14, WHY),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/overflow.rs",
        LEGACY,
        9,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/purchase.rs",
        LEGACY,
        20,
        WHY,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/s3tests.rs",
        LEGACY,
        6,
        WHY,
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/sim.rs", LEGACY, 1, WHY),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/sim_store.rs",
        LEGACY,
        2,
        WHY,
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/soak.rs", LEGACY, 4, WHY),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/warp.rs", LEGACY, 4, WHY),
];

#[test]
fn ar3_3_legacy_passes_only_shrink() {
    Gate {
        name: "RF15: free-text passes",
        roots: &[AZCTL],
        needles: vec![legacy_needle()],
        allows: LEGACY_ALLOWS,
    }
    .run();
}

/// The needle counts a `run_text` call and an `add` whose result may be `Ok`, once per call, and
/// leaves out a failure written as `Err(..)`, the evidence forms, a call in a test module and one
/// in a comment.
#[test]
fn ar3_3_the_legacy_needle_counts_run_text_and_add_calls_that_may_pass() {
    let src = "fn a() {\n    suite.run_text(\"x\", || f()).await;\n    suite.add(\"x\", t, Err(e));\n    suite.add(\"x\", t, r);\n    suite.run(\"x\", || f()).await;\n    suite.add_evidence(\"x\", t, r);\n    // suite.run_text(\"c\", f);\n}\n#[cfg(test)]\nmod t {\n    fn b() { s.run_text(\"y\", f); }\n}\n";
    assert_eq!(legacy_passes(&gate::code(src)), vec![2, 4]);
    // two calls on one line count twice; a call split over lines counts at its method's line
    let src = "fn a() { s.run_text(\"x\", f); s.run_text(\"y\", g); }\nfn b() {\n    s\n        .run_text(\"z\", h)\n        .await;\n}\n";
    assert_eq!(legacy_passes(&gate::code(src)), vec![1, 1, 4]);
}

// ---- RF11 / AR6 G4: no harness observation defaults ---------------------------------------------

/// The harness: what azctl compiles under `ctl/testing/`.
const HARNESS: &str = "iso/crates/azctl/src/ctl/testing/";

/// The harness's files as every gate reads them (`pins::gate::files`: comments and test items
/// blanked by the lexer, so what follows a test module in the middle of a file is read too - the
/// first version of this gate cut each file at its first `#[cfg(test)]\nmod ` as text, X-AR3-NE1).
pub(crate) fn harness_files() -> Vec<Code> {
    let files: Vec<Code> = gate::files(&[AZCTL])
        .into_iter()
        .filter(|f| f.rel.starts_with(HARNESS))
        .collect();
    assert!(
        files.len() >= 30,
        "the gate read the harness: {} files",
        files.len()
    );
    files
}

/// The start of the receiver chain that ends just before the `.` at `dot`: back over the
/// identifiers, paths, calls and indexing of one expression, to the token after the delimiter that
/// opened it (`=`, `,`, `(`, `;`, an operator or a keyword). The same reading as the statement-level
/// gate `ar3_2_no_decision_read_is_defaulted` has of a chain.
fn chain_start(t: &[(Tok, usize)], dot: usize) -> usize {
    let mut depth = 0i32;
    let mut i = dot;
    while i > 0 {
        match &t[i - 1].0 {
            Tok::Punct(')' | ']' | '}') => depth += 1,
            Tok::Punct('(' | '[' | '{') => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            Tok::Punct(',' | ';' | '=' | '|' | '&') if depth == 0 => break,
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

/// What a default defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// A field of a JSON answer read by name (`v["id"].as_str().unwrap_or("")`): a literal
    /// written as the plain argument of `unwrap_or` / `map_or`.
    Field,
    /// A response header (`header(&r.1, "etag").unwrap_or("")`): a plain literal.
    Header,
    /// Any other read with a plain literal default (`unwrap_or(0)`, `map_or(-1, ..)`).
    Other,
    /// An answer or a lookup that is not there, read as `Null`
    /// (`serde_json::from_slice(&body).unwrap_or(Value::Null)`): every field read from it reads as
    /// its own default, so one failed parse hides behind all of them.
    Null,
    /// A read that defaults to an empty value (`unwrap_or(Duration::ZERO)`, `unwrap_or(&vec![])`).
    Empty,
    /// A literal default written some other way: in a closure (`unwrap_or_else(|| 0)`), borrowed
    /// (`unwrap_or(&0)`) or converted (`unwrap_or_else(|| "?".into())`, `map_or("-".to_string(), ..)`).
    Written,
}

/// What a default is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A number, `true`, `false` or a string.
    Literal,
    /// An empty value: `Duration::ZERO`, `vec![]`, `String::new()`, `Vec::new()`, `Default::default()`.
    Empty,
    /// `Null`, a JSON value that says nothing.
    Null,
}

/// The accessors of a JSON `Value` a field is read with.
const FIELD_ACCESSORS: [&str; 7] = [
    "as_str",
    "as_u64",
    "as_i64",
    "as_bool",
    "as_f64",
    "as_array",
    "as_object",
];

fn is_literal(t: &Tok) -> bool {
    match t {
        Tok::Ident(w) => w.starts_with(|c: char| c.is_ascii_digit()) || w == "false" || w == "true",
        Tok::Str(_) => true,
        _ => false,
    }
}

/// The default written at `t[k]` and the index after it: a literal (a minus before a number and a
/// borrow before any default allowed), `Null` (a path that ends in it: `Value::Null`,
/// `serde_json::Value::Null`), or an empty value (a path that ends in `ZERO`, `vec![]`,
/// `String::new()`, `Vec::new()`, `Default::default()`).
fn default_at(t: &[(Tok, usize)], k: usize) -> Option<(Shape, usize)> {
    let mut k = k;
    if t.get(k)
        .is_some_and(|x| x.0.is_punct('-') || x.0.is_punct('&'))
    {
        k += 1;
    }
    if t.get(k).is_some_and(|x| is_literal(&x.0)) {
        return Some((Shape::Literal, k + 1));
    }
    // a path: `Value::Null`, `Duration::ZERO`, `String::new`
    let mut segments = Vec::new();
    let mut j = k;
    loop {
        segments.push(t.get(j)?.0.ident()?);
        j += 1;
        if t.get(j).is_some_and(|x| x.0.is_punct(':'))
            && t.get(j + 1).is_some_and(|x| x.0.is_punct(':'))
        {
            j += 2;
        } else {
            break;
        }
    }
    let punct = |at: usize, c: char| t.get(at).is_some_and(|x| x.0.is_punct(c));
    match segments.as_slice() {
        [.., "Null"] => Some((Shape::Null, j)),
        [.., "ZERO"] => Some((Shape::Empty, j)),
        ["vec"] if punct(j, '!') && punct(j + 1, '[') && punct(j + 2, ']') => {
            Some((Shape::Empty, j + 3))
        }
        [.., "String" | "Vec" | "Default", "new" | "default"]
            if punct(j, '(') && punct(j + 1, ')') =>
        {
            Some((Shape::Empty, j + 2))
        }
        _ => None,
    }
}

/// Where the body of the closure that starts at `t[k]` begins: after `|..|` (a `move` before it
/// allowed). None when `t[k]` is no closure of at most a few parameters.
fn closure_body(t: &[(Tok, usize)], k: usize) -> Option<usize> {
    let mut k = k;
    if t.get(k)?.0.is_ident("move") {
        k += 1;
    }
    if !t.get(k)?.0.is_punct('|') {
        return None;
    }
    let from = k + 1;
    (from..from + 8)
        .find(|&at| t.get(at).is_some_and(|x| x.0.is_punct('|')))
        .map(|at| at + 1)
}

/// What the call `name(..)` whose `(` is `t[open]` defaults to, when its one argument is a default
/// and nothing follows it in the call but `,` or `)`: `unwrap_or(<default>)`, `map_or(<default>,
/// ..)`, `unwrap_or_else(|..| <default>)`. With whether it is written plainly - a literal that is
/// the bare argument of `unwrap_or` / `map_or`, the form the first version of the gate knew - and
/// not borrowed, converted to an owned value (`"".into()`, `"?".to_string()`) or the body of a
/// closure.
fn defaulted_to(t: &[(Tok, usize)], name: &str, open: usize) -> Option<(Shape, bool)> {
    let closure = name == "unwrap_or_else";
    let from = if closure {
        closure_body(t, open + 1)?
    } else {
        open + 1
    };
    let borrowed = t.get(from).is_some_and(|x| x.0.is_punct('&'));
    let (shape, mut end) = default_at(t, from)?;
    let punct = |at: usize, c: char| t.get(at).is_some_and(|x| x.0.is_punct(c));
    let converts = t
        .get(end + 1)
        .and_then(|x| x.0.ident())
        .is_some_and(|w| matches!(w, "into" | "to_string" | "to_owned"));
    let mut converted = false;
    if shape == Shape::Literal
        && punct(end, '.')
        && converts
        && punct(end + 2, '(')
        && punct(end + 3, ')')
    {
        end += 4;
        converted = true;
    }
    (punct(end, ',') || punct(end, ')')).then_some((shape, !(closure || borrowed || converted)))
}

/// Each `.unwrap_or(<default>)`, `.map_or(<default>, ..)` and `.unwrap_or_else(|..| <default>)` of
/// `code`: its line, and what it defaults - `Null`, an empty value, a literal written some other
/// way than plainly, or a plain literal told by what its receiver chain reads.
fn literal_defaults(code: &str) -> Vec<(usize, Family)> {
    let t = tokens(code);
    let mut out = Vec::new();
    for i in 1..t.len().saturating_sub(2) {
        let Some(name) = t[i].0.ident() else { continue };
        if !matches!(name, "unwrap_or" | "map_or" | "unwrap_or_else")
            || !t[i - 1].0.is_punct('.')
            || !t[i + 1].0.is_punct('(')
        {
            continue;
        }
        let Some((shape, plain)) = defaulted_to(&t, name, i + 1) else {
            continue;
        };
        let start = chain_start(&t, i - 1);
        let chain: Vec<&str> = t[start..i - 1].iter().filter_map(|x| x.0.ident()).collect();
        let family = match (shape, plain) {
            (Shape::Null, _) => Family::Null,
            (Shape::Empty, _) => Family::Empty,
            (Shape::Literal, false) => Family::Written,
            (Shape::Literal, true) if chain.iter().any(|w| FIELD_ACCESSORS.contains(w)) => {
                Family::Field
            }
            (Shape::Literal, true) if chain.contains(&"header") => Family::Header,
            (Shape::Literal, true) => Family::Other,
        };
        out.push((t[i].1, family));
    }
    out
}

fn family_lines(code: &str, want: Family) -> Vec<usize> {
    literal_defaults(code)
        .into_iter()
        .filter(|(_, f)| *f == want)
        .map(|(line, _)| line)
        .collect()
}

fn field_default_lines(code: &str) -> Vec<usize> {
    family_lines(code, Family::Field)
}

fn header_default_lines(code: &str) -> Vec<usize> {
    family_lines(code, Family::Header)
}

fn null_default_lines(code: &str) -> Vec<usize> {
    family_lines(code, Family::Null)
}

fn empty_default_lines(code: &str) -> Vec<usize> {
    family_lines(code, Family::Empty)
}

fn written_default_lines(code: &str) -> Vec<usize> {
    family_lines(code, Family::Written)
}

fn literal_default_lines(code: &str) -> Vec<usize> {
    family_lines(code, Family::Other)
}

/// `unwrap_or_default`: the spelling the first version of this gate knew.
fn unwrap_or_default_lines(code: &str) -> Vec<usize> {
    tokens(code)
        .into_iter()
        .filter(|(t, _)| t.is_ident("unwrap_or_default"))
        .map(|(_, line)| line)
        .collect()
}

/// `.ok().flatten()`: a failed read and an absent value, both read as none.
fn ok_flatten_lines(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for i in 0..t.len().saturating_sub(6) {
        if t[i].0.is_punct('.')
            && t[i + 1].0.is_ident("ok")
            && t[i + 2].0.is_punct('(')
            && t[i + 3].0.is_punct(')')
            && t[i + 4].0.is_punct('.')
            && t[i + 5].0.is_ident("flatten")
        {
            out.push(t[i + 1].1);
        }
    }
    out
}

/// `Err(_) =>`: an arm that takes a failure of any kind as one outcome.
fn any_error_lines(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for i in 0..t.len().saturating_sub(5) {
        if t[i].0.is_ident("Err")
            && t[i + 1].0.is_punct('(')
            && t[i + 2].0.is_ident("_")
            && t[i + 3].0.is_punct(')')
            && t[i + 4].0.is_punct('=')
            && t[i + 5].0.is_punct('>')
        {
            out.push(t[i].1);
        }
    }
    out
}

const UNWRAP_OR_DEFAULT: &str = "unwrap_or_default (an observation that defaults to empty)";
const FIELD_DEFAULT: &str = "an answer's field read by name with a literal default";
const HEADER_DEFAULT: &str = "a response header read with a literal default";
const LITERAL_DEFAULT: &str = "another read with a literal default (unwrap_or(0), map_or(-1, ..))";
const NULL_DEFAULT: &str =
    "an answer or a lookup that is not there, read as Null (unwrap_or(Value::Null))";
const EMPTY_DEFAULT: &str =
    "a read that defaults to an empty value (unwrap_or(Duration::ZERO), unwrap_or(&vec![]))";
const WRITTEN_DEFAULT: &str = "a literal default written as a closure, borrowed or converted (unwrap_or_else(|| 0), unwrap_or(&0), unwrap_or_else(|| \"?\".into()))";
const OK_FLATTEN: &str = ".ok().flatten()";
const ANY_ERROR: &str = "Err(_) => (a failure of any kind is one outcome)";

fn lines(cases: &[&str]) -> Vec<String> {
    cases.iter().map(|c| c.to_string()).collect()
}

/// The nine spellings of an observation that reads as a default when it is missing, each with its
/// own planted and clean cases.
fn defaulting_needles() -> Vec<Needle> {
    vec![
        Needle::spanning(
            UNWRAP_OR_DEFAULT,
            unwrap_or_default_lines,
            &lines(&["    let s = std::fs::read_to_string(p).unwrap_or_default();"]),
            &lines(&[
                "    let s = std::fs::read_to_string(p).unwrap_or_else(|_| \"?\".into());",
                "    let unwrap_or_default_calls = 3;",
            ]),
        ),
        Needle::spanning(
            FIELD_DEFAULT,
            field_default_lines,
            &lines(&[
                "    let n = v[\"count\"].as_u64().unwrap_or(0);",
                "    let id = v[\"drive\"][\"id\"].as_str().unwrap_or(\"\").to_string();",
                "    let n = v[\"nodes\"].as_array().map_or(0, Vec::len);",
                "    let up = v[\"dev\"][\"running\"]\n        .as_bool()\n        .unwrap_or(false);",
            ]),
            &lines(&[
                "    let n = v[\"count\"].as_u64().ok_or(\"no count\")?;",
                "    let n = other.unwrap_or(0);",
                "    let n = v[\"count\"].as_u64().unwrap_or(limit);",
                "    let id = v[\"id\"].as_str().unwrap_or_else(|| \"\");",
                "    let id = v[\"id\"].as_str().unwrap_or(&\"\");",
            ]),
        ),
        Needle::spanning(
            HEADER_DEFAULT,
            header_default_lines,
            &lines(&[
                "    let etag = header(&r.1, \"etag\").unwrap_or(\"\").to_string();",
                "    let etag = super::header(&r.1, \"etag\")\n        .unwrap_or(\"\")\n        .to_string();",
            ]),
            &lines(&[
                "    let etag = header(&r.1, \"etag\").ok_or(\"no etag\")?;",
                "    let n = other.unwrap_or(0);",
            ]),
        ),
        Needle::spanning(
            NULL_DEFAULT,
            null_default_lines,
            &lines(&[
                "    let v: Value = r.json().await.unwrap_or(Value::Null);",
                "    let v = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);",
                "    let d = list\n        .iter()\n        .find(|d| d[\"id\"] == id)\n        .cloned()\n        .unwrap_or(Value::Null);",
                "    let v = serde_json::from_str(&text).unwrap_or_else(|_| Value::Null);",
            ]),
            &lines(&[
                "    let v: Value = r.json().await.map_err(|e| e.to_string())?;",
                "    let v = x.unwrap_or(Value::Bool(true));",
                "    let n = x.unwrap_or(limit);",
            ]),
        ),
        Needle::spanning(
            EMPTY_DEFAULT,
            empty_default_lines,
            &lines(&[
                "    let longest = dropped.iter().max().copied().unwrap_or(Duration::ZERO);",
                "    let sigs = issued[\"sigs\"].as_array().unwrap_or(&vec![]);",
                "    let name = it.next().unwrap_or(String::new());",
                "    let names = it.next().unwrap_or_else(|| Vec::new());",
            ]),
            &lines(&[
                "    let n = x.unwrap_or(usize::MAX);",
                "    let v = x.unwrap_or(Vec::with_capacity(4));",
                "    let d = x.unwrap_or_else(|| dir.join(\"data\"));",
            ]),
        ),
        Needle::spanning(
            WRITTEN_DEFAULT,
            written_default_lines,
            &lines(&[
                "    let id = v[\"id\"].as_str().unwrap_or_else(|| \"\");",
                "    let leader = dev.leader().await.unwrap_or_else(|| \"n1\".into());",
                "    let n = counts.get(k).unwrap_or(&0);",
                "    let g = o.map_or(\"unread\".to_string(), |g| g.to_string());",
                "    let n = x.unwrap_or_else(|_| -1);",
            ]),
            &lines(&[
                "    let n = x.unwrap_or(0);",
                "    let d = x.unwrap_or_else(|| dir.join(\"data\"));",
                "    let m = x.unwrap_or_else(|e| e.into_inner());",
                "    let t = x.unwrap_or_else(|| format!(\"{}\", y));",
            ]),
        ),
        Needle::spanning(
            LITERAL_DEFAULT,
            literal_default_lines,
            &lines(&[
                "    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);",
                "    let code = o.status.code().unwrap_or(-1);",
                "    let n = rows.first().map_or(-1, |r| r.i64(\"n\"));",
                "    let on = s.release.as_deref().unwrap_or(\"-\");",
            ]),
            &lines(&[
                "    let n = x.unwrap_or(limit);",
                "    let v = a[\"x\"].as_u64().unwrap_or(0);",
                "    let t = header(&r, \"etag\").unwrap_or(\"\");",
                "    let n = counts.get(k).unwrap_or(&0);",
                "    let n = x.unwrap_or_else(|| 0);",
            ]),
        ),
        Needle::spanning(
            OK_FLATTEN,
            ok_flatten_lines,
            &lines(&["    let s = f().await.ok().flatten();"]),
            &lines(&[
                "    let s = f().await.ok();",
                "    let s = f().await.flatten();",
            ]),
        ),
        Needle::spanning(
            ANY_ERROR,
            any_error_lines,
            &lines(&["        Err(_) => None,", "        Ok(0) | Err(_) => break,"]),
            &lines(&[
                "        Err(e) => return Err(e.to_string()),",
                "        Ok(_) => {}",
            ]),
        ),
    ]
}

/// Whether the site says why a missing value may read as a default: its line, or the block of
/// comment lines just above it, says `// collapse-ok: <why>` (rule 8) or `// policy: <why>` (the
/// statement-level gate's exit) with a reason. Such a site is judged, and is not debt. Only a
/// comment of its own counts above, so one statement's note does not cover the next statement.
fn stated(file: &Code, line: usize) -> bool {
    let src: Vec<&str> = file.source.lines().collect();
    let at = |l: usize| l.checked_sub(1).and_then(|i| src.get(i)).copied();
    let says = |text: &str| {
        ["// collapse-ok:", "// policy:"].iter().any(|marker| {
            text.split_once(marker)
                .is_some_and(|(_, why)| !why.trim().is_empty())
        })
    };
    if at(line).is_some_and(says) {
        return true;
    }
    let mut above = line.saturating_sub(1);
    while let Some(text) = at(above).filter(|t| t.trim_start().starts_with("//")) {
        if says(text) {
            return true;
        }
        above -= 1;
    }
    false
}

/// The hits of `needles` over `files`, minus the ones that state their reason at the site.
fn unstated_hits(files: &[Code], needles: &[Needle]) -> Vec<Hit> {
    gate::hits(files, needles)
        .into_iter()
        .filter(|h| {
            files
                .iter()
                .find(|f| f.rel == h.rel)
                .is_some_and(|f| !stated(f, h.line))
        })
        .collect()
}

/// What the table's reasons begin with: a judged input, or debt (an observation read with a
/// default, not judged yet).
const KINDS: [&str; 2] = ["input:", "debt:"];

/// The shared reason of the literal defaults whose files hold both kinds.
const OTHER_DEBT: &str = "debt: a count, flag, status or size read with a literal default (a missing one reads 0, -1 or false) beside inputs of the harness itself; the lane that converts the file judges each site, and states an input with `// collapse-ok:`";

/// The shared reason of the answers and lookups that read as Null.
const NULL_DEBT: &str = "debt: a body that is not JSON, or a lookup that finds nothing, reads as Null, and every field read from it reads as its own default - one failed parse hides behind all of them; the lane that moves the file to typed documents makes the parse an error";

/// The debt of the harness, measured with the gate's own needles (2026-11-05; the three spellings
/// added the same day - `Null`, an empty value, a literal written as a closure, borrowed or
/// converted - have rows of their own and moved none of the others): every site of the nine
/// spellings in `ctl/testing/`, per file, with its kind. An `input:` row is judged (the reason says why a missing value is the right
/// default); a `debt:` row is an observation read with a default that nobody has judged yet - a
/// lane that converts a file to `Suite::run` and typed documents lowers its rows in the same
/// commit. A new site fails until it is a row, or states `// collapse-ok: <why>` at the site.
const DEFAULT_ALLOWS: &[Allow] = &[
    Allow::exactly("iso/crates/azctl/src/ctl/testing/acme_mock.rs", UNWRAP_OR_DEFAULT, 1, "input: the mock CA reading a request"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/acme_mock.rs", ANY_ERROR, 1, "input: the mock CA answers a request whose body could not be read with 413"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", FIELD_DEFAULT, 13, "debt: a node's admin documents and the token server's answers read by name; a missing field reads as the default (B30-ORACLES-A moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", HEADER_DEFAULT, 8, "debt: an S3 answer's etag and x-azlin-* headers read by name; an absent one reads empty (B30-ORACLES-A converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", NULL_DEFAULT, 3, NULL_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", LITERAL_DEFAULT, 15, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", WRITTEN_DEFAULT, 1, "input: a label in the detail of a pass when the field is absent (`?`)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", ANY_ERROR, 5, "debt: two timeouts' Elapsed, two leader lookups that failed (read as no victim) and a disk row that failed (read as empty)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_ops.rs", UNWRAP_OR_DEFAULT, 1, "input: the half of the harness's own node.toml text"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_ops.rs", LITERAL_DEFAULT, 4, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_ops.rs", WRITTEN_DEFAULT, 1, "debt: a leader nobody knows reads as n1 (B30-ORACLES-A)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1.rs", FIELD_DEFAULT, 9, "debt: a node's admin documents (the map epoch, the progress) read by name; a missing field reads as the default (B30-ORACLES-B moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1.rs", HEADER_DEFAULT, 9, "debt: an S3 answer's etag and x-azlin-error headers read by name; an absent one reads empty (B30-ORACLES-B converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1.rs", LITERAL_DEFAULT, 17, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1.rs", EMPTY_DEFAULT, 1, "input: the longest of no dropped connections is zero; it is only shown, the checks before it decide"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1.rs", ANY_ERROR, 4, "debt: retry loops that ask again until their deadline, a listing that reads as empty while the node does not answer (its callers wait and say what they saw) and a read that timed out inside a loop"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/ops.rs", UNWRAP_OR_DEFAULT, 2, "input: parsing the harness's own endpoint"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/ops.rs", LITERAL_DEFAULT, 5, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/ops.rs", WRITTEN_DEFAULT, 1, "input: the request target of a URL with no path is `/`"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/ops.rs", ANY_ERROR, 5, "debt: a full filler disk ends the write loop, two PUT timeouts, a failed PUT ignored while the node is gone, and a read error that ends a drain"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/review27.rs", UNWRAP_OR_DEFAULT, 1, "input: an environment switch, an input"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/review27.rs", HEADER_DEFAULT, 1, "debt: an S3 answer's etag read by name; an absent one reads empty (B30-ORACLES-B converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/review27.rs", LITERAL_DEFAULT, 3, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/review27.rs", OK_FLATTEN, 1, "debt: a failed read of the lifecycle row reads as none seen (B30-ORACLES-B)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos_v1/review27.rs", ANY_ERROR, 9, "debt: eight timeouts' Elapsed read as `no answer in N s` and a failed PUT in a loop that is not counted as answered"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli.rs", FIELD_DEFAULT, 14, "debt: azctl's JSON output and the signup answers read by name; a missing field reads as the default (B30-ORACLES-A moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli.rs", NULL_DEFAULT, 2, NULL_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli.rs", LITERAL_DEFAULT, 6, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli_dev.rs", FIELD_DEFAULT, 7, "debt: dev's status JSON read by name; a missing field reads as the default (B30-ORACLES-A moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli_dev.rs", NULL_DEFAULT, 2, NULL_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli_dev.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/contract.rs", UNWRAP_OR_DEFAULT, 1, "input: an absent list of names (no switches) is the contract's empty list"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/contract.rs", FIELD_DEFAULT, 6, "debt: the contract's offers and methods read by name; a missing field reads as the default (B30-ORACLES-A moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/contract.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/dev_helpers.rs", UNWRAP_OR_DEFAULT, 1, "input: the body of a refusal, only shown"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/dev_helpers.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/differential.rs", HEADER_DEFAULT, 1, "debt: an S3 answer's header read by name; an absent one reads empty (B30-ORACLES-A converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/differential.rs", LITERAL_DEFAULT, 2, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e.rs", UNWRAP_OR_DEFAULT, 2, "input: a client's absent session token for a tool's environment"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e.rs", FIELD_DEFAULT, 57, "debt: the token server's answers (signup, checkout, share, key) read by name; a missing field reads as the default (B30-ORACLES-B moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e.rs", HEADER_DEFAULT, 15, "debt: an S3 answer's etag, content-length and last-modified read by name; an absent one reads empty (B30-ORACLES-B converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e.rs", NULL_DEFAULT, 4, NULL_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e.rs", EMPTY_DEFAULT, 1, "input: a missing list of signatures reads empty, and the next check (one signature) fails on it"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e_archive.rs", FIELD_DEFAULT, 7, "debt: the signup and archive answers read by name; a missing field reads as the default (B30-ORACLES-A moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/e2e_archive.rs", NULL_DEFAULT, 1, NULL_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/gui.rs", WRITTEN_DEFAULT, 1, "input: the verdict line shown when the GUI test script exited 0 without a PASS line - the exit code decides, the line is only shown"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/invariants.rs", HEADER_DEFAULT, 3, "debt: the I4 comparison's content-length, last-modified and etag of each node (all absent reads equal: C3-3) read by name; an absent one reads empty (B30-ORACLES-A converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/invariants.rs", LITERAL_DEFAULT, 8, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/invariants.rs", WRITTEN_DEFAULT, 1, "input: a figure the node did not report is named `unread` in the evidence it is listed in"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/invariants.rs", ANY_ERROR, 1, "debt: a failed request reads as status 0 in a poll"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/isolation.rs", FIELD_DEFAULT, 12, "debt: the signup, share and key answers read by name; a missing field reads as the default (B30-ORACLES-A moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/isolation.rs", HEADER_DEFAULT, 2, "debt: an S3 answer's headers read by name; an absent one reads empty (B30-ORACLES-A converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/isolation.rs", NULL_DEFAULT, 1, NULL_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/kernel.rs", UNWRAP_OR_DEFAULT, 1, "input: the console's lines are only looked for: an unreadable console finds none, which fails"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/kernel.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/load.rs", UNWRAP_OR_DEFAULT, 1, "input: a range of the load's own body"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/load.rs", HEADER_DEFAULT, 4, "debt: the x-azlin-error code of a reply read by name; an absent one reads empty (B30-ORACLES-A converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/load.rs", ANY_ERROR, 1, "input: a timeout's Elapsed is the attempt's transport failure `timeout`"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/money.rs", FIELD_DEFAULT, 9, "debt: the money flow's answers and the books' rows read by name; a missing field reads as the default (B30-ORACLES-B moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/money.rs", LITERAL_DEFAULT, 4, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/purchase.rs", FIELD_DEFAULT, 41, "debt: the purchase flow's answers (checkout, ladder, webhooks, keys) read by name; a missing field reads as the default (B30-ORACLES-B moves the file to typed documents and Suite::run)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/purchase.rs", HEADER_DEFAULT, 1, "debt: an answer's header read by name; an absent one reads empty (B30-ORACLES-B converts the checks to Evidence)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/purchase.rs", NULL_DEFAULT, 2, NULL_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/purchase.rs", LITERAL_DEFAULT, 5, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/s3tests.rs", LITERAL_DEFAULT, 3, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/sim.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/sim_store.rs", UNWRAP_OR_DEFAULT, 3, "input: the simulation's own setup: a server's key (the key map, the strays of a disk the simulation holds), and a slice from at most its length"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/sim_store.rs", LITERAL_DEFAULT, 21, "input: the simulation's own state: a model lookup (a server with no writes yet, a chunk nobody holds, a try count) and a slice of its own hashes read 0, empty or the neutral value by construction"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/soak.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/soak.rs", WRITTEN_DEFAULT, 1, "input: the disk a soak fault names when the node's disk list could not be read (the failure is printed just before)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/soak.rs", ANY_ERROR, 1, "input: a node may be down right now; the final pass decides whether the object is lost (said in the code)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/store_view.rs", LITERAL_DEFAULT, 6, OTHER_DEBT),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/store_view.rs", WRITTEN_DEFAULT, 1, "input: the words of an error message when the status lists no disk"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/store_view.rs", OK_FLATTEN, 1, "debt: a failed read of the held map reads as not usable (B30-ORACLES-A)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/warp.rs", UNWRAP_OR_DEFAULT, 1, "input: a build directory, an input"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/warp.rs", LITERAL_DEFAULT, 1, OTHER_DEBT),
];

#[test]
fn rf11_no_harness_observation_defaults_to_empty() {
    let needles = defaulting_needles();
    gate::self_test(&needles);
    let files = harness_files();
    let found = unstated_hits(&files, &needles);
    let wrong = gate::judge(&found, DEFAULT_ALLOWS);
    assert!(
        wrong.is_empty(),
        "an observation that defaults (make it an error, or state `// collapse-ok: <why>` at the site, or add a row with why): {} finding(s):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    // a row says what kind of site it counts: judged input, or debt
    for a in DEFAULT_ALLOWS {
        assert!(
            KINDS.iter().any(|k| a.why.starts_with(k)),
            "{}: the reason begins with none of {KINDS:?}: {}",
            a.file,
            a.why
        );
    }
}

fn planted_file(src: &str) -> Code {
    Code {
        rel: format!("{HARNESS}planted.rs"),
        path: Default::default(),
        source: src.into(),
        text: gate::code(src),
    }
}

/// The gate reads tokens of `gate::code`, not a text cut: what follows a test module in the middle
/// of a file is read, what is inside one or in a comment is not (AR6 G4: "code after a mid-file
/// `#[cfg(test)] mod` is never read").
#[test]
fn rf11_the_gate_reads_the_code_after_a_test_module_and_not_a_comment() {
    let src = "fn a() {}\n#[cfg(test)]\nmod t {\n    fn b() { let n = x.unwrap_or(0); }\n}\nfn after(v: &Value) {\n    let n = v[\"k\"].as_u64().unwrap_or(0); // x.unwrap_or(0)\n    // let m = w.unwrap_or(1);\n    let m = w.unwrap_or(1);\n}\n";
    assert_eq!(
        literal_defaults(&gate::code(src)),
        vec![(7, Family::Field), (9, Family::Other)]
    );
    // the other five spellings after a test module too
    let src = "#[cfg(test)]\nmod t {}\nfn after() {\n    let a = f().ok().flatten();\n    match g() {\n        Err(_) => 0,\n        Ok(n) => n,\n    }\n    let c = h().unwrap_or_default();\n}\n";
    let code = gate::code(src);
    assert_eq!(ok_flatten_lines(&code), vec![4]);
    assert_eq!(any_error_lines(&code), vec![6]);
    assert_eq!(unwrap_or_default_lines(&code), vec![9]);
}

/// The three families tell an answer's field and a header from any other read, by what the chain
/// of the call reads; a default that is not a literal is none of them.
#[test]
fn rf11_a_literal_default_is_told_by_what_it_defaults() {
    let src = "fn f() {\n    let a = v[\"id\"].as_str().unwrap_or(\"\");\n    let b = header(&r.1, \"etag\").unwrap_or(\"\");\n    let c = rows.first().map_or(-1, |r| r.i64(\"n\"));\n    let d = v[\"n\"].as_u64().unwrap_or(limit);\n    let e = v[\"n\"].as_u64().unwrap_or(0u64);\n    let g = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);\n    let h = x.unwrap_or(\"?\");\n}\n";
    assert_eq!(
        literal_defaults(&gate::code(src)),
        vec![
            (2, Family::Field),
            (3, Family::Header),
            (4, Family::Other),
            (6, Family::Field),
            (7, Family::Other),
            (8, Family::Other),
        ]
    );
}

/// X-AR3-NE6: a default is also an empty value or `Null`, a literal borrowed or converted to an owned
/// value, and the closure form says what the call says. The body that does not parse reads as `Null`
/// (every field of it then reads as its own default), a missing list as `vec![]`, an empty maximum
/// as `ZERO`; a value that is made, a sentinel and a closure that works are none of them. Only a
/// plain literal is a field, a header or "another read": the gate's first three spellings keep
/// their reach, so no row of their table moved.
#[test]
fn rf11_an_empty_value_null_and_a_closure_are_defaults_too() {
    let src = "fn f() {\n    let a = serde_json::from_slice(&b).unwrap_or(Value::Null);\n    let b = r.json().await.unwrap_or(serde_json::Value::Null);\n    let c = v[\"s\"].as_array().unwrap_or(&vec![]);\n    let d = longest.unwrap_or(Duration::ZERO);\n    let e = x.unwrap_or(String::new());\n    let g = x.unwrap_or_else(|| 0);\n    let h = x.unwrap_or_else(|_| Value::Null);\n    let i = x.unwrap_or_else(|| \"?\".to_string());\n    let j = n.get(k).unwrap_or(&0);\n}\n";
    assert_eq!(
        literal_defaults(&gate::code(src)),
        vec![
            (2, Family::Null),
            (3, Family::Null),
            (4, Family::Empty),
            (5, Family::Empty),
            (6, Family::Empty),
            (7, Family::Written),
            (8, Family::Null),
            (9, Family::Written),
            (10, Family::Written),
        ]
    );
    let src = "fn f() {\n    let a = x.unwrap_or(Value::Bool(true));\n    let b = x.unwrap_or(usize::MAX);\n    let c = x.unwrap_or(limit);\n    let d = x.unwrap_or_else(|e| e.into_inner());\n    let e = x.unwrap_or_else(|| dir.join(\"data\"));\n    let f = x.unwrap_or_else(|| format!(\"{}\", y));\n    let g = x.unwrap_or(Vec::with_capacity(4));\n}\n";
    assert!(literal_defaults(&gate::code(src)).is_empty());
}

/// A site that states its reason is judged and is not debt; above it only a comment of its own
/// counts (a note may take several lines, its marker begins it), so one statement's note does not
/// cover the next statement, and a marker without a reason says nothing.
#[test]
fn rf11_a_site_that_states_its_reason_is_no_debt_and_one_that_does_not_is() {
    let src = "fn f() {\n    // collapse-ok: a port without a hit entry has not been acted on, which 0 says\n    let a = hits.get(p).copied().unwrap_or(0);\n    let b = hits.get(q).copied().unwrap_or(0); // policy: the same\n    let c = hits.get(r).copied().unwrap_or(0);\n    // collapse-ok:\n    let d = hits.get(s).copied().unwrap_or(0);\n    // collapse-ok: a note that takes\n    // two lines\n    let e = hits.get(t).copied().unwrap_or(0);\n}\n";
    let found = unstated_hits(&[planted_file(src)], &defaulting_needles());
    assert_eq!(
        found.iter().map(|h| h.line).collect::<Vec<_>>(),
        vec![5, 7],
        "the unstated one, and the one whose note says nothing: {found:?}"
    );
}

// ---- X-AR3-NE5: a name in the chaos coverage matrix is not coverage ---------------------------

/// The data cells of `planning/chaos-coverage.md`'s matrix: the tables between its `## The matrix`
/// and `## REVIEW27's findings` headings, the first column (the class) left out.
fn matrix_cells(doc: &str) -> Vec<String> {
    let from = doc.find("## The matrix").expect("the matrix heading");
    let to = doc
        .find("## REVIEW27's findings")
        .expect("the heading after the matrix");
    let mut cells = Vec::new();
    for table in doc[from..to].split("\n### ").skip(1) {
        // the header and the separator are the first two rows
        for row in table.lines().filter(|l| l.starts_with('|')).skip(2) {
            cells.extend(
                row.trim()
                    .trim_matches('|')
                    .split('|')
                    .skip(1)
                    .map(|c| c.trim().to_string()),
            );
        }
    }
    cells
}

/// What the matrix says, counted.
#[derive(Debug, PartialEq, Eq)]
struct Coverage {
    cells: usize,
    /// `*n/a*`: the class cannot happen to the component.
    na: usize,
    /// `*see ...*`: covered under another row.
    refs: usize,
    /// A cell that begins `GAP`: no test yet.
    gap: usize,
    /// Every other cell: it names a scenario or a test.
    named: usize,
    /// Named cells that name a scenario with a killer (`Killer::Chaos`).
    killed: usize,
    /// The daggers: scenarios the review found unable to fail.
    daggers: usize,
}

/// A word of a cell: a scenario or test name.
fn words(cell: &str) -> impl Iterator<Item = &str> {
    cell.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .filter(|w| !w.is_empty())
}

fn coverage(doc: &str, killed_by: &BTreeSet<&str>) -> Coverage {
    let mut c = Coverage {
        cells: 0,
        na: 0,
        refs: 0,
        gap: 0,
        named: 0,
        killed: 0,
        daggers: 0,
    };
    for cell in matrix_cells(doc) {
        c.cells += 1;
        c.daggers += cell.matches('†').count();
        if cell.starts_with("*n/a*") {
            c.na += 1;
        } else if cell.starts_with("*see ") {
            c.refs += 1;
        } else if cell.starts_with("GAP") {
            c.gap += 1;
        } else {
            c.named += 1;
            if words(&cell).any(|w| killed_by.contains(w)) {
                c.killed += 1;
            }
        }
    }
    c
}

/// The scenarios with a dagger in the matrix (`disk-latency-tail†`).
fn dagger_names(doc: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for cell in matrix_cells(doc) {
        for (at, _) in cell.match_indices('†') {
            let before = &cell[..at];
            let start = before
                .rfind(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
                .map_or(0, |i| {
                    i + before[i..].chars().next().map_or(1, char::len_utf8)
                });
            out.insert(before[start..].to_string());
        }
    }
    out
}

/// The rows of the table that lists the daggers: the scenario and the finding that makes it unable
/// to fail.
fn dagger_rows(doc: &str) -> Vec<(String, String)> {
    let from = doc
        .find("## What a name proves")
        .expect("the section about names");
    let to = doc[from..].find("\n### ").map_or(doc.len(), |i| from + i);
    doc[from..to]
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|l| {
            let c: Vec<&str> = l
                .trim()
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            (c[0].trim_matches('`').to_string(), c[1].to_string())
        })
        .collect()
}

/// The sentence the doc carries about its own tables.
fn coverage_sentence(c: &Coverage) -> String {
    format!(
        "Counted from the tables: {} cells, {} *n/a*, {} cross-references, {} GAP, {} name a scenario or a test; {} of those have a killer; {} name a scenario the review found unable to fail (†).",
        c.cells, c.na, c.refs, c.gap, c.named, c.killed, c.daggers
    )
}

/// The counting and the readers, on a planted matrix.
#[test]
fn chaos_coverage_readers_count_the_kinds_of_cell_and_find_the_daggers() {
    let doc = "intro †\n\n## The matrix\n\n### One\n\n| class | a | b |\n|---|---|---|\n| c1 | store x†, y | *n/a* |\n| c2 | GAP (nothing) | *see webhooks* |\n| c3 | store z; GAP: part | sec s |\n\n### Two\n\n| class | a |\n|---|---|\n| c4 | store w† |\n\n## REVIEW27's findings\n\n| not | matrix |\n|---|---|\n| x | store q |\n\n## What a name proves\n\n| scenario | finding | what |\n|---|---|---|\n| `x` | C4-9 | cannot see |\n| `w` | C4-8 | cannot see |\n\n### Before\n\n| `late` | row | after |\n";
    let killed: BTreeSet<&str> = ["z"].into();
    assert_eq!(
        coverage(doc, &killed),
        Coverage {
            cells: 7,
            na: 1,
            refs: 1,
            gap: 1,
            named: 4,
            killed: 1,
            daggers: 2
        }
    );
    let names: Vec<String> = dagger_names(doc).into_iter().collect();
    assert_eq!(names, ["w", "x"]);
    assert_eq!(
        dagger_rows(doc),
        [
            ("x".to_string(), "C4-9".to_string()),
            ("w".to_string(), "C4-8".to_string())
        ]
    );
    assert!(coverage_sentence(&coverage(doc, &killed))
        .starts_with("Counted from the tables: 7 cells, 1 *n/a*,"));
}

/// X-AR3-NE5: the matrix of `planning/chaos-coverage.md` counted "cells that name a test" as
/// covered (134, then 143), and four of the scenarios it names cannot fail (C4-1 to C4-4; the
/// verifier's tables and the TESTROUND29 logs show it). A name is not a proof: the doc says how
/// many cells name a scenario or a test and how many of those have a killer (a `Killer::Chaos`
/// row of the mutation registry: none yet), marks the named scenarios that cannot fail, and this
/// test keeps all of it true - the counts are the tables', every dagger is a scenario of the store
/// catalogue whose finding the register still calls open, and a dagger of a fixed finding goes.
#[test]
fn chaos_coverage_counts_are_the_tables_and_a_dagger_is_a_finding_still_open() {
    let doc = std::fs::read_to_string(gate::repo().join("planning/chaos-coverage.md"))
        .expect("planning/chaos-coverage.md");
    let killed: BTreeSet<&str> = MUTANTS
        .iter()
        .flat_map(|m| m.killers.iter())
        .filter_map(|k| match k {
            Killer::Chaos(scenario) => Some(*scenario),
            _ => None,
        })
        .collect();
    let c = coverage(&doc, &killed);
    assert_eq!(c.cells, c.na + c.refs + c.gap + c.named, "{c:?}");
    assert!(c.cells > 250, "the reader found the matrix: {c:?}");
    let sentence = coverage_sentence(&c);
    assert!(
        doc.contains(&sentence),
        "the sentence in \"What a name proves\" is not what the tables say; it reads:\n{sentence}"
    );
    // the daggers: in the matrix and in the table are the same scenarios
    let marked = dagger_names(&doc);
    let rows = dagger_rows(&doc);
    let listed: BTreeSet<String> = rows.iter().map(|r| r.0.clone()).collect();
    assert_eq!(
        marked, listed,
        "a dagger in the matrix and a row of the table"
    );
    assert_eq!(c.daggers, rows.len(), "one dagger for each scenario");
    // the register is not part of every checkout (a copy of the sources alone has no notes/): then
    // only the shape is checked; a register that cannot be read for any other reason fails
    let register_path = gate::repo().join("notes/audits/closeout-2026-11/ISSUES.tsv");
    let register = match std::fs::read_to_string(&register_path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("{}: {e}", register_path.display()),
    };
    for (scenario, finding) in &rows {
        assert!(
            crate::ctl::testing::chaos_v1::find(scenario).is_some(),
            "{scenario} is not in the store catalogue"
        );
        let Some(register) = &register else { continue };
        let status = register
            .lines()
            .map(|l| l.split('\t').collect::<Vec<_>>())
            .find(|c| c.first() == Some(&finding.as_str()))
            .and_then(|c| c.get(10).map(|s| s.to_string()))
            .unwrap_or_else(|| panic!("{finding} is no row of the register"));
        assert!(
            status.starts_with("OPEN") || status.starts_with("PARTIAL"),
            "{scenario}: {finding} is {status}; the finding is fixed, so the dagger goes (matrix and table) and the sentence is recounted"
        );
    }
}

// ---- RF15 gate ar3_3_no_source_text_for_behaviour (O6) -----------------------------------------

/// The needle: a source file included as text.
const SOURCE_TEXT: &str = "include_str! of a .rs file (source text standing for behaviour)";

/// Why a file still reads a source file as text.
const WHY_TEXT: &str = "a test reads a source file as text and judges its words or their order (O6): the owner of the file replaces it with a call of the behaviour, or reads the code through pins::gate";

/// The `include_str!("<path>.rs")` of `src`: the path and its line.
fn included_sources(src: &str) -> Vec<(String, usize)> {
    tokens(src)
        .windows(4)
        .filter_map(|w| match (&w[0].0, &w[1].0, &w[2].0, &w[3].0) {
            (f, bang, open, Tok::Str(path))
                if f.is_ident("include_str")
                    && bang.is_punct('!')
                    && open.is_punct('(')
                    && path.ends_with(".rs") =>
            {
                Some((path.clone(), w[0].1))
            }
            _ => None,
        })
        .collect()
}

/// Whether the file reads source through the lexer: a gate (`pins::gate`, `pins::source`).
fn reads_through_the_lexer(src: &str) -> bool {
    tokens(src).windows(4).any(|w| {
        w[0].0.is_ident("pins")
            && w[1].0.is_punct(':')
            && w[2].0.is_punct(':')
            && (w[3].0.is_ident("gate") || w[3].0.is_ident("source"))
    })
}

/// The files that include a source file as text and are no gate, with their counts. Only goes down.
const SOURCE_TEXT_ALLOWS: &[Allow] = &[
    Allow::exactly(
        "iso/crates/azctl/src/ctl/build.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/fleet.rs",
        SOURCE_TEXT,
        2,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/map_tests.rs",
        SOURCE_TEXT,
        2,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/relkey.rs",
        SOURCE_TEXT,
        2,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/schema_tests.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/chaos_v1.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/testing/s3tests.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/workers_tests.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azinit/src/init/panic.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azinit/src/init/parse.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/raft/mod.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/s3/tests.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/startup.rs",
        SOURCE_TEXT,
        4,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azinit/src/s3d/status.rs",
        SOURCE_TEXT,
        3,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azinit/src/util/logging.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
    Allow::exactly(
        "iso/crates/azlin-proto/src/tests/watcher_rows_tests.rs",
        SOURCE_TEXT,
        1,
        WHY_TEXT,
    ),
];

/// Every `.rs` file under `iso/crates` (test files included: the sites are in them).
fn crate_sources() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, repo: &std::path::Path, out: &mut Vec<(String, String)>) {
        let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        for e in rd {
            let p = e
                .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    walk(&p, repo, out);
                }
            } else if name.ends_with(".rs") {
                let text =
                    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
                let rel = p
                    .strip_prefix(repo)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, text));
            }
        }
    }
    let repo = gate::repo();
    let mut out = Vec::new();
    walk(&repo.join("iso/crates"), &repo, &mut out);
    out
}

/// The reader finds a source included as text, in a comment-free reading, and a file that reads
/// source through the lexer is told from one that does not.
#[test]
fn ar3_3_the_source_text_reader_finds_an_included_rs_file_and_a_lexer_reader() {
    let src = "// include_str!(\"in_a_comment.rs\")\nfn a() {\n    let s = include_str!(\"fleet.rs\");\n    let t = include_str!(\"../data.json\");\n    let u = include_str!(concat!(env!(\"X\"), \"/b.rs\"));\n    let v = include_str!(\n        \"../../x.rs\");\n}\n";
    assert_eq!(
        included_sources(src),
        [("fleet.rs".to_string(), 3), ("../../x.rs".to_string(), 6)]
    );
    assert!(reads_through_the_lexer(
        "use azlin_proto::pins::gate::{self, Gate};\n"
    ));
    assert!(reads_through_the_lexer(
        "use azlin_proto::pins::source::lex;\n"
    ));
    assert!(!reads_through_the_lexer(
        "use azlin_proto::pins;\nfn f() { pins::updating(); }\n"
    ));
}

/// RF15 `ar3_3_no_source_text_for_behaviour` (O6: 24 weak-test notes): a test that includes a
/// source file as text and judges its words or their order stands for behaviour it never ran - a
/// renamed variable or a moved line fails it, a changed behaviour passes it. A gate that reads the
/// code through `pins::gate` is the exception (it is a source gate by design); every other site
/// is a row of a table whose counts only go down, so the sites are replaced by calls, never added.
#[test]
fn ar3_3_no_source_text_for_behaviour() {
    let sources = crate_sources();
    assert!(sources.len() > 400, "the scan read {} files", sources.len());
    let mut found = Vec::new();
    for (rel, text) in &sources {
        if reads_through_the_lexer(text) {
            continue;
        }
        for (path, line) in included_sources(text) {
            found.push(Hit {
                rel: rel.clone(),
                line,
                needle: SOURCE_TEXT.to_string(),
                text: format!("include_str!(\"{path}\")"),
            });
        }
    }
    let wrong = gate::judge(&found, SOURCE_TEXT_ALLOWS);
    assert!(
        wrong.is_empty(),
        "a source file included as text (call the behaviour, or read the code through pins::gate): {} finding(s):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
