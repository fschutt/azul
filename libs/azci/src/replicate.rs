//! Tools from one store into another: `tool replicate`, and the local cache that fills
//! itself from the master when a tool is first needed.
//!
//! Only what is missing is copied. A tool is listed in the other store only after the
//! digest of what arrived there was checked. A copy that was cut off goes on where it was.
//! The source is only read. The copy needs nothing from where it came from.
//!
//! A store is a database, or a folder (on disk or on an Azlin Drive) with `index.json`
//! and a file `blobs/sha384-<hex>` for each tool. The master serves such a folder over
//! HTTPS.

use std::{
    cell::RefCell,
    collections::HashSet,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use azlin_secrets::Transport;
use azul_crypto::hash::{HashAlg, HashRole, Hasher};
use serde_json::{json, Map, Value};

use crate::{
    artifact::{self, Compiler, Machine, Want},
    bundled::Bundled,
    encoding::{self, Encoding, Tee},
    location::{self, Folder, Location},
    release_files,
    tools::{self, Database, Tool},
    tools_list::{self, Guard},
};

/// The master tool store. It asks for no token. `AZCI_MASTER_URL` names another.
const MASTER: &str = "https://tools.azlin.io/v1";
/// A chunk of a web store larger than this is refused.
const LARGEST_CHUNK: u64 = 8 << 20;
/// A tool of more chunks (of 512 KB) than this is refused.
const MOST_CHUNKS: u64 = 8192;
const WRONG_DIGEST: &str = "what arrived does not have its digest, so it was not added";
/// What is said when the stored stream cannot be turned into the bytes of the digest.
const NOT_WHOLE: &str = "what arrived is not a whole stream of its encoding";

/// The tables every tool store has, as libs/azci-tools/upload.py makes them.
pub(crate) static SCHEMA: [&str; 2] = [
    "CREATE TABLE IF NOT EXISTS tools (\
     name TEXT NOT NULL, version TEXT NOT NULL, target TEXT NOT NULL DEFAULT 'wasm32-wasix', \
     digest TEXT NOT NULL, size INTEGER NOT NULL, chunks INTEGER NOT NULL, file TEXT NOT NULL, \
     source TEXT NOT NULL, smoke TEXT NOT NULL, uploaded_at TEXT DEFAULT (datetime('now')), \
     encoding TEXT NOT NULL DEFAULT 'identity', stored_size INTEGER, \
     PRIMARY KEY (name, version, target))",
    "CREATE TABLE IF NOT EXISTS chunks (\
     digest TEXT NOT NULL, seq INTEGER NOT NULL, data BLOB NOT NULL, \
     PRIMARY KEY (digest, seq))",
];

/// A row of a table: every column with its value.
pub type Row = Map<String, Value>;

/// The forms a blob can be kept in.
static FORMS: [Encoding; 3] = [Encoding::Identity, Encoding::Azc1, Encoding::Zstd];

/// A table besides `tools` and `chunks`: what else a store says about its tools, for
/// example which engines run them.
pub struct Table {
    pub name: String,
    /// The statement that made it, if the source has one.
    pub schema: Option<String>,
    pub rows: Vec<Row>,
}

/// What a table of a store is for, by its name. SQLite does not tell `Tools` from `tools`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    /// The tools and their bytes, or it belongs to the database: only [`copy_tool`] writes there, which checks the bytes.
    TheStore,
    Artifacts,
    /// What else the store says about its tools.
    More,
}

impl Holds {
    fn of(name: &str) -> Holds {
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "tools" | "chunks" => Holds::TheStore,
            ARTIFACTS => Holds::Artifacts,
            name if ["sqlite_", "libsql_", "_"].iter().any(|own| name.starts_with(own)) => Holds::TheStore,
            _ => Holds::More,
        }
    }
}

/// Where tools come from.
pub trait ToolSource {
    /// Every tool, with all the columns the source has.
    fn tools(&self) -> Result<Vec<Row>, String>;
    fn tables(&self) -> Result<Vec<Table>, String>;
    /// Chunk `number` of the blob with this digest, in hex. The chunks are those of the stored
    /// stream, which `stored` describes.
    fn chunk(&self, digest: &str, stored: &Stored, number: u64) -> Result<String, String>;
}

/// Where tools can be copied to.
pub trait ToolSink {
    /// Makes the store ready to be written.
    fn prepare(&self) -> Result<(), String>;
    /// What it says about the tool with this name, version and target, if it has it.
    fn listed(&self, tool: &Row) -> Result<Option<Row>, String>;
    /// Gets the bytes of a tool and checks their digest (that of the plain bytes, after the
    /// stream is decoded). The result is the number of chunks that had to be fetched.
    fn take(&self, from: &dyn ToolSource, digest: &str, stored: &Stored) -> Result<u64, String>;
    /// Lists a tool, or replaces what is said about it. Only once its bytes are here.
    fn list(&self, tool: &Row) -> Result<(), String>;
    fn add_table(&self, table: &Table) -> Result<(), String>;
    /// Drops the chunks of a blob in the form `stored` unless a listed tool or artifact still asks for that form.
    /// The number of chunks dropped. A store that keeps a blob under the digest alone has nothing to drop.
    fn release(&self, _digest: &str, _stored: &Stored) -> Result<u64, String> {
        Ok(0)
    }
}

pub trait ToolStore: ToolSource + ToolSink {}

impl<T: ToolSource + ToolSink> ToolStore for T {}

/// How the bytes of a tool are kept in a store, from its row: the column `encoding` (a row
/// without one is `identity`), the length of the stored stream (`stored_size`, else `size`)
/// and its number of chunks. The digest of the row is that of the plain bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    pub encoding: Encoding,
    pub size: u64,
    pub chunks: u64,
}

impl Stored {
    /// A row that says what cannot be used is refused with the reason.
    pub fn of(row: &Row) -> Result<Stored, String> {
        let encoding = match row.get("encoding") {
            None | Some(Value::Null) => Encoding::Identity,
            Some(Value::String(word)) => Encoding::parse(word)?,
            Some(other) => return Err(format!("the encoding of the row is not a word: it is {other}")),
        };
        let number = |column: &str| row.get(column).and_then(Value::as_u64);
        let chunks = number("chunks")
            .filter(|n| (1..=MOST_CHUNKS).contains(n))
            .ok_or_else(|| format!("not a usable number of chunks: the row has {} and the usable numbers are 1 to {MOST_CHUNKS}", row.get("chunks").map_or("a missing value".to_string(), ToString::to_string)))?;
        let size = number("stored_size")
            .or_else(|| number("size"))
            .filter(|n| (1..=encoding::LARGEST_PLAIN).contains(n))
            .ok_or_else(|| format!("not a usable size of the stored bytes: the row has {} and the usable sizes are 1 to {}", row.get("stored_size").or_else(|| row.get("size")).map_or("a missing value".to_string(), ToString::to_string), encoding::LARGEST_PLAIN))?;
        Ok(Stored { encoding, size, chunks })
    }

    /// The key of the chunks in a database.
    fn key(&self, digest: &str) -> String {
        self.encoding.chunk_key(digest)
    }
}

/// Writes the plain bytes of the file `digest` to `out`. A packed file is unpacked on the way.
pub(crate) fn write_plain(store: &dyn ToolSource, digest: &str, stored: &Stored, out: impl Write) -> Result<(), String> {
    let get = |number| bytes(&store.chunk(digest, stored, number)?);
    encoding::decode_into(stored.encoding, Chunks::new(stored.chunks, &get), out).map(drop)
}

/// The chunks of a blob, one after the other, as a stream of bytes.
struct Chunks<'a> {
    next: u64,
    count: u64,
    get: &'a dyn Fn(u64) -> Result<Vec<u8>, String>,
    data: Vec<u8>,
    at: usize,
}

impl<'a> Chunks<'a> {
    fn new(count: u64, get: &'a dyn Fn(u64) -> Result<Vec<u8>, String>) -> Chunks<'a> {
        Chunks { next: 0, count, get, data: Vec::new(), at: 0 }
    }
}

impl Read for Chunks<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.data.len() {
            if self.next == self.count {
                return Ok(0);
            }
            self.data = (self.get)(self.next).map_err(io::Error::other)?;
            self.next += 1;
            self.at = 0;
        }
        let n = buf.len().min(self.data.len() - self.at);
        buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// A tool store in a database.
pub struct Sql<'a> {
    pub database: &'a Database,
    pub transport: &'a dyn Transport,
}

/// A name that can stand in a statement.
fn plain(name: &str) -> Result<&str, String> {
    let usable = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if usable {
        Ok(name)
    } else {
        Err(format!("{name:?} cannot be the name of a table or a column"))
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\0', "").replace('\'', "''"))
}

fn literal(value: &Value) -> String {
    match value {
        Value::Null => "NULL".to_string(),
        Value::Bool(yes) => u8::from(*yes).to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => quoted(text),
        other => quoted(&other.to_string()),
    }
}

/// The columns of a row and their values, as they stand in a statement.
fn spelled(row: &Row) -> Result<(Vec<String>, Vec<String>), String> {
    let mut columns = Vec::new();
    let mut values = Vec::new();
    for (column, value) in row {
        columns.push(format!("\"{}\"", plain(column)?));
        values.push(literal(value));
    }
    Ok((columns, values))
}

fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.len() % 2 == 0 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What is wrong with the hex text of a chunk, as a clause.
fn hex_fault(hex: &str) -> String {
    if hex.is_empty() {
        "the text is empty".to_string()
    } else if hex.len() % 2 != 0 {
        format!("the text has {} characters, an odd number", hex.len())
    } else {
        let at = hex.bytes().position(|b| !b.is_ascii_hexdigit()).unwrap_or(0);
        format!("the byte at position {at} of {} is outside the hex digits", hex.len())
    }
}

fn bytes(hex: &str) -> Result<Vec<u8>, String> {
    let damaged = || format!("a chunk of the tool store is damaged: {}", hex_fault(hex));
    if !is_hex(hex) {
        return Err(damaged());
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).map_err(|_| damaged()))
        .collect()
}

/// A digest as a store writes it: `sha384:` and 96 hex digits.
fn checked(digest: &str) -> Result<&str, String> {
    match digest.strip_prefix("sha384:") {
        Some(hex) if hex.len() == 96 && is_hex(hex) => Ok(digest),
        _ => Err(format!("{digest:?} is not a SHA-384 digest")),
    }
}

pub(crate) fn field<'a>(row: &'a Row, column: &str) -> &'a str {
    row.get(column).and_then(Value::as_str).unwrap_or("")
}

fn same_tool(a: &Row, b: &Row) -> bool {
    ["name", "version", "target"]
        .iter()
        .all(|column| field(a, column) == field(b, column))
}

fn hex(data: &[u8]) -> String {
    static DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut text = String::with_capacity(data.len() * 2);
    for byte in data {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

/// What `feed` writes, as the hash of the content role takes it in.
struct Sink(Hasher);

impl Write for Sink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.update(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The SHA-384 of what `feed` writes, as `sha384:<hex>`. It is made here, with the hash of the content role, and by
/// no program: a node of a minimal image has none. The stores name the algorithm in the digest, so a content role that
/// moves to another algorithm stops here and makes no digest that no store has.
pub(crate) fn sha384(feed: impl FnOnce(&mut dyn Write) -> Result<(), String>) -> Result<String, String> {
    let role = HashRole::Content.alg();
    if role != HashAlg::Sha384 {
        return Err(format!("the content role makes {} digests and the stores name sha384", role.name()));
    }
    let mut sink = Sink(Hasher::for_role(HashRole::Content));
    feed(&mut sink)?;
    Ok(format!("sha384:{}", azul_crypto::vectors::encode_hex(&sink.0.finalize().bytes)))
}

pub fn sha384_of(file: &Path) -> Result<String, String> {
    sha384_of_reader(fs::File::open(file).map_err(|e| crate::fsio::io_error(file, &e))?).map_err(|e| format!("{}: {e}", file.display()))
}

/// The sha384 of what a reader gives, as [`sha384_of`] has it.
pub fn sha384_of_reader(mut from: impl io::Read) -> Result<String, String> {
    sha384(|input| std::io::copy(&mut from, input).map(|_| ()).map_err(|e| e.to_string()))
}

/// The sha384 of the plain bytes that the stored stream in `file` decodes to.
fn plain_digest(file: &Path, encoding: Encoding) -> Result<String, String> {
    if encoding == Encoding::Identity {
        return sha384_of(file);
    }
    sha384(|input| {
        let stream = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        encoding::decode_into(encoding, io::BufReader::new(stream), input)
            .map(|_| ())
            .map_err(|why| format!("{NOT_WHOLE} ({why}), so it was not added"))
    })
}

/// Decodes the stored stream in `file` into the file `plain`, and gives the sha384 of what
/// it wrote.
fn decode_file(file: &Path, encoding: Encoding, plain: &Path) -> Result<String, String> {
    sha384(|input| {
        let stream = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let out = fs::File::create(plain).map_err(|e| format!("{}: {e}", plain.display()))?;
        let mut both = Tee(io::BufWriter::new(out), input);
        encoding::decode_into(encoding, io::BufReader::new(stream), &mut both)
            .map_err(|why| format!("{NOT_WHOLE} ({why}), so it was not added"))?;
        both.flush().map_err(|e| format!("{}: {e}", plain.display()))
    })
}

impl Sql<'_> {
    fn query(&self, sql: &str) -> Result<Vec<String>, String> {
        self.database.query(self.transport, sql)
    }

    fn columns(&self, table: &str) -> Result<Vec<String>, String> {
        let table = plain(table)?;
        self.query(&format!("SELECT name FROM pragma_table_info('{table}')"))
    }

    /// The rows of a table; none if there is no such table.
    fn rows(&self, table: &str) -> Result<Vec<Row>, String> {
        let mut pairs = Vec::new();
        for column in self.columns(table)? {
            let column = plain(&column)?;
            pairs.push(format!("'{column}', \"{column}\""));
        }
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!("SELECT json_object({}) FROM {table}", pairs.join(", "));
        self.query(&sql)?
            .iter()
            .map(|line| {
                serde_json::from_str(line).map_err(|_| format!("a row of {table} cannot be read"))
            })
            .collect()
    }

    /// Adds the columns a row has and the table lacks.
    fn add_columns(&self, table: &str, row: &Row) -> Result<(), String> {
        let there = self.columns(table)?;
        for column in row.keys() {
            if !there.contains(column) {
                let (table, column) = (plain(table)?, plain(column)?);
                self.query(&format!("ALTER TABLE {table} ADD COLUMN \"{column}\""))?;
            }
        }
        Ok(())
    }

    fn put(&self, table: &str, row: &Row) -> Result<(), String> {
        let (columns, values) = spelled(row)?;
        self.query(&format!(
            "INSERT OR REPLACE INTO {} ({}) VALUES ({})",
            plain(table)?,
            columns.join(", "),
            values.join(", ")
        ))?;
        Ok(())
    }

    /// Adds a row unless the very same row is there.
    fn put_if_new(&self, table: &str, row: &Row) -> Result<(), String> {
        let (columns, values) = spelled(row)?;
        let same: Vec<String> = columns
            .iter()
            .zip(&values)
            .map(|(column, value)| format!("{column} IS {value}"))
            .collect();
        let table = plain(table)?;
        self.query(&format!(
            "INSERT OR REPLACE INTO {table} ({}) SELECT {} WHERE NOT EXISTS \
             (SELECT 1 FROM {table} WHERE {})",
            columns.join(", "),
            values.join(", "),
            same.join(" AND ")
        ))?;
        Ok(())
    }

    fn make_table(&self, table: &Table) -> Result<(), String> {
        let name = plain(&table.name)?;
        let Some(first) = table.rows.first() else {
            return Ok(());
        };
        if self.columns(name)?.is_empty() {
            // the table of the source, written again from its words (the text of the source is only read); a text
            // of another shape gives a table with the columns of the first row
            let made = match table.schema.as_deref().and_then(|schema| crate::replicate_schema::rebuilt(name, schema)) {
                Some(made) => made,
                None => format!("{name} ({})", spelled(first)?.0.join(", ")),
            };
            self.query(&format!("CREATE TABLE IF NOT EXISTS {made}"))?;
        }
        self.add_columns(name, first)?;
        table.rows.iter().try_for_each(|row| self.put_if_new(name, row))
    }

    fn chunks_here(&self, digest: &str) -> Result<HashSet<u64>, String> {
        let sql = format!("SELECT seq FROM chunks WHERE digest = {}", quoted(digest));
        Ok(self.query(&sql)?.iter().filter_map(|n| n.parse().ok()).collect())
    }

    fn put_chunk(&self, digest: &str, number: u64, hex: &str) -> Result<(), String> {
        if !is_hex(hex) {
            return Err(format!("a chunk of the source is damaged: chunk {number} of {digest}: {}", hex_fault(hex)));
        }
        self.query(&format!(
            "INSERT OR REPLACE INTO chunks (digest, seq, data) VALUES ({}, {number}, X'{hex}')",
            quoted(digest)
        ))?;
        Ok(())
    }

    /// Puts the chunks of the stored stream that are not in `here` into the table. How many.
    fn fetch(
        &self,
        from: &dyn ToolSource,
        digest: &str,
        stored: &Stored,
        here: &HashSet<u64>,
    ) -> Result<u64, String> {
        let key = stored.key(digest);
        let missing: Vec<u64> = (0..stored.chunks).filter(|n| !here.contains(n)).collect();
        for number in &missing {
            self.put_chunk(&key, *number, &from.chunk(digest, stored, *number)?)?;
        }
        Ok(missing.len() as u64)
    }

    /// The keys of the chunks that a row of `tools` or `artifacts` asks for, as a query. A table that is not there, or
    /// has no digest, asks for none.
    fn asked_keys(&self) -> Result<String, String> {
        let mut parts = Vec::new();
        for table in ["tools", ARTIFACTS] {
            let columns = self.columns(table)?;
            if !columns.iter().any(|column| column == "digest") {
                continue;
            }
            // the key of a chunk is `Encoding::chunk_key`: the digest for identity, else `<encoding>:<digest>`
            let key = if columns.iter().any(|column| column == "encoding") {
                "CASE WHEN coalesce(encoding, 'identity') = 'identity' THEN digest ELSE encoding || ':' || digest END"
            } else {
                "digest"
            };
            parts.push(format!("SELECT {key} FROM {table} WHERE digest IS NOT NULL"));
        }
        Ok(if parts.is_empty() { "SELECT ''".to_string() } else { parts.join(" UNION ") })
    }

    /// Whether the chunks in the table decode to the plain bytes of the digest.
    fn check(&self, digest: &str, stored: &Stored) -> Result<(), String> {
        let get = |number: u64| bytes(&self.chunk(digest, stored, number)?);
        let arrived = sha384(|input| {
            encoding::decode_into(stored.encoding, Chunks::new(stored.chunks, &get), input)
                .map(|_| ())
                .map_err(|why| format!("{NOT_WHOLE} ({why}), so it was not added"))
        })?;
        if arrived == digest {
            Ok(())
        } else {
            Err(WRONG_DIGEST.to_string())
        }
    }
}

impl ToolSource for Sql<'_> {
    fn tools(&self) -> Result<Vec<Row>, String> {
        if self.columns("tools")?.is_empty() {
            return Err("the source has no table of tools".to_string());
        }
        self.rows("tools")
    }

    fn tables(&self) -> Result<Vec<Table>, String> {
        let names = self.query("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
        names
            .into_iter()
            .filter(|name| Holds::of(name) != Holds::TheStore)
            .map(|name| -> Result<Table, String> {
                let schema = self
                    .query(&format!(
                        "SELECT replace(replace(sql, char(13), ' '), char(10), ' ') \
                         FROM sqlite_master WHERE type = 'table' AND name = {}",
                        quoted(&name)
                    ))?
                    .into_iter()
                    .next();
                let rows = self.rows(&name)?;
                Ok(Table { name, schema, rows })
            })
            .collect()
    }

    fn chunk(&self, digest: &str, stored: &Stored, number: u64) -> Result<String, String> {
        let sql = format!(
            "SELECT hex(data) FROM chunks WHERE digest = {} AND seq = {number}",
            quoted(&stored.key(digest))
        );
        self.query(&sql)?
            .into_iter()
            .next()
            .filter(|hex| is_hex(hex))
            .ok_or_else(|| format!("chunk {number} of {digest} is missing"))
    }
}

impl ToolSink for Sql<'_> {
    fn prepare(&self) -> Result<(), String> {
        self.database.make_room()?;
        SCHEMA
            .iter()
            .try_for_each(|statement| self.query(statement).map(|_| ()))
    }

    fn listed(&self, tool: &Row) -> Result<Option<Row>, String> {
        self.add_columns("tools", tool)?;
        Ok(self.rows("tools")?.into_iter().find(|row| same_tool(row, tool)))
    }

    fn take(&self, from: &dyn ToolSource, digest: &str, stored: &Stored) -> Result<u64, String> {
        let key = stored.key(digest);
        let delete = format!("DELETE FROM chunks WHERE digest = {}", quoted(&key));
        let here = self.chunks_here(&key)?;
        // a copy that fails here stays as far as it came: it goes on where it was
        let fetched = self.fetch(from, digest, stored, &here)?;
        let Err(why) = self.check(digest, stored) else {
            return Ok(fetched);
        };
        self.query(&delete)?;
        if here.is_empty() {
            return Err(why);
        }
        // what was here may be a cut off copy, or a copy of the same bytes in another form:
        // once more from the start
        let all = self.fetch(from, digest, stored, &HashSet::new())?;
        self.check(digest, stored).map_err(|why| {
            let _ = self.query(&delete);
            why
        })?;
        Ok(all)
    }

    fn list(&self, tool: &Row) -> Result<(), String> {
        self.add_columns("tools", tool)?;
        self.put("tools", tool)
    }

    fn add_table(&self, table: &Table) -> Result<(), String> {
        self.make_table(table)
    }

    fn release(&self, digest: &str, stored: &Stored) -> Result<u64, String> {
        let from = format!(
            "FROM chunks WHERE digest = {} AND digest NOT IN ({})",
            quoted(&stored.key(digest)),
            self.asked_keys()?
        );
        let count = self.query(&format!("SELECT count(*) {from}"))?;
        let count: u64 = count.first().and_then(|n| n.parse().ok()).ok_or("the chunks of the store cannot be counted")?;
        if count > 0 {
            self.query(&format!("DELETE {from}"))?;
        }
        Ok(count)
    }
}

fn parse_index(text: &[u8]) -> Result<Value, String> {
    let index: Value =
        serde_json::from_slice(text).map_err(|e| format!("index.json cannot be read: {e}"))?;
    if index["format"] != 1 {
        return Err(format!("index.json has a format this AzCI does not know: the format is {}", index["format"]));
    }
    Ok(index)
}

fn tables_in(index: &Value) -> Vec<Table> {
    index["tables"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, table)| Table {
            name: name.clone(),
            schema: table["schema"].as_str().map(str::to_string),
            rows: objects(&table["rows"]),
        })
        .collect()
}

/// A tool store in a folder. The same layout serves a folder on disk, a folder of an
/// Azlin Drive, and a web store.
pub struct Shelf {
    folder: Folder,
    /// Where files from a drive are kept, and files for it are put together.
    scratch: PathBuf,
    /// `index.json`, once read.
    index: RefCell<Option<Value>>,
    /// Plain files: what is taken is decoded into its blob (the files a node runs from).
    /// Else the blob is the stored stream, as in a store.
    decoding: bool,
}

fn blob_name(digest: &str) -> Result<String, String> {
    Ok(format!("blobs/{}", checked(digest)?.replace(':', "-")))
}

fn objects(list: &Value) -> Vec<Row> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_object().cloned())
        .collect()
}

impl Shelf {
    pub fn new(folder: Folder, scratch: PathBuf) -> Shelf {
        Shelf { folder, scratch, index: RefCell::new(None), decoding: false }
    }

    /// The same folder, kept as plain files.
    pub fn plain(mut self) -> Shelf {
        self.decoding = true;
        self
    }

    /// Whether `file` is the blob of the digest, as this folder keeps it.
    fn holds(&self, file: &Path, encoding: Encoding, digest: &str) -> bool {
        let found = if self.decoding { sha384_of(file) } else { plain_digest(file, encoding) };
        found.is_ok_and(|found| found == digest)
    }

    /// Checks the stored stream in `part`. The file to keep: `part` itself, or for plain files
    /// of an encoded stream the decoded copy next to it (`part` is gone then).
    fn keep(&self, part: &Path, encoding: Encoding, digest: &str) -> Result<PathBuf, String> {
        if self.decoding && encoding != Encoding::Identity {
            let plain = part.with_extension("plain");
            let found = decode_file(part, encoding, &plain);
            let _ = fs::remove_file(part);
            let found = found.inspect_err(|_| {
                let _ = fs::remove_file(&plain);
            })?;
            if found != digest {
                let _ = fs::remove_file(&plain);
                return Err(WRONG_DIGEST.to_string());
            }
            return Ok(plain);
        }
        if plain_digest(part, encoding)? != digest {
            return Err(WRONG_DIGEST.to_string());
        }
        Ok(part.to_path_buf())
    }

    fn read_index(&self) -> Result<Option<Value>, String> {
        let Some(file) = self.folder.get("index.json", &self.scratch)? else {
            return Ok(None);
        };
        // as much as is read of a web store
        let text = crate::fsio::read_capped(&file, location::LARGEST_ANSWER as usize)?;
        parse_index(&text).map(Some)
    }

    /// The index; an error where there is none.
    fn index(&self) -> Result<Value, String> {
        let known = self.index.borrow().clone();
        if let Some(index) = known {
            return Ok(index);
        }
        let index = self
            .read_index()?
            .ok_or("there is no tool store in that folder (it has no index.json)")?;
        *self.index.borrow_mut() = Some(index.clone());
        Ok(index)
    }

    fn write_index(&self, index: Value) -> Result<(), String> {
        let file = self.scratch.join("index.new.json");
        fs::write(&file, format!("{index:#}\n")).map_err(|e| format!("{}: {e}", file.display()))?;
        self.folder.put("index.json", &file)?;
        *self.index.borrow_mut() = Some(index);
        Ok(())
    }
}

impl ToolSource for Shelf {
    fn tools(&self) -> Result<Vec<Row>, String> {
        Ok(objects(&self.index()?["tools"]))
    }

    fn tables(&self) -> Result<Vec<Table>, String> {
        Ok(tables_in(&self.index()?))
    }

    fn chunk(&self, digest: &str, stored: &Stored, number: u64) -> Result<String, String> {
        let name = blob_name(digest)?;
        let chunks = stored.chunks;
        let blob = self
            .folder
            .get_once(&name, &self.scratch)?
            .ok_or_else(|| format!("{name} is missing in the folder"))?;
        let failed = |e: std::io::Error| format!("{name}: {e}");
        let mut file = fs::File::open(blob).map_err(failed)?;
        // as many pieces of the file as the tool has chunks
        let piece = file.metadata().map_err(failed)?.len().div_ceil(chunks).max(1);
        if piece > LARGEST_CHUNK {
            return Err(format!("a chunk of {digest} is too large"));
        }
        file.seek(SeekFrom::Start(number.saturating_mul(piece)))
            .map_err(failed)?;
        let mut data = Vec::new();
        file.take(piece).read_to_end(&mut data).map_err(failed)?;
        Ok(hex(&data))
    }
}

impl ToolSink for Shelf {
    fn prepare(&self) -> Result<(), String> {
        fs::create_dir_all(&self.scratch)
            .map_err(|e| format!("{}: {e}", self.scratch.display()))?;
        let index = self
            .read_index()?
            .unwrap_or_else(|| json!({ "format": 1, "tools": [], "tables": {} }));
        self.write_index(index)
    }

    fn listed(&self, tool: &Row) -> Result<Option<Row>, String> {
        Ok(self.tools()?.into_iter().find(|row| same_tool(row, tool)))
    }

    fn take(&self, from: &dyn ToolSource, digest: &str, stored: &Stored) -> Result<u64, String> {
        let name = blob_name(digest)?;
        // a copy that was cut off may have left it there
        if let Some(there) = self.folder.get_once(&name, &self.scratch)? {
            if self.holds(&there, stored.encoding, digest) {
                return Ok(0);
            }
        }
        let part = self.scratch.join(format!("{}.part", name.replace('/', "-")));
        let failed = |e: std::io::Error| format!("{}: {e}", part.display());
        let mut file = fs::File::create(&part).map_err(failed)?;
        for number in 0..stored.chunks {
            file.write_all(&bytes(&from.chunk(digest, stored, number)?)?)
                .map_err(failed)?;
        }
        drop(file);
        let kept = self.keep(&part, stored.encoding, digest).inspect_err(|_| {
            let _ = fs::remove_file(&part);
        })?;
        self.folder.put(&name, &kept)?;
        let _ = fs::remove_file(&kept);
        Ok(stored.chunks)
    }

    fn list(&self, tool: &Row) -> Result<(), String> {
        let mut index = self.index()?;
        let tools = index["tools"]
            .as_array_mut()
            .ok_or("index.json has no list of tools")?;
        tools.retain(|old| !old.as_object().is_some_and(|old| same_tool(old, tool)));
        tools.push(Value::Object(tool.clone()));
        self.write_index(index)
    }

    fn add_table(&self, table: &Table) -> Result<(), String> {
        if table.rows.is_empty() {
            return Ok(());
        }
        let mut index = self.index()?;
        if !index["tables"].is_object() {
            index["tables"] = json!({});
        }
        let mine = &mut index["tables"][table.name.as_str()];
        if !mine["rows"].is_array() {
            *mine = json!({ "schema": table.schema, "rows": [] });
        }
        let rows = mine["rows"].as_array_mut().ok_or("index.json is damaged")?;
        for row in &table.rows {
            let row = Value::Object(row.clone());
            if !rows.contains(&row) {
                rows.push(row);
            }
        }
        self.write_index(index)
    }
}

/// A tool store behind a web address, such as the master: `index.json`, and each blob in
/// parts. It can only be read.
pub struct Web {
    url: String,
    /// `index.json`, once read.
    index: RefCell<Option<Value>>,
    /// The file that keeps `index.json` and its ETag between runs: the next run asks whether the index changed, and a store that says
    /// it did not sends no bytes.
    keep: Option<PathBuf>,
}

impl Web {
    fn index(&self) -> Result<Value, String> {
        let known = self.index.borrow().clone();
        if let Some(index) = known {
            return Ok(index);
        }
        let url = format!("{}/index.json", self.url);
        let bytes = match &self.keep {
            Some(keep) => location::fetch_kept(&url, keep)?,
            None => location::fetch(&url, None)?,
        };
        let index = parse_index(&bytes)?;
        *self.index.borrow_mut() = Some(index.clone());
        Ok(index)
    }

    fn read_only<T>(&self) -> Result<T, String> {
        Err("a web store can only be read (a libsql server is written libsql://HOST)".to_string())
    }
}

impl ToolSource for Web {
    fn tools(&self) -> Result<Vec<Row>, String> {
        Ok(objects(&self.index()?["tools"]))
    }

    fn tables(&self) -> Result<Vec<Table>, String> {
        Ok(tables_in(&self.index()?))
    }

    fn chunk(&self, digest: &str, stored: &Stored, number: u64) -> Result<String, String> {
        let url = format!("{}/{}", self.url, blob_name(digest)?);
        // the same pieces as a folder's, of the stored stream
        let piece = stored.size.div_ceil(stored.chunks);
        if piece > LARGEST_CHUNK {
            return Err(format!("a chunk of {digest} is too large"));
        }
        let mut at = number.saturating_mul(piece);
        let end = at.saturating_add(piece).min(stored.size);
        let mut data = Vec::new();
        while at < end {
            let last = at.saturating_add(location::LARGEST_PART).min(end) - 1;
            let part = location::fetch(&url, Some((at, last)))?;
            if part.len() as u64 != last - at + 1 {
                return Err(format!("the tool store ({}): a part arrived with the wrong length", blob_name(digest)?));
            }
            data.extend(part);
            at = last + 1;
        }
        Ok(hex(&data))
    }
}

impl ToolSink for Web {
    fn prepare(&self) -> Result<(), String> {
        self.read_only()
    }

    fn listed(&self, _: &Row) -> Result<Option<Row>, String> {
        self.read_only()
    }

    fn take(&self, _: &dyn ToolSource, _: &str, _: &Stored) -> Result<u64, String> {
        self.read_only()
    }

    fn list(&self, _: &Row) -> Result<(), String> {
        self.read_only()
    }

    fn add_table(&self, _: &Table) -> Result<(), String> {
        self.read_only()
    }
}

/// The store at a location. `scratch`: a folder for files on their way.
pub fn open<'a>(
    location: &'a Location,
    transport: &'a dyn Transport,
    scratch: PathBuf,
) -> Box<dyn ToolStore + 'a> {
    open_kept(location, transport, scratch, None)
}

/// The file beside the local cache in which a master behind a web address keeps its index and the ETag of it.
pub fn kept_index(cache: &Path) -> PathBuf {
    cache.with_file_name("master-index")
}

/// [`open`], and a store behind a web address keeps its index in the file `keep` between runs (see [`Web`]).
pub fn open_kept<'a>(
    location: &'a Location,
    transport: &'a dyn Transport,
    scratch: PathBuf,
    keep: Option<PathBuf>,
) -> Box<dyn ToolStore + 'a> {
    match location {
        Location::Database(database) => Box::new(Sql { database, transport }),
        Location::Folder(folder) => Box::new(Shelf::new(folder.clone(), scratch)),
        Location::Web(url) => Box::new(Web {
            url: url.clone(),
            index: RefCell::new(None),
            keep,
        }),
    }
}

/// The tools of a store.
pub fn tools_of(
    location: &Location,
    transport: &dyn Transport,
    scratch: PathBuf,
) -> Result<Vec<Tool>, String> {
    tools_of_kept(location, transport, scratch, None)
}

/// [`tools_of`], with the index of a store behind a web address kept in the file `keep` (see [`open_kept`]).
pub fn tools_of_kept(
    location: &Location,
    transport: &dyn Transport,
    scratch: PathBuf,
    keep: Option<PathBuf>,
) -> Result<Vec<Tool>, String> {
    match location {
        Location::Database(database) => {
            database.must_exist()?;
            tools::list(database, transport)
        }
        _ => Ok(open_kept(location, transport, scratch, keep)
            .tools()?
            .into_iter()
            .map(|row| tools::tool_of(&Value::Object(row)))
            .collect()),
    }
}

fn copy_tool(
    from: &dyn ToolStore,
    to: &dyn ToolStore,
    tool: &Row,
    say: &mut dyn FnMut(String),
) -> Result<(), String> {
    let label = format!(
        "{} {} ({})",
        field(tool, "name"),
        field(tool, "version"),
        field(tool, "target")
    );
    let digest = checked(field(tool, "digest")).map_err(|why| format!("{label}: {why}"))?;
    let stored = Stored::of(tool).map_err(|why| format!("{label}: {why}"))?;
    let there = to.listed(tool)?;
    // the same bytes in another form are not the same blob here
    let same = |row: &Row| field(row, "digest") == digest && Stored::of(row) == Ok(stored);
    if let Some(there) = there.filter(same) {
        // what the source says about the tool may be newer
        if tool.iter().any(|(column, value)| there.get(column) != Some(value)) {
            to.list(tool)?;
        }
        say(format!("have {label}"));
        return Ok(());
    }
    let fetched = to
        .take(from, digest, &stored)
        .map_err(|why| format!("{label}: {why}"))?;
    // listed last: a tool that is listed is complete
    to.list(tool)?;
    // and then the chunks of the same bytes in another form that nothing asks for any more (a tool that was repacked)
    let mut dropped = 0;
    for form in FORMS.iter().filter(|form| **form != stored.encoding) {
        dropped += to.release(digest, &Stored { encoding: *form, ..stored })?;
    }
    let chunks = stored.chunks;
    if fetched < chunks {
        let had = chunks - fetched;
        say(format!("copied {label}, {had} of {chunks} chunks were there already"));
    } else {
        say(format!("copied {label}"));
    }
    if dropped > 0 {
        say(format!("dropped {dropped} chunks of the old form of {label}"));
    }
    Ok(())
}

/// Copies what `to` lacks of the tools named, or of the whole store when none is named.
pub fn replicate(
    from: &dyn ToolStore,
    to: &dyn ToolStore,
    names: &[String],
    say: &mut dyn FnMut(String),
) -> Result<(), String> {
    replicate_rows(from, to, names, &|_| true, say)
}

/// [`replicate`] of the rows that `keep` takes. A tool named that the source has, but with no row that `keep` takes, is an error.
fn replicate_rows(
    from: &dyn ToolStore,
    to: &dyn ToolStore,
    names: &[String],
    keep: &dyn Fn(&Row) -> bool,
    say: &mut dyn FnMut(String),
) -> Result<(), String> {
    let all = from.tools()?;
    let has = |name: &str| all.iter().any(|tool| field(tool, "name") == name);
    if let Some(unknown) = names.iter().find(|name| !has(name)) {
        return Err(format!("the source has no tool {unknown:?}"));
    }
    if let Some(none) = names.iter().find(|name| !all.iter().any(|tool| field(tool, "name") == name.as_str() && keep(tool))) {
        let targets: Vec<&str> = all.iter().filter(|tool| field(tool, "name") == none.as_str()).map(|tool| field(tool, "target")).collect();
        return Err(format!("the source has no build of {none:?} for this machine: it has {}", targets.join(", ")));
    }
    to.prepare()?;
    let wanted = |tool: &Row| (names.is_empty() || names.iter().any(|n| n == field(tool, "name"))) && keep(tool);
    for tool in all.iter().filter(|tool| wanted(tool)) {
        copy_tool(from, to, tool, say)?;
    }
    // whoever asks for one tool gets that one: an artifact is for one machine and one Wasmer, and the other tables speak of all tools
    for table in from.tables()?.into_iter().filter(|_| names.is_empty()) {
        match Holds::of(&table.name) {
            // the index of a folder or of a web address can name one all the same: its rows would exchange tools here whose bytes nobody checked
            Holds::TheStore => say(format!("left out the table {:?} of the source: only the tools themselves are copied into it", table.name)),
            Holds::Artifacts => {
                let table = Table { name: ARTIFACTS.to_string(), ..table };
                let before = artifact_rows(to)?;
                copy_artifacts(from, to, &table, say)?;
                to.add_table(&table)?;
                release_artifacts(to, &before, say)?;
            }
            Holds::More => to.add_table(&table)?,
        }
    }
    Ok(())
}

/// The table of the precompiled modules, as upload.py makes it.
const ARTIFACTS: &str = "artifacts";

/// Drops the chunks of the artifacts that were listed before and that no row asks for now (a module that was compiled
/// again has another blob, and one that was repacked another form).
fn release_artifacts(store: &dyn ToolStore, before: &[Row], say: &mut dyn FnMut(String)) -> Result<(), String> {
    let mut dropped = 0;
    for row in before {
        if let (Ok(digest), Ok(stored)) = (checked(field(row, "digest")), Stored::of(row)) {
            dropped += store.release(digest, &stored)?;
        }
    }
    if dropped > 0 {
        say(format!("dropped {dropped} chunks of artifacts that were replaced"));
    }
    Ok(())
}

/// The blobs of the artifacts that a table lists. The table is added after them: an artifact
/// that is listed is complete.
fn copy_artifacts(
    from: &dyn ToolStore,
    to: &dyn ToolStore,
    table: &Table,
    say: &mut dyn FnMut(String),
) -> Result<(), String> {
    let there = artifact_rows(to)?;
    for row in &table.rows {
        let module: String = field(row, "module").chars().skip(7).take(12).collect();
        let label = format!("artifact {module} {} ({})", field(row, "compiler"), field(row, "target"));
        let digest = checked(field(row, "digest")).map_err(|why| format!("{label}: {why}"))?;
        let stored = Stored::of(row).map_err(|why| format!("{label}: {why}"))?;
        let same = |old: &Row| field(old, "digest") == digest && Stored::of(old) == Ok(stored);
        if there.iter().any(same) {
            say(format!("have {label}"));
            continue;
        }
        to.take(from, digest, &stored).map_err(|why| format!("{label}: {why}"))?;
        say(format!("copied {label}"));
    }
    Ok(())
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The local cache, `tools.sqlite.db` in the node folder.
pub fn cache_file() -> Result<PathBuf, String> {
    cache_file_in(&|name| std::env::var(name).ok())
}

pub fn cache_file_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    Ok(crate::nodehome::node_dir_in(get)?.join("tools.sqlite.db"))
}

/// The master: the one named, else [`MASTER`]. A token goes only to one that was named.
fn master_at(named: Option<String>, token: Option<String>) -> Location {
    match named {
        Some(at) => Location::parse(&at, token),
        None => Location::Web(MASTER.to_string()),
    }
}

fn master() -> Location {
    master_at(variable("AZCI_MASTER_URL"), variable("AZCI_MASTER_TOKEN"))
}

fn in_cache(file: PathBuf) -> Location {
    Location::Database(Database::File(file))
}

/// What `--from` and `--to` name: `local`, `master`, or a location.
fn place(name: &str, token_variable: &str) -> Result<Location, String> {
    match name {
        "local" => Ok(in_cache(cache_file()?)),
        "master" => Ok(master()),
        _ => Ok(Location::parse(name, variable(token_variable))),
    }
}

/// Where a run takes its tools from.
pub struct Setup {
    /// The user's own store. It is then the only one asked.
    pub own: Option<Location>,
    pub cache: PathBuf,
    pub master: Option<Location>,
    /// A folder of this process for files on their way.
    pub scratch: PathBuf,
}

impl Setup {
    /// The own store is `AZCI_TOOLS` (any location), or the database of `AZCI_SQLITE` or
    /// `AZCI_TURSO_URL`.
    pub fn from_env() -> Result<Setup, String> {
        let own = match variable(OWN_TOOLS) {
            Some(at) => Some(Location::parse(&at, variable("AZCI_TOOLS_TOKEN"))),
            None => Database::own()?.map(Location::Database),
        };
        let cache = cache_file()?;
        let scratch = cache
            .with_file_name("scratch")
            .join(std::process::id().to_string());
        Ok(Setup { own, cache, master: Some(master()), scratch })
    }
}

/// The variable that names a tool store of the user's own, wherever it is.
static OWN_TOOLS: &str = "AZCI_TOOLS";

/// What a run says first when its tools come from a store of the user's own: a variable that somebody has set long ago would otherwise switch the
/// signed list off without a word.
pub fn own_store_line() -> Option<String> {
    own_store_line_in(&variable)
}

fn own_store_line_in(get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    [OWN_TOOLS, crate::tools::OWN_FILE, crate::tools::OWN_SERVER].into_iter().find_map(|name| {
        let at = get(name).filter(|at| !at.is_empty())?;
        // An address can carry a token, as `https://name:token@host` or behind a question mark, and this line stands in the log of the run. So
        // only the path of a folder or a file is printed.
        let store = if at.contains("://") { format!("your own tool store ({name})") } else { format!("your own tool store {at} ({name})") };
        Some(format!("every tool comes from {store}, and no signed list judges it"))
    })
}

/// The judge of the rows of a run: a store of the user's own is the user's choice and passes whole; the master and the cache that
/// holds its rows are judged by the signed list that this node keeps (`list_days`: how long the modules of a list are used).
pub fn guard_of(setup: &Setup, list_days: u64) -> Guard {
    guard_by(setup, tools_list::Rules::with_days(list_days))
}

/// [`guard_of`] with the rules of the `[tools]` settings of the node.
pub fn guard_by(setup: &Setup, rules: tools_list::Rules) -> Guard {
    if setup.own.is_some() {
        Guard::off()
    } else {
        Guard::of_node_by(&setup.cache, rules)
    }
}

/// Asks the master for a newer signed list when the last look is longer ago than [`tools_list::POLL_S`]. A list that is refused is said.
pub fn refresh_list(setup: &Setup, say: &mut dyn FnMut(String)) {
    if setup.own.is_some() {
        return;
    }
    let Some(Location::Web(base)) = &setup.master else { return };
    let Ok(release) = crate::cache_trust::release_key() else { return };
    if let Some(line) = tools_list::refresh(&setup.cache, base, &|url| location::fetch(url, None), &release, crate::clock::now_s()) {
        say(line);
    }
}

/// The tools of a store that the signed list `guard` refuses, each with the reason: a tool of which every build for a guest is refused.
pub fn refused_tools(location: &Location, transport: &dyn Transport, scratch: PathBuf, keep: Option<PathBuf>, guard: &Guard) -> Result<Vec<(String, String)>, String> {
    let rows = open_kept(location, transport, scratch, keep).tools()?;
    let mut verdicts: std::collections::BTreeMap<String, Option<String>> = std::collections::BTreeMap::new();
    for row in rows.iter().filter(|row| fits(field(row, "target"), None)) {
        let refusal = guard.refusal(row);
        verdicts.entry(field(row, "name").to_string()).and_modify(|seen| *seen = seen.take().and(refusal.clone())).or_insert(refusal);
    }
    Ok(verdicts.into_iter().filter_map(|(name, why)| why.map(|why| (name, why))).collect())
}

/// The target of the programs that run in a guest: every tool of a store has a build for it, and a row with no target counts as one.
/// `wasm32-wasix-e64` is a program that was proven with the engine of 64 patches (`7.6.0-p64`) and is not for an older one. An azci from
/// before does not know such a target and goes on with the builds that it has for its engine.
const GUEST: &str = "wasm32-wasix";

/// The engine that a guest program needs, as the number of its patches: 0 for one that runs in every engine. `None`: no program of a guest.
fn engine_need(target: &str) -> Option<u32> {
    let rest = target.strip_prefix(GUEST)?;
    if rest.is_empty() {
        return Some(0);
    }
    rest.strip_prefix("-e")?.parse().ok()
}

/// Whether a build for `target` is for this machine, whose own target is `own` and whose engine has `engine` patches: a program of the
/// guest, or a native program of the system and the CPU of the machine. A build for another target is for another machine and is never
/// taken.
fn fits_engine(target: &str, own: Option<&str>, engine: u32) -> bool {
    target.is_empty() || own == Some(target) || engine_need(target).is_some_and(|need| need <= engine)
}

/// [`fits_engine`] with the engine of this machine.
fn fits(target: &str, own: Option<&str>) -> bool {
    fits_engine(target, own, crate::runtime::engine_patches())
}

/// The target of this machine as the store names it. `None`: a system that has no pinned target (`runtime::target`).
fn own_target() -> Option<&'static str> {
    crate::runtime::target(std::env::consts::OS, std::env::consts::ARCH)
}

/// What is said when a store has a tool, but no build of it for this machine.
fn no_build(name: &str, store: &str, own: Option<&str>, has: &[&str]) -> String {
    // the oldest engine that one of its guest programs runs in: a newer azci brings it
    if let Some(need) = has.iter().filter_map(|target| engine_need(target)).min() {
        return format!("{name} of {store} needs a newer engine ({}-p{need}) than the one of this AzCI: update AzCI", crate::runtime::WASMER_VERSION);
    }
    format!("{name} has no build for this machine ({}) in {store}: it has {}", own.unwrap_or("no pinned target"), has.join(", "))
}

/// The builds of the tools named that fit the machine with the target `own`.
fn pick(tools: Vec<Tool>, names: &[String], store: &str, own: Option<&str>) -> Result<Vec<Tool>, String> {
    for name in names {
        if !tools.iter().any(|t| t.name == *name) {
            return Err(format!("{name} is not in {store}"));
        }
        if !tools.iter().any(|t| t.name == *name && fits(&t.target, own)) {
            let has: Vec<&str> = tools.iter().filter(|t| t.name == *name).map(|t| t.target.as_str()).collect();
            return Err(no_build(name, store, own, &has));
        }
    }
    Ok(tools.into_iter().filter(|t| names.contains(&t.name) && fits(&t.target, own)).collect())
}

/// Makes sure the tools are at hand. With a store of the user's own: that one and no
/// other. Without: the local cache, and a tool that is not in it yet is copied there from
/// the master first. A tool that is in the cache never needs the master again. Of a tool
/// with builds for several targets only the builds for this machine count: the guest's, and
/// the native one of its system and CPU.
pub fn ensure(
    setup: &Setup,
    transport: &dyn Transport,
    names: &[String],
    say: &mut dyn FnMut(String),
) -> Result<Vec<Tool>, String> {
    ensure_with(setup, transport, names, &Guard::off(), say)
}

/// The rows of the master that a name has for this machine: at least one has to be named by the signed list (`guard`), else the
/// reason of the first refusal is the error. A row is copied when a line of the list names it.
fn judge_rows(from: &dyn ToolSource, names: &[String], here: Option<&str>, guard: &Guard) -> Result<(), String> {
    let rows = from.tools()?;
    for name in names {
        let mut first = None;
        let mut allowed = false;
        for row in rows.iter().filter(|row| field(row, "name") == name && fits(field(row, "target"), here)) {
            match guard.tool(row) {
                Ok(()) => allowed = true,
                Err(why) => {
                    first.get_or_insert(why);
                }
            }
        }
        if let (false, Some(why)) = (allowed, first) {
            // the list may name a build that needs a newer engine than this one: then a newer azci is what helps
            let newer: Vec<&str> = rows
                .iter()
                .filter(|row| field(row, "name") == name && engine_need(field(row, "target")).is_some() && guard.tool(row).is_ok())
                .map(|row| field(row, "target"))
                .collect();
            return Err(if newer.is_empty() { why } else { no_build(name, "the tool store", here, &newer) });
        }
        let has: Vec<&str> = rows.iter().filter(|row| field(row, "name") == name).map(|row| field(row, "target")).collect();
        if !has.iter().any(|target| fits(target, here)) && has.iter().any(|target| engine_need(target).is_some()) {
            return Err(no_build(name, "the tool store", here, &has));
        }
    }
    Ok(())
}

/// [`ensure`], with the tools of the master judged by the signed list `guard`.
pub fn ensure_with(
    setup: &Setup,
    transport: &dyn Transport,
    names: &[String],
    guard: &Guard,
    say: &mut dyn FnMut(String),
) -> Result<Vec<Tool>, String> {
    let scratch = |part: &str| setup.scratch.join(part);
    let here = own_target();
    if let Some(own) = &setup.own {
        return pick(tools_of(own, transport, scratch("own"))?, names, "your tool store", here);
    }
    let cache = in_cache(setup.cache.clone());
    let cached = if setup.cache.is_file() { open(&cache, transport, scratch("own")).tools()? } else { Vec::new() };
    let of = |row: &Row, name: &str| field(row, "name") == name && fits(field(row, "target"), here);
    // a build that has left the signed list is as good as none: the master has the one that took its place
    let missing: Vec<String> =
        names.iter().filter(|name| !cached.iter().any(|row| of(row, name) && guard.tool(row).is_ok())).cloned().collect();
    if !missing.is_empty() {
        let refused = || cached.iter().filter(|row| missing.iter().any(|name| of(row, name))).find_map(|row| guard.tool(row).err());
        let master = setup
            .master
            .as_ref()
            .ok_or_else(|| refused().unwrap_or_else(|| format!("{} is not in the local cache", missing.join(", "))))?;
        let from = open_kept(master, transport, scratch("from"), Some(kept_index(&setup.cache)));
        // a machine without a network hears first what is wrong with the build that it has
        from.tools().map_err(|why| refused().map_or_else(|| why.clone(), |refusal| format!("{refusal}. The tool store has another build, and it did not answer: {why}")))?;
        let to = open(&cache, transport, scratch("to"));
        judge_rows(from.as_ref(), &missing, here, guard)?;
        replicate_rows(from.as_ref(), to.as_ref(), &missing, &|row| fits(field(row, "target"), here) && guard.tool(row).is_ok(), say)?;
    }
    let mut tools = pick(tools_of(&cache, transport, scratch("own"))?, names, "the local cache", here)?;
    let rows = open(&cache, transport, scratch("own")).tools()?;
    let row_of = |tool: &Tool| rows.iter().find(|row| (field(row, "name"), field(row, "version"), field(row, "target")) == (&tool.name, &tool.version, &tool.target));
    tools.retain(|tool| row_of(tool).is_none_or(|row| guard.tool(row).is_ok()));
    Ok(tools)
}

/// A tool whose file was put into a folder.
pub struct Brought {
    pub tool: Tool,
    pub digest: String,
    /// The name of the file in the store: `*.webc` is a package, `*.wasm` a program.
    pub file: String,
}

/// Version numbers compare as numbers.
pub(crate) fn order(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// What [`bring_with`] compares: the engine that a build needs, then its version. A build that needs a newer engine takes the place of the one
/// from before, also when the package from before counts further: our make is 4.4.1 as its publisher counts, the one of the registry of Wasmer
/// called itself 4.4.2.
fn newest(row: &Row) -> (u32, Vec<u64>) {
    (engine_need(field(row, "target")).unwrap_or(0), order(field(row, "version")))
}

/// The file of a tool as `<folder>/blobs/sha384-<hex>`, with its digest checked.
fn lay_out(from: &dyn ToolSource, row: &Row, shelf: &Shelf) -> Result<Brought, String> {
    let name = field(row, "name");
    let digest = checked(field(row, "digest")).map_err(|why| format!("{name}: {why}"))?;
    let stored = Stored::of(row).map_err(|why| format!("{name}: {why}"))?;
    shelf.take(from, digest, &stored)?;
    Ok(Brought {
        tool: tools::tool_of(&Value::Object(row.clone())),
        digest: digest.to_string(),
        file: field(row, "file").to_string(),
    })
}

fn shelf_in(setup: &Setup, folder: &Path) -> Result<Shelf, String> {
    // a node runs from plain files
    let shelf = Shelf::new(Folder::Disk(folder.to_path_buf()), setup.scratch.join("bring")).plain();
    shelf.prepare()?;
    Ok(shelf)
}

/// [`ensure`], and then the file of each tool in `folder`. Of several builds that fit this machine the [`newest`] is taken. The tools are judged by the signed list `guard`: a row is taken when a line of the list names it, and the variables of
/// a tool are the ones its line of the list names.
pub fn bring_with(
    setup: &Setup,
    transport: &dyn Transport,
    names: &[String],
    folder: &Path,
    guard: &Guard,
    say: &mut dyn FnMut(String),
) -> Result<Vec<Brought>, String> {
    ensure_with(setup, transport, names, guard, say)?;
    let cache = in_cache(setup.cache.clone());
    let from = open(
        setup.own.as_ref().unwrap_or(&cache),
        transport,
        setup.scratch.join("own"),
    );
    let rows = from.tools()?;
    let shelf = shelf_in(setup, folder)?;
    let here = own_target();
    let mut brought = Vec::new();
    for name in names {
        let fitting = || rows.iter().filter(|row| field(row, "name") == name && fits(field(row, "target"), here));
        let Some(row) = fitting().filter(|row| guard.tool(row).is_ok()).max_by_key(|row| newest(row)) else {
            let why = fitting().find_map(|row| guard.tool(row).err());
            return Err(why.unwrap_or_else(|| format!("{name} is not in the tool store")));
        };
        let mut one = lay_out(from.as_ref(), row, &shelf)?;
        if let Some(variables) = guard.variables(row) {
            one.tool.variables = variables;
        } else if guard.holds_back_row_variables() {
            one.tool.variables.clear();
        }
        brought.push(one);
    }
    Ok(brought)
}

/// Like [`bring_with`], for exactly one build: this name and version, for this target. `None`
/// when the store has no such build. Only that build is copied from the master into the
/// cache, not the builds for other targets.
pub fn bring_build(
    setup: &Setup,
    transport: &dyn Transport,
    build: (&str, &str, &str),
    folder: &Path,
    say: &mut dyn FnMut(String),
) -> Result<Option<Brought>, String> {
    bring_build_with(setup, transport, build, folder, &Guard::off(), say)
}

/// [`bring_build`], with the row judged by the signed list `guard` before it is copied.
pub fn bring_build_with(
    setup: &Setup,
    transport: &dyn Transport,
    (name, version, target): (&str, &str, &str),
    folder: &Path,
    guard: &Guard,
    say: &mut dyn FnMut(String),
) -> Result<Option<Brought>, String> {
    let wanted = |row: &Row| {
        field(row, "name") == name
            && field(row, "version") == version
            && field(row, "target") == target
    };
    let cache = in_cache(setup.cache.clone());
    if setup.own.is_none() {
        let cached = setup.cache.is_file()
            && open(&cache, transport, setup.scratch.join("own"))
                .tools()?
                .iter()
                .any(wanted);
        if !cached {
            let Some(master) = &setup.master else {
                return Ok(None);
            };
            let from = open_kept(master, transport, setup.scratch.join("from"), Some(kept_index(&setup.cache)));
            let Some(row) = from.tools()?.into_iter().find(|row| wanted(row)) else {
                return Ok(None);
            };
            guard.tool(&row)?;
            let to = open(&cache, transport, setup.scratch.join("to"));
            to.prepare()?;
            copy_tool(from.as_ref(), to.as_ref(), &row, say)?;
        }
    }
    let from = open(
        setup.own.as_ref().unwrap_or(&cache),
        transport,
        setup.scratch.join("own"),
    );
    let Some(row) = from.tools()?.into_iter().find(|row| wanted(row)) else {
        return Ok(None);
    };
    guard.tool(&row)?;
    let mut one = lay_out(from.as_ref(), &row, &shelf_in(setup, folder)?)?;
    if let Some(variables) = guard.variables(&row) {
        one.tool.variables = variables;
    } else if guard.holds_back_row_variables() {
        one.tool.variables.clear();
    }
    Ok(Some(one))
}

/// A compiled module that was put into a folder.
pub struct Found {
    /// The baseline of the CPU it was compiled for.
    pub cpu: String,
    /// `<folder>/blobs/sha384-<hex>`, the plain bytes.
    pub file: PathBuf,
}

/// The rows of the table `artifacts` of a store.
pub(crate) fn artifact_rows(store: &dyn ToolStore) -> Result<Vec<Row>, String> {
    Ok(store
        .tables()?
        .into_iter()
        .filter(|table| table.name == ARTIFACTS)
        .flat_map(|table| table.rows)
        .collect())
}

/// The compiled module for what is `want` and for `machine`, its plain bytes in
/// `<folder>/blobs/`. `None` when the store has none for this machine: the module is then
/// compiled here. A row of another target, or of a CPU this machine does not have, is never
/// taken. With no store of the user's own, the master is asked, and only the artifact that is
/// taken is copied into the cache.
pub fn bring_artifact(
    setup: &Setup,
    transport: &dyn Transport,
    want: &Want,
    machine: &Machine,
    folder: &Path,
    say: &mut dyn FnMut(String),
) -> Result<Option<Found>, String> {
    bring_artifact_with(setup, transport, want, machine, folder, &Guard::off(), say)
}

/// The row of the best module for this machine among those that the signed list `guard` names. `Err`: the store has a row for this
/// machine, and the list refuses every one of them (the reason is of the best row).
fn pick_artifact(rows: &[Row], want: &Want, machine: &Machine, guard: &Guard) -> Result<Option<Row>, String> {
    let allowed: Vec<Row> = rows.iter().filter(|row| guard.module(row).is_ok()).cloned().collect();
    if let Some(row) = artifact::choose(&allowed, want, machine) {
        return Ok(Some(row.clone()));
    }
    match artifact::choose(rows, want, machine) {
        Some(row) => Err(guard.module(row).err().unwrap_or_default()),
        None => Ok(None),
    }
}

/// [`bring_artifact`], with the rows judged by the signed list `guard`: a module is copied when a line of the list names it.
pub fn bring_artifact_with(
    setup: &Setup,
    transport: &dyn Transport,
    want: &Want,
    machine: &Machine,
    folder: &Path,
    guard: &Guard,
    say: &mut dyn FnMut(String),
) -> Result<Option<Found>, String> {
    let chosen = |rows: &[Row]| pick_artifact(rows, want, machine, guard);
    let cache = in_cache(setup.cache.clone());
    if setup.own.is_none() {
        let cached = setup.cache.is_file() && {
            let store = open(&cache, transport, setup.scratch.join("own"));
            matches!(chosen(&artifact_rows(store.as_ref())?), Ok(Some(_)))
        };
        if !cached {
            let Some(master) = &setup.master else {
                return Ok(None);
            };
            let from = open_kept(master, transport, setup.scratch.join("from"), Some(kept_index(&setup.cache)));
            let Some(row) = chosen(&artifact_rows(from.as_ref())?)? else {
                return Ok(None);
            };
            let schema = from
                .tables()?
                .into_iter()
                .find(|table| table.name == ARTIFACTS)
                .and_then(|table| table.schema);
            let one = Table { name: ARTIFACTS.to_string(), schema, rows: vec![row] };
            let to = open(&cache, transport, setup.scratch.join("to"));
            to.prepare()?;
            copy_artifacts(from.as_ref(), to.as_ref(), &one, say)?;
            to.add_table(&one)?;
        }
    }
    let from = open(
        setup.own.as_ref().unwrap_or(&cache),
        transport,
        setup.scratch.join("own"),
    );
    let Some(row) = chosen(&artifact_rows(from.as_ref())?)? else {
        return Ok(None);
    };
    let digest = checked(field(&row, "digest")).map_err(|why| format!("artifact: {why}"))?;
    let stored = Stored::of(&row).map_err(|why| format!("artifact: {why}"))?;
    let shelf = shelf_in(setup, folder)?;
    shelf.take(from.as_ref(), digest, &stored)?;
    Ok(Some(Found {
        cpu: field(&row, "cpu").to_string(),
        file: folder.join(blob_name(digest)?),
    }))
}

const LIST_USAGE: &str = "usage: azci tool list-text --serial N --out FILE [--issued SECONDS] [--from S] [--withdrawn FILE]";
/// The largest record of withdrawn tools.
const MOST_WITHDRAWN_BYTES: u64 = 1 << 20;

/// Takes the withdrawn tools of the record `text` out of the list and writes a line with the reason for each.
fn withdraw(list: &mut tools_list::List, text: &str) -> Result<usize, String> {
    let record: Value = serde_json::from_str(text).map_err(|e| format!("the record of withdrawn tools: {e}"))?;
    let entries = record["withdrawn"].as_array().ok_or("the record of withdrawn tools has no list `withdrawn`")?;
    for entry in entries {
        let word = |key: &str| entry[key].as_str().filter(|w| !w.is_empty()).ok_or_else(|| format!("a withdrawn tool has no {key}"));
        let (name, version, target, digest) = (word("name")?, word("version")?, word("target")?, word("digest")?);
        let reason: String = word("reason")?.split_whitespace().collect::<Vec<_>>().join("-");
        list.tools.retain(|line| line.digest != digest);
        list.tools.push(tools_list::ToolLine {
            name: name.to_string(),
            version: version.to_string(),
            target: format!("{}{target}/{reason}", tools_list::WITHDRAWN),
            digest: digest.to_string(),
            variables: Vec::new(),
        });
    }
    list.tools.sort();
    Ok(entries.len())
}

/// `azci tool list-text ...`: the text of the signed list of what a store holds (see `tools_list`), written to a file. The counts and the
/// digest of the text are printed; signing it with the release key is a step of its own.
pub fn list_text_command(args: &[String]) -> Result<(), String> {
    let (mut serial, mut issued, mut from, mut out, mut withdrawn) = (None, None, None, None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().cloned().ok_or(LIST_USAGE);
        match arg.as_str() {
            "--serial" => serial = Some(value()?),
            "--issued" => issued = Some(value()?),
            "--from" => from = Some(value()?),
            "--out" => out = Some(value()?),
            "--withdrawn" => withdrawn = Some(value()?),
            _ => return Err(LIST_USAGE.to_string()),
        }
    }
    let number = |text: Option<String>, flag: &str| -> Result<Option<u64>, String> {
        text.map(|t| t.parse::<u64>().map_err(|_| format!("{flag} is a whole number, not {t:?}"))).transpose()
    };
    let serial = number(serial, "--serial")?.ok_or(LIST_USAGE)?;
    let issued = number(issued, "--issued")?.unwrap_or_else(crate::clock::now_s);
    let out = out.ok_or(LIST_USAGE)?;
    let source = place(from.as_deref().unwrap_or("master"), "AZCI_FROM_TOKEN")?;
    let setup = Setup::from_env()?;
    let store = open(&source, &Bundled, setup.scratch.join("from"));
    let rows = store.tools()?;
    let released = release_files::signed_by_their_release(store.as_ref(), &rows, &crate::cache_trust::release_key()?)?;
    for (name, version, target) in &released.files {
        crate::say(&format!("signed by the manifest of its release, so it gets no line: {name} {version} ({target})"));
    }
    for (name, version, target) in &released.without_manifest {
        crate::say(&format!("{name} {version} has no manifest and is listed as a tool ({target})"));
    }
    let mut list = tools_list::build(&rows, &artifact_rows(store.as_ref())?, &released.files, serial, issued)?;
    if let Some(file) = withdrawn {
        let gone = withdraw(&mut list, &crate::fsio::read_text_capped(Path::new(&file), MOST_WITHDRAWN_BYTES)?)?;
        crate::say(&format!("withdrawn: {gone} tools, each with its reason"));
    }
    let text = list.text()?;
    crate::step_place::write_to(Path::new(&out), &text)?;
    let digest = sha384(|input| input.write_all(text.as_bytes()).map_err(|e| e.to_string()))?;
    crate::say(&format!("the list: serial {serial}, issued {issued}, {} tool lines, {} module lines, {} bytes", list.tools.len(), list.modules.len(), text.len()));
    crate::say(&format!("the digest of the text: {digest}"));
    crate::say(&format!("written to {out}: the release key signs this file, and the text and the signature go to the store"));
    Ok(())
}

const ARTIFACT_USAGE: &str = "usage: azci tool artifact --module <sha384:hex> --engine <E> --compiler <C> --settings <S> \
[--patch-set <P>] --to <folder>";

/// `azci tool artifact ...`: the compiled module for this machine, as a file in a folder. The
/// store is the one of every other command (`AZCI_TOOLS`, else the cache and the master).
/// Nothing is printed of where the store is.
pub fn artifact_command(args: &[String]) -> Result<(), String> {
    let (mut module, mut engine, mut compiler) = (None, None, None);
    let (mut settings, mut patch_set, mut to) = (None, String::new(), None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().cloned().ok_or(ARTIFACT_USAGE);
        match arg.as_str() {
            "--module" => module = Some(value()?),
            "--engine" => engine = Some(value()?),
            "--compiler" => compiler = Some(value()?),
            "--settings" => settings = Some(value()?),
            "--patch-set" => patch_set = value()?,
            "--to" => to = Some(PathBuf::from(value()?)),
            _ => return Err(ARTIFACT_USAGE.to_string()),
        }
    }
    let (Some(module), Some(engine), Some(compiler), Some(settings), Some(to)) =
        (module, engine, compiler, settings, to)
    else {
        return Err(ARTIFACT_USAGE.to_string());
    };
    let machine = Machine::here().ok_or("this system has no artifacts: no pinned target")?;
    let want = Want {
        module: &module,
        engine: &engine,
        patch_set: &patch_set,
        compiler: Compiler::Exactly(&compiler),
        settings: &settings,
    };
    let setup = Setup::from_env()?;
    let found = bring_artifact(&setup, &Bundled, &want, &machine, &to, &mut |line| crate::say(&line))?
        .ok_or_else(|| {
            let baselines = if machine.baselines.is_empty() {
                "this CPU has no baseline of the artifacts".to_string()
            } else {
                machine.baselines.join(", ")
            };
            format!("the tool store has no artifact of this module for {} ({baselines})", machine.target)
        })?;
    crate::say(&format!(
        "artifact {} {} ({}, {}): {}",
        module.chars().skip(7).take(12).collect::<String>(),
        compiler,
        machine.target,
        found.cpu,
        found.file.display()
    ));
    Ok(())
}

/// `azci tool replicate [--from <store>] --to <store> [name...]`
pub fn command(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci tool replicate --to S [--from S] [NAME] (`azci tool --help` lists the stores)";
    let (mut from, mut to, mut names) = (None, None, Vec::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--from" => from = Some(args.next().ok_or(USAGE)?),
            "--to" => to = Some(args.next().ok_or(USAGE)?),
            flag if flag.starts_with('-') => return Err(USAGE.to_string()),
            _ => names.push(arg.clone()),
        }
    }
    let to = to.ok_or(USAGE)?;
    let source = place(from.map_or("master", String::as_str), "AZCI_FROM_TOKEN")?;
    let target = place(to, "AZCI_TO_TOKEN")?;
    if source.same_as(&target) {
        return Err("--from and --to are the same store".to_string());
    }
    if let Location::Database(database) = &source {
        database.must_exist()?;
    }
    let setup = Setup::from_env()?;
    let scratch = setup.scratch;
    let keep = matches!(source, Location::Web(_)).then(|| kept_index(&setup.cache));
    let reading = open_kept(&source, &Bundled, scratch.join("from"), keep);
    let writing = open(&target, &Bundled, scratch.join("to"));
    replicate(reading.as_ref(), writing.as_ref(), &names, &mut |line| crate::say(&line))?;
    if to == "local" {
        crate::say("it is in your local cache");
    } else if target.names_an_address() {
        // an address is not written into a log
        crate::say("the copy is yours: with AZCI_TOOLS set to the place you gave as --to AzCI uses it and no other store");
    } else {
        crate::say(&format!(
            "the copy is yours: with AZCI_TOOLS={} AzCI uses it and no other store",
            target.name()
        ));
    }
    Ok(())
}

/// `azci tool fetch <name>...`: what a run does for the tools it needs.
pub fn fetch(names: &[String]) -> Result<(), String> {
    if names.is_empty() {
        return Err("usage: azci tool fetch <name>...".to_string());
    }
    let (setup, say) = (Setup::from_env()?, &mut |line: String| crate::say(&line));
    refresh_list(&setup, say);
    let guard = guard_by(&setup, tools_list::Rules::of(&crate::mesh::settings::load(&crate::job::Store::open_default()?)));
    let tools = ensure_with(&setup, &Bundled, names, &guard, say)?;
    for line in tools::table(&tools) {
        crate::say(&line);
    }
    Ok(())
}

#[cfg(test)]
#[path = "replicate_test.rs"]
mod tests;
