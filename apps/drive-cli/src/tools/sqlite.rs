//! SQLite, built into this program: a copy of a database, a database as SQL text, SQL text as a new
//! database, and the question whether a file is whole. No `sqlite3` is started, so none has to be
//! installed, and a dump meets no shell that has commands of its own (`.shell`, `.output`).
//!
//! * A database that is backed up is opened read-only.
//! * SQL text can come from anybody who has the public key of the backups. Each statement of it runs
//!   with an [`allowed`] list: what is not on the list ends the restore. `ATTACH`, `VACUUM INTO` and
//!   `load_extension` would reach another file, and they are not on it. A `SELECT` that reads a
//!   table does not run either: a dump writes rows and asks for none, and `WITH RECURSIVE` could make rows
//!   for ever. SQLite itself says what a statement does; its words are not looked at. What is left has
//!   [`Limits`]: a size, a time and the room on the disk. The check of the new file and the count of its
//!   rows have them, too: a view that never ends is made in a moment, and the check of a full-text
//!   table reads it.
//! * A database file can come from anybody, too. It is opened with `trusted_schema` off and in
//!   SQLite's defensive mode, where no statement writes to the schema itself.

use std::{
    borrow::Cow,
    fmt,
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use azul_storage::{beneath::free_space, cap::Cap};
use rusqlite::{
    backup::{Backup, StepResult},
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization, TransactionOperation},
    limits::Limit,
    types::ValueRef,
    Connection, ErrorCode, OpenFlags,
};

use super::timefmt;

/// The longest statement SQLite takes, and so the longest one that is kept in memory.
const STATEMENT_BYTES_MAX: usize = 1_000_000_000;
/// A dump makes a row of values no longer than this: its end and a line break still fit.
const ROW_BYTES_MAX: usize = STATEMENT_BYTES_MAX - 16;
/// How long a database that another program writes to is waited for.
const LOCKED_FOR: Duration = Duration::from_secs(30);
/// How many pages a copy takes before the programs of the database get a turn.
const PAGES_AT_ONCE: i32 = 100;
/// The dump goes to the upload in pieces of this size, and this many wait there at most.
const PIECE_BYTES: usize = 64 * 1024;
const PIECES_WAITING: usize = 4;

/// A database from a dump gets this many times the size of the dump: a row of numbers takes more room in
/// a table with ten indexes than as text.
const TIMES_THE_DUMP: u64 = 20;
/// And at least this much: each empty table takes a page.
const SIZE_AT_LEAST: u64 = 1 << 30;
/// SQLite works this long on a dump, and a second more for each MiB of it. The time that the storage takes
/// to send the dump does not count.
const TIME_AT_LEAST: Duration = Duration::from_secs(3600);
/// This part of the free room stays free on the disk of the new file. SQLite's temporary files go there, too.
const KEPT_FREE: u64 = 10;
/// After so many steps of a statement the limits are looked at.
const STEPS_AT_ONCE: i32 = 100;
/// The room on the disk is asked for this often.
const LOOK_AT_THE_DISK: Duration = Duration::from_millis(200);

/// How large a database may become, and how long SQLite may work on it. Whoever makes a dump can make one
/// of a few lines that fills the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub size: u64,
    pub time: Duration,
    /// The longest text or blob that a statement of the dump, the check or the count may read or make.
    pub value: u64,
}

impl Limits {
    /// What a dump of `bytes` gets when the user gives no other.
    #[must_use]
    pub fn for_a_dump_of(bytes: u64) -> Limits {
        Limits {
            size: bytes.saturating_mul(TIMES_THE_DUMP).max(SIZE_AT_LEAST),
            time: TIME_AT_LEAST.saturating_add(Duration::from_secs(bytes >> 20)),
            // A value of the database stands in the dump as text, which is longer. A column that SQLite
            // computes can join a few of them.
            value: bytes.saturating_mul(4).max(1 << 20),
        }
    }
}

/// What is left of the [`Limits`] of one restore: the SQL of the dump, the check of the new file and the
/// count of its rows use it up together.
#[derive(Clone, Debug)]
pub struct Allowance {
    limits: Limits,
    left: Duration,
    /// Where SQLite puts its temporary files. An index of much text is sorted in one that is larger than the
    /// text itself. `None`: where SQLite puts them by itself.
    folder: Option<PathBuf>,
    /// `None`: nobody watches the disk, or it does not tell its free room. The size and the time still count.
    room: Option<Room>,
}

impl Allowance {
    /// For the new database `file`, whose folder is there already.
    #[must_use]
    pub fn of(limits: Limits, file: &Path) -> Allowance {
        let folder = spelled(file).parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        Allowance { limits, left: limits.time, room: Room::of(folder.clone()), folder: Some(folder) }
    }

    /// For the copy of a database of this computer: a check of it ends when all of it is read.
    #[must_use]
    pub fn without_end() -> Allowance {
        let limits = Limits { size: u64::MAX, time: Duration::MAX, value: u64::MAX };
        Allowance { limits, left: limits.time, folder: None, room: None }
    }

    /// SQLite takes the folder of its temporary files from the environment, or `/var/tmp`, and tells nobody
    /// which one it took. So the restore names it. SQLite has one such folder for the whole program,
    /// and azdrive restores one database in one run.
    fn name_the_folder(&self, db: &Connection) -> Result<(), rusqlite::Error> {
        let folder = self.folder.as_deref().map(Path::to_string_lossy);
        folder.map_or(Ok(()), |folder| db.execute_batch(&format!("PRAGMA temp_store_directory={};", quoted_text(&folder))))
    }
}

/// The name and the version, as a backup records them: `SQLite 3.54.1`.
#[must_use]
pub fn name() -> String {
    format!("SQLite {}", rusqlite::version())
}

/// Why SQLite did not do what it was asked for.
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    /// Another program held the database for [`LOCKED_FOR`].
    Locked,
    CannotOpen(String),
    /// The file is no database, or a page of it is damaged.
    Damaged(String),
    /// A row of the table is longer as text than a statement can be.
    RowTooLong(String),
    /// A statement of the dump that a restore does not run.
    Refused(Refusal),
    /// The new database passed the size of its [`Limits`].
    TooLarge(u64),
    /// SQLite worked on the dump for the time of its [`Limits`].
    TooLong(Duration),
    /// The disk of this folder has less than this many bytes left.
    DiskFull(PathBuf, u64),
    /// The dump ends before its last statement.
    NotWhole,
    /// SQLite's own words about anything else.
    Said(String),
    /// Whoever took the dump stopped reading it, and says why.
    Stopped,
}

/// What a dump asked for that is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `.shell`: a command for the sqlite3 program.
    Command(String),
    /// `ATTACH`, `VACUUM INTO`, `DETACH`.
    OtherFile,
    Function(String),
    Setting(String),
    /// `ROLLBACK`: the program that wrote the dump broke it off.
    Rollback,
    /// A `SELECT` that would run in the restore: a dump writes rows and asks for none. A view or a trigger
    /// with one is made, as making it runs nothing.
    Question,
    /// A row for the schema in another form than the one of a virtual table.
    SchemaRow,
    StatementTooLong,
    /// Any other action that a dump has no use for.
    Action(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Command(word) => write!(f, "the command {word} of the sqlite3 program"),
            Refusal::OtherFile => f.write_str("another database file (ATTACH, DETACH or VACUUM)"),
            Refusal::Function(name) => write!(f, "the function {name}, which no table needs"),
            Refusal::Setting(name) => write!(f, "the setting PRAGMA {name}"),
            Refusal::Rollback => f.write_str("a ROLLBACK: the database was locked or damaged when the dump was made, and the dump is not whole"),
            Refusal::Question => f.write_str("a SELECT, and a dump has only the rows themselves"),
            Refusal::SchemaRow => f.write_str("a change of the schema that is no virtual table"),
            Refusal::StatementTooLong => write!(f, "a statement longer than {STATEMENT_BYTES_MAX} bytes"),
            Refusal::Action(what) => write!(f, "something that no dump needs ({what})"),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Locked => write!(f, "another program has locked the database for {} seconds", LOCKED_FOR.as_secs()),
            Problem::CannotOpen(why) => write!(f, "the database cannot be opened ({why})"),
            Problem::Damaged(why) => write!(f, "the database is damaged ({why})"),
            Problem::RowTooLong(table) => write!(f, "a row of the table {table} is too long for SQL text. Use --method backup"),
            Problem::Refused(what) => write!(f, "the dump asks for {what}"),
            Problem::TooLarge(limit) => write!(f, "the database grew past {}. When you trust the backup, allow more with --max-size", timefmt::size(*limit)),
            Problem::TooLong(limit) => write!(
                f,
                "the restore took longer than {}. When you trust the backup, allow more with --max-minutes",
                timefmt::duration(limit.as_secs_f64())
            ),
            Problem::DiskFull(folder, keep) => write!(f, "the disk of {} has less than {} left", folder.display(), timefmt::size(*keep)),
            Problem::NotWhole => f.write_str("the dump ends before its last statement"),
            Problem::Said(why) => write!(f, "SQLite says: {why}"),
            Problem::Stopped => f.write_str("the dump was not read to its end"),
        }
    }
}

/// The words of SQLite alone: rusqlite adds the whole statement to some errors, and a statement holds
/// the rows of the user.
fn words(error: &rusqlite::Error) -> (Option<ErrorCode>, String) {
    let text = match error {
        rusqlite::Error::SqliteFailure(_, Some(said)) => said.clone(),
        rusqlite::Error::SqlInputError { error, msg, .. } => return (Some(error.code), msg.clone()),
        other => other.to_string(),
    };
    (error.sqlite_error_code(), text)
}

impl From<rusqlite::Error> for Problem {
    fn from(error: rusqlite::Error) -> Problem {
        let (code, said) = words(&error);
        match code {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Problem::Locked,
            Some(ErrorCode::CannotOpen) => Problem::CannotOpen(said),
            Some(ErrorCode::DatabaseCorrupt) if schema_is_newer(&said) => Problem::Said(said),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Problem::Damaged(said),
            _ => Problem::Said(said),
        }
    }
}

/// Whether SQLite's `error` about a "malformed database schema" is that it does not know the words of the
/// schema. Most often the program of the database has a newer SQLite, and the file is whole. One damaged
/// letter in the schema gives the same words, so this says nothing about the file. A wrong root page or an
/// index without its table is damage.
fn schema_is_newer(error: &str) -> bool {
    error.contains("malformed database schema") && ["syntax error", "unknown table option"].iter().any(|why| error.contains(why))
}

/// Whether all that the check of a file `said` is about rows that break a rule of their table (a NULL
/// where the table says NOT NULL by now): the file itself is whole.
fn only_rows_break_rules(said: &str) -> bool {
    !said.is_empty()
        && said
            .lines()
            .all(|line| line.contains(" value in ") || line.starts_with("CHECK constraint failed in "))
}

/// What a check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    Whole,
    /// The file is whole, and some rows break a rule of their table.
    RowsBreakRules(String),
    Damaged(String),
    /// There is no answer, so the file may be damaged as well. Most often the database needs something this
    /// program has not: a collation of its own program, a newer SQLite.
    CannotTell(String),
}

/// How much a check reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// Each page.
    Quick,
    /// Each page, and each index against its table.
    Full,
}

/// The path as SQLite takes it: a name that starts with `file:` would be a URI with settings in it.
fn spelled(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(".").join(path)
    }
}

/// Opens a file with everything off that a database can bring along itself.
fn open(path: &Path, how: OpenFlags) -> Result<Connection, Problem> {
    let db = Connection::open_with_flags(spelled(path), how | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(LOCKED_FOR)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    Ok(db)
}

/// Ends each statement that reads or makes a text or blob longer than `most`.
fn limit_values(db: &Connection, most: u64) -> Result<(), rusqlite::Error> {
    let most = usize::try_from(most).unwrap_or(STATEMENT_BYTES_MAX).min(STATEMENT_BYTES_MAX);
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, i32::try_from(most).unwrap_or(i32::MAX))?;
    Ok(())
}

/// Does `work` with a database that can come from anybody, and ends it when `allowance` is used up.
///
/// SQLite asks for the time only between two steps, and one call of a function is one step. `instr` with two
/// texts of a megabyte takes seconds, and four times as long for texts of twice the length. So the length of
/// a value has its limit here, too.
fn within<T>(
    db: &mut Connection,
    allowance: &mut Allowance,
    work: impl FnOnce(&Connection) -> Result<T, rusqlite::Error>,
) -> Result<T, Problem> {
    allowance.name_the_folder(db)?;
    limit_values(db, allowance.limits.value)?;
    let watch = Shared::new(allowance);
    let clock = watch.clone();
    db.progress_handler(STEPS_AT_ONCE, Some(move || clock.get().is_over()))?;
    let started = watch.begin(allowance.left, Asked::Nothing)?;
    let done = work(db);
    allowance.left = allowance.left.saturating_sub(started.elapsed());
    // A full-text table tells its check in a line of text that its reading was interrupted, and no error.
    let over = watch.get().why.take();
    match over {
        Some(why) => Err(why),
        None => done.map_err(|error| watch.reason(error, allowance.limits.size)),
    }
}

/// Asks a file of our own whether it is whole. It is opened for writing: SQLite opens no database in WAL
/// mode read-only when nobody else has it open and its folder is closed.
///
/// # Errors
///
/// When the `allowance` was used up before SQLite had an answer.
pub fn check(path: &Path, depth: Depth, allowance: &mut Allowance) -> Result<Health, Problem> {
    match answer(path, depth, allowance) {
        // drop: SQLite has only this word for a whole file, and it is read here once, into Health
        Ok(said) if said == "ok" => Ok(Health::Whole),
        Ok(said) if only_rows_break_rules(&said) => Ok(Health::RowsBreakRules(said)),
        Ok(said) => Ok(Health::Damaged(said)),
        Err(Problem::Damaged(why)) => Ok(Health::Damaged(why)),
        Err(why @ (Problem::TooLarge(_) | Problem::TooLong(_) | Problem::DiskFull(..))) => Err(why),
        Err(
            why @ (Problem::Locked
            | Problem::CannotOpen(_)
            | Problem::RowTooLong(_)
            | Problem::Refused(_)
            | Problem::NotWhole
            | Problem::Said(_)
            | Problem::Stopped),
        ) => Ok(Health::CannotTell(why.to_string())),
    }
}

fn answer(path: &Path, depth: Depth, allowance: &mut Allowance) -> Result<String, Problem> {
    let mut db = open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    within(&mut db, allowance, |db| {
        let mut ask = db.prepare(match depth {
            Depth::Quick => "PRAGMA quick_check",
            Depth::Full => "PRAGMA integrity_check",
        })?;
        let lines: Vec<String> = ask.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
        Ok(lines.join("\n").trim().to_string())
    })
}

/// The number of tables of a file and the number of their rows.
///
/// # Errors
///
/// What SQLite says about a table it cannot read, or that the `allowance` was used up.
pub fn count(path: &Path, allowance: &mut Allowance) -> Result<(u64, u64), Problem> {
    let mut db = open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    within(&mut db, allowance, |db| {
        let mut names = db.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND substr(name, 1, 7) <> 'sqlite_' ORDER BY name")?;
        let names: Vec<String> = names.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
        let mut rows = 0;
        for name in &names {
            // Not from an index: SQLite reads none whose collation it lacks, and the rows are there all the same.
            match db.query_row(&format!("SELECT COUNT(*) FROM main.{} NOT INDEXED", quoted_name(name)), [], |row| row.get::<_, i64>(0)) {
                Ok(n) => rows += u64::try_from(n).unwrap_or(0),
                // A virtual table of an extension that this program lacks. Its rows stand in tables of their own.
                Err(error) if words(&error).1.contains("no such module") => {}
                Err(error) => return Err(error),
            }
        }
        Ok((names.len() as u64, rows))
    })
}

/// Copies the database `from` into the new file `to`, as it is at one moment.
///
/// # Errors
///
/// What SQLite says. Damaged pages are copied as they are: [`check`] finds them.
pub fn copy(from: &Path, to: &Path) -> Result<(), Problem> {
    // Before SQLite opens the file: on Unix the end of this look would take away its locks.
    let keeps_a_log = has_a_wal(from)?;
    let source = open(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut target = open(to, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)?;
    if keeps_a_log {
        // A copy starts again with each write of another program. In this mode a reader stands in
        // nobody's way, so the copy keeps the moment it began at. In the others it would lock the writers out.
        hold_this_moment(&source)?;
    }
    let work = Backup::new(&source, &mut target)?;
    loop {
        match work.step(PAGES_AT_ONCE)? {
            StepResult::More => {}
            StepResult::Done => return Ok(()),
            _ => return Err(Problem::Locked),
        }
    }
}

/// Everything that is read from now on is as it is now. This question reads no schema: a schema that
/// SQLite does not understand can still be copied.
fn hold_this_moment(db: &Connection) -> Result<(), Problem> {
    db.execute_batch("BEGIN; PRAGMA schema_version;")?;
    Ok(())
}

/// Whether the database is in WAL mode: byte 18 of its file says so. `PRAGMA journal_mode` would read the schema.
fn has_a_wal(file: &Path) -> Result<bool, Problem> {
    let mut head = [0; 19];
    let read = File::open(file).and_then(|mut open| open.read_exact(&mut head));
    match read {
        Ok(()) => Ok(head[18] == 2),
        // An empty file is an empty database.
        Err(why) if why.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(why) => Err(Problem::CannotOpen(why.to_string())),
    }
}

/// A piece of the dump on its way to the reader.
enum Piece {
    Bytes(Vec<u8>),
    /// The dump ended with its last statement.
    End,
}

struct Pipe(SyncSender<Piece>);

impl Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let sent = self.0.send(Piece::Bytes(bytes.to_vec()));
        sent.map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The dump as a reader. A dump that was broken off ends with an error, so nobody takes it for a whole one.
struct Pieces {
    from: Receiver<Piece>,
    now: Vec<u8>,
    at: usize,
    ended: bool,
}

impl Read for Pieces {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.at == self.now.len() && !self.ended {
            match self.from.recv() {
                Ok(Piece::Bytes(bytes)) => (self.now, self.at) = (bytes, 0),
                Ok(Piece::End) => self.ended = true,
                Err(_) => return Err(io::Error::new(io::ErrorKind::InvalidData, "the dump was broken off")),
            }
        }
        let rest = self.now.get(self.at..).unwrap_or(&[]);
        let n = rest.len().min(into.len());
        into[..n].copy_from_slice(&rest[..n]);
        self.at += n;
        Ok(n)
    }
}

/// Gives the database `from` as SQL text to `take`, in the form of sqlite3's `.dump`. What `take` returns
/// comes back when the dump was whole, or when `take` stopped reading.
///
/// # Errors
///
/// What SQLite says. `take` has met an error in its reader then.
pub fn dump<T>(from: &Path, take: impl FnOnce(&mut dyn Read) -> T) -> Result<T, Problem> {
    let source = open(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (send, receive) = sync_channel(PIECES_WAITING);
    thread::scope(|scope| {
        let writer = scope.spawn(move || {
            let mut out = BufWriter::with_capacity(PIECE_BYTES, Pipe(send));
            write_dump(&source, &mut out)?;
            let pipe = out.into_inner().map_err(|_| Problem::Stopped)?;
            pipe.0.send(Piece::End).map_err(|_| Problem::Stopped)
        });
        let mut pieces = Pieces { from: receive, now: Vec::new(), at: 0, ended: false };
        let taken = take(&mut pieces);
        // The writer waits for room in the channel, and ends when nobody will make any.
        drop(pieces);
        match writer.join() {
            Ok(Ok(()) | Err(Problem::Stopped)) => Ok(taken),
            Ok(Err(why)) => Err(why),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

fn put(out: &mut dyn Write, bytes: &[u8]) -> Result<(), Problem> {
    out.write_all(bytes).map_err(|_| Problem::Stopped)
}

fn quoted_name(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn quoted_text(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The two forms of the row that sqlite3 writes for a virtual table (the older name came first).
static SCHEMA_ROWS: [&str; 2] = [
    "INSERT INTO sqlite_schema(type,name,tbl_name,rootpage,sql)VALUES(",
    "INSERT INTO sqlite_master(type,name,tbl_name,rootpage,sql)VALUES(",
];
static SCHEMA_OPENS: &str = "PRAGMA writable_schema=ON;";
static SCHEMA_CLOSES: &str = "PRAGMA writable_schema=OFF;";

fn is_virtual(sql: &str) -> bool {
    let start = b"CREATE VIRTUAL TABLE";
    sql.as_bytes().get(..start.len()).is_some_and(|head| head.eq_ignore_ascii_case(start))
}

fn write_dump(db: &Connection, out: &mut dyn Write) -> Result<(), Problem> {
    hold_this_moment(db)?;
    put(out, b"PRAGMA foreign_keys=OFF;\nBEGIN TRANSACTION;\n")?;
    // The numbers by which many programs know their own files, and how far to upgrade them.
    for setting in ["user_version", "application_id"] {
        let value: i64 = db.query_row(&format!("PRAGMA {setting}"), [], |row| row.get(0))?;
        if value != 0 {
            put(out, format!("PRAGMA {setting}={value};\n").as_bytes())?;
        }
    }
    let mut ask = db.prepare("SELECT name, sql FROM sqlite_schema WHERE type = 'table' AND sql NOT NULL ORDER BY rowid")?;
    let tables: Vec<(String, String)> = ask.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut schema_is_open = false;
    let mut statistics = Vec::new();
    let mut counters = false;
    for (name, sql) in &tables {
        if name == "sqlite_sequence" {
            counters = true;
        } else if name == "sqlite_stat1" || name == "sqlite_stat4" {
            statistics.push(name);
        } else if name.starts_with("sqlite_") {
            // SQLite makes these itself.
        } else if is_virtual(sql) {
            if !schema_is_open {
                put(out, format!("{SCHEMA_OPENS}\n").as_bytes())?;
                schema_is_open = true;
            }
            let (row, name, sql) = (SCHEMA_ROWS[0], quoted_text(name), quoted_text(sql));
            put(out, format!("{row}'table',{name},{name},0,{sql});\n").as_bytes())?;
        } else {
            put(out, ended(sql).as_bytes())?;
            write_rows(db, name, "", "", out)?;
        }
    }
    if !statistics.is_empty() {
        put(out, b"ANALYZE sqlite_schema;\n")?;
        for name in statistics {
            write_rows(db, name, "", "", out)?;
        }
    }
    if counters {
        // The rows above have counted already. A file without a table that counts has no sqlite_sequence,
        // so the line that clears it comes only before a row.
        let of_a_table = " WHERE name IN (SELECT name FROM sqlite_schema WHERE type = 'table')";
        write_rows(db, "sqlite_sequence", of_a_table, "DELETE FROM sqlite_sequence;\n", out)?;
    }
    let mut ask = db.prepare(
        "SELECT sql FROM sqlite_schema WHERE sql NOT NULL AND type IN ('index', 'trigger', 'view') ORDER BY type DESC, rowid",
    )?;
    let mut rest = ask.query([])?;
    while let Some(row) = rest.next()? {
        put(out, ended(&row.get::<_, String>(0)?).as_bytes())?;
    }
    if schema_is_open {
        put(out, format!("{SCHEMA_CLOSES}\n").as_bytes())?;
    }
    put(out, b"COMMIT;\n")
}

/// The statement with the end that closes it: a `;` after a comment would belong to the comment.
fn ended(sql: &str) -> String {
    for end in [";\n", "\n;\n", "*/;\n"] {
        let whole = format!("{sql}{end}");
        let mut splitter = Splitter::default();
        for byte in whole.bytes() {
            splitter.step(byte);
        }
        if splitter.between_statements() {
            return whole;
        }
    }
    format!("{sql};\n")
}

/// A line of `INSERT` for each row of the table that `only` leaves, and `first` before the first of them.
fn write_rows(db: &Connection, table: &str, only: &str, first: &str, out: &mut dyn Write) -> Result<(), Problem> {
    // Without the columns that SQLite computes: an INSERT takes no value for them.
    let mut ask = db.prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")?;
    let columns: Vec<String> = ask.query_map([table], |row| row.get(0))?.collect::<Result<_, _>>()?;
    let list = columns.iter().map(|name| quoted_name(name)).collect::<Vec<_>>().join(",");
    let table_name = quoted_name(table);
    // The table itself and no index of it, which has another order and can be damaged.
    let mut ask = db.prepare(&format!("SELECT {list} FROM main.{table_name} NOT INDEXED{only}"))?;
    let mut rows = ask.query([])?;
    let mut line = first.as_bytes().to_vec();
    while let Some(row) = rows.next()? {
        line.extend_from_slice(format!("INSERT INTO {table_name} VALUES(").as_bytes());
        for n in 0..columns.len() {
            if n > 0 {
                line.push(b',');
            }
            write_value(row.get_ref(n)?, &mut line);
            if line.len() > ROW_BYTES_MAX {
                return Err(Problem::RowTooLong(table.to_string()));
            }
        }
        line.extend_from_slice(b");\n");
        put(out, &line)?;
        line.clear();
    }
    Ok(())
}

fn write_hex(bytes: &[u8], line: &mut Vec<u8>) {
    static DIGITS: &[u8; 16] = b"0123456789abcdef";
    line.extend_from_slice(b"X'");
    for byte in bytes {
        line.push(DIGITS[usize::from(byte >> 4)]);
        line.push(DIGITS[usize::from(byte & 15)]);
    }
    line.push(b'\'');
}

/// A number with a point as SQL: 15 digits mean the same everywhere, and a number that needs more gets 20.
fn number(value: f64) -> String {
    if value.is_infinite() {
        return if value > 0.0 { "9.0e+999" } else { "-9.0e+999" }.to_string();
    }
    let short = format!("{value:?}");
    let digits = short.split('e').next().unwrap_or("").bytes().filter(u8::is_ascii_digit).count();
    if digits <= 15 {
        short
    } else {
        format!("{value:.19e}")
    }
}

fn write_value(value: ValueRef<'_>, line: &mut Vec<u8>) {
    match value {
        ValueRef::Null => line.extend_from_slice(b"NULL"),
        ValueRef::Integer(n) => line.extend_from_slice(n.to_string().as_bytes()),
        ValueRef::Real(n) => line.extend_from_slice(number(n).as_bytes()),
        ValueRef::Blob(bytes) => write_hex(bytes, line),
        ValueRef::Text(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => line.extend_from_slice(quoted_text(text).as_bytes()),
            _ => write_text_as_bytes(bytes, line),
        },
    }
}

/// Text with a zero in it, or that is not UTF-8: as a literal it would end early or be refused.
fn write_text_as_bytes(bytes: &[u8], line: &mut Vec<u8>) {
    line.extend_from_slice(b"CAST(");
    write_hex(bytes, line);
    line.extend_from_slice(b" AS TEXT)");
}

/// Where the reader of SQL text is, inside a word, a quote or a comment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Between,
    /// Its first bytes, in small letters: no word that counts here is longer.
    Word([u8; 10], usize),
    /// Up to this byte.
    Quoted(u8),
    /// After one `-`.
    Dash,
    /// `-- up to the end of the line`
    LineComment,
    /// After one `/`.
    Slash,
    BlockComment,
    /// After a `*` in a comment.
    Star,
}

/// Where the reader is in a statement: the states of SQLite's own `sqlite3_complete`. The body of a
/// trigger has a `;` after each of its statements, and the trigger ends with `END;`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Part {
    #[default]
    Start,
    Statement,
    Explain,
    Create,
    Trigger,
    TriggerSemicolon,
    TriggerEnd,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
    Semicolon,
    Explain,
    Create,
    Temp,
    Trigger,
    End,
    Other,
}

/// Finds the ends of the statements in SQL text, byte after byte.
#[derive(Default)]
struct Splitter {
    place: Place,
    part: Part,
}

impl Splitter {
    fn between_statements(&self) -> bool {
        self.part == Part::Start && matches!(self.place, Place::Between | Place::LineComment)
    }

    fn token(&mut self, token: Token) {
        self.part = match (self.part, token) {
            (Part::Trigger | Part::TriggerSemicolon, Token::Semicolon) => Part::TriggerSemicolon,
            (_, Token::Semicolon) => Part::Start,
            (Part::Start, Token::Explain) => Part::Explain,
            (Part::Start | Part::Explain, Token::Create) => Part::Create,
            (Part::Explain, Token::Other) => Part::Explain,
            (Part::Create, Token::Temp) => Part::Create,
            (Part::Create, Token::Trigger) => Part::Trigger,
            (Part::TriggerSemicolon, Token::End) => Part::TriggerEnd,
            (Part::Trigger | Part::TriggerSemicolon | Part::TriggerEnd, _) => Part::Trigger,
            (Part::Start | Part::Statement | Part::Explain | Part::Create, _) => Part::Statement,
        };
    }

    fn word(&mut self, word: &[u8]) {
        let known = [
            (&b"explain"[..], Token::Explain),
            (b"create", Token::Create),
            (b"temp", Token::Temp),
            (b"temporary", Token::Temp),
            (b"trigger", Token::Trigger),
            (b"end", Token::End),
        ];
        let token = known.iter().find(|(name, _)| word == *name).map_or(Token::Other, |(_, token)| *token);
        self.token(token);
    }

    /// Reads one byte. Whether it ends a statement.
    fn step(&mut self, byte: u8) -> bool {
        match std::mem::take(&mut self.place) {
            Place::Between => return self.fresh(byte),
            Place::Word(mut word, long) => {
                if is_of_a_word(byte) {
                    if let Some(free) = word.get_mut(long) {
                        *free = byte.to_ascii_lowercase();
                    }
                    self.place = Place::Word(word, (long + 1).min(word.len()));
                } else {
                    self.word(word.get(..long).unwrap_or(&[]));
                    return self.fresh(byte);
                }
            }
            Place::Quoted(end) => {
                if byte != end {
                    self.place = Place::Quoted(end);
                }
            }
            Place::Dash => {
                if byte == b'-' {
                    self.place = Place::LineComment;
                } else {
                    self.token(Token::Other);
                    return self.fresh(byte);
                }
            }
            Place::LineComment => {
                if byte != b'\n' {
                    self.place = Place::LineComment;
                }
            }
            Place::Slash => {
                if byte == b'*' {
                    self.place = Place::BlockComment;
                } else {
                    self.token(Token::Other);
                    return self.fresh(byte);
                }
            }
            Place::BlockComment => self.place = if byte == b'*' { Place::Star } else { Place::BlockComment },
            Place::Star => match byte {
                b'/' => {}
                b'*' => self.place = Place::Star,
                _ => self.place = Place::BlockComment,
            },
        }
        false
    }

    /// A byte outside of words, quotes and comments.
    fn fresh(&mut self, byte: u8) -> bool {
        match byte {
            b';' => {
                self.token(Token::Semicolon);
                return self.part == Part::Start;
            }
            b' ' | b'\t' | b'\n' | b'\r' | 0x0c => {}
            b'-' => self.place = Place::Dash,
            b'/' => self.place = Place::Slash,
            b'\'' | b'"' | b'`' => {
                self.token(Token::Other);
                self.place = Place::Quoted(byte);
            }
            b'[' => {
                self.token(Token::Other);
                self.place = Place::Quoted(b']');
            }
            _ if is_of_a_word(byte) => {
                let mut word = [0; 10];
                word[0] = byte.to_ascii_lowercase();
                self.place = Place::Word(word, 1);
            }
            _ => self.token(Token::Other),
        }
        false
    }
}

fn is_of_a_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 0x80
}

/// The functions that a dump may call: those that compute a value out of what they are given, the clock and
/// chance. A table can have them in a default, a rule, a computed column or an index. Whatever is not here is
/// refused: a function of the sqlite3 program or of a newer SQLite could read a file.
static FUNCTIONS: [&str; 80] = [
    // Text and bytes. LIKE, GLOB and -> are functions, too.
    "char", "concat", "concat_ws", "format", "glob", "hex", "instr", "length", "like", "lower", "ltrim", "octet_length", "printf", "quote",
    "replace", "rtrim", "soundex", "substr", "substring", "trim", "unhex", "unicode", "unistr", "unistr_quote", "upper", "zeroblob",
    // Numbers and choices.
    "abs", "coalesce", "if", "ifnull", "iif", "likelihood", "likely", "max", "min", "nullif", "random", "randomblob", "round", "sign", "typeof",
    "unlikely",
    // Dates.
    "current_date", "current_time", "current_timestamp", "date", "datetime", "julianday", "strftime", "time", "timediff", "unixepoch",
    // JSON.
    "->", "->>", "json", "json_array", "json_array_insert", "json_array_length", "json_error_position", "json_extract", "json_insert",
    "json_object", "json_patch", "json_pretty", "json_quote", "json_remove", "json_replace", "json_set", "json_type", "json_valid", "jsonb",
    "jsonb_array", "jsonb_array_insert", "jsonb_extract", "jsonb_insert", "jsonb_object", "jsonb_patch", "jsonb_remove", "jsonb_replace",
    "jsonb_set",
];

/// What a statement of a dump may do. Whatever is not here is refused: a dump makes tables and fills them.
fn allowed(action: &AuthAction<'_>) -> Result<(), Refusal> {
    match action {
        AuthAction::Read { .. }
        | AuthAction::Insert { .. }
        | AuthAction::Update { .. }
        | AuthAction::Delete { .. }
        | AuthAction::CreateTable { .. }
        | AuthAction::CreateIndex { .. }
        | AuthAction::CreateTrigger { .. }
        | AuthAction::CreateView { .. }
        // CREATE INDEX asks for this one, too.
        | AuthAction::Reindex { .. }
        | AuthAction::Analyze { .. } => Ok(()),
        // rusqlite has no word for COMMIT.
        AuthAction::Transaction { operation: TransactionOperation::Begin | TransactionOperation::Unknown } => Ok(()),
        AuthAction::Transaction { .. } => Err(Refusal::Rollback),
        AuthAction::Select | AuthAction::Recursive => Err(Refusal::Question),
        AuthAction::Function { function_name } if FUNCTIONS.iter().any(|name| function_name.eq_ignore_ascii_case(name)) => Ok(()),
        AuthAction::Function { function_name } => Err(Refusal::Function((*function_name).to_string())),
        AuthAction::Pragma { pragma_name, pragma_value: Some(value) }
            if ["foreign_keys", "user_version", "application_id"].iter().any(|name| pragma_name.eq_ignore_ascii_case(name))
                && value.len() <= 20 =>
        {
            Ok(())
        }
        AuthAction::Pragma { pragma_name, .. } => Err(Refusal::Setting((*pragma_name).to_string())),
        AuthAction::Attach { .. } | AuthAction::Detach { .. } => Err(Refusal::OtherFile),
        other => {
            // `DropTable { table_name: "t" }`: the first word says what it was.
            let text = format!("{other:?}");
            Err(Refusal::Action(text.split([' ', '{', '(']).next().unwrap_or("").to_string()))
        }
    }
}

/// The table of the counters (`AUTOINCREMENT`). SQLite makes it with the first table that counts, and lets
/// nobody else make one of this name. sqlite3 writes these lines all the same: 3.55 the first, older
/// ones the second also when no table counts any more.
static COUNTERS: &str = "CREATE TABLE IF NOT EXISTS sqlite_sequence(name,seq);";
static NO_COUNTERS: &str = "DELETE FROM sqlite_sequence;";

/// The statement that sqlite3 writes before the rows of the statistics, by the newer and the older name. To
/// run it, SQLite itself reads the statistics.
static STATISTICS: [&str; 2] = ["ANALYZE sqlite_schema;", "ANALYZE sqlite_master;"];

/// What the statement that runs has asked SQLite for. A `SELECT` that reads a table, or a second one, could
/// make more rows than the dump has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Nothing,
    /// It reads a table, as a `DELETE` with a condition does.
    Reads,
    /// One `SELECT` that reads no table. For several rows in one `VALUES` SQLite asks for exactly this.
    Rows,
    /// One of [`STATISTICS`], which may read.
    Statistics,
}

/// The folder that a restore writes to, and how much stays free there.
#[derive(Clone, Debug)]
struct Room {
    folder: PathBuf,
    keep: u64,
}

impl Room {
    fn of(folder: PathBuf) -> Option<Room> {
        match free_space(&folder) {
            Cap::Known(free) => Some(Room { folder, keep: free / KEPT_FREE }),
            Cap::Unknown(_) => None,
        }
    }

    fn check(&self) -> Result<(), Problem> {
        match free_space(&self.folder) {
            Cap::Known(free) if free < self.keep => Err(Problem::DiskFull(self.folder.clone(), self.keep)),
            Cap::Known(_) | Cap::Unknown(_) => Ok(()),
        }
    }
}

/// What the functions know that SQLite calls while a statement runs. SQLite itself only says "not
/// authorized" or "interrupted", so the reason is kept here.
struct Watch {
    why: Option<Problem>,
    asked: Asked,
    /// When the time of the restore is over. `None`: no statement runs, or its time has no end.
    ends: Option<Instant>,
    time: Duration,
    room: Option<Room>,
    looked: Instant,
}

impl Watch {
    /// Whether the statement may do this.
    fn allows(&mut self, asked: &AuthContext<'_>) -> Authorization {
        // `accessor` is the trigger or the view that asks. The statement of a dump asks by itself.
        let answer = match (&asked.action, asked.accessor, self.asked) {
            (AuthAction::Select | AuthAction::Read { .. }, None, Asked::Statistics) => Ok(()),
            // SQLite counts the lines of its statistics before it reads them.
            (AuthAction::Function { function_name }, None, Asked::Statistics) if function_name.eq_ignore_ascii_case("count") => Ok(()),
            (AuthAction::Select, None, Asked::Nothing) => {
                self.asked = Asked::Rows;
                Ok(())
            }
            (AuthAction::Read { .. }, None, Asked::Nothing) => {
                self.asked = Asked::Reads;
                Ok(())
            }
            (AuthAction::Read { .. }, None, Asked::Rows) => Err(Refusal::Question),
            (action, _, _) => allowed(action),
        };
        match answer {
            Ok(()) => Authorization::Allow,
            Err(why) => {
                self.why.get_or_insert(Problem::Refused(why));
                Authorization::Deny
            }
        }
    }

    /// Whether the statement has to end, because of the time or the room on the disk.
    fn is_over(&mut self) -> bool {
        let now = Instant::now();
        let mut over = None;
        if self.ends.is_some_and(|ends| now >= ends) {
            over = Some(Problem::TooLong(self.time));
        } else if now.duration_since(self.looked) >= LOOK_AT_THE_DISK {
            self.looked = now;
            over = self.room.as_ref().and_then(|room| room.check().err());
        }
        let ends = over.is_some();
        if let Some(why) = over {
            self.why.get_or_insert(why);
        }
        ends
    }
}

/// The [`Watch`], which the two functions of SQLite and the restore share.
#[derive(Clone)]
struct Shared(Arc<Mutex<Watch>>);

impl Shared {
    fn new(allowance: &Allowance) -> Shared {
        Shared(Arc::new(Mutex::new(Watch {
            why: None,
            asked: Asked::Nothing,
            ends: None,
            time: allowance.limits.time,
            room: allowance.room.clone(),
            looked: Instant::now(),
        })))
    }

    fn get(&self) -> MutexGuard<'_, Watch> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Before a statement runs, with the time that is `left` for it.
    fn begin(&self, left: Duration, asked: Asked) -> Result<Instant, Problem> {
        let started = Instant::now();
        let mut watch = self.get();
        watch.ends = started.checked_add(left);
        watch.asked = asked;
        // SQLite asks only after some steps, and a dump can have a million short statements.
        if watch.is_over() {
            return Err(watch.why.take().unwrap_or(Problem::TooLong(watch.time)));
        }
        Ok(started)
    }

    /// The reason behind an error, or the error. `size`: how large the database may become.
    fn reason(&self, error: rusqlite::Error, size: u64) -> Problem {
        let mut watch = self.get();
        if let Some(why) = watch.why.take() {
            return why;
        }
        if words(&error).0 == Some(ErrorCode::DiskFull) {
            // SQLite has this one word for a full disk and for `max_page_count`.
            let full = watch.room.as_ref().and_then(|room| room.check().err());
            return full.unwrap_or(Problem::TooLarge(size));
        }
        Problem::from(error)
    }
}

/// Runs SQL text into an empty database file. The text is written to it, statement after statement runs,
/// and [`Restore::finish`] says whether it was a whole dump.
pub struct Restore {
    db: Connection,
    splitter: Splitter,
    statement: Vec<u8>,
    watch: Shared,
    allowance: Allowance,
    /// Between `PRAGMA writable_schema=ON;` and `OFF;`: the only place for the row of a virtual table.
    schema_is_open: bool,
    ran: u64,
    /// Why nothing more runs.
    problem: Option<Problem>,
}

impl Restore {
    /// # Errors
    ///
    /// What SQLite says about the file.
    pub fn into_empty(file: &Path, allowance: Allowance) -> Result<Restore, Problem> {
        let mut db = open(file, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        allowance.name_the_folder(&db)?;
        let limits = allowance.limits;
        // The file has no name yet and goes away when the restore fails, so it needs no journal beside it.
        db.execute_batch("PRAGMA journal_mode=MEMORY; PRAGMA synchronous=OFF; PRAGMA foreign_keys=OFF;")?;
        let page: i64 = db.query_row("PRAGMA page_size", [], |row| row.get(0))?;
        let pages = limits.size / u64::try_from(page).unwrap_or(4096).max(1);
        // SQLite's own largest number of pages.
        let pages = pages.clamp(1, 4_294_967_294);
        db.execute_batch(&format!("PRAGMA max_page_count={pages};"))?;
        limit_values(&db, limits.value)?;
        let watch = Shared::new(&allowance);
        let list = watch.clone();
        db.authorizer(Some(move |asked: AuthContext<'_>| list.get().allows(&asked)))?;
        let clock = watch.clone();
        db.progress_handler(STEPS_AT_ONCE, Some(move || clock.get().is_over()))?;
        Ok(Restore {
            db,
            splitter: Splitter::default(),
            statement: Vec::new(),
            watch,
            allowance,
            schema_is_open: false,
            ran: 0,
            problem: None,
        })
    }

    /// Why the restore stopped, when a write to it ended with an error.
    pub fn problem(&mut self) -> Option<Problem> {
        self.problem.take()
    }

    /// The end of the text. What comes back is left for the check of the new file.
    ///
    /// # Errors
    ///
    /// [`Problem::NotWhole`] when the text stops inside a statement or before its COMMIT, and what
    /// stopped the restore before.
    pub fn finish(mut self) -> Result<Allowance, Problem> {
        if let Some(why) = self.problem.take() {
            return Err(why);
        }
        // A last line without its line break can still be a comment.
        self.splitter.step(b'\n');
        if !self.splitter.between_statements() {
            command_of_the_shell(&String::from_utf8_lossy(&self.statement))?;
            return Err(Problem::NotWhole);
        }
        if self.ran == 0 || !self.db.is_autocommit() {
            return Err(Problem::NotWhole);
        }
        self.db.close().map_err(|(_, why)| Problem::from(why))?;
        Ok(self.allowance)
    }

    fn take(&mut self, bytes: &[u8]) -> Result<(), Problem> {
        for byte in bytes {
            self.statement.push(*byte);
            if self.splitter.step(*byte) {
                let statement = std::mem::take(&mut self.statement);
                self.run(&statement)?;
                self.statement = statement;
                self.statement.clear();
            } else if self.statement.len() >= STATEMENT_BYTES_MAX {
                return Err(Problem::Refused(Refusal::StatementTooLong));
            }
        }
        Ok(())
    }

    fn run(&mut self, statement: &[u8]) -> Result<(), Problem> {
        let text = as_text(statement)?;
        let text = text.trim();
        command_of_the_shell(text)?;
        if text == SCHEMA_OPENS || text == SCHEMA_CLOSES {
            self.schema_is_open = text == SCHEMA_OPENS;
            return Ok(());
        }
        if let Some(values) = SCHEMA_ROWS.iter().find_map(|row| text.strip_prefix(row)) {
            let row = virtual_table(values).filter(|_| self.schema_is_open);
            let (name, sql) = row.ok_or(Problem::Refused(Refusal::SchemaRow))?;
            return self.add_virtual_table(&name, &sql);
        }
        if text == COUNTERS || text == NO_COUNTERS {
            self.in_the_schema(COUNTERS, &[])?;
        }
        if text == COUNTERS {
            return Ok(());
        }
        let asked = if STATISTICS.contains(&text) { Asked::Statistics } else { Asked::Nothing };
        let started = self.watch.begin(self.allowance.left, asked)?;
        let ran = self.db.execute_batch(text);
        {
            // The statements of ours that open the schema begin fresh, too.
            let mut watch = self.watch.get();
            watch.ends = None;
            watch.asked = Asked::Nothing;
        }
        self.allowance.left = self.allowance.left.saturating_sub(started.elapsed());
        ran.map_err(|error| self.watch.reason(error, self.allowance.limits.size))?;
        self.ran += 1;
        Ok(())
    }

    /// The tables behind a virtual table come out of the dump, so it is not made again with
    /// `CREATE VIRTUAL TABLE`, which makes them, too. Only its row goes into the schema.
    fn add_virtual_table(&mut self, name: &str, sql: &str) -> Result<(), Problem> {
        let row = "INSERT INTO sqlite_schema(type, name, tbl_name, rootpage, sql) VALUES('table', ?1, ?1, 0, ?2)";
        self.in_the_schema(row, &[name, sql])
    }

    /// Runs one statement that SQLite allows only with an open schema. Its text is ours, and what came out of
    /// the dump goes in through `values`.
    fn in_the_schema(&mut self, statement: &'static str, values: &[&str]) -> Result<(), Problem> {
        self.db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, false)?;
        self.db.set_db_config(DbConfig::SQLITE_DBCONFIG_WRITABLE_SCHEMA, true)?;
        let added = self.db.execute(statement, rusqlite::params_from_iter(values));
        self.db.set_db_config(DbConfig::SQLITE_DBCONFIG_WRITABLE_SCHEMA, false)?;
        self.db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
        added.map_err(|error| self.watch.reason(error, self.allowance.limits.size))?;
        self.ran += 1;
        Ok(())
    }
}

impl Write for Restore {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.problem.is_none() {
            self.problem = self.take(bytes).err();
        }
        match &self.problem {
            None => Ok(bytes.len()),
            Some(why) => Err(io::Error::other(why.to_string())),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A line that starts with a point is for the sqlite3 program and no SQL.
fn command_of_the_shell(statement: &str) -> Result<(), Problem> {
    let statement = statement.trim_start();
    if statement.starts_with('.') {
        let word = statement.split_whitespace().next().unwrap_or("").chars().take(20).collect();
        return Err(Problem::Refused(Refusal::Command(word)));
    }
    Ok(())
}

/// The name and the statement in the rest of a [`SCHEMA_ROWS`] line: `'table','t','t',0,'CREATE VIRTUAL
/// TABLE t ...');` and nothing else.
fn virtual_table(values: &str) -> Option<(String, String)> {
    let values = values.strip_prefix("'table',")?;
    let (name, values) = literal(values)?;
    let (table, values) = literal(values.strip_prefix(',')?)?;
    let (sql, values) = literal(values.strip_prefix(",0,")?)?;
    (values == ");" && name == table && is_virtual(&sql)).then_some((name, sql))
}

/// The text of the literal that `sql` starts with, and what follows it.
fn literal(sql: &str) -> Option<(String, &str)> {
    let mut rest = sql.strip_prefix('\'')?;
    let mut text = String::new();
    loop {
        let (part, after) = rest.split_once('\'')?;
        text.push_str(part);
        match after.strip_prefix('\'') {
            Some(after) => {
                text.push('\'');
                rest = after;
            }
            None => return Some((text, after)),
        }
    }
}

/// The statement as text. A database can hold text that is not UTF-8, and sqlite3 wrote its bytes into
/// the dump as they were: such a literal goes in as bytes.
fn as_text(statement: &[u8]) -> Result<Cow<'_, str>, Problem> {
    let not_text = || Problem::Said("a statement of the dump is no text".to_string());
    if statement.contains(&0) {
        return Err(not_text());
    }
    if let Ok(text) = std::str::from_utf8(statement) {
        return Ok(Cow::Borrowed(text));
    }
    let mut out = Vec::with_capacity(statement.len());
    let mut rest = statement;
    while let Some(start) = rest.iter().position(|b| *b == b'\'') {
        let (before, from) = rest.split_at(start);
        out.extend_from_slice(before);
        let mut bytes = Vec::new();
        let mut at = 1;
        loop {
            match (from.get(at), from.get(at + 1)) {
                (Some(b'\''), Some(b'\'')) => {
                    bytes.push(b'\'');
                    at += 2;
                }
                (Some(b'\''), _) => break,
                (Some(byte), _) => {
                    bytes.push(*byte);
                    at += 1;
                }
                (None, _) => return Err(not_text()),
            }
        }
        let (whole, after) = from.split_at(at + 1);
        if std::str::from_utf8(whole).is_ok() {
            out.extend_from_slice(whole);
        } else {
            write_text_as_bytes(&bytes, &mut out);
        }
        rest = after;
    }
    out.extend_from_slice(rest);
    String::from_utf8(out).map(Cow::Owned).map_err(|_| not_text())
}

#[cfg(test)]
#[path = "sqlite_test.rs"]
mod sqlite_test;
