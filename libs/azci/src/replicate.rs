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
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azlin_secrets::{Programs, Transport};
use serde_json::{json, Map, Value};

use crate::{
    location::{self, Folder, Location},
    tools::{self, Database, Tool},
};

/// The master tool store. It asks for no token. `AZCI_MASTER_URL` names another.
const MASTER: &str = "https://tools.azlin.io/v1";
/// A chunk of a web store larger than this is refused.
const LARGEST_CHUNK: u64 = 8 << 20;
/// A tool of more chunks (of 512 KB) than this is refused.
const MOST_CHUNKS: u64 = 8192;
const WRONG_DIGEST: &str = "what arrived does not have its digest, so it was not added";

/// The tables every tool store has, as libs/azci-tools/upload.py makes them.
static SCHEMA: [&str; 2] = [
    "CREATE TABLE IF NOT EXISTS tools (\
     name TEXT NOT NULL, version TEXT NOT NULL, target TEXT NOT NULL DEFAULT 'wasm32-wasix', \
     digest TEXT NOT NULL, size INTEGER NOT NULL, chunks INTEGER NOT NULL, file TEXT NOT NULL, \
     source TEXT NOT NULL, smoke TEXT NOT NULL, uploaded_at TEXT DEFAULT (datetime('now')), \
     PRIMARY KEY (name, version, target))",
    "CREATE TABLE IF NOT EXISTS chunks (\
     digest TEXT NOT NULL, seq INTEGER NOT NULL, data BLOB NOT NULL, \
     PRIMARY KEY (digest, seq))",
];

/// A row of a table: every column with its value.
pub type Row = Map<String, Value>;

/// A table besides `tools` and `chunks`: what else a store says about its tools, for
/// example which engines run them.
pub struct Table {
    pub name: String,
    /// The statement that made it, if the source has one.
    pub schema: Option<String>,
    pub rows: Vec<Row>,
}

/// Where tools come from.
pub trait ToolSource {
    /// Every tool, with all the columns the source has.
    fn tools(&self) -> Result<Vec<Row>, String>;
    fn tables(&self) -> Result<Vec<Table>, String>;
    /// Chunk `number` of the blob with this digest, in hex.
    fn chunk(&self, digest: &str, number: u64) -> Result<String, String>;
}

/// Where tools can be copied to.
pub trait ToolSink {
    /// Makes the store ready to be written.
    fn prepare(&self) -> Result<(), String>;
    /// What it says about the tool with this name, version and target, if it has it.
    fn listed(&self, tool: &Row) -> Result<Option<Row>, String>;
    /// Gets the bytes of a tool and checks their digest as they are kept here. The
    /// result is the number of chunks that had to be fetched.
    fn take(&self, from: &dyn ToolSource, digest: &str, chunks: u64) -> Result<u64, String>;
    /// Lists a tool, or replaces what is said about it. Only once its bytes are here.
    fn list(&self, tool: &Row) -> Result<(), String>;
    fn add_table(&self, table: &Table) -> Result<(), String>;
}

pub trait ToolStore: ToolSource + ToolSink {}

impl<T: ToolSource + ToolSink> ToolStore for T {}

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

fn bytes(hex: &str) -> Result<Vec<u8>, String> {
    let damaged = || "a chunk of the tool store is damaged".to_string();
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

fn field<'a>(row: &'a Row, column: &str) -> &'a str {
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

/// The SHA-384 of what `feed` writes, computed by the system's program.
fn sha384(feed: impl FnOnce(&mut dyn Write) -> Result<(), String>) -> Result<String, String> {
    let mut command = if cfg!(target_os = "macos") {
        let mut shasum = Command::new("shasum");
        shasum.args(["-a", "384"]);
        shasum
    } else {
        Command::new("sha384sum")
    };
    let failed = |e: std::io::Error| format!("computing a digest: {e}");
    let mut hasher = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut input = hasher.stdin.take().ok_or("the digest program takes no input")?;
    let fed = feed(&mut input);
    drop(input);
    let out = hasher.wait_with_output().map_err(failed)?;
    fed?;
    let printed = String::from_utf8_lossy(&out.stdout);
    Ok(format!("sha384:{}", printed.split_whitespace().next().unwrap_or("")))
}

pub fn sha384_of(file: &Path) -> Result<String, String> {
    sha384(|input| {
        let failed = |e: std::io::Error| format!("{}: {e}", file.display());
        let mut file = fs::File::open(file).map_err(failed)?;
        std::io::copy(&mut file, input).map_err(failed)?;
        Ok(())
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
            // the source's statement, if it is one statement on one line: nothing else
            // can hide in that
            let made = table
                .schema
                .as_deref()
                .filter(|s| !s.contains(['\n', '\r', ';']))
                .and_then(|s| s.strip_prefix("CREATE TABLE "));
            let made = match made {
                Some(rest) => rest.to_string(),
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
            return Err("a chunk of the source is damaged".to_string());
        }
        self.query(&format!(
            "INSERT OR REPLACE INTO chunks (digest, seq, data) VALUES ({}, {number}, X'{hex}')",
            quoted(digest)
        ))?;
        Ok(())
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
            // the tools, and the databases' own tables
            .filter(|n| n != "tools" && n != "chunks")
            .filter(|n| {
                !["sqlite_", "libsql_", "_"].iter().any(|own| n.starts_with(own))
            })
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

    fn chunk(&self, digest: &str, number: u64) -> Result<String, String> {
        let sql = format!(
            "SELECT hex(data) FROM chunks WHERE digest = {} AND seq = {number}",
            quoted(digest)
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

    fn take(&self, from: &dyn ToolSource, digest: &str, chunks: u64) -> Result<u64, String> {
        let here = self.chunks_here(digest)?;
        let missing: Vec<u64> = (0..chunks).filter(|n| !here.contains(n)).collect();
        for number in &missing {
            self.put_chunk(digest, *number, &from.chunk(digest, *number)?)?;
        }
        let arrived = sha384(|input| {
            (0..chunks).try_for_each(|number| -> Result<(), String> {
                let data = bytes(&self.chunk(digest, number)?)?;
                input.write_all(&data).map_err(|e| format!("computing a digest: {e}"))
            })
        })?;
        if arrived != digest {
            self.query(&format!("DELETE FROM chunks WHERE digest = {}", quoted(digest)))?;
            return Err(WRONG_DIGEST.to_string());
        }
        Ok(missing.len() as u64)
    }

    fn list(&self, tool: &Row) -> Result<(), String> {
        self.add_columns("tools", tool)?;
        self.put("tools", tool)
    }

    fn add_table(&self, table: &Table) -> Result<(), String> {
        self.make_table(table)
    }
}

fn parse_index(text: &[u8]) -> Result<Value, String> {
    let index: Value =
        serde_json::from_slice(text).map_err(|_| "index.json cannot be read".to_string())?;
    if index["format"] != 1 {
        return Err("index.json has a format this AzCI does not know".to_string());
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
        Shelf { folder, scratch, index: RefCell::new(None) }
    }

    fn read_index(&self) -> Result<Option<Value>, String> {
        let Some(file) = self.folder.get("index.json", &self.scratch)? else {
            return Ok(None);
        };
        let text = fs::read(&file).map_err(|e| format!("index.json: {e}"))?;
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

    fn chunk(&self, digest: &str, number: u64) -> Result<String, String> {
        let name = blob_name(digest)?;
        let chunks = self
            .tools()?
            .iter()
            .find(|tool| field(tool, "digest") == digest)
            .and_then(|tool| tool.get("chunks").and_then(Value::as_u64))
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("the folder does not list {digest}"))?;
        let blob = self
            .folder
            .get_once(&name, &self.scratch)?
            .ok_or_else(|| format!("{name} is missing in the folder"))?;
        let failed = |e: std::io::Error| format!("{name}: {e}");
        let mut file = fs::File::open(blob).map_err(failed)?;
        // as many pieces of the file as the tool has chunks
        let piece = file.metadata().map_err(failed)?.len().div_ceil(chunks).max(1);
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

    fn take(&self, from: &dyn ToolSource, digest: &str, chunks: u64) -> Result<u64, String> {
        let name = blob_name(digest)?;
        // a copy that was cut off may have left it there
        if let Some(there) = self.folder.get_once(&name, &self.scratch)? {
            if sha384_of(&there)? == digest {
                return Ok(0);
            }
        }
        let part = self.scratch.join(format!("{}.part", name.replace('/', "-")));
        let failed = |e: std::io::Error| format!("{}: {e}", part.display());
        let mut file = fs::File::create(&part).map_err(failed)?;
        for number in 0..chunks {
            file.write_all(&bytes(&from.chunk(digest, number)?)?)
                .map_err(failed)?;
        }
        drop(file);
        if sha384_of(&part)? != digest {
            let _ = fs::remove_file(&part);
            return Err(WRONG_DIGEST.to_string());
        }
        self.folder.put(&name, &part)?;
        let _ = fs::remove_file(&part);
        Ok(chunks)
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
    scratch: PathBuf,
    /// `index.json`, once read.
    index: RefCell<Option<Value>>,
}

impl Web {
    fn index(&self) -> Result<Value, String> {
        let known = self.index.borrow().clone();
        if let Some(index) = known {
            return Ok(index);
        }
        let url = format!("{}/index.json", self.url);
        let index = parse_index(&location::fetch(&url, None, &self.scratch)?)?;
        *self.index.borrow_mut() = Some(index.clone());
        Ok(index)
    }

    fn read_only<T>(&self) -> Result<T, String> {
        Err(format!(
            "{} can only be read (a libsql server is written libsql://…)",
            self.url
        ))
    }
}

impl ToolSource for Web {
    fn tools(&self) -> Result<Vec<Row>, String> {
        Ok(objects(&self.index()?["tools"]))
    }

    fn tables(&self) -> Result<Vec<Table>, String> {
        Ok(tables_in(&self.index()?))
    }

    fn chunk(&self, digest: &str, number: u64) -> Result<String, String> {
        let url = format!("{}/{}", self.url, blob_name(digest)?);
        let tool = self
            .tools()?
            .into_iter()
            .find(|tool| field(tool, "digest") == digest)
            .ok_or_else(|| format!("the store does not list {digest}"))?;
        let count = |column: &str| {
            tool.get(column)
                .and_then(Value::as_u64)
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("the store gives no {column} for {digest}"))
        };
        let size = count("size")?;
        // the same pieces as a folder's
        let piece = size.div_ceil(count("chunks")?);
        if piece > LARGEST_CHUNK {
            return Err(format!("a chunk of {digest} is too large"));
        }
        let mut at = number.saturating_mul(piece);
        let end = at.saturating_add(piece).min(size);
        let mut data = Vec::new();
        while at < end {
            let last = at.saturating_add(location::LARGEST_PART).min(end) - 1;
            let part = location::fetch(&url, Some((at, last)), &self.scratch)?;
            if part.len() as u64 != last - at + 1 {
                return Err(format!("{url}: a part arrived with the wrong length"));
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

    fn take(&self, _: &dyn ToolSource, _: &str, _: u64) -> Result<u64, String> {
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
    match location {
        Location::Database(database) => Box::new(Sql { database, transport }),
        Location::Folder(folder) => Box::new(Shelf::new(folder.clone(), scratch)),
        Location::Web(url) => Box::new(Web {
            url: url.clone(),
            scratch,
            index: RefCell::new(None),
        }),
    }
}

/// The tools of a store.
pub fn tools_of(
    location: &Location,
    transport: &dyn Transport,
    scratch: PathBuf,
) -> Result<Vec<Tool>, String> {
    match location {
        Location::Database(database) => {
            database.must_exist()?;
            tools::list(database, transport)
        }
        _ => Ok(open(location, transport, scratch)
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
    let chunks = tool
        .get("chunks")
        .and_then(Value::as_u64)
        .filter(|n| (1..=MOST_CHUNKS).contains(n))
        .ok_or_else(|| format!("{label}: not a usable number of chunks"))?;
    let there = to.listed(tool)?;
    if let Some(there) = there.filter(|row| field(row, "digest") == digest) {
        // what the source says about the tool may be newer
        if tool.iter().any(|(column, value)| there.get(column) != Some(value)) {
            to.list(tool)?;
        }
        say(format!("have {label}"));
        return Ok(());
    }
    let fetched = to
        .take(from, digest, chunks)
        .map_err(|why| format!("{label}: {why}"))?;
    // listed last: a tool that is listed is complete
    to.list(tool)?;
    if fetched < chunks {
        let had = chunks - fetched;
        say(format!("copied {label}, {had} of {chunks} chunks were there already"));
    } else {
        say(format!("copied {label}"));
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
    let all = from.tools()?;
    let has = |name: &str| all.iter().any(|tool| field(tool, "name") == name);
    if let Some(unknown) = names.iter().find(|name| !has(name)) {
        return Err(format!("the source has no tool {unknown:?}"));
    }
    to.prepare()?;
    let wanted = |tool: &Row| names.is_empty() || names.iter().any(|n| n == field(tool, "name"));
    for tool in all.iter().filter(|tool| wanted(tool)) {
        copy_tool(from, to, tool, say)?;
    }
    from.tables()?.iter().try_for_each(|table| to.add_table(table))
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The local cache, `~/.azlin/ci/tools.sqlite.db`.
pub fn cache_file() -> Result<PathBuf, String> {
    let home = variable("HOME").ok_or("HOME is not set")?;
    Ok(PathBuf::from(home).join(".azlin").join("ci").join("tools.sqlite.db"))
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
        let own = match variable("AZCI_TOOLS") {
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

fn pick(tools: Vec<Tool>, names: &[String], store: &str) -> Result<Vec<Tool>, String> {
    if let Some(missing) = names.iter().find(|n| !tools.iter().any(|t| t.name == **n)) {
        return Err(format!("{missing} is not in {store}"));
    }
    Ok(tools.into_iter().filter(|t| names.contains(&t.name)).collect())
}

/// Makes sure the tools are at hand. With a store of the user's own: that one and no
/// other. Without: the local cache, and a tool that is not in it yet is copied there from
/// the master first. A tool that is in the cache never needs the master again.
pub fn ensure(
    setup: &Setup,
    transport: &dyn Transport,
    names: &[String],
    say: &mut dyn FnMut(String),
) -> Result<Vec<Tool>, String> {
    let scratch = |part: &str| setup.scratch.join(part);
    if let Some(own) = &setup.own {
        return pick(tools_of(own, transport, scratch("own"))?, names, "your tool store");
    }
    let cache = in_cache(setup.cache.clone());
    let cached = if setup.cache.is_file() {
        tools_of(&cache, transport, scratch("own"))?
    } else {
        Vec::new()
    };
    let missing: Vec<String> = names
        .iter()
        .filter(|n| !cached.iter().any(|t| t.name == **n))
        .cloned()
        .collect();
    if !missing.is_empty() {
        let master = setup
            .master
            .as_ref()
            .ok_or_else(|| format!("{} is not in the local cache", missing.join(", ")))?;
        let from = open(master, transport, scratch("from"));
        let to = open(&cache, transport, scratch("to"));
        replicate(from.as_ref(), to.as_ref(), &missing, say)?;
    }
    pick(tools_of(&cache, transport, scratch("own"))?, names, "the local cache")
}

/// A tool whose file was put into a folder.
pub struct Brought {
    pub tool: Tool,
    pub digest: String,
    /// The name of the file in the store: `*.webc` is a package, `*.wasm` a program.
    pub file: String,
}

/// Version numbers compare as numbers.
fn order(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// The file of a tool as `<folder>/blobs/sha384-<hex>`, with its digest checked.
fn lay_out(from: &dyn ToolSource, row: &Row, shelf: &Shelf) -> Result<Brought, String> {
    let name = field(row, "name");
    let digest = checked(field(row, "digest")).map_err(|why| format!("{name}: {why}"))?;
    let chunks = row
        .get("chunks")
        .and_then(Value::as_u64)
        .filter(|n| (1..=MOST_CHUNKS).contains(n))
        .ok_or_else(|| format!("{name}: not a usable number of chunks"))?;
    shelf.take(from, digest, chunks)?;
    Ok(Brought {
        tool: tools::tool_of(&Value::Object(row.clone())),
        digest: digest.to_string(),
        file: field(row, "file").to_string(),
    })
}

fn shelf_in(setup: &Setup, folder: &Path) -> Result<Shelf, String> {
    let shelf = Shelf::new(Folder::Disk(folder.to_path_buf()), setup.scratch.join("bring"));
    shelf.prepare()?;
    Ok(shelf)
}

/// [`ensure`], and then the file of each tool in `folder`. Of several versions the highest
/// is taken.
pub fn bring(
    setup: &Setup,
    transport: &dyn Transport,
    names: &[String],
    folder: &Path,
    say: &mut dyn FnMut(String),
) -> Result<Vec<Brought>, String> {
    ensure(setup, transport, names, say)?;
    let cache = in_cache(setup.cache.clone());
    let from = open(
        setup.own.as_ref().unwrap_or(&cache),
        transport,
        setup.scratch.join("own"),
    );
    let rows = from.tools()?;
    let shelf = shelf_in(setup, folder)?;
    let mut brought = Vec::new();
    for name in names {
        let row = rows
            .iter()
            .filter(|row| field(row, "name") == name)
            .max_by_key(|row| order(field(row, "version")))
            .ok_or_else(|| format!("{name} is not in the tool store"))?;
        brought.push(lay_out(from.as_ref(), row, &shelf)?);
    }
    Ok(brought)
}

/// Like [`bring`], for exactly one build: this name and version, for this target. `None`
/// when the store has no such build. Only that build is copied from the master into the
/// cache, not the builds for other targets.
pub fn bring_build(
    setup: &Setup,
    transport: &dyn Transport,
    (name, version, target): (&str, &str, &str),
    folder: &Path,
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
            let from = open(master, transport, setup.scratch.join("from"));
            let Some(row) = from.tools()?.into_iter().find(|row| wanted(row)) else {
                return Ok(None);
            };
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
    lay_out(from.as_ref(), &row, &shelf_in(setup, folder)?).map(Some)
}

/// `azci tool replicate [--from <store>] --to <store> [name...]`
pub fn command(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci tool replicate [--from <store>] --to <store> [name...]\n\
        <store>: a database file (name.db), a folder, drive:<folder> on your Azlin Drive, \
        the address of a libsql server (its token in AZCI_FROM_TOKEN or AZCI_TO_TOKEN), \
        an https:// address (to read from), `local` or `master`. Without --from: master, \
        https://tools.azlin.io. Without names: the whole store.";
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
    let scratch = Setup::from_env()?.scratch;
    let reading = open(&source, &Programs, scratch.join("from"));
    let writing = open(&target, &Programs, scratch.join("to"));
    replicate(reading.as_ref(), writing.as_ref(), &names, &mut |line| crate::say(&line))?;
    if to == "local" {
        crate::say("it is in your local cache");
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
    let tools = ensure(&Setup::from_env()?, &Programs, names, &mut |line| crate::say(&line))?;
    for line in tools::table(&tools) {
        crate::say(&line);
    }
    Ok(())
}

#[cfg(test)]
#[path = "replicate_test.rs"]
mod tests;
