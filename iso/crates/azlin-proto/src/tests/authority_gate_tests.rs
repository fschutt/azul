//! RF19 step 1 (ARCH28, class K22): the matrix of who may write which table is the schema's set of
//! tables, the hand-kept grant lists in code, and a policy a reader cannot get around: an unsigned
//! node-writable table is read to alert and to display, and today's exceptions are named findings
//! that only go down.

use std::collections::BTreeSet;

use crate::authority::{
    permissions, table, tables_with, Allow, Auth, Basis, Role, Use, Verb, ADVISORY_ALLOWS, TABLES,
    UNSIGNED_ACTED_ON,
};
use crate::pins::gate;
use crate::stamps::schema_tables;

fn read(rel: &str) -> String {
    std::fs::read_to_string(gate::repo().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn names(v: Vec<&str>) -> BTreeSet<String> {
    v.into_iter().map(String::from).collect()
}

/// (1) Every `create table` of the schema files has a row, and every row a table.
#[test]
fn every_create_table_has_a_row_and_every_row_a_table() {
    let schema = schema_tables(crate::schema::all());
    let in_schema: BTreeSet<String> = schema.iter().map(|t| t.name.clone()).collect();
    let in_matrix: BTreeSet<String> = TABLES.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(in_matrix.len(), TABLES.len(), "a table has two rows");
    assert!(
        in_schema.len() >= 106,
        "the schema reader finds the tables of version 5"
    );
    let missing: Vec<_> = in_schema.difference(&in_matrix).collect();
    let stale: Vec<_> = in_matrix.difference(&in_schema).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "tables of the schema files without a row in authority::TABLES: {missing:?}; rows without a table: {stale:?}"
    );
}

/// The verbs a minted rule names, as the matrix holds them.
fn verbs_of_rule(rule: &serde_json::Value) -> Verb {
    rule["a"]
        .as_array()
        .unwrap()
        .iter()
        .fold(Verb::NONE, |acc, a| {
            acc.with(match a.as_str().unwrap() {
                "data_read" => Verb::READ,
                "data_add" => Verb::ADD,
                "data_update" => Verb::UPDATE,
                "data_delete" => Verb::DELETE,
                other => panic!("a verb Turso does not know: {other}"),
            })
        })
}

/// (2) The tokens are minted from the matrix (RF19 step 2): the hand lists `NODE_READS`,
/// `NODE_WRITES`, `WATCHER_READS` and `WATCHER_WRITES` are gone, so a grant can only be changed in
/// [`TABLES`], where a human reads it. A minted body is one rule per set of verbs a role holds (reads,
/// all four, and read-and-update on `restore_requests` once the experiment C04 allows it), each table in
/// one rule, every table the role holds anything on in one. azlin-token's `rf12_pin_node_token_tables`
/// holds the matrix to what the node's SQL does.
#[test]
fn the_tokens_are_minted_from_the_matrix() {
    for t in TABLES {
        for role in [Role::Node, Role::Watcher] {
            let v = t.verbs(role);
            let narrowed = crate::authority::C04_RUN
                && role == Role::Node
                && t.name == "restore_requests"
                && v == Verb::READ.with(Verb::UPDATE);
            assert!(
                v == Verb::NONE || v == Verb::READ || v == Verb::ALL || narrowed,
                "{} {role:?}: a verb set the token body does not say",
                t.name
            );
        }
        assert_eq!(t.verbs(Role::Operator), Verb::ALL, "{}", t.name);
        assert_eq!(t.verbs(Role::TokenServer), Verb::ALL, "{}", t.name);
        assert_eq!(t.verbs(Role::Exporter), Verb::READ, "{}", t.name);
    }
    for role in [Role::Node, Role::Watcher] {
        let body = permissions(role).unwrap();
        let rules = body["fine_grained_permissions"].as_array().unwrap();
        assert!(rules.len() >= 2, "{role:?}: reads and all four at least");
        assert_eq!(rules[0]["a"], serde_json::json!(["data_read"]));
        assert_eq!(
            rules[rules.len() - 1]["a"],
            serde_json::json!(["data_read", "data_add", "data_update", "data_delete"])
        );
        let mut seen = BTreeSet::new();
        for rule in rules {
            let listed: Vec<&str> = rule["t"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap())
                .collect();
            let mut sorted = listed.clone();
            sorted.sort_unstable();
            assert_eq!(
                listed, sorted,
                "{role:?}: sorted, so a new token's body is the same"
            );
            let expect = names(tables_with(role, verbs_of_rule(rule)));
            let got: BTreeSet<String> = listed.iter().map(|t| t.to_string()).collect();
            assert_eq!(got, expect, "{role:?}: the tables of one verb set");
            for t in got {
                assert!(seen.insert(t.clone()), "{role:?}: {t} is in two rules");
            }
        }
        let held: BTreeSet<String> = TABLES
            .iter()
            .filter(|t| t.verbs(role) != Verb::NONE)
            .map(|t| t.name.to_string())
            .collect();
        assert_eq!(seen, held, "{role:?}: every table the role holds, once");
    }
    assert_eq!(
        permissions(Role::Node).unwrap(),
        crate::authority::node_permissions()
    );
    assert_eq!(
        permissions(Role::Watcher).unwrap(),
        crate::authority::watcher_permissions()
    );
    assert!(permissions(Role::Operator).is_none() && permissions(Role::TokenServer).is_none());
    assert!(
        permissions(Role::Exporter).is_none(),
        "its token is minted read-only, whole"
    );
    // the lists are gone from the sources that held them
    let upkeep = read("iso/crates/azlin-token/src/upkeep.rs");
    let watcher = read("iso/crates/azlin-proto/src/watcher.rs");
    for gone in [
        "pub const NODE_READS",
        "pub const NODE_WRITES",
        "pub const WATCHER_READS",
        "pub const WATCHER_WRITES",
    ] {
        assert!(
            !upkeep.contains(gone) && !watcher.contains(gone),
            "{gone}: a hand-kept grant list is back (RF19: the grants are the matrix's)"
        );
    }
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
        .map(|a| (a.table.to_string(), format!("{:?}", a.used.expect("a use"))))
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
        ADVISORY_ALLOWS.len() <= 2,
        "ADVISORY_ALLOWS only shrinks (4 at the start of round 30; bucket_frozen left it with its signature, node_boot with X-AR2-A2)"
    );
    for a in ADVISORY_ALLOWS.iter().chain(UNSIGNED_ACTED_ON) {
        assert!(!a.why.is_empty(), "{}: say what the reader does", a.table);
    }
    let unsigned: BTreeSet<&str> = TABLES
        .iter()
        .filter(|t| !t.mutable_unsigned.is_empty())
        .map(|t| t.name)
        .collect();
    let listed: BTreeSet<&str> = UNSIGNED_ACTED_ON.iter().map(|a| a.table).collect();
    assert_eq!(
        unsigned, listed,
        "tables with an unsigned column that decides vs UNSIGNED_ACTED_ON"
    );
    assert!(
        UNSIGNED_ACTED_ON.len() <= 3,
        "UNSIGNED_ACTED_ON only shrinks (checkouts and vouchers came to it with their first seal, version 7: before it no column of them was covered; 2 at the start of round 30: restore_requests and drives; drives left it with its MAC, WO-1, and bucket_frozen left it when its node began to judge every row, X-DELTA-SCHEMA-MONEY2-28)"
    );
}

/// (4) The writer gate: a node holds a verb that changes a table only where its rows are its own
/// reports (an unsigned advisory table or a node-signed one), and `restore_requests`, whose status
/// is the leader's report any node token can write (X-AR2-A3: narrowed to read and update by step 2;
/// the leader decides from its replica, X-AR2-A4). Every other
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
    assert_eq!(writable.len(), 21, "the tables a node writes");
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
    let schema = schema_tables(crate::schema::all());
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
        if signed {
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

/// What is wrong with `allows`: a [`Basis::Open`] that names no finding, and a [`Basis::Decided`] that
/// names no decision of ARCH28 section 5 (`Q<number>`).
fn judge_allows(allows: &[Allow]) -> Vec<String> {
    let mut wrong = Vec::new();
    for a in allows {
        match a.basis {
            Basis::Open(id) if !crate::pins::gate::kit::annotation::id_is_valid(id) => {
                wrong.push(format!("{}: {id} names no finding", a.table));
            }
            Basis::Open(_) => {}
            Basis::Decided(q) => {
                let number = q.strip_prefix('Q').unwrap_or("");
                if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
                    wrong.push(format!("{}: {q} is no decision (Q<number>)", a.table));
                }
            }
        }
    }
    wrong
}

/// X-DELTA-NODE-DATA-2: an allowance names a finding, or an owner's decision; with the fix of the
/// finding the allowance is deleted.
#[test]
fn x_delta_node_data_2_an_allowance_names_a_finding_or_a_decision() {
    let all: Vec<Allow> = ADVISORY_ALLOWS
        .iter()
        .chain(UNSIGNED_ACTED_ON)
        .copied()
        .collect();
    let wrong = judge_allows(&all);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The judge tells the cases apart.
#[test]
fn x_delta_node_data_2_the_judge_fails_a_basis_that_names_nothing() {
    let allow = |basis| Allow {
        table: "t",
        used: None,
        basis,
        why: "w",
    };
    for ok in [
        Basis::Open("X-DELTA-ARCH31-1"),
        Basis::Open("X-AR2-A2"),
        Basis::Decided("Q9"),
    ] {
        assert!(judge_allows(&[allow(ok)]).is_empty(), "{ok:?}");
    }
    for bad in [
        Basis::Open(""),
        Basis::Open("later"),
        Basis::Decided("9"),
        Basis::Decided("Q"),
        Basis::Decided("Qx"),
    ] {
        assert_eq!(judge_allows(&[allow(bad)]).len(), 1, "{bad:?}");
    }
}

/// The private tables the matrix still lets the watcher read: `payment_events`, which the watcher's reversal alert reads today. The token tick writes
/// the two counters into `ctl.service_status` and the watcher reads those instead (ARCH29 9.12.3, call 10; unit U4), and the grant goes with that
/// change: this list only goes down, and a table that is listed and no longer granted fails the test as a stale allowance.
const WATCHER_READS_PRIVATE_UNTIL_U4: &[&str] = &["payment_events"];

/// Every table's home is the file that creates it, once: a table of `tele` is created in `tele.sql` and in no other file, `schema_meta` and
/// `leases` in `common.sql` alone, and all files together create each table once.
#[test]
fn arch31_4p_every_tables_home_is_the_file_that_creates_it() {
    use crate::authority::Home;
    use crate::q::Db;
    use crate::schema;
    let names_of = |sql: &str| -> BTreeSet<String> {
        schema_tables(sql).into_iter().map(|t| t.name).collect()
    };
    let common = names_of(schema::COMMON);
    let per_db: Vec<(Db, BTreeSet<String>)> = Db::ALL
        .into_iter()
        .map(|db| (db, names_of(schema::own_sql(db))))
        .collect();
    let mut seen: BTreeSet<String> = common.clone();
    for (db, names) in &per_db {
        for n in names {
            assert!(
                seen.insert(n.clone()),
                "{n} is created twice (second in {})",
                db.name()
            );
        }
    }
    assert_eq!(
        seen.len(),
        TABLES.len(),
        "the files create exactly the matrix's tables: {seen:?}"
    );
    for t in TABLES {
        match t.home {
            Home::Every => assert!(
                common.contains(t.name),
                "{} says every database and is not in common.sql",
                t.name
            ),
            Home::One(db) => {
                let (_, names) = per_db
                    .iter()
                    .find(|(d, _)| *d == db)
                    .unwrap_or_else(|| panic!("{}: no file for {}", t.name, db.name()));
                assert!(
                    names.contains(t.name),
                    "{}: its home is {} and {}'s file does not create it",
                    t.name,
                    db.name(),
                    db.name()
                );
            }
        }
    }
    // the private three hold no table a node touches (the launch gate's premise, 9.12.1)
    for (db, names) in &per_db {
        if db.node_scope() != crate::authority::Access::None {
            continue;
        }
        for n in names {
            let t = table(n).unwrap_or_else(|| panic!("{n}"));
            assert_eq!(
                t.verbs(Role::Node),
                Verb::NONE,
                "{n} lives in {}, which no node token reaches, but the matrix gives the node a grant",
                db.name()
            );
            let listed = WATCHER_READS_PRIVATE_UNTIL_U4.contains(&t.name);
            assert_eq!(
                listed,
                t.verbs(Role::Watcher) != Verb::NONE,
                "{n} lives in {}, which no watcher token reaches: the matrix gives the watcher {:?}, and the list of what ends with unit U4 says {listed}",
                db.name(),
                t.verbs(Role::Watcher)
            );
        }
    }
}

/// A provider gives a token for a whole database. So a role that writes one table of a database writes all of it, and what [`TABLES`] says
/// about a table holds only where the token for its database says no more. The servers read `ctl` and `rel` and write neither: whoever
/// breaks into a server changes no bucket, no map and no release.
#[test]
fn no_role_does_more_with_a_table_than_its_token_does_with_the_database() {
    use crate::authority::{access, Access, Home};
    use crate::q::Db;
    for t in TABLES {
        let Home::One(db) = t.home else { continue };
        for role in [Role::Node, Role::Watcher, Role::TokenServer] {
            if role == Role::Watcher && WATCHER_READS_PRIVATE_UNTIL_U4.contains(&t.name) {
                continue;
            }
            // the token server's and the operator's verbs are "all" on every table, also on those of a database it has no token for
            let verbs = match (role, access(role, db)) {
                (Role::TokenServer, Access::None) => continue,
                _ => t.verbs(role),
            };
            let enough = match access(role, db) {
                Access::None => verbs == Verb::NONE,
                Access::Read => !verbs.writes(),
                Access::ReadWrite => true,
            };
            assert!(
                enough,
                "{role:?} has {:?} on {}, and its token for {} is {:?}",
                verbs.actions(),
                t.name,
                db.name(),
                access(role, db)
            );
        }
    }
    for db in [Db::Ctl, Db::Rel] {
        assert_eq!(access(Role::Node, db), Access::Read, "{}", db.name());
    }
    for db in Db::ALL {
        assert_eq!(access(Role::Node, db), db.node_scope(), "{}", db.name());
    }
}

/// ARCH31-4P U1 (ARCH29 9.12.3): the token table has no row that gives a node or the export node a token for a
/// private database, and `Db::node_scope` agrees with it.
#[test]
fn arch31_4p_a_node_holds_no_token_for_a_private_database() {
    use crate::authority::{access, Access, TOKENS};
    use crate::q::Db;
    for db in [Db::Ops, Db::Accounts, Db::Biz] {
        assert_eq!(db.node_scope(), Access::None, "{}", db.name());
        for role in [Role::Node, Role::Exporter, Role::Watcher] {
            assert_eq!(access(role, db), Access::None, "{role:?} on {}", db.name());
        }
    }
    for (role, db, a) in TOKENS {
        if matches!(role, Role::Node | Role::Exporter) {
            assert!(
                db.node_scope() != Access::None,
                "{role:?} holds {a:?} on {}",
                db.name()
            );
        }
    }
    assert_eq!(access(Role::Node, Db::Ctl), Db::Ctl.node_scope());
    assert_eq!(access(Role::Operator, Db::Ops), Access::ReadWrite);
}

/// ARCH31-4P U1 (ARCH29 9.12.3): a statement's databases are the homes of its tables, each once, in order; a table of every database and a name
/// the matrix does not list name none, so a statement over those alone goes to any database.
#[test]
fn arch31_4p_a_statements_databases_are_the_homes_of_its_tables() {
    use crate::authority::databases_of;
    use crate::q::Db;
    assert_eq!(
        databases_of("select * from drives d join checkouts c on c.id = d.id"),
        [Db::Accounts, Db::Biz]
    );
    assert_eq!(databases_of("select * from blocks"), [Db::Ctl]);
    assert_eq!(databases_of("select * from sites"), [Db::Ops]);
    assert_eq!(
        databases_of("select * from nodes n join node_status s on s.node_id = n.id"),
        [Db::Ctl, Db::Tele]
    );
    assert!(databases_of("select * from leases").is_empty());
    assert!(databases_of("select * from objects").is_empty());
    assert_eq!(
        databases_of(
            "update drives set a = (select b from checkouts) where id in (select id from drives)"
        ),
        [Db::Accounts, Db::Biz]
    );
}
