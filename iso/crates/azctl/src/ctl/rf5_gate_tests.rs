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

/// One rule: the needles that mark such a write, the inserts (`into <table>`) that are such a
/// write when their statement carries `on conflict` (an upsert replaces a row under another
/// name), and the files (paths from `iso/crates/`) that are its helpers.
struct Rule {
    what: &'static str,
    needles: &'static [&'static str],
    upserts: &'static [&'static str],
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
        upserts: &[],
        helpers: &["azlin-proto/src/rowsig.rs", "azlin-proto/src/control.rs"],
    },
    Rule {
        what: "a provider event's id is noted only by payments' webhook_note (in its effect's \
               transaction) or webhook_applied (an event whose effect wrote nothing) (K2-17)",
        // no `(`: `insert into webhook_events values(..)` and `.. select ..` are such writes too
        // (TESTREVIEW27 rf5_gate_tests.rs:35); no prose of the scanned code names the table so
        needles: &["into webhook_events"],
        upserts: &[],
        helpers: &["azlin-token/src/payments.rs"],
    },
    Rule {
        what: "a token-master generation is written once, never replaced (K2-9)",
        // replaced by `insert or replace`, an update, or an upsert of the insert (TESTREVIEW27
        // rf5_gate_tests.rs:35: only the first was a needle)
        needles: &[
            "replace into master_generations",
            "update master_generations",
        ],
        upserts: &["into master_generations"],
        helpers: &[],
    },
    Rule {
        what: "a node's token or block key is sealed only while the node is there with its key \
               (upkeep::sealed_to_node, stmts::block_key_sealed) (K2-11)",
        // with `(`, `values` or `select` after the table: azctl's messages say "sealed into
        // node_tokens" in prose
        needles: &[
            "into node_tokens(",
            "into node_tokens values",
            "into node_tokens select",
            "into export_tokens(",
            "into export_tokens values",
            "into export_tokens select",
            "into block_keys(",
            "into block_keys values",
            "into block_keys select",
        ],
        upserts: &[],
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
            lines.extend(std::iter::repeat_n(line, out.len() - before));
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

/// The lines of `text` where an insert written `into` (`into master_generations`) carries an
/// upsert (`on conflict`) before its string literal ends, as [`normalized`] reads both.
fn upserts(text: &str, into: &str) -> Vec<usize> {
    let (read, lines) = normalized(text);
    let (into, _) = normalized(into);
    let mut found: Vec<usize> = read
        .match_indices(into.as_str())
        .filter(|(at, _)| {
            let rest = &read[*at..];
            let end = rest.find('"').unwrap_or(rest.len());
            rest[..end].contains("on conflict")
        })
        .map(|(at, _)| lines[at])
        .collect();
    found.dedup();
    found
}

/// The lines of `text` that are writes of `rule`: its needles and its upserts.
fn rule_hits(text: &str, rule: &Rule) -> Vec<usize> {
    let mut at: Vec<usize> = rule
        .needles
        .iter()
        .flat_map(|needle| hits(text, needle))
        .chain(rule.upserts.iter().flat_map(|into| upserts(text, into)))
        .collect();
    at.sort_unstable();
    at.dedup();
    at
}

/// The ways code may write an upsert of the insert `into`: in capitals, split over two lines,
/// `do update` or `do nothing`.
fn written_upsert(into: &str) -> Vec<String> {
    [
        format!(
            "insert {into}(gen) values(?) on conflict(gen) do update set pubkey = excluded.pubkey"
        ),
        format!(
            "INSERT {} (gen) VALUES (?) ON CONFLICT DO NOTHING",
            into.to_uppercase()
        ),
        format!("insert {into}(gen) values(?) \\\n            on conflict do nothing"),
    ]
    .iter()
    .map(|v| format!("    let sql = \"{v}\";"))
    .collect()
}

/// Every rule's needles, each found as [`normalized`] reads the code, with its own cases, and
/// its upserts (`upsert into <table>`): the insert is a hit only with `on conflict` in its
/// statement, so the plain insert and `on conflict` in another statement are its clean cases.
fn needles() -> Vec<Needle> {
    let clean: Vec<String> = OTHER.iter().map(|o| o.to_string()).collect();
    let plain = RULES
        .iter()
        .flat_map(|rule| rule.needles.iter())
        .map(|needle| {
            let n = needle.to_string();
            Needle::spanning(needle, move |code| hits(code, &n), &written(needle), &clean)
        });
    let upsert = RULES.iter().flat_map(|rule| rule.upserts.iter()).map(|into| {
        let n = into.to_string();
        let mut apart = clean.clone();
        apart.push(format!("    let q = \"insert {into}(gen) values(?)\";"));
        apart.push(format!(
            "    let q = \"insert {into}(gen) values(?)\"; let r = \"insert into prices(id) values(?) on conflict do nothing\";"
        ));
        Needle::spanning(
            &format!("upsert {into}"),
            move |code| upserts(code, &n),
            &written_upsert(into),
            &apart,
        )
    });
    plain.chain(upsert).collect()
}

/// Where a rule's write may stand: its helpers - each counted, so a second writer inside a
/// helper's file is a bypass too (TESTREVIEW27 rf5_gate_tests.rs:40: a helper was allowed per
/// whole file) - and the chaos harness.
const ALLOWS: &[Allow] = &[
    Allow::exactly(
        "iso/crates/azlin-proto/src/rowsig.rs",
        "update buckets set",
        2,
        "rowsig's compare-and-set (BucketRow::change) and resign_all's re-signature of a row's \
         own version (K1-1)",
    ),
    Allow::exactly(
        "iso/crates/azlin-token/src/payments.rs",
        "into webhook_events",
        2,
        "webhook_note in its effect's transaction, webhook_applied (K2-17)",
    ),
    Allow::exactly(
        "iso/crates/azlin-token/src/upkeep.rs",
        "into node_tokens(",
        1,
        "upkeep::sealed_to_node (K2-11)",
    ),
    Allow::exactly(
        "iso/crates/azlin-token/src/upkeep.rs",
        "into export_tokens(",
        1,
        "upkeep::sealed_to_node (K2-11)",
    ),
    Allow::exactly(
        "iso/crates/azlin-proto/src/stmts.rs",
        "into block_keys(",
        1,
        "stmts::block_key_sealed (K2-11)",
    ),
    Allow::file(
        "iso/crates/azctl/src/ctl/testing/",
        "the chaos harness, whose writes forge rows on purpose",
    ),
];

/// A write whose table is named at run time (`format!("insert into {table}(..")`, `update {t}
/// set`): no rule's needle sees which table it writes (TESTREVIEW27 rf5_gate_tests.rs:40,
/// `prices.rs:1422`), so each one is counted where it stands, with its tables.
const DYNAMIC: &str = "a write to a table named at run time";

/// The lines of `text` with a [`DYNAMIC`] write, as [`normalized`] reads it: `into {` after
/// `insert` or `replace`, and `update {..} set`.
fn dynamic_writes(text: &str) -> Vec<usize> {
    let (read, lines) = normalized(text);
    let mut at: Vec<usize> = read
        .match_indices("into {")
        .filter(|(i, _)| read[..*i].ends_with("insert ") || read[..*i].ends_with("replace "))
        .map(|(i, _)| lines[i])
        .chain(
            read.match_indices("update {")
                .filter(|(i, _)| {
                    let rest = &read[*i + "update {".len()..];
                    rest.find('}')
                        .is_some_and(|end| rest[end + 1..].starts_with(" set "))
                })
                .map(|(i, _)| lines[i]),
        )
        .collect();
    at.sort_unstable();
    at.dedup();
    at
}

fn dynamic_needle() -> Needle {
    let planted: Vec<String> = [
        "    let sql = format!(\"insert into {table}(a) values(?)\");",
        "    let sql = format!(\"INSERT INTO {t} (a) VALUES (?)\");",
        "    let sql = format!(\"insert or replace into {}(a) values(?)\", t);",
        "    let sql = format!(\"update {table} set a = 1\");",
    ]
    .iter()
    .map(|l| l.to_string())
    .collect();
    let clean: Vec<String> = [
        "    say!(\"sealed into {table}; valid until {until}\");",
        "    a.steps.push(format!(\"update {u}\"));",
        "    let s = format!(\"boot {planned} into {}'s rescue system\", n);",
        "    let sql = \"insert into prices(id) values(?)\";",
    ]
    .iter()
    .map(|l| l.to_string())
    .collect();
    Needle::spanning(DYNAMIC, dynamic_writes, &planted, &clean)
}

/// Where a [`DYNAMIC`] write stands, each counted, with the tables it writes.
const DYNAMIC_ALLOWS: &[Allow] = &[
    Allow::exactly(
        "iso/crates/azctl/src/ctl/servers.rs",
        DYNAMIC,
        1,
        "one of the module's two sealed-secret tables, a constant",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/backup.rs",
        DYNAMIC,
        2,
        "a restore drill's or an operator's restore: every table of the export, into a database \
         being rebuilt",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/control.rs",
        DYNAMIC,
        1,
        "the schema step that gives the nodes and sites tables their profile column (target -> profile)",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/prices.rs",
        DYNAMIC,
        1,
        "insert_signed: the signed price ladders and cluster maps, refused on an existing version",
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
        needles: needles().into_iter().chain([dynamic_needle()]).collect(),
        allows: &ALLOWS
            .iter()
            .chain(DYNAMIC_ALLOWS)
            .copied()
            .collect::<Vec<_>>(),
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
/// each needle's own cases, run by the shared gate's self-test (also in a test module and in a
/// comment, where it must not be found).
#[test]
fn rf5_gate_finds_every_needle_however_it_is_written() {
    let needles = needles();
    assert_eq!(
        needles.len(),
        RULES
            .iter()
            .map(|r| r.needles.len() + r.upserts.len())
            .sum::<usize>()
    );
    gate::self_test(&needles);
}

/// TESTREVIEW27 (rf5_gate_tests.rs:35, P1): the forms the needles missed are planted and found -
/// an insert without a column list (`values`, `select`), an update of a generation, an upsert of
/// one - and the writes the helpers make, or a plain insert of a generation, stay apart: the
/// generation's insert without `on conflict`, `on conflict` in another statement.
#[test]
fn rf5_gate_finds_the_forms_a_paren_needle_missed() {
    let rule_of = |what: &str| {
        RULES
            .iter()
            .find(|r| r.what.contains(what))
            .expect("the rule")
    };
    let planted = [
        ("provider event's id", "insert into webhook_events values(?, ?)"),
        ("provider event's id", "insert or ignore into webhook_events select ?, ?"),
        ("provider event's id", "INSERT INTO webhook_events VALUES (?, ?)"),
        ("node's token", "insert into node_tokens select ?, ?, ?, ?"),
        ("node's token", "insert or replace into export_tokens values(?, ?, ?, ?)"),
        ("node's token", "insert into block_keys select ?, ?, ?"),
        ("never replaced", "update master_generations set pubkey = ? where gen = ?"),
        ("never replaced", "insert into master_generations(gen, pubkey) values(?, ?) on conflict(gen) do update set pubkey = excluded.pubkey"),
        ("never replaced", "insert into master_generations(gen, pubkey) values(?, ?) \\\n             ON CONFLICT DO NOTHING"),
    ];
    for (what, sql) in planted {
        let src = format!("fn planted() {{\n    let sql = \"{sql}\";\n}}\n");
        assert_eq!(
            rule_hits(&src, rule_of(what)),
            vec![2],
            "{what}: not found in {src:?}"
        );
    }
    let apart = [
        // the generation's own insert (azctl control.rs) and `on conflict` in another statement
        "let q = \"insert into master_generations(gen, pubkey, vouched_by, vouch, activated_at, created_at) values(?,?,?,?,?,?)\";",
        "let q = \"insert into master_generations(gen) values(?)\"; let r = \"insert into prices(id) values(?) on conflict do nothing\";",
        "let m = format!(\"sealed a fresh token to {} into node_tokens\", n);",
        "let q = \"select gen from master_generations\";",
    ];
    for other in apart {
        for rule in RULES {
            assert!(
                rule_hits(other, rule).is_empty(),
                "{} in {other}",
                rule.what
            );
        }
    }
}
