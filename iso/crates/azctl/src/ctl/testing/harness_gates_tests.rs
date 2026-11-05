//! The gates over the harness's own sources (ARCH28 RF15, class K30): what makes a check able to
//! fail. The harness is test code that ships (`azctl test ...`), so its sources are read as every
//! source gate reads them (`azlin_proto::pins::gate`: comments and test items blanked by the lexer,
//! each needle with its own planted and clean cases, allowances with a count that only falls).
//!
//! - `ar3_3_legacy_passes_only_shrink`: a check that passes on a sentence ([`Suite::run_text`],
//!   [`Suite::add`] with a result that may be `Ok`) is the legacy form. Each file counts its calls;
//!   a new one fails until it is `Suite::run` (with the evidence it looked at), and a count that
//!   went down must be edited down in the commit that migrated the scenario.

use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};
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
