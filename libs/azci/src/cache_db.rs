//! The Turso database behind cache.azlin.io, for the one command that writes it (`azci cache store`): statements go in, rows come
//! out, over HTTPS to `/v2/pipeline`. The token is held in memory only; it is in no message, no log and no error text, and every
//! error line says what failed without the address of a token.

use azlin_secrets::Zeroizing;
use serde_json::{json, Value};

use crate::https::{self, Call};

/// One request takes at most this long, connect to last byte.
const REQUEST_SECONDS: u64 = 60;
/// An answer of the database is at most this long; the rows `azci cache store` reads are small.
const MOST_ANSWER_BYTES: u64 = 16 << 20;
/// Statements in one request.
pub const MOST_STATEMENTS: usize = 64;

/// The value of a parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arg {
    Int(i64),
    Text(String),
    Blob(Vec<u8>),
}

impl Arg {
    pub fn text(text: &str) -> Arg {
        Arg::Text(text.to_string())
    }

    fn to_json(&self) -> Value {
        match self {
            Arg::Int(n) => json!({ "type": "integer", "value": n.to_string() }),
            Arg::Text(t) => json!({ "type": "text", "value": t }),
            Arg::Blob(b) => json!({ "type": "blob", "base64": base64(b) }),
        }
    }
}

/// A value in a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    Null,
    Int(i64),
    Text(String),
    Blob(Vec<u8>),
}

impl Cell {
    pub fn int(&self) -> i64 {
        match self {
            Cell::Int(n) => *n,
            Cell::Text(t) => t.parse().unwrap_or(0),
            _ => 0,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Cell::Text(t) => t.clone(),
            Cell::Int(n) => n.to_string(),
            _ => String::new(),
        }
    }
}

/// A statement with its parameters (`?1`, `?2`, ...).
#[derive(Clone, Debug)]
pub struct Stmt {
    pub sql: String,
    pub args: Vec<Arg>,
}

impl Stmt {
    pub fn new(sql: &str, args: Vec<Arg>) -> Stmt {
        Stmt { sql: sql.to_string(), args }
    }
}

/// What one statement answered, with the rows the database says it read and wrote (where it says: a database that does not is
/// counted by the rows that came back and the rows changed).
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub rows: Vec<Vec<Cell>>,
    pub rows_read: u64,
    pub rows_written: u64,
}

#[cfg(test)]
impl Answer {
    /// The value of the first column of the first row, when there is one.
    pub fn first(&self) -> Option<&Cell> {
        self.rows.first().and_then(|row| row.first())
    }
}

/// The database: its address and a token. The token is the read-write one when this writes, and never printed.
pub struct Db {
    url: String,
    token: Zeroizing<String>,
    pub seconds: u64,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db").field("url", &self.url).field("token", &"(hidden)").finish()
    }
}

/// `libsql://x.turso.io` is `https://x.turso.io`; an address on this machine (the fake) stays as it is.
pub fn server_of(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_prefix("libsql://").map_or_else(|| url.to_string(), |rest| format!("https://{rest}"));
    let local = url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:");
    if !url.starts_with("https://") && !local {
        return Err("the address of the database is not https (a database on this machine is http://127.0.0.1:PORT)".to_string());
    }
    if url.len() > 512 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("the address of the database is not an address".to_string());
    }
    Ok(url)
}

impl Db {
    pub fn new(url: &str, token: &str) -> Result<Db, String> {
        let token = token.trim();
        if token.is_empty() || token.len() > 4096 || token.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err("the token of the database is empty or is not a token".to_string());
        }
        Ok(Db { url: server_of(url)?, token: Zeroizing::new(token.to_string()), seconds: REQUEST_SECONDS })
    }

    /// Runs the statements in order, each on its own. The first that fails ends the run and is the error.
    pub fn run(&self, statements: &[Stmt]) -> Result<Vec<Answer>, String> {
        if statements.len() > MOST_STATEMENTS {
            return Err(format!("{} statements in one request (at most {MOST_STATEMENTS})", statements.len()));
        }
        let mut requests: Vec<Value> = statements
            .iter()
            .map(|s| json!({ "type": "execute", "stmt": { "sql": s.sql, "args": s.args.iter().map(Arg::to_json).collect::<Vec<_>>() } }))
            .collect();
        requests.push(json!({ "type": "close" }));
        let body = json!({ "requests": requests }).to_string();
        let url = format!("{}/v2/pipeline", self.url);
        let headers = [("Authorization", format!("Bearer {}", self.token.as_str())), ("Content-Type", "application/json".to_string())];
        let call = Call { method: "POST", url: &url, headers: &headers, body: Some(body.as_bytes()), seconds: self.seconds, most: MOST_ANSWER_BYTES, redirects: 0 };
        let reply = https::send(&call).map_err(|why| format!("the database did not answer: {why}"))?;
        if reply.status == 401 || reply.status == 403 {
            return Err(format!("the database refused the token (status {})", reply.status));
        }
        if reply.status != 200 {
            return Err(format!("the database answered status {}", reply.status));
        }
        let value: Value = serde_json::from_slice(&reply.body).map_err(|e| format!("the answer of the database is not JSON: {e}"))?;
        let results = value["results"].as_array().ok_or("the answer of the database has no results")?;
        let mut answers = Vec::new();
        for (at, result) in results.iter().take(statements.len()).enumerate() {
            if result["type"].as_str() != Some("ok") {
                let why = result["error"]["message"].as_str().unwrap_or("an error without a message");
                return Err(format!("statement {} ({}): {why}", at + 1, first_words(&statements[at].sql)));
            }
            answers.push(answer_of(&result["response"]["result"]));
        }
        if answers.len() != statements.len() {
            return Err(format!("the database answered {} of {} statements", answers.len(), statements.len()));
        }
        Ok(answers)
    }

    /// One statement.
    pub fn one(&self, sql: &str, args: Vec<Arg>) -> Result<Answer, String> {
        let mut answers = self.run(&[Stmt::new(sql, args)])?;
        answers.pop().ok_or_else(|| "the database answered no statement".to_string())
    }
}

fn first_words(sql: &str) -> String {
    sql.split_whitespace().take(4).collect::<Vec<_>>().join(" ")
}

fn answer_of(result: &Value) -> Answer {
    let rows: Vec<Vec<Cell>> = result["rows"]
        .as_array()
        .map(|rows| rows.iter().map(|row| row.as_array().map(|cells| cells.iter().map(cell_of).collect()).unwrap_or_default()).collect())
        .unwrap_or_default();
    let changed = result["affected_row_count"].as_u64().unwrap_or(0);
    let rows_read = result["rows_read"].as_u64().unwrap_or(rows.len() as u64);
    let rows_written = result["rows_written"].as_u64().unwrap_or(changed);
    Answer { rows, rows_read, rows_written }
}

fn cell_of(cell: &Value) -> Cell {
    match cell["type"].as_str() {
        Some("integer") => Cell::Int(cell["value"].as_str().and_then(|v| v.parse().ok()).unwrap_or(0)),
        Some("text") => Cell::Text(cell["value"].as_str().unwrap_or("").to_string()),
        Some("blob") => Cell::Blob(cell["base64"].as_str().and_then(unbase64).unwrap_or_default()),
        _ => Cell::Null,
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding, the form of a blob parameter.
pub fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of base64 text, with or without padding; `None` for a character outside the alphabet.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0u32);
    for c in text.trim_end_matches('=').bytes() {
        let value = ALPHABET.iter().position(|a| *a == c)? as u32;
        bits = (bits << 6) | value;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push(((bits >> have) & 0xff) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "cache_db_test.rs"]
mod tests;
