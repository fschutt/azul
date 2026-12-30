//! An export of the control database, into the off-site copy. The database holds the accounts, the
//! payments, the tax journal and the maps of the cluster. Its provider keeps replicas, and this is the
//! copy that does not depend on the provider.
//!
//! `azctl backup export --offsite` makes it: it reads every table (`azlin_proto::backup`, the format
//! `azctl backup` reads), compresses it, encrypts it to the recipients of the secrets repository
//! (node_config's [`RECIPIENTS_KEY`], which `azctl secrets add-recipient` keeps current, or node.toml's
//! `[offsite] recipients` while there is no row) and puts it into the copy as
//! `backups/turso-<env>-<date>.azlb`. Exports older than node_config's [`KEEP_DAYS_KEY`] go, and the
//! newest always stays. `azctl backup drill --from` and `backup restore --from` open it with the
//! identity of the operator.
//!
//! A server makes none any more. For an export it had a token that reads every table, and whoever took
//! this server over had it too. A server has a token for its own tables only, and that one lies in a
//! program apart from the store ([`super::node_rows`]).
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

use azlin_proto::backup::{self, Export, OFFSITE_DIR};
use azlin_proto::hrana::{Client, HttpPost, Value};
use azlin_proto::node_toml::OffsiteToml;
use azlin_proto::sealed_file::Recipients;
use azlin_proto::units::{ByteSize, Days, NodeClock, UnixSecs};
use bytes::Bytes;
use ed25519_dalek::SigningKey;

use super::map::MayDelete;
use super::offsite::{self, DavClient};
use super::placed::{counts_anew, Trash};

/// An export is made again once the last one is this old.
pub const EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(86_400);
/// node_config's key for the days older exports stay in the copy ([`KEEP`] when unset); the
/// operator's `envs.<env>.backup_keep_days` is the same for the exports AzCtl makes.
pub const KEEP_DAYS_KEY: &str = "backup_keep_days";
/// The days older exports stay in the copy by default (the operator's default too).
pub const KEEP: Days = Days::new(30);
/// node_config's key for the recipients the export is sealed to (B4-8): the lines of the secrets
/// repo ([`Recipients::parse`]) joined by `,`. `azctl secrets add-recipient` and `remove-recipient` write it, signed like
/// every node_config row, so a recipient added after a server was provisioned reaches its next
/// export; before, node.toml's list - written once, at provisioning - was the only source, and the
/// operator who added the backup identity after a lost laptop found no node-made export that
/// identity opened.
pub const RECIPIENTS_KEY: &str = "backup_recipients";
/// node_config's key that named the servers which made exports.
pub const EXPORT_NODES_KEY: &str = azlin_proto::watcher::EXPORT_NODES_KEY;
/// The event kind of an export: info when it went off site, warn when it failed.
pub const EVENT_KIND: azlin_proto::events::EventKind = azlin_proto::events::EventKind::BackupExport;

/// What the export needs from node.toml's `[offsite]` and node_config's recipients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The environment the file is named for.
    pub env: String,
    /// The recipients it is sealed to.
    pub recipients: Recipients,
    /// How long older exports stay.
    pub keep: Days,
    /// Where the recipients came from.
    pub source: Source,
}

/// Where an export's recipients came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// node_config's [`RECIPIENTS_KEY`]: the operator's current set.
    Row,
    /// node.toml's `[offsite] recipients`: node_config holds no row (yet).
    Toml,
    /// node.toml's: the row is there and names nobody that parses, so it is not used (why).
    TomlRowUnusable(String),
}

impl Plan {
    /// What the success event says the export was encrypted to: how many, where the set came
    /// from and its short name ([`set_digest`]), which the operator compares with the repo's.
    pub fn describe(&self) -> String {
        let n = self.recipients.len();
        let set = self.recipients.digest();
        let from = match &self.source {
            Source::Row => "node_config's set".to_string(),
            Source::Toml => "node.toml's set".to_string(),
            Source::TomlRowUnusable(why) => {
                format!("node.toml's set (node_config's {RECIPIENTS_KEY} is not used: {why})")
            }
        };
        format!("{n} recipient(s), {from} {set}")
    }
}

/// The recipients of the key `lines`, each checked; the first that does not parse is the error.
fn parse_all<'a>(lines: impl Iterator<Item = &'a str>) -> Result<Recipients, String> {
    Recipients::parse(lines).map_err(|e| e.to_string())
}

/// The recipients of an export (B4-8): node_config's `row` ([`RECIPIENTS_KEY`], the repo's
/// lines joined by `,`) when it names some that parse - the operator's current set, signed - else
/// node.toml's `toml` list. A row that is there and names nobody that parses is said (the source
/// carries why) and node.toml's list is used: an export that stays encrypted to the set it had is
/// better than none, and the operator is told. Neither source naming a recipient is an error.
pub fn recipients_of(toml: &[String], row: Option<&str>) -> Result<(Recipients, Source), String> {
    let from_toml = || parse_all(toml.iter().map(String::as_str));
    let Some(row) = row.map(str::trim).filter(|r| !r.is_empty()) else {
        let keys = from_toml()?;
        if keys.is_empty() {
            return Err(format!("no recipients: node_config has no {RECIPIENTS_KEY} and node.toml's [offsite] names none (`azctl secrets add-recipient` writes the row; `azctl node provision` or `server add` write node.toml's)"));
        }
        return Ok((keys, Source::Toml));
    };
    let why = match parse_all(row.split(',')) {
        Ok(keys) if !keys.is_empty() => return Ok((keys, Source::Row)),
        Ok(_) => "it names no recipient".to_string(),
        Err(e) => e,
    };
    let keys = from_toml().map_err(|e| format!("node_config's {RECIPIENTS_KEY} is not used ({why}) and node.toml's recipients do not parse ({e})"))?;
    if keys.is_empty() {
        return Err(format!("no recipients: node_config's {RECIPIENTS_KEY} is not used ({why}) and node.toml's [offsite] names none"));
    }
    Ok((keys, Source::TomlRowUnusable(why)))
}

/// The plan `[offsite]` makes with node.toml's recipients alone, or why there is none.
pub fn plan_of(cfg: &OffsiteToml, keep: Days) -> Result<Plan, String> {
    plan_with(cfg, keep, None)
}

/// The plan `[offsite]` makes, or why there is none (which pages: the export cannot run), with
/// node_config's recipients `row` ([`recipients_of`]).
pub fn plan_with(cfg: &OffsiteToml, keep: Days, row: Option<&str>) -> Result<Plan, String> {
    if cfg.url.is_none() {
        return Err("no [offsite] url in node.toml: the export has nowhere to go".into());
    }
    let env = cfg
        .env
        .clone()
        .filter(|e| backup::plain_env(e))
        .ok_or("no env (a plain name) in node.toml's [offsite]: write it with `azctl node provision` or `server add`")?;
    let (recipients, source) = recipients_of(&cfg.recipients, row)?;
    Ok(Plan {
        env,
        recipients,
        keep: keep.max(Days::new(1)),
        source,
    })
}

/// Whether an export is due at `now` after the last one at `last` (none: never made; 0: never
/// succeeded; stamped more than a step of the clock ahead, [`crate::util::stamp::STEP`]: no export
/// to go by, it has no age). One stamped a year ahead by a node whose clock jumped would otherwise
/// stop every node's daily export for that year, silently (D11, `planning/architecture.md` 1.4
/// rule 2 and 2.17; X-DELTA-DESYNC1-2: the one clamp every schedule has, not a number of its own).
pub fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|t| {
        crate::util::stamp::due(
            UnixSecs::<NodeClock>::new(t),
            UnixSecs::<NodeClock>::new(now),
            EVERY_SECS,
        )
    })
}

/// The export as the file the copy keeps: JSON, brotli as `azctl backup` compresses it, signed with
/// the server's own `key`, then sealed to `recipients` (a file `azctl backup drill --from` opens).
pub fn seal(e: &Export, recipients: &Recipients, key: &SigningKey) -> Result<Vec<u8>, String> {
    seal_capped(e, recipients, key, backup::MAX_EXPORT_BYTES.get())
}

/// [`seal`] with `cap` in place of [`backup::MAX_EXPORT_BYTES`].
pub fn seal_capped(
    e: &Export,
    recipients: &Recipients,
    key: &SigningKey,
    cap: u64,
) -> Result<Vec<u8>, String> {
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
    recipients
        .seal(&backup::sign(&packed, key))
        .map_err(|e| e.to_string())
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
    /// What it was encrypted to ([`Plan::describe`]).
    pub to: String,
    /// The older exports deleted from the copy.
    pub pruned: Vec<String>,
}

/// Reads the control database `db`, seals it and puts it into the copy `dav` at `now`. After it the exports go that
/// `plan` no longer keeps, and what an earlier day's upload left unfinished, as far as `trash` allows it.
pub async fn export_to<H: HttpPost>(
    db: &Client<H>,
    dav: &DavClient,
    plan: &Plan,
    key: &SigningKey,
    now: UnixSecs<NodeClock>,
    trash: impl Fn() -> Trash + Send + Sync,
) -> Result<Done, String> {
    let mut done = put_new(db, dav, plan, key, now).await?;
    done.pruned = prune_old(dav, plan, now, trash).await;
    Ok(done)
}

/// Puts a new export into the copy, and the older ones stay. The upload goes to a name of its own first and
/// takes the export's place once whole, so a broken one never stands as an export.
async fn put_new<H: HttpPost>(
    db: &Client<H>,
    dav: &DavClient,
    plan: &Plan,
    key: &SigningKey,
    now: UnixSecs<NodeClock>,
) -> Result<Done, String> {
    let strange = backup::strange_tables(db)
        .await
        .map_err(|e| format!("the control database: {e}"))?;
    if !strange.is_empty() {
        log::warn!(target: "azlin::backup_export", "not in the export, since they are no tables of ours: {}", strange.join(", "));
    }
    let e = backup::read_export(db, &plan.env, now.get())
        .await
        .map_err(|e| format!("the control database: {e}"))?;
    let (tables, rows) = (e.tables.len(), e.tables.iter().map(|t| t.rows.len()).sum());
    let (recipients, key) = (plan.recipients.clone(), key.clone());
    let sealed = tokio::task::spawn_blocking(move || seal(&e, &recipients, &key))
        .await
        .map_err(|e| e.to_string())??;
    let size = ByteSize::of_len(sealed.len());
    let shown = offsite::shown_url(dav.target());
    let target = |e: offsite::DavError| format!("the off-site target {shown}: {e}");
    dav.ready().await.map_err(target)?;
    let name = backup::file_name(&plan.env, now.get());
    let at = format!("{OFFSITE_DIR}{name}");
    let part = format!("{OFFSITE_DIR}{}", backup::part_name(&name));
    dav.put_bytes(&part, Bytes::from(sealed))
        .await
        .map_err(target)?;
    dav.rename(&part, &at).await.map_err(target)?;
    Ok(Done {
        name,
        tables,
        rows,
        size,
        to: plan.describe(),
        pruned: Vec::new(),
    })
}

/// Deletes the exports that `plan` no longer keeps at `now` from the copy, and gives their names. An export that is
/// there counts even when the old ones could not go: the next one tries again. While two
/// maps are in dispute they stay, since one of them can be what shows which map came first. After it they get their days again.
/// `trash` ([`super::placed::MapCache::trash`]) is asked before each of them for both together: a dispute can end while this runs.
pub(super) async fn prune_old(
    dav: &DavClient,
    plan: &Plan,
    now: UnixSecs<NodeClock>,
    trash: impl Fn() -> Trash + Send + Sync,
) -> Vec<String> {
    let mut pruned = Vec::new();
    match dav.list(OFFSITE_DIR).await {
        Ok(names) => {
            // and what an earlier day's export left unfinished (DURABLE27 round 2)
            let stale = backup::stale_parts(&plan.env, &names, now.get());
            let expired = backup::expired(&plan.env, &names, now.get(), plan.keep);
            for n in expired.into_iter().chain(stale) {
                let trash = trash();
                match trash.may_delete {
                    MayDelete::Yes if counts_anew(trash.anew_from, now.get(), plan.keep.secs()) => {
                        break;
                    }
                    MayDelete::Yes => {}
                    MayDelete::No(dispute) => {
                        log::warn!(target: "azlin::backup_export", "the old exports stay: {dispute}");
                        break;
                    }
                }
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
    pruned
}

/// When the last export went off site, as of `now`: the newest info event [`EVENT_KIND`] of any
/// node not stamped more than a step of the clock ([`crate::util::stamp::STEP`], the bound [`due`]
/// judges by) ahead (none when none is on record: events are kept 3 days), and the newest one
/// stamped further ahead, if any, which [`ahead_to_name`] names: a clock runs ahead, and the exports
/// go on by the ones before it.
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
                Value::Integer(now.saturating_add(crate::util::stamp::STEP.to_i64())),
                Value::Integer(now.saturating_add(crate::util::stamp::STEP.to_i64())),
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

/// The export stamped ahead of the clock that is named now, once per stamp (`said`: the last one
/// named): a new stamp ahead is named, the same one again is not.
pub fn ahead_to_name(ahead: Option<i64>, said: &mut Option<i64>) -> Option<i64> {
    let t = ahead.filter(|t| *said != Some(*t))?;
    *said = Some(t);
    Some(t)
}

#[cfg(test)]
#[path = "turso_export_tests.rs"]
mod tests;
