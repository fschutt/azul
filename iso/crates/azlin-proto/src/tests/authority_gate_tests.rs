//! RF19 step 1 (ARCH28, class K22): the matrix of who may write which table is the schema's set of
//! tables, the hand-kept grant lists in code, and a policy a reader cannot get around: an unsigned
//! node-writable table is read to alert and to display, and today's exceptions are named findings
//! that only go down.

use std::collections::BTreeSet;

use crate::authority::{
    permissions, table, tables_with, Auth, Role, Use, Verb, ADVISORY_ALLOWS, TABLES,
    UNSIGNED_ACTED_ON,
};
use crate::pins::{gate, source};
use crate::stamps::schema_tables;

fn read(rel: &str) -> String {
    std::fs::read_to_string(gate::repo().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The strings of the array `name` is defined as in `src` (`pub const NAME: &[&str] = &[..];`).
fn const_strings(src: &str, name: &str) -> Vec<String> {
    let toks = source::lex(src);
    let at = toks
        .windows(2)
        .position(|w| w[0].is_ident(name) && w[1].is_punct(':'))
        .unwrap_or_else(|| panic!("{name} is not defined"));
    let open = toks[at..]
        .iter()
        .position(|t| t.is_punct('='))
        .map(|i| at + i)
        .expect("a value");
    let mut out = Vec::new();
    let mut depth = 0i32;
    for t in &toks[open + 1..] {
        match t {
            source::Tok::Punct('[') => depth += 1,
            source::Tok::Punct(']') => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            source::Tok::Str(s) => out.push(s.clone()),
            _ => {}
        }
    }
    out
}

fn set(v: &[String]) -> BTreeSet<String> {
    v.iter().cloned().collect()
}

fn names(v: Vec<&str>) -> BTreeSet<String> {
    v.into_iter().map(String::from).collect()
}

/// (1) Every `create table` of control.sql has a row, and every row a table.
#[test]
fn every_create_table_has_a_row_and_every_row_a_table() {
    let schema = schema_tables(&read("iso/schema/control.sql"));
    let in_schema: BTreeSet<String> = schema.iter().map(|t| t.name.clone()).collect();
    let in_matrix: BTreeSet<String> = TABLES.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(in_matrix.len(), TABLES.len(), "a table has two rows");
    assert!(
        in_schema.len() >= 96,
        "the schema reader finds the tables of round 30"
    );
    let missing: Vec<_> = in_schema.difference(&in_matrix).collect();
    let stale: Vec<_> = in_matrix.difference(&in_schema).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "tables of control.sql without a row in authority::TABLES: {missing:?}; rows without a table: {stale:?}"
    );
}

/// (2) The matrix's grants are today's hand lists: the node's (azlin-token's upkeep.rs, which the
/// pin `rf12_pin_node_token_tables` keeps equal to the node's SQL) and the watcher's. When step 2
/// generates the lists from the matrix, this test says they still agree.
#[test]
fn the_matrix_grants_are_the_hand_lists() {
    let upkeep = read("iso/crates/azlin-token/src/upkeep.rs");
    let node_reads = set(&const_strings(&upkeep, "NODE_READS"));
    let node_writes = set(&const_strings(&upkeep, "NODE_WRITES"));
    assert!(
        node_reads.len() >= 20 && node_writes.len() >= 15,
        "{node_reads:?} {node_writes:?}"
    );
    assert!(
        node_reads.is_disjoint(&node_writes),
        "a table in both lists: {:?}",
        node_reads.intersection(&node_writes).collect::<Vec<_>>()
    );
    assert_eq!(
        names(tables_with(Role::Node, Verb::READ)),
        node_reads,
        "the node's read-only tables"
    );
    assert_eq!(
        names(tables_with(Role::Node, Verb::ALL)),
        node_writes,
        "the node's writable tables"
    );
    let w_reads: BTreeSet<String> = crate::watcher::WATCHER_READS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let w_writes: BTreeSet<String> = crate::watcher::WATCHER_WRITES
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(names(tables_with(Role::Watcher, Verb::READ)), w_reads);
    assert_eq!(names(tables_with(Role::Watcher, Verb::ALL)), w_writes);
    // no table has half a set of verbs: the lists know only read and all four
    for t in TABLES {
        for role in [Role::Node, Role::Watcher] {
            let v = t.verbs(role);
            assert!(
                v == Verb::NONE || v == Verb::READ || v == Verb::ALL,
                "{} {role:?}",
                t.name
            );
        }
        assert_eq!(t.verbs(Role::Operator), Verb::ALL, "{}", t.name);
        assert_eq!(t.verbs(Role::TokenServer), Verb::ALL, "{}", t.name);
        assert_eq!(t.verbs(Role::Exporter), Verb::READ, "{}", t.name);
    }
    // the generated Turso bodies are the hand-built ones: two rules, the tables of each
    for (role, reads, writes) in [
        (Role::Node, &node_reads, &node_writes),
        (Role::Watcher, &w_reads, &w_writes),
    ] {
        let body = permissions(role).unwrap();
        let rules = body["fine_grained_permissions"].as_array().unwrap();
        assert_eq!(rules.len(), 2, "{role:?}");
        let tables = |r: &serde_json::Value| -> BTreeSet<String> {
            r["t"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(tables(&rules[0]), *reads);
        assert_eq!(rules[0]["a"], serde_json::json!(["data_read"]));
        assert_eq!(tables(&rules[1]), *writes);
        assert_eq!(
            rules[1]["a"],
            serde_json::json!(["data_read", "data_add", "data_update", "data_delete"])
        );
    }
    assert!(permissions(Role::Operator).is_none() && permissions(Role::TokenServer).is_none());
}

/// (3) An unsigned table a node can write is read to alert and to display; the exceptions are
/// `ADVISORY_ALLOWS`, exactly, each a finding that ends it. A table with an unsigned column a reader
/// acts on is `UNSIGNED_ACTED_ON`, exactly.
#[test]
fn an_advisory_table_decides_nothing_but_alerts_and_displays_without_a_named_finding() {
    let mut found = BTreeSet::new();
    for t in TABLES {
        if t.auth == Auth::Advisory {
            assert!(
                t.verbs(Role::Node).writes(),
                "{}: Advisory means a node can write it",
                t.name
            );
            for u in t.uses {
                if !matches!(u, Use::Alert | Use::Display) {
                    found.insert((t.name.to_string(), format!("{u:?}")));
                }
            }
        }
    }
    let allowed: BTreeSet<(String, String)> = ADVISORY_ALLOWS
        .iter()
        .map(|(t, u, _)| (t.to_string(), format!("{u:?}")))
        .collect();
    assert_eq!(allowed.len(), ADVISORY_ALLOWS.len(), "an allowance twice");
    let new: Vec<_> = found.difference(&allowed).collect();
    let paid: Vec<_> = allowed.difference(&found).collect();
    assert!(
        new.is_empty(),
        "unsigned node-writable tables read to decide, with no allowance naming a finding: {new:?}"
    );
    assert!(
        paid.is_empty(),
        "allowances for uses that are gone: take them out: {paid:?}"
    );
    assert!(
        ADVISORY_ALLOWS.len() <= 3,
        "ADVISORY_ALLOWS only shrinks (4 at the start of round 30; bucket_frozen left it with its signature)"
    );
    for (t, _, why) in ADVISORY_ALLOWS {
        assert!(why.contains(|c: char| c.is_ascii_digit()), "{t}: {why}");
    }
    let unsigned: BTreeSet<&str> = TABLES
        .iter()
        .filter(|t| !t.mutable_unsigned.is_empty())
        .map(|t| t.name)
        .collect();
    let listed: BTreeSet<&str> = UNSIGNED_ACTED_ON.iter().map(|(t, _)| *t).collect();
    assert_eq!(
        unsigned, listed,
        "tables with an unsigned column that decides vs UNSIGNED_ACTED_ON"
    );
    assert!(
        UNSIGNED_ACTED_ON.len() <= 2,
        "UNSIGNED_ACTED_ON only shrinks (2 at the start of round 30)"
    );
}

/// (4) The writer gate: a node holds a verb that changes a table only where its rows are its own
/// reports (an unsigned advisory table or a node-signed one), and `restore_requests`, whose status
/// the leader's loop works (X-AR2-A3, X-AR2-A4: narrowed to read and update by step 2). Every other
/// table (the signed rows, the token server's and the operator's) is closed to a node's token.
/// Since the hand lists equal the matrix (2) and the pin `rf12_pin_node_token_tables` keeps them
/// equal to the node's SQL, a statement of the node on any other table is refused by a failing test.
#[test]
fn a_node_changes_only_its_own_reports() {
    let mut writable = BTreeSet::new();
    for t in TABLES {
        if t.verbs(Role::Node).writes() {
            writable.insert(t.name);
            let own =
                matches!(t.auth, Auth::Advisory | Auth::NodeSigned) || t.name == "restore_requests";
            assert!(
                own,
                "{}: a node's token may change a {:?} table",
                t.name, t.auth
            );
        }
        if matches!(t.auth, Auth::RoleOnly | Auth::MasterMac | Auth::AppendOnly) {
            assert!(
                !t.verbs(Role::Node).writes(),
                "{}: {:?} is closed to a node's writes",
                t.name,
                t.auth
            );
        }
    }
    assert_eq!(writable.len(), 20, "the node's twenty writable tables");
    // the watcher's tables are the watcher's alone among the nodes and the workers' roles
    for t in TABLES {
        if t.verbs(Role::Watcher).writes() {
            assert_eq!(
                t.verbs(Role::Node),
                Verb::NONE,
                "{}: written by the watcher and the node",
                t.name
            );
        }
    }
}

/// The signed rows say what signs them: every table that has a `sig`, `mac` or `vouch` column is
/// MasterSigned, MasterMac, NodeSigned, BoundBySigned or AppendOnly, and no Advisory or RoleOnly table
/// has a signature column the matrix ignores.
#[test]
fn a_table_with_a_signature_column_says_what_signs_it() {
    let schema = schema_tables(&read("iso/schema/control.sql"));
    for t in &schema {
        let signed = t.columns.iter().any(|c| {
            c.name == "sig"
                || c.name == "mac"
                || c.name == "vouch"
                || c.name == "sigs"
                || c.name.ends_with("_mac")
                || c.name.ends_with("_sig")
        });
        let row = table(&t.name).unwrap_or_else(|| panic!("{}", t.name));
        if signed && row.name != "drives" {
            assert!(
                !matches!(row.auth, Auth::Advisory | Auth::RoleOnly),
                "{}: has a signature column but is {:?}",
                t.name,
                row.auth
            );
        }
        if !signed {
            assert!(
                !matches!(
                    row.auth,
                    Auth::MasterSigned | Auth::MasterMac | Auth::NodeSigned
                ),
                "{}: is {:?} but has no signature column",
                t.name,
                row.auth
            );
        }
    }
}
