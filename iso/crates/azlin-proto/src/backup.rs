//! The export of the control database (Turso): every table's rows, typed, at one moment. The
//! server makes it every day and puts it into the off-site copy (`azinit::s3d::turso_export`,
//! B10); the operator's `azctl backup export` makes the same file by hand. Both read it here, so
//! the two are one format, and `azctl backup drill` / `restore` open either.
//!
//! The export is JSON, compressed with brotli and encrypted to the secrets repo's age recipients
//! by its maker; this module holds what both makers share: the format, the reading of the tables,
//! the file names and which old exports go.

use serde::{Deserialize, Serialize};

use crate::hrana::{Client, HranaError, HttpPost, Rows, Value};

/// The export's format; a file of another format is refused.
pub const FORMAT: &str = "azlin-turso-export-v1";
/// The largest export this code builds or reads, uncompressed. The control plane holds a few MB
/// at 100 users; an export near this means something else is wrong.
pub const MAX_EXPORT_BYTES: u64 = 1 << 30;
/// Rows read per query.
pub const PAGE: usize = 500;
/// Where the exports go in the off-site copy, under its base URL.
pub const OFFSITE_DIR: &str = "backups/";

/// One `sqlite_master` row: a table's or an index's `create` statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaRow {
    /// `table`, `index`, `view` or `trigger`.
    pub kind: String,
    pub name: String,
    pub sql: String,
}

/// One table's rows, in rowid order, each value as hrana's typed JSON (`Value::to_json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableDump {
    pub name: String,
    pub cols: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    /// Hex BLAKE3 of the columns and rows as made: the drill compares a reload with it.
    pub blake3: String,
}

impl TableDump {
    pub fn new(name: &str, cols: Vec<String>, rows: &[Vec<Value>]) -> TableDump {
        let rows: Vec<Vec<serde_json::Value>> = rows
            .iter()
            .map(|r| r.iter().map(Value::to_json).collect())
            .collect();
        let blake3 = digest(&cols, &rows);
        TableDump {
            name: name.to_string(),
            cols,
            rows,
            blake3,
        }
    }
}

/// Hex BLAKE3 of a table's columns and rows.
pub fn digest(cols: &[String], rows: &[Vec<serde_json::Value>]) -> String {
    let bytes = serde_json::to_vec(&(cols, rows)).unwrap_or_default();
    crate::hex(blake3::hash(&bytes).as_bytes())
}

/// The whole control plane at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Export {
    pub format: String,
    /// The environment it was made from.
    pub env: String,
    /// Unix seconds.
    pub made_at: i64,
    pub schema: Vec<SchemaRow>,
    pub tables: Vec<TableDump>,
}

/// A table name inside double quotes, any quote in it doubled: a name read from the database
/// never becomes SQL.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Whether a table belongs in the export: SQLite's and Turso's own tables do not.
pub fn exported(name: &str) -> bool {
    !(name.starts_with("sqlite_") || name.starts_with("_litestream") || name.starts_with("libsql_"))
}

/// An environment's name is a plain word: it goes into file names.
pub fn plain_env(env: &str) -> bool {
    !env.is_empty()
        && env
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Reads every exported table of the control database `db` at `now`, as made in `env`.
pub async fn read_export<H: HttpPost>(
    db: &Client<H>,
    env: &str,
    now: i64,
) -> Result<Export, HranaError> {
    let master = db
        .query(
            "select type, name, sql from sqlite_master where sql is not null order by case type when 'table' then 0 else 1 end, name",
            vec![],
        )
        .await?;
    let mut schema = Vec::new();
    for r in master.iter() {
        let name = r.str("name");
        let table_of = r.str("type") != "table";
        if !exported(&name) || (table_of && name.starts_with("sqlite_")) {
            continue;
        }
        schema.push(SchemaRow {
            kind: r.str("type"),
            name,
            sql: r.str("sql"),
        });
    }
    let mut tables = Vec::new();
    for s in schema.iter().filter(|s| s.kind == "table") {
        let (cols, rows) = read_table(db, &s.name).await?;
        tables.push(TableDump::new(&s.name, cols, &rows));
    }
    Ok(Export {
        format: FORMAT.into(),
        env: env.to_string(),
        made_at: now,
        schema,
        tables,
    })
}

/// One table's columns and rows in rowid order, a page at a time.
async fn read_table<H: HttpPost>(
    db: &Client<H>,
    name: &str,
) -> Result<(Vec<String>, Vec<Vec<Value>>), HranaError> {
    let q = quote_ident(name);
    let mut cols: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<Value>> = Vec::new();
    let mut after = i64::MIN;
    loop {
        let page: Rows = db
            .query(
                &format!("select rowid as \"_azlin_rowid\", * from {q} where rowid > ? order by rowid limit {PAGE}"),
                vec![Value::Integer(after)],
            )
            .await?;
        if cols.is_empty() {
            cols = page.cols.iter().skip(1).cloned().collect();
        }
        let n = page.rows.len();
        for r in page.rows {
            let mut it = r.into_iter();
            if let Some(Value::Integer(id)) = it.next() {
                after = id;
            }
            rows.push(it.collect());
        }
        if n < PAGE {
            return Ok((cols, rows));
        }
    }
}

/// The file name of an export made at `now`.
pub fn file_name(env: &str, now: i64) -> String {
    format!("turso-{env}-{}.azlb", crate::time::ymd(now))
}

/// The day (its first second, UTC) an export of `env` named `name` was made; none for any
/// other file.
pub fn export_day(env: &str, name: &str) -> Option<i64> {
    let date = name
        .strip_prefix("turso-")?
        .strip_prefix(env)?
        .strip_prefix('-')?
        .strip_suffix(".azlb")?;
    let mut parts = date.splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    // within the calendar's range before the arithmetic, which assumes it
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let day = crate::time::days_from_civil(y, m, d).checked_mul(86_400)?;
    // a date that does not exist (month 13) does not come back as itself
    (crate::time::ymd(day) == date).then_some(day)
}

/// The exports of `env` among `names` older than `keep_days` at `now`: what a new export deletes
/// after it was put there. The newest export stays whatever its age, so a copy is never left
/// without one; another environment's exports and any other file are not touched.
pub fn expired(env: &str, names: &[String], now: i64, keep_days: u32) -> Vec<String> {
    let today = crate::time::day_start(now);
    let oldest_kept = today.saturating_sub(i64::from(keep_days).saturating_mul(86_400));
    let dated: Vec<(i64, &String)> = names
        .iter()
        .filter_map(|n| export_day(env, n).map(|d| (d, n)))
        .collect();
    let newest = dated.iter().map(|(d, _)| *d).max();
    dated
        .into_iter()
        .filter(|(d, _)| *d < oldest_kept && Some(*d) != newest)
        .map(|(_, n)| n.clone())
        .collect()
}
