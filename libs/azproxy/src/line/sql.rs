//! A MySQL server for the PHP that runs in a visitor's browser: `mysqli` and PDO find on this stream what they expect, and every statement
//! goes to the one gate of the relay ([`crate::relay::Relay::execute`]), the same that `POST /_azl/sql` uses.
//!
//! This is the protocol alone, bytes in and bytes out. It knows three kinds of texts: a call of an approved statement ([`super::callsql`]), a
//! setting that a driver sends ([`super::settings`], answered here), and, when the owner allows texts, one whose template is approved, which
//! becomes the call of that statement. What the gate gets is always a handle with values; the text of the visitor goes nowhere. The user and
//! the password of the sign-in mean nothing: who asks is known by the token of the socket.
//!
//! One command after the other: while the gate works, what comes meanwhile waits in the stream, inside its credit.

use std::collections::BTreeMap;

use crate::relay::{
    backend::{BindValue, Column, QueryResult, RelayError},
    MAX_REQUEST_BYTES,
};

use super::{
    callsql::{self, as_value, Call},
    settings::{self, About, Own},
};

/// The longest command: the same as the body of `POST /_azl/sql`.
pub const MOST_COMMAND: usize = MAX_REQUEST_BYTES;
/// The longest name of a database: 64 letters.
const MOST_NAME: usize = 256;
/// The longest sign-in.
const MOST_LOGIN: usize = 16 * 1024;
/// The most bytes of one answer.
pub const MOST_ANSWER: usize = 4 * 1024 * 1024;
/// What a prepared statement takes beside its values.
const PREPARED: usize = 256;
/// The prepared statements of one connection, and the bytes that they keep.
const MOST_PREPARED: usize = 256;
const MOST_KEPT: usize = 1024 * 1024;

const CLIENT_CONNECT_WITH_DB: u32 = 1 << 3;
const CLIENT_PROTOCOL_41: u32 = 1 << 9;
const CLIENT_SSL: u32 = 1 << 11;
const CLIENT_SECURE_CONNECTION: u32 = 1 << 15;
const CLIENT_PLUGIN_AUTH: u32 = 1 << 19;
/// LONG_PASSWORD, FOUND_ROWS, LONG_FLAG, CONNECT_WITH_DB, IGNORE_SPACE, PROTOCOL_41, TRANSACTIONS, SECURE_CONNECTION, MULTI_RESULTS,
/// PS_MULTI_RESULTS, PLUGIN_AUTH. Not offered: TLS (the socket has it), compression, several statements in one text, files of the client.
const OFFERED: u32 = 1 | (1 << 1) | (1 << 2) | CLIENT_CONNECT_WITH_DB | (1 << 8) | CLIENT_PROTOCOL_41 | (1 << 13) | CLIENT_SECURE_CONNECTION | (1 << 17) | (1 << 18) | CLIENT_PLUGIN_AUTH;
static PLUGIN: &str = "mysql_native_password";
/// utf8mb4_general_ci, and the number that says "bytes".
const TEXT_SET: u16 = 45;
const BYTE_SET: u16 = 63;

const STATUS_IN_TRANSACTION: u16 = 1;
const STATUS_AUTOCOMMIT: u16 = 2;

const COM_QUIT: u8 = 0x01;
const COM_INIT_DB: u8 = 0x02;
const COM_QUERY: u8 = 0x03;
const COM_STATISTICS: u8 = 0x09;
const COM_PING: u8 = 0x0E;
const COM_STMT_PREPARE: u8 = 0x16;
const COM_STMT_EXECUTE: u8 = 0x17;
const COM_STMT_SEND_LONG_DATA: u8 = 0x18;
const COM_STMT_CLOSE: u8 = 0x19;
const COM_STMT_RESET: u8 = 0x1A;
const COM_RESET_CONNECTION: u8 = 0x1F;

const TYPE_DOUBLE: u8 = 0x05;
const TYPE_NULL: u8 = 0x06;
const TYPE_LONGLONG: u8 = 0x08;
const TYPE_BIT: u8 = 0x10;
const TYPE_JSON: u8 = 0xF5;
const TYPE_NEWDECIMAL: u8 = 0xF6;
const TYPE_BLOB: u8 = 0xFC;
const TYPE_VAR_STRING: u8 = 0xFD;
const TYPE_STRING: u8 = 0xFE;
const UNSIGNED: u16 = 0x20;
const BINARY: u16 = 0x80;

/// The approved statement that a text stands for: its handle, and its values.
pub trait Names {
    /// # Errors
    ///
    /// [`RelayError::Denied`] when the site takes no texts, or the text is none of the approved ones.
    fn named(&self, text: &str) -> Result<Call, RelayError>;
}

/// What the one who holds the stream has to do next.
#[derive(Debug, PartialEq)]
pub enum Step {
    Send(Vec<u8>),
    /// Runs a statement at the gate and says how it went with [`Session::answered`]; nothing else is read before.
    Run { handle: String, args: Vec<BindValue> },
    /// Begins or ends a transaction, and says how it went with [`Session::settled`].
    Turn(Turn),
    /// The connection is over.
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Begin,
    Commit,
    Rollback,
}

enum What {
    Call(Call),
    Own(String),
}

struct Prepared {
    what: What,
    open: usize,
    /// The types of the values, as the last execution named them.
    types: Vec<[u8; 2]>,
    /// Values that came in pieces, and whether one of them cannot be used.
    long: BTreeMap<usize, Vec<u8>>,
    spoiled: bool,
    /// What it takes of [`MOST_KEPT`].
    bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Login,
    Ready,
    /// The gate works; the answer is in the binary form when it is true.
    Busy(bool),
    Over,
}

/// Where the name of the database comes from. The browser's copy of the app has a made-up name in its settings, and the site has one database, so
/// the first name that the app says is accepted. PDO says it while it signs in; WordPress signs in without a name and says it with the next
/// command. A second, different name means another database and is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Name {
    Ours,
    Apps,
}

/// One connection of `mysqli` or PDO.
pub struct Session {
    phase: Phase,
    about: About,
    name: Name,
    /// What came and was not used yet: from `at` on.
    held: Vec<u8>,
    at: usize,
    /// The commands that were taken out, ever: whoever waits for the end of one sees that another one has begun.
    commands: u64,
    /// The number of the next packet of the answer.
    seq: u8,
    prepared: BTreeMap<u32, Prepared>,
    last_id: u32,
    kept: usize,
    in_transaction: bool,
    /// The bytes that the page may send again, since [`Session::take_used`].
    used: usize,
    /// How many of the bytes of `held` are in that count already: a long command needs more credit than a stream begins with.
    credited: usize,
}

fn error(number: u16, state: &str, text: &str) -> Vec<u8> {
    let mut out = vec![0xFF];
    out.extend_from_slice(&number.to_le_bytes());
    out.push(b'#');
    out.extend_from_slice(state.as_bytes());
    out.extend(text.bytes().take(500));
    out
}

/// An error of the gate as MySQL says it: programs look at the number, people at the text.
fn error_of(why: &RelayError) -> Vec<u8> {
    let text = format!("{}: {}", why.code(), why.visitor_text().trim_start_matches(why.code()).trim_start_matches(": "));
    match why {
        RelayError::Denied { .. } => error(1142, "42000", &text),
        RelayError::BadRequest(_) => error(1210, "HY000", &text),
        RelayError::RateLimited { .. } => error(1226, "42000", &text),
        RelayError::Busy { .. } | RelayError::Full(_) => error(1205, "HY000", &text),
        RelayError::Backend(said) => {
            let number = said.strip_prefix("MySQL error ").and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u16>().ok()).filter(|number| *number >= 1000);
            match number {
                Some(number @ (1048 | 1062 | 1216 | 1217 | 1451 | 1452 | 1557 | 1586)) => error(number, "23000", &text),
                Some(1146) => error(1146, "42S02", &text),
                Some(1213) => error(1213, "40001", &text),
                Some(number) => error(number, "HY000", &text),
                None => error(1105, "HY000", &text),
            }
        }
        _ => error(1105, "HY000", &text),
    }
}

fn lenenc(out: &mut Vec<u8>, number: u64) {
    let bytes = number.to_le_bytes();
    match number {
        0..=250 => out.push(bytes[0]),
        251..=0xFFFF => {
            out.push(0xFC);
            out.extend_from_slice(&bytes[..2]);
        }
        0x1_0000..=0xFF_FFFF => {
            out.push(0xFD);
            out.extend_from_slice(&bytes[..3]);
        }
        _ => {
            out.push(0xFE);
            out.extend_from_slice(&bytes);
        }
    }
}

fn lenenc_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    lenenc(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// Reads bytes of the client in order; `None` when they are cut.
struct Take<'a>(&'a [u8]);

impl<'a> Take<'a> {
    fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let (now, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(now)
    }

    fn number(&mut self, count: usize) -> Option<u64> {
        Some(self.bytes(count)?.iter().rev().fold(0, |sum, byte| (sum << 8) | u64::from(*byte)))
    }

    fn lenenc(&mut self) -> Option<&'a [u8]> {
        let len = match self.number(1)? {
            0xFC => self.number(2)?,
            0xFD => self.number(3)?,
            0xFE => self.number(8)?,
            0xFB | 0xFF => return None,
            short => short,
        };
        self.bytes(usize::try_from(len).ok()?)
    }

    fn until_zero(&mut self) -> Option<&'a [u8]> {
        let end = self.0.iter().position(|byte| *byte == 0)?;
        let text = self.bytes(end)?;
        self.bytes(1)?;
        Some(text)
    }
}

/// How a column is sent: the type, the flags, the character set, the digits after the point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    kind: u8,
    flags: u16,
    set: u16,
    decimals: u8,
}

/// The number of a cell as 64 bits, and whether it is below 0.
fn whole(cell: &BindValue) -> Option<(u64, bool)> {
    match cell {
        BindValue::Int(number) => Some((*number as u64, *number < 0)),
        BindValue::Text(text) | BindValue::Decimal(text) => match text.parse::<i64>() {
            Ok(number) => Some((number as u64, number < 0)),
            Err(_) => text.parse::<u64>().ok().map(|number| (number, false)),
        },
        _ => None,
    }
}

fn real(cell: &BindValue) -> Option<f64> {
    match cell {
        BindValue::Int(number) => Some(*number as f64),
        BindValue::Float(number) => Some(*number),
        _ => None,
    }
}

/// The type of a column, by what the database said and by what its cells are: a cell that is not what the type says makes the column a text,
/// because a driver would read the bytes of a number in it. In the binary form dates are texts, which is what PHP makes of them anyway.
fn shape(column: &Column, cells: &[&BindValue], binary: bool) -> Shape {
    let text = Shape { kind: TYPE_VAR_STRING, flags: 0, set: TEXT_SET, decimals: 31 };
    let number = |kind, flags, decimals| Shape { kind, flags: flags | BINARY, set: BYTE_SET, decimals };
    let cells: Vec<&BindValue> = cells.iter().filter(|cell| ***cell != BindValue::Null).copied().collect();
    let bytes = cells.iter().any(|cell| matches!(cell, BindValue::Blob(_)));
    let name = column.sql_type.to_ascii_uppercase();
    let (is_int, is_real) = (matches!(name.as_str(), "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "BIGINT" | "INTEGER" | "YEAR"), matches!(name.as_str(), "FLOAT" | "DOUBLE" | "REAL"));
    let known = matches!(name.as_str(), "DECIMAL" | "NULL" | "TIMESTAMP" | "DATE" | "TIME" | "DATETIME" | "VARCHAR" | "CHAR" | "BIT" | "JSON" | "ENUM" | "SET" | "BLOB" | "GEOMETRY");
    // A database without types (SQLite) says nothing, or a word of its own.
    let loose = !is_int && !is_real && !known && !cells.is_empty();
    if is_int || (loose && cells.iter().all(|cell| matches!(cell, BindValue::Int(_)))) {
        let numbers: Option<Vec<(u64, bool)>> = cells.iter().map(|cell| whole(cell)).collect();
        return match numbers {
            Some(numbers) if numbers.iter().all(|(number, below)| *below || *number <= i64::MAX as u64) => number(TYPE_LONGLONG, 0, 0),
            Some(numbers) if !numbers.iter().any(|(_, below)| *below) => number(TYPE_LONGLONG, UNSIGNED, 0),
            _ => text,
        };
    }
    if is_real || (loose && cells.iter().all(|cell| real(cell).is_some())) {
        return if cells.iter().all(|cell| real(cell).is_some_and(f64::is_finite)) { number(TYPE_DOUBLE, 0, 31) } else { text };
    }
    let kind = match name.as_str() {
        "DECIMAL" => return Shape { kind: TYPE_NEWDECIMAL, flags: BINARY, set: BYTE_SET, decimals: 0 },
        "NULL" if cells.is_empty() => TYPE_NULL,
        "BIT" => return number(TYPE_BIT, UNSIGNED, 0),
        "JSON" => TYPE_JSON,
        "TIMESTAMP" if !binary => 0x07,
        "DATE" if !binary => 0x0A,
        "TIME" if !binary => 0x0B,
        "DATETIME" if !binary => 0x0C,
        "CHAR" | "ENUM" | "SET" => TYPE_STRING,
        "BLOB" | "GEOMETRY" => TYPE_BLOB,
        _ => TYPE_VAR_STRING,
    };
    if bytes { Shape { kind, flags: BINARY, set: BYTE_SET, decimals: 0 } } else { Shape { kind, ..text } }
}

/// A number as MySQL writes it: with an exponent when there would be more than 15 digits before the point, or 14 zeros behind it.
fn real_text(number: f64) -> String {
    let short = format!("{number:e}");
    let exponent = short.split_once('e').and_then(|(_, exponent)| exponent.parse::<i32>().ok()).unwrap_or(0);
    if (-15..15).contains(&exponent) { number.to_string() } else { short }
}

/// The text of a cell.
fn cell_text(cell: &BindValue) -> Vec<u8> {
    match cell {
        BindValue::Null => Vec::new(),
        BindValue::Int(number) => number.to_string().into_bytes(),
        BindValue::Float(number) => real_text(*number).into_bytes(),
        BindValue::Text(text) | BindValue::Decimal(text) => text.clone().into_bytes(),
        BindValue::Blob(bytes) => bytes.clone(),
    }
}

impl Session {
    /// A connection, and the greeting that is sent first.
    #[must_use]
    pub fn new(database: &str, number: u32, salt: [u8; 20]) -> (Session, Vec<u8>) {
        let mut session = Session {
            phase: Phase::Login,
            about: About { number, database: database.to_string(), found_rows: Some(0), ..About::default() },
            name: Name::Ours,
            held: Vec::new(),
            at: 0,
            commands: 0,
            seq: 0,
            prepared: BTreeMap::new(),
            last_id: 0,
            kept: 0,
            in_transaction: false,
            used: 0,
            credited: 0,
        };
        let offered = OFFERED.to_le_bytes();
        let mut hello = vec![10];
        hello.extend_from_slice(settings::VERSION.as_bytes());
        hello.push(0);
        hello.extend_from_slice(&number.to_le_bytes());
        hello.extend_from_slice(&salt[..8]);
        hello.push(0);
        hello.extend_from_slice(&offered[..2]);
        hello.push(TEXT_SET as u8);
        hello.extend_from_slice(&STATUS_AUTOCOMMIT.to_le_bytes());
        hello.extend_from_slice(&offered[2..]);
        hello.push(21);
        hello.extend_from_slice(&[0; 10]);
        hello.extend_from_slice(&salt[8..]);
        hello.push(0);
        hello.extend_from_slice(PLUGIN.as_bytes());
        hello.push(0);
        let mut out = Vec::new();
        session.packet(&mut out, &hello);
        (session, out)
    }

    /// Adds what came on the stream.
    pub fn feed(&mut self, bytes: &[u8]) {
        if self.phase != Phase::Over {
            // What was used goes once for each piece that comes, and not once for each command.
            self.held.drain(..self.at);
            self.at = 0;
            self.held.extend_from_slice(bytes);
        }
    }

    /// The bytes that were used up since the last call: the page may send as many again.
    pub fn take_used(&mut self) -> usize {
        std::mem::take(&mut self.used)
    }

    #[must_use]
    pub fn is_in_transaction(&self) -> bool {
        self.in_transaction
    }

    /// The bytes that are held here.
    #[must_use]
    pub fn size(&self) -> usize {
        self.held.capacity() + self.kept
    }

    /// The commands that were taken so far, and whether the next one has begun and its rest is missing. One that is whole and waits for its
    /// place at the gate is not cut.
    #[must_use]
    pub fn progress(&self) -> (u64, bool) {
        let rest = &self.held[self.at..];
        let is_cut = match rest {
            [] => false,
            [a, b, c, _, body @ ..] => body.len() < usize::from(*a) | usize::from(*b) << 8 | usize::from(*c) << 16,
            _ => true,
        };
        (self.commands, is_cut)
    }

    /// Whether the page waits for this side: for an answer, or for the place of a command that is whole.
    #[must_use]
    pub fn is_waited_for(&self) -> bool {
        self.is_busy() || (self.at < self.held.len() && !self.progress().1)
    }

    /// Whether the sign-in is still waited for.
    #[must_use]
    pub fn is_new(&self) -> bool {
        self.phase == Phase::Login
    }

    /// Whether nothing more is read or said here.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.phase == Phase::Over
    }

    /// Whether an answer is waited for.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(self.phase, Phase::Busy(_))
    }

    fn packet(&mut self, out: &mut Vec<u8>, payload: &[u8]) {
        // An answer is below 16 MiB as a whole, so no packet of it goes on in another one.
        let size = u32::try_from(payload.len()).unwrap_or(0).to_le_bytes();
        out.extend_from_slice(&[size[0], size[1], size[2], self.seq]);
        out.extend_from_slice(payload);
        self.seq = self.seq.wrapping_add(1);
    }

    fn one(&mut self, payload: &[u8]) -> Step {
        let mut out = Vec::with_capacity(payload.len() + 4);
        self.packet(&mut out, payload);
        Step::Send(out)
    }

    fn status(&self) -> u16 {
        if self.in_transaction { STATUS_IN_TRANSACTION } else { STATUS_AUTOCOMMIT }
    }

    fn ok(&mut self, affected: u64, id: u64) -> Step {
        let mut out = vec![0];
        lenenc(&mut out, affected);
        lenenc(&mut out, id);
        out.extend_from_slice(&self.status().to_le_bytes());
        out.extend_from_slice(&self.warned().to_le_bytes());
        self.one(&out)
    }

    fn warned(&self) -> u16 {
        u16::try_from(self.about.warnings.len()).unwrap_or(u16::MAX)
    }

    fn over(&mut self, payload: &[u8]) -> Step {
        self.phase = Phase::Over;
        self.gone(self.held.len() - self.at);
        self.held = Vec::new();
        self.at = 0;
        self.one(payload)
    }

    /// `count` bytes were used.
    fn gone(&mut self, count: usize) {
        let before = self.credited.min(count);
        self.credited -= before;
        self.used += count - before;
    }

    /// Takes the next whole packet out of what came: its number, and its bytes. The error is what the client is told before the end.
    fn command(&mut self) -> Result<Option<Vec<u8>>, Step> {
        let Some(head) = self.held.get(self.at..self.at + 4) else { return Ok(None) };
        let len = usize::from(head[0]) | usize::from(head[1]) << 8 | usize::from(head[2]) << 16;
        let seq = head[3];
        if len > if self.phase == Phase::Login { MOST_LOGIN } else { MOST_COMMAND } {
            self.seq = seq.wrapping_add(1);
            return Err(self.over(&error(1153, "08S01", "AZ_TOO_LARGE: Got a packet bigger than 'max_allowed_packet' bytes")));
        }
        let Some(command) = self.held.get(self.at + 4..self.at + 4 + len) else { return Ok(None) };
        let command = command.to_vec();
        self.at += 4 + len;
        self.commands += 1;
        if self.at == self.held.len() {
            self.held = Vec::new();
            self.at = 0;
        }
        self.gone(4 + len);
        self.seq = seq.wrapping_add(1);
        Ok(Some(command))
    }

    /// What to do next; `None` when more bytes are needed, or an answer of the gate, or when `left` is used up: each command takes 1 of it and
    /// 1 more for each 256 bytes, so that no page has the thread of all the others for long.
    pub fn next(&mut self, names: &dyn Names, left: &mut usize) -> Option<Step> {
        loop {
            if !matches!(self.phase, Phase::Login | Phase::Ready) || *left == 0 {
                return None;
            }
            let command = match self.command() {
                Ok(Some(command)) => command,
                Ok(None) => {
                    // The rest of a packet is waited for: it is bounded by the longest command, not by the credit.
                    let waits = self.held.len() - self.at;
                    self.used += waits - self.credited;
                    self.credited = waits;
                    return None;
                }
                Err(step) => return Some(step),
            };
            *left = left.saturating_sub(1 + command.len() / 256);
            if self.phase == Phase::Login {
                return Some(self.login(&command));
            }
            let (first, rest) = command.split_first().map_or((0, &[][..]), |(first, rest)| (*first, rest));
            // SHOW WARNINGS and the like speak of the statement before.
            if !matches!(first, COM_QUERY | COM_STMT_CLOSE | COM_STMT_SEND_LONG_DATA | COM_PING) {
                self.about.warnings.clear();
            }
            let step = match first {
                COM_QUIT => {
                    self.phase = Phase::Over;
                    Some(Step::Over)
                }
                COM_PING => Some(self.ok(0, 0)),
                COM_STATISTICS => Some(self.one(b"Uptime: 1  Threads: 1")),
                COM_INIT_DB if self.name == Name::Ours => Some(self.named(rest.to_vec())),
                COM_INIT_DB if rest == self.about.database.as_bytes() => Some(self.ok(0, 0)),
                COM_INIT_DB => Some(self.one(&error(1044, "42000", "AZ_DENIED: this site has one database, and it has another name"))),
                COM_RESET_CONNECTION => {
                    self.prepared.clear();
                    self.kept = 0;
                    self.about = About { number: self.about.number, database: std::mem::take(&mut self.about.database), found_rows: Some(0), ..About::default() };
                    if self.in_transaction { Some(self.turn(Turn::Rollback)) } else { Some(self.ok(0, 0)) }
                }
                COM_QUERY => Some(self.query(rest, names)),
                COM_STMT_PREPARE => Some(self.prepare(rest, names)),
                COM_STMT_EXECUTE => Some(self.execute(rest)),
                COM_STMT_SEND_LONG_DATA => {
                    self.long_data(rest);
                    None
                }
                COM_STMT_CLOSE => {
                    if let Some(gone) = Take(rest).number(4).and_then(|id| self.prepared.remove(&u32::try_from(id).ok()?)) {
                        self.kept -= gone.bytes;
                    }
                    None
                }
                COM_STMT_RESET => {
                    let found = Take(rest).number(4).and_then(|id| self.prepared.get_mut(&u32::try_from(id).ok()?));
                    if let Some(statement) = found {
                        let long: usize = statement.long.values().map(Vec::len).sum();
                        statement.long.clear();
                        statement.spoiled = false;
                        statement.bytes -= long;
                        self.kept -= long;
                        Some(self.ok(0, 0))
                    } else {
                        Some(self.unknown_statement())
                    }
                }
                _ => Some(self.one(&error(1047, "08S01", "AZ_DENIED_COMMAND: Unknown command"))),
            };
            if step.is_some() {
                return step;
            }
        }
    }

    fn unknown_statement(&mut self) -> Step {
        self.one(&error(1243, "HY000", "AZ_BAD_REQUEST: Unknown prepared statement handler"))
    }

    /// The answer to the greeting. Whatever user and password are in it, they are not looked at.
    fn login(&mut self, bytes: &[u8]) -> Step {
        let mut take = Take(bytes);
        let hello = (|| {
            let flags = u32::try_from(take.number(4)?).ok()?;
            if flags & CLIENT_SSL != 0 || flags & CLIENT_PROTOCOL_41 == 0 || flags & CLIENT_SECURE_CONNECTION == 0 {
                return None;
            }
            take.bytes(28)?;
            take.until_zero()?;
            let len = usize::try_from(take.number(1)?).ok()?;
            take.bytes(len)?;
            let database = if flags & CLIENT_CONNECT_WITH_DB != 0 { take.until_zero().unwrap_or(take.0) } else { b"" };
            Some(database.to_vec())
        })();
        let Some(database) = hello else { return self.over(&error(1043, "08S01", "AZ_BAD_REQUEST: Bad handshake")) };
        self.phase = Phase::Ready;
        if database.is_empty() { self.ok(0, 0) } else { self.named(database) }
    }

    /// Takes the app's name for the database. It is kept as long as the stream, so one that is longer than MySQL has them is none.
    fn named(&mut self, database: Vec<u8>) -> Step {
        match String::from_utf8(database) {
            Ok(name) if !name.is_empty() && name.len() <= MOST_NAME => {
                (self.about.database, self.name) = (name, Name::Apps);
                self.ok(0, 0)
            }
            _ => self.over(&error(1102, "42000", "AZ_BAD_REQUEST: Incorrect database name")),
        }
    }

    fn turn(&mut self, turn: Turn) -> Step {
        self.phase = Phase::Busy(false);
        Step::Turn(turn)
    }

    /// The step for a text that is answered here.
    fn own(&mut self, own: Own, binary: bool) -> Step {
        match own {
            Own::Fine => self.ok(0, 0),
            Own::Rows(names, rows) => {
                let columns = names.into_iter().map(|name| Column { name, org_name: String::new(), sql_type: "VARCHAR".to_string() }).collect();
                let rows = rows.into_iter().map(|row| row.into_iter().map(|cell| cell.map_or(BindValue::Null, BindValue::Text)).collect()).collect();
                let bytes = self.rows(&QueryResult { columns, rows, affected: 0, last_insert_id: None, truncated: false, found: None, held: Vec::new() }, binary);
                Step::Send(bytes)
            }
            Own::Begin => self.turn(Turn::Begin),
            Own::Commit if self.in_transaction => self.turn(Turn::Commit),
            Own::Rollback if self.in_transaction => self.turn(Turn::Rollback),
            // As MySQL: there is nothing to end.
            Own::Commit | Own::Rollback => self.ok(0, 0),
            Own::Cannot(why) => self.one(&error(1105, "HY000", &format!("AZ_UNSUPPORTED: {why}"))),
        }
    }

    /// The call that a text stands for.
    fn call_of(text: &[u8], names: &dyn Names) -> Result<Call, RelayError> {
        if callsql::is_call(text) {
            return callsql::read(text).ok_or_else(|| RelayError::BadRequest("the call cannot be read: CALL az_HANDLE(value, ...)".to_string()));
        }
        let text = std::str::from_utf8(text).map_err(|_| RelayError::BadRequest("the statement is not UTF-8".to_string()))?;
        names.named(text)
    }

    fn query(&mut self, text: &[u8], names: &dyn Names) -> Step {
        let own = std::str::from_utf8(text).ok().and_then(|text| settings::answer(text, &self.about));
        self.about.warnings.clear();
        if let Some(own) = own {
            return self.own(own, false);
        }
        let run = Session::call_of(text, names).and_then(|call| {
            let args = call.filled(Vec::new()).ok_or_else(|| RelayError::BadRequest("a ? is for prepared statements".to_string()))?;
            Ok(Step::Run { handle: call.handle, args })
        });
        match run {
            Ok(step) => {
                self.phase = Phase::Busy(false);
                step
            }
            Err(why) => self.one(&error_of(&why)),
        }
    }

    fn prepare(&mut self, text: &[u8], names: &dyn Names) -> Step {
        let own = std::str::from_utf8(text).ok().filter(|text| settings::answer(text, &self.about).is_some());
        let what = match own {
            Some(own) => What::Own(own.to_string()),
            None => match Session::call_of(text, names) {
                Ok(call) => What::Call(call),
                Err(why) => return self.one(&error_of(&why)),
            },
        };
        let open = if let What::Call(call) = &what { call.open() } else { 0 };
        let bytes = PREPARED
            + 2 * open
            + match &what {
                What::Own(text) => text.capacity(),
                What::Call(call) => call.size(),
            };
        if self.prepared.len() >= MOST_PREPARED || self.kept + bytes > MOST_KEPT {
            return self.one(&error(1461, "42000", "AZ_LIMIT: Can't create more prepared statements: close the ones that are not needed"));
        }
        self.last_id = self.last_id.wrapping_add(1).max(1);
        self.kept += bytes;
        self.prepared.insert(self.last_id, Prepared { what, open, types: Vec::new(), long: BTreeMap::new(), spoiled: false, bytes });
        // The columns are not known before it runs: drivers know this from CALL and SHOW, and read them with the rows.
        let mut head = vec![0];
        head.extend_from_slice(&self.last_id.to_le_bytes());
        head.extend_from_slice(&0u16.to_le_bytes());
        head.extend_from_slice(&u16::try_from(open).unwrap_or(0).to_le_bytes());
        head.extend_from_slice(&[0, 0, 0]);
        let mut out = Vec::new();
        self.packet(&mut out, &head);
        if open > 0 {
            for _ in 0..open {
                self.column(&mut out, "?", Shape { kind: TYPE_VAR_STRING, flags: BINARY, set: BYTE_SET, decimals: 0 });
            }
            self.end_of(&mut out);
        }
        Step::Send(out)
    }

    fn long_data(&mut self, rest: &[u8]) {
        let mut take = Take(rest);
        let (Some(id), Some(at)) = (take.number(4), take.number(2)) else { return };
        let more = take.0;
        let fits = self.kept + more.len() <= MOST_KEPT;
        let Some(statement) = u32::try_from(id).ok().and_then(|id| self.prepared.get_mut(&id)) else { return };
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        // There is no answer to this command. What does not fit is missing at the execution, which is refused then.
        if at >= statement.open || !fits {
            statement.spoiled = true;
            return;
        }
        statement.long.entry(at).or_default().extend_from_slice(more);
        statement.bytes += more.len();
        self.kept += more.len();
    }

    fn execute(&mut self, rest: &[u8]) -> Step {
        let mut take = Take(rest);
        let id = take.number(4).and_then(|id| u32::try_from(id).ok());
        // The flags of a cursor and the count of runs: the rows come at once whatever they say.
        let head = take.bytes(5);
        let Some(statement) = id.and_then(|id| self.prepared.get_mut(&id)).filter(|_| head.is_some()) else { return self.unknown_statement() };
        let call = match &statement.what {
            What::Own(text) => {
                let own = settings::answer(text, &self.about);
                return match own {
                    Some(own) => self.own(own, true),
                    None => self.unknown_statement(),
                };
            }
            What::Call(call) => call,
        };
        let long = std::mem::take(&mut statement.long);
        let freed: usize = long.values().map(Vec::len).sum();
        statement.bytes -= freed;
        self.kept -= freed;
        if std::mem::take(&mut statement.spoiled) {
            return self.one(&error(1105, "HY000", "AZ_TOO_LARGE: a value that came in pieces is too long, or for a place that is not there"));
        }
        let step = values(&mut take, statement.open, &mut statement.types, long).and_then(|values| call.filled(values)).map(|args| Step::Run { handle: call.handle.clone(), args });
        match step {
            Some(step) => {
                self.phase = Phase::Busy(true);
                step
            }
            None => self.one(&error(1210, "HY000", "AZ_BAD_REQUEST: Incorrect arguments to EXECUTE")),
        }
    }

    fn column(&mut self, out: &mut Vec<u8>, name: &str, shape: Shape) {
        // The names of tables and of the columns in them stay here: a visitor sees the name that the statement gives.
        let mut def = Vec::with_capacity(name.len() + 32);
        lenenc_bytes(&mut def, b"def");
        def.extend_from_slice(&[0, 0, 0]);
        lenenc_bytes(&mut def, name.as_bytes());
        def.push(0);
        def.push(0x0C);
        def.extend_from_slice(&shape.set.to_le_bytes());
        let length: u32 = match shape.kind {
            TYPE_LONGLONG => 20,
            TYPE_DOUBLE => 22,
            TYPE_BIT => 64,
            _ => 65_535,
        };
        def.extend_from_slice(&length.to_le_bytes());
        def.push(shape.kind);
        def.extend_from_slice(&shape.flags.to_le_bytes());
        def.push(shape.decimals);
        def.extend_from_slice(&[0, 0]);
        self.packet(out, &def);
    }

    fn end_of(&mut self, out: &mut Vec<u8>) {
        let mut end = vec![0xFE];
        end.extend_from_slice(&self.warned().to_le_bytes());
        end.extend_from_slice(&self.status().to_le_bytes());
        self.packet(out, &end);
    }

    /// Columns and rows as packets, in the form of a text answer or of a prepared statement.
    fn rows(&mut self, result: &QueryResult, binary: bool) -> Vec<u8> {
        let from = self.seq;
        let mut out = Vec::new();
        let mut count = Vec::new();
        lenenc(&mut count, result.columns.len() as u64);
        self.packet(&mut out, &count);
        let shapes: Vec<Shape> = result.columns.iter().enumerate().map(|(at, column)| shape(column, &result.rows.iter().filter_map(|row| row.get(at)).collect::<Vec<_>>(), binary)).collect();
        for (column, shape) in result.columns.iter().zip(&shapes) {
            self.column(&mut out, &column.name, *shape);
        }
        self.end_of(&mut out);
        let mut row_out = Vec::new();
        for row in &result.rows {
            row_out.clear();
            if binary {
                row_out.push(0);
                let bitmap = row_out.len();
                row_out.resize(bitmap + (shapes.len() + 9) / 8, 0);
                for (at, (cell, shape)) in row.iter().zip(&shapes).enumerate() {
                    if *cell == BindValue::Null {
                        row_out[bitmap + (at + 2) / 8] |= 1 << ((at + 2) % 8);
                        continue;
                    }
                    match shape.kind {
                        TYPE_LONGLONG => row_out.extend_from_slice(&whole(cell).map_or(0, |(number, _)| number).to_le_bytes()),
                        TYPE_DOUBLE => row_out.extend_from_slice(&real(cell).unwrap_or(0.0).to_le_bytes()),
                        _ => lenenc_bytes(&mut row_out, &cell_text(cell)),
                    }
                }
            } else {
                for cell in row {
                    if *cell == BindValue::Null {
                        row_out.push(0xFB);
                    } else {
                        lenenc_bytes(&mut row_out, &cell_text(cell));
                    }
                }
            }
            self.packet(&mut out, &row_out);
            if out.len() > MOST_ANSWER {
                self.seq = from;
                let mut out = Vec::new();
                self.packet(&mut out, &error(1105, "HY000", "AZ_TOO_LARGE: the answer is too large: ask for fewer rows"));
                return out;
            }
        }
        self.end_of(&mut out);
        // It doubled while it was written, and what waits for a page is counted by what it takes.
        out.shrink_to_fit();
        out
    }

    /// The gate has answered the statement of the last [`Step::Run`].
    pub fn answered(&mut self, result: Result<QueryResult, RelayError>) -> Vec<u8> {
        let Phase::Busy(binary) = self.phase else { return Vec::new() };
        self.phase = Phase::Ready;
        let result = match result {
            Ok(result) => result,
            Err(why) => {
                self.about.affected = -1;
                let mut out = Vec::new();
                self.packet(&mut out, &error_of(&why));
                return out;
            }
        };
        if result.truncated {
            self.about.warnings.push((1105, format!("AZ_LIMIT_ROWS: the answer was cut after {} rows", result.rows.len())));
        }
        if result.columns.is_empty() {
            self.about.last_insert_id = result.last_insert_id.unwrap_or(0);
            self.about.affected = i64::try_from(result.affected).unwrap_or(i64::MAX);
            let Step::Send(out) = self.ok(result.affected, self.about.last_insert_id) else { return Vec::new() };
            return out;
        }
        self.about.affected = -1;
        // As MySQL: without SQL_CALC_FOUND_ROWS it is the number of the rows that came. Of an answer that was cut nobody knows it.
        self.about.found_rows = result.found.or_else(|| (!result.truncated).then_some(result.rows.len() as u64));
        self.rows(&result, binary)
    }

    /// The transaction of the last [`Step::Turn`] was begun or ended, or not.
    pub fn settled(&mut self, turn: Turn, result: Result<(), RelayError>) -> Vec<u8> {
        self.phase = Phase::Ready;
        // An end that failed ended it too, and so did a begin that could not save the one before.
        self.in_transaction = result.is_ok() && turn == Turn::Begin;
        let step = match result {
            Ok(()) => self.ok(0, 0),
            Err(why) => self.one(&error_of(&why)),
        };
        if let Step::Send(out) = step { out } else { Vec::new() }
    }

    /// The transaction ended by itself: its time was over, or the database is gone. The next statement would run outside of it, so the
    /// client is told and has to connect again.
    pub fn broke(&mut self, why: &RelayError) -> Vec<u8> {
        if let Step::Send(out) = self.over(&error_of(why)) { out } else { Vec::new() }
    }
}

/// The values of an execution: the map of the ones that are NULL, their types when they are new, the bytes.
fn values(take: &mut Take<'_>, open: usize, types: &mut Vec<[u8; 2]>, mut long: BTreeMap<usize, Vec<u8>>) -> Option<Vec<BindValue>> {
    if open == 0 {
        return Some(Vec::new());
    }
    let nulls = take.bytes(open.div_ceil(8))?;
    if take.number(1)? == 1 {
        *types = take.bytes(open * 2)?.chunks_exact(2).map(|pair| [pair[0], pair[1]]).collect();
    }
    if types.len() != open {
        return None;
    }
    let mut out = Vec::with_capacity(open);
    for (at, [kind, flags]) in types.iter().enumerate() {
        if let Some(bytes) = long.remove(&at) {
            out.push(as_value(bytes));
            continue;
        }
        if nulls[at / 8] & (1 << (at % 8)) != 0 {
            out.push(BindValue::Null);
            continue;
        }
        let unsigned = flags & 0x80 != 0;
        let mut int = |bytes: usize| -> Option<BindValue> {
            let raw = take.number(bytes)?;
            if unsigned {
                return Some(i64::try_from(raw).map_or_else(|_| BindValue::Decimal(raw.to_string()), BindValue::Int));
            }
            let shift = 64 - 8 * bytes as u32;
            Some(BindValue::Int(((raw << shift) as i64) >> shift))
        };
        out.push(match *kind {
            0x01 => int(1)?,
            0x02 | 0x0D => int(2)?,
            0x03 | 0x09 => int(4)?,
            TYPE_LONGLONG => int(8)?,
            0x04 => BindValue::Float(f64::from(f32::from_bits(u32::try_from(take.number(4)?).ok()?))),
            TYPE_DOUBLE => BindValue::Float(f64::from_bits(take.number(8)?)),
            TYPE_NULL => BindValue::Null,
            // Texts, bytes, and numbers that are written as a text.
            0x00 | 0x0F | TYPE_BIT | TYPE_JSON..=0xFF => as_value(take.lenenc()?.to_vec()),
            // Dates have a form of their own; PHP sends them as texts.
            _ => return None,
        });
    }
    // A number that is none has no text that the database reads.
    if out.iter().any(|value| matches!(value, BindValue::Float(number) if !number.is_finite())) {
        return None;
    }
    take.0.is_empty().then_some(out)
}

#[cfg(test)]
#[path = "sql_test.rs"]
mod tests;
