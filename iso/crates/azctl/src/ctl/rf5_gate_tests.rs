//! ARCH27 RF5's gate: no control-database write is decided on a read from before it. Each rule
//! names writes that go through one helper only - the helper holds the compare-and-set, the
//! transaction or the guard - and a hit anywhere else in the control plane's code (the token
//! server, azctl, azlin-proto) is a bypass. The bypass count is 0: a new hit fails here until it
//! goes through the helper.
//!
//! The gate is the shared one (`azlin_proto::pins::gate`): every file the control plane's crates
//! compile is read (a file it cannot read fails it), test items and comments left out by the
//! lexer; each needle has its own cases; azctl's chaos harness (`ctl/testing/`), whose writes forge
//! rows on purpose, is an allowance with its reason.

use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};

/// One rule: the needles that mark such a write, and the files (paths from `iso/crates/`) that
/// are its helpers.
struct Rule {
    what: &'static str,
    needles: &'static [&'static str],
    helpers: &'static [&'static str],
}

const RULES: &[Rule] = &[
    Rule {
        what: "a signed bucket row changes only by rowsig's compare-and-set (BucketRow::change), \
               its read-only state only through the holds of its writers (K1-1)",
        needles: &[
            "update buckets set",
            ".set_read_only(",
            ".lock_archived(",
            ".unlock_archived(",
        ],
        helpers: &["azlin-proto/src/rowsig.rs", "azlin-proto/src/control.rs"],
    },
    Rule {
        what: "a provider event's id is noted only by payments' webhook_note (in its effect's \
               transaction) or webhook_applied (an event whose effect wrote nothing) (K2-17)",
        needles: &["into webhook_events("],
        helpers: &["azlin-token/src/payments.rs"],
    },
    Rule {
        what: "a token-master generation is written once, never replaced (K2-9)",
        needles: &["replace into master_generations"],
        helpers: &[],
    },
    Rule {
        what: "a node's token or block key is sealed only while the node is there with its key \
               (upkeep::sealed_to_node, stmts::block_key_sealed) (K2-11)",
        needles: &[
            "into node_tokens(",
            "into export_tokens(",
            "into block_keys(",
        ],
        helpers: &["azlin-token/src/upkeep.rs", "azlin-proto/src/stmts.rs"],
    },
];

/// `text` as the gate reads it, with the line each byte came from: lower case, a string's line
/// continuation (`\` and its line break) taken out, every run of white space one space, none
/// before `(`. So `INSERT INTO webhook_events (` reads `insert into webhook_events(`, also when
/// the code splits it over lines (TESTREVIEW27 rf5_gate_tests.rs:20: a needle was matched as
/// written, and `into webhook_events (` passed `into webhook_events(`).
fn normalized(text: &str) -> (String, Vec<usize>) {
    let mut out = String::new();
    let mut lines = Vec::new();
    let mut line = 1;
    let mut space = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'\n') {
            continue;
        }
        if c.is_whitespace() {
            if c == '\n' {
                line += 1;
            }
            space = true;
            continue;
        }
        if space && !out.is_empty() && c != '(' {
            out.push(' ');
            lines.push(line);
        }
        space = false;
        for l in c.to_lowercase() {
            let before = out.len();
            out.push(l);
            lines.extend(std::iter::repeat(line).take(out.len() - before));
        }
    }
    (out, lines)
}

/// The lines (from 1) of `text` where `needle` is written, as [`normalized`] reads both, once
/// per occurrence.
fn hits(text: &str, needle: &str) -> Vec<usize> {
    let (read, lines) = normalized(text);
    let (needle, _) = normalized(needle);
    read.match_indices(needle.as_str())
        .map(|(at, _)| lines[at])
        .collect()
}

/// The ways code may write a needle: as is, in capitals, with a space before `(`, with two
/// spaces, and split over two lines by a string's continuation (TESTREVIEW27 rf5_gate_tests.rs:20).
fn written(needle: &str) -> Vec<String> {
    [
        needle.to_string(),
        needle.to_uppercase(),
        needle.replace('(', " ("),
        needle.replacen(' ', "  ", 1),
        needle.replacen(' ', " \\\n            ", 1),
    ]
    .iter()
    .map(|v| format!("    let sql = \"{v} x\";"))
    .collect()
}

/// Statements of other kinds, which no needle finds.
const OTHER: [&str; 3] = [
    "    let q = \"select * from webhook_events where event_id = ?\";",
    "    let q = \"update buckets_stats set n = 1\";",
    "    let q = \"select gen from master_generations\";",
];

/// Every rule's needles, each found as [`normalized`] reads the code, with its own cases.
fn needles() -> Vec<Needle> {
    let clean: Vec<String> = OTHER.iter().map(|o| o.to_string()).collect();
    RULES
        .iter()
        .flat_map(|rule| rule.needles.iter())
        .map(|needle| {
            let n = needle.to_string();
            Needle::spanning(needle, move |code| hits(code, &n), &written(needle), &clean)
        })
        .collect()
}

/// Where a rule's write may stand: its helpers, each one used, and the chaos harness.
const ALLOWS: &[Allow] = &[
    Allow::needle(
        "iso/crates/azlin-proto/src/rowsig.rs",
        "update buckets set",
        "rowsig's compare-and-set (BucketRow::change) (K1-1)",
    ),
    Allow::needle(
        "iso/crates/azlin-token/src/payments.rs",
        "into webhook_events(",
        "webhook_note in its effect's transaction, webhook_applied (K2-17)",
    ),
    Allow::needle(
        "iso/crates/azlin-token/src/upkeep.rs",
        "into node_tokens(",
        "upkeep::sealed_to_node (K2-11)",
    ),
    Allow::needle(
        "iso/crates/azlin-token/src/upkeep.rs",
        "into export_tokens(",
        "upkeep::sealed_to_node (K2-11)",
    ),
    Allow::needle(
        "iso/crates/azlin-proto/src/stmts.rs",
        "into block_keys(",
        "stmts::block_key_sealed (K2-11)",
    ),
    Allow::file(
        "iso/crates/azctl/src/ctl/testing/",
        "the chaos harness, whose writes forge rows on purpose",
    ),
];

#[test]
fn rf5_gate_no_control_database_write_bypasses_its_helper() {
    let found = Gate {
        name: "RF5: writes bypass their helper",
        roots: &[
            Root {
                dir: "iso/crates/azlin-token/src",
                min_files: 20,
            },
            Root {
                dir: "iso/crates/azctl/src",
                min_files: 100,
            },
            Root {
                dir: "iso/crates/azlin-proto/src",
                min_files: 50,
            },
        ],
        needles: needles(),
        allows: ALLOWS,
    }
    .run();
    // every allowance names a helper of its needle's rule
    for a in ALLOWS.iter().filter(|a| a.needle.is_some()) {
        let rel = a.file.trim_start_matches("iso/crates/");
        assert!(
            RULES
                .iter()
                .any(|r| r.needles.contains(&a.needle.unwrap_or("")) && r.helpers.contains(&rel)),
            "{}: no helper of {:?}'s rule",
            a.file,
            a.needle
        );
    }
    // a rule with a helper finds the helper's own writes: its needles still match the code
    for rule in RULES.iter().filter(|r| !r.helpers.is_empty()) {
        assert!(
            found
                .iter()
                .any(|h| rule.needles.contains(&h.needle.as_str())
                    && rule
                        .helpers
                        .iter()
                        .any(|f| h.rel == format!("iso/crates/{f}"))),
            "the rule finds its helper's own writes: {}",
            rule.what
        );
    }
}

/// The gate's reading of a file: a test module and a test helper are left out wherever they are,
/// the code before and after them is read.
#[test]
fn rf5_gate_reads_code_and_leaves_out_test_modules() {
    let text = "fn a() {}\n#[cfg(test)]\nfn helper() { update buckets set }\nfn b() { update buckets set }\n#[cfg(test)]\n#[path = \"x_tests.rs\"]\nmod x_tests;\nfn c() {}\n#[cfg(test)]\nmod tests {\n    fn t() { update buckets set }\n}\nfn d() { update buckets set }\n";
    assert_eq!(hits(&gate::code(text), "update buckets set"), vec![4, 13]);
}

/// TESTREVIEW27 (rf5_gate_tests.rs:20, :151, P1): every needle of every rule is found in a line
/// planted for it, written each way code may write it, and a statement of another kind is no hit
/// - each needle's own cases, run by the shared gate's self-test (also in a test module and in a
/// comment, where it must not be found).
#[test]
fn rf5_gate_finds_every_needle_however_it_is_written() {
    let needles = needles();
    assert_eq!(
        needles.len(),
        RULES.iter().map(|r| r.needles.len()).sum::<usize>()
    );
    gate::self_test(&needles);
}
