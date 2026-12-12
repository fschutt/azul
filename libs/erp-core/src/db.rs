//! The database: the values, the errors and the trait every screen and every tool calls.
//!
//! The types and the signatures below are the contract of design section 14.2. Lane L0 wrote them.
//! Calls block: the UI calls them from an azul `Thread`, as AzMail and the vault do. Only
//! registered statements run (design section 3.3), and an error never holds a value of a row.
//!
//! lane L1: owns this file. It adds what the implementations need and keeps the signatures.

use std::fmt;
use std::path::PathBuf;

use serde_json::Value;

use crate::error::ErpError;
use crate::limits;
use crate::registry::Registry;

/// One value of the database.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    /// NULL.
    Null,
    /// An integer: a count, a flag (0 or 1), an amount in minor units.
    Int(i64),
    /// A real number.
    Real(f64),
    /// A text; a date is an ISO text.
    Text(String),
    /// Bytes.
    Blob(Vec<u8>),
}

impl Val {
    /// The value as JSON: null, a number, a text. Bytes are `{"blob": "<hex>"}`. A real that is
    /// not finite (a database holds none) is written as null.
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Val::Null => Value::Null,
            Val::Int(i) => Value::from(*i),
            Val::Real(r) => serde_json::Number::from_f64(*r).map_or(Value::Null, Value::Number),
            Val::Text(t) => Value::String(t.clone()),
            Val::Blob(b) => {
                let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
                let mut object = serde_json::Map::new();
                object.insert("blob".to_string(), Value::String(hex));
                Value::Object(object)
            }
        }
    }

    /// The value of a JSON value, as [`Val::to_json`] writes it.
    ///
    /// # Errors
    ///
    /// The reason, as a sentence, when the JSON is not a value of the database: a flag is 0 or 1
    /// and not a boolean, a list or an object is no value, an integer fits 64 bits.
    pub fn from_json(value: &Value) -> Result<Val, String> {
        match value {
            Value::Null => Ok(Val::Null),
            Value::Bool(_) => Err("a flag is written as 0 or 1, not as true or false".to_string()),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Ok(Val::Int(i))
                } else if n.is_u64() {
                    Err("an integer is over 64 bits".to_string())
                } else {
                    n.as_f64().map(Val::Real).ok_or_else(|| "a number is not finite".to_string())
                }
            }
            Value::String(s) => Ok(Val::Text(s.clone())),
            Value::Object(object) => match (object.len(), object.get("blob")) {
                (1, Some(Value::String(hex))) => decode_hex(hex).map(Val::Blob),
                _ => Err("an object is no value, except {\"blob\": \"<hex>\"}".to_string()),
            },
            Value::Array(_) => Err("a list is no value".to_string()),
        }
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(text.len() / 2);
    let mut pairs = text.as_bytes().chunks_exact(2);
    for pair in pairs.by_ref() {
        match pair {
            [high, low] => match (hex_digit(*high), hex_digit(*low)) {
                (Some(h), Some(l)) => bytes.push(h * 16 + l),
                _ => return Err("the bytes of a blob are hex digits".to_string()),
            },
            _ => return Err("the bytes of a blob are hex digits".to_string()),
        }
    }
    if pairs.remainder().is_empty() {
        Ok(bytes)
    } else {
        Err("the hex text of a blob has an odd length".to_string())
    }
}

impl From<i64> for Val {
    fn from(value: i64) -> Self {
        Val::Int(value)
    }
}

impl From<&str> for Val {
    fn from(value: &str) -> Self {
        Val::Text(value.to_string())
    }
}

impl From<String> for Val {
    fn from(value: String) -> Self {
        Val::Text(value)
    }
}

/// The rows a statement returned: the column names, then one `Vec<Val>` per row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    /// The column names, in the order of every row.
    pub columns: Vec<String>,
    /// The rows.
    pub rows: Vec<Vec<Val>>,
}

impl Rows {
    /// The value of `column` in row number `row`.
    #[must_use]
    pub fn get(&self, row: usize, column: &str) -> Option<&Val> {
        let at = self.columns.iter().position(|c| c == column)?;
        self.rows.get(row)?.get(at)
    }
}

/// The rows a transaction wrote: the table and the primary key of each. The change log is made of
/// them (design section 7.3).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Touched(pub Vec<(String, Vec<Val>)>);

/// The caps of one database: rows per query, bytes per text, parameters per statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most rows one query returns.
    pub max_rows: usize,
    /// The longest text, in bytes.
    pub max_text_bytes: usize,
    /// The most parameters of one statement.
    pub max_params: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_rows: limits::MAX_ROWS,
            max_text_bytes: limits::MAX_TEXT_BYTES,
            max_params: limits::MAX_PARAMS,
        }
    }
}

/// Why a call of the database failed. No variant holds a value of a row, a password or an amount.
#[derive(Clone, Debug, PartialEq)]
pub enum DbError {
    /// No statement of this name is registered.
    UnknownStatement(String),
    /// An argument is missing, too many, or of the wrong type: the statement, the parameter and why.
    BadArgument {
        /// The statement.
        statement: String,
        /// The parameter.
        param: String,
        /// What is wrong.
        why: String,
    },
    /// The statement would return more rows than the cap.
    TooManyRows {
        /// The statement.
        statement: String,
        /// The cap.
        cap: usize,
    },
    /// A constraint of the database refused the write (the name of the constraint, never a value).
    Constraint(String),
    /// The engine's own message, with no value in it.
    Sql(String),
    /// The database is in use by another writer.
    Busy,
    /// The database was opened read only.
    ReadOnly,
    /// The function is not built yet.
    NotBuilt(ErpError),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownStatement(name) => write!(f, "no statement is registered as {name}"),
            Self::BadArgument { statement, param, why } => {
                write!(f, "{statement}: the argument {param} is not accepted: {why}")
            }
            Self::TooManyRows { statement, cap } => {
                write!(f, "{statement} returns more than {cap} rows: narrow the filter")
            }
            Self::Constraint(name) => write!(f, "the database refused the change: {name}"),
            Self::Sql(message) => write!(f, "the database failed: {message}"),
            Self::Busy => write!(f, "the database is in use: try again"),
            Self::ReadOnly => write!(f, "the database is read only"),
            Self::NotBuilt(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for DbError {}

impl From<ErpError> for DbError {
    fn from(error: ErpError) -> Self {
        Self::NotBuilt(error)
    }
}

/// A transaction: the statements it runs commit together or not at all.
pub trait Tx {
    /// Runs a registered statement inside the transaction.
    ///
    /// # Errors
    ///
    /// A [`DbError`]; the transaction rolls back when its closure returns one.
    fn run(&mut self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError>;
}

/// The database every screen and every tool calls. Object safe: the app holds a `&dyn ErpDb`.
pub trait ErpDb: Send + Sync {
    /// The registry the statements come from.
    fn registry(&self) -> &Registry;

    /// Runs a registered statement, by name. Nothing else runs.
    ///
    /// # Errors
    ///
    /// [`DbError::UnknownStatement`] for a name that is not registered, [`DbError::BadArgument`]
    /// for a wrong argument, the other variants for what the engine says.
    fn run(&self, statement: &str, args: &[(&str, Val)]) -> Result<Rows, DbError>;

    /// Runs `f` in one transaction and returns the rows it wrote. An error of `f` rolls back.
    ///
    /// # Errors
    ///
    /// The error of `f`, or of the commit.
    fn transaction(&self, f: &mut dyn FnMut(&mut dyn Tx) -> Result<(), DbError>) -> Result<Touched, DbError>;

    /// The row of `table` with primary key `pk`, as `(column, value)` in column order. The change
    /// log writes row images, not statements.
    ///
    /// # Errors
    ///
    /// A [`DbError`] for an unknown table or a primary key of the wrong length.
    fn row_image(&self, table: &str, pk: &[Val]) -> Result<Option<Vec<(String, Val)>>, DbError>;

    /// The engine's own integrity check and the foreign key check.
    ///
    /// # Errors
    ///
    /// A [`DbError`] that names the table, never a value.
    fn integrity_check(&self) -> Result<(), DbError>;
}

/// The folder of this device's own state for the app `app`: the database file lives here. It is
/// never inside the synced data root.
///
/// The base folder is settled with `azlin-appkit` (open item OI-8 of the design). Until then it is a
/// folder of the working directory, so that nothing is written anywhere surprising. The app name is
/// cut to letters, digits, `-`, `_` and `.`, and a name without any of them becomes `app`.
///
/// lane L1
#[must_use]
pub fn device_state_dir(app: &str) -> PathBuf {
    let name: String = app
        .chars()
        .take(64)
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .collect();
    let name = if name.chars().all(|c| c == '.' || c == '_') { "app".to_string() } else { name };
    PathBuf::from(DEVICE_STATE_BASE).join(name)
}

/// The base folder of [`device_state_dir`] until OI-8 is settled.
pub const DEVICE_STATE_BASE: &str = "azerp-device-state";

#[cfg(test)]
#[path = "db_test.rs"]
mod db_test;
