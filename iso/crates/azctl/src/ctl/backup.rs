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
//! - `backup restore --from F --into-env <env> [--force]`: loads it into the environment's control
//!   database (a new, empty one, or one only `schema apply` set up; one that holds rows needs
//!   `--force`). In live its audit row is written after the restore, on the trail it brought back.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use azlin_proto::control::Node;
use azlin_proto::hrana::{Client, HttpPost, Stmt, StmtKind, Value};
use azlin_proto::units::{ByteSize, Days};
use serde::{Deserialize, Serialize};

#[cfg(test)]
use super::command_spec;
use super::control::Ctl;
use super::daily::{self, ScheduleFiles};
use super::operation::Operation;
use super::signed::{Signed, SignedBy};

// the format and the reading of the tables are shared with the server's own daily export
pub use azlin_proto::backup::{
    digest, expired, export_day, file_name, part_name, quote_ident, restore_pages, stale_parts,
    Export, TableDump, FORMAT, MAX_EXPORT_BYTES,
};

/// The tables a database holds rows in when it was only set up, not used (X-DELTA-OPS-CMD-7):
/// `schema apply` writes the schema's version into `schema_meta`; an operator's audit row
/// (`live <command>`) goes into `rollout_log` and registers the operator's audit key in
/// `operator_keys`; and the restore itself takes its lease (`leases`: the command's admission takes
/// its [`super::operation::OpKind::Restore`] before the restore counts what the target holds, and
/// counted its own row
/// as data, so a database `schema apply` made refused the typed restore without `--force`:
/// X-DELTA-NODE2-10). They hold no data of the control plane: a restore into a database whose only
/// rows are these is a restore into a fresh one, and needs no `--force` (which is the one guard
/// against an old export written over a database in use).
pub const SETUP_TABLES: [&str; 4] = ["schema_meta", "rollout_log", "operator_keys", "leases"];

/// The table whose rows stay out of a restore: where the databases lie is a fact of the environment that the rows are written into, and not
/// of the one that the backup is of. A restore puts every table where its own azctl looks for it.
const NOT_RESTORED: &str = "moved_databases";

/// The table whose rows a restore never replaces: the audit trail is append-only, and an
/// `insert or replace` takes no delete trigger's refusal.
const APPEND_ONLY: &str = "rollout_log";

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
        json.len() as u64 <= MAX_EXPORT_BYTES.get(),
        "the export is {} bytes, more than {MAX_EXPORT_BYTES}",
        json.len(),
        MAX_EXPORT_BYTES = MAX_EXPORT_BYTES.get()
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
    decode_capped(bytes, MAX_EXPORT_BYTES.get())
}

/// [`decode`] with `cap` in place of [`MAX_EXPORT_BYTES`]: a stream that inflates past it is
/// refused after `cap + 1` bytes, never read to its end.
pub fn decode_capped(bytes: &[u8], cap: u64) -> anyhow::Result<Export> {
    let mut json = Vec::new();
    brotli::Decompressor::new(bytes, 4096)
        .take(cap.saturating_add(1))
        .read_to_end(&mut json)?;
    anyhow::ensure!(
        json.len() as u64 <= cap,
        "the export is larger than {cap} bytes"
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
    let strange = azlin_proto::backup::strange_tables(&ctl.client).await?;
    if !strange.is_empty() {
        say!(
            "not in the backup, since they are no tables of ours: {}",
            strange.join(", ")
        );
    }
    let e = azlin_proto::backup::read_export(&ctl.client, env, now).await?;
    let rows: usize = e.tables.iter().map(|t| t.rows.len()).sum();
    log::info!("backup: {} tables, {rows} rows", e.tables.len());
    Ok(e)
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

/// An export of which every row belongs to a table and to columns of this program: the only thing
/// that gets loaded, into a database in memory or into the control database.
///
/// The file is data. It says "these rows are of the table `nodes`", and the table comes from this
/// program's own schema. A file that names a table or a column we do not have is refused as a whole.
#[derive(Debug, Clone)]
pub struct Loadable {
    export: Export,
    /// The statements that make the tables.
    schema: &'static str,
}

impl std::ops::Deref for Loadable {
    type Target = Export;

    fn deref(&self) -> &Export {
        &self.export
    }
}

/// `export` for the tables of this program.
///
/// # Errors
/// It names a table or a column that is none of ours, or has a row of another length.
pub fn loadable(export: Export) -> anyhow::Result<Loadable> {
    loadable_in(export, azlin_proto::schema::all())
}

fn loadable_in(export: Export, schema: &'static str) -> anyhow::Result<Loadable> {
    let refused = |what: String| super::out::err(super::out::REFUSED, format!("the backup {what}"));
    let db = own_database(schema)?;
    let mut columns = db.prepare("select name from pragma_table_info(?1)")?;
    for t in &export.tables {
        let ours: Vec<String> = columns
            .query_map([&t.name], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let shown = |name: &str| azlin_proto::scrub::visible(name);
        if ours.is_empty() {
            return Err(refused(format!(
                "names {:?}, which is not one of our tables",
                shown(&t.name)
            )));
        }
        if let Some(c) = t.cols.iter().find(|c| !ours.contains(c)) {
            return Err(refused(format!(
                "names the column {:?} of {}, which this version of azctl does not have",
                shown(c),
                t.name
            )));
        }
        if let Some(row) = t.rows.iter().find(|row| row.len() != t.cols.len()) {
            return Err(refused(format!(
                "has a row of {} with {} values for {} columns",
                t.name,
                row.len(),
                t.cols.len()
            )));
        }
    }
    drop(columns);
    Ok(Loadable { export, schema })
}

/// An empty database in memory with the tables of `schema`. It opens no file, whatever statement it
/// is given: the number of files that may be attached to it is 0.
fn own_database(schema: &str) -> anyhow::Result<rusqlite::Connection> {
    let db = rusqlite::Connection::open_in_memory()?;
    db.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    // a reference that the database held dangling itself is loaded as it was: the drill names it
    db.execute_batch("pragma foreign_keys = off")?;
    db.execute_batch(schema)?;
    Ok(db)
}

/// A backup file, opened: what it holds, and the key that signed it.
#[derive(Debug, Clone)]
pub struct Opened {
    export: Loadable,
    maker: String,
}

impl std::ops::Deref for Opened {
    type Target = Loadable;

    fn deref(&self) -> &Loadable {
        &self.export
    }
}

/// Opens `file`, a decrypted backup.
///
/// # Errors
/// It has no good signature, is no export, or names tables that are none of ours.
pub fn open(file: &[u8]) -> anyhow::Result<Opened> {
    let (maker, packed) = azlin_proto::backup::signed_by(file)
        .map_err(|why| super::out::err(super::out::REFUSED, why))?;
    Ok(Opened {
        export: loadable(decode(packed)?)?,
        maker,
    })
}

/// Who made a backup that this computer did not make. Its text is what a person reads before he
/// says that he means this backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherMaker {
    /// The short name of the key that signed the backup: a restore takes the backup when it is
    /// given this name.
    pub key: String,
    /// The environment of the backup, as the backup says it. A restore may write it into another one.
    env: String,
    who: Who,
}

/// What this computer can say about the key that signed a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Who {
    /// It is the key of our server of this name: our token master signed the server's row.
    OurServer(String, Since),
    /// The backup gives it to a server of this name, and nothing proves that.
    NamedOnly(String),
    /// No server in the backup has it.
    Nobody,
}

/// What this computer remembers of a server of ours since its row was signed. A server that was thrown
/// out still has its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Since {
    /// No removal.
    NotRemoved,
    Removed,
    /// The memory could not be read.
    NotKnown,
}

impl std::fmt::Display for OtherMaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "this computer did not make the backup of {}: it is signed by ",
            self.env
        )?;
        match &self.who {
            Who::OurServer(name, Since::NotRemoved) => write!(
                f,
                "the server {name}, whose row in the backup has our signature"
            )?,
            Who::OurServer(name, Since::Removed) => write!(
                f,
                "the server {name}, which was removed since, so whoever has its key may have made the backup"
            )?,
            Who::OurServer(name, Since::NotKnown) => write!(
                f,
                "the server {name}, whose row in the backup has our signature, but whether it was removed since is not known, because this computer's memory of the servers does not read"
            )?,
            Who::NamedOnly(name) => write!(
                f,
                "a key that the backup gives to a server {name}, but no token master of this computer signed that row, so anybody may have made the backup"
            )?,
            Who::Nobody => write!(f, "a key that this computer does not know")?,
        }
        write!(f, " (key {}). A restore writes all of its rows.", self.key)
    }
}

/// A backup that a restore may write: this computer made it, or the person named its maker.
#[derive(Debug, Clone)]
pub struct Restorable(Loadable);

impl std::ops::Deref for Restorable {
    type Target = Loadable;

    fn deref(&self) -> &Loadable {
        &self.0
    }
}

impl Opened {
    /// Who made the backup, when it was not this computer.
    ///
    /// # Errors
    /// The backup names no environment, or the keychain could not be read.
    pub fn other_maker(&self) -> anyhow::Result<Option<OtherMaker>> {
        anyhow::ensure!(
            azlin_proto::backup::plain_env(&self.env),
            "the backup names no environment"
        );
        let own = super::audit::audit_key_held(&self.env)?;
        if own.is_some_and(|k| k.pubkey == self.maker) {
            return Ok(None);
        }
        Ok(Some(OtherMaker {
            key: super::audit::key_id(&self.maker),
            env: self.env.clone(),
            who: self.who()?,
        }))
    }

    /// Whose key signed the backup. The backup names the server itself, and whoever wrote the file
    /// wrote that too; the signature on the row of the server covers its name and its key.
    fn who(&self) -> anyhow::Result<Who> {
        let ours = super::signed::servers_of(&self.export)?;
        if let Some(server) = ours.iter().find(|n| n.sign_pubkey == self.maker) {
            let removed =
                super::seen::Memory::of(&self.env).read(|seen| seen.was_removed(server.id));
            // These are only words. A restore that needs the memory ends with the reason why it does
            // not read (`Ctl::can_take`).
            let since = match removed {
                Ok(false) => Since::NotRemoved,
                Ok(true) => Since::Removed,
                Err(_) => Since::NotKnown,
            };
            return Ok(Who::OurServer(server.name.clone(), since));
        }
        Ok(self.server().map_or(Who::Nobody, Who::NamedOnly))
    }

    /// The backup for a restore. One that this computer made needs no question. Every other one is
    /// taken only when `named` is the short name of its maker's key: whoever holds the keys of the
    /// off-site store can put a file there, and a restore writes its prices, drives and accounts.
    ///
    /// # Errors
    /// Somebody else made it and was not named, or [`Opened::other_maker`] could not tell.
    pub fn for_restore(self, named: Option<&str>) -> anyhow::Result<Restorable> {
        match self.other_maker()? {
            Some(other) if named != Some(other.key.as_str()) => Err(super::out::err(
                super::out::REFUSED,
                format!(
                    "{other} When this is the backup you mean: `azctl backup restore --maker {}`",
                    other.key
                ),
            )),
            Some(_) | None => Ok(Restorable(self.export)),
        }
    }

    /// The name of the server whose row in the backup has the maker's key, whoever wrote the row.
    fn server(&self) -> Option<String> {
        let nodes = self.tables.iter().find(|t| t.name == "nodes")?;
        let column = |name: &str| nodes.cols.iter().position(|c| c == name);
        let (name, key) = (column("name")?, column("sign_pubkey")?);
        let text = |row: &[serde_json::Value], at: usize| match Value::try_from_json(row.get(at)?) {
            Some(Value::Text(t)) => Some(t),
            _ => None,
        };
        let row = nodes
            .rows
            .iter()
            .find(|row| text(row, key).as_deref() == Some(self.maker.as_str()))?;
        text(row, name).map(|n| azlin_proto::scrub::visible(&n))
    }
}

/// `packed` as the file this computer seals and keeps, signed with its audit key of `env`.
pub fn signed(env: &str, packed: &[u8]) -> anyhow::Result<Vec<u8>> {
    let key = super::audit::audit_key(env)?;
    Ok(azlin_proto::backup::sign(packed, &key.signing_key()))
}

/// The export's tables in the order they load: every table after the tables its foreign keys
/// name (the export lists them by name, which puts `drive_claims` before `drives`). A table
/// that refers to itself keeps its rows' order; tables in a cycle of references keep the
/// export's order after the rest (their load then fails on the first dangling row, which is
/// what the drill is for).
pub fn load_order(e: &Loadable) -> anyhow::Result<Vec<&TableDump>> {
    let ours = own_database(e.schema)?;
    let mut needs: Vec<(usize, Vec<String>)> = Vec::with_capacity(e.tables.len());
    for (i, t) in e.tables.iter().enumerate() {
        let mut st = ours.prepare("select \"table\" from pragma_foreign_key_list(?1)")?;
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

/// The rows of an export in a database in memory, in this program's own tables.
fn loaded(e: &Loadable) -> anyhow::Result<rusqlite::Connection> {
    let db = own_database(e.schema)?;
    for t in &e.tables {
        let cols: Vec<String> = t.cols.iter().map(|c| quote_ident(c)).collect();
        let marks = vec!["?"; cols.len()].join(",");
        let sql = format!(
            "insert into {}({}) values({marks})",
            quote_ident(&t.name),
            cols.join(",")
        );
        let tx = db.unchecked_transaction()?;
        {
            let mut st = tx.prepare(&sql)?;
            for r in &t.rows {
                let vals: Vec<rusqlite::types::Value> = r.iter().map(to_sql).collect();
                st.execute(rusqlite::params_from_iter(vals))?;
            }
        }
        tx.commit()?;
    }
    Ok(db)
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
    /// The loaded export's rows that name a row of another table it does not have, per table and
    /// the table they name (`kind_refs -> kinds: 2 row(s)`): what a restore with its foreign keys
    /// enforced would refuse (TESTREVIEW27 backup_tests.rs:372). Said, not counted against `ok`:
    /// the export holds them only where the database itself did (`read_export`), and a restore
    /// gives back the database as it was.
    #[serde(default)]
    pub dangling: Vec<String>,
    /// Every table loaded and matched.
    pub ok: bool,
}

/// Loads the export into an in-memory SQLite and reads every table back: each must give the
/// digest recorded when the export was made.
pub fn drill(e: &Loadable) -> anyhow::Result<DrillReport> {
    let conn = loaded(e)?;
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
    let dangling = foreign_key_check(&conn)?;
    let ok = tables.iter().all(|t| t.matches);
    Ok(DrillReport {
        export_env: e.env.clone(),
        made_at: e.made_at,
        tables,
        dangling,
        ok,
    })
}

/// SQLite's `foreign_key_check` of a loaded export, counted per table and the table it names.
fn foreign_key_check(conn: &rusqlite::Connection) -> anyhow::Result<Vec<String>> {
    let mut st = conn.prepare("pragma foreign_key_check")?;
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut q = st.query([])?;
    while let Some(r) = q.next()? {
        let table: String = r.get(0)?;
        let parent: String = r.get(2)?;
        *counts.entry((table, parent)).or_default() += 1;
    }
    Ok(counts
        .into_iter()
        .map(|((table, parent), n)| format!("{table} -> {parent}: {n} row(s)"))
        .collect())
}

/// What the audit row of a restore says: the file's name and the moment the export was made.
#[must_use]
pub fn restore_detail(from: &std::path::Path, e: &Export) -> String {
    let name = from
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    format!("{name} (made {})", azlin_proto::time::rfc3339(e.made_at))
}

/// Restores the export, and then, in live, the command's audit row (`live backup restore`): written AFTER
/// the restore, on the trail it brought back. Written first, as the other live commands do, it
/// would have been the first row of a trail the restore then writes over (a restored row of the
/// same id), and a database without tables could not take it at all (X-DELTA-OPS-CMD-7: "the most
/// destructive live command leaves no row of its own"). The restore is done when the row is
/// tried, so a row that Turso refuses is a warning ([`Ctl::log_done`]), never an error that
/// invites a second restore. Returns the rows written and that warning.
///
/// One restore at a time ([`super::operation::OpKind::Restore`], X-AR1-7): a database that has
/// tables has a `leases` table, and two restores (or a restore beside a rollout's rows) over one
/// `--force` would interleave their `insert or replace` pages; a database without tables has
/// nothing else running against it, so it has no lease to take. The command line's and AzCtl's run
/// take the lease of the row `backup restore` by their admission and call
/// [`restore_recorded_held`]; the tests drive this standalone form, which takes it by
/// [`command_spec::within`].
#[cfg(test)]
pub async fn restore_recorded(
    ctl: &Ctl,
    e: &Restorable,
    force: bool,
    detail: &str,
) -> anyhow::Result<(u64, Option<String>)> {
    command_spec::within(
        ctl,
        "backup restore",
        RESTORE_LEASE_TARGET,
        false,
        |admitted| async move {
            let old_master = OldMaster::Needed;
            restore_recorded_held(ctl, e, force, old_master, detail, admitted.op()).await
        },
    )
    .await
}

/// What `backup restore` leases: the control database being restored. The one name the command's
/// admission and [`restore_recorded`] both take the lease on.
pub const RESTORE_LEASE_TARGET: &str = "database";

/// What a person said about the token master that signed the servers and clusters of a backup, when it
/// is not the one in this computer's keychain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OldMaster {
    /// Nothing: the restore stops, and he copies the right one first.
    Needed,
    /// It is lost, for example with the only computer that had it. The restore goes on. azctl leaves
    /// those servers and clusters out afterwards; the drives, accounts and orders are there again.
    Lost,
}

/// [`restore_recorded`] under the lease of the run that calls it (`op`: none for a database that
/// has no schema yet, which has no `leases` table to hold one in).
pub async fn restore_recorded_held(
    ctl: &Ctl,
    e: &Restorable,
    force: bool,
    old_master: OldMaster,
    detail: &str,
    op: Option<&Operation>,
) -> anyhow::Result<(u64, Option<String>)> {
    // Without any token master the check below says to copy it from the computer that has it. Here the
    // person has just said that there is none any more.
    if old_master == OldMaster::Lost && ctl.pins()?.is_empty() {
        return Err(super::out::err(
            super::out::NOT_CONFIGURED,
            format!(
                "nothing was written: this computer's keychain holds no token master for {}, and azctl needs one after the restore, also when the old one is lost. Make a new one first: `azctl init`",
                ctl.env
            ),
        ));
    }
    match (ctl.can_take(e)?, old_master) {
        (SignedBy::ThisMaster, OldMaster::Needed | OldMaster::Lost)
        | (SignedBy::AnotherMaster(_), OldMaster::Lost) => {}
        (SignedBy::AnotherMaster(none), OldMaster::Needed) => {
            return Err(super::out::err(
                super::out::REFUSED,
                format!("nothing was written: {none}: `azctl backup restore --token-master-lost`"),
            ))
        }
    }
    let written =
        restore_into_with(&ctl.client, e, force, &|| super::operation::checkpoint(op)).await?;
    ctl.take_restored().await?;
    let warning = if super::env::Env::of(&ctl.env).is_live() {
        ctl.log_done("ctl", "live backup restore", Some(detail))
            .await
    } else {
        None
    };
    Ok((written, warning))
}

/// How many rows of the export's tables `db` holds, the [`SETUP_TABLES`] left out: the one count
/// both the command line and AzCtl's restore judge "a fresh database" by (X-DELTA-OPS-CMD-7: AzCtl
/// counted every table, `schema_meta` and the audit row included, so its restore always refused;
/// and it took a count that failed for 0). A table that is not there holds no rows; a count that
/// fails otherwise is an error, except with `force`, which restores over whatever is there.
pub async fn existing_rows<H: HttpPost>(
    db: &Client<H>,
    e: &Export,
    force: bool,
) -> anyhow::Result<u64> {
    let mut existing = 0u64;
    for t in e
        .tables
        .iter()
        .filter(|t| !SETUP_TABLES.contains(&t.name.as_str()) && t.name != NOT_RESTORED)
    {
        let r = db
            .query(
                &format!("select count(*) as n from {}", quote_ident(&t.name)),
                vec![],
            )
            .await;
        // K5: a table that is not there holds no rows; a count that fails otherwise is no 0 (a
        // populated database would get an older export's rows without --force)
        let n = match r {
            Ok(rows) => match rows.first() {
                Some(row) => row.i64("n").max(0) as u64,
                None => anyhow::bail!(
                    "{}: its row count answered nothing; nothing was restored",
                    t.name
                ),
            },
            // class B (X-AR3-N6, the typed look): Absent is TRUE here, not a gap taken for "none" - the
            // target is a new, empty database (the restore makes its tables from the export's own schema,
            // just below: `create table if not exists`) or one older than the export, and a table it does
            // not have holds none of the export's rows. The question is "does the target hold rows the
            // restore would write over?", never "is the schema whole"; a populated target is still
            // refused by its other tables' counts. Only a missing TABLE counts: a column cannot be
            // missing from `count(*)`.
            Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => 0,
            Err(err) if force => {
                log::warn!("backup restore: {}: the row count failed ({err}); --force goes on", t.name);
                0
            }
            Err(err) => anyhow::bail!(
                "{}: its row count failed ({err}); nothing was restored (--force restores over whatever is there)",
                t.name
            ),
        };
        existing = existing.saturating_add(n);
    }
    Ok(existing)
}

/// Loads an export into the database `db`: our tables, then the rows a page per transaction. The
/// restore of the commands is [`restore_recorded`], which holds the lease and writes the audit row;
/// this is the load without them, for the tests.
#[cfg(test)]
pub async fn restore_into<H: HttpPost>(
    db: &Client<H>,
    e: &Restorable,
    force: bool,
) -> anyhow::Result<u64> {
    restore_into_with(db, e, force, &|| Ok(())).await
}

/// [`restore_into`] that asks `go_on` before every page of rows it writes: the restore of a run
/// that lost its lease stops between two pages (a `--force` restore of a big database is a long
/// run, ARCH28 RF22).
pub async fn restore_into_with<H: HttpPost>(
    db: &Client<H>,
    e: &Restorable,
    force: bool,
    go_on: &dyn Fn() -> anyhow::Result<()>,
) -> anyhow::Result<u64> {
    // an export this build cannot use is refused before the first write, in the sentence the
    // operator reads (X-DELTA-OPS-CMD-7: it was written first and refused by the next connect)
    if let Some(why) = super::schema::export_refusal(e) {
        anyhow::bail!(why);
    }
    let existing = existing_rows(db, e, force).await?;
    may_restore(existing, force).map_err(|e| anyhow::anyhow!(e))?;
    // the tables, their indexes and triggers, each made where it is not there yet
    db.apply_schema(e.schema).await?;
    let mut written = 0u64;
    for t in load_order(e)?
        .into_iter()
        .filter(|t| t.name != NOT_RESTORED)
    {
        let cols: Vec<String> = t.cols.iter().map(|c| quote_ident(c)).collect();
        let marks = vec!["?"; cols.len()].join(",");
        // an audit row already in the target stays as it is: a restored row of the same id is
        // dropped, not written over it (the trail is append-only; REPLACE would skip its trigger)
        let verb = if t.name == APPEND_ONLY {
            "insert or ignore"
        } else {
            "insert or replace"
        };
        let sql = format!(
            "{verb} into {}({}) values({marks})",
            quote_ident(&t.name),
            cols.join(",")
        );
        for page in restore_pages(&t.rows) {
            go_on()?;
            let stmts: Vec<Stmt> = page
                .iter()
                .map(|r| Stmt::new(sql.clone(), r.iter().map(Value::from_json).collect()))
                .collect();
            db.transaction(&stmts).await?;
            written = written.saturating_add(page.len() as u64);
        }
    }
    Ok(written)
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
) -> anyhow::Result<ScheduleFiles> {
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
    let command = daily::command(
        azctl,
        &[
            "backup",
            "export",
            "--offsite",
            "--dir",
            dir,
            "--env",
            env,
            "--yes",
        ],
    );
    let unit = schedule_unit(env);
    let log = format!("{}/{unit}.log", log_dir.trim_end_matches('/'));
    let service = format!(
        "[Unit]\nDescription=Azlin: the daily {env} export of Turso, off site (azctl backup export)\n\
         Wants=network-online.target\nAfter=network-online.target\n\n\
         [Service]\nType=oneshot\nExecStart={}\n",
        daily::exec_line(&command)
    );
    // a day the computer was off runs at its next start (Persistent)
    let timer = format!(
        "[Unit]\nDescription=Azlin: the {env} export every day at {hour:02}:{minute:02}\n\n\
         [Timer]\nOnCalendar=*-*-* {hour:02}:{minute:02}:00\nPersistent=true\n\n\
         [Install]\nWantedBy=timers.target\n"
    );
    Ok(ScheduleFiles {
        launchd: vec![daily::agent(&schedule_label(env), &command, at, &log)],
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
        let load = daily::load_agents(&agents, &files.launchd);
        (agents, files.launchd.clone(), load)
    } else {
        let agents = format!("{home}/.config/systemd/user");
        let load = daily::load_timer(&files.systemd_timer.0);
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

/// Deletes the exports of `env` in the local folder `dir` that [`expired`] names, and the staging
/// files an earlier day's export left there ([`stale_parts`]); their names.
pub fn prune_dir(
    dir: &std::path::Path,
    env: &str,
    now: i64,
    keep: Days,
) -> anyhow::Result<Vec<String>> {
    let names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    let mut gone = expired(env, &names, now, keep);
    gone.extend(stale_parts(env, &names, now));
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
    #[serde(rename = "bytes")]
    pub size: ByteSize,
    /// Where the off-site copy keeps it, when it went there.
    pub offsite: Option<String>,
    /// The older exports deleted here and off site.
    pub pruned: Vec<String>,
    pub pruned_offsite: Vec<String>,
    /// What was read back before the export counted as made (C1-7): that it loads into a database,
    /// that the file reads back as written, that the off-site copy reads back as sent. An export
    /// any of them failed for is an error, not a document.
    pub checked: Vec<String>,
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
    // opened before it is encrypted (C1-7): the packed export is in memory, so loading it into a
    // database and reading every table back costs no key - the unattended timer needs none - and
    // catches an encoder, size-cap or format fault on the day it is made, before anything is written
    loads_whole(&packed)?;
    let repo = super::secrets::repo(cfg, false)?;
    let sealed = super::secrets::encrypt(&repo, &signed(env, &packed)?)?;
    let name = file_name(env, now);
    let path = match (&o.dir, o.out) {
        (Some(d), _) => {
            std::fs::create_dir_all(d)?;
            d.join(&name)
        }
        (None, f) => f.unwrap_or_else(|| std::path::PathBuf::from(&name)),
    };
    super::config::write_private(&path, &sealed)?;
    // and read back from where it was written, before it is uploaded or anything is pruned
    let mut checked =
        vec!["the export loads into a database and every table reads back".to_string()];
    let on_disk = std::fs::read(&path).map_err(|e| {
        anyhow::anyhow!(
            "{} was written and cannot be read back: {e}",
            path.display()
        )
    })?;
    anyhow::ensure!(
        on_disk == sealed,
        "{} reads back as other bytes than were written: nothing was uploaded or pruned",
        path.display()
    );
    checked.push("the file reads back as written".into());
    let (mut offsite, mut pruned_offsite) = (None, Vec::new());
    if o.offsite {
        let (url, gone) =
            super::offsite::upload_export(cfg, env, o.to, &name, sealed.clone(), now).await?;
        offsite = Some(url);
        pruned_offsite = gone;
        checked.push("the off-site copy reads back as sent".into());
    }
    let pruned = match &o.dir {
        Some(d) => prune_dir(d, env, now, cfg.backup_keep_days(env))?,
        None => Vec::new(),
    };
    Ok(ExportDoc {
        file: path.display().to_string(),
        tables: ex.tables.len(),
        rows,
        size: ByteSize::of_len(sealed.len()),
        offsite,
        pruned,
        pruned_offsite,
        checked,
    })
}

/// Whether `packed` - an export as [`encode`] made it - decodes and loads into a database that
/// gives back every table's digest ([`drill`]): the check that needs no key. An error says what
/// failed.
fn loads_whole(packed: &[u8]) -> anyhow::Result<()> {
    let back = decode(packed)
        .map_err(|e| anyhow::anyhow!("the export does not decode ({e:#}); nothing was written"))?;
    let report = loadable(back)
        .and_then(|e| drill(&e))
        .map_err(|e| anyhow::anyhow!("the export does not load ({e:#}); nothing was written"))?;
    if !report.ok {
        let bad: Vec<&str> = report
            .tables
            .iter()
            .filter(|t| !t.matches)
            .map(|t| t.name.as_str())
            .collect();
        anyhow::bail!(
            "the export loads, but {} does not read back as it was exported; nothing was written",
            bad.join(", ")
        );
    }
    Ok(())
}

/// One export as the backups screen lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupFile {
    pub name: String,
    /// The day it was made (its first second, UTC).
    pub day: i64,
    /// Its size on this computer, when it is here.
    #[serde(rename = "bytes")]
    pub size: Option<ByteSize>,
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
    /// How long exports are kept.
    #[serde(rename = "keep_days")]
    pub keep: Days,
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
                size: Some(ByteSize::new(*bytes)),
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
                size: None,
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
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C display only: `backup status` says the daily export is installed or not; a stat that fails reads as 'not installed', a hint to install it again (idempotent)"
)]
pub fn schedule_state(cfg: &super::config::CtlConfig, env: &str) -> ScheduleState {
    let (h, m) = cfg.backup_at(env);
    ScheduleState {
        installed: schedule_path(env).is_some_and(|p| p.is_file()),
        at: format!("{h:02}:{m:02}"),
        keep: cfg.backup_keep_days(env),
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
    let ex = open(&super::secrets::decrypt(&data)?)?;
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

// ---- the export a server made, opened here (REVIEW28 B4-8) -------------------------------------------

/// How many of the copy's newest exports are looked at for one a server made (this computer's own
/// timer puts one beside them every day).
const NODE_EXPORT_LOOKS: usize = 3;

/// What opening the newest export a server made found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeExport {
    /// No server is named to export the control database (node_config `turso_export_nodes`):
    /// there is nothing to open.
    NotNamed,
    /// A server is named, and the copy holds no export this computer did not make.
    NoneYet,
    /// The newest export a server made opens with this computer's key and every table loads.
    Opened {
        name: String,
        made_at: i64,
        tables: usize,
    },
    /// It does not: another recipient set, a damaged file, an export that does not load.
    NotOpened { name: String, why: String },
    /// Not looked at: the control database, the copy or the key could not be read (why).
    Unread { why: String },
}

/// The newest export a server made, opened with this computer's age identity (B4-8). The server
/// cannot open what it made; before, nothing ever did, so a server that encrypted to a recipient
/// set the operator's key is not in left the control plane with a backup nobody could read, and
/// `backup-stale` - which counts exports, not openings - stayed green.
///
/// It lists the copy's `backups/`, and takes the newest few exports of `env` in turn: one whose
/// bytes are a file this computer's own timer wrote (the scheduled folder holds it as it is) is
/// the operator's, the first that is not is a server's. That one is downloaded, decrypted, decoded
/// and loaded into a database as `backup drill` does. Never an error: what cannot be looked at is
/// [`NodeExport::Unread`].
pub async fn node_export(cfg: &super::config::CtlConfig, env: &str, ctl: &Ctl) -> NodeExport {
    match node_export_of(cfg, env, ctl).await {
        Ok(found) => found,
        Err(e) => NodeExport::Unread {
            why: format!("{e:#}"),
        },
    }
}

async fn node_export_of(
    cfg: &super::config::CtlConfig,
    env: &str,
    ctl: &Ctl,
) -> anyhow::Result<NodeExport> {
    let named = ctl
        .client
        .query(
            "select value from node_config where key = ?",
            azlin_proto::args![azlin_proto::watcher::EXPORT_NODES_KEY],
        )
        .await?;
    let ids = named.first().map(|r| r.str("value")).unwrap_or_default();
    if ids.split(',').all(|id| id.trim().is_empty()) {
        return Ok(NodeExport::NotNamed);
    }
    let names = super::offsite::exports(cfg, env).await?;
    let mut newest: Vec<(i64, &String)> = names
        .iter()
        .filter_map(|n| export_day(env, n).map(|day| (day, n)))
        .collect();
    newest.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    for (_, name) in newest.into_iter().take(NODE_EXPORT_LOOKS) {
        let Some(bytes) = super::offsite::fetch_export(cfg, env, name, MAX_EXPORT_BYTES).await?
        else {
            continue;
        };
        // whose is it? A file of this name among this computer's own exports, byte for byte, is
        // the operator's; one that is not there, or differs (a server's of the same day replaced
        // it), is not. A file that is there and cannot be read cannot be told: that is no "not
        // ours", the proof says it was not looked at
        let local = schedule_dir(env).join(name);
        match std::fs::read(&local) {
            Ok(mine) if mine == bytes => continue,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => anyhow::bail!("{}: {e}", local.display()),
        }
        let servers = ctl.nodes(None).await?;
        return Ok(open_node_made(name, &bytes, &servers));
    }
    Ok(NodeExport::NoneYet)
}

/// A server's export `file` opened with this computer's identity and loaded, when one of our
/// `servers` signed it.
fn open_node_made(name: &str, file: &[u8], servers: &[Signed<Node>]) -> NodeExport {
    let not_opened = |why: String| NodeExport::NotOpened {
        name: name.to_string(),
        why,
    };
    // the identity is the operator's, not the file's: a keychain that cannot give it is no verdict
    // on the file
    let id = match super::secrets::identity() {
        Ok(id) => id,
        Err(e) => {
            return NodeExport::Unread {
                why: format!("{e:#}"),
            }
        }
    };
    let plain = match super::secrets::decrypt_with(&id, file) {
        Ok(p) => p,
        Err(e) => return not_opened(format!("{e:#}")),
    };
    let ex = match open(&plain) {
        Ok(ex) => ex,
        Err(e) => return not_opened(format!("it decrypts, and then: {e:#}")),
    };
    if !servers.iter().any(|n| n.sign_pubkey == ex.maker) {
        return not_opened("none of our servers signed it: somebody else put it there".to_string());
    }
    match drill(&ex) {
        Ok(r) if r.ok => NodeExport::Opened {
            name: name.to_string(),
            made_at: r.made_at,
            tables: r.tables.len(),
        },
        Ok(r) => {
            let bad: Vec<&str> = r
                .tables
                .iter()
                .filter(|t| !t.matches)
                .map(|t| t.name.as_str())
                .collect();
            not_opened(format!(
                "it loads, but {} does not read back as exported",
                bad.join(", ")
            ))
        }
        Err(e) => not_opened(format!("it decrypts and does not load: {e:#}")),
    }
}

/// [`NodeExport`] as the row `azctl check` shows (`node_export`): green when the newest export a
/// server made opens, red when it does not, amber for the rest that deserves a look.
#[must_use]
pub fn node_export_row(found: &NodeExport) -> azlin_proto::hwcheck::Row {
    use azlin_proto::hwcheck::{Level, Row};
    let row = |level: Level, title: String, detail: &str, fix: &str| Row {
        id: "node_export".to_string(),
        level,
        title,
        detail: detail.to_string(),
        fix: if level == Level::Green {
            String::new()
        } else {
            fix.to_string()
        },
    };
    match found {
        NodeExport::NotNamed => row(
            Level::Green,
            "no server is named to export the control database; nothing to open".into(),
            "node_config turso_export_nodes names no node, so only this computer's own daily export is made.",
            "",
        ),
        NodeExport::NoneYet => row(
            Level::Amber,
            "no export a server made is in the off-site copy".into(),
            "A server is named to export the control database, and the copy's newest exports are all this computer's own.",
            "`azctl logs --level warn` (kind backup_export) says why the server does not export; the alert backup-stale pages when it stays so.",
        ),
        NodeExport::Opened {
            name,
            made_at,
            tables,
        } => row(
            Level::Green,
            format!(
                "the newest export a server made opens with this computer's key: {name} ({tables} tables, made {})",
                azlin_proto::time::rfc3339(*made_at)
            ),
            "",
            "",
        ),
        NodeExport::NotOpened { name, why } => row(
            Level::Red,
            format!("the newest export a server made does not open with this computer's key: {name}"),
            &format!("{why}. The server encrypts to another set of recipients than the secrets repo's, or the file is damaged: if the control database were lost now, this copy could not bring it back."),
            "`azctl secrets add-recipient <the key that should open it>` writes the recipients the servers encrypt to; the next export is made within a day. `azctl backup drill --from <file>` shows the file's own state.",
        ),
        NodeExport::Unread { why } => row(
            Level::Amber,
            "the export a server made was not looked at".into(),
            why,
            "Run `azctl check` again; the cause is in the text above (the control database, the off-site target or this computer's age key).",
        ),
    }
}

/// The refusal of a restore whose file holds other bytes than its plan opened.
#[must_use]
pub fn changed_since_plan(file: &std::path::Path, want: &str, digest: &str) -> anyhow::Error {
    super::out::err(
        super::out::REFUSED,
        format!(
            "{} changed since its plan (SHA-256 {want}, now {digest}): plan the restore again",
            file.display()
        ),
    )
}

/// A confirmed restore names the file its plan opened and that file's SHA-256. The same name
/// holding other bytes since is refused here, before the control database is asked anything: the
/// lease of the restore comes after. A file that cannot be read is left to the restore, which says
/// why. Nothing is refused when the plan named no digest or no file.
///
/// # Errors
/// The file holds other bytes than the plan's SHA-256 names (`refused`).
pub fn refuse_changed(file: Option<&std::path::Path>, sha256: Option<&str>) -> anyhow::Result<()> {
    let (Some(file), Some(want)) = (file, sha256) else {
        return Ok(());
    };
    let Ok(data) = std::fs::read(file) else {
        return Ok(());
    };
    let digest = azlin_proto::sigv4::sha256_hex(&data);
    if want == digest {
        Ok(())
    } else {
        Err(changed_since_plan(file, want, &digest))
    }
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
    keep: Days,
    dry_run: bool,
) -> anyhow::Result<super::out::Action> {
    let keep_days = keep.get();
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
