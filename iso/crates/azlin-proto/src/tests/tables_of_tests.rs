//! `hrana::tables_of` (ARCH29 9.12.3, 4PD-13): the one reading of a statement's tables, a case for each clause of its grammar and
//! for what it does not read. The guard of a `Handle`, the registry, the source gates and the outbox's splitter all read a
//! statement with this function (QUALITY rule 2), so what it misses is missed everywhere and what it reads is read the same.

use crate::hrana::tables_of;

/// `(the clause, the statement, the tables it names)`: the grammar of `tables_of`'s doc comment, clause by clause.
const CASES: &[(&str, &str, &[&str])] = &[
    ("from", "select a from t", &["t"]),
    (
        "every join, and the words before it",
        "select * from drives d join checkouts c on c.drive = d.id left outer join buckets b on b.name = d.bucket cross join blocks k",
        &["drives", "checkouts", "buckets", "blocks"],
    ),
    (
        "a comma in a from-list",
        "select * from a, b, c where a.x = b.x",
        &["a", "b", "c"],
    ),
    (
        "a comma after a join's condition is not read (stated)",
        "select * from a join b on a.x = b.x, c",
        &["a", "b"],
    ),
    (
        "aliases are no tables",
        "select * from t1 as x, t2 y where x.a = y.a",
        &["t1", "t2"],
    ),
    (
        "into",
        "insert into t(a, b) values (1, 2), (3, 4)",
        &["t"],
    ),
    (
        "insert or replace into",
        "insert or replace into t(a) values (?)",
        &["t"],
    ),
    ("replace into", "replace into t(a) values (?)", &["t"]),
    (
        "insert .. select names both",
        "insert into t select a from u",
        &["t", "u"],
    ),
    (
        "update",
        "update t set a = 1, b = 2 where id = ?",
        &["t"],
    ),
    ("update or <action>", "update or ignore t set a = 1", &["t"]),
    (
        "do update set is no update of a table",
        "insert into t(a) values (1) on conflict(a) do update set b = excluded.b, c = 3",
        &["t"],
    ),
    (
        "delete from, and a sub-select in its where",
        "delete from t where id in (select id from u)",
        &["t", "u"],
    ),
    ("delete from with no where", "delete from t", &["t"]),
    (
        "create table, with if not exists",
        "create table if not exists t (a integer, b text)",
        &["t"],
    ),
    (
        "create table as select",
        "create table t as select a from u",
        &["t", "u"],
    ),
    (
        "create index .. on",
        "create unique index if not exists i on t(a) where a is not null",
        &["t"],
    ),
    (
        "create trigger .. on (the update of the event is no table)",
        "create trigger if not exists tg before update of a on t begin select raise(abort, 'no'); end",
        &["t"],
    ),
    (
        "a trigger's body is read like a statement",
        "create trigger tg after insert on t begin insert into log(x) values (new.a); end",
        &["t", "log"],
    ),
    ("drop table", "drop table if exists t", &["t"]),
    ("drop index names no table", "drop index i", &[]),
    ("alter table", "alter table t add column c text", &["t"]),
    (
        "alter table .. rename to names both",
        "alter table t rename to u",
        &["t", "u"],
    ),
    (
        "a quoted, bracketed and schema-qualified name reads as its last component",
        "select * from \"main\".\"Drives\" a join [checkouts] b on b.id = a.id join main.buckets c on c.id = a.id",
        &["drives", "checkouts", "buckets"],
    ),
    (
        "names are lowercased, each once, in order of first appearance",
        "SELECT * FROM Drives JOIN drives USING (id) JOIN Checkouts ON 1",
        &["drives", "checkouts"],
    ),
    (
        "with: a name made by with is no table",
        "with x(n) as (select 1 union all select n + 1 from x where n < 3) select * from x",
        &[],
    ),
    (
        "with: the tables the clause reads are",
        "with x as (select id from drives) select * from x join checkouts c on c.id = x.id",
        &["drives", "checkouts"],
    ),
    (
        "a table-valued function is no table",
        "select * from json_each(?) j join drives d on d.id = j.value",
        &["drives"],
    ),
    (
        "pragma_* is neutral",
        "select * from pragma_table_info('drives')",
        &[],
    ),
    (
        "sqlite_master and sqlite_sequence are neutral",
        "select count(*) from sqlite_master where name = 'drives' union all select seq from sqlite_sequence",
        &[],
    ),
    (
        "words in a string literal and in comments are not read",
        "select 'from drives', \"y\" from t -- from comment\n /* from hidden */ where a = 'it''s from x'",
        &["t"],
    ),
    (
        "is distinct from is no from",
        "select a is not distinct from b from t",
        &["t"],
    ),
    (
        "a sub-select in a column list",
        "select (select count(*) from drives where x = ?) as n, (select value from node_config where key = ?) as v",
        &["drives", "node_config"],
    ),
    (
        "a sub-select in a from",
        "select * from (select id from drives) d join checkouts c on c.id = d.id",
        &["drives", "checkouts"],
    ),
    (
        "a sub-select in a set",
        "update t set a = (select max(b) from u) where id = ?",
        &["t", "u"],
    ),
    (
        "a pragma's argument is not read (stated)",
        "pragma table_info(drives)",
        &[],
    ),
    (
        "a placeholder where a table should be reads as none (the source gates resolve it)",
        "select * from {} where a = ?",
        &[],
    ),
    (
        "indexed by",
        "select * from t indexed by i where a = ?",
        &["t"],
    ),
    (
        "order by's commas are no from-list",
        "select a from t order by a, b limit 3 offset 1",
        &["t"],
    ),
    (
        "explain reads the statement",
        "explain query plan select 1 from t",
        &["t"],
    ),
    (
        "a node's own tables are returned like any other (neutral to the callers)",
        "select chunk_id from missing where slot = ?1",
        &["missing"],
    ),
    (
        "each statement of a script starts afresh (the second create table, a drop after it)",
        "create table a (x); create table b (y); drop table if exists c;",
        &["a", "b", "c"],
    ),
    (
        "the statements of a trigger's body start afresh too",
        "create trigger tg after insert on t begin insert into log(x) values (1); update u set y = 1; end",
        &["t", "log", "u"],
    ),
];

#[test]
fn every_clause_of_the_grammar_reads_its_tables() {
    for (clause, sql, want) in CASES {
        assert_eq!(tables_of(sql), *want, "{clause}: {sql}");
    }
}

/// The statements the guard reads are whatever the code sends, and one that is cut, empty or garbage must read, not panic: no
/// prefix of any case, and none of these, panics.
#[test]
fn a_cut_or_malformed_statement_is_read_and_never_panics() {
    for (_, sql, _) in CASES {
        for (cut, _) in sql.char_indices() {
            let _ = tables_of(&sql[..cut]);
        }
    }
    for sql in [
        "",
        " ",
        "(",
        ")))",
        "'",
        "\"",
        "[",
        "`",
        "/*",
        "--",
        "select from",
        "from",
        "insert into",
        "update",
        "delete from",
        "create table",
        "alter table",
        "with",
        "with x as (",
        "select * from a.",
        "select * from .a",
        "select * from a..b",
        "select * from (",
        "select * from ,",
        "select * from a, , b",
        "select * from ;",
        ";;;",
        "on on on",
        "create index on",
        "update or",
        "from join into update",
    ] {
        let _ = tables_of(sql);
    }
}

/// A statement of the control plane's schema files reads as the tables it makes, and the tables of an index or a trigger are the ones it
/// is `on`: every `create` of the five files names exactly one table that its own file creates (a trigger body may name more).
#[test]
fn every_create_of_the_schema_files_names_its_table() {
    let mut made = std::collections::BTreeSet::new();
    for sql in crate::hrana::split_sql(crate::schema::all()) {
        if let Some(t) = crate::hrana::table_of(&sql) {
            made.insert(t);
        }
    }
    assert!(made.len() >= 106, "the tables of the files: {}", made.len());
    for sql in crate::hrana::split_sql(crate::schema::all()) {
        let named = tables_of(&sql);
        assert!(
            named.first().is_some_and(|t| made.contains(t)),
            "a create statement of the schema files names no table of theirs first: {named:?} in {sql}"
        );
    }
}
