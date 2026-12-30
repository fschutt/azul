//! A hand-rolled Hrana-over-HTTP client (libSQL / Turso wire protocol, `POST /v2/pipeline`, JSON), §4.6.
//!
//! The HTTP transport is pluggable (`HttpPost`): reqwest on the node and in `ctl`, `fetch` in a Worker.
//! Every call is one self-contained pipeline that ends with `close`, so no baton is carried between
//! requests. Transactions use Hrana's `batch` with step conditions, so a failed statement rolls back.

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{b64, b64_decode};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Integer(i64),
    Float(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Value::Null => json!({"type": "null"}),
            Value::Integer(i) => json!({"type": "integer", "value": i.to_string()}),
            Value::Float(f) => json!({"type": "float", "value": f}),
            Value::Text(s) => json!({"type": "text", "value": s}),
            Value::Blob(b) => json!({"type": "blob", "base64": b64(b)}),
        }
    }

    /// A value as the wire says it; a value that does not read is [`Value::Null`] here - see
    /// [`Value::try_from_json`], which the client reads answers with.
    pub fn from_json(v: &serde_json::Value) -> Value {
        Value::try_from_json(v).unwrap_or(Value::Null)
    }

    /// A value as the wire says it: none when its type is unknown or its payload does not read
    /// (an integer that is no number, a blob that is no base64). A value that does not read is an
    /// answer that does not read, never a NULL (REVIEW28 X-AR3-N7).
    pub fn try_from_json(v: &serde_json::Value) -> Option<Value> {
        match v.get("type").and_then(|t| t.as_str()) {
            Some("null") => Some(Value::Null),
            Some("integer") => v
                .get("value")
                .and_then(|x| {
                    x.as_str()
                        .and_then(|s| s.parse().ok())
                        .or_else(|| x.as_i64())
                })
                .map(Value::Integer),
            Some("float") => v.get("value").and_then(|x| x.as_f64()).map(Value::Float),
            Some("text") => v
                .get("value")
                .and_then(|x| x.as_str())
                .map(|s| Value::Text(s.to_string())),
            Some("blob") => v
                .get("base64")
                .and_then(|x| x.as_str())
                .and_then(b64_decode)
                .map(Value::Blob),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Integer(i) => Some(*i),
            Value::Float(f) => Some(*f as i64),
            Value::Text(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> bool {
        self.as_i64().unwrap_or(0) != 0
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
}

/// The unit types are SQL integers: a size in bytes, a span in seconds, milliseconds or days, a
/// time in unix seconds (ARCH27 RF8).
impl From<crate::units::ByteSize> for Value {
    fn from(v: crate::units::ByteSize) -> Self {
        Value::Integer(v.to_i64())
    }
}

impl From<crate::units::Secs> for Value {
    fn from(v: crate::units::Secs) -> Self {
        Value::Integer(v.to_i64())
    }
}

impl From<crate::units::Millis> for Value {
    fn from(v: crate::units::Millis) -> Self {
        Value::Integer(i64::try_from(v.get()).unwrap_or(i64::MAX))
    }
}

impl From<crate::units::Days> for Value {
    fn from(v: crate::units::Days) -> Self {
        Value::Integer(v.to_i64())
    }
}

impl<C: crate::units::Clock> From<crate::units::UnixSecs<C>> for Value {
    fn from(v: crate::units::UnixSecs<C>) -> Self {
        Value::Integer(v.get())
    }
}

impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Integer(v)
    }
}
impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Value::Integer(v as i64)
    }
}
impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Value::Integer(v as i64)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Integer(v as i64)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Text(v.to_string())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Text(v)
    }
}
impl From<Vec<u8>> for Value {
    fn from(v: Vec<u8>) -> Self {
        Value::Blob(v)
    }
}
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map(Into::into).unwrap_or(Value::Null)
    }
}

/// `args!["a", 1, None::<i64>]`
#[macro_export]
macro_rules! args {
    ($($x:expr),* $(,)?) => { vec![$($crate::hrana::Value::from($x)),*] };
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub sql: String,
    pub args: Vec<Value>,
}

impl Stmt {
    pub fn new(sql: impl Into<String>, args: Vec<Value>) -> Self {
        Stmt {
            sql: sql.into(),
            args,
        }
    }
    fn to_json(&self) -> serde_json::Value {
        json!({"sql": self.sql, "args": self.args.iter().map(Value::to_json).collect::<Vec<_>>()})
    }
}

#[derive(Debug, Clone, Default)]
pub struct Rows {
    pub cols: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub affected_rows: u64,
    pub last_insert_rowid: Option<i64>,
}

impl Rows {
    pub fn col(&self, name: &str) -> Option<usize> {
        self.cols.iter().position(|c| c == name)
    }
    pub fn iter(&self) -> impl Iterator<Item = Row<'_>> {
        self.rows.iter().map(move |r| Row {
            cols: &self.cols,
            values: r,
        })
    }
    pub fn first(&self) -> Option<Row<'_>> {
        self.iter().next()
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Row<'a> {
    pub cols: &'a [String],
    pub values: &'a [Value],
}

/// Why a column does not read as the code needs it (REVIEW28 X-AR3-N7): the typed accessors
/// ([`Row::int`], [`Row::text`], [`Row::flag`], [`Row::bytes`], [`Row::opt_int`],
/// [`Row::opt_text`]) say it where the lenient ones ([`Row::i64`], [`Row::str`], [`Row::bool`],
/// [`Row::blob`]) default it to 0, "", false or no bytes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ColumnError {
    /// The row has no such column: the query and the table disagree (the table is behind).
    #[error("column {0} is not in the row")]
    Missing(String),
    /// The column is NULL where the code needs a value.
    #[error("column {0} is null")]
    Null(String),
    /// The column holds another kind of value than the code reads.
    #[error("column {col} holds {found}, not {want}")]
    Type {
        col: String,
        want: &'static str,
        found: &'static str,
    },
}

impl Value {
    /// What kind of value this is, in a word (for [`ColumnError::Type`]).
    pub fn kind_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Integer(_) => "an integer",
            Value::Float(_) => "a float",
            Value::Text(_) => "text",
            Value::Blob(_) => "a blob",
        }
    }
}

impl<'a> Row<'a> {
    /// Column `name` of the row; an error when the row has no such column. Unlike
    /// [`Row::get`] it does not make a missing column a NULL.
    pub fn column(&self, name: &str) -> Result<&'a Value, ColumnError> {
        self.cols
            .iter()
            .position(|c| c == name)
            .and_then(|i| self.values.get(i))
            .ok_or_else(|| ColumnError::Missing(name.to_string()))
    }

    fn mismatch(name: &str, want: &'static str, found: &Value) -> ColumnError {
        match found {
            Value::Null => ColumnError::Null(name.to_string()),
            other => ColumnError::Type {
                col: name.to_string(),
                want,
                found: other.kind_name(),
            },
        }
    }

    /// An integer column that must hold a number: a stored integer, a whole float, or text that
    /// is one (SQLite keeps a number in a text column as text). NULL, a missing column and
    /// anything else are errors, never 0.
    pub fn int(&self, name: &str) -> Result<i64, ColumnError> {
        match self.column(name)? {
            Value::Integer(i) => Ok(*i),
            Value::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e18 => {
                Ok(*f as i64)
            }
            Value::Text(s) => s
                .trim()
                .parse::<i64>()
                .map_err(|_| Self::mismatch(name, "an integer", &Value::Text(String::new()))),
            other => Err(Self::mismatch(name, "an integer", other)),
        }
    }

    /// [`Row::int`] for a column that may be NULL: `None` for NULL, an error for a missing
    /// column or a value that is no integer.
    pub fn opt_int(&self, name: &str) -> Result<Option<i64>, ColumnError> {
        match self.column(name)? {
            Value::Null => Ok(None),
            _ => self.int(name).map(Some),
        }
    }

    /// A text column that must hold text. NULL, a missing column and a value of another kind are
    /// errors, never "".
    pub fn text(&self, name: &str) -> Result<String, ColumnError> {
        match self.column(name)? {
            Value::Text(s) => Ok(s.clone()),
            other => Err(Self::mismatch(name, "text", other)),
        }
    }

    /// [`Row::text`] for a column that may be NULL.
    pub fn opt_text(&self, name: &str) -> Result<Option<String>, ColumnError> {
        match self.column(name)? {
            Value::Null => Ok(None),
            _ => self.text(name).map(Some),
        }
    }

    /// A flag column (0 or 1; any other number is true, as SQLite's own tests have it) that must
    /// hold one. NULL, a missing column and a value that is no integer are errors, never false.
    pub fn flag(&self, name: &str) -> Result<bool, ColumnError> {
        self.int(name).map(|i| i != 0)
    }

    /// A bytes column: a blob, or text that is base64 (a signature kept as text). NULL, a missing
    /// column, text that is no base64 and any other kind are errors, never no bytes.
    pub fn bytes(&self, name: &str) -> Result<Vec<u8>, ColumnError> {
        match self.column(name)? {
            Value::Blob(b) => Ok(b.clone()),
            Value::Text(s) => b64_decode(s)
                .ok_or_else(|| Self::mismatch(name, "bytes", &Value::Text(String::new()))),
            other => Err(Self::mismatch(name, "bytes", other)),
        }
    }

    pub fn get(&self, name: &str) -> &'a Value {
        static NULL: Value = Value::Null;
        self.cols
            .iter()
            .position(|c| c == name)
            .and_then(|i| self.values.get(i))
            .unwrap_or(&NULL)
    }
    pub fn i64(&self, name: &str) -> i64 {
        self.get(name).as_i64().unwrap_or(0)
    }
    pub fn opt_i64(&self, name: &str) -> Option<i64> {
        self.get(name).as_i64()
    }
    pub fn str(&self, name: &str) -> String {
        match self.get(name) {
            Value::Text(s) => s.clone(),
            Value::Integer(i) => i.to_string(),
            Value::Float(f) => f.to_string(),
            _ => String::new(),
        }
    }
    pub fn opt_str(&self, name: &str) -> Option<String> {
        match self.get(name) {
            Value::Null => None,
            Value::Text(s) => Some(s.clone()),
            Value::Integer(i) => Some(i.to_string()),
            Value::Float(f) => Some(f.to_string()),
            Value::Blob(b) => Some(b64(b)),
        }
    }
    pub fn bool(&self, name: &str) -> bool {
        self.get(name).as_bool()
    }
    pub fn blob(&self, name: &str) -> Vec<u8> {
        match self.get(name) {
            Value::Blob(b) => b.clone(),
            Value::Text(s) => b64_decode(s).unwrap_or_default(),
            _ => Vec::new(),
        }
    }
}

/// How [`Client::transaction`] begins: with the write lock (see there).
pub const BEGIN: &str = "BEGIN IMMEDIATE";

#[derive(Debug, thiserror::Error)]
pub enum HranaError {
    #[error("transport: {0}")]
    Transport(String),
    /// The database's front answered an error of its own (4xx, 5xx). An answer of another class
    /// (a redirect, an informational one) is no answer of the database: [`HranaError::Protocol`].
    #[error("http {0}: {1}")]
    Http(u16, String),
    /// A statement failed. Alone, or in a transaction (rolled back with everything), nothing
    /// was written; in a pipeline of several independent statements it is [`HranaError::Partial`].
    #[error("statement failed: {0} (in: {1})")]
    Stmt(String, String),
    /// A statement of a pipeline of independent statements ([`Client::execute_many`]) failed:
    /// the others ran on their own, whatever came before or after it (a Hrana pipeline goes on
    /// after an error), so the call as a whole may have written (REVIEW28 X-AR3-NA1). `at` is
    /// the first statement that failed, `of` how many there were.
    #[error("statement {at} of {of} failed, the others ran on their own: {cause}")]
    Partial {
        at: usize,
        of: usize,
        cause: Box<HranaError>,
    },
    #[error("bad response: {0}")]
    Protocol(String),
    /// A statement that names a table of another database than the handle's (ARCH29 9.12.3): refused by the guard of a
    /// [`crate::dbs::Handle`] before anything was sent, so nothing was written and a retry changes nothing.
    #[error("wrong database: {table} lives in {home}, not in {handle}: nothing was sent")]
    WrongDatabase {
        table: String,
        home: &'static str,
        handle: &'static str,
    },
}

/// The schema epoch this build writes and expects: `schema_meta`'s `epoch` after `azctl schema
/// apply` (azctl's `ctl/schema.rs` explains what an epoch is). The token server's tick and the
/// nodes compare the database's with it (REVIEW28 X-AR3-N6); azctl's `EPOCH` is this.
pub const SCHEMA_EPOCH: i64 = 1;

/// The schema version this build writes and expects: `schema_meta`'s `version` after `azctl
/// schema apply`. Bump it with every change of control.sql (the steps are in azctl's
/// `ctl/schema.rs`); azctl's `VERSION` is this one, so the server that compares a database with
/// it and the tool that migrates the database to it cannot disagree. Version 3 is the one schema
/// batch of round 30 (ARCH28 Q35: the receipts, the signed `bucket_frozen`, the key of
/// `canary_runs`, `drives`' version and MAC, an id of `nodes` that is never reused). Version 4 is the restore latch
/// (ARCH31-4R: `restore_outcomes`, the leader's signed report columns, two indexes of `restore_requests`). Version 5 is the
/// private databases (ARCH31-4P, ARCH29 9.12): the schema in five files, five new tables, three new columns. Version 6 is
/// the credits: ten new tables in `accounts` and `biz`. Version 7 is the seals of the money rows and the closings: three
/// new columns, three new tables. Version 8 was one table of `biz` that version 9 takes away again. Version 9 is the
/// end of an order by hand: `ended_orders` in `biz`, `drive_time` in `accounts`, and what a bucket held in `ctl` (`bucket_fill`).
/// Version 10 is the links between the servers: `nodes.mesh_id`. Version 11 is `drives.had_recovery_key`. Version 12
/// is what the root key says about a map key (`map_keys.cluster`, `uses`, `lowest`), and `node_status.map_hash`. Version 13
/// is a file for each of the eight databases, and what a server says about itself under its signature (`node_status.facts`, `sig`).
pub const SCHEMA_VERSION: i64 = 13;

/// The answer of a read of a table an older database may lack (REVIEW28 X-AR3-N6, ARCH28 RF14
/// step 5): found, absent - the table is not there, so no row of it was ever written - or
/// failed. The site chooses what absent means and says why in a line; only a read for display or
/// a sweep of what only grows may go on without the table, never a guard, a limit, a kept answer
/// or a secret: the schema being behind is the tick's to say, and a decision reads it as an error.
pub fn optional_table(r: Result<Rows, HranaError>) -> crate::outcome::Read<Rows> {
    use crate::outcome::Read;
    match r {
        Ok(rows) => Read::Found(rows),
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => Read::Absent,
        Err(e) => Read::Failed(e.to_string()),
    }
}

/// What a statement's error is, read from the engine's own words in this one place (REVIEW28
/// X-AR3-NA3): a caller asks [`HranaError::kind`] and never searches the message for English,
/// so a change of the engine's wording is one edit and one test, not sixty arms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StmtKind {
    /// `no such table: x`: the schema is behind the code.
    NoSuchTable,
    /// `no such column: x` (or an insert naming one the table lacks): likewise.
    NoSuchColumn,
    /// `duplicate column name: x`: an `alter table ... add column` another writer did first.
    DuplicateColumn,
    /// A UNIQUE or PRIMARY KEY constraint: the row is there already.
    Unique,
    /// `database is locked` (SQLITE_BUSY, a checkpoint or another writer holds the write slot) and
    /// its sibling `database table is locked`: the statement was refused before it looked at its
    /// rows, so nothing is judged and the same statement may work a moment later (RF13).
    Busy,
    /// `database or disk is full` (SQLITE_FULL): the engine could not write, whatever the row (a
    /// full disk judged nothing about the payload; X-DELTA-NODE-DATA-14).
    Full,
    /// `attempt to write a readonly database` (SQLITE_READONLY): the database, or the disk under
    /// it, is read-only now - a replica, a remounted volume - and the same statement works again
    /// when it is not.
    ReadOnly,
    /// The engine's I/O failed: `disk I/O error` (SQLITE_IOERR), `unable to open database file`
    /// (SQLITE_CANTOPEN), `database disk image is malformed` (SQLITE_CORRUPT), `file is not a
    /// database` (SQLITE_NOTADB). The disk under the database is at fault, not the row; a write
    /// that hit it may or may not have reached the disk.
    Io,
    /// `not authorized` (SQLITE_AUTH), `access permission denied` (SQLITE_PERM): the token may not
    /// do this to this table. A person has to act; the payload is fine.
    Auth,
    /// Any other statement error: another constraint, a syntax error. The statement itself was
    /// judged and refused.
    Other,
}

impl StmtKind {
    /// The kind of an engine's message (SQLite's, as sqld and Turso pass it on).
    pub fn of_message(msg: &str) -> StmtKind {
        let m = msg.to_ascii_lowercase();
        if m.contains("no such table") {
            StmtKind::NoSuchTable
        } else if m.contains("no such column") || m.contains("has no column named") {
            StmtKind::NoSuchColumn
        } else if m.contains("duplicate column name") {
            StmtKind::DuplicateColumn
        } else if m.contains("unique constraint failed") || m.contains("primary key must be unique")
        {
            StmtKind::Unique
        } else if m.contains("database is locked")
            || m.contains("database table is locked")
            || m.contains("sqlite_busy")
            || m.contains("sqlite_locked")
        {
            StmtKind::Busy
        } else if m.contains("database or disk is full") || m.contains("sqlite_full") {
            StmtKind::Full
        } else if m.contains("readonly database")
            || m.contains("read-only database")
            || m.contains("sqlite_readonly")
        {
            StmtKind::ReadOnly
        } else if m.contains("not authorized")
            || m.contains("authorization denied")
            || m.contains("access permission denied")
            || m.contains("sqlite_auth")
            || m.contains("sqlite_perm")
        {
            StmtKind::Auth
        } else if m.contains("disk i/o error")
            || m.contains("unable to open database file")
            || m.contains("database disk image is malformed")
            || m.contains("file is not a database")
            || m.contains("sqlite_ioerr")
            || m.contains("sqlite_cantopen")
            || m.contains("sqlite_corrupt")
            || m.contains("sqlite_notadb")
        {
            StmtKind::Io
        } else {
            StmtKind::Other
        }
    }
}

/// The text of a statement's error object `{"message", "code"}`: SQLite's message, and its code
/// (`[SQLITE_FULL]`) after it when the server names one the message does not. [`StmtKind::of_message`]
/// reads the kind from both, so a release of the server that words an error differently (the words
/// are no contract) and one that leaves its code out are both classified (X-DELTA-NODE-DATA-14).
fn error_text(error: &serde_json::Value, otherwise: &str) -> String {
    let message = error
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or(otherwise);
    match error
        .get("code")
        .and_then(|c| c.as_str())
        .filter(|c| !c.is_empty() && !message.contains(c))
    {
        Some(code) => format!("{message} [{code}]"),
        None => message.to_string(),
    }
}

impl HranaError {
    /// What a statement's error is; none for an error that is no statement's (a transport
    /// failure, an HTTP answer, an answer that does not read). Sees through a
    /// [`HranaError::Partial`] to the statement that failed.
    pub fn kind(&self) -> Option<StmtKind> {
        match self {
            HranaError::Stmt(msg, _) => Some(StmtKind::of_message(msg)),
            HranaError::Partial { cause, .. } => cause.kind(),
            HranaError::Transport(_)
            | HranaError::Http(..)
            | HranaError::Protocol(_)
            | HranaError::WrongDatabase { .. } => None,
        }
    }

    /// The statement's own error: a [`HranaError::Partial`]'s cause, any other error itself. A
    /// caller that asks whether the database JUDGED what it sent (the event queue's drop of a batch
    /// of independent statements) looks here: the statement that failed was refused or not, the
    /// others ran. A caller that asks whether the call may have applied looks at the error as it is.
    pub fn through_partial(&self) -> &HranaError {
        match self {
            HranaError::Partial { cause, .. } => cause.through_partial(),
            other => other,
        }
    }

    /// Whether the database's front refused the caller's token (401, 403): the one answer that is
    /// about the credentials, not the payload or the route. A caller that says "credentials
    /// refused" asks here and matches no status number itself (REVIEW28 X-AR3-NA4).
    pub fn refused_credentials(&self) -> bool {
        matches!(self, HranaError::Http(401 | 403, _))
    }

    /// Whether the database lacks a table or a column the statement names: the schema is behind
    /// the code (`azctl schema apply`). Never a reason to read "no rows" in a decision: only a
    /// best-effort read (a list for display, a sweep of what only grows) may go on without it.
    pub fn is_schema_gap(&self) -> bool {
        matches!(
            self.kind(),
            Some(StmtKind::NoSuchTable | StmtKind::NoSuchColumn)
        )
    }
}

/// K6 (ARCH27 RF2, RF5): which failures of a request leave it surely undone. A statement that
/// failed, alone or in a transaction (rolled back), and a 4xx answer (refused before anything ran)
/// wrote nothing. So did a `BEGIN IMMEDIATE` the database refused (a checkpoint holding the write
/// slot): no later step ran (REVIEW28 P1-1). A COMMIT that failed is surely undone only when the
/// ROLLBACK after it found the transaction still open; one that left nothing to roll back may have
/// committed before it failed (the engine's replication, an fsync fault), and its outcome is
/// unknown (REVIEW28 P1-2). A transport failure (the request may have reached sqld), a 5xx (a
/// proxy may have forwarded it) and an answer that does not read (it ran, its reply is lost) may
/// have applied. A compensation (a drive given back, an id forgotten, a row undone) runs only when
/// this is `false`; [`crate::outcome::Outcome::of`] sorts a result by it. A pipeline of several
/// independent statements ([`Client::execute_many`]) that failed is [`HranaError::Partial`]: the
/// others ran, so it may have applied (REVIEW28 X-AR3-NA1).
impl crate::outcome::MayHaveApplied for HranaError {
    fn may_have_applied(&self) -> bool {
        crate::outcome::Classified::failure(self).may_have_applied()
    }
}

/// The one classifier of the database's failures (RF13, REVIEW28 B2-3): what a failed call says
/// about the payload and about the far end, from this one exhaustive `match`. `NoAnswer` is the only
/// failure that may have applied ([`crate::outcome::MayHaveApplied`] is this); `Rejected` is the
/// only one that may drop a payload (the node's event queue drops a batch only on it).
///
/// There is no `NotSent` here yet: `HttpPost` returns a string, so a request that never left and
/// one that left without an answer both arrive as [`HranaError::Transport`], which is read as
/// `NoAnswer`, the safe direction (a compensation waits, a payload is kept). The day the transport
/// says which it was, `Transport` splits and nothing else changes (RF13 step 2, `PostError`).
///
/// Deviation from the sketch (AR3-1): only the statuses that say the request itself is wrong
/// (400, 413, 414, 415, 422) are `Rejected`; any other 4xx (404 from a front that lost its route,
/// 405, 409, 410) judged nothing about the rows, so it is `Denied` ("a person looks"), never a
/// reason to drop a payload. A refused token (401, 403) is `Denied`; "not now" (408, 425, 429, a
/// locked database) is `Busy`.
impl crate::outcome::Classified for HranaError {
    fn failure(&self) -> crate::outcome::Failure {
        use crate::outcome::Failure;
        match self {
            HranaError::Transport(_) | HranaError::Protocol(_) | HranaError::Partial { .. } => {
                Failure::NoAnswer
            }
            // refused before it was sent: the statement is wrong, and sending it again is wrong again
            HranaError::WrongDatabase { .. } => Failure::Rejected,
            HranaError::Http(status, _) => match *status {
                400 | 413 | 414 | 415 | 422 => Failure::Rejected,
                408 | 425 | 429 => Failure::Busy,
                500.. => Failure::NoAnswer,
                // 401 and 403 refused the caller; the rest of the 4xx (and anything below 400, which
                // `execute` turns into `Protocol` before it gets here) judged nothing about the rows
                _ => Failure::Denied,
            },
            HranaError::Stmt(msg, _) => match StmtKind::of_message(msg) {
                // "not now": refused before it looked at its rows, the same payload works later
                StmtKind::Busy | StmtKind::Full | StmtKind::ReadOnly => Failure::Busy,
                // the disk under the database failed: not the row's fault, and a write that hit it
                // may have reached the disk - kept, and nothing is compensated meanwhile
                StmtKind::Io => Failure::NoAnswer,
                // the token may not: a person acts, the payload is fine
                StmtKind::Auth => Failure::Denied,
                // the statement was judged and refused
                StmtKind::NoSuchTable
                | StmtKind::NoSuchColumn
                | StmtKind::DuplicateColumn
                | StmtKind::Unique
                | StmtKind::Other => Failure::Rejected,
            },
        }
    }
}

/// What the statement of a [`Check`] that does not hold fails with: `json()` of a text that is no
/// JSON. A check reads only (no table of its own, no write grant, `changes()` left as it was).
const GUARD_FAILED: &str = "malformed JSON";

/// A precondition checked inside a transaction (RF5): a write that depends on what was read holds
/// only together with what it read, never on a read from before (check-then-act, K2/K3).
#[derive(Debug, Clone)]
pub enum Check {
    /// The statement just before it changed exactly this many rows: a compare-and-set on a
    /// version, a status or a time held.
    Changed(u64),
    /// The statement just before it changed a row (one or more).
    ChangedAny,
    /// The query (a `select`, with its arguments) finds a row.
    Exists(String, Vec<Value>),
    /// The query finds no row.
    Absent(String, Vec<Value>),
}

impl Check {
    /// The statement that fails, rolling the transaction back, when the check does not hold.
    fn stmt(&self) -> Stmt {
        match self {
            Check::Changed(n) => Stmt::new(
                "select json(case when changes() = ? then '0' else 'tx check failed' end) as tx_check",
                vec![Value::from(*n)],
            ),
            Check::ChangedAny => Stmt::new(
                "select json(case when changes() > 0 then '0' else 'tx check failed' end) as tx_check",
                vec![],
            ),
            Check::Exists(q, a) => Stmt::new(
                format!("select json(case when exists ({q}) then '0' else 'tx check failed' end) as tx_check"),
                a.clone(),
            ),
            Check::Absent(q, a) => Stmt::new(
                format!("select json(case when exists ({q}) then 'tx check failed' else '0' end) as tx_check"),
                a.clone(),
            ),
        }
    }
}

/// One step of a [`Tx`].
#[derive(Debug, Clone)]
enum Step {
    Write(Stmt),
    /// A check and what [`TxError::Refused`] says when it does not hold.
    Check(Check, String),
}

impl Step {
    fn stmt(&self) -> Stmt {
        match self {
            Step::Write(s) => s.clone(),
            Step::Check(c, _) => c.stmt(),
        }
    }
}

/// A transaction of writes and the checks they depend on (RF5): [`Client::commit`] runs it whole
/// or not at all. A compare-and-set joins it with [`Tx::cas`], a precondition with [`Tx::check`].
/// A check reads `changes()` only through [`Check::Changed`], right after its write, and changes
/// nothing a later statement reads.
#[derive(Debug, Clone, Default)]
pub struct Tx {
    steps: Vec<Step>,
}

impl Tx {
    pub fn new() -> Tx {
        Tx::default()
    }

    /// A statement; its rows come back from [`Client::commit`] in order.
    pub fn push(&mut self, s: Stmt) -> &mut Tx {
        self.steps.push(Step::Write(s));
        self
    }

    /// Statements, in order.
    pub fn extend(&mut self, stmts: impl IntoIterator<Item = Stmt>) -> &mut Tx {
        self.steps.extend(stmts.into_iter().map(Step::Write));
        self
    }

    /// `s` as a compare-and-set: it must change exactly one row (the row is still as it was
    /// read), else nothing of the transaction is written and the commit is refused with `why`.
    pub fn cas(&mut self, s: Stmt, why: impl Into<String>) -> &mut Tx {
        self.push(s);
        self.check(Check::Changed(1), why)
    }

    /// The precondition `c`, checked where it stands: else nothing is written and the commit is
    /// refused with `why`.
    pub fn check(&mut self, c: Check, why: impl Into<String>) -> &mut Tx {
        self.steps.push(Step::Check(c, why.into()));
        self
    }

    /// `other`'s steps, writes and checks, appended in their order: transactions that were
    /// planned apart (a sign-up's token family, a sealed key's insert and its box-key check, a
    /// ban's cut) compose into one that commits whole or not at all (RF23). A check keeps the
    /// reason it was given and still reads `changes()` of the write right before it, which is
    /// the same write after the merge.
    pub fn merge(&mut self, other: Tx) -> &mut Tx {
        self.steps.extend(other.steps);
        self
    }

    /// The SQL of every step, the writes and the checks, in order: what a guard reads before the transaction is sent ([`crate::dbs::Handle::commit`]).
    pub fn sqls(&self) -> Vec<&str> {
        self.steps
            .iter()
            .map(|s| match s {
                Step::Write(w) => w.sql.as_str(),
                Step::Check(Check::Exists(q, _) | Check::Absent(q, _), _) => q.as_str(),
                // a check on the changes of the write before it names no table
                Step::Check(_, _) => "",
            })
            .filter(|q| !q.is_empty())
            .collect()
    }

    /// Whether it writes nothing.
    pub fn is_empty(&self) -> bool {
        !self.steps.iter().any(|s| matches!(s, Step::Write(_)))
    }

    /// How many statements it writes (checks not counted).
    pub fn len(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| matches!(s, Step::Write(_)))
            .count()
    }
}

/// Statements with no check between them, in order: the form the callers that plan a list of
/// writes hand to an API that takes a [`Tx`] (`Once::commit`'s prefix).
impl From<Vec<Stmt>> for Tx {
    fn from(stmts: Vec<Stmt>) -> Tx {
        let mut tx = Tx::new();
        tx.extend(stmts);
        tx
    }
}

impl<const N: usize> From<[Stmt; N]> for Tx {
    fn from(stmts: [Stmt; N]) -> Tx {
        let mut tx = Tx::new();
        tx.extend(stmts);
        tx
    }
}

/// How a [`Tx`] did not commit.
#[derive(Debug, thiserror::Error)]
pub enum TxError {
    /// A check did not hold: nothing was written. What the check said.
    #[error("changed meanwhile: {0}")]
    Refused(String),
    /// The database did not take it; [`crate::outcome::MayHaveApplied`] tells whether it may have.
    #[error(transparent)]
    Failed(#[from] HranaError),
}

/// A transaction is the one outcome type's too ([`crate::outcome::Outcome::of`]): a check that
/// did not hold wrote nothing; a failure may have written when its request may have.
impl crate::outcome::MayHaveApplied for TxError {
    fn may_have_applied(&self) -> bool {
        crate::outcome::Classified::failure(self).may_have_applied()
    }
}

/// A check that did not hold judged what the transaction stood on, and wrote nothing
/// ([`crate::outcome::Failure::Rejected`]); a failure is its request's ([`HranaError`]).
impl crate::outcome::Classified for TxError {
    fn failure(&self) -> crate::outcome::Failure {
        match self {
            TxError::Refused(_) => crate::outcome::Failure::Rejected,
            TxError::Failed(e) => crate::outcome::Classified::failure(e),
        }
    }
}

/// How the statements of one call belong together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Call {
    /// Each stands for itself: one that fails leaves the others as they are.
    Each,
    /// One transaction: all of them count, or none does.
    Together,
}

/// The body of the request that carries the statements of one call.
///
/// # Errors
/// A value has no JSON form.
pub fn body_of(call: Call, stmts: &[Stmt]) -> Result<Vec<u8>, String> {
    let mut requests: Vec<serde_json::Value> = match call {
        Call::Each => stmts
            .iter()
            .map(|s| json!({"type": "execute", "stmt": s.to_json()}))
            .collect(),
        Call::Together => vec![json!({"type": "batch", "batch": {"steps": steps_of(stmts)}})],
    };
    requests.push(json!({"type": "close"}));
    serde_json::to_vec(&json!({"baton": null, "requests": requests})).map_err(|e| e.to_string())
}

/// The steps of a transaction: its begin, each statement only after the one before it went through,
/// the commit, and the way back when that failed.
fn steps_of(stmts: &[Stmt]) -> Vec<serde_json::Value> {
    let n = stmts.len();
    let mut steps = vec![json!({"stmt": {"sql": BEGIN, "args": []}})];
    for (i, s) in stmts.iter().enumerate() {
        steps.push(json!({"condition": {"type": "ok", "step": i}, "stmt": s.to_json()}));
    }
    steps.push(
        json!({"condition": {"type": "ok", "step": n}, "stmt": {"sql": "COMMIT", "args": []}}),
    );
    steps.push(json!({"condition": {"type": "not", "cond": {"type": "ok", "step": n + 1}}, "stmt": {"sql": "ROLLBACK", "args": []}}));
    steps
}

/// One HTTP POST with a JSON body. Implemented over reqwest (native) and `fetch` (Workers).
#[cfg(not(target_family = "wasm"))]
pub trait HttpPost: Send + Sync + 'static {
    /// Sends the statements of one call and brings back the answer of the database. The store of a node has another way here: its
    /// statements go to a program that knows each of them, and no text of the store reaches the database.
    fn statements<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        call: Call,
        stmts: &'a [Stmt],
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        match body_of(call, stmts) {
            Ok(body) => self.post_json(url, bearer, body),
            Err(why) => Box::pin(async move { Err(why) }),
        }
    }

    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>>;
}

#[cfg(target_family = "wasm")]
pub trait HttpPost: 'static {
    /// Sends the statements of one call and brings back the answer of the database.
    fn statements<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        call: Call,
        stmts: &'a [Stmt],
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + 'a>> {
        match body_of(call, stmts) {
            Ok(body) => self.post_json(url, bearer, body),
            Err(why) => Box::pin(async move { Err(why) }),
        }
    }

    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + 'a>>;
}

/// `libsql://host` -> `https://host`; `?tls=0` or `http://` -> `http://`, for a host
/// [`plaintext_ok`] only: any other host gets TLS whatever the URL says, so the bearer token
/// never crosses a network in the clear (ARCH27 K10: `tls=0` anywhere once meant plaintext to any
/// host). A server without TLS there then fails the handshake before anything is sent.
pub fn normalize_url(url: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (url, None),
    };
    let tls_off = query
        .map(|q| q.split('&').any(|kv| kv == "tls=0"))
        .unwrap_or(false);
    let base = base.trim_end_matches('/');
    let rest = base
        .strip_prefix("libsql://")
        .or_else(|| base.strip_prefix("https://"))
        .or_else(|| base.strip_prefix("http://"));
    match rest {
        Some(rest) if (tls_off || base.starts_with("http://")) && plaintext_ok(url_host(rest)) => {
            format!("http://{rest}")
        }
        Some(rest) => format!("https://{rest}"),
        None => base.to_string(),
    }
}

/// The host of `rest`, a URL after its scheme (`user@host:port/path`).
fn url_host(rest: &str) -> &str {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    }
}

/// Whether `host` may be spoken to without TLS: this machine (a loopback address, `localhost`),
/// a QEMU guest's view of it (`10.0.2.2`), and the names RFC 6761 keeps out of public DNS
/// (`.localhost`, `.test`, `.invalid`: the tests' and the chaos scenarios' own resolvers).
pub fn plaintext_ok(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let reserved = [".localhost", ".test", ".invalid"];
    host == "localhost"
        || host == "10.0.2.2"
        || reserved.iter().any(|tld| host.ends_with(tld))
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The control database as seen by one caller (a node, `ctl`, the token server, the watcher).
///
/// The transport is shared by clones (an `Arc`), so a clone needs no `H: Clone`: the handles of the four databases of one physical one
/// ([`crate::dbs::Dbs::one_physical`]) are clones that share it.
pub struct Client<H> {
    http: std::sync::Arc<H>,
    base: String,
    /// Shared by clones: a renewed token reaches every holder (§4.9 "Node Turso tokens"). A
    /// [`Secret`](crate::secret::Secret): wiped when replaced (ARCH27 RF10).
    token: std::sync::Arc<std::sync::RwLock<Option<crate::secret::Secret<String>>>>,
    /// The guard of a client that belongs to one database ([`crate::dbs::Handle`], ARCH29 9.12.3), read in [`Client::execute_many`], [`Client::send`] and `batch`, the
    /// places every statement of every method passes (before anything is sent): a client handed to a helper that takes a `&Client` is as guarded as the
    /// handle it came from, and the clones of it share the counts. None: a node's client, a probe's, a test's.
    guard: Option<std::sync::Arc<crate::dbs::Guard>>,
    /// The databases that lie at another address than `base`, each with a token of its own: a statement about one of their tables goes there.
    moved: std::sync::Arc<crate::dbs::Moved>,
}

impl<H> Clone for Client<H> {
    fn clone(&self) -> Self {
        Client {
            http: std::sync::Arc::clone(&self.http),
            base: self.base.clone(),
            token: std::sync::Arc::clone(&self.token),
            guard: self.guard.clone(),
            moved: std::sync::Arc::clone(&self.moved),
        }
    }
}

impl<H: HttpPost> Client<H> {
    pub fn new(http: H, url: &str, token: Option<String>) -> Self {
        Client {
            http: std::sync::Arc::new(http),
            base: normalize_url(url),
            token: std::sync::Arc::new(std::sync::RwLock::new(
                token.filter(|t| !t.is_empty()).map(Into::into),
            )),
            guard: None,
            moved: std::sync::Arc::default(),
        }
    }

    /// This client for an environment in which these databases have an address of their own.
    #[must_use]
    pub fn with_moved(mut self, moved: crate::dbs::Moved) -> Self {
        self.moved = std::sync::Arc::new(moved);
        self
    }

    /// The databases that have an address of their own.
    #[must_use]
    pub fn moved(&self) -> &crate::dbs::Moved {
        &self.moved
    }

    /// A client for each address: this one's own, and that of each database that has moved. For a question that names no table of ours, such
    /// as "which tables are there": asked with this client it goes to its own address alone.
    #[must_use]
    pub fn places(&self) -> Vec<(Option<crate::q::Db>, Client<H>)> {
        let at = |base: &str, token| Client {
            http: std::sync::Arc::clone(&self.http),
            base: base.to_string(),
            token,
            guard: self.guard.clone(),
            moved: std::sync::Arc::default(),
        };
        let own = at(&self.base, std::sync::Arc::clone(&self.token));
        let moved = self.moved.iter().map(|(db, place)| {
            let token = crate::secret::Secret::new(place.token().to_string());
            let token = std::sync::Arc::new(std::sync::RwLock::new(Some(token)));
            (Some(db), at(place.base(), token))
        });
        std::iter::once((None, own)).chain(moved).collect()
    }

    /// This client under `guard`: every statement it sends, or a clone of it sends, is read first ([`crate::dbs::Guard::check`]).
    #[must_use]
    pub fn guarded(mut self, guard: std::sync::Arc<crate::dbs::Guard>) -> Self {
        self.guard = Some(guard);
        self
    }

    /// The statements of one call, read by the guard where there is one, and which database's address they go to: nothing was sent when
    /// this is an error.
    fn guard_check(&self, stmts: &[Stmt]) -> Result<Option<crate::q::Db>, HranaError> {
        let sqls = || stmts.iter().map(|s| s.sql.as_str());
        if let Some(guard) = &self.guard {
            guard.check(sqls())?;
        }
        self.moved.one_place(sqls())
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// The transport (the token server asks Turso's Platform API through it, §4.9).
    pub fn http(&self) -> &H {
        &self.http
    }

    /// The bearer token every request from now on carries: a node takes its renewed Turso token
    /// without a restart (§4.9 "Node Turso tokens").
    pub fn set_token(&self, token: Option<String>) {
        let mut t = self.token.write().unwrap_or_else(|p| p.into_inner());
        *t = token.filter(|t| !t.is_empty()).map(Into::into);
    }

    /// The bearer token requests carry now.
    pub fn token(&self) -> Option<String> {
        self.token
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|t| t.expose_owned())
    }

    /// Sends the statements of one call and gives the answer of the database as it came, with its status: for a program that hands it
    /// on. Everybody else wants [`Client::execute_many`] or [`Client::transaction`], which read it.
    ///
    /// # Errors
    /// The guard refuses a statement, or no answer came.
    pub async fn send(&self, call: Call, stmts: &[Stmt]) -> Result<(u16, Vec<u8>), String> {
        let at = self.guard_check(stmts).map_err(|e| e.to_string())?;
        self.post(at, call, stmts).await
    }

    /// The request, without the guard: its callers asked it, and it told them which database's address this is for.
    async fn post(
        &self,
        at: Option<crate::q::Db>,
        call: Call,
        stmts: &[Stmt],
    ) -> Result<(u16, Vec<u8>), String> {
        if let Some(place) = at.and_then(|db| self.moved.get(db)) {
            let url = format!("{}/v2/pipeline", place.base());
            let token = Some(place.token());
            return self.http.statements(&url, token, call, stmts).await;
        }
        let url = format!("{}/v2/pipeline", self.base);
        let token = self.token();
        self.http
            .statements(&url, token.as_deref(), call, stmts)
            .await
    }

    async fn pipeline(
        &self,
        at: Option<crate::q::Db>,
        call: Call,
        stmts: &[Stmt],
    ) -> Result<Vec<serde_json::Value>, HranaError> {
        // the name of each answer in an error: a transaction is one request and has one answer
        let sqls: Vec<&str> = match call {
            Call::Each => stmts.iter().map(|s| s.sql.as_str()).collect(),
            Call::Together => vec!["batch"],
        };
        let (status, bytes) = self
            .post(at, call, stmts)
            .await
            .map_err(HranaError::Transport)?;
        if !(200..300).contains(&status) {
            let said: String = String::from_utf8_lossy(&bytes).chars().take(300).collect();
            // an error of the database's front is its answer; a redirect or an informational
            // status is none (a misrouted address, a proxy): the request may have gone anywhere
            // (REVIEW28 X-AR3-NA5)
            return Err(if (400..600).contains(&status) {
                HranaError::Http(status, said)
            } else {
                HranaError::Protocol(format!("unexpected HTTP {status}: {said}"))
            });
        }
        let v: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| HranaError::Protocol(e.to_string()))?;
        let results = v
            .get("results")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::with_capacity(sqls.len());
        for (i, sql) in sqls.iter().enumerate() {
            let r = results
                .get(i)
                .ok_or_else(|| HranaError::Protocol("missing result".into()))?;
            if r.get("type").and_then(|t| t.as_str()) != Some("ok") {
                let msg = r.get("error").map_or_else(
                    || "unknown error".to_string(),
                    |e| error_text(e, "unknown error"),
                );
                let failed = HranaError::Stmt(
                    msg,
                    sql.split_whitespace()
                        .take(12)
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                // a pipeline of several statements goes on after a failed one: the others ran
                return Err(if sqls.len() > 1 {
                    HranaError::Partial {
                        at: i,
                        of: sqls.len(),
                        cause: Box::new(failed),
                    }
                } else {
                    failed
                });
            }
            out.push(
                r.get("response")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            );
        }
        Ok(out)
    }

    pub fn parse_result(result: &serde_json::Value) -> Rows {
        rows_from_json(result)
    }

    /// [`Client::parse_result`] where a value that does not read is an answer that does not
    /// read: [`HranaError::Protocol`], never a NULL a decision would take for "nothing"
    /// (REVIEW28 X-AR3-N7).
    fn checked_result(result: &serde_json::Value, sql: &str) -> Result<Rows, HranaError> {
        let unread = result
            .get("rows")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .filter_map(|row| row.as_array())
            .flatten()
            .any(|v| Value::try_from_json(v).is_none());
        if unread {
            return Err(HranaError::Protocol(format!(
                "a value that does not read (in: {})",
                sql.split_whitespace()
                    .take(12)
                    .collect::<Vec<_>>()
                    .join(" ")
            )));
        }
        Ok(Self::parse_result(result))
    }

    /// Runs several statements, each independently (no transaction): in one round trip, or in one for each run of statements that goes to
    /// another database than the ones before. A run that fails is the last one.
    pub async fn execute_many(&self, stmts: &[Stmt]) -> Result<Vec<Rows>, HranaError> {
        let sqls: Vec<&str> = stmts.iter().map(|s| s.sql.as_str()).collect();
        // all of them are looked at before the first one is sent
        let runs = self.moved.runs(&sqls)?;
        if runs.len() <= 1 {
            return self.execute_together(stmts).await;
        }
        let (mut out, mut rest) = (Vec::with_capacity(stmts.len()), stmts);
        for count in runs {
            let (run, after) = rest.split_at_checked(count).unwrap_or((rest, &[]));
            let done = out.len();
            let rows = self.execute_together(run).await.map_err(|e| match e {
                // the statements of the runs before went through
                HranaError::Partial { at, cause, .. } => HranaError::Partial {
                    at: done + at,
                    of: stmts.len(),
                    cause,
                },
                e if done == 0 => e,
                e => HranaError::Partial {
                    at: done,
                    of: stmts.len(),
                    cause: Box::new(e),
                },
            })?;
            out.extend(rows);
            rest = after;
        }
        Ok(out)
    }

    /// The statements of one round trip.
    async fn execute_together(&self, stmts: &[Stmt]) -> Result<Vec<Rows>, HranaError> {
        if stmts.is_empty() {
            return Ok(Vec::new());
        }
        let at = self.guard_check(stmts)?;
        let responses = self.pipeline(at, Call::Each, stmts).await?;
        // K5: an "ok" without its result (or its rows) is an answer that does not read, never
        // "no rows": a lookup that decides ("asked?", "seen?") would read it as "none"
        responses
            .iter()
            .zip(stmts)
            .map(|(r, s)| match r.get("result") {
                Some(result) if result.get("rows").is_some_and(|rows| rows.is_array()) => {
                    Self::checked_result(result, &s.sql)
                }
                _ => Err(HranaError::Protocol(format!(
                    "an answer without its rows (in: {})",
                    s.sql
                        .split_whitespace()
                        .take(12)
                        .collect::<Vec<_>>()
                        .join(" ")
                ))),
            })
            .collect()
    }

    pub async fn query(&self, sql: &str, args: Vec<Value>) -> Result<Rows, HranaError> {
        let mut v = self.execute_many(&[Stmt::new(sql, args)]).await?;
        v.pop()
            .ok_or_else(|| HranaError::Protocol("a query answered nothing".into()))
    }

    pub async fn execute(&self, sql: &str, args: Vec<Value>) -> Result<u64, HranaError> {
        self.query(sql, args).await.map(|r| r.affected_rows)
    }

    /// All statements in one transaction: `BEGIN IMMEDIATE`, each step only if the previous
    /// succeeded, `COMMIT`, else `ROLLBACK`. Returns the rows of every statement in order.
    ///
    /// Immediate, so it holds the write lock from its start: on sqld (and Turso) two deferred
    /// transactions that read before they write, at once, failed each other with "database is
    /// locked" (FULLFLOW26: a renewal's token issue beside the drive pool's refill); an immediate
    /// one waits for the other's lock instead.
    pub async fn transaction(&self, stmts: &[Stmt]) -> Result<Vec<Rows>, HranaError> {
        self.batch(stmts).await.map_err(|(_, e)| e)
    }

    /// The transaction `tx` (RF5): its statements and its [`Check`]s hold together or not at all.
    /// The rows of its statements in order (none for a check). A check that did not hold is
    /// [`TxError::Refused`] with its reason, and nothing was written; read again and plan again.
    pub async fn commit(&self, tx: &Tx) -> Result<Vec<Rows>, TxError> {
        let stmts: Vec<Stmt> = tx.steps.iter().map(Step::stmt).collect();
        match self.batch(&stmts).await {
            Ok(rows) => Ok(rows
                .into_iter()
                .zip(&tx.steps)
                .filter(|(_, s)| matches!(s, Step::Write(_)))
                .map(|(r, _)| r)
                .collect()),
            Err((Some(i), HranaError::Stmt(msg, sql))) => match tx.steps.get(i) {
                Some(Step::Check(_, why)) if msg.contains(GUARD_FAILED) => {
                    Err(TxError::Refused(why.clone()))
                }
                _ => Err(TxError::Failed(HranaError::Stmt(msg, sql))),
            },
            Err((_, e)) => Err(TxError::Failed(e)),
        }
    }

    /// [`Client::transaction`], with the index of the statement that failed where one did.
    async fn batch(&self, stmts: &[Stmt]) -> Result<Vec<Rows>, (Option<usize>, HranaError)> {
        if stmts.is_empty() {
            return Ok(Vec::new());
        }
        let at = self.guard_check(stmts).map_err(|e| (None, e))?;
        let n = stmts.len();
        let responses = self
            .pipeline(at, Call::Together, stmts)
            .await
            .map_err(|e| (None, e))?;
        // one request, one answer (pipeline checks it); never an index that could panic (ST-16)
        let result = responses
            .first()
            .and_then(|r| r.get("result"))
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let step_results = result
            .get("step_results")
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();
        let step_errors = result
            .get("step_errors")
            .and_then(|a| a.as_array())
            .cloned()
            .unwrap_or_default();
        // the text of a step's error, its code after the message ([`error_text`]): an engine's
        // wording is no contract, so the kind is read from the words and the code both
        let message = error_text;
        // step 0 is BEGIN IMMEDIATE. When the database refuses it (a checkpoint holds the write
        // slot for longer than its busy timeout), no later step ran - each is conditioned on the one
        // before - and the ROLLBACK found no transaction: the BEGIN's own error, surely undone
        // (REVIEW28 P1-1). Read as "the transaction did not commit" it was a maybe-applied one, and
        // an approval that took a drive from the pool never gave it back.
        if let Some(e) = step_errors.first().filter(|e| !e.is_null()) {
            return Err((
                None,
                HranaError::Stmt(message(e, "begin failed"), BEGIN.into()),
            ));
        }
        for (i, s) in stmts.iter().enumerate() {
            if let Some(e) = step_errors.get(i + 1).filter(|e| !e.is_null()) {
                return Err((
                    Some(i),
                    HranaError::Stmt(
                        message(e, "error"),
                        s.sql
                            .split_whitespace()
                            .take(12)
                            .collect::<Vec<_>>()
                            .join(" "),
                    ),
                ));
            }
        }
        if let Some(e) = step_errors.get(n + 1).filter(|e| !e.is_null()) {
            let msg = message(e, "commit failed");
            // ROLLBACK runs when COMMIT did not go through. Its succeeding proves that a
            // transaction was still open after COMMIT failed, so COMMIT did not commit it: surely
            // undone. Its failing ("no transaction is active") means COMMIT ended the transaction:
            // the engine rolled it back, or it committed and then failed (a replicator taken during
            // a stop, an fsync fault), and the outcome is unknown (REVIEW28 P1-2). A rollback by
            // the server's timeout (the ROLLBACK errors too) reads as unknown: the safe direction.
            let rolled_back = step_results.get(n + 2).is_some_and(|r| !r.is_null());
            let err = if rolled_back {
                HranaError::Stmt(msg, "COMMIT".into())
            } else {
                HranaError::Protocol(format!(
                    "COMMIT failed and left no transaction to roll back (the outcome is unknown): {msg}"
                ))
            };
            return Err((None, err));
        }
        if step_results.get(n + 1).map(|r| r.is_null()).unwrap_or(true) {
            let e = HranaError::Protocol("transaction did not commit".into());
            return Err((None, e));
        }
        (1..=n)
            .map(|i| {
                let result = step_results.get(i).unwrap_or(&serde_json::Value::Null);
                let sql = stmts.get(i - 1).map_or("", |s| s.sql.as_str());
                Self::checked_result(result, sql).map_err(|e| (None, e))
            })
            .collect()
    }

    /// Adds every column `sql`'s `create table` statements name that a table lacks (RCONTROL17
    /// RC13: `create table if not exists` adds none to a table made before): `alter table ... add
    /// column`, additions only (§7.7 rule 1). The `(table, column)` pairs it added.
    pub async fn add_missing_columns(
        &self,
        sql: &str,
    ) -> Result<Vec<(String, String)>, HranaError> {
        let columns = schema_columns(sql);
        let mut tables: Vec<&str> = columns.iter().map(|(t, _, _)| t.as_str()).collect();
        tables.dedup();
        let mut added = Vec::new();
        for table in tables {
            let info = self
                .query(&format!("pragma table_info({table})"), vec![])
                .await?;
            let have: Vec<String> = info.iter().map(|r| r.str("name")).collect();
            if have.is_empty() {
                continue; // no such table (yet): its create statement makes it whole
            }
            for (t, col, decl) in columns.iter().filter(|(t, _, _)| t == table) {
                if have.iter().any(|h| h.eq_ignore_ascii_case(col)) || !addable(decl) {
                    continue;
                }
                let alter = format!("alter table {t} add column {col} {decl}");
                match self.execute(alter.trim(), vec![]).await {
                    Ok(_) => added.push((t.clone(), col.clone())),
                    // another writer added it meanwhile
                    Err(HranaError::Stmt(msg, _)) if msg.contains("duplicate column") => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(added)
    }

    /// Applies a schema file: one statement per `;`-terminated chunk, each run on its own; the
    /// tables first, then the columns they lack ([`Client::add_missing_columns`]), then the rest
    /// (indexes, triggers), so an index on a newer column finds it (RCONTROL17 RC13).
    pub async fn apply_schema(&self, sql: &str) -> Result<usize, HranaError> {
        let (tables, rest): (Vec<String>, Vec<String>) = split_sql(sql)
            .into_iter()
            .partition(|s| create_table_parts(s).is_some());
        let n = tables.len() + rest.len();
        let tables: Vec<Stmt> = tables.into_iter().map(|s| Stmt::new(s, vec![])).collect();
        for chunk in tables.chunks(40) {
            self.execute_many(chunk).await?;
        }
        self.add_missing_columns(sql).await?;
        let rest: Vec<Stmt> = rest.into_iter().map(|s| Stmt::new(s, vec![])).collect();
        for chunk in rest.chunks(40) {
            self.execute_many(chunk).await?;
        }
        Ok(n)
    }
}

/// `(table, column, declaration)` of every column of every `create table` in `sql`, in order
/// (RCONTROL17 RC13). Table constraints (`primary key (...)`, `unique(...)`, ...) are not
/// columns.
pub fn schema_columns(sql: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for stmt in split_sql(sql) {
        let Some((table, body)) = create_table_parts(&stmt) else {
            continue;
        };
        for part in top_level_commas(body) {
            let part = part.trim();
            let lower = part.to_ascii_lowercase();
            let constraint = [
                "primary key",
                "unique",
                "foreign key",
                "check",
                "constraint",
            ]
            .iter()
            .any(|c| lower.starts_with(c));
            if part.is_empty() || constraint {
                continue;
            }
            let (name, decl) = match part.split_once(char::is_whitespace) {
                Some((n, d)) => (n, d.split_whitespace().collect::<Vec<_>>().join(" ")),
                None => (part, String::new()),
            };
            let name = name.trim_matches(|c| c == '"' || c == '`' || c == '[' || c == ']');
            out.push((table.clone(), name.to_string(), decl));
        }
    }
    out
}

/// The table a `create table` statement makes.
pub fn table_of(stmt: &str) -> Option<String> {
    create_table_parts(stmt).map(|(t, _)| t)
}

/// A token of [`tables_of`]'s reading of a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SqlTok {
    /// A bare word, lowercased: a keyword or an unquoted name.
    Word(String),
    /// A `"name"`, `` `name` `` or `[name]`, lowercased: a name, never a keyword.
    Quoted(String),
    Punct(char),
    /// A string literal, a number or a parameter: no name.
    Other,
}

/// `sql` as [`SqlTok`]s: comments (`-- ..`, `/* .. */`) left out, `'..'` literals (with `''`) one [`SqlTok::Other`].
fn sql_tokens(sql: &str) -> Vec<SqlTok> {
    let c: Vec<char> = sql.chars().collect();
    let n = c.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '-' && c.get(i + 1) == Some(&'-') {
            while i < n && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < n && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if ch == '\'' {
            i += 1;
            while i < n {
                if c[i] == '\'' {
                    if c.get(i + 1) == Some(&'\'') {
                        i += 2;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            i += 1;
            out.push(SqlTok::Other);
        } else if ch == '"' || ch == '`' || ch == '[' {
            let close = if ch == '[' { ']' } else { ch };
            let start = i + 1;
            i = start;
            while i < n && c[i] != close {
                i += 1;
            }
            out.push(SqlTok::Quoted(
                c[start..i.min(n)].iter().collect::<String>().to_lowercase(),
            ));
            i += 1;
        } else if ch.is_alphabetic() || ch == '_' {
            let start = i;
            while i < n && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            out.push(SqlTok::Word(
                c[start..i].iter().collect::<String>().to_lowercase(),
            ));
        } else if ch.is_ascii_digit() {
            while i < n && (c[i].is_alphanumeric() || c[i] == '.' || c[i] == '_') {
                i += 1;
            }
            out.push(SqlTok::Other);
        } else if matches!(ch, '?' | ':' | '@' | '$') {
            i += 1;
            while i < n && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(SqlTok::Other);
        } else {
            out.push(SqlTok::Punct(ch));
            i += 1;
        }
    }
    out
}

/// What [`tables_of`] knows at one level of parentheses.
#[derive(Debug, Default, Clone, Copy)]
struct SqlFrame {
    /// Inside the table list of a `from`.
    in_from: bool,
    /// The next name is a table.
    expect: bool,
    /// A table (or a sub-select) just ended: a comma starts the next one.
    after_table: bool,
    /// Inside the condition of a join: its commas are no table list.
    on_expr: bool,
    /// The table being expected follows `from` or `join` (it may carry an alias, and a name followed by `(` is a function).
    from_kind: bool,
}

/// Words that end the table list of a `from`.
const FROM_ENDS: [&str; 14] = [
    "where",
    "group",
    "order",
    "limit",
    "offset",
    "having",
    "union",
    "intersect",
    "except",
    "window",
    "returning",
    "select",
    "set",
    "values",
];

/// Words that cannot be the alias of a table.
const NOT_ALIAS: [&str; 28] = [
    "where",
    "join",
    "left",
    "right",
    "full",
    "inner",
    "outer",
    "cross",
    "natural",
    "on",
    "using",
    "order",
    "group",
    "limit",
    "having",
    "union",
    "intersect",
    "except",
    "set",
    "values",
    "select",
    "window",
    "returning",
    "indexed",
    "not",
    "as",
    "default",
    "offset",
];

/// The tables a statement names, lowercased, each once, in the order they first appear (ARCH29 9.12.3, 4PD-13). The ONE reading of a
/// statement's tables: the client guard of a `Handle`, the registry's per-database check, the source gates and the outbox's
/// splitter all call this function and no other.
///
/// The grammar it reads (each clause has a case in `tests/tables_of_tests.rs`). A table is the name in these positions:
///
/// - after `from`, after every `join` (`left`, `inner`, `cross`, `natural` and the rest read the same), and after a comma in a
///   from-list that no `on` condition interrupts (`from a, b`);
/// - after `into` (`insert into`, `insert or replace into`, `replace into`);
/// - after `update` (and its `or <action>`), except `do update set` and a trigger's `update on` / `update of`;
/// - after `delete from`;
/// - after `create table`, `drop table` and `alter table` (and `if [not] exists`), and after `rename to` of an `alter table`;
/// - after the first `on` of a `create [unique] index` and of a `create trigger`.
///
/// Reading the names: a quoted name (`"t"`, `` `t` ``, `[t]`) is a name; a schema-qualified one (`main.t`, `"main"."t"`) reads as its
/// last component; an alias (`from t x`, `from t as x`) is no table; a name made by `with` is no table where it is read; a name followed
/// by `(` in a from-list is a table-valued function (`json_each(..)`) and no table; `pragma_*` and `sqlite_*` (`sqlite_master`,
/// `sqlite_sequence`) are no table of the control plane and are left out; a sub-select (`(select .. from t)`, in a `where`, a
/// `from` or a column) is read in its own parentheses like the statement it is; words inside string literals and comments are not
/// read. A name that no schema file has (a node's own SQLite tables: `objects`, `chunks`) is returned like any other and is neutral
/// to every caller, which asks [`crate::authority::home_of`] and the matrix about the tables it knows.
///
/// Not read, stated: a `pragma table_info(t)` argument; a table of a comma list after a join's `on` condition; the tables a trigger or a
/// foreign key action touches inside the database (they are the database's own); a statement assembled from pieces (`{}` in a table
/// position reads as no table: the source gates resolve those from a const, and the guard sees the final text).
#[must_use]
pub fn tables_of(sql: &str) -> Vec<String> {
    let t = sql_tokens(sql);
    let n = t.len();
    let is_word = |i: usize, w: &str| matches!(t.get(i), Some(SqlTok::Word(x)) if x == w);
    let is_punct = |i: usize, c: char| matches!(t.get(i), Some(SqlTok::Punct(x)) if *x == c);
    let name_at = |i: usize| -> Option<&str> {
        match t.get(i) {
            Some(SqlTok::Word(x) | SqlTok::Quoted(x)) => Some(x.as_str()),
            _ => None,
        }
    };
    // the names a `with` clause makes: `name [(columns)] as [not] [materialized] (`
    let mut ctes: Vec<&str> = Vec::new();
    for i in 0..n {
        if !is_word(i, "as") {
            continue;
        }
        let mut j = i + 1;
        if is_word(j, "not") {
            j += 1;
        }
        if is_word(j, "materialized") {
            j += 1;
        }
        if !is_punct(j, '(') {
            continue;
        }
        let mut k = i.checked_sub(1);
        if k.is_some_and(|k| is_punct(k, ')')) {
            let mut depth = 0i32;
            while let Some(at) = k {
                if is_punct(at, ')') {
                    depth += 1;
                } else if is_punct(at, '(') {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                k = at.checked_sub(1);
            }
            k = k.and_then(|at| at.checked_sub(1));
        }
        let Some(k) = k else { continue };
        let Some(name) = name_at(k) else { continue };
        let dotted = k > 0 && is_punct(k - 1, '.');
        let after_with =
            k == 0 || is_word(k - 1, "with") || is_word(k - 1, "recursive") || is_punct(k - 1, ',');
        if !dotted && after_with {
            ctes.push(name);
        }
    }
    let mut first = t.iter().find_map(|x| match x {
        SqlTok::Word(w) => Some(w.as_str()),
        _ => None,
    });
    let mut out: Vec<String> = Vec::new();
    let mut stack = vec![SqlFrame::default()];
    let (mut want_on, mut table_kw_seen, mut renamed) = (false, false, false);
    let mut i = 0;
    while i < n {
        let top = stack.len() - 1;
        if let SqlTok::Punct(c) = &t[i] {
            match c {
                '(' => {
                    if stack[top].expect {
                        stack[top].expect = false;
                        stack[top].after_table = true;
                    }
                    stack.push(SqlFrame::default());
                }
                ')' => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                ',' => {
                    let f = &mut stack[top];
                    if f.expect {
                        f.expect = false;
                    } else if f.in_from && f.after_table && !f.on_expr {
                        f.expect = true;
                        f.after_table = false;
                        f.from_kind = true;
                    }
                }
                ';' => {
                    for f in &mut stack {
                        *f = SqlFrame::default();
                    }
                    // the next statement of the text starts afresh (a script, a trigger's body)
                    (want_on, table_kw_seen, renamed) = (false, false, false);
                    first = t[i + 1..].iter().find_map(|x| match x {
                        SqlTok::Word(w) => Some(w.as_str()),
                        _ => None,
                    });
                }
                _ => stack[top].expect = false,
            }
            i += 1;
            continue;
        }
        if stack[top].expect {
            let (keyword, name) = match &t[i] {
                SqlTok::Word(w) => (true, Some(w.as_str())),
                SqlTok::Quoted(w) => (false, Some(w.as_str())),
                _ => (false, None),
            };
            let Some(name) = name else {
                // a parameter or a literal where a name should be: no table here
                stack[top].expect = false;
                continue;
            };
            if keyword
                && matches!(first, Some("create" | "drop"))
                && matches!(name, "if" | "not" | "exists" | "temp" | "temporary")
            {
                i += 1;
                continue;
            }
            if keyword && matches!(name, "select" | "values" | "with") {
                stack[top].expect = false;
                continue;
            }
            // schema-qualified: the last component
            let (mut j, mut name) = (i, name);
            while is_punct(j + 1, '.') {
                let Some(next) = name_at(j + 2) else { break };
                name = next;
                j += 2;
            }
            let from_kind = stack[top].from_kind;
            let function = from_kind && is_punct(j + 1, '(');
            let neutral = function
                || name.starts_with("sqlite_")
                || name.starts_with("pragma_")
                || (from_kind && ctes.contains(&name));
            if !neutral && !out.iter().any(|x| x == name) {
                out.push(name.to_string());
            }
            stack[top].expect = false;
            stack[top].after_table = true;
            i = j + 1;
            // an alias after a table of a from-list
            if from_kind && i < n {
                if is_word(i, "as") && name_at(i + 1).is_some() {
                    i += 2;
                } else if matches!(&t[i], SqlTok::Quoted(_))
                    || matches!(&t[i], SqlTok::Word(w) if !NOT_ALIAS.contains(&w.as_str()))
                {
                    i += 1;
                }
            }
            if renamed && first == Some("alter") {
                renamed = false;
            }
            continue;
        }
        if let SqlTok::Word(w) = &t[i] {
            let f = &mut stack[top];
            match w.as_str() {
                "from" => {
                    if i > 0 && is_word(i - 1, "distinct") {
                        i += 1;
                        continue;
                    }
                    *f = SqlFrame {
                        in_from: true,
                        expect: true,
                        from_kind: true,
                        ..SqlFrame::default()
                    };
                }
                "join" => {
                    f.expect = true;
                    f.from_kind = true;
                    f.on_expr = false;
                    f.after_table = false;
                }
                "into" => {
                    f.expect = true;
                    f.from_kind = false;
                }
                "update" => {
                    if !(is_word(i + 1, "set") || is_word(i + 1, "on") || is_word(i + 1, "of")) {
                        if is_word(i + 1, "or") && i + 2 < n {
                            i += 2;
                        }
                        f.expect = true;
                        f.from_kind = false;
                    }
                }
                "table" if matches!(first, Some("create" | "drop" | "alter")) && !table_kw_seen => {
                    table_kw_seen = true;
                    f.expect = true;
                    f.from_kind = false;
                }
                "index" | "trigger" if first == Some("create") => want_on = true,
                "on" => {
                    if want_on {
                        want_on = false;
                        f.expect = true;
                        f.from_kind = false;
                    } else if !is_word(i + 1, "conflict") {
                        f.on_expr = true;
                    }
                }
                "using" => f.on_expr = true,
                "rename" if first == Some("alter") => renamed = true,
                "to" if renamed && first == Some("alter") => {
                    f.expect = true;
                    f.from_kind = false;
                }
                w if FROM_ENDS.contains(&w) => {
                    f.in_from = false;
                    f.after_table = false;
                    f.on_expr = false;
                }
                _ => {}
            }
        }
        i += 1;
    }
    out
}

/// `(table, the text between its parentheses)` of a `create table` statement.
fn create_table_parts(stmt: &str) -> Option<(String, &str)> {
    let words: Vec<&str> = stmt.split_whitespace().take(6).collect();
    let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
    if lower.first().map(String::as_str) != Some("create")
        || lower.get(1).map(String::as_str) != Some("table")
    {
        return None;
    }
    let open = stmt.find('(')?;
    let close = stmt.rfind(')')?;
    let head = stmt.get(..open)?;
    let table = head
        .split_whitespace()
        .last()?
        .trim_matches(|c| c == '"' || c == '`')
        .to_string();
    let body = stmt.get(open + 1..close)?;
    Some((table, body))
}

/// `s` split at the commas outside parentheses and quotes.
fn top_level_commas(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut quoted, mut start) = (Vec::new(), 0i32, false, 0usize);
    for (i, c) in s.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                out.extend(s.get(start..i));
                start = i + 1;
            }
            _ => {}
        }
    }
    out.extend(s.get(start..));
    out
}

/// Whether `decl` can be added to an existing table with `alter table ... add column` (SQLite:
/// no primary key, no unique, and not null only with a default).
fn addable(decl: &str) -> bool {
    let d = decl.to_ascii_lowercase();
    !d.contains("primary key")
        && !d.contains("unique")
        && (!d.contains("not null") || d.contains("default"))
}

/// Splits SQL into statements at `;` outside quotes, dropping `--` comments.
pub fn split_sql(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in sql.lines() {
        let code = strip_comment(line);
        cur.push_str(code);
        cur.push('\n');
        if code.trim_end().ends_with(';') {
            let s = cur.trim().trim_end_matches(';').trim().to_string();
            if !s.is_empty() {
                out.push(s);
            }
            cur.clear();
        }
    }
    let tail = cur.trim().trim_end_matches(';').trim().to_string();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn strip_comment(line: &str) -> &str {
    let mut in_quote = false;
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\'' => in_quote = !in_quote,
            b'-' if !in_quote && i + 1 < b.len() && b[i + 1] == b'-' => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}

/// The JWT claims sqld / Turso accept (`a`: `ro` | `rw` | `full`).
#[derive(Debug, Serialize, Deserialize)]
pub struct JwtClaims {
    pub a: String,
    pub exp: i64,
    #[serde(default)]
    pub iat: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    /// The tables the token reaches and what it may do on each, in the shape Turso's Platform API
    /// takes them (`[{"t": [tables], "a": ["data_read", ...]}]`): a node's token from a local
    /// environment's seed carries its tables (M10), and the local stand-in holds it to them (C04).
    /// sqld ignores the claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_grained_permissions: Option<serde_json::Value>,
}

/// The `exp` claim of a JWT (a Turso or sqld token), unverified: when the token stops working.
/// `None` for a token without one (Turso's `expiration=never`) or not a JWT.
pub fn jwt_exp(token: &str) -> Option<i64> {
    let mut parts = token.split('.');
    let (_header, claims, _sig) = (parts.next()?, parts.next()?, parts.next()?);
    let bytes = crate::b64url_decode(claims)?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get("exp")?.as_i64()
}

/// One statement result of a Hrana pipeline response (`cols`, `rows`, `affected_row_count`,
/// `last_insert_rowid`), tolerant of missing fields.
pub fn rows_from_json(result: &serde_json::Value) -> Rows {
    let cols = result
        .get("cols")
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .map(|c| {
                    c.get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    let rows = result
        .get("rows")
        .and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .map(|row| {
                    row.as_array()
                        .map(|r| r.iter().map(Value::from_json).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    Rows {
        cols,
        rows,
        affected_rows: result
            .get("affected_row_count")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        last_insert_rowid: result
            .get("last_insert_rowid")
            .and_then(|x| x.as_str())
            .and_then(|s| s.parse().ok()),
    }
}

/// Polls a future that never waits to its end: the tests' transports answer at once, so no
/// runtime is needed (the crate has none).
#[cfg(test)]
pub(crate) fn ready<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

#[cfg(test)]
#[path = "tests/tables_of_tests.rs"]
mod tables_of_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A transport that records the bearer of every request and answers one empty result.
    #[derive(Default, Clone)]
    struct Recorder {
        bearers: std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>,
    }

    #[cfg(not(target_family = "wasm"))]
    impl HttpPost for Recorder {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            bearer: Option<&'a str>,
            _body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            self.bearers.lock().unwrap().push(bearer.map(String::from));
            let ok = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}},{"type":"ok","response":{"type":"close"}}]}"#;
            Box::pin(async move { Ok((200, ok.as_bytes().to_vec())) })
        }
    }

    /// A transport that answers every request with the same body.
    struct Answers(&'static str);

    #[cfg(not(target_family = "wasm"))]
    impl HttpPost for Answers {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            _body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            let body = self.0.as_bytes().to_vec();
            Box::pin(async move { Ok((200, body)) })
        }
    }

    /// K5 (ARCH27 PATTERN hrana.rs:408): an "ok" without its result or its rows is an answer that
    /// does not read, never "no rows" (a lookup that decides, "asked?" or "seen?", read it as
    /// "none").
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn k5_an_ok_without_its_rows_is_a_protocol_error_not_no_rows() {
        for body in [
            r#"{"results":[{"type":"ok","response":{"type":"execute"}},{"type":"ok","response":{"type":"close"}}]}"#,
            r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[]}}},{"type":"ok","response":{"type":"close"}}]}"#,
        ] {
            let c = Client::new(Answers(body), "libsql://db.example", None);
            let r = ready(c.query("select 1 as asked from refund_requests", vec![]));
            assert!(
                matches!(r, Err(HranaError::Protocol(_))),
                "K5: {body} reads as {:?}",
                r.map(|rows| rows.rows.len())
            );
        }
        let ok = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}},{"type":"ok","response":{"type":"close"}}]}"#;
        let c = Client::new(Answers(ok), "libsql://db.example", None);
        let rows = ready(c.query("select 1", vec![])).unwrap();
        assert!(rows.rows.is_empty(), "setup: an empty result is no rows");
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn a_client_carries_a_new_token_from_its_next_request_on() {
        let c = Client::new(
            Recorder::default(),
            "libsql://db.example",
            Some("old".into()),
        );
        assert_eq!(c.token().as_deref(), Some("old"));
        ready(c.execute("select 1", vec![])).unwrap();
        let clone = c.clone();
        c.set_token(Some("new".into()));
        ready(c.execute("select 1", vec![])).unwrap();
        assert_eq!(
            clone.token().as_deref(),
            Some("new"),
            "clones share the token"
        );
        let seen = c.http().bearers.lock().unwrap().clone();
        assert_eq!(seen, vec![Some("old".to_string()), Some("new".to_string())]);
        c.set_token(Some(String::new()));
        assert_eq!(c.token(), None, "an empty token is none, as in Client::new");
    }

    /// A transport that records every request's body and answers one empty result (or `answer`).
    #[derive(Default, Clone)]
    struct Bodies {
        sent: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
        answer: Option<&'static str>,
    }

    #[cfg(not(target_family = "wasm"))]
    impl HttpPost for Bodies {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            let v = serde_json::from_slice(&body).unwrap_or_default();
            self.sent.lock().unwrap().push(v);
            let ok = r#"{"results":[{"type":"ok","response":{"type":"batch","result":{"step_results":[],"step_errors":[]}}},{"type":"ok","response":{"type":"close"}}]}"#;
            let answer = self.answer.unwrap_or(ok);
            Box::pin(async move { Ok((200, answer.as_bytes().to_vec())) })
        }
    }

    /// FULLFLOW26: on sqld two transactions that read before they write, begun deferred, fail
    /// each other with "database is locked" (the token server's renewal and its drive pool's
    /// refill, at once); begun immediate, the second waits for the first's write lock.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn a_transaction_takes_the_write_lock_at_its_begin() {
        let c = Client::new(Bodies::default(), "http://127.0.0.1:8080", None);
        let _ = ready(c.transaction(&[Stmt::new("select 1", vec![])]));
        let sent = c.http().sent.lock().unwrap().clone();
        let steps = &sent[0]["requests"][0]["batch"]["steps"];
        assert_eq!(steps[0]["stmt"]["sql"], "BEGIN IMMEDIATE", "{steps}");
    }

    /// RF23 (AR1-2): `Tx::merge` appends the other transaction's steps - writes and checks - in
    /// their order, so what was planned apart commits as one; statements convert into a `Tx`
    /// with no check between them.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn rf23_merge_appends_the_steps_of_the_other_transaction_in_order() {
        let mut first = Tx::new();
        first.push(Stmt::new("insert into a(x) values(1)", vec![]));
        let mut second = Tx::new();
        second
            .cas(Stmt::new("update b set y = 2", vec![]), "b changed")
            .push(Stmt::new("insert into c(z) values(3)", vec![]));
        let second_writes = second.len();
        first.merge(second);
        assert_eq!(
            first.len(),
            1 + second_writes,
            "writes count across a merge"
        );
        let c = Client::new(Bodies::default(), "http://127.0.0.1:8080", None);
        let _ = ready(c.commit(&first));
        let sent = c.http().sent.lock().unwrap().clone();
        let steps = sent[0]["requests"][0]["batch"]["steps"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let sqls: Vec<&str> = steps
            .iter()
            .map(|s| s["stmt"]["sql"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(sqls.len(), 7, "{sqls:#?}");
        assert_eq!(sqls[0], "BEGIN IMMEDIATE");
        assert_eq!(sqls[1], "insert into a(x) values(1)");
        assert_eq!(sqls[2], "update b set y = 2");
        assert!(
            sqls[3].starts_with("select json(case when changes() = ?"),
            "the compare-and-set's check stays right behind its write: {}",
            sqls[3]
        );
        assert_eq!(sqls[4], "insert into c(z) values(3)");
        assert_eq!((sqls[5], sqls[6]), ("COMMIT", "ROLLBACK"));
        let listed: Tx = vec![
            Stmt::new("insert into a(x) values(1)", vec![]),
            Stmt::new("insert into b(y) values(2)", vec![]),
        ]
        .into();
        assert_eq!(listed.len(), 2);
        let arrayed = Tx::from([Stmt::new("select 1", vec![])]);
        assert_eq!(arrayed.len(), 1);
    }

    /// TESTREVIEW27 (hrana.rs:830): the step conditions are what make the batch one transaction.
    /// Each statement runs only once the one before it went through, COMMIT only after the last,
    /// and ROLLBACK whenever COMMIT did not run. A failed step is its statement's error, and a
    /// batch whose COMMIT did not run is never taken for done.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn a_failed_step_runs_no_later_step_nor_commit_and_rolls_back() {
        let stmts = [
            Stmt::new("insert into a(x) values(1)", vec![]),
            Stmt::new("insert into b(y) values(2)", vec![]),
        ];
        let c = Client::new(Bodies::default(), "http://127.0.0.1:8080", None);
        let undone = ready(c.transaction(&stmts));
        assert!(undone.is_err(), "no COMMIT result: not done");
        let sent = c.http().sent.lock().unwrap().clone();
        let steps = sent[0]["requests"][0]["batch"]["steps"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let sqls: Vec<&str> = steps
            .iter()
            .map(|s| s["stmt"]["sql"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(
            sqls,
            [
                "BEGIN IMMEDIATE",
                "insert into a(x) values(1)",
                "insert into b(y) values(2)",
                "COMMIT",
                "ROLLBACK"
            ]
        );
        assert!(steps[0].get("condition").is_none(), "BEGIN runs first");
        for (i, step) in steps.iter().enumerate().take(4).skip(1) {
            assert_eq!(
                step["condition"],
                json!({"type": "ok", "step": i - 1}),
                "step {i} runs only after step {} went through",
                i - 1
            );
        }
        assert_eq!(
            steps[4]["condition"],
            json!({"type": "not", "cond": {"type": "ok", "step": 3}}),
            "ROLLBACK whenever COMMIT did not run"
        );
        // the server's answer when the first insert fails: nothing after it ran, ROLLBACK did
        let failed = r#"{"results":[{"type":"ok","response":{"type":"batch","result":{"step_results":[{"cols":[],"rows":[],"affected_row_count":0},null,null,null,{"cols":[],"rows":[],"affected_row_count":0}],"step_errors":[null,{"message":"UNIQUE constraint failed: a.x"},null,null,null]}}},{"type":"ok","response":{"type":"close"}}]}"#;
        let http = Bodies {
            answer: Some(failed),
            ..Bodies::default()
        };
        let c = Client::new(http, "http://127.0.0.1:8080", None);
        match ready(c.transaction(&stmts)).err() {
            Some(HranaError::Stmt(msg, sql)) => {
                assert!(msg.contains("UNIQUE"), "{msg}");
                assert!(
                    sql.starts_with("insert into a"),
                    "the step that failed: {sql}"
                );
            }
            other => panic!("the failed step's error, not {other:?}"),
        }
    }

    /// The answer sqld gives a batch whose `BEGIN IMMEDIATE` it refused (a checkpoint holds the
    /// write slot for longer than the 100 ms busy timeout): step 0 errors, every later step and
    /// COMMIT are skipped, and ROLLBACK runs and errors (nothing to roll back).
    #[cfg(not(target_family = "wasm"))]
    const BEGIN_REFUSED: &str = r#"{"results":[{"type":"ok","response":{"type":"batch","result":{"step_results":[null,null,null,null,null],"step_errors":[{"message":"SQLite error: database is locked","code":"SQLITE_BUSY"},null,null,null,{"message":"SQLite error: cannot rollback - no transaction is active","code":"SQLITE_ERROR"}]}}},{"type":"ok","response":{"type":"close"}}]}"#;

    /// REVIEW28 P1-1: a refused `BEGIN IMMEDIATE` is the statement's definite error, not a maybe
    /// applied one. Read as "the transaction did not commit" (a protocol error, which may have
    /// applied) it made `payments::approve` keep a pool drive it had taken, forgotten by every
    /// retirement, and counted as sold quota.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn p1_1_a_failed_begin_is_the_statements_definite_error_not_a_maybe_applied_one() {
        use crate::outcome::MayHaveApplied;
        let stmts = [
            Stmt::new("insert into a(x) values(1)", vec![]),
            Stmt::new("insert into b(y) values(2)", vec![]),
        ];
        let http = Answers(BEGIN_REFUSED);
        let c = Client::new(http, "http://127.0.0.1:8080", None);
        match ready(c.transaction(&stmts)).err() {
            Some(e @ HranaError::Stmt(..)) => {
                assert!(!e.may_have_applied(), "{e}");
                let HranaError::Stmt(msg, sql) = e else {
                    unreachable!()
                };
                assert!(msg.contains("database is locked"), "{msg}");
                assert_eq!(sql, BEGIN);
            }
            other => panic!("the BEGIN's error, not {other:?}"),
        }
        // through a transaction with checks
        let mut tx = Tx::new();
        tx.extend(stmts.clone());
        match ready(c.commit(&tx)) {
            Err(TxError::Failed(e @ HranaError::Stmt(..))) => {
                assert!(!e.may_have_applied(), "{e}");
            }
            other => panic!("a failure that did not apply, not {other:?}"),
        }
        // an answer with no error anywhere and no COMMIT result is still unknown
        let c = Client::new(Bodies::default(), "http://127.0.0.1:8080", None);
        let undone = ready(c.transaction(&stmts));
        assert!(
            matches!(undone, Err(ref e @ HranaError::Protocol(_)) if e.may_have_applied()),
            "{undone:?}"
        );
    }

    /// REVIEW28 P1-2: a COMMIT that failed is surely undone only when the ROLLBACK after it found
    /// the transaction open. One whose ROLLBACK had nothing to roll back may have committed before
    /// it failed (a replicator taken during a stop, an fsync fault): its outcome is unknown.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn p1_2_a_commit_error_is_definite_only_when_the_rollback_found_the_transaction_open() {
        use crate::outcome::MayHaveApplied;
        let stmts = [Stmt::new("insert into a(x) values(1)", vec![])];
        let answer = |results: &str, errors: &str| -> &'static str {
            let body = format!(
                r#"{{"results":[{{"type":"ok","response":{{"type":"batch","result":{{"step_results":{results},"step_errors":{errors}}}}}}},{{"type":"ok","response":{{"type":"close"}}}}]}}"#
            );
            Box::leak(body.into_boxed_str())
        };
        let ok = r#"{"cols":[],"rows":[],"affected_row_count":0}"#;
        // (a) COMMIT failed (a deferred foreign key) and the ROLLBACK found the transaction open
        let fk = r#"{"message":"SQLite error: FOREIGN KEY constraint failed","code":"SQLITE_CONSTRAINT"}"#;
        let body = answer(
            &format!("[{ok},{ok},null,{ok}]"),
            &format!("[null,null,{fk},null]"),
        );
        let c = Client::new(Answers(body), "http://127.0.0.1:8080", None);
        match ready(c.transaction(&stmts)).err() {
            Some(e @ HranaError::Stmt(..)) => {
                assert!(!e.may_have_applied(), "{e}");
                assert!(e.to_string().contains("COMMIT"), "{e}");
            }
            other => panic!("the COMMIT's definite error, not {other:?}"),
        }
        // (b) COMMIT failed and the ROLLBACK had no transaction to roll back: unknown
        let io = r#"{"message":"SQLite error: disk I/O error","code":"SQLITE_IOERR"}"#;
        let none = r#"{"message":"SQLite error: cannot rollback - no transaction is active"}"#;
        let body = answer(
            &format!("[{ok},{ok},null,null]"),
            &format!("[null,null,{io},{none}]"),
        );
        let c = Client::new(Answers(body), "http://127.0.0.1:8080", None);
        match ready(c.transaction(&stmts)).err() {
            Some(e) => {
                assert!(e.may_have_applied(), "the outcome is unknown: {e}");
                assert!(!matches!(e, HranaError::Stmt(..)), "{e}");
                assert!(e.to_string().contains("disk I/O error"), "{e}");
            }
            None => panic!("a failed COMMIT is an error"),
        }
    }

    /// A transport that answers every request with `status` and `body`.
    struct Status(u16, &'static str);

    #[cfg(not(target_family = "wasm"))]
    impl HttpPost for Status {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            _body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            let (status, body) = (self.0, self.1.as_bytes().to_vec());
            Box::pin(async move { Ok((status, body)) })
        }
    }

    /// The answer of `results` (a pipeline's entries, `close` last) as a leaked body.
    #[cfg(not(target_family = "wasm"))]
    fn pipeline_answer(results: &[&str]) -> &'static str {
        Box::leak(format!(r#"{{"results":[{}]}}"#, results.join(",")).into_boxed_str())
    }

    /// REVIEW28 X-AR3-NA1: a pipeline of several statements goes on after a failed one, so what
    /// it fails with says "partial" and may have applied; one statement alone wrote nothing.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn x_ar3_na1_a_failed_statement_of_a_pipeline_of_several_may_have_applied() {
        use crate::outcome::MayHaveApplied;
        let ok = r#"{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[],"affected_row_count":1}}}"#;
        let failed =
            r#"{"type":"error","error":{"message":"SQLite error: UNIQUE constraint failed: t.x"}}"#;
        let close = r#"{"type":"ok","response":{"type":"close"}}"#;
        let two = [
            Stmt::new("insert into t(x) values(1)", vec![]),
            Stmt::new("insert into t(x) values(1)", vec![]),
        ];
        // the second of two failed: the first ran
        let answer = pipeline_answer(&[ok, failed, close]);
        let c = Client::new(Answers(answer), "http://127.0.0.1:8080", None);
        let e = ready(c.execute_many(&two)).unwrap_err();
        assert!(
            matches!(e, HranaError::Partial { at: 1, of: 2, .. }),
            "{e:?}"
        );
        assert!(e.may_have_applied(), "the first statement ran: {e}");
        assert_eq!(e.kind(), Some(StmtKind::Unique), "the kind sees through it");
        // the first of two failed: the second ran on its own all the same
        let answer = pipeline_answer(&[failed, ok, close]);
        let c = Client::new(Answers(answer), "http://127.0.0.1:8080", None);
        let e = ready(c.execute_many(&two)).unwrap_err();
        assert!(
            matches!(e, HranaError::Partial { at: 0, of: 2, .. }) && e.may_have_applied(),
            "{e:?}"
        );
        // one statement alone: surely not written
        let answer = pipeline_answer(&[failed, close]);
        let c = Client::new(Answers(answer), "http://127.0.0.1:8080", None);
        let e = ready(c.execute_many(&two[..1])).unwrap_err();
        assert!(matches!(e, HranaError::Stmt(..)), "{e:?}");
        assert!(!e.may_have_applied(), "{e}");
    }

    /// REVIEW28 X-AR3-NA3: SQLite's words are read in one place.
    #[test]
    fn x_ar3_na3_the_engines_words_are_read_in_one_place() {
        for (msg, want) in [
            (
                "SQLite error: no such table: share_grants",
                StmtKind::NoSuchTable,
            ),
            ("no such column: d.ban_until", StmtKind::NoSuchColumn),
            (
                "table drives has no column named ban_mac",
                StmtKind::NoSuchColumn,
            ),
            (
                "duplicate column name: renewed_by",
                StmtKind::DuplicateColumn,
            ),
            (
                "UNIQUE constraint failed: idempotent_answers.scope, idempotent_answers.key_hash",
                StmtKind::Unique,
            ),
            // RF13: a refused write slot is "not now", told apart from a statement that failed
            ("SQLite error: database is locked", StmtKind::Busy),
            ("database table is locked: objects", StmtKind::Busy),
            ("FOREIGN KEY constraint failed", StmtKind::Other),
        ] {
            assert_eq!(StmtKind::of_message(msg), want, "{msg}");
        }
        let said = "no such table: x";
        assert_eq!(
            HranaError::Transport(said.into()).kind(),
            None,
            "a transport failure is no statement's, whatever its text says"
        );
        assert!(HranaError::Stmt(said.into(), String::new()).is_schema_gap());
        assert!(
            !HranaError::Stmt("UNIQUE constraint failed: t.x".into(), String::new())
                .is_schema_gap()
        );
    }

    /// X-DELTA-NODE-DATA-14: a statement error that is not about the row used to be `Other`, so
    /// `Rejected`, so "the database judged the rows": a control database whose disk failed, was full
    /// or read-only, or whose token may not write `node_events`, made the node drop its queued
    /// events after three beats - the ones that explain the outage. The kinds are read from the
    /// engine's words AND from its code (the words are no contract, and a server may leave the code
    /// out), full and read-only are "not now" (`Busy`), an I/O failure is "the disk's, and the write
    /// may have reached it" (`NoAnswer`), a refused authorization needs a person (`Denied`); a
    /// constraint, a syntax error and the rest stay the statement's own (`Rejected`).
    #[test]
    fn x_delta_node_data_14_a_statement_error_that_is_not_about_the_row_is_not_a_rejection() {
        use crate::outcome::{Classified, Failure, Judged};
        for (msg, kind, failure) in [
            (
                "SQLite error: database or disk is full",
                StmtKind::Full,
                Failure::Busy,
            ),
            (
                "SQLite error: attempt to write a readonly database",
                StmtKind::ReadOnly,
                Failure::Busy,
            ),
            (
                "SQLite error: disk I/O error",
                StmtKind::Io,
                Failure::NoAnswer,
            ),
            (
                "SQLite error: unable to open database file",
                StmtKind::Io,
                Failure::NoAnswer,
            ),
            (
                "SQLite error: database disk image is malformed",
                StmtKind::Io,
                Failure::NoAnswer,
            ),
            (
                "SQLite error: not authorized",
                StmtKind::Auth,
                Failure::Denied,
            ),
            (
                "SQLite error: authorization denied",
                StmtKind::Auth,
                Failure::Denied,
            ),
            // a server that words it otherwise and names the code (error_text puts it after)
            (
                "a wording no release has [SQLITE_FULL]",
                StmtKind::Full,
                Failure::Busy,
            ),
            ("x [SQLITE_IOERR_WRITE]", StmtKind::Io, Failure::NoAnswer),
            ("x [SQLITE_CANTOPEN]", StmtKind::Io, Failure::NoAnswer),
            (
                "x [SQLITE_READONLY_DBMOVED]",
                StmtKind::ReadOnly,
                Failure::Busy,
            ),
            ("x [SQLITE_AUTH]", StmtKind::Auth, Failure::Denied),
            ("x [SQLITE_PERM]", StmtKind::Auth, Failure::Denied),
            ("x [SQLITE_LOCKED]", StmtKind::Busy, Failure::Busy),
            // what stays the statement's own
            (
                "UNIQUE constraint failed: node_events.id",
                StmtKind::Unique,
                Failure::Rejected,
            ),
            (
                "FOREIGN KEY constraint failed [SQLITE_CONSTRAINT]",
                StmtKind::Other,
                Failure::Rejected,
            ),
            (
                "NOT NULL constraint failed: node_events.kind",
                StmtKind::Other,
                Failure::Rejected,
            ),
            (
                "CHECK constraint failed: level [SQLITE_CONSTRAINT_CHECK]",
                StmtKind::Other,
                Failure::Rejected,
            ),
            (
                "near \"selec\": syntax error [SQLITE_ERROR]",
                StmtKind::Other,
                Failure::Rejected,
            ),
        ] {
            assert_eq!(StmtKind::of_message(msg), kind, "{msg}");
            let e = HranaError::Stmt(msg.into(), "insert into node_events".into());
            assert_eq!(e.failure(), failure, "{msg}");
            assert_eq!(
                Judged::of(&e).is_some(),
                failure == Failure::Rejected,
                "{msg}: only a statement the database judged may be dropped"
            );
            // through a pipeline of several statements the verdict is the failed statement's
            let partial = HranaError::Partial {
                at: 1,
                of: 3,
                cause: Box::new(e),
            };
            assert_eq!(partial.through_partial().failure(), failure, "{msg}");
            assert_eq!(partial.kind(), Some(kind), "{msg}");
        }
    }

    /// X-DELTA-NODE-DATA-14 through the pipeline: the error object's code reaches the caller's
    /// classification even when the message is a wording nobody knows, and a message without a code
    /// is classified by its words.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn x_delta_node_data_14_the_code_of_a_statement_error_is_read_too() {
        use crate::outcome::{Classified, Failure, MayHaveApplied};
        let close = r#"{"type":"ok","response":{"type":"close"}}"#;
        let ok = r#"{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[],"affected_row_count":1}}}"#;
        let two = [
            Stmt::new("insert into node_events(x) values(1)", vec![]),
            Stmt::new("insert into node_events(x) values(2)", vec![]),
        ];
        for (error, kind, failure) in [
            (
                r#"{"message":"the engine says something new","code":"SQLITE_FULL"}"#,
                StmtKind::Full,
                Failure::Busy,
            ),
            (
                r#"{"message":"SQLite error: disk I/O error","code":"SQLITE_IOERR"}"#,
                StmtKind::Io,
                Failure::NoAnswer,
            ),
            (
                r#"{"message":"SQLite error: not authorized"}"#,
                StmtKind::Auth,
                Failure::Denied,
            ),
            (
                r#"{"message":"SQLite error: UNIQUE constraint failed: t.x","code":"SQLITE_CONSTRAINT_UNIQUE"}"#,
                StmtKind::Unique,
                Failure::Rejected,
            ),
        ] {
            let answer =
                pipeline_answer(&[ok, &format!(r#"{{"type":"error","error":{error}}}"#), close]);
            let c = Client::new(Answers(answer), "http://127.0.0.1:8080", None);
            let e = ready(c.execute_many(&two)).unwrap_err();
            assert_eq!(e.kind(), Some(kind), "{error}: {e}");
            assert_eq!(e.through_partial().failure(), failure, "{error}");
            // the others ran: the call as a whole may have applied, whatever the failed one was
            assert!(e.may_have_applied(), "{error}");
        }
        // a statement alone: Busy and Denied wrote nothing, an I/O failure may have
        let one = |error: &str| {
            let answer =
                pipeline_answer(&[&format!(r#"{{"type":"error","error":{error}}}"#), close]);
            let c = Client::new(Answers(answer), "http://127.0.0.1:8080", None);
            ready(c.execute_many(&two[..1])).unwrap_err()
        };
        assert!(!one(r#"{"message":"x","code":"SQLITE_FULL"}"#).may_have_applied());
        assert!(!one(r#"{"message":"x","code":"SQLITE_AUTH"}"#).may_have_applied());
        assert!(one(r#"{"message":"x","code":"SQLITE_IOERR"}"#).may_have_applied());
        // the code is shown after the message, once
        let said = one(r#"{"message":"SQLite error: database or disk is full (SQLITE_FULL)","code":"SQLITE_FULL"}"#)
            .to_string();
        assert_eq!(said.matches("SQLITE_FULL").count(), 1, "{said}");
        let said = one(r#"{"message":"SQLite error: x","code":"SQLITE_FULL"}"#).to_string();
        assert!(said.contains("SQLite error: x [SQLITE_FULL]"), "{said}");
    }

    /// RF13 (REVIEW28 B2-3): every error of the database sorts into one `Failure` by the one
    /// `Classified` impl, and `MayHaveApplied` is that sorting (the answers it gave before are
    /// the third column: no behaviour moved). The event queue drops a batch only on a `Judged`
    /// (a `Rejected`): a refused token, a quota, a front that fails and an answer that does not
    /// read are kept for the next beat.
    #[test]
    fn rf13_a_database_error_sorts_into_one_failure() {
        use crate::outcome::{Classified, Failure, Judged, MayHaveApplied, Undoable};
        let stmt = |m: &str| HranaError::Stmt(m.into(), "insert into node_events".into());
        let http = |s: u16| HranaError::Http(s, "said".into());
        let table: Vec<(HranaError, Failure, bool)> = vec![
            // (the error, its failure, whether `MayHaveApplied` said it may have applied before)
            (
                HranaError::Transport("connection reset".into()),
                Failure::NoAnswer,
                true,
            ),
            (
                HranaError::Protocol("missing result".into()),
                Failure::NoAnswer,
                true,
            ),
            (
                HranaError::Partial {
                    at: 1,
                    of: 3,
                    cause: Box::new(stmt("UNIQUE constraint failed: node_events.id")),
                },
                Failure::NoAnswer,
                true,
            ),
            (
                stmt("UNIQUE constraint failed: t.x"),
                Failure::Rejected,
                false,
            ),
            (
                stmt("FOREIGN KEY constraint failed"),
                Failure::Rejected,
                false,
            ),
            (stmt("no such table: node_events"), Failure::Rejected, false),
            (
                stmt("SQLite error: database is locked"),
                Failure::Busy,
                false,
            ),
            (http(400), Failure::Rejected, false),
            (http(413), Failure::Rejected, false),
            (http(422), Failure::Rejected, false),
            (http(401), Failure::Denied, false),
            (http(403), Failure::Denied, false),
            (http(404), Failure::Denied, false),
            (http(409), Failure::Denied, false),
            (http(408), Failure::Busy, false),
            (http(429), Failure::Busy, false),
            (http(500), Failure::NoAnswer, true),
            (http(502), Failure::NoAnswer, true),
            (http(503), Failure::NoAnswer, true),
            (http(504), Failure::NoAnswer, true),
        ];
        for (e, want, applied_before) in table {
            assert_eq!(e.failure(), want, "{e}");
            assert_eq!(
                e.may_have_applied(),
                applied_before,
                "{e}: the answer MayHaveApplied gave before"
            );
            assert_eq!(e.may_have_applied(), want.may_have_applied(), "{e}");
            assert_eq!(
                Judged::of(&e).is_some(),
                want == Failure::Rejected,
                "{e}: only a rejection may drop what was sent"
            );
            assert_eq!(Undoable::of(&e).is_some(), !applied_before, "{e}");
        }
        // a pipeline of independent statements: the call may have applied (the others ran), and the
        // statement that failed is judged on its own (a batch of events drops on that)
        let partial = HranaError::Partial {
            at: 0,
            of: 2,
            cause: Box::new(stmt("CHECK constraint failed: level")),
        };
        assert_eq!(partial.failure(), Failure::NoAnswer);
        assert_eq!(partial.through_partial().failure(), Failure::Rejected);
        let locked = HranaError::Partial {
            at: 1,
            of: 2,
            cause: Box::new(stmt("database is locked")),
        };
        assert_eq!(locked.through_partial().failure(), Failure::Busy);
        assert_eq!(http(503).through_partial().failure(), Failure::NoAnswer);
        // a transaction: a check that did not hold judged the request; a failure is its request's
        let refused = TxError::Refused("changed meanwhile".into());
        assert_eq!(refused.failure(), Failure::Rejected);
        assert!(!refused.may_have_applied());
        let lost = TxError::Failed(HranaError::Transport("timed out".into()));
        assert_eq!(lost.failure(), Failure::NoAnswer);
        assert!(lost.may_have_applied());
        assert_eq!(TxError::Failed(http(429)).failure(), Failure::Busy);
    }

    /// REVIEW28 X-AR3-NA5: only an error status is the database front's answer; a redirect (or an
    /// informational status) is none, and the request may have gone anywhere.
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn x_ar3_na5_a_redirect_is_no_answer_of_the_database() {
        use crate::outcome::MayHaveApplied;
        for status in [301u16, 302, 307, 308, 100] {
            let c = Client::new(Status(status, "moved"), "http://127.0.0.1:8080", None);
            let e = ready(c.query("select 1", vec![])).unwrap_err();
            assert!(matches!(e, HranaError::Protocol(_)), "{status}: {e:?}");
            assert!(e.may_have_applied(), "{status}: {e}");
        }
        for (status, applied) in [
            (400u16, false),
            (401, false),
            (404, false),
            (429, false),
            (503, true),
        ] {
            let c = Client::new(Status(status, "no"), "http://127.0.0.1:8080", None);
            let e = ready(c.query("select 1", vec![])).unwrap_err();
            assert!(
                matches!(e, HranaError::Http(s, _) if s == status),
                "{status}: {e:?}"
            );
            assert_eq!(e.may_have_applied(), applied, "{status}: {e}");
        }
    }

    /// REVIEW28 X-AR3-N7: the typed accessors say what the lenient ones default.
    #[test]
    fn x_ar3_n7_typed_columns_say_what_the_lenient_ones_default() {
        let cols: Vec<String> = ["n", "t", "f", "z", "s", "b", "x", "half"]
            .iter()
            .map(|c| c.to_string())
            .collect();
        let values = vec![
            Value::Integer(5),
            Value::Text("hello".into()),
            Value::Integer(1),
            Value::Null,
            Value::Text("12".into()),
            Value::Blob(vec![1, 2]),
            Value::Text("not base64 !!".into()),
            Value::Float(2.5),
        ];
        let row = Row {
            cols: &cols,
            values: &values,
        };
        assert_eq!(row.int("n"), Ok(5));
        assert_eq!(row.int("s"), Ok(12), "a number SQLite kept as text");
        assert_eq!(row.int("z"), Err(ColumnError::Null("z".into())));
        assert!(
            matches!(row.int("t"), Err(ColumnError::Type { .. })),
            "text is no integer"
        );
        assert!(
            matches!(row.int("half"), Err(ColumnError::Type { .. })),
            "2.5 is no integer"
        );
        assert_eq!(row.int("gone"), Err(ColumnError::Missing("gone".into())));
        assert_eq!(
            (row.i64("t"), row.i64("z"), row.i64("gone")),
            (0, 0, 0),
            "the lenient ones"
        );
        assert_eq!(row.opt_int("z"), Ok(None));
        assert_eq!(row.opt_int("n"), Ok(Some(5)));
        assert!(row.opt_int("t").is_err());
        assert_eq!(
            row.opt_int("gone"),
            Err(ColumnError::Missing("gone".into()))
        );
        assert_eq!(row.text("t"), Ok("hello".into()));
        assert!(
            matches!(row.text("n"), Err(ColumnError::Type { .. })),
            "an integer is no text"
        );
        assert_eq!(row.opt_text("z"), Ok(None));
        assert_eq!(
            (row.str("n"), row.str("b")),
            ("5".into(), String::new()),
            "the lenient ones"
        );
        assert_eq!(row.flag("f"), Ok(true));
        assert_eq!(row.flag("z"), Err(ColumnError::Null("z".into())));
        assert!(!row.bool("z"), "the lenient one");
        assert_eq!(row.bytes("b"), Ok(vec![1, 2]));
        assert!(row.bytes("x").is_err(), "text that is no base64");
        assert!(row.blob("x").is_empty(), "the lenient one");
    }

    /// REVIEW28 X-AR3-N7: a value that does not read is an answer that does not read, never a NULL
    /// that a decision takes for "nothing".
    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn x_ar3_n7_a_value_that_does_not_read_is_an_error_not_null() {
        let body = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[{"name":"n"}],"rows":[[{"type":"integer","value":"12abc"}]]}}},{"type":"ok","response":{"type":"close"}}]}"#;
        let c = Client::new(Answers(body), "http://127.0.0.1:8080", None);
        let e = ready(c.query("select n from t", vec![])).unwrap_err();
        assert!(
            matches!(e, HranaError::Protocol(ref m) if m.contains("does not read")),
            "{e:?}"
        );
        let wire = json!({"type": "integer", "value": "12abc"});
        assert_eq!(Value::try_from_json(&wire), None);
        assert_eq!(Value::from_json(&wire), Value::Null, "the lenient decoder");
        assert_eq!(
            Value::try_from_json(&json!({"type": "null"})),
            Some(Value::Null)
        );
    }

    #[test]
    fn a_tokens_expiry_is_read_from_its_claims() {
        let claims = br#"{"a":"rw","exp":1798588800,"iat":1790812800}"#;
        let token = format!("eyJhbGciOiJFZERTQSJ9.{}.c2ln", crate::b64url(claims));
        assert_eq!(jwt_exp(&token), Some(1_798_588_800));
        let never = format!("h.{}.s", crate::b64url(br#"{"iat":1,"id":"db"}"#));
        assert_eq!(jwt_exp(&never), None, "Turso's expiration=never has no exp");
        assert_eq!(jwt_exp("not a jwt"), None);
    }

    /// K10 (`tls=0`): plaintext only to this machine, the VMs' host and reserved test names; any
    /// other host gets TLS whatever `?tls=0` or `http://` says.
    #[test]
    fn k10_tls_off_is_for_a_loopback_vm_or_test_host_only() {
        for (url, want) in [
            ("libsql://db.example.com?tls=0", "https://db.example.com"),
            ("http://203.0.113.5:8080", "https://203.0.113.5:8080"),
            (
                "http://127.0.0.1@evil.example:80/",
                "https://127.0.0.1@evil.example:80",
            ),
            (
                "http://localhost.evil.example",
                "https://localhost.evil.example",
            ),
            ("libsql://10.0.0.9:8080?tls=0", "https://10.0.0.9:8080"),
            ("libsql://127.0.0.1:8080?tls=0", "http://127.0.0.1:8080"),
            ("libsql://127.0.0.2:8080?tls=0", "http://127.0.0.2:8080"),
            ("http://[::1]:8080", "http://[::1]:8080"),
            ("http://localhost:8080", "http://localhost:8080"),
            ("libsql://10.0.2.2:8080?tls=0", "http://10.0.2.2:8080"),
            (
                "libsql://turso.dns-outage.test:8080?tls=0",
                "http://turso.dns-outage.test:8080",
            ),
            ("http://turso.invalid", "http://turso.invalid"),
        ] {
            assert_eq!(normalize_url(url), want, "{url}");
        }
        assert!(!plaintext_ok(""));
        assert!(!plaintext_ok("test"));
        assert!(!plaintext_ok("example.com"));
    }

    #[test]
    fn url_mapping() {
        assert_eq!(
            normalize_url("libsql://10.0.2.2:8080?tls=0"),
            "http://10.0.2.2:8080"
        );
        assert_eq!(
            normalize_url("libsql://db-org.turso.io"),
            "https://db-org.turso.io"
        );
        assert_eq!(
            normalize_url("http://127.0.0.1:8080/"),
            "http://127.0.0.1:8080"
        );
    }

    #[test]
    fn sql_split() {
        let v = split_sql("create table a(x); -- c;\ncreate table b(y -- z\n);\n");
        assert_eq!(v.len(), 2);
        assert!(v[1].starts_with("create table b"));
    }

    #[test]
    fn value_json() {
        let v = Value::from_json(&json!({"type":"integer","value":"42"}));
        assert_eq!(v, Value::Integer(42));
        assert_eq!(
            Value::from_json(&Value::Blob(vec![1, 2]).to_json()),
            Value::Blob(vec![1, 2])
        );
    }

    /// A database whose tables have the columns `have` (for `pragma table_info`), recording every
    /// statement in order.
    #[derive(Clone)]
    struct Tables {
        have: Vec<(&'static str, Vec<&'static str>)>,
        sent: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[cfg(not(target_family = "wasm"))]
    impl HttpPost for Tables {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut results = Vec::new();
            for r in v["requests"].as_array().cloned().unwrap_or_default() {
                let sql = r["stmt"]["sql"].as_str().unwrap_or("").to_string();
                if r["type"] == "execute" {
                    self.sent.lock().unwrap().push(sql.clone());
                }
                let table = sql
                    .strip_prefix("pragma table_info(")
                    .and_then(|t| t.strip_suffix(')'));
                let names: Vec<serde_json::Value> = match table {
                    Some(t) => self
                        .have
                        .iter()
                        .find(|(n, _)| *n == t)
                        .map(|(_, cols)| cols.clone())
                        .unwrap_or_default()
                        .iter()
                        .map(|c| json!([{"type": "text", "value": c}]))
                        .collect(),
                    None => vec![],
                };
                let result = json!({"cols": [{"name": "name"}], "rows": names});
                results
                    .push(json!({"type": "ok", "response": {"type": "execute", "result": result}}));
            }
            let out = serde_json::to_vec(&json!({ "results": results })).unwrap();
            Box::pin(async move { Ok((200, out)) })
        }
    }

    const SCHEMA: &str = "create table if not exists t (\n  id integer primary key, name text not null,\n  quota integer not null default 0, -- a comment, with a comma\n  note text,\n  unique(name, quota));\ncreate index if not exists t_note on t(note);\n";

    #[test]
    fn the_schema_names_every_column_and_no_table_constraint() {
        let cols = schema_columns(SCHEMA);
        let names: Vec<(&str, &str)> = cols
            .iter()
            .map(|(t, c, _)| (t.as_str(), c.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![("t", "id"), ("t", "name"), ("t", "quota"), ("t", "note")]
        );
        assert_eq!(cols[2].2, "integer not null default 0");
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn a_table_missing_columns_gets_each_added_once_before_its_indexes() {
        let db = Tables {
            have: vec![("t", vec!["id", "name"])],
            sent: Default::default(),
        };
        let c = Client::new(db.clone(), "http://127.0.0.1:1", None);
        let added = ready(c.add_missing_columns(SCHEMA)).unwrap();
        let pairs: Vec<(&str, &str)> = added
            .iter()
            .map(|(t, c)| (t.as_str(), c.as_str()))
            .collect();
        assert_eq!(pairs, vec![("t", "quota"), ("t", "note")]);
        db.sent.lock().unwrap().clear();
        ready(c.apply_schema(SCHEMA)).unwrap();
        let sent = db.sent.lock().unwrap().clone();
        let at = |prefix: &str| sent.iter().position(|s| s.starts_with(prefix));
        let (table, alter, index) = (
            at("create table").unwrap(),
            at("alter table t add column quota integer not null default 0").unwrap(),
            at("create index").unwrap(),
        );
        assert!(table < alter && alter < index, "{sent:#?}");
        assert!(
            !sent
                .iter()
                .any(|s| s.contains("add column id") || s.contains("add column name")),
            "only what is missing: {sent:#?}"
        );
    }
}
