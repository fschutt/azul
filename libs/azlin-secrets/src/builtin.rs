//! The default transport: HTTPS and SQLite inside the program. HTTPS is ureq with the hybrid-only TLS policy of `azlin-tls`
//! and the certificate authorities the person has set for all programs of ours; SQLite is turso (pure Rust, the engine of the database of a run's measurements). A machine
//! reaches servers and the local file with this crate alone.

use std::{
    fmt::Display,
    future::Future,
    path::Path,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};

use azlin_tls::{
    agents::{connector, Agents},
    trust::Trust,
    ClientTls,
};
use turso::{params::Params, Builder, Value};
use ureq::unversioned::resolver::DefaultResolver;

use crate::{HttpRequest, HttpResponse, Transport};

/// The longest answer of a server that is read.
const LARGEST_ANSWER: u64 = 16 << 20;
/// The seconds a request to a server may take.
const REQUEST_SECONDS: u64 = 30;
/// The hosts whose key exchange group the connector remembers.
const TLS_MEMORY_HOSTS: usize = 16;
/// How long a statement waits for another writer of the same file.
const WAIT_FOR_WRITER: Duration = Duration::from_secs(5);
/// How long the opening of a database file waits while another process holds it: processes that start together share a file,
/// and each holds it for the time of one call.
const WAIT_FOR_OPEN: Duration = Duration::from_secs(300);
/// The pause between two tries to open a file that is held.
const OPEN_PAUSE: Duration = Duration::from_millis(40);

/// Whether an error says that another process holds the file.
pub fn is_held(why: &str) -> bool {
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

/// turso's IO is synchronous inside the process, so its futures complete when they are polled and a busy-polling `block_on` is
/// enough.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut context) {
            return out;
        }
        std::hint::spin_loop();
    }
}

/// HTTPS and SQLite in the program. A secret lives in a header or a statement in the memory of the program.
pub struct Builtin;

/// A statement that returns rows (its text starts with one of these words); every other one is run for its effect.
fn returns_rows(sql: &str) -> bool {
    let word: String = sql.trim_start().chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    matches!(word.as_str(), "select" | "pragma" | "with" | "values" | "explain")
}

/// A value as a line of the `sqlite3` shell shows it: NULL as an empty field.
fn shown(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Integer(n) => n.to_string(),
        Value::Real(x) => x.to_string(),
        Value::Text(text) => text.clone(),
        Value::Blob(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The agents of one request: the hybrid key exchange groups only, the authorities that count on this computer, redirects
/// returned as they are. The token of a store goes over these connections.
fn agents() -> Agents {
    Agents::following(Trust::of_this_person(), ClientTls::strict(), |tls| {
        let config = ureq::Agent::config_builder().tls_config(tls).http_status_as_error(false).max_redirects(0).build();
        ureq::Agent::with_parts(config, connector(TLS_MEMORY_HOSTS), DefaultResolver::default())
    })
}

impl Transport for Builtin {
    fn http(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        // Read for every request, so an authority that is blocked now counts no more from now on.
        let agents = agents();
        let url = request.url.as_str();
        let agent = agents.for_url(url);
        let timeout = Some(Duration::from_secs(REQUEST_SECONDS));
        let response = match request.method {
            "GET" | "HEAD" | "DELETE" => {
                let builder = match request.method {
                    "GET" => agent.get(url),
                    "HEAD" => agent.head(url),
                    _ => agent.delete(url),
                };
                let mut call = builder.config().timeout_global(timeout).build();
                for (name, value) in &request.headers {
                    call = call.header(*name, value.as_str());
                }
                call.call()
            }
            "POST" | "PUT" | "PATCH" => {
                let builder = match request.method {
                    "POST" => agent.post(url),
                    "PUT" => agent.put(url),
                    _ => agent.patch(url),
                };
                let mut call = builder.config().timeout_global(timeout).build();
                for (name, value) in &request.headers {
                    call = call.header(*name, value.as_str());
                }
                call.send(request.body.as_deref().unwrap_or("").as_bytes())
            }
            other => return Err(format!("a {other} request is sent as GET, HEAD, DELETE, POST, PUT or PATCH")),
        }
        .map_err(|why| agents.describe(url, &why))?;
        let status = response.status().as_u16();
        let body = if request.method == "HEAD" {
            Vec::new()
        } else {
            response
                .into_body()
                .into_with_config()
                .limit(LARGEST_ANSWER)
                .read_to_vec()
                .map_err(|why| format!("the answer is read up to {LARGEST_ANSWER} bytes: {why}"))?
        };
        Ok(HttpResponse { status, body: String::from_utf8_lossy(&body).into_owned() })
    }

    fn sqlite(&self, file: &Path, statements: &[String]) -> Result<Vec<String>, String> {
        let failed = |why: &dyn Display| format!("{}: {why}", file.display());
        make_private_files(file).map_err(|e| failed(&e))?;
        let name = file.to_str().ok_or_else(|| failed(&"the path is UTF-8 text only"))?;
        let database = open_local(name).map_err(|e| failed(&e))?;
        let connection = database.connect().map_err(|e| failed(&e))?;
        // a failure to set the wait leaves the statements as they are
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

/// Makes the database file and its write-ahead log (`<file>-wal`) before the engine opens them, each empty
/// and for this user alone when it is missing (`rw-------` on Unix, whatever the umask is). The engine makes a
/// missing log with the umask of the process, and the log holds recent content of the database. A file that
/// is there stays as it is.
fn make_private_files(file: &Path) -> std::io::Result<()> {
    let mut log = file.as_os_str().to_os_string();
    log.push("-wal");
    for name in [file.to_path_buf(), std::path::PathBuf::from(log)] {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(name)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "builtin_test.rs"]
pub(crate) mod tests;
