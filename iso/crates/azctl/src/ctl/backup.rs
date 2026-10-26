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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrillTable {
    pub name: String,
    pub rows: usize,
    /// The reloaded rows give the digest the export recorded.
    pub matches: bool,
}

/// What a drill found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    let day = azlin_proto::time::days_from_civil(y, m, d).checked_mul(86_400)?;
    // a date that does not exist (month 13) does not come back as itself
    (azlin_proto::time::ymd(day) == date).then_some(day)
}

/// The exports of `env` among `names` older than `keep_days` at `now`: what `backup export`
/// deletes after it put a new one there. The newest export stays whatever its age, so a copy is
/// never left without one; another environment's exports and any other file are not touched.
pub fn expired(env: &str, names: &[String], now: i64, keep_days: u32) -> Vec<String> {
    let today = azlin_proto::time::day_start(now);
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

/// The launchd label of `env`'s daily export (its plist is `<label>.plist`).
fn schedule_label(env: &str) -> String {
    format!("io.azlin.backup-export.{env}")
}

/// The systemd timer of `env`'s daily export.
fn schedule_unit(env: &str) -> String {
    format!("azlin-backup-export-{env}")
}

/// The daily `backup export --offsite --dir <dir>` of `env` at `at` (hour, minute) on this
/// computer's clock, running azctl as `azctl` says (its program, and `--cli` when that is AzCtl),
/// its output in `log_dir`: a launchd agent's plist and a systemd user service with its timer.
pub fn schedule_files(
    azctl: &[String],
    env: &str,
    at: (u8, u8),
    dir: &str,
    log_dir: &str,
) -> anyhow::Result<super::cert::ScheduleFiles> {
    anyhow::ensure!(
        !env.is_empty()
            && env
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "{env:?}: an environment is a plain name"
    );
    let (hour, minute) = at;
    anyhow::ensure!(
        hour < 24 && minute < 60,
        "{hour:02}:{minute:02} is not a time of day"
    );
    let sh = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let xml = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let program: Vec<String> = azctl.iter().map(|w| sh(w.as_str())).collect();
    let cmd = format!(
        "{} backup export --offsite --dir {} --env {env} --yes",
        program.join(" "),
        sh(dir)
    );
    let label = schedule_label(env);
    let unit = schedule_unit(env);
    let log = format!("{}/{unit}.log", log_dir.trim_end_matches('/'));
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/sh</string>
    <string>-c</string>
    <string>{cmd}</string>
  </array>
  <key>StartCalendarInterval</key>
  <dict>
    <key>Hour</key>
    <integer>{hour}</integer>
    <key>Minute</key>
    <integer>{minute}</integer>
  </dict>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
        cmd = xml(&cmd),
        log = xml(&log),
    );
    let service = format!(
        "[Unit]\nDescription=Azlin: the daily {env} export of Turso, off site (azctl backup export)\n\
         Wants=network-online.target\nAfter=network-online.target\n\n\
         [Service]\nType=oneshot\nExecStart={cmd}\n"
    );
    // a day the computer was off runs at its next start (Persistent)
    let timer = format!(
        "[Unit]\nDescription=Azlin: the {env} export every day at {hour:02}:{minute:02}\n\n\
         [Timer]\nOnCalendar=*-*-* {hour:02}:{minute:02}:00\nPersistent=true\n\n\
         [Install]\nWantedBy=timers.target\n"
    );
    Ok(super::cert::ScheduleFiles {
        launchd: (format!("{label}.plist"), plist),
        systemd_service: (format!("{unit}.service"), service),
        systemd_timer: (format!("{unit}.timer"), timer),
    })
}

/// Where the scheduled export keeps its files on this computer.
pub fn schedule_dir(env: &str) -> std::path::PathBuf {
    super::config::config_dir().join("backups").join(env)
}

/// `backup schedule`: [`schedule_files`] for this machine at the environment's hour, written to
/// the user's agent directory; the plan names the files and the one command that loads them.
pub fn schedule(
    cfg: &super::config::CtlConfig,
    env: &str,
    dry_run: bool,
) -> anyhow::Result<super::out::Action> {
    let azctl = crate::ctx::self_program().words();
    let home = crate::ctx::var("HOME").map_err(|_| anyhow::anyhow!("no HOME"))?;
    let mac = cfg!(target_os = "macos");
    let log_dir = if mac {
        format!("{home}/Library/Logs")
    } else {
        format!("{home}/.local/state/azlin")
    };
    let at = cfg.backup_at(env);
    let dir = schedule_dir(env).display().to_string();
    let files = schedule_files(&azctl, env, at, &dir, &log_dir)?;
    let (agents, written, load) = if mac {
        let agents = format!("{home}/Library/LaunchAgents");
        let load = format!(
            "launchctl bootstrap gui/$(id -u) {agents}/{}",
            files.launchd.0
        );
        (agents, vec![files.launchd.clone()], load)
    } else {
        let agents = format!("{home}/.config/systemd/user");
        let load = format!(
            "systemctl --user daemon-reload && systemctl --user enable --now {}",
            files.systemd_timer.0
        );
        let units = vec![files.systemd_service.clone(), files.systemd_timer.clone()];
        (agents, units, load)
    };
    let mut a = super::out::Action::new(
        "backup schedule",
        dry_run,
        format!(
            "Export the {env} control plane every day at {:02}:{:02}, into {dir} and off site",
            at.0, at.1
        ),
    );
    for (name, _) in &written {
        a.steps.push(format!("write {agents}/{name}"));
    }
    a.steps.push(format!("load it: {load}"));
    a.details = serde_json::json!({
        "files": files, "dir": agents, "exports": dir, "load": load, "log_dir": log_dir,
        "at": format!("{:02}:{:02}", at.0, at.1), "keep_days": cfg.backup_keep_days(env),
    });
    if dry_run {
        return Ok(a);
    }
    std::fs::create_dir_all(&agents)?;
    std::fs::create_dir_all(&log_dir)?;
    std::fs::create_dir_all(&dir)?;
    let mut paths = Vec::new();
    for (name, body) in &written {
        let path = format!("{agents}/{name}");
        std::fs::write(&path, body)?;
        paths.push(path);
    }
    a.finish(serde_json::json!({ "written": paths, "load": load }));
    Ok(a)
}

/// Deletes the exports of `env` in the local folder `dir` that [`expired`] names; their names.
pub fn prune_dir(
    dir: &std::path::Path,
    env: &str,
    now: i64,
    keep_days: u32,
) -> anyhow::Result<Vec<String>> {
    let names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    let gone = expired(env, &names, now, keep_days);
    for n in &gone {
        std::fs::remove_file(dir.join(n))?;
    }
    Ok(gone)
}

// ---- exports, their list, the schedule and the drill, as a window takes them ------------------------

/// What `backup export` made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportDoc {
    /// The file written on this computer.
    pub file: String,
    pub tables: usize,
    pub rows: usize,
    /// The encrypted file's size.
    pub bytes: usize,
    /// Where the off-site copy keeps it, when it went there.
    pub offsite: Option<String>,
    /// The older exports deleted here and off site.
    pub pruned: Vec<String>,
    pub pruned_offsite: Vec<String>,
}

/// Where an export goes: a file (`out`), a folder under its default name (`dir`, older exports
/// pruned there), and the off-site copy (`offsite`, to the target `to` or the secrets store's).
#[derive(Debug, Clone, Default)]
pub struct ExportTo {
    pub out: Option<std::path::PathBuf>,
    pub dir: Option<std::path::PathBuf>,
    pub offsite: bool,
    pub to: Option<String>,
}

/// `backup export`: every table, encrypted to the secrets store's keys, written where `o` says,
/// at `now`.
pub async fn export_to(
    cfg: &super::config::CtlConfig,
    env: &str,
    ctl: &Ctl,
    o: ExportTo,
    now: i64,
) -> anyhow::Result<ExportDoc> {
    let ex = export(ctl, env, now).await?;
    let rows: usize = ex.tables.iter().map(|t| t.rows.len()).sum();
    let packed = encode(&ex)?;
    let repo = super::secrets::repo(cfg, false)?;
    let sealed = super::secrets::encrypt(&repo, &packed)?;
    let name = file_name(env, now);
    let path = match (&o.dir, o.out) {
        (Some(d), _) => {
            std::fs::create_dir_all(d)?;
            d.join(&name)
        }
        (None, f) => f.unwrap_or_else(|| std::path::PathBuf::from(&name)),
    };
    super::config::write_private(&path, &sealed)?;
    let (mut offsite, mut pruned_offsite) = (None, Vec::new());
    if o.offsite {
        let (url, gone) =
            super::offsite::upload_export(cfg, env, o.to, &name, sealed.clone(), now).await?;
        offsite = Some(url);
        pruned_offsite = gone;
    }
    let pruned = match &o.dir {
        Some(d) => prune_dir(d, env, now, cfg.backup_keep_days(env))?,
        None => Vec::new(),
    };
    Ok(ExportDoc {
        file: path.display().to_string(),
        tables: ex.tables.len(),
        rows,
        bytes: sealed.len(),
        offsite,
        pruned,
        pruned_offsite,
    })
}

/// One export as the backups screen lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupFile {
    pub name: String,
    /// The day it was made (its first second, UTC).
    pub day: i64,
    /// Its size on this computer, when it is here.
    pub bytes: Option<u64>,
    /// It is in the scheduled exports' folder on this computer.
    pub here: bool,
    /// The off-site copy has it.
    pub offsite: bool,
}

/// The daily export on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleState {
    /// Its agent (launchd) or timer (systemd) is written for this user.
    pub installed: bool,
    /// When it runs, `HH:MM` on this computer's clock.
    pub at: String,
    /// How many days of exports are kept.
    pub keep_days: u32,
}

/// The last drill a window ran, kept on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrillRecord {
    /// When it ran.
    pub at: i64,
    /// The export it opened.
    pub file: String,
    /// When that export was made.
    pub made_at: i64,
    pub tables: usize,
    /// Every table loaded and matched.
    pub ok: bool,
}

/// The backups of the control database as the backups screen shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupsDoc {
    pub env: String,
    /// The scheduled exports' folder on this computer.
    pub dir: String,
    /// Newest first.
    pub files: Vec<BackupFile>,
    /// An off-site target is in the secrets store.
    pub offsite_target: bool,
    /// Why the off-site copy's list could not be read.
    pub offsite_problem: Option<String>,
    pub schedule: ScheduleState,
    pub last_drill: Option<DrillRecord>,
}

/// The exports of `env` among the files here (`(name, size)`) and the names off site, one row
/// per export, newest first; any other file is left out.
#[must_use]
pub fn merge_files(env: &str, here: &[(String, u64)], offsite: &[String]) -> Vec<BackupFile> {
    let mut out: Vec<BackupFile> = Vec::new();
    for (name, bytes) in here {
        if let Some(day) = export_day(env, name) {
            out.push(BackupFile {
                name: name.clone(),
                day,
                bytes: Some(*bytes),
                here: true,
                offsite: false,
            });
        }
    }
    for name in offsite {
        let Some(day) = export_day(env, name) else {
            continue;
        };
        match out.iter_mut().find(|f| f.name == *name) {
            Some(f) => f.offsite = true,
            None => out.push(BackupFile {
                name: name.clone(),
                day,
                bytes: None,
                here: false,
                offsite: true,
            }),
        }
    }
    out.sort_by(|a, b| b.day.cmp(&a.day).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Where this user's scheduler keeps the daily export's agent or timer.
fn schedule_path(env: &str) -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(crate::ctx::var("HOME").ok()?);
    Some(if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents")
            .join(format!("{}.plist", schedule_label(env)))
    } else {
        home.join(".config/systemd/user")
            .join(format!("{}.timer", schedule_unit(env)))
    })
}

/// The daily export's state on this computer.
#[must_use]
pub fn schedule_state(cfg: &super::config::CtlConfig, env: &str) -> ScheduleState {
    let (h, m) = cfg.backup_at(env);
    ScheduleState {
        installed: schedule_path(env).is_some_and(|p| p.is_file()),
        at: format!("{h:02}:{m:02}"),
        keep_days: cfg.backup_keep_days(env),
    }
}

/// Where the last drill's record is kept.
fn drill_record_path(env: &str) -> std::path::PathBuf {
    super::config::config_dir()
        .join(env)
        .join("backup-drill.json")
}

/// The last drill a window ran in `env`, if any.
#[must_use]
pub fn last_drill(env: &str) -> Option<DrillRecord> {
    serde_json::from_slice(&std::fs::read(drill_record_path(env)).ok()?).ok()
}

/// The backups of `env`: the exports here and off site, the schedule, the last drill.
pub async fn backups_doc(cfg: &super::config::CtlConfig, env: &str) -> BackupsDoc {
    let dir = schedule_dir(env);
    let here: Vec<(String, u64)> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let name = e.file_name().into_string().ok()?;
                    Some((name, e.metadata().ok()?.len()))
                })
                .collect()
        })
        .unwrap_or_default();
    let offsite_target = super::offsite::target(cfg, env, None).is_ok();
    let (offsite, offsite_problem) = if offsite_target {
        match super::offsite::exports(cfg, env).await {
            Ok(names) => (names, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        }
    } else {
        (Vec::new(), None)
    };
    BackupsDoc {
        env: env.to_string(),
        dir: dir.display().to_string(),
        files: merge_files(env, &here, &offsite),
        offsite_target,
        offsite_problem,
        schedule: schedule_state(cfg, env),
        last_drill: last_drill(env),
    }
}

/// `backup drill` of the export `file`, its result kept as the last drill of `env`.
pub fn drill_file(env: &str, file: &std::path::Path, now: i64) -> anyhow::Result<DrillReport> {
    let data = std::fs::read(file).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
    let ex = decode(&super::secrets::decrypt(&data)?)?;
    let rep = drill(&ex)?;
    let record = DrillRecord {
        at: now,
        file: file.display().to_string(),
        made_at: rep.made_at,
        tables: rep.tables.len(),
        ok: rep.ok,
    };
    super::config::write_private(&drill_record_path(env), &serde_json::to_vec(&record)?)?;
    Ok(rep)
}

/// The newest export of `env` in the scheduled exports' folder.
#[must_use]
pub fn newest_here(env: &str) -> Option<std::path::PathBuf> {
    let dir = schedule_dir(env);
    let names: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names
        .iter()
        .filter_map(|n| export_day(env, n).map(|d| (d, n)))
        .max_by_key(|(d, _)| *d)
        .map(|(_, n)| dir.join(n))
}

/// The words a window shows for loading the schedule (the CLI's plan names its command).
const LOAD_STEP: &str = "start it in this computer's scheduler";

/// The daily export at `at` (`HH:MM`) keeping `keep_days` days, written and started on this
/// computer: the environment's settings changed, the agent or timer written and loaded. The plan
/// (`dry_run`) changes nothing.
pub fn schedule_set(
    cfg: &mut super::config::CtlConfig,
    env: &str,
    at: &str,
    keep_days: u32,
    dry_run: bool,
) -> anyhow::Result<super::out::Action> {
    let mut next = cfg.clone();
    next.set(&format!("envs.{env}.backup_at"), at)?;
    next.set(
        &format!("envs.{env}.backup_keep_days"),
        &keep_days.to_string(),
    )?;
    let mut a = schedule(&next, env, true)?;
    a.steps.retain(|s| !s.starts_with("load it:"));
    a.steps.push(LOAD_STEP.to_string());
    a.steps
        .push(format!("keep the exports of the last {keep_days} days"));
    if dry_run {
        return Ok(a);
    }
    *cfg = next;
    cfg.save()?;
    let mut done = schedule(cfg, env, false)?;
    schedule_load(env)?;
    done.steps.retain(|s| !s.starts_with("load it:"));
    done.steps.push(LOAD_STEP.to_string());
    let (h, m) = cfg.backup_at(env);
    done.finish(serde_json::json!({ "at": format!("{h:02}:{m:02}"), "keep_days": keep_days, "loaded": true }));
    Ok(done)
}

/// Loads the written agent (launchd) or timer (systemd) of `env`'s daily export into this
/// user's scheduler, replacing one loaded before.
fn schedule_load(env: &str) -> anyhow::Result<()> {
    let path = schedule_path(env).ok_or_else(|| anyhow::anyhow!("no HOME"))?;
    if cfg!(target_os = "macos") {
        let uid = crate::ctx::command("id").arg("-u").output()?;
        let uid = String::from_utf8_lossy(&uid.stdout).trim().to_string();
        anyhow::ensure!(!uid.is_empty(), "this user's id could not be read");
        // a schedule loaded before is replaced (not loaded yet: this fails, and that is fine)
        let _ = crate::ctx::command("launchctl")
            .args(["bootout", &format!("gui/{uid}/{}", schedule_label(env))])
            .output();
        let out = crate::ctx::command("launchctl")
            .args([
                "bootstrap",
                &format!("gui/{uid}"),
                &path.display().to_string(),
            ])
            .output()?;
        anyhow::ensure!(
            out.status.success(),
            "the scheduler did not take the daily export: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    } else {
        let reload = crate::ctx::command("systemctl")
            .args(["--user", "daemon-reload"])
            .output()?;
        anyhow::ensure!(
            reload.status.success(),
            "the scheduler did not read the daily export: {}",
            String::from_utf8_lossy(&reload.stderr).trim()
        );
        let timer = format!("{}.timer", schedule_unit(env));
        let out = crate::ctx::command("systemctl")
            .args(["--user", "enable", "--now", &timer])
            .output()?;
        anyhow::ensure!(
            out.status.success(),
            "the scheduler did not start the daily export: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
