use super::*;

/// The tools table as upload.py makes it, as SQLite keeps its text (one line).
const TOOLS: &str = "CREATE TABLE tools ( name TEXT NOT NULL, version TEXT NOT NULL, target TEXT NOT NULL DEFAULT 'wasm32-wasix', \
     digest TEXT NOT NULL, size INTEGER NOT NULL, uploaded_at TEXT DEFAULT (datetime('now')), \"provenance\", PRIMARY KEY (name, version, target))";

#[test]
fn the_tables_of_the_store_are_made_again_with_their_keys_and_defaults() {
    let made = rebuilt("tools", TOOLS).unwrap();
    assert_eq!(
        made,
        "tools (\"name\" TEXT NOT NULL, \"version\" TEXT NOT NULL, \"target\" TEXT NOT NULL DEFAULT 'wasm32-wasix', \
         \"digest\" TEXT NOT NULL, \"size\" INTEGER NOT NULL, \"uploaded_at\" TEXT DEFAULT (datetime('now')), \"provenance\", \
         PRIMARY KEY (\"name\", \"version\", \"target\"))"
    );
    let chunks = "CREATE TABLE chunks (digest TEXT NOT NULL, seq INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (digest, seq))";
    assert_eq!(
        rebuilt("chunks", chunks).unwrap(),
        "chunks (\"digest\" TEXT NOT NULL, \"seq\" INTEGER NOT NULL, \"data\" BLOB NOT NULL, PRIMARY KEY (\"digest\", \"seq\"))"
    );
    let artifacts = "CREATE TABLE artifacts (module TEXT NOT NULL, encoding TEXT NOT NULL DEFAULT 'identity' CHECK (encoding IN ('identity', 'azc1', 'zstd')), \
         n INTEGER DEFAULT -1, PRIMARY KEY (module))";
    assert_eq!(
        rebuilt("artifacts", artifacts).unwrap(),
        "artifacts (\"module\" TEXT NOT NULL, \"encoding\" TEXT NOT NULL DEFAULT 'identity' CHECK (\"encoding\" IN ('identity', 'azc1', 'zstd')), \
         \"n\" INTEGER DEFAULT -1, PRIMARY KEY (\"module\"))"
    );
    // any keyword case and `IF NOT EXISTS` are read the same way
    assert!(rebuilt("t", "create table if not exists t (a text not null, unique (a))").is_some());
}

#[test]
fn a_text_with_another_shape_is_not_rebuilt() {
    for bad in [
        // a table from a query
        "CREATE TABLE tools AS SELECT * FROM secrets",
        "CREATE TABLE tools (a TEXT) AS SELECT 1",
        "CREATE TABLE tools AS SELECT name FROM tools2 WHERE 1",
        // another table name, a second table, a second statement
        "CREATE TABLE other (a TEXT)",
        "CREATE TABLE tools (a TEXT); DROP TABLE chunks",
        "CREATE TABLE tools (a TEXT) -- x",
        "CREATE TABLE tools (a TEXT) /* x */",
        "CREATE TABLE tools (a TEXT) WITHOUT ROWID",
        "CREATE TABLE tools (a TEXT))",
        "CREATE TABLE tools (a TEXT) CREATE TABLE x (b TEXT)",
        "CREATE VIEW tools (a TEXT)",
        "CREATE TEMP TABLE tools (a TEXT)",
        "CREATE TABLE main.tools (a TEXT)",
        "DROP TABLE tools",
        "",
        // a default that runs something, a check that reads another table, a generated column
        "CREATE TABLE tools (a TEXT DEFAULT (select 1))",
        "CREATE TABLE tools (a TEXT DEFAULT (datetime('now', 'localtime')))",
        "CREATE TABLE tools (a TEXT DEFAULT (randomblob(10)))",
        "CREATE TABLE tools (a TEXT DEFAULT CURRENT_TIMESTAMP)",
        "CREATE TABLE tools (a TEXT CHECK (a IN (SELECT 1)))",
        "CREATE TABLE tools (a TEXT CHECK (b IN ('x')))",
        "CREATE TABLE tools (a TEXT CHECK (a > 1))",
        "CREATE TABLE tools (a TEXT GENERATED ALWAYS AS (1))",
        "CREATE TABLE tools (a TEXT REFERENCES other (b))",
        "CREATE TABLE tools (a TEXT COLLATE NOCASE)",
        "CREATE TABLE tools (a TEXT, FOREIGN KEY (a) REFERENCES other (b))",
        // a text with a quote that ends early, an escaped quote, a control character, a backslash
        "CREATE TABLE tools (a TEXT DEFAULT 'x''y')",
        "CREATE TABLE tools (a TEXT DEFAULT 'x\\y')",
        "CREATE TABLE tools (a TEXT DEFAULT 'x\ny')",
        "CREATE TABLE tools (a TEXT DEFAULT 'unfinished)",
        "CREATE TABLE tools (\"a\"\"b\" TEXT)",
        // names of another kind than plain names
        "CREATE TABLE tools (\"a b\" TEXT)",
        "CREATE TABLE tools (a.b TEXT)",
        "CREATE TABLE tools (a;b TEXT)",
        "CREATE TABLE tools ([a] TEXT)",
        // a key over a missing column, a column twice, an empty column list, an unknown type
        "CREATE TABLE tools (a TEXT, PRIMARY KEY (b))",
        "CREATE TABLE tools (a TEXT, a TEXT)",
        "CREATE TABLE tools ()",
        "CREATE TABLE tools (a TEXT, PRIMARY KEY a)",
        "CREATE TABLE tools (a BLOBBY)",
        "CREATE TABLE tools (a TEXT NOT)",
        "CREATE TABLE tools (a TEXT DEFAULT)",
    ] {
        assert_eq!(rebuilt("tools", bad), None, "{bad}");
    }
    // the name that the destination makes must be a plain name
    assert_eq!(rebuilt("to ols", "CREATE TABLE \"to ols\" (a TEXT)"), None);
    assert_eq!(rebuilt("tools", &format!("CREATE TABLE tools ({})", "a TEXT, ".repeat(2000))), None);
}

#[test]
fn a_table_with_many_columns_is_cut_at_the_limit() {
    let columns: Vec<String> = (0..MOST_ITEMS + 1).map(|n| format!("c{n} TEXT")).collect();
    assert_eq!(rebuilt("t", &format!("CREATE TABLE t ({})", columns.join(", "))), None);
    let columns: Vec<String> = (0..20).map(|n| format!("c{n} TEXT")).collect();
    assert!(rebuilt("t", &format!("CREATE TABLE t ({})", columns.join(", "))).is_some());
}

#[test]
fn a_number_has_one_sign_and_at_most_one_point_and_the_other_shapes_end_the_read() {
    for fine in ["0", "12", "-3", "+5", "1.5", "-0.25", ".5"] {
        assert_eq!(words(fine), Some(vec![Word::Number(fine.to_string())]), "{fine}");
    }
    for bad in ["--1", "+-1", "1.2.3", "1.", "-", "+", ".", "-.", "1-2", "1+2", "..5", "1..5"] {
        assert_eq!(words(bad), None, "{bad}");
    }
    // a word with letters is a name
    assert_eq!(words("abc_1"), Some(vec![Word::Name("abc_1".to_string())]));
    assert_eq!(words("1abc"), Some(vec![Word::Name("1abc".to_string())]));
    for bad in ["create table t (a integer default --1)", "create table t (a integer default 1.2.3)"] {
        assert_eq!(rebuilt("t", bad), None, "{bad}");
    }
    assert!(rebuilt("t", "create table t (a integer default -1, b integer default 15)").is_some());
}
