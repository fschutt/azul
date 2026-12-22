//! RF17 step 1 (ARCH28, class K21): the registry of whose clock stamps which column is the same set
//! as the schema's time columns, a node's stamp that another clock judges is a counted debt, and
//! the code that judges does no clock arithmetic of its own (every violation of today an allowance
//! with its finding).

use std::collections::{BTreeMap, BTreeSet};

use crate::pins::gate::{self, Allow, Needle, Root};
use crate::pins::source::{self, Tok};
use crate::stamps::{looks_like_time, schema_tables, Stamper, PAIR_ALLOWS, STAMPS};

/// Every schema file in one text (ARCH29 9.12: the schema is five files since version 5, each table once).
fn control_sql() -> String {
    crate::schema::all().to_string()
}

#[test]
fn the_parser_reads_the_schema_it_is_pinned_to() {
    let sql = control_sql();
    let tables = schema_tables(&sql);
    // every `create table` statement is a table the reader found (counted apart, comments left out)
    let statements = sql
        .lines()
        .map(|l| l.split("--").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase()
        .matches("create table")
        .count();
    assert_eq!(
        tables.len(),
        statements,
        "tables read against `create table` statements"
    );
    assert!(
        tables.len() >= 106,
        "the schema files have at least the 106 tables of version 5"
    );
    let blocks = tables.iter().find(|t| t.name == "blocks").unwrap();
    let names: Vec<&str> = blocks.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "id",
            "name",
            "endpoint",
            "box_pubkey",
            "k",
            "m",
            "backend",
            "created_at",
            "sig"
        ]
    );
    assert_eq!(blocks.columns[7].ty, "integer");
    // a table-level constraint is no column, a comment is no text
    let t = schema_tables(
        "create table if not exists t (a integer, -- a, b integer\n  b text, primary key (a, b));",
    );
    assert_eq!(t.len(), 1);
    assert_eq!(
        t[0].columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    let total: usize = tables.iter().map(|t| t.columns.len()).sum();
    assert!(
        total >= 694,
        "{total} columns: the reader skips columns (694 at the start of round 30)"
    );
}

/// (a) schema against STAMPS, both ways: every integer column whose name is a time has a row, and
/// every row names an integer column that is a time. A new time column is a decision (whose clock)
/// in the commit that adds it.
#[test]
fn every_time_column_of_the_schema_has_a_stamp_and_every_stamp_a_column() {
    let tables = schema_tables(&control_sql());
    let mut schema = BTreeSet::new();
    let mut columns = BTreeMap::new();
    for t in &tables {
        for c in &t.columns {
            columns.insert(format!("{}.{}", t.name, c.name), c.ty.clone());
            if c.ty == "integer" && looks_like_time(&c.name) {
                schema.insert(format!("{}.{}", t.name, c.name));
            }
        }
    }
    let mut rows = BTreeSet::new();
    for s in STAMPS {
        let key = format!("{}.{}", s.table, s.column);
        assert!(rows.insert(key.clone()), "{key}: two rows");
        assert_eq!(
            columns.get(&key).map(String::as_str),
            Some("integer"),
            "{key}: STAMPS names a column the schema does not have as an integer"
        );
        assert!(looks_like_time(s.column), "{key}: not named like a time");
    }
    let unclassified: Vec<&String> = schema.difference(&rows).collect();
    let stale: Vec<&String> = rows.difference(&schema).collect();
    assert!(
        unclassified.is_empty() && stale.is_empty(),
        "time columns of control.sql without a STAMPS row: {unclassified:?}; rows without a column: {stale:?}"
    );
    assert!(rows.len() >= 150, "{} rows", rows.len());
}

/// The rows say something consistent: the database's own stamp is read on the database's clock;
/// a twin is the database's stamp of the same row; only a node's stamp has one; a calendar day is
/// judged to the day by whoever reads it.
#[test]
fn the_rows_are_consistent() {
    for s in STAMPS {
        let key = format!("{}.{}", s.table, s.column);
        assert!(
            !s.judged_on.contains(&s.by),
            "{key}: judged on its own clock is the empty list"
        );
        if s.by == Stamper::Db {
            assert!(
                s.judged_on.is_empty(),
                "{key}: the database's clock is everyone's"
            );
        }
        if s.by == Stamper::Calendar {
            assert!(
                s.judged_on.is_empty(),
                "{key}: a day start is no clock reading"
            );
        }
        if let Some(twin) = s.twin {
            assert_eq!(
                s.by,
                Stamper::Node,
                "{key}: only a node's stamp has a receipt"
            );
            let t = STAMPS
                .iter()
                .find(|t| t.table == s.table && t.column == twin)
                .unwrap_or_else(|| panic!("{key}: twin {twin} is no row"));
            assert_eq!(
                t.by,
                Stamper::Db,
                "{key}: twin {twin} must be the database's"
            );
        }
        let mut seen = BTreeSet::new();
        for j in s.judged_on {
            assert!(seen.insert(*j), "{key}: {j:?} twice");
        }
    }
}

/// (b) The pair rule: a node's stamp that another clock judges needs its twin. Today's debts are
/// `PAIR_ALLOWS`, exactly (a paid one leaves the list, a new one fails), each with its finding.
#[test]
fn a_node_stamp_judged_on_another_clock_has_a_twin_or_a_named_finding() {
    let debts: BTreeSet<String> = STAMPS
        .iter()
        .filter(|s| s.by == Stamper::Node && !s.judged_on.is_empty() && s.twin.is_none())
        .map(|s| format!("{}.{}", s.table, s.column))
        .collect();
    let allowed: BTreeSet<String> = PAIR_ALLOWS.iter().map(|(k, _)| k.to_string()).collect();
    assert_eq!(allowed.len(), PAIR_ALLOWS.len(), "a column twice");
    let new: Vec<&String> = debts.difference(&allowed).collect();
    let paid: Vec<&String> = allowed.difference(&debts).collect();
    assert!(
        new.is_empty(),
        "node stamps judged on another clock with no receipt and no allowance (add a received_at twin, or the finding that ends it): {new:?}"
    );
    assert!(
        paid.is_empty(),
        "allowances for pairs that are paid or gone: take them out of PAIR_ALLOWS: {paid:?}"
    );
    for (key, finding) in PAIR_ALLOWS {
        assert!(
            !finding.is_empty() && finding.contains(|c: char| c.is_ascii_digit()),
            "{key}: {finding}"
        );
    }
    assert!(
        PAIR_ALLOWS.len() <= 3,
        "PAIR_ALLOWS only shrinks (11 at the start of round 30, 3 after the receipts of the schema batch: only node_status's stamps are left)"
    );
}

/// The tokens of a file's code (comments and test items blanked) with their line numbers.
fn tokens(code: &str) -> Vec<(Tok, usize)> {
    let (spans, _) = source::lex_spans(code);
    spans
        .into_iter()
        .map(|(t, r)| {
            let line = code
                .get(..r.start)
                .unwrap_or_default()
                .matches('\n')
                .count()
                + 1;
            (t, line)
        })
        .collect()
}

/// A bare `UnixSecs` in a type position: no clock named, so the default `AnyClock` mixes with
/// itself. `UnixSecs<C>`, `UnixSecs::<C>::new`, `UnixSecs::new(..)` (an expression: its clock comes
/// from where it goes) and a `use` line are not.
fn bare_unix_secs(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    let mut in_use = false;
    for (i, (tok, line)) in t.iter().enumerate() {
        match tok {
            Tok::Ident(w) if w == "use" => in_use = true,
            Tok::Punct(';') => in_use = false,
            Tok::Ident(w) if w == "UnixSecs" && !in_use => {
                let next = t.get(i + 1).map(|(n, _)| n);
                if !matches!(next, Some(Tok::Punct('<') | Tok::Punct(':'))) {
                    out.push(*line);
                }
            }
            _ => {}
        }
    }
    out
}

/// `now - x`: arithmetic between a clock reading and a field. The comparators `lasted` and `within`
/// are the only code that compares a stamp with `now`.
fn now_minus(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for w in t.windows(3) {
        if w[0].0.is_ident("now")
            && w[1].0.is_punct('-')
            && !matches!(w[2].0, Tok::Punct('>') | Tok::Punct('='))
        {
            out.push(w[0].1);
        }
    }
    out
}

fn clock_needles() -> Vec<Needle> {
    vec![
        Needle::text(
            "unix_now",
            &["let now = unix_now();"],
            &["let now = shown_now();"],
        ),
        Needle::text(
            "SystemTime",
            &["let t = std::time::SystemTime::now();"],
            &["let t = Duration::ZERO;"],
        ),
        Needle::text(
            "Instant::now",
            &["let t = std::time::Instant::now();"],
            &["let t = instant_of(now);"],
        ),
        Needle::text(
            "AnyClock",
            &["let c: UnixSecs<AnyClock> = x;"],
            &["let c: UnixSecs<NodeClock> = x;"],
        ),
        Needle::spanning(
            "a bare UnixSecs",
            bare_unix_secs,
            &["let a: UnixSecs = x;".to_string()],
            &[
                "let a: UnixSecs<NodeClock> = x;\nlet b = UnixSecs::<NodeClock>::new(1);\nlet c = UnixSecs::new(2);".to_string(),
            ],
        ),
        Needle::spanning(
            "now - x",
            now_minus,
            &["let since = now - 3600;".to_string()],
            &["let a = shown_now - 1;\nlet b = now;\nlet c = now.saturating_sub(1);\nfn f() -> i64 { now }".to_string()],
        ),
    ]
}

/// (c) The code that judges node facts does no clock arithmetic of its own: no wall-clock reading,
/// no unnamed clock, no `now - x`. Each violation of today is an allowance with the finding it
/// belongs to (RF17 steps 3 and 4 move them to spans and receipts); the counts only go down.
#[test]
fn the_judging_code_reads_no_clock_and_names_the_one_it_compares() {
    const ROOTS: [Root; 1] = [Root {
        dir: "iso/crates/azlin-proto/src",
        min_files: 60,
    }];
    let allows = [
        Allow::exactly("iso/crates/azlin-proto/src/alerts.rs", "a bare UnixSecs", 3, "X-AR2-C3: NodeFacts::joining, heartbeat_age and clock_off take the Worker's now without naming its clock"),
        Allow::exactly("iso/crates/azlin-proto/src/alerts.rs", "now - x", 1, "the daily report's due time is the Worker's own day start (one clock)"),
        Allow::exactly("iso/crates/azlin-proto/src/pghealth.rs", "a bare UnixSecs", 1, "P2-13: the survey's stamp against the operator's now"),
        Allow::exactly("iso/crates/azlin-proto/src/watcher.rs", "now - x", 10, "the window bounds of the watcher's SQL are the Worker's now minus a window, read against the database's own stamps (a node's report by its receipt, block_stats.at) or the Worker's and the operator's (pages, mutes, the token server's events); a node's clock is in none of them but in a row from before the receipts (REVIEW28 B2-7)"),
    ];
    // the files the rule covers; the gate reads the whole crate and the allowances are the debt,
    // so a clock reading in a file this rule does not name is still a finding
    let files = gate::files(&ROOTS);
    let covered = [
        "alerts.rs",
        "paging.rs",
        "pghealth.rs",
        "watcher.rs",
        "lease.rs",
    ];
    let found = gate::hits(
        &files
            .iter()
            .filter(|f| {
                covered
                    .iter()
                    .any(|c| f.rel.ends_with(&format!("azlin-proto/src/{c}")))
            })
            .cloned()
            .collect::<Vec<_>>(),
        &clock_needles(),
    );
    let wrong = gate::judge(&found, &allows);
    gate::self_test(&clock_needles());
    assert!(
        wrong.is_empty(),
        "the judging code of azlin-proto ({covered:?}) does clock arithmetic of its own:\n{}",
        wrong.join("\n")
    );
}
