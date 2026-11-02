//! The control database's daily export, made on the server (B10). Turso holds the accounts, the
//! payments, the tax journal and the cluster maps; Turso keeps replicas of its own, and this is
//! the copy that does not depend on Turso the company. Until now only the operator's computer
//! made it (`azctl backup export --offsite` on a timer there), so a computer that was off, asleep
//! or gone left the control plane without a fresh copy and nothing said so.
//!
//! The server(s) node_config's `turso_export_nodes` names make it: once a day each reads every
//! table (`azlin_proto::backup`, the format `azctl backup` reads), compresses it, encrypts it to
//! the secrets repo's age recipients (node.toml `[offsite] recipients`), and puts it into the
//! off-site copy as `backups/turso-<env>-<date>.azlb`, beside the operator's own exports; exports
//! older than node_config's [`KEEP_DAYS_KEY`] go, the newest always stays. The server cannot open
//! what it made, nor any export before it: the operator's identity does (`azctl backup drill
//! --from`, `backup restore --from`).
//!
//! Its own Turso token reaches only the nodes' tables (M10), so it reads with an export token: a
//! read-only token of the whole database, which the token server's upkeep mints for the named
//! nodes only, seals to each one's box key in `export_tokens` and renews like the node tokens (30
//! days). The remaining risk: a compromised export node reads the control database with it until
//! it ends (RUNBOOKS).
//!
//! A success is an info event `backup_export` (the node's own tables are all it may write); the
//! watcher pages `backup-stale` when the newest is more than 26 hours old, or there is none while
//! a node is named. Each new reason an export fails for is a `backup_export` warning. Several named
//! nodes read the newest success first, and only an export older than a day is made again.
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
use azlin_proto::hrana::{Client, HttpPost, Value};
use azlin_proto::node_toml::OffsiteToml;
use azlin_proto::units::{ByteSize, Days};
use bytes::Bytes;

use super::offsite::{self, DavClient};
use super::Node;
use crate::util::now;

/// An export is made again once the last one is this old.
pub const EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(86_400);
/// node_config's key for the days older exports stay in the copy ([`KEEP`] when unset); the
/// operator's `envs.<env>.backup_keep_days` is the same for the exports AzCtl makes.
pub const KEEP_DAYS_KEY: &str = "backup_keep_days";
/// The days older exports stay in the copy by default (the operator's default too).
pub const KEEP: Days = Days::new(30);
/// node_config's key naming the export nodes (the token server mints their export tokens).
pub const EXPORT_NODES_KEY: &str = azlin_proto::watcher::EXPORT_NODES_KEY;
/// The event kind of an export: info when it went off site, warn when it failed.
pub const EVENT_KIND: azlin_proto::events::EventKind = azlin_proto::events::EventKind::BackupExport;
/// How long after the start the first look waits: the boot settles, the control copy is read.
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
    /// How long older exports stay.
    pub keep: Days,
}

/// The plan `[offsite]` makes, or why there is none (which pages: the export cannot run).
pub fn plan_of(cfg: &OffsiteToml, keep: Days) -> Result<Plan, String> {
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
        keep: keep.max(Days::new(1)),
    })
}

/// How far ahead of this server's clock an export's stamp may be and still count: past it, a
/// clock ran ahead (the exporter's or this server's). One stamped a year ahead by a node whose
/// clock jumped would otherwise stop every node's daily export for that year, silently.
pub const STAMP_AHEAD_MAX_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3_600);

/// Whether an export is due at `now` after the last one at `last` (none: never made; 0: never
/// succeeded; stamped more than [`STAMP_AHEAD_MAX_SECS`] ahead: no export to go by).
pub fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|t| {
        t > now.saturating_add(STAMP_AHEAD_MAX_SECS.to_i64())
            || now.saturating_sub(t) >= EVERY_SECS.to_i64()
    })
}

/// The export as the file the copy keeps: JSON, brotli as `azctl backup` compresses it, then
/// encrypted to `recipients` (an age v1 file `azctl backup drill --from` opens).
pub fn seal(e: &Export, recipients: &[[u8; 32]]) -> Result<Vec<u8>, String> {
    seal_capped(e, recipients, backup::MAX_EXPORT_BYTES.get())
}

/// [`seal`] with `cap` in place of [`backup::MAX_EXPORT_BYTES`].
pub fn seal_capped(e: &Export, recipients: &[[u8; 32]], cap: u64) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(e).map_err(|e| e.to_string())?;
    if json.len() as u64 > cap {
        return Err(format!(
            "the export is {} bytes, more than {cap}",
            json.len()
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
    pub size: ByteSize,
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
    let size = ByteSize::of_len(sealed.len());
    let shown = offsite::shown_url(dav.target());
    let target = |e: offsite::DavError| format!("the off-site target {shown}: {e}");
    dav.ready().await.map_err(target)?;
    let name = backup::file_name(&plan.env, now);
    let at = format!("{OFFSITE_DIR}{name}");
    let part = format!("{OFFSITE_DIR}{}", backup::part_name(&name));
    dav.put_bytes(&part, Bytes::from(sealed))
        .await
        .map_err(target)?;
    dav.rename(&part, &at).await.map_err(target)?;
    // an export that is there counts even when the old ones could not go: the next one tries again
    let mut pruned = Vec::new();
    match dav.list(OFFSITE_DIR).await {
        Ok(names) => {
            // and what an earlier day's export left unfinished (DURABLE27 round 2)
            let stale = backup::stale_parts(&plan.env, &names, now);
            for n in backup::expired(&plan.env, &names, now, plan.keep)
                .into_iter()
                .chain(stale)
            {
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
        size,
        pruned,
    })
}

/// When the last export went off site, as of `now`: the newest info event [`EVENT_KIND`] of any
/// node not stamped more than [`STAMP_AHEAD_MAX_SECS`] ahead (none when none is on record: events
/// are kept 3 days), and the newest one stamped further ahead, if any, which [`export_loop`]
/// names: a clock runs ahead, and the exports go on by the ones before it.
pub async fn last_export<H: HttpPost>(
    db: &Client<H>,
    now: i64,
) -> Result<(Option<i64>, Option<i64>), String> {
    let r = db
        .query(
            "select max(case when at <= ? then at end) as at, \
             max(case when at > ? then at end) as ahead \
             from node_events where kind = ? and level = 'info'",
            vec![
                Value::Integer(now.saturating_add(STAMP_AHEAD_MAX_SECS.to_i64())),
                Value::Integer(now.saturating_add(STAMP_AHEAD_MAX_SECS.to_i64())),
                Value::Text(EVENT_KIND.as_str().into()),
            ],
        )
        .await
        .map_err(|e| e.to_string())?;
    let row = r.first();
    Ok((
        row.and_then(|r| r.opt_i64("at")),
        row.and_then(|r| r.opt_i64("ahead")),
    ))
}

/// Whether node_config's `value` of [`EXPORT_NODES_KEY`] names `node_id`.
pub fn named(value: Option<&str>, node_id: i64) -> bool {
    value.is_some_and(|v| {
        v.split(',')
            .filter_map(|x| x.trim().parse::<i64>().ok())
            .any(|id| id == node_id)
    })
}

/// The client the export reads with: the control plane's address and this node's export token,
/// the newest `export_tokens` row sealed to it, opened with its box key.
async fn export_client(node: &Node) -> Result<crate::util::http::ControlClient, String> {
    let control = node.control.client().ok_or("no control plane")?;
    let rows = control
        .query(
            "select sealed from export_tokens where node_id = ? order by not_after desc limit 1",
            vec![Value::Integer(node.node_id as i64)],
        )
        .await
        .map_err(|e| format!("the export token: {e}"))?;
    let sealed = rows
        .first()
        .map(|r| r.str("sealed"))
        .ok_or("no export token for this node yet: the token server's upkeep seals one within the hour after node_config turso_export_nodes names it")?;
    let box_secret = azlin_proto::keys::BoxKey(node.cfg.seed.box_secret());
    let token = super::node_token::unseal(&sealed, &box_secret)?;
    Ok(Client::new(
        control.http().clone(),
        control.base_url(),
        Some(token),
    ))
}

/// How long node_config keeps the exports, else [`KEEP`].
fn keep(node: &Node) -> Days {
    node.control
        .get()
        .config(KEEP_DAYS_KEY)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .and_then(Days::from_i64)
        .filter(|d| d.get() > 0)
        .unwrap_or(KEEP)
}

/// One export of the control database by this server: read with its export token, into the copy
/// node.toml names.
async fn export_once(node: &Node, at: i64) -> Result<Done, String> {
    let plan = plan_of(&node.cfg.offsite, keep(node))?;
    let db = export_client(node).await?;
    let http = offsite::http_client(&node.cfg.offsite, Some(&node.dns))?;
    let dav = DavClient::new(&node.cfg.offsite, http)?;
    export_to(&db, &dav, &plan, at).await
}

/// The daily export of a node node_config names: it looks every ten minutes whether one is due,
/// and after a failure tries again in half an hour. Each new reason it fails for is one
/// `backup_export` warning; a success is a `backup_export` info event, the watcher's evidence.
/// The export stamped ahead that [`export_loop`] names now, once per stamp (`said` the last one
/// named): a new stamp ahead is named, the same one again is not (TESTREVIEW27
/// turso_export_tests.rs:26).
pub fn ahead_to_name(ahead: Option<i64>, said: &mut Option<i64>) -> Option<i64> {
    let t = ahead.filter(|t| *said != Some(*t))?;
    *said = Some(t);
    Some(t)
}

pub async fn export_loop(node: Arc<Node>) {
    let mut said = String::new();
    let mut said_ahead: Option<i64> = None;
    let mut pause = FIRST;
    loop {
        tokio::time::sleep(pause).await;
        pause = CHECK;
        let draining = node.draining.load(std::sync::atomic::Ordering::Relaxed);
        let chosen = named(
            node.control.get().config(EXPORT_NODES_KEY),
            node.node_id as i64,
        );
        if !chosen || draining || node.control.removed() {
            continue;
        }
        let Some(control) = node.control.client() else {
            return;
        };
        let at = now();
        let last = match last_export(control, at).await {
            Ok((last, ahead)) => {
                // named once per stamp: the export goes on by the ones stamped before it
                if let Some(t) = ahead_to_name(ahead, &mut said_ahead) {
                    crate::event!(
                        log::Level::Warn,
                        "backup_export",
                        "an export is stamped {} s ahead of this server's clock: a clock runs ahead (the exporter's or this one's); the daily export goes by the exports stamped before it",
                        t.saturating_sub(at)
                    );
                }
                last
            }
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
        match export_once(&node, at).await {
            Ok(done) => {
                let again = if said.is_empty() { "" } else { " again" };
                super::status::status_event(
                    EVENT_KIND,
                    format!(
                        "the control database went off site{again}: {} ({} tables, {} rows, {} bytes encrypted){}",
                        done.name,
                        done.tables,
                        done.rows,
                        done.size.get(),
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
                pause = AFTER_ERROR;
            }
        }
    }
}

#[cfg(test)]
#[path = "turso_export_tests.rs"]
mod tests;
