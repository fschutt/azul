use super::*;

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

fn file(name: &str) -> std::path::PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azlin-secrets-builtin-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder.join(name)
}

fn run(db: &Path, statements: &[&str]) -> Result<Vec<String>, String> {
    let statements: Vec<String> = statements.iter().map(|s| s.to_string()).collect();
    Builtin.sqlite(db, &statements)
}

#[test]
fn the_statements_of_a_store_run_in_the_program() {
    let db = file("store.db");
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
fn the_statements_of_the_secrets_table_run_in_the_program() {
    let db = file("secrets.db");
    let lines = run(
        &db,
        &[
            "CREATE TABLE IF NOT EXISTS secrets(scope TEXT NOT NULL CHECK(scope IN ('org','repo','env','runner')), target TEXT NOT NULL DEFAULT '', name TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1, sealed BLOB NOT NULL, created_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)), PRIMARY KEY(scope, target, name, version))",
            "INSERT INTO secrets(scope, target, name, version, sealed) SELECT 'org', '', 'A', 1, X'0a0b' WHERE (SELECT coalesce(max(version), 0) FROM secrets WHERE scope = 'org' AND target = '' AND name = 'A') = 0",
            "SELECT changes()",
            "INSERT INTO secrets(scope, target, name, version, sealed) SELECT 'org', '', 'A', 2, X'0c' WHERE (SELECT coalesce(max(version), 0) FROM secrets WHERE scope = 'org' AND target = '' AND name = 'A') = 0",
            "SELECT changes()",
            "SELECT version || ' ' || hex(sealed) FROM secrets WHERE name = 'A' ORDER BY version DESC LIMIT 1",
            "SELECT typeof(created_at) FROM secrets",
            "DELETE FROM secrets WHERE name = 'A'",
            "SELECT changes()",
        ],
    )
    .unwrap();
    assert_eq!(lines, ["1", "0", "1 0A0B", "integer", "1"]);
}

#[test]
fn a_failing_statement_stops_the_rest_and_names_the_file() {
    let db = file("stop.db");
    let why = run(&db, &["CREATE TABLE t (a TEXT)", "INSERT INTO missing VALUES (1)", "INSERT INTO t VALUES ('x')"]).unwrap_err();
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
    assert!(!is_held("the table tools is missing"));
    assert!(!is_held("the path is UTF-8 text only"));
}

#[test]
fn a_call_waits_while_another_holder_has_the_file_and_then_runs() {
    let db = file("held.db");
    run(&db, &["CREATE TABLE IF NOT EXISTS t (a INTEGER)", "INSERT INTO t (a) VALUES (7)"]).unwrap();
    let name = db.to_str().unwrap().to_string();
    let (opened, held) = std::sync::mpsc::channel();
    let holder = thread::spawn(move || {
        let database = block_on(Builder::new_local(&name).build()).unwrap();
        let connection = database.connect().unwrap();
        opened.send(()).unwrap();
        thread::sleep(Duration::from_millis(300));
        drop(connection);
        drop(database);
    });
    held.recv().unwrap();
    assert_eq!(run(&db, &["SELECT a FROM t"]).unwrap(), ["7"]);
    holder.join().unwrap();
}

/// A server on this machine that answers one connection with `answer` and hands over what it read.
fn serve(answer: String) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // the head and the body can come in two pieces: read until the body is whole
        let mut text = String::new();
        loop {
            let mut buffer = [0u8; 4096];
            let n = stream.read(&mut buffer).unwrap();
            text.push_str(&String::from_utf8_lossy(&buffer[..n]));
            if n == 0 {
                break;
            }
            let Some(end) = text.find("\r\n\r\n") else { continue };
            let wanted = text
                .to_ascii_lowercase()
                .lines()
                .find_map(|line| line.strip_prefix("content-length: ").and_then(|n| n.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            if text.len() >= end + 4 + wanted {
                break;
            }
        }
        stream.write_all(answer.as_bytes()).unwrap();
        text
    });
    (url, handle)
}

fn answer(status: &str, extra: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// A request goes to a server on this machine with its headers and body, and the status and body come back. Also run by a copy of
/// the test program whose PATH is empty.
pub(crate) fn a_loopback_server_is_reached() {
    let (url, seen) = serve(answer("200 OK", "Content-Type: application/json\r\n", r#"{"ok":true}"#));
    let request = HttpRequest {
        method: "POST",
        url: format!("{url}/v2/pipeline"),
        headers: vec![("X-Test-Key", "value-1".to_string()), ("Content-Type", "application/json".to_string())],
        body: Some(r#"{"requests":[]}"#.to_string()),
    };
    let reply = Builtin.http(&request).expect("an answer");
    assert_eq!((reply.status, reply.body.as_str()), (200, r#"{"ok":true}"#));
    let text = seen.join().unwrap();
    assert!(text.starts_with("POST /v2/pipeline HTTP/1.1\r\n"), "{text}");
    assert!(text.to_ascii_lowercase().contains("x-test-key: value-1\r\n"), "{text}");
    assert!(text.ends_with(r#"{"requests":[]}"#), "{text}");
}

#[test]
fn a_request_carries_its_headers_and_body_and_the_answer_comes_back() {
    a_loopback_server_is_reached();
}

#[test]
fn an_error_status_is_an_answer_and_a_redirect_is_returned() {
    let (url, seen) = serve(answer("403 Forbidden", "", "refused"));
    let request = HttpRequest { method: "GET", url: format!("{url}/x"), headers: Vec::new(), body: None };
    let reply = Builtin.http(&request).expect("an answer");
    assert_eq!((reply.status, reply.body.as_str()), (403, "refused"));
    seen.join().unwrap();

    let (url, seen) = serve(answer("302 Found", "Location: http://127.0.0.1:9/elsewhere\r\n", ""));
    let request = HttpRequest { method: "GET", url: format!("{url}/y"), headers: Vec::new(), body: None };
    let reply = Builtin.http(&request).expect("an answer");
    assert_eq!(reply.status, 302);
    seen.join().unwrap();
}

#[test]
fn a_server_that_is_gone_gives_an_error_that_names_a_cause() {
    let request = HttpRequest { method: "GET", url: "http://127.0.0.1:1/x".to_string(), headers: Vec::new(), body: None };
    let why = Builtin.http(&request).err().expect("an error");
    assert!(!why.is_empty(), "{why}");
}

#[cfg(unix)]
#[path = "../../storage/src/umask_child.rs"]
mod umask_child;

#[cfg(unix)]
#[test]
fn the_database_and_its_log_are_0600_under_umask_002() {
    use umask_child::{assert_private_tree, entry_names, under_umask_002};

    under_umask_002(module_path!(), "the_database_and_its_log_are_0600_under_umask_002", |base| {
        let folder = base.join("secrets");
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        let db = folder.join("secrets.sqlite.db");
        run(&db, &["CREATE TABLE IF NOT EXISTS t (a TEXT)", "INSERT INTO t (a) VALUES ('x')"]).unwrap();
        assert_eq!(entry_names(&folder), ["secrets.sqlite.db", "secrets.sqlite.db-wal"]);
        assert_private_tree(&folder);
        run(&db, &["INSERT INTO t (a) VALUES ('y')"]).unwrap();
        assert_eq!(entry_names(&folder), ["secrets.sqlite.db", "secrets.sqlite.db-wal"]);
        assert_private_tree(&folder);
    });
}

/// The token of a store goes over this client.
#[test]
fn it_follows_what_the_person_has_blocked() {
    azlin_trust::testing::follows_the_shared_config(module_path!(), "it_follows_what_the_person_has_blocked", || {
        super::agents().unreadable().is_none()
    });
}
