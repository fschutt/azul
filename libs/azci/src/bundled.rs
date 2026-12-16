//! How AzCI reaches a server and a local database without a program of the system: HTTPS in the program (`https.rs`) and SQLite in
//! turso (pure Rust, the same engine as the database of a run's measurements). A machine needs neither `curl` nor `sqlite3`.

use std::{
    fmt::Display,
    future::Future,
    path::Path,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use azlin_secrets::{HttpRequest, HttpResponse, Transport};
use turso::{params::Params, Builder, Value};

use crate::https;

/// The longest answer of a server that is read.
const LARGEST_ANSWER: u64 = 16 << 20;
/// The seconds a request to a server may take.
const REQUEST_SECONDS: u64 = 30;
/// How long a statement waits for another writer of the same file.
const WAIT_FOR_WRITER: Duration = Duration::from_secs(5);
/// How long the opening of a database file waits while another process of AzCI holds it: jobs that start together share the file
/// of the tools, and each holds it for the time of one call.
const WAIT_FOR_OPEN: Duration = Duration::from_secs(300);
/// The pause between two tries to open a file that is held.
const OPEN_PAUSE: Duration = Duration::from_millis(40);

/// Whether an error says that another process holds the file.
pub(crate) fn is_held(why: &str) -> bool {
    let lower = why.to_ascii_lowercase();
    lower.contains("locking error") || lower.contains("locked by another") || lower.contains("database is locked")
}

/// Opens a local database and waits while another process has the file.
fn open_local(name: &str) -> Result<turso::Database, String> {
    let began = std::time::Instant::now();
    loop {
        match block_on(Builder::new_local(name).build()) {
            Ok(database) => return Ok(database),
            Err(why) if is_held(&why.to_string()) && began.elapsed() < WAIT_FOR_OPEN => std::thread::sleep(OPEN_PAUSE),
            Err(why) => return Err(why.to_string()),
        }
    }
}

/// turso's IO is synchronous inside the process, so its futures complete without a reactor and a busy-polling `block_on` is enough.
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut context) {
            return out;
        }
        std::hint::spin_loop();
    }
}

/// The transport of AzCI: no program of the system.
pub struct Bundled;

/// A statement that returns rows (its text starts with one of these words); every other one is run for its effect.
fn returns_rows(sql: &str) -> bool {
    let word: String = sql.trim_start().chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    matches!(word.as_str(), "select" | "pragma" | "with" | "values" | "explain")
}

/// A value as `sqlite3 -list` prints it: NULL as an empty field.
fn shown(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Integer(n) => n.to_string(),
        Value::Real(x) => x.to_string(),
        Value::Text(text) => text.clone(),
        Value::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

impl Transport for Bundled {
    fn http(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let headers: Vec<(&str, String)> = request.headers.iter().map(|(name, value)| (*name, value.clone())).collect();
        let call = https::Call {
            method: request.method,
            url: &request.url,
            headers: &headers,
            body: request.body.as_deref().map(str::as_bytes),
            seconds: REQUEST_SECONDS,
            most: LARGEST_ANSWER,
            redirects: 0,
        };
        let reply = https::send(&call)?;
        Ok(HttpResponse { status: reply.status, body: String::from_utf8_lossy(&reply.body).into_owned() })
    }

    fn sqlite(&self, file: &Path, statements: &[String]) -> Result<Vec<String>, String> {
        let failed = |why: &dyn Display| format!("{}: {why}", file.display());
        let name = file.to_str().ok_or_else(|| failed(&"the path is not UTF-8"))?;
        let database = open_local(name).map_err(|e| failed(&e))?;
        let connection = database.connect().map_err(|e| failed(&e))?;
        // a failure to set the wait is not a failure of the statements
        let _ = connection.busy_timeout(WAIT_FOR_WRITER);
        let mut lines = Vec::new();
        for sql in statements {
            if returns_rows(sql) {
                let mut rows = block_on(connection.query(sql, Params::Positional(Vec::new()))).map_err(|e| failed(&e))?;
                while let Some(row) = block_on(rows.next()).map_err(|e| failed(&e))? {
                    let columns: Vec<String> = (0..row.column_count()).map(|i| row.get_value(i).map(|v| shown(&v)).unwrap_or_default()).collect();
                    lines.extend(columns.join("|").split('\n').map(str::to_string));
                }
            } else {
                block_on(connection.execute(sql, Params::Positional(Vec::new()))).map_err(|e| failed(&e))?;
            }
        }
        Ok(lines)
    }
}

#[cfg(test)]
#[path = "bundled_test.rs"]
mod tests;
