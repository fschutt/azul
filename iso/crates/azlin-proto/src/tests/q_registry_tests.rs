//! The registry harness (`q_registry.rs`) where it needs no SQLite: the schemas it keeps and the
//! identifiers of a filter. `check` itself runs on a real SQLite in azctl's `ctl/q_kit_tests.rs`
//! (azlin-proto has none: the Workers share the crate), with the negative controls.

use super::*;

/// A SQLite that knows only which tables a schema makes: enough for the per-database check, which asks whether a statement's tables
/// are there (the real preparing is azctl's `q_kit_tests`, on rusqlite).
struct Tables(BTreeSet<String>);

impl Sql for Tables {
    fn open(schema: &str) -> Result<Tables, String> {
        Ok(Tables(
            hrana::split_sql(schema)
                .iter()
                .filter_map(|s| hrana::table_of(s))
                .collect(),
        ))
    }

    fn prepare(&self, sql: &str) -> Result<(), String> {
        for t in hrana::tables_of(sql) {
            let known = crate::authority::table(&t).is_some();
            if known && !self.0.contains(&t) {
                return Err(format!("no such table: {t}"));
            }
        }
        Ok(())
    }

    fn columns(&self, _table: &str) -> Result<Vec<String>, String> {
        Err("not needed".into())
    }

    fn steps(&self, _sql: &str, _args: &[Value]) -> Result<u64, String> {
        Err("not needed".into())
    }
}

const DRIVE_READ: &str = "select id from drives where id = ?";
const CHECKOUT_READ: &str = "select id from checkouts where id = ?";
const NODE_READ: &str = "select value from node_config where key = ?";
const CROSS: &str = "select d.id from drives d join checkouts c on c.drive = d.id";
const LEASE: &str = "select holder from leases where name = ?";
const NODES_OWN: &str = "select chunk_id from missing where slot = ?1";

/// The text of the `drives` table in `schema`: up to the next table.
fn drives(schema: &str) -> &str {
    let from = schema
        .find("create table if not exists drives (")
        .expect("the drives table");
    let to = schema[from..]
        .find("create table if not exists drive_tokens")
        .expect("the table after it")
        + from;
    &schema[from..to]
}

/// The schemas the registry keeps are every version from the oldest to the one the code expects (a bump
/// of `hrana::SCHEMA_VERSION` without the schema it leaves behind fails), the newest is the live
/// `control.sql` and the one before it is the schema of version 2: no `version` and no `mac` on `drives`
/// (ARCH29 9.10.8 (b): the two columns the review's by-hand run saw refused on it).
#[test]
fn the_registry_keeps_every_schema_version_up_to_the_one_the_code_expects() {
    assert_eq!(schemas_are_complete(), Ok(()));
    let versions: Vec<u32> = SCHEMAS.iter().map(|(v, _)| *v).collect();
    assert_eq!(versions.first().copied(), Some(OLDEST));
    assert_eq!(
        versions.last().copied().map(i64::from),
        Some(hrana::SCHEMA_VERSION)
    );
    let (_, older) = SCHEMAS.first().expect("the oldest schema");
    let (_, live) = SCHEMAS.last().expect("the live schema");
    assert_eq!(*live, crate::schema::all());
    // as the first column of a line: `recovery_mac text` and `ban_mac text` are older and are not `mac`
    let has = |schema: &str, column: &str| drives(schema).contains(&format!("\n  {column}"));
    assert!(has(live, "version integer") && has(live, "mac text"));
    assert!(
        !has(older, "version integer") && !has(older, "mac text"),
        "version 2 had neither column on drives"
    );
}

/// A gap in the kept schemas is a sentence that names the versions and the one the code expects, so the
/// author who bumps the version knows which schema to keep: the newest one missing (a bump without the
/// schema it leaves behind), the oldest one missing, a hole between.
#[test]
fn a_gap_in_the_kept_schemas_is_a_sentence_that_names_the_versions() {
    assert_eq!(schemas_complete(&[2, 3], 3), Ok(()));
    assert_eq!(schemas_complete(&[2, 3, 4], 4), Ok(()));
    for (kept, newest) in [
        (&[2][..], 3),
        (&[3][..], 3),
        (&[2, 4][..], 4),
        (&[2, 3][..], 4),
    ] {
        let why = schemas_complete(kept, newest).expect_err("a gap");
        assert!(
            why.contains(&format!(
                "{:?}",
                kept.iter().map(|v| i64::from(*v)).collect::<Vec<_>>()
            )) && why.contains(&format!("expects {newest}")),
            "{kept:?}/{newest}: {why}"
        );
    }
}

/// A filter's identifiers are read outside its string literals.
#[test]
fn the_identifiers_of_a_filter_are_read_outside_its_strings() {
    assert_eq!(
        identifiers("t.a = 'b c' and d_1 > 2 and e in (?1, ?2)"),
        ["t", "a", "and", "d_1", "and", "e", "in"]
    );
    assert_eq!(identifiers("s = 'it''s' or u"), ["s", "or", "u"]);
    assert!(identifiers("").is_empty());
}

/// ARCH31-4P U1 (ARCH29 9.12.3; 4.1 one writer each): every registered statement prepares on ITS database's schema, a statement of two
/// databases is a finding, and a statement that names no table of the matrix (a table of every database, a node's own SQLite table) is not judged.
#[test]
fn arch31_4p_a_statement_prepares_on_its_database_and_on_no_other() {
    const OK: &[Entry] = &[
        Entry::raw("drives::read", DRIVE_READ, 5),
        Entry::raw("checkouts::read", CHECKOUT_READ, 5),
        Entry::raw("node_config::read", NODE_READ, 5),
        Entry::raw("leases::read", LEASE, 5),
        Entry::raw("storage::own", NODES_OWN, 5),
    ];
    assert_eq!(check_databases::<Tables>(OK), Ok(()));
    let cross = check_databases::<Tables>(&[Entry::raw("drives::checkout", CROSS, 5)])
        .expect_err("a statement of two databases");
    assert_eq!(cross.len(), 1, "{cross:?}");
    assert!(
        cross[0].contains("drives::checkout") && cross[0].contains("accounts, biz"),
        "{cross:?}"
    );
}

/// The negative control of the one above: a SQLite that prepares everything is what a registry on the union of the schemas would be, and the
/// check says so for every statement that names a table (the mutant "check_current preparing on the union" fails here).
#[test]
fn arch31_4p_a_statement_that_prepares_on_another_database_is_a_finding() {
    struct Anything;
    impl Sql for Anything {
        fn open(_: &str) -> Result<Anything, String> {
            Ok(Anything)
        }
        fn prepare(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn columns(&self, _: &str) -> Result<Vec<String>, String> {
            Err("not needed".into())
        }
        fn steps(&self, _: &str, _: &[Value]) -> Result<u64, String> {
            Err("not needed".into())
        }
    }
    let found = check_databases::<Anything>(&[
        Entry::raw("drives::read", DRIVE_READ, 5),
        Entry::raw("leases::read", LEASE, 5),
    ])
    .expect_err("every database prepares it");
    // the three other databases, for the one statement that names a table; none for the lease read
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(
        found
            .iter()
            .all(|p| p.contains("drives::read") && p.contains("accounts")),
        "{found:?}"
    );
}

/// A statement the registry says needs a schema of a later version than the code's is not judged against a database that has no such schema yet.
#[test]
fn arch31_4p_an_entry_of_a_later_version_is_left_to_its_version() {
    assert_eq!(
        check_databases::<Tables>(&[Entry::raw("drives::read", DRIVE_READ, 6)]),
        Ok(())
    );
}
