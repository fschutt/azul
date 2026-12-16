use super::*;

fn file(name: &str) -> std::path::PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-bundled-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder.join(name)
}

fn run(db: &Path, statements: &[&str]) -> Result<Vec<String>, String> {
    let statements: Vec<String> = statements.iter().map(|s| s.to_string()).collect();
    Bundled.sqlite(db, &statements)
}

#[test]
fn the_statements_of_the_tool_cache_run_in_the_program() {
    let db = file("cache.db");
    let lines = run(
        &db,
        &[
            "CREATE TABLE IF NOT EXISTS chunks (digest TEXT NOT NULL, seq INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (digest, seq))",
            "CREATE TABLE IF NOT EXISTS tools (name TEXT NOT NULL, version TEXT NOT NULL, size INTEGER NOT NULL)",
            "INSERT OR REPLACE INTO chunks (digest, seq, data) VALUES ('sha384:ab', 0, X'00ff10')",
            "INSERT OR REPLACE INTO chunks (digest, seq, data) VALUES ('sha384:ab', 1, X'0102')",
            "INSERT OR REPLACE INTO tools (name, version, size) VALUES ('grep', '3.11', 42)",
            "SELECT seq FROM chunks WHERE digest = 'sha384:ab' ORDER BY seq",
            "SELECT hex(data) FROM chunks WHERE digest = 'sha384:ab' AND seq = 0",
            "SELECT json_object('name', name, 'size', size) FROM tools",
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
            "SELECT name FROM pragma_table_info('tools')",
            "SELECT count(*) FROM chunks",
        ],
    )
    .unwrap();
    assert_eq!(lines[..2], ["0", "1"]);
    assert_eq!(lines[2], "00FF10");
    assert_eq!(lines[3], r#"{"name":"grep","size":42}"#);
    assert_eq!(lines[4..6], ["chunks", "tools"]);
    assert_eq!(lines[6..9], ["name", "version", "size"]);
    assert_eq!(lines[9], "2");
}

#[test]
fn a_failing_statement_stops_the_rest_and_names_the_file() {
    let db = file("stop.db");
    let why = run(&db, &["CREATE TABLE t (a TEXT)", "INSERT INTO nothing VALUES (1)", "INSERT INTO t VALUES ('x')"]).unwrap_err();
    assert!(why.contains("stop.db"), "{why}");
    assert_eq!(run(&db, &["SELECT count(*) FROM t"]).unwrap(), ["0"]);
}

#[test]
fn a_value_is_shown_as_the_sqlite_program_shows_it() {
    assert_eq!(shown(&Value::Null), "");
    assert_eq!(shown(&Value::Integer(-3)), "-3");
    assert_eq!(shown(&Value::Text("a|b".to_string())), "a|b");
    assert!(returns_rows("  SELECT 1") && returns_rows("pragma x") && !returns_rows("INSERT INTO t VALUES (1)"));
}

#[test]
fn an_error_that_says_another_process_has_the_file_is_told_from_the_others() {
    assert!(is_held("/n/tools.sqlite.db: Locking error: Failed locking file '/n/tools.sqlite.db'. File is locked by another process"));
    assert!(is_held("database is locked"));
    assert!(!is_held("no such table: tools"));
    assert!(!is_held("the path is not UTF-8"));
}

#[test]
fn a_call_waits_while_another_holder_has_the_file_and_then_runs() {
    let db = file("held.db");
    run(&db, &["CREATE TABLE IF NOT EXISTS t (a INTEGER)", "INSERT INTO t (a) VALUES (7)"]).unwrap();
    let name = db.to_str().unwrap().to_string();
    let (opened, held) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let database = block_on(Builder::new_local(&name).build()).unwrap();
        let connection = database.connect().unwrap();
        opened.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        drop(connection);
        drop(database);
    });
    held.recv().unwrap();
    assert_eq!(run(&db, &["SELECT a FROM t"]).unwrap(), ["7"]);
    holder.join().unwrap();
}
