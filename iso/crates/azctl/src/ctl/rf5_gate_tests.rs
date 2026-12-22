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

use std::collections::BTreeSet;

use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};
use azlin_proto::pins::source::Tok;

use crate::ctl::testing::harness_gates_tests::tokens;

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
        what: "a drive's entitlement (tier, quota, status, period_until) is written only through \
               rowsig's DriveRow::step and drive_insert, which MAC it and compare-and-set the \
               version read (WO-1)",
        // the columns the MAC covers, however the statement names them first; `set version = 1`
        // (the adoption of a row from before the MACs) and the other MACs of the row are not
        needles: &[
            "update drives set tier",
            "update drives set status",
            "update drives set period_until",
            "update drives set quota_bytes",
            "into drives(",
            "into drives values",
            "into drives select",
        ],
        upserts: &["into drives"],
        helpers: &["azlin-proto/src/private/rows.rs"],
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
        "iso/crates/azlin-proto/src/private/rows.rs",
        "update drives set tier",
        1,
        "DriveRow::step: the one update of a drive's entitlement, MAC'd and a compare-and-set on the version (WO-1)",
    ),
    Allow::exactly(
        "iso/crates/azlin-proto/src/private/rows.rs",
        "into drives(",
        1,
        "drive_insert: a new drive row, MAC'd at version 1 (WO-1)",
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

/// Whether the string literal that `from` starts in (to the next `"`, as [`upserts`] reads one) is
/// a statement that writes rows: ` values(` or ` select ` after the table. The verb itself may be
/// a variable there - `format!("{verb} into {}({}) values({marks})", ..)` is the disaster
/// restore's write of every table, `insert or ignore` for the audit trail and `insert or replace`
/// for the rest - so no `insert ` stands before `into`; a literal that only says `into {}` in
/// prose (`boot {planned} into {}'s rescue system`) carries neither (X-DELTA-TESTFIX-1).
fn carries_rows(from: &str) -> bool {
    let end = from.find('"').unwrap_or(from.len());
    let literal = &from[..end];
    literal.contains(" values(") || literal.contains(" select ")
}

/// The lines of `text` with a [`DYNAMIC`] write, as [`normalized`] reads it: `into {` after
/// `insert` or `replace`, `into {` in a literal that also holds ` values(` or ` select ` (the
/// verb is a variable: [`carries_rows`]), and `update {..} set`.
fn dynamic_writes(text: &str) -> Vec<usize> {
    let (read, lines) = normalized(text);
    let mut at: Vec<usize> = read
        .match_indices("into {")
        .filter(|(i, _)| {
            read[..*i].ends_with("insert ")
                || read[..*i].ends_with("replace ")
                || carries_rows(&read[*i..])
        })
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
        // the verb is a variable (X-DELTA-TESTFIX-1: the disaster restore's `{verb} into {}`)
        "    let sql = format!(\"{verb} into {}(a) values(?)\", t);",
        "    let sql = format!(\"{verb} INTO {} (a) VALUES (?)\", t);",
        "    let sql = format!(\"{verb} into {} select * from {}\", t, from);",
        "    let sql = format!(\"{verb} into {}(a) \\\n            values(?)\", t);",
    ]
    .iter()
    .map(|l| l.to_string())
    .collect();
    let clean: Vec<String> = [
        "    say!(\"sealed into {table}; valid until {until}\");",
        "    a.steps.push(format!(\"update {u}\"));",
        "    let s = format!(\"boot {planned} into {}'s rescue system\", n);",
        "    let sql = \"insert into prices(id) values(?)\";",
        // `into {` and ` values(` in two literals: the second is not the first's statement
        "    let s = format!(\"{n} rows put into {}\", t); let q = \" values(?)\";",
        "    let s = format!(\"{n} rows went into {} and into {}\", a, b);",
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
    // two sites, one reason each (X-DELTA-TESTFIX-1: the count was lowered to 1 to fit a scanner
    // that could not see the second)
    Allow::exactly(
        "iso/crates/azctl/src/ctl/backup.rs",
        DYNAMIC,
        2,
        "(1) load_sqlite: a restore drill's load of an export into a scratch SQLite connection \
         it was handed - no control database; (2) restore_into_with: the disaster restore writes \
         EVERY table of the export - the money and the token tables too - `insert or replace` \
         (`insert or ignore` for the append-only audit table) into the LIVE control database, \
         outside rowsig's helpers by design, behind the empty-target check (or --force), the \
         restore lease and a checkpoint before every page",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/control.rs",
        DYNAMIC,
        1,
        "the schema step that gives the nodes and sites tables their profile column (target -> profile)",
    ),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/box_keys.rs",
        DYNAMIC,
        1,
        "reseal: one of the three columns sealed to the operator's own keys (the constant SEALED), held to the text that was read",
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

/// X-DELTA-TESTFIX-1: the disaster restore (backup.rs `restore_into_with`) writes EVERY table of an
/// export - the money and the token tables too - into the live control database with a verb that
/// is a variable, `{verb} into {}(..) values(..)`. The gate's allowance for the file was lowered
/// from 2 to 1 to fit a scanner that could not see it, and the gate was blind to the one writer it
/// should watch most closely (and to any new `{x} into {table}` writer). The scanner sees it, the
/// real file holds both of its sites, and prose that says `into {}` stays clean.
#[test]
fn x_delta_testfix_1_the_gate_sees_a_write_whose_verb_is_a_variable() {
    // the restore's statement as the code writes it (over lines), and the drill's beside it
    let src = "fn restore() {\n    let sql = format!(\n        \"{verb} into {}({}) values({marks})\",\n        quote_ident(&t.name),\n    );\n}\nfn load() {\n    let sql = format!(\"insert into {}({}) values({marks})\", a, b);\n}\n";
    assert_eq!(dynamic_writes(&gate::code(src)), vec![3, 8]);
    // a select, in capitals, and a continuation inside the literal
    for sql in [
        "{verb} into {} select * from {}",
        "{verb} INTO {} (a) VALUES (?)",
        "{verb} into {}(a) \\\n            values(?)",
    ] {
        let src = format!("fn w() {{\n    let q = format!(\"{sql}\", t);\n}}\n");
        assert_eq!(
            dynamic_writes(&gate::code(&src)),
            vec![2],
            "not found: {sql:?}"
        );
    }
    // prose that says `into {}` is no write, and neither is a literal whose rows are another's
    for prose in [
        "let s = format!(\"boot {planned} into {}'s rescue system\", n);",
        "let s = format!(\"{n} rows put into {}\", t); let q = \" values(?)\";",
        "let s = format!(\"{n} rows went into {} and into {}\", a, b);",
    ] {
        let src = format!("fn w() {{\n    {prose}\n}}\n");
        assert!(
            dynamic_writes(&gate::code(&src)).is_empty(),
            "found in {prose:?}"
        );
    }
    // the real file holds both sites: the drill's load into a scratch connection, and the restore
    let path = gate::repo().join("iso/crates/azctl/src/ctl/backup.rs");
    let source =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let found = dynamic_writes(&gate::code(&source));
    let texts: Vec<&str> = found
        .iter()
        .map(|n| source.lines().nth(n - 1).unwrap_or("").trim())
        .collect();
    assert_eq!(
        texts.len(),
        2,
        "backup.rs holds two dynamic writes: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("{verb} into {}")),
        "the disaster restore's `{{verb}} into {{}}` is one of them: {texts:?}"
    );
}

// ---- RF23 gate G1 (ARCH28-AR1-2): execute_many is a counted list of independent statements -----

/// `Client::execute_many` runs "each independently (no transaction)": a Hrana pipeline goes on after
/// a failed statement, so the statements before the failed one stay written. It reads like a batch,
/// and about 25 of its callers need a transaction (the marker with its effect, a pair of rows, a
/// state with its log line). The gate counts every call per file, each count with the group its
/// sites belong to - safe (a batch of one, an ensure-table statement and one, an idempotent pass in
/// chunks, reads, a heartbeat's rows), independent on purpose, or convert (to one `Tx`: the lane
/// of its RF23 conversion) - so a new call fails until its count and its reason are written, and a
/// conversion lowers its file's count in its own commit.
const EXECUTE_MANY: &str = "execute_many(";

/// A write whose failure is thrown away: `let _ = <expr that calls .execute / .execute_many /
/// .transaction / .commit>;`. Outside the harness there is none to add (C6-5's undo is the last).
const DROPPED: &str =
    "a write whose failure is thrown away (let _ = ..execute, execute_many, transaction, commit)";

/// The lines of the statements `let _ = <expr>;` whose expression calls `.execute(`,
/// `.execute_many(`, `.transaction(` or `.commit(`.
fn dropped_writes(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for i in 0..t.len().saturating_sub(2) {
        if !(t[i].0.is_ident("let") && t[i + 1].0.is_ident("_") && t[i + 2].0.is_punct('=')) {
            continue;
        }
        let mut depth = 0i32;
        for j in i + 3..t.len() {
            match &t[j].0 {
                Tok::Punct('(' | '[' | '{') => depth += 1,
                Tok::Punct(')' | ']' | '}') => {
                    depth -= 1;
                    if depth < 0 {
                        break;
                    }
                }
                Tok::Punct(';') if depth == 0 => break,
                Tok::Punct('.') => {
                    let call = t.get(j + 1).and_then(|x| x.0.ident());
                    let open = t.get(j + 2).is_some_and(|x| x.0.is_punct('('));
                    if open
                        && matches!(
                            call,
                            Some("execute" | "execute_many" | "transaction" | "commit")
                        )
                    {
                        out.push(t[i].1);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn g1_needles() -> Vec<Needle> {
    vec![
        Needle::text(
            EXECUTE_MANY,
            &["    let rows = db.execute_many(&stmts).await?;"],
            &[
                "    db.transaction(&stmts).await?;",
                "    let n = execute_many_count;",
            ],
        ),
        Needle::spanning(
            DROPPED,
            dropped_writes,
            &[
                "    let _ = ctl.client.execute(undo, args![id]).await;".to_string(),
                "    let _ = ctl\n        .client\n        .execute_many(&stmts)\n        .await;"
                    .to_string(),
                "    let _ = client.transaction(&stmts).await;".to_string(),
            ],
            &[
                "    let _ = std::fs::remove_file(path);".to_string(),
                "    let r = ctl.client.execute(sql, args![]).await;".to_string(),
                "    ctl.client.execute(sql, args![]).await?;".to_string(),
            ],
        ),
    ]
}

/// The backend: the token server, azctl, azlin-proto and the node.
const G1_ROOTS: [Root; 4] = [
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
    Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    },
];

/// Where `execute_many(` stands and where a write's result is dropped, per file, measured with the
/// gate's own needles (2026-11-05, after the one-Tx conversions of cash reject, the pool slot and
/// the refund's undo; 74 after the token-reuse revocation became one Tx, X-COORD-5). Round 30
/// B30-OPS-B then made the archive's export and verify, the incident revoke, the image upload and
/// the test image's publication one Tx each (and the archive's three single log lines `execute`):
/// 61 calls in 27 files, and 7 dropped results in 4. Each `why` begins with its group (safe,
/// independent on purpose, convert); a conversion edits its file's count down in its own commit.
const G1_ALLOWS: &[Allow] = &[
    Allow::exactly("iso/crates/azctl/src/ctl/alerts.rs", EXECUTE_MANY, 5, "safe: a batch of one statement (silence insert, silence expire, the test page); independent on purpose: a mute is its delete and its insert, and a lost insert un-mutes, which pages (fails safe)"),
    Allow::exactly("iso/crates/azctl/src/ctl/audit.rs", EXECUTE_MANY, 1, "safe: three reads in one pipeline"),
    Allow::exactly("iso/crates/azctl/src/ctl/control.rs", EXECUTE_MANY, 7, "safe: a batch of one (record_version, a new access key's row) and idempotent passes whose re-run finishes them (the target-column copy, sealing, signing and re-signing in chunks of 100)"),
    Allow::exactly("iso/crates/azctl/src/ctl/dbsetup.rs", EXECUTE_MANY, 1, "safe: a batch of one statement (the schema's version of a database, an idempotent upsert)"),
    Allow::exactly("iso/crates/azctl/src/ctl/drives.rs", EXECUTE_MANY, 1, "safe: a batch of one statement (the delete-objects log line)"),
    Allow::exactly("iso/crates/azctl/src/ctl/payments.rs", EXECUTE_MANY, 1, "safe: the ensure-table statement and the refund request's insert or ignore (the intent, kept on an unknown outcome)"),
    Allow::exactly("iso/crates/azctl/src/ctl/prices.rs", EXECUTE_MANY, 2, "safe: the ensure-table statement and one insert (the draft; the signed row, refused on an existing version)"),
    Allow::exactly("iso/crates/azctl/src/ctl/profiles.rs", EXECUTE_MANY, 1, "safe: a batch of one statement"),
    Allow::exactly("iso/crates/azctl/src/ctl/schema.rs", EXECUTE_MANY, 1, "safe: `create table if not exists` in chunks of 40 (idempotent)"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", EXECUTE_MANY, 1, "safe: the harness forges one signed row"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/image_store.rs", EXECUTE_MANY, 1, "safe: the harness stores one chunk at a time"),
    Allow::exactly("iso/crates/azinit/src/init/logship.rs", EXECUTE_MANY, 2, "independent on purpose: the shipped log rows and the retention deletes (each row stands alone; the cursor moves only when the batch went through)"),
    Allow::exactly("iso/crates/azinit/src/s3d/coldexport.rs", EXECUTE_MANY, 2, "convert: the cold bundle's row and its uploaded mark (257): one Tx (coldexport); safe: a batch of one (477)"),
    Allow::exactly("iso/crates/azinit/src/s3d/control.rs", EXECUTE_MANY, 1, "safe: the poll's reads in one pipeline"),
    Allow::exactly("iso/crates/azinit/src/s3d/disklife.rs", EXECUTE_MANY, 2, "independent on purpose: the disk rows of one round (each stands alone, the next round repeats them); safe: a batch of one (the burn-in record)"),
    Allow::exactly("iso/crates/azinit/src/s3d/status.rs", EXECUTE_MANY, 3, "independent on purpose: one signal statement of the heartbeat (a request of its own: a column an older database lacks fails it alone), the report's rows (each stands alone, the next beat repeats them and a failed report goes back whole) and the queued events (each row once, insert or ignore)"),
    Allow::exactly("iso/crates/azlin-proto/src/ct.rs", EXECUTE_MANY, 1, "safe: idempotent upserts in chunks of 40"),
    Allow::exactly("iso/crates/azlin-proto/src/hrana.rs", EXECUTE_MANY, 4, "safe: the definition itself, query's batch of one, and apply_schema's `create table if not exists` and idempotent statements in chunks of 40"),
    Allow::exactly("iso/crates/azlin-proto/src/private/rows.rs", EXECUTE_MANY, 2, "safe: the re-signature passes in chunks of 100 (the revoked families' MACs and the token rows': idempotent, a re-run finishes them)"),
    Allow::exactly("iso/crates/azlin-proto/src/rowsig.rs", EXECUTE_MANY, 3, "safe: a batch of one (config_stmt) and the re-signature passes in chunks of 100 (idempotent, a re-run finishes them)"),
    Allow::exactly("iso/crates/azlin-proto/src/watcher.rs", EXECUTE_MANY, 4, "independent on purpose: the watcher's bookkeeping batches (marks, page updates: a failing batch costs the marks, not the notices); safe: a batch of one (open_stmt)"),
    Allow::exactly("iso/crates/azlin-token/src/drives.rs", EXECUTE_MANY, 1, "independent on purpose: plan_family's family and member upserts (idempotent); the token-reuse revocation is one Tx with its MAC and its log line since X-COORD-5, no longer a list of independent statements"),
    Allow::exactly("iso/crates/azlin-token/src/drives/entitlement.rs", EXECUTE_MANY, 1, "safe: two independent reads in ONE request to the control database (A3 and A5: the bucket's block and the rollout's knob)"),
    Allow::exactly("iso/crates/azlin-token/src/lib.rs", EXECUTE_MANY, 3, "independent on purpose: the tick's own rows - the events of its problems, the retention sweeps ('each on its own: a table an older database lacks fails alone') and service_status; a failure is logged or paged and the next tick repeats them"),
    Allow::exactly("iso/crates/azlin-token/src/money_seal.rs", EXECUTE_MANY, 1, "independent on purpose: a new seal for each row, which holds only while the seal is the one that was read; a cut leaves the rest under the old master and the next run goes on"),
    Allow::exactly("iso/crates/azlin-token/src/payments.rs", EXECUTE_MANY, 3, "safe: an ensure-table statement and one statement (signup_handoff's schema step, webhook_seen's read, webhook_applied's insert or ignore)"),
    Allow::exactly("iso/crates/azlin-token/src/providers/routes.rs", EXECUTE_MANY, 1, "independent on purpose: the provider_objects links of a checkout (each an insert or ignore)"),
    Allow::exactly("iso/crates/azlin-token/src/renew.rs", EXECUTE_MANY, 3, "safe: the ACME tables' reads, and two batches of one statement"),
    Allow::exactly("iso/crates/azlin-token/src/tax.rs", EXECUTE_MANY, 1, "independent on purpose: tax::record_checkout (its evidence insert is or ignore, the checkout update follows)"),
    Allow::exactly("iso/crates/azlin-token/src/tiers.rs", EXECUTE_MANY, 2, "independent on purpose: the tick's counters (capacity refusals, capacity_status): each row stands alone and the next tick repeats it"),
    Allow::exactly("iso/crates/azlin-token/src/upkeep.rs", EXECUTE_MANY, 2, "independent on purpose: seal_epochs (each epoch row is its own, a re-run adds the missing ones); safe: the export_tokens ensure-table and the idempotent pass after it"),
    Allow::exactly("iso/crates/azctl/src/ctl/providers/adapters/suite.rs", DROPPED, 3, "the provider adapters' suite deletes its fixture rows best-effort"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/chaos.rs", DROPPED, 1, "the harness cleans up after itself best-effort"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/cli.rs", DROPPED, 2, "the harness cleans up after itself best-effort"),
    Allow::exactly("iso/crates/azctl/src/ctl/testing/image_store.rs", DROPPED, 1, "the harness cleans up after itself best-effort"),
];

/// The groups an allowance's reason names (AR1 1.10).
const G1_GROUPS: [&str; 3] = ["safe", "independent on purpose", "convert"];

#[test]
fn ar1_gate_execute_many_is_a_counted_list_of_independent_statements() {
    Gate {
        name: "RF23 G1: execute_many",
        roots: &G1_ROOTS,
        needles: g1_needles(),
        allows: G1_ALLOWS,
    }
    .run();
    // an allowance without its group is a count with no reason: a call site nobody judged
    for a in G1_ALLOWS.iter().filter(|a| a.needle == Some(EXECUTE_MANY)) {
        assert!(
            G1_GROUPS.iter().any(|g| a.why.contains(g)),
            "{}: the reason names none of {G1_GROUPS:?}: {}",
            a.file,
            a.why
        );
    }
}

/// The second needle reads a statement, not a line: `let _ =` over a write, also when the call is
/// split over lines, and not a `let _ =` over something else or a write whose result is used.
#[test]
fn ar1_gate_the_dropped_write_needle_finds_a_let_underscore_over_a_write() {
    let src = "fn a() {\n    let _ = ctl.client.execute(undo, args![x]).await;\n    let _ = std::fs::remove_file(p);\n    let r = ctl.client.execute(sql, args![]).await;\n    let _ = ctl\n        .client\n        .execute_many(&stmts)\n        .await;\n}\n#[cfg(test)]\nmod t {\n    fn b() { let _ = c.execute(s, v); }\n}\n";
    assert_eq!(dropped_writes(&gate::code(src)), vec![2, 5]);
}

// ---- RF16 / AR1-8 gate G7: every listed operation has a cut test -------------------------------

/// The operations whose cut matrix exists: each is the first argument of an `every_cut(` call in a
/// test of azlin-token (`tests/cuts.rs`) or azctl (`ctl/testing/cuts.rs`). The matrix runs an
/// operation once clean to count its requests, then once per request and per way a request can be
/// cut (the database fails it, its answer is lost, it never arrives), asks it again, and asserts
/// that what must hold held after the cut and after the redo. A test that was renamed or deleted
/// fails here; a new one is written in this list (`toy_*` are the helpers' own proofs).
const CUT_COVERED: &[&str] = &[
    "approve_noted",
    "cash_reject",
    "create_drive",
    "credits_auto",
    "credits_hold",
    "credits_refund",
    "credits_refund_failed",
    "credits_settle",
    "credits_start",
    "credits_storage_day",
    "credits_taken_back",
    "credits_topup",
    "credits_topup_paid",
    "finance_filed_insert",
    "finance_filed_payment_day",
    "finance_invoice_add",
    "finance_submit",
    "finance_yearend_post",
    "finish_lockdown",
    "image_upload",
    "incident_revoke",
    "lockdown_cancel",
    "node_config_set_many",
    "payments_refund_ask",
    "pool_retire",
    "redeem_voucher",
    "share_accept",
    "share_create",
    "share_end",
];

/// The operations of several requests that are known to need a cut matrix and have none yet, with
/// where it is asked for: AR1-8's first tests, and the `convert` rows of the `execute_many` gate
/// (one `Tx` for a marker and its effect is proved by cutting between them). It only shrinks: the
/// commit that writes the test moves the name to [`CUT_COVERED`].
const CUT_DUE: &[(&str, &str)] = &[
    ("archive_export", "RF23: the export's state update with its log line is one Tx (archive.rs, a `convert` row)"),
    ("archive_verify", "RF23: the verify's state update with its log line is one Tx (archive.rs, a `convert` row)"),
    ("bucket_move", "AR1-8: a bucket move with a lost lease deletes nothing on the destination"),
    ("coldexport_bundle", "RF23: the cold bundle's row and its uploaded mark are one Tx (coldexport.rs; the node's cut is a closure that answers MaybeApplied at call i)"),
    ("compaction_batch", "AR1-8: one compaction batch is one Tx (compaction.rs; a closure cut)"),
    ("lb_sync", "AR1-8: the redo of a cut `lb sync` creates the load balancer"),
    ("release_activate", "RF23: release.rs uploads the rows, then verifies and activates the image: one Tx with the upload (a `convert` row)"),
    ("rotate_resume", "AR1-8: every row verifies under the new generation after the redo of a cut rotation"),
];

/// The first argument of each `every_cut("<name>", ..)` call in `src` (the definition and a `use`
/// have none).
fn cut_names(src: &str) -> Vec<String> {
    use azlin_proto::pins::source::lex;
    lex(src)
        .windows(3)
        .filter_map(|w| match (&w[0], &w[1], &w[2]) {
            (f, p, Tok::Str(name)) if f.is_ident("every_cut") && p.is_punct('(') => {
                Some(name.clone())
            }
            _ => None,
        })
        .collect()
}

/// Every cut matrix the repository's tests run: the operation, and the files that run it.
fn cut_calls() -> std::collections::BTreeMap<String, Vec<String>> {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        for e in rd {
            let p = e
                .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let repo = gate::repo();
    let mut files = Vec::new();
    for krate in ["azlin-token", "azctl", "azinit"] {
        walk(&repo.join("iso/crates").join(krate).join("src"), &mut files);
    }
    assert!(files.len() > 250, "the scan read {} files", files.len());
    let mut out: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        for name in cut_names(&text) {
            out.entry(name).or_default().push(
                f.strip_prefix(&repo)
                    .unwrap_or(&f)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    out
}

/// The scanner reads a call, also over lines and through a path, and not a definition or a `use`.
#[test]
fn ar1_gate_the_cut_scanner_finds_the_first_argument_of_every_cut_calls() {
    let src = "use crate::cuts::every_cut;\nfn every_cut<W>(name: &'static str, w: W) {}\nfn t() {\n    let a = every_cut(\n        \"x_op\",\n        w,\n    );\n    crate::cuts::every_cut(\"y_op\", w);\n    every_cut(name, w);\n}\n";
    assert_eq!(cut_names(src), ["x_op", "y_op"]);
}

/// RF16 / AR1-8 gate G7: an operation of several requests is proved by cutting every one of them,
/// in every way, and the registry says which are. A listed operation whose test is gone, a cut test
/// nobody listed, an operation both covered and due, and a due one that has its test already each
/// fail; the due list only shrinks.
#[test]
fn ar1_gate_every_listed_operation_has_a_cut_test() {
    let calls = cut_calls();
    let real = |n: &&String| !n.starts_with("toy_");
    let called: BTreeSet<&str> = calls.keys().filter(real).map(String::as_str).collect();
    let covered: BTreeSet<&str> = CUT_COVERED.iter().copied().collect();
    assert_eq!(
        covered.len(),
        CUT_COVERED.len(),
        "an operation listed twice"
    );
    let due: BTreeSet<&str> = CUT_DUE.iter().map(|d| d.0).collect();
    assert_eq!(due.len(), CUT_DUE.len(), "an operation due twice");
    let both: Vec<&&str> = covered.intersection(&due).collect();
    assert!(both.is_empty(), "covered and due at once: {both:?}");
    let gone: Vec<&&str> = covered.difference(&called).collect();
    assert!(
        gone.is_empty(),
        "listed in CUT_COVERED, but no test calls every_cut for them: {gone:?}"
    );
    let unlisted: Vec<(&&str, &Vec<String>)> = called
        .difference(&covered)
        .map(|n| (n, &calls[*n]))
        .collect();
    assert!(
        unlisted.is_empty(),
        "cut matrices nobody listed (add the name to CUT_COVERED, and take it off CUT_DUE): {unlisted:?}"
    );
    let done: Vec<&&str> = due.intersection(&called).collect();
    assert!(done.is_empty(), "due, but tested already: {done:?}");
    assert!(
        CUT_DUE.len() <= 8,
        "CUT_DUE only shrinks (10 at the start of round 30, 8 after incident revoke and image upload)"
    );
}

// ---- X-DELTA-OPS-CMD-31: every KIND of run has a cut row ----------------------------------------------

use crate::ctl::operation::OpKind;

/// The cut matrices of the kinds of run that have no row in [`CUT_DUE`]: what each is to prove.
/// [`CUT_DUE`] and [`CUT_COVERED`] list operations by name, so they could not discover a kind of run
/// nobody listed: `node provision`, `node move`, `node replace` and `site drain` were neither
/// covered nor due (X-DELTA-OPS-CMD-31). Only shrinks: the commit that writes a matrix moves its
/// name to [`CUT_COVERED`].
const KIND_DUE: &[(&str, &str)] = &[
    ("node_provision", "node provision and node move: the node's row and its kept seed, the rescue boot, the flash; a cut after the row leaves a re-run that adopts it and a lease the next run can take (fleet.rs provision_steps, sites.rs move_to_server)"),
    ("node_replace", "node replace: the old node's rows removed in one Tx under the lease, the blocks rekeyed, the newcomer provisioned; a cut after the removal names the rekeys that finish it (fleet.rs replace)"),
    ("site_drain", "site drain --move: the draining mark, one bucket move per bucket, the undo; a cut between two moves keeps the list of what moved (sites.rs drain)"),
    ("rollout", "rollout start and rollback: the desired_release writes across nodes under the lease; a rollback takes the lease over and the rollout stops (release.rs)"),
    ("block_rekey", "block rekey: the new key sealed to every node of the block, then its secrets sealed again; a cut between them is finished by the same command (control.rs block_rekey)"),
    ("restore", "backup restore into a new database and offsite restore of a server: the rows written, the audit row after them, the new tokens (backup.rs, offsite.rs)"),
];

/// The matrix that proves each KIND of run: one row per kind, keyed by the enumeration itself
/// (`OpKind::ALL`). The name is in [`CUT_COVERED`] (a test runs it) or in [`CUT_DUE`] /
/// [`KIND_DUE`] (nobody has written it yet). A kind added to the enum has no row, and
/// `x_delta_ops_cmd_31_every_kind_of_run_has_a_cut_row` fails.
const KIND_CUTS: &[(OpKind, &str)] = &[
    (OpKind::BucketMove, "bucket_move"),
    (OpKind::NodeReplace, "node_replace"),
    (OpKind::NodeProvision, "node_provision"),
    (OpKind::SiteDrain, "site_drain"),
    (OpKind::TokenMaster, "rotate_resume"),
    (OpKind::Rollout, "rollout"),
    (OpKind::BlockRekey, "block_rekey"),
    (OpKind::Restore, "restore"),
];

/// X-DELTA-OPS-CMD-31: the cut-matrix registry is derived from the enumeration of the kinds of run.
/// Every `OpKind` has exactly one row, and the matrix it names is covered (in [`CUT_COVERED`] and
/// run by a test) or due (in [`CUT_DUE`] or [`KIND_DUE`], and run by none); no row is of a kind that
/// does not exist, and no two kinds share a matrix. The registry above lists operations by name
/// and found none of these kinds.
#[test]
fn x_delta_ops_cmd_31_every_kind_of_run_has_a_cut_row() {
    let calls = cut_calls();
    let covered: BTreeSet<&str> = CUT_COVERED.iter().copied().collect();
    let due: Vec<&str> = CUT_DUE
        .iter()
        .map(|d| d.0)
        .chain(KIND_DUE.iter().map(|d| d.0))
        .collect();
    assert_eq!(
        due.iter().collect::<BTreeSet<_>>().len(),
        due.len(),
        "a matrix is due twice (CUT_DUE and KIND_DUE)"
    );
    let mut named = BTreeSet::new();
    for kind in OpKind::ALL {
        let rows: Vec<&str> = KIND_CUTS
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, name)| *name)
            .collect();
        assert_eq!(
            rows.len(),
            1,
            "{kind:?} has {} rows in KIND_CUTS: a kind of run is proved by cutting every request, or says which matrix is due",
            rows.len()
        );
        let name = rows[0];
        assert!(
            named.insert(name),
            "{kind:?}: `{name}` is another kind's matrix too"
        );
        match (covered.contains(name), due.contains(&name)) {
            (true, false) => assert!(
                calls.contains_key(name),
                "{kind:?}: `{name}` is in CUT_COVERED and no test runs it"
            ),
            (false, true) => assert!(
                !calls.contains_key(name),
                "{kind:?}: `{name}` is tested already: move it from the due list to CUT_COVERED"
            ),
            (false, false) => panic!("{kind:?}: `{name}` is in neither CUT_COVERED nor a due list"),
            (true, true) => panic!("{kind:?}: `{name}` is covered and due at once"),
        }
    }
    assert_eq!(
        KIND_CUTS.len(),
        OpKind::ALL.len(),
        "a row of a kind that does not exist"
    );
    for (name, what) in KIND_DUE {
        assert!(what.len() > 40, "{name}: say what the matrix is to prove");
    }
    assert!(
        KIND_DUE.len() <= 6,
        "KIND_DUE only shrinks (6 when it was made, X-DELTA-OPS-CMD-31)"
    );
}
