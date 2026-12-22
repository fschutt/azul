//! A stand-in for Turso under a node's control poll (the audit of the owner's edge cases, E3): the
//! part of Hrana over HTTP a node's [`Control`](crate::s3d::control::Control) sends
//! (`POST /v2/pipeline`, a pipeline of `execute` requests ending with `close`), answered from an
//! in-memory SQLite that holds `schema/control.sql`, on a loopback port. A test makes the rows a
//! poll reads with plain SQL (`exec`), commits a revocation while the node is not looking, and cuts
//! the node off (`answer(false)`): the connection is accepted and dropped, as a path that carries
//! nothing does. The poll under test is the production one: the real client (`ControlClient`), the
//! real statements, the real snapshot and install.
//!
//! What it leaves out, as azctl's own stand-in (`azctl::localdb`, which azinit cannot use) says of
//! itself: no streams between requests (every pipeline answers whole), no `batch` (the poll sends
//! none), no tokens.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::types::{Value as SqlValue, ValueRef};
use serde_json::{json, Value as J};

/// The schema the control database holds (`azctl ctl init` applies it).
const CONTROL_SQL: &str = include_str!("../../../../../schema/control.sql");

/// What the server thread and the test share.
struct Shared {
    conn: Mutex<rusqlite::Connection>,
    /// False: a connection is accepted and dropped without a word (a path that carries nothing).
    answering: AtomicBool,
    /// Every statement a pipeline ran, in order: how many polls read what.
    ran: Mutex<Vec<String>>,
    stop: AtomicBool,
}

/// The stand-in: a loopback server and its database.
pub(crate) struct FakeTurso {
    shared: Arc<Shared>,
    url: String,
    addr: std::net::SocketAddr,
}

impl FakeTurso {
    /// A server on a free loopback port over an empty control database.
    pub(crate) fn start() -> FakeTurso {
        let conn = rusqlite::Connection::open_in_memory().expect("an in-memory database");
        conn.execute_batch(CONTROL_SQL).expect("control.sql");
        let shared = Arc::new(Shared {
            conn: Mutex::new(conn),
            answering: AtomicBool::new(true),
            ran: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let addr = listener.local_addr().expect("its address");
        let theirs = shared.clone();
        std::thread::spawn(move || {
            for sock in listener.incoming() {
                if theirs.stop.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(sock) = sock else { continue };
                let shared = theirs.clone();
                std::thread::spawn(move || serve(sock, &shared));
            }
        });
        FakeTurso {
            shared,
            url: format!("http://{addr}"),
            addr,
        }
    }

    /// The base URL a `ControlClient` is made for.
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// Runs `sql` on the database (a test's own rows, or the write another request commits).
    pub(crate) fn exec(&self, sql: &str) {
        self.shared
            .conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .execute_batch(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// Whether requests are answered (`false`: the node is cut off from the database).
    pub(crate) fn answer(&self, on: bool) {
        self.shared.answering.store(on, Ordering::SeqCst);
    }

    /// How many statements containing `needle` the server ran.
    pub(crate) fn ran(&self, needle: &str) -> usize {
        self.shared
            .ran
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|s| s.contains(needle))
            .count()
    }
}

impl Drop for FakeTurso {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // the accept loop is blocked: one connection wakes it to see the flag
        let _ = TcpStream::connect(self.addr);
    }
}

/// One connection: a request read whole, a pipeline run, the answer written, the connection closed.
fn serve(mut sock: TcpStream, shared: &Shared) {
    if !shared.answering.load(Ordering::SeqCst) {
        return;
    }
    let _ = sock.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let (body_at, len) = loop {
        let Ok(n) = sock.read(&mut chunk) else { return };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            break (end + 4, len);
        }
    };
    while buf.len() < body_at + len {
        let Ok(n) = sock.read(&mut chunk) else { return };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let answer = pipeline(shared, &buf[body_at..body_at + len]).to_string();
    let reply = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
        answer.len()
    );
    let _ = sock.write_all(reply.as_bytes());
    let _ = sock.shutdown(Shutdown::Both);
}

/// The pipeline `body` run: each `execute` by itself (a failed one answers its error and the rest
/// go on, as a pipeline does), `close` last.
fn pipeline(shared: &Shared, body: &[u8]) -> J {
    let request: J = serde_json::from_slice(body).unwrap_or_default();
    let conn = shared.conn.lock().unwrap_or_else(PoisonError::into_inner);
    let mut results = Vec::new();
    for r in request["requests"].as_array().cloned().unwrap_or_default() {
        results.push(match r["type"].as_str() {
            Some("execute") => {
                let sql = r["stmt"]["sql"].as_str().unwrap_or_default().to_string();
                shared
                    .ran
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(sql);
                match execute(&conn, &r["stmt"]) {
                    Ok(result) => {
                        json!({"type": "ok", "response": {"type": "execute", "result": result}})
                    }
                    Err(message) => json!({"type": "error", "error": {"message": message}}),
                }
            }
            _ => json!({"type": "ok", "response": {"type": "close"}}),
        });
    }
    json!({ "results": results })
}

/// One statement with its arguments, as Hrana answers it.
fn execute(conn: &rusqlite::Connection, stmt: &J) -> Result<J, String> {
    let sql = stmt["sql"].as_str().unwrap_or_default();
    let mut st = conn.prepare(sql).map_err(|e| e.to_string())?;
    for (i, a) in stmt["args"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        st.raw_bind_parameter(i + 1, to_sql(a))
            .map_err(|e| e.to_string())?;
    }
    let cols: Vec<String> = st.column_names().into_iter().map(String::from).collect();
    let before = conn.total_changes();
    let mut out = Vec::new();
    {
        let mut rows = st.raw_query();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let mut values = Vec::with_capacity(cols.len());
            for i in 0..cols.len() {
                values.push(to_json(row.get_ref(i).map_err(|e| e.to_string())?));
            }
            out.push(J::Array(values));
        }
    }
    let changed = if conn.total_changes() > before {
        conn.changes()
    } else {
        0
    };
    Ok(json!({
        "cols": cols.iter().map(|c| json!({ "name": c })).collect::<Vec<_>>(),
        "rows": out,
        "affected_row_count": changed,
        "last_insert_rowid": J::Null,
    }))
}

/// A Hrana argument as SQLite's value.
fn to_sql(v: &J) -> SqlValue {
    match v["type"].as_str() {
        Some("integer") => v["value"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .or_else(|| v["value"].as_i64())
            .map_or(SqlValue::Null, SqlValue::Integer),
        Some("float") => v["value"].as_f64().map_or(SqlValue::Null, SqlValue::Real),
        Some("text") => SqlValue::Text(v["value"].as_str().unwrap_or_default().to_string()),
        Some("blob") => v["base64"]
            .as_str()
            .and_then(azlin_proto::b64_decode)
            .map_or(SqlValue::Null, SqlValue::Blob),
        _ => SqlValue::Null,
    }
}

/// SQLite's value as a Hrana one.
fn to_json(v: ValueRef<'_>) -> J {
    match v {
        ValueRef::Null => json!({ "type": "null" }),
        ValueRef::Integer(i) => json!({ "type": "integer", "value": i.to_string() }),
        ValueRef::Real(f) => json!({ "type": "float", "value": f }),
        ValueRef::Text(t) => json!({ "type": "text", "value": String::from_utf8_lossy(t) }),
        ValueRef::Blob(b) => json!({ "type": "blob", "base64": azlin_proto::b64(b) }),
    }
}
