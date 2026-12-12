//! The SQL engine behind the vault: [`SqlEngine`] is the whole seam (run a statement, read rows,
//! hand out the database as bytes), [`MemDb`] is turso on it - pure Rust, in memory.
//!
//! The database lives in turso's own in-memory IO (`turso_core::MemoryIO`): it is made from bytes
//! (the decrypted image of the vault file, [`MemDb::from_image`]) and handed back as bytes
//! ([`SqlEngine::image`], after a checkpoint that folds the write-ahead log into the file). No
//! plaintext file is ever written, no temporary folder is used and there is no second file next to
//! the database. Nothing here is shared between databases: each [`MemDb`] owns its IO.
//!
//! Why not the page encryption of turso itself: it is experimental in the version this tree uses
//! (0.7.2), takes a raw key with no key derivation and no place for key slots, and does not bind a
//! page to its number, so a page of the file could be swapped for another or an older one without
//! the tag failing. The container (`container.rs`) seals the whole image with one tag.
//!
//! turso's futures complete without a reactor on this IO: they are driven by a busy-polling
//! `block_on`, as the dll's `Db` and the query cache of azlin-storage do.

use std::fmt;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use turso::{params::Params, Builder, Connection, Database, Value};
use turso_core::{Buffer, Completion, MemoryIO, OpenFlags, IO};

/// The name of the database file inside the in-memory IO. The `:memory:` prefix is what keeps turso
/// from entering the database into its process-wide registry, which shares ONE database between
/// every open of the same file identity: two vaults open at once (or two tests) would see each
/// other's tables. Each [`MemDb`] has its own IO, so the same name in each is a different file.
const DB_PATH: &str = ":memory:vault";

/// Why a statement or a database failed: turso's own sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbError(pub String);

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the vault's database: {}", self.0)
    }
}

fn db_error(e: impl fmt::Display) -> DbError {
    DbError(e.to_string())
}

/// One cell of a row or one bound parameter.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Int(i64),
    Text(String),
    Blob(Vec<u8>),
}

impl Cell {
    /// The cell as text ("" for anything else).
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Cell::Text(t) => t.clone(),
            _ => String::new(),
        }
    }

    /// The cell as a whole number (0 for anything else).
    #[must_use]
    pub fn int(&self) -> i64 {
        match self {
            Cell::Int(n) => *n,
            _ => 0,
        }
    }

    /// The cell as a count or a time: a negative number is 0.
    #[must_use]
    pub fn uint(&self) -> u64 {
        u64::try_from(self.int()).unwrap_or(0)
    }

    /// The cell as bytes (empty for anything else).
    #[must_use]
    pub fn blob(&self) -> Vec<u8> {
        match self {
            Cell::Blob(b) => b.clone(),
            _ => Vec::new(),
        }
    }
}

impl From<&str> for Cell {
    fn from(text: &str) -> Cell {
        Cell::Text(text.to_string())
    }
}

impl From<String> for Cell {
    fn from(text: String) -> Cell {
        Cell::Text(text)
    }
}

impl From<u64> for Cell {
    fn from(n: u64) -> Cell {
        Cell::Int(i64::try_from(n).unwrap_or(i64::MAX))
    }
}

impl From<bool> for Cell {
    fn from(b: bool) -> Cell {
        Cell::Int(i64::from(b))
    }
}

/// What the vault asks of a SQL database. One implementation ships ([`MemDb`]); the seam is here
/// so that another engine (SQLite through rusqlite, say) can stand in without touching the
/// container, the schema or the merge.
pub trait SqlEngine {
    /// Runs one statement; the rows it changed.
    fn execute(&self, sql: &str, params: &[Cell]) -> Result<u64, DbError>;
    /// Runs one query; every row.
    fn rows(&self, sql: &str, params: &[Cell]) -> Result<Vec<Vec<Cell>>, DbError>;
    /// The database as one file's bytes, the write-ahead log folded in.
    fn image(&self) -> Result<Vec<u8>, DbError>;
}

/// Runs one of turso's futures to its end on this thread.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut context) {
            return out;
        }
        std::hint::spin_loop();
    }
}

fn value_of(cell: &Cell) -> Value {
    match cell {
        Cell::Null => Value::Null,
        Cell::Int(n) => Value::Integer(*n),
        Cell::Text(t) => Value::Text(t.clone()),
        Cell::Blob(b) => Value::Blob(b.clone()),
    }
}

fn cell_of(value: Value) -> Cell {
    match value {
        Value::Integer(n) => Cell::Int(n),
        Value::Text(t) => Cell::Text(t),
        Value::Blob(b) => Cell::Blob(b),
        _ => Cell::Null,
    }
}

/// turso, in memory.
pub struct MemDb {
    // In the order they are dropped: the connection first, then the database, then the IO.
    connection: Connection,
    _database: Database,
    io: Arc<MemoryIO>,
}

impl MemDb {
    /// A new, empty database.
    pub fn empty() -> Result<MemDb, DbError> {
        MemDb::open(Arc::new(MemoryIO::new()))
    }

    /// The database whose file is `image` (what [`SqlEngine::image`] gave, or what the container
    /// opened).
    pub fn from_image(image: &[u8]) -> Result<MemDb, DbError> {
        // The image is what a tag vouched for, but a 0.x engine may still stumble on a database it
        // did not write: a panic in it is an error here (a build that aborts on panic aborts).
        let image = image.to_vec();
        std::panic::catch_unwind(move || MemDb::from_image_unguarded(&image))
            .unwrap_or_else(|_| Err(DbError("the engine failed on the database image".to_string())))
    }

    fn from_image_unguarded(image: &[u8]) -> Result<MemDb, DbError> {
        let io = Arc::new(MemoryIO::new());
        let file = io
            .open_file(DB_PATH, OpenFlags::Create, false)
            .map_err(db_error)?;
        let written = file
            .pwrite(
                0,
                Arc::new(Buffer::new(image.to_vec())),
                Completion::new_write(|_| {}),
            )
            .map_err(db_error)?;
        if !written.finished() {
            return Err(DbError("the in-memory file did not take the image".to_string()));
        }
        MemDb::open(io)
    }

    fn open(io: Arc<MemoryIO>) -> Result<MemDb, DbError> {
        let shared: Arc<dyn IO> = io.clone();
        let database = block_on(Builder::new_local(DB_PATH).with_io_impl(shared).build())
            .map_err(db_error)?;
        let connection = database.connect().map_err(db_error)?;
        Ok(MemDb {
            connection,
            _database: database,
            io,
        })
    }
}

impl SqlEngine for MemDb {
    fn execute(&self, sql: &str, params: &[Cell]) -> Result<u64, DbError> {
        let values = params.iter().map(value_of).collect();
        block_on(self.connection.execute(sql, Params::Positional(values))).map_err(db_error)
    }

    fn rows(&self, sql: &str, params: &[Cell]) -> Result<Vec<Vec<Cell>>, DbError> {
        let values = params.iter().map(value_of).collect();
        let mut rows =
            block_on(self.connection.query(sql, Params::Positional(values))).map_err(db_error)?;
        let mut out = Vec::new();
        while let Some(row) = block_on(rows.next()).map_err(db_error)? {
            let cells = (0..row.column_count())
                .map(|i| row.get_value(i).map_or(Cell::Null, cell_of))
                .collect();
            out.push(cells);
        }
        Ok(out)
    }

    fn image(&self) -> Result<Vec<u8>, DbError> {
        // Fold the write-ahead log into the database file: TRUNCATE leaves the file whole.
        self.rows("PRAGMA wal_checkpoint(TRUNCATE)", &[])?;
        let file = self
            .io
            .open_file(DB_PATH, OpenFlags::None, false)
            .map_err(db_error)?;
        let size = usize::try_from(file.size().map_err(db_error)?).map_err(db_error)?;
        let buffer = Arc::new(Buffer::new(vec![0u8; size]));
        let read = file
            .pread(0, Completion::new_read(buffer.clone(), |_| None))
            .map_err(db_error)?;
        if !read.finished() {
            return Err(DbError("the in-memory file did not answer a read".to_string()));
        }
        Ok(buffer.as_slice().to_vec())
    }
}
