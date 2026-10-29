//! The control database's daily export, made on the server (B10). Turso holds the accounts, the
//! payments, the tax journal and the cluster maps; Turso keeps replicas of its own, and this is
//! the copy that does not depend on Turso the company. Until now only the operator's computer
//! made it (`azctl backup export --offsite` on a timer there), so a computer that was off, asleep
//! or gone left the control plane without a fresh copy and nothing said so.
//!
//! The server that leads its metadata group makes it, as its copier does the off-site copy: once
//! a day it reads every table (`azlin_proto::backup`, the format `azctl backup` reads), compresses
//! it, encrypts it to the secrets repo's age recipients (node.toml `[offsite] recipients`), and
//! puts it into the off-site copy as `backups/turso-<env>-<date>.azlb`, beside the operator's own
//! exports; exports older than node_config's [`KEEP_DAYS_KEY`] go, the newest always stays. The
//! server cannot open what it made: the operator's identity does (`azctl backup drill --from`,
//! `backup restore --from`).
//!
//! When it succeeded it writes `service_status('turso-export')` with the export's time; the
//! watcher pages `backup-stale` when that is more than 26 hours old. A server whose export fails
//! and never succeeded writes the row with 0, so the page opens at once; each new reason is a
//! `backup_export` warning. Several metadata groups lead on several servers: each reads the row
//! first, and only an export older than a day is made again.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::backup::{self, Export, OFFSITE_DIR};
use azlin_proto::hrana::{Client, HttpPost, Stmt, Value};
use azlin_proto::node_toml::OffsiteToml;
use bytes::Bytes;

use super::offsite::{self, DavClient};
use super::Node;
use crate::util::now;

/// An export is made again once the last one is this old.
pub const EVERY_SECS: i64 = 86_400;
/// node_config's key for the days older exports stay in the copy ([`KEEP_DAYS`] when unset); the
/// operator's `envs.<env>.backup_keep_days` is the same for the exports AzCtl makes.
pub const KEEP_DAYS_KEY: &str = "backup_keep_days";
/// The days older exports stay in the copy by default (the operator's default too).
pub const KEEP_DAYS: u32 = 30;
/// The `service_status` row of the export.
pub const SERVICE: &str = azlin_proto::watcher::SERVICE_TURSO_EXPORT;
/// How long after the start the first look waits: the boot settles, the leader is known.
const FIRST: Duration = Duration::from_secs(120);
/// The pause between two looks when nothing was due.
const CHECK: Duration = Duration::from_secs(600);
/// The pause after a failed export: four tries before `backup-stale` pages.
const AFTER_ERROR: Duration = Duration::from_secs(1800);

/// What the export needs from node.toml's `[offsite]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The environment the file is named for.
    pub env: String,
    /// The age recipients it is encrypted to.
    pub recipients: Vec<[u8; 32]>,
    /// The days older exports stay.
    pub keep_days: u32,
}

/// The plan `[offsite]` makes, or why there is none (which pages: the export cannot run).
pub fn plan_of(cfg: &OffsiteToml, keep_days: u32) -> Result<Plan, String> {
    if cfg.url.is_none() {
        return Err("no [offsite] url in node.toml: the export has nowhere to go".into());
    }
    let env = cfg
        .env
        .clone()
        .filter(|e| backup::plain_env(e))
        .ok_or("no env (a plain name) in node.toml's [offsite]: write it with `azctl node provision` or `server add`")?;
    if cfg.recipients.is_empty() {
        return Err("no recipients in node.toml's [offsite]: the export is encrypted to the secrets repo's (`azctl node provision` or `server add` write them)".into());
    }
    let recipients = cfg
        .recipients
        .iter()
        .map(|r| azlin_proto::age::parse_recipient(r).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Plan {
        env,
        recipients,
        keep_days: keep_days.max(1),
    })
}

/// Whether an export is due at `now` after the last one at `last` (none: never made; 0: never
/// succeeded).
pub fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|t| now.saturating_sub(t) >= EVERY_SECS)
}

/// The export as the file the copy keeps: JSON, brotli as `azctl backup` compresses it, then
/// encrypted to `recipients` (an age v1 file `azctl backup drill --from` opens).
pub fn seal(e: &Export, recipients: &[[u8; 32]]) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(e).map_err(|e| e.to_string())?;
    if json.len() as u64 > backup::MAX_EXPORT_BYTES {
        return Err(format!(
            "the export is {} bytes, more than {}",
            json.len(),
            backup::MAX_EXPORT_BYTES
        ));
    }
    let mut packed = Vec::new();
    {
        let mut w = brotli::CompressorWriter::new(&mut packed, 4096, 9, 22);
        w.write_all(&json).map_err(|e| e.to_string())?;
    }
    azlin_proto::age::encrypt(recipients, &packed).map_err(|e| e.to_string())
}

/// What one export did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    /// The file's name in the copy's `backups/`.
    pub name: String,
    pub tables: usize,
    pub rows: usize,
    /// The encrypted file's size.
    pub bytes: usize,
    /// The older exports deleted from the copy.
    pub pruned: Vec<String>,
}

/// Reads the control database `db`, seals it and puts it into the copy `dav` at `now`, then
/// deletes the exports `plan` no longer keeps. The upload goes to a name of its own first and
/// takes the export's place once whole, so a broken one never stands as an export.
pub async fn export_to<H: HttpPost>(
    db: &Client<H>,
    dav: &DavClient,
    plan: &Plan,
    now: i64,
) -> Result<Done, String> {
    let e = backup::read_export(db, &plan.env, now)
        .await
        .map_err(|e| format!("the control database: {e}"))?;
    let (tables, rows) = (e.tables.len(), e.tables.iter().map(|t| t.rows.len()).sum());
    let recipients = plan.recipients.clone();
    let sealed = tokio::task::spawn_blocking(move || seal(&e, &recipients))
        .await
        .map_err(|e| e.to_string())??;
    let bytes = sealed.len();
    let shown = offsite::shown_url(dav.target());
    let target = |e: offsite::DavError| format!("the off-site target {shown}: {e}");
    dav.ready().await.map_err(target)?;
    let name = backup::file_name(&plan.env, now);
    let at = format!("{OFFSITE_DIR}{name}");
    let part = format!("{at}.part");
    dav.put_bytes(&part, Bytes::from(sealed))
        .await
        .map_err(target)?;
    dav.rename(&part, &at).await.map_err(target)?;
    // an export that is there counts even when the old ones could not go: the next one tries again
    let mut pruned = Vec::new();
    match dav.list(OFFSITE_DIR).await {
        Ok(names) => {
            for n in backup::expired(&plan.env, &names, now, plan.keep_days) {
                match dav.delete(&format!("{OFFSITE_DIR}{n}")).await {
                    Ok(()) => pruned.push(n),
                    Err(e) => {
                        log::warn!(target: "azlin::backup_export", "{OFFSITE_DIR}{n} stays until the next export: {e}")
                    }
                }
            }
        }
        Err(e) => {
            log::warn!(target: "azlin::backup_export", "the old exports stay until the next export: {e}")
        }
    }
    Ok(Done {
        name,
        tables,
        rows,
        bytes,
        pruned,
    })
}

/// When the last export succeeded (`service_status`); none when no server ever tried, 0 while
/// every try failed.
pub async fn last_export<H: HttpPost>(db: &Client<H>) -> Result<Option<i64>, String> {
    let r = db
        .query(
            "select reported_at from service_status where service = ?",
            vec![Value::Text(SERVICE.into())],
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(r.first().and_then(|r| r.opt_i64("reported_at")))
}

/// The row of an export made at `at`.
pub fn succeeded(at: i64) -> Stmt {
    azlin_proto::watcher::service_stmt(SERVICE, at, None)
}

/// The row of an exporter that never succeeded: 0, written only where no row is, so a success
/// before stays as it is (and ages into `backup-stale` on its own).
pub fn never_succeeded() -> Stmt {
    Stmt::new(
        "insert or ignore into service_status(service, reported_at, token_until) values(?, 0, null)",
        vec![Value::Text(SERVICE.into())],
    )
}

/// The days node_config keeps the exports, else [`KEEP_DAYS`].
fn keep_days(node: &Node) -> u32 {
    node.control
        .get()
        .config(KEEP_DAYS_KEY)
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|d| *d > 0)
        .unwrap_or(KEEP_DAYS)
}

/// One export of the control database by this server, its client from node.toml.
async fn export_once<H: HttpPost>(node: &Node, db: &Client<H>, at: i64) -> Result<Done, String> {
    let plan = plan_of(&node.cfg.offsite, keep_days(node))?;
    let http = offsite::http_client(&node.cfg.offsite, Some(&node.dns))?;
    let dav = DavClient::new(&node.cfg.offsite, http)?;
    export_to(db, &dav, &plan, at).await
}

/// The leader's daily export: it looks every ten minutes whether one is due, and after a failure
/// tries again in half an hour. Each new reason it fails for is one `backup_export` warning; a
/// success after failures says so.
pub async fn export_loop(node: Arc<Node>) {
    let mut said = String::new();
    let mut pause = FIRST;
    loop {
        tokio::time::sleep(pause).await;
        pause = CHECK;
        let draining = node.draining.load(std::sync::atomic::Ordering::Relaxed);
        if !offsite::copier_may_run(draining, node.raft.is_leader().await, node.control.removed())
        {
            continue;
        }
        let Some(db) = node.control.client() else {
            return;
        };
        let at = now();
        let last = match last_export(db).await {
            Ok(last) => last,
            // Turso does not answer: nothing can be exported now either
            Err(e) => {
                log::warn!(target: "azlin::backup_export", "the last export's time: {e}");
                pause = AFTER_ERROR;
                continue;
            }
        };
        if !due(last, at) {
            continue;
        }
        match export_once(&node, db, at).await {
            Ok(done) => {
                if let Err(e) = db.execute_many(&[succeeded(at)]).await {
                    log::warn!(target: "azlin::backup_export", "service_status not written: {e}");
                }
                let again = if said.is_empty() { "" } else { " again" };
                super::status::status_event(
                    "backup_export",
                    format!(
                        "the control database went off site{again}: {} ({} tables, {} rows, {} bytes encrypted){}",
                        done.name,
                        done.tables,
                        done.rows,
                        done.bytes,
                        if done.pruned.is_empty() {
                            String::new()
                        } else {
                            format!("; {} older exports deleted", done.pruned.len())
                        }
                    ),
                );
                said.clear();
            }
            Err(e) => {
                if e != said {
                    crate::event!(
                        log::Level::Warn,
                        "backup_export",
                        "the daily export of the control database failed: {e}"
                    );
                    said = e;
                }
                if let Err(e) = db.execute_many(&[never_succeeded()]).await {
                    log::warn!(target: "azlin::backup_export", "service_status not written: {e}");
                }
                pause = AFTER_ERROR;
            }
        }
    }
}

#[cfg(test)]
#[path = "turso_export_tests.rs"]
mod tests;
