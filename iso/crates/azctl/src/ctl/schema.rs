//! The control database's schema version (M51), checked whenever azctl (the CLI, and the AzCtl GUI
//! through the library) connects: a database of another schema never meets this build's SQL.
//!
//! - the same version: go on;
//! - no tables at all (never set up): the local stack's is set up from control.sql; a trial or
//!   live one is refused as not set up, pointing at Setup, whose `schema apply` sets it up
//!   ([`gate_for_apply`]);
//! - newer than this build knows: refused ("update first"), nothing is read or written;
//! - older, on the local stack (`dev`): rebuilt from control.sql, the old file kept beside the
//!   stack's state as `data.sqlite.old-<version>` ([`rebuild`]);
//! - older, on trial or live: the numbered steps of `schema/migrations/NNN.sql` after its
//!   version, each in a transaction, then control.sql's additive apply ([`migrate`]). A step
//!   this build lacks refuses before any runs.
//!
//! The version is [`VERSION`], in `schema_meta` (Turso has no `pragma user_version` to write).
//! [`SCHEMA_SHA256`] pins control.sql at [`SCHEMA_SHA256_AT`]: changing it fails a test until the
//! version is bumped and a migration for it added; then `UPDATE_PINS=1` writes the new hash
//! (`repin`; never by hand: iso/docs/TESTING.md "Pins").
//!
//! The token server and the nodes read the database without this check, on purpose: they run
//! older builds while a rollout moves through them (the database first), and control.sql only
//! ever adds (§7.7 rule 1), so an older reader of a newer schema works. azctl alone migrates.

use std::path::PathBuf;
use std::sync::Mutex;

use azlin_proto::hrana::{split_sql, table_of, HranaError, Stmt};

use super::control::{Ctl, SCHEMA_SQL};

/// The schema this build writes and expects. Bump it with every change of control.sql, add
/// `schema/migrations/<VERSION as 3 digits>.sql` (what a database of the version before needs
/// beyond control.sql's additive apply; a comment alone when nothing), then regenerate the pin
/// ([`SCHEMA_SHA256`], `UPDATE_PINS=1`).
pub const VERSION: i64 = 7;

/// SHA-256 of control.sql's statements ([`schema_hash`]: comments do not count), written by the
/// test `rf12_pin_control_sql_schema_hash` under `UPDATE_PINS=1`, never by hand.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256: &str = "2987c266e834fb2f55609556678a7402a5dae80a00f303015f55ad7f30bb3644";

/// The [`VERSION`] [`SCHEMA_SHA256`] was made at: a changed control.sql is pinned only at a higher
/// version (`repin`, in the tests), so no change gets its pin without its version and migration.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_AT: i64 = 7;

/// The numbered steps: version `n` is what a database at `n - 1` runs to get there.
pub const STEPS: &[(i64, &str)] = &[
    (1, include_str!("../../../../schema/migrations/001.sql")),
    (2, include_str!("../../../../schema/migrations/002.sql")),
    (3, include_str!("../../../../schema/migrations/003.sql")),
    (4, include_str!("../../../../schema/migrations/004.sql")),
    (5, include_str!("../../../../schema/migrations/005.sql")),
    (6, include_str!("../../../../schema/migrations/006.sql")),
    (7, include_str!("../../../../schema/migrations/007.sql")),
];

/// What a database says about its schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// No tables yet: `schema apply` makes them.
    Empty,
    /// Its `schema_meta` version; 0: tables from before versions.
    At(i64),
}

/// What azctl does with a database it [`Found`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Go,
    Older(i64),
    Newer(i64),
}

/// The verdict on `found` for a build of schema `ours`.
pub fn verdict(found: Found, ours: i64) -> Verdict {
    match found {
        Found::Empty => Verdict::Go,
        Found::At(v) if v == ours => Verdict::Go,
        Found::At(v) if v < ours => Verdict::Older(v),
        Found::At(v) => Verdict::Newer(v),
    }
}

/// The steps a database at `from` runs to reach [`VERSION`], in order; the first one missing is
/// an error that names it.
pub fn steps_after(
    from: i64,
    steps: &[(i64, &'static str)],
    to: i64,
) -> Result<Vec<&'static str>, String> {
    ((from + 1)..=to)
        .map(|n| {
            steps
                .iter()
                .find(|(v, _)| *v == n)
                .map(|(_, sql)| *sql)
                .ok_or_else(|| {
                    format!(
                        "this azctl has no migration from schema version {} to {n} (schema/migrations/{n:03}.sql); nothing was changed: use an azctl that has it",
                        n - 1
                    )
                })
        })
        .collect()
}

/// The statement that records [`VERSION`] once control.sql applied: never lowers it.
pub fn record_version(now: i64) -> Stmt {
    Stmt::new(
        "insert into schema_meta(id, version, applied_at) values(1, ?, ?) \
         on conflict(id) do update set version = excluded.version, applied_at = excluded.applied_at \
         where excluded.version > schema_meta.version",
        azlin_proto::args![VERSION, now],
    )
}

/// What `UPDATE_PINS=1` does with the schema pin: control.sql hashing to `now` at `version`, the
/// pin `pinned` made at version `at`. `None`: the pin holds. `Some`: the new pin `(version, now)`.
/// An error: why it cannot be repinned - control.sql changed and the version did not (bump it and
/// add its migration first), or the version went down.
#[cfg(test)]
pub fn repin(
    at: i64,
    pinned: &str,
    version: i64,
    now: &str,
) -> Result<Option<(i64, String)>, String> {
    if version == at && pinned == now {
        return Ok(None);
    }
    if version < at {
        return Err(format!(
            "schema::VERSION is {version}, below the version {at} SCHEMA_SHA256 was made at: a version never goes down"
        ));
    }
    if version == at {
        let next = version + 1;
        return Err(format!(
            "control.sql's statements changed (they hash to {now}), but schema::VERSION is still {version}, the version SCHEMA_SHA256 was made at: bump VERSION to {next}, add schema/migrations/{next:03}.sql (what a database of version {version} needs beyond control.sql's additive apply; a comment when nothing) and its line in STEPS, then regenerate the pin: {}",
            azlin_proto::pins::REGENERATE
        ));
    }
    Ok(Some((version, now.to_string())))
}

/// SHA-256 of a schema's statements as `schema apply` runs them ([`split_sql`]: `--` comments,
/// line ends and the space around statements left out), hex: a comment changes no version.
#[cfg_attr(not(test), allow(dead_code))]
pub fn schema_hash(sql: &str) -> String {
    azlin_proto::hex(&azlin_proto::sha256(split_sql(sql).join(";\n").as_bytes()))
}

/// The refusal of a database this build must not touch: an error the CLI and AzCtl show as the
/// control database's (`refused`, peer control_db), its message in plain words.
#[derive(Debug)]
pub struct Mismatch(pub String);

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Mismatch {}

/// A trial or live control database without tables: shown as the control database's
/// `not_configured` (AzCtl: "not set up yet", with Setup).
#[derive(Debug)]
pub struct NotSetUp(pub String);

impl std::fmt::Display for NotSetUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotSetUp {}

/// The last rebuild or migration of this process, for AzCtl's banner ([`take_notice`]).
static NOTICE: Mutex<Option<Gated>> = Mutex::new(None);

/// The rebuild or migration since the last call (AzCtl shows it once).
pub fn take_notice() -> Option<Gated> {
    NOTICE.lock().unwrap_or_else(|p| p.into_inner()).take()
}

fn notice(text: String, done: &Gated) {
    say!("{text}");
    *NOTICE.lock().unwrap_or_else(|p| p.into_inner()) = Some(done.clone());
}

/// What [`gate`] did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Gated {
    Ready,
    Migrated { from: i64 },
    Rebuilt { from: i64, kept: PathBuf },
}

/// What `ctl`'s database says about its schema.
pub async fn found(ctl: &Ctl) -> anyhow::Result<Found> {
    match ctl
        .client
        .query("select version from schema_meta where id = 1", vec![])
        .await
    {
        Ok(rows) if !rows.is_empty() => {
            return Ok(Found::At(
                rows.iter().next().map(|r| r.i64("version")).unwrap_or(0),
            ))
        }
        Ok(_) => {}
        Err(HranaError::Stmt(msg, _)) if msg.contains("no such table") => {}
        Err(e) => return Err(e.into()),
    }
    let tables = ctl
        .client
        .query(
            "select count(*) as n from sqlite_master where type = 'table' and name = 'blocks'",
            vec![],
        )
        .await?;
    let n = tables.iter().next().map(|r| r.i64("n")).unwrap_or(0);
    Ok(if n == 0 { Found::Empty } else { Found::At(0) })
}

/// The check every connect runs (see the module): go on, set up, refuse, migrate or rebuild.
pub async fn gate(ctl: &Ctl) -> anyhow::Result<Gated> {
    gate_with(ctl, false).await
}

/// [`gate`] for `schema apply` (the CLI's, Setup's): a trial or live database without tables
/// goes on, since that is what sets it up.
pub async fn gate_for_apply(ctl: &Ctl) -> anyhow::Result<Gated> {
    gate_with(ctl, true).await
}

async fn gate_with(ctl: &Ctl, applying: bool) -> anyhow::Result<Gated> {
    let found = found(ctl).await?;
    let local = super::dev::is_dev(&ctl.env);
    if found == Found::Empty {
        if local {
            ctl.apply_schema().await?;
            ctl.apply_migrations().await?;
            say!("the local control database had no tables: set up from control.sql (schema {VERSION})");
            return Ok(Gated::Ready);
        }
        if !applying {
            return Err(anyhow::Error::new(NotSetUp(format!(
                "the control database {} is not set up yet (no tables): Setup's Apply the schema, or `azctl schema apply`, sets it up",
                ctl.url
            ))));
        }
    }
    match verdict(found, VERSION) {
        Verdict::Go => Ok(Gated::Ready),
        Verdict::Newer(v) => Err(anyhow::Error::new(Mismatch(format!(
            "this database was made by a newer AzCtl/azctl (schema version {v}; this one knows {VERSION}): update AzCtl/azctl first; nothing was read or changed"
        )))),
        Verdict::Older(v) if local => rebuild(ctl, v).await,
        Verdict::Older(v) => migrate(ctl, v).await,
    }
}

/// An older trial or live database: the steps after `from` (each in a transaction, after
/// control.sql's tables and columns so a step may fill a new column), then control.sql applied
/// whole, which records [`VERSION`]. A failure leaves the version as it was: the next connect
/// runs the steps again (each written so a second run changes nothing).
pub async fn migrate(ctl: &Ctl, from: i64) -> anyhow::Result<Gated> {
    let steps = steps_after(from, STEPS, VERSION).map_err(|e| anyhow::Error::new(Mismatch(e)))?;
    let tables: Vec<Stmt> = split_sql(SCHEMA_SQL)
        .into_iter()
        .filter(|s| table_of(s).is_some())
        .map(|s| Stmt::new(s, vec![]))
        .collect();
    for chunk in tables.chunks(40) {
        ctl.client.execute_many(chunk).await?;
    }
    ctl.client.add_missing_columns(SCHEMA_SQL).await?;
    for sql in steps {
        let stmts: Vec<Stmt> = split_sql(sql)
            .into_iter()
            .map(|s| Stmt::new(s, vec![]))
            .collect();
        if !stmts.is_empty() {
            ctl.client.transaction(&stmts).await?;
        }
    }
    ctl.apply_schema().await?;
    ctl.apply_migrations().await?;
    let done = Gated::Migrated { from };
    notice(
        format!("the control database's schema went from version {from} to {VERSION}"),
        &done,
    );
    Ok(done)
}

/// Where the rebuild of a local database of version `from` keeps the old one: beside the
/// stack's state (a fresh `dev up` empties `sqld/`, never this), a second one with its time.
pub fn kept_path(state: &std::path::Path, from: i64, now: i64) -> PathBuf {
    let first = state.join(format!("data.sqlite.old-{from}"));
    if first.exists() {
        state.join(format!("data.sqlite.old-{from}-{now}"))
    } else {
        first
    }
}

/// A copy of the local stack's database of version `from`, kept at [`kept_path`] (SQLite's
/// `vacuum into`, which the stand-in and sqld both run); where it went.
pub async fn keep_copy(ctl: &Ctl, from: i64) -> anyhow::Result<PathBuf> {
    let kept = kept_path(&super::dev::state_dir(), from, azinit::util::now());
    let path = kept.display().to_string();
    if let Err(e) = ctl
        .client
        .execute("vacuum into ?", azlin_proto::args![path])
        .await
    {
        return Err(anyhow::Error::new(Mismatch(format!(
            "the local control database is from an older AzCtl (schema version {from}; this one knows {VERSION}) and no copy of it could be kept ({e}), so it was left as it is: wipe the local stack and start it again"
        ))));
    }
    Ok(kept)
}

/// An older database of the local stack: a copy kept ([`keep_copy`]), every table dropped,
/// control.sql applied anew. Without a copy nothing is dropped. The stack's own rows go with
/// it: its next start (`stack up`) makes the stack again ([`super::stack::resume`]).
pub async fn rebuild(ctl: &Ctl, from: i64) -> anyhow::Result<Gated> {
    let kept = keep_copy(ctl, from).await?;
    let path = kept.display().to_string();
    let objects = ctl
        .client
        .query(
            "select type, name from sqlite_master where type in ('trigger', 'view', 'table') and name not like 'sqlite_%'",
            vec![],
        )
        .await?;
    let mut drops: Vec<(u8, String)> = objects
        .iter()
        .map(|r| {
            let (kind, name) = (r.str("type"), r.str("name"));
            let order = match kind.as_str() {
                "trigger" => 0,
                "view" => 1,
                _ => 2,
            };
            (
                order,
                format!("drop {kind} if exists \"{}\"", name.replace('"', "\"\"")),
            )
        })
        .collect();
    drops.sort();
    // the foreign keys are checked at the commit, when every table is gone: dropped one by one
    // (by name), a table that rows of another reference refuses to go (SQLite holds the keys)
    let stmts: Vec<Stmt> = std::iter::once("pragma defer_foreign_keys = on".to_string())
        .chain(drops.into_iter().map(|(_, s)| s))
        .map(|s| Stmt::new(s, vec![]))
        .collect();
    if stmts.len() > 1 {
        ctl.client.transaction(&stmts).await?;
    }
    ctl.apply_schema().await?;
    ctl.apply_migrations().await?;
    let done = Gated::Rebuilt { from, kept };
    notice(
        format!(
            "The local database was rebuilt for this version (schema {VERSION}); the old one (schema {from}) is kept as {path}"
        ),
        &done,
    );
    Ok(done)
}

#[cfg(test)]
#[path = "schema_tests.rs"]
pub(crate) mod tests;
