//! How the servers and the local database are reached.

use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    thread,
};

/// An HTTP request. Its headers and body can hold a token or a value, so it has no `Debug`.
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<String>,
}

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// An app on a system without `curl` or `sqlite3` brings its own.
pub trait Transport: Send + Sync {
    /// Sends a request. An answer with an error status is an answer; `Err` is no answer.
    /// Redirects are not followed.
    fn http(&self, request: &HttpRequest) -> Result<HttpResponse, String>;

    /// Runs the statements in order on the SQLite file, stopping at the first that fails,
    /// and returns the lines of the output. Every query here selects one column.
    fn sqlite(&self, file: &Path, statements: &[String]) -> Result<Vec<String>, String>;
}

/// The system's `curl` and `sqlite3`. Everything that can be secret goes to them on stdin,
/// never on their command line.
pub struct Programs;

/// A quoted string of a curl config file.
fn quoted(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    format!("\"{escaped}\"")
}

/// Runs a program with `input` on its stdin and returns its stdout.
fn pipe(mut command: Command, input: String) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    let mut stdin = child.stdin.take().ok_or_else(|| format!("{name}: no stdin"))?;
    let writer = thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().map_err(|e| format!("{name}: {e}"))?;
    let _ = writer.join();
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("{name}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

impl Transport for Programs {
    fn http(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let mut config = format!(
            "url = {}\nrequest = {}\n",
            quoted(&request.url),
            quoted(request.method)
        );
        for (name, value) in &request.headers {
            config.push_str(&format!("header = {}\n", quoted(&format!("{name}: {value}"))));
        }
        if let Some(body) = &request.body {
            config.push_str(&format!("data-raw = {}\n", quoted(body)));
        }
        let mut curl = Command::new("curl");
        // --disable first: no ~/.curlrc changes what is sent or logged
        curl.args(["--disable", "--silent", "--show-error", "--max-time", "30"])
            .args(["--write-out", "\n%{http_code}", "--config", "-"]);
        let out = pipe(curl, config)?;
        let (body, status) = out.rsplit_once('\n').ok_or("curl gave no status")?;
        Ok(HttpResponse {
            status: status.trim().parse().map_err(|_| "curl gave no status")?,
            body: body.to_string(),
        })
    }

    fn sqlite(&self, file: &Path, statements: &[String]) -> Result<Vec<String>, String> {
        let mut sqlite = Command::new("sqlite3");
        // -init /dev/null: no ~/.sqliterc changes the output; wait for another writer
        sqlite
            .args(["-init", "/dev/null", "-batch", "-bail", "-noheader", "-list"])
            .args(["-cmd", ".timeout 5000"])
            .arg(file);
        let sql: String = statements.iter().map(|s| format!("{s};\n")).collect();
        Ok(pipe(sqlite, sql)?.lines().map(str::to_string).collect())
    }
}
