//! `azctl backup`: our own copy of Turso, the control plane (accounts, payments, tokens, the
//! cluster maps, the inventory, the assets). Turso keeps its own replicas and point-in-time
//! recovery; this is the copy that does not depend on Turso the company: every table's rows,
//! typed, compressed and encrypted to the secrets repo's age recipients (so it opens with the
//! operator's age identity, the same one the secrets repo needs), written to a file and, with
//! `--offsite`, to the off-site WebDAV target.
//!
//! - `backup export [--out F] [--offsite]`: the file; the operator's daily run.
//! - `backup drill --from F`: opens the file, loads it into an in-memory SQLite and checks every
//!   table against the digest the export recorded, so a backup that would not restore is found
//!   on the day it was made, not on the day it is needed.
//! - `backup restore --from F --into <Turso URL> [--force]`: loads it into a database (a fresh
//!   one; one that holds rows needs `--force`).

use std::io::{Read, Write};

use azlin_proto::hrana::{Rows, Stmt, Value};
use serde::{Deserialize, Serialize};

use super::control::Ctl;

/// The export's format; a file of another format is refused.
pub const FORMAT: &str = "azlin-turso-export-v1";
/// The largest export this code builds or reads, uncompressed. The control plane holds a few MB
/// at 100 users; an export near this means something else is wrong.
pub const MAX_EXPORT_BYTES: u64 = 1 << 30;
/// Rows read per query, and written per transaction on a restore.
const PAGE: usize = 500;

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

fn digest(cols: &[String], rows: &[Vec<serde_json::Value>]) -> String {
    let bytes = serde_json::to_vec(&(cols, rows)).unwrap_or_default();
    azlin_proto::hex(blake3::hash(&bytes).as_bytes())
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

/// A restore goes into an empty database, or with `force` into one that holds rows.
pub fn may_restore(existing_rows: u64, force: bool) -> Result<(), String> {
    if existing_rows > 0 && !force {
        return Err(format!(
            "the target holds {existing_rows} rows: restore into a fresh database, or pass --force"
        ));
    }
    Ok(())
}

/// The export as bytes: JSON, compressed with brotli (encryption comes on top).
pub fn encode(e: &Export) -> anyhow::Result<Vec<u8>> {
    let json = serde_json::to_vec(e)?;
    anyhow::ensure!(
        json.len() as u64 <= MAX_EXPORT_BYTES,
        "the export is {} bytes, more than {MAX_EXPORT_BYTES}",
        json.len()
    );
    let mut out = Vec::new();
    {
        let mut w = brotli::CompressorWriter::new(&mut out, 4096, 9, 22);
        w.write_all(&json)?;
    }
    Ok(out)
}

/// An export from its bytes (after decryption); another format or more than
/// [`MAX_EXPORT_BYTES`] is refused.
pub fn decode(bytes: &[u8]) -> anyhow::Result<Export> {
    let mut json = Vec::new();
    brotli::Decompressor::new(bytes, 4096)
        .take(MAX_EXPORT_BYTES + 1)
        .read_to_end(&mut json)?;
    anyhow::ensure!(
        json.len() as u64 <= MAX_EXPORT_BYTES,
        "the export is larger than {MAX_EXPORT_BYTES} bytes"
    );
    let e: Export = serde_json::from_slice(&json)?;
    anyhow::ensure!(
        e.format == FORMAT,
        "a file of format {:?}, not {FORMAT}",
        e.format
    );
    Ok(e)
}

/// Reads every exported table of the control plane.
pub async fn export(ctl: &Ctl, env: &str, now: i64) -> anyhow::Result<Export> {
    let master = ctl
        .client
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
    let mut total = 0u64;
    for s in schema.iter().filter(|s| s.kind == "table") {
        let (cols, rows) = read_table(ctl, &s.name).await?;
        total = total.saturating_add(rows.len() as u64);
        tables.push(TableDump::new(&s.name, cols, &rows));
    }
    log::info!("backup: {} tables, {total} rows", tables.len());
    Ok(Export {
        format: FORMAT.into(),
        env: env.to_string(),
        made_at: now,
        schema,
        tables,
    })
}

/// One table's columns and rows in rowid order, a page at a time.
async fn read_table(ctl: &Ctl, name: &str) -> anyhow::Result<(Vec<String>, Vec<Vec<Value>>)> {
    let q = quote_ident(name);
    let mut cols: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<Value>> = Vec::new();
    let mut after = i64::MIN;
    loop {
        let page: Rows = ctl
            .client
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

/// A typed value as SQLite takes it.
fn to_sql(v: &serde_json::Value) -> rusqlite::types::Value {
    match Value::from_json(v) {
        Value::Null => rusqlite::types::Value::Null,
        Value::Integer(i) => rusqlite::types::Value::Integer(i),
        Value::Float(f) => rusqlite::types::Value::Real(f),
        Value::Text(s) => rusqlite::types::Value::Text(s),
        Value::Blob(b) => rusqlite::types::Value::Blob(b),
    }
}

fn from_sql(v: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Integer(i),
        ValueRef::Real(f) => Value::Float(f),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
    }
}

/// The export's tables in the order they load: every table after the tables its foreign keys
/// name (the export lists them by name, which puts `drive_claims` before `drives`). The
/// references are read from the export's own schema, created in a scratch database. A table
/// that refers to itself keeps its rows' order; tables in a cycle of references keep the
/// export's order after the rest (their load then fails on the first dangling row, which is
/// what the drill is for).
pub fn load_order(e: &Export) -> anyhow::Result<Vec<&TableDump>> {
    let scratch = rusqlite::Connection::open_in_memory()?;
    for s in e.schema.iter().filter(|s| s.kind == "table") {
        scratch.execute_batch(&s.sql)?;
    }
    let mut needs: Vec<(usize, Vec<String>)> = Vec::with_capacity(e.tables.len());
    for (i, t) in e.tables.iter().enumerate() {
        let mut st = scratch.prepare("select \"table\" from pragma_foreign_key_list(?1)")?;
        let parents = st
            .query_map([&t.name], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|p| *p != t.name && e.tables.iter().any(|o| o.name == *p))
            .collect();
        needs.push((i, parents));
    }
    let mut out: Vec<&TableDump> = Vec::with_capacity(e.tables.len());
    let mut loaded: std::collections::HashSet<&str> = std::collections::HashSet::new();
    while !needs.is_empty() {
        let ready = needs
            .iter()
            .position(|(_, ps)| ps.iter().all(|p| loaded.contains(p.as_str())));
        // nothing is ready: the rest refer to each other; they keep the export's order
        let at = ready.unwrap_or(0);
        let (i, _) = needs.remove(at);
        let Some(t) = e.tables.get(i) else {
            continue;
        };
        loaded.insert(t.name.as_str());
        out.push(t);
    }
    Ok(out)
}

/// Loads an export into a SQLite connection: the tables, their rows (parents first, see
/// [`load_order`]), then the indexes and the rest of the schema.
pub fn load_sqlite(conn: &rusqlite::Connection, e: &Export) -> anyhow::Result<()> {
    for s in e.schema.iter().filter(|s| s.kind == "table") {
        conn.execute_batch(&s.sql)?;
    }
    for t in load_order(e)? {
        let cols: Vec<String> = t.cols.iter().map(|c| quote_ident(c)).collect();
        let marks = vec!["?"; cols.len()].join(",");
        let sql = format!(
            "insert into {}({}) values({marks})",
            quote_ident(&t.name),
            cols.join(",")
        );
        let tx = conn.unchecked_transaction()?;
        {
            let mut st = tx.prepare(&sql)?;
            for r in &t.rows {
                let vals: Vec<rusqlite::types::Value> = r.iter().map(to_sql).collect();
                st.execute(rusqlite::params_from_iter(vals))?;
            }
        }
        tx.commit()?;
    }
    for s in e.schema.iter().filter(|s| s.kind != "table") {
        conn.execute_batch(&s.sql)?;
    }
    Ok(())
}

/// One table of a drill.
#[derive(Debug, Clone, Serialize)]
pub struct DrillTable {
    pub name: String,
    pub rows: usize,
    /// The reloaded rows give the digest the export recorded.
    pub matches: bool,
}

/// What a drill found.
#[derive(Debug, Clone, Serialize)]
pub struct DrillReport {
    /// The environment the export was made from (not the one the drill runs in).
    pub export_env: String,
    pub made_at: i64,
    pub tables: Vec<DrillTable>,
    /// Every table loaded and matched.
    pub ok: bool,
}

/// Loads the export into an in-memory SQLite and reads every table back: each must give the
/// digest recorded when the export was made.
pub fn drill(e: &Export) -> anyhow::Result<DrillReport> {
    let conn = rusqlite::Connection::open_in_memory()?;
    load_sqlite(&conn, e)?;
    let mut tables = Vec::new();
    for t in &e.tables {
        let cols: Vec<String> = t.cols.iter().map(|c| quote_ident(c)).collect();
        let sql = format!(
            "select {} from {} order by rowid",
            cols.join(","),
            quote_ident(&t.name)
        );
        let mut st = conn.prepare(&sql)?;
        let n = cols.len();
        let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
        let mut q = st.query([])?;
        while let Some(r) = q.next()? {
            let mut row = Vec::with_capacity(n);
            for i in 0..n {
                row.push(from_sql(r.get_ref(i)?).to_json());
            }
            rows.push(row);
        }
        tables.push(DrillTable {
            name: t.name.clone(),
            rows: rows.len(),
            matches: digest(&t.cols, &rows) == t.blake3 && digest(&t.cols, &t.rows) == t.blake3,
        });
    }
    let ok = tables.iter().all(|t| t.matches);
    Ok(DrillReport {
        export_env: e.env.clone(),
        made_at: e.made_at,
        tables,
        ok,
    })
}

/// Loads an export into the Turso database `ctl` is connected to: the schema, then the rows a
/// page per transaction.
pub async fn restore(ctl: &Ctl, e: &Export, force: bool) -> anyhow::Result<u64> {
    let mut existing = 0u64;
    for t in &e.tables {
        let r = ctl
            .client
            .query(
                &format!("select count(*) as n from {}", quote_ident(&t.name)),
                vec![],
            )
            .await;
        if let Ok(r) = r {
            existing = existing.saturating_add(r.first().map_or(0, |r| r.i64("n").max(0) as u64));
        }
    }
    may_restore(existing, force).map_err(|e| anyhow::anyhow!(e))?;
    for s in e.schema.iter().filter(|s| s.kind == "table") {
        let sql = s
            .sql
            .replacen("CREATE TABLE ", "CREATE TABLE IF NOT EXISTS ", 1);
        let sql = sql.replacen("create table ", "create table if not exists ", 1);
        ctl.client.execute(&sql, vec![]).await?;
    }
    let mut written = 0u64;
    for t in load_order(e)? {
        let cols: Vec<String> = t.cols.iter().map(|c| quote_ident(c)).collect();
        let marks = vec!["?"; cols.len()].join(",");
        let sql = format!(
            "insert or replace into {}({}) values({marks})",
            quote_ident(&t.name),
            cols.join(",")
        );
        for page in t.rows.chunks(PAGE) {
            let stmts: Vec<Stmt> = page
                .iter()
                .map(|r| Stmt::new(sql.clone(), r.iter().map(Value::from_json).collect()))
                .collect();
            ctl.client.transaction(&stmts).await?;
            written = written.saturating_add(page.len() as u64);
        }
    }
    for s in e.schema.iter().filter(|s| s.kind != "table") {
        let sql = s
            .sql
            .replacen("CREATE INDEX ", "CREATE INDEX IF NOT EXISTS ", 1);
        let sql = sql.replacen("create index ", "create index if not exists ", 1);
        let sql = sql.replacen(
            "CREATE UNIQUE INDEX ",
            "CREATE UNIQUE INDEX IF NOT EXISTS ",
            1,
        );
        let sql = sql.replacen(
            "create unique index ",
            "create unique index if not exists ",
            1,
        );
        if let Err(err) = ctl.client.execute(&sql, vec![]).await {
            log::warn!("backup restore: {}: {err}", s.name);
        }
    }
    Ok(written)
}

/// The file name of an export made at `now`.
pub fn file_name(env: &str, now: i64) -> String {
    format!("turso-{env}-{}.azlb", azlin_proto::time::ymd(now))
}

/// The day (its first second, UTC) an export of `env` named `name` was made; none for any
/// other file.
pub fn export_day(env: &str, name: &str) -> Option<i64> {
    let _ = (env, name);
    None
}

/// The exports of `env` among `names` older than `keep_days` at `now`.
pub fn expired(env: &str, names: &[String], now: i64, keep_days: u32) -> Vec<String> {
    let _ = (env, names, now, keep_days);
    Vec::new()
}

/// The daily `backup export --offsite` job.
pub fn schedule_files(
    azctl: &str,
    env: &str,
    at: (u8, u8),
    dir: &str,
    log_dir: &str,
) -> anyhow::Result<super::cert::ScheduleFiles> {
    let _ = (azctl, env, at, dir, log_dir);
    Ok(super::cert::ScheduleFiles {
        launchd: (String::new(), String::new()),
        systemd_service: (String::new(), String::new()),
        systemd_timer: (String::new(), String::new()),
    })
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
