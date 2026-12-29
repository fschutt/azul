//! `azctl offsite`: the one-server stage's off-site copy, through the leader's admin endpoint
//! (`status`, `repair` of an object's lost chunks from the copy, `restore` of a new server from
//! the copy), and the operator's own way to the copy for `backup export --offsite`. The copy is
//! any WebDAV server; the client probes it before it writes.

use std::time::Duration;

use azlin_proto::admin_doc::{OffsiteAudit, OffsiteStatus, RestoreReport, RestoreState};
use azlin_proto::control::Node;
use azlin_proto::node_toml::OffsiteToml;
use azlin_proto::units::{OperatorClock, UnixSecs};
use serde::Serialize;
use serde_json::{json, Value};

use super::command_spec;
use super::config::CtlConfig;
use super::keychain::Read;
use super::operation::Operation;
use super::ops::Ops;
use super::secrets;
use super::signed::Signed;

/// One of the off-site target's values in the secrets repo (`<env>/offsite.<k>`): none when it is
/// not stored (no store, no such file or key, an empty value); an error when the store did not
/// read, which is not "not stored" (X-DELTA-OPS-CMD-5: a target read with `.ok()` made a node
/// without its off-site copy, and a key that did not read was made again).
fn repo_value(cfg: &CtlConfig, env: &str, k: &str) -> anyhow::Result<Option<String>> {
    match secrets::read(cfg, &format!("{env}/offsite.{k}")) {
        Read::Found(v) => Ok(Some(v)),
        Read::Absent => Ok(None),
        Read::Failed(why) => Err(secrets::store_not_read(&format!("the off-site {k}"), &why)),
    }
}

/// The off-site target for the operator's uploads: `--to` (with `AZLIN_OFFSITE_USER` and
/// `AZLIN_OFFSITE_PASSWORD`), else the secrets repo's `<env>/offsite.url`, `.user`, `.password`,
/// and `.roots` when the target is not under DigiCert's roots.
pub fn target(cfg: &CtlConfig, env: &str, to: Option<String>) -> anyhow::Result<OffsiteToml> {
    let url = match to {
        Some(url) => Some(url),
        None => repo_value(cfg, env, "url")?,
    }
    .ok_or_else(|| {
        anyhow::anyhow!("no off-site target: --to, or {env}/offsite.url in the secrets repo")
    })?;
    // live takes its own secrets repo's, never a stand-in from the shell
    let kind = super::env::Env::of(env);
    let user = match super::env::var(kind, "AZLIN_OFFSITE_USER") {
        Some(u) => Some(u),
        None => repo_value(cfg, env, "user")?,
    };
    let password = match super::env::var(kind, "AZLIN_OFFSITE_PASSWORD") {
        Some(p) => Some(p),
        None => repo_value(cfg, env, "password")?,
    };
    // a target under another CA than DigiCert names its roots here (PEM)
    let roots = repo_value(cfg, env, "roots")?
        .map(|pem| vec![pem])
        .unwrap_or_default();
    Ok(OffsiteToml {
        url: Some(url),
        user,
        password: password.map(Into::into),
        roots,
        ..Default::default()
    })
}

/// The environment's off-site target as the secrets repo names it (`<env>/offsite.url`, `.user`,
/// `.password`, `.roots`): what a new node's node.toml gets. None when the repo names no URL.
/// Unlike [`target`] the operator's environment variables do not count: node.toml outlives the
/// shell it was made in.
///
/// # Errors
/// The secrets store did not read: that is no "no target", and a node provisioned on it would
/// keep no off-site copy.
pub fn repo_target(cfg: &CtlConfig, env: &str) -> anyhow::Result<Option<OffsiteToml>> {
    let Some(url) = repo_value(cfg, env, "url")? else {
        return Ok(None);
    };
    Ok(Some(OffsiteToml {
        url: Some(url),
        user: repo_value(cfg, env, "user")?,
        password: repo_value(cfg, env, "password")?.map(Into::into),
        roots: repo_value(cfg, env, "roots")?
            .map(|pem| vec![pem])
            .unwrap_or_default(),
        key: repo_value(cfg, env, "key")?.map(Into::into),
        ..Default::default()
    }))
}

/// The key that seals the copy's metadata (`<env>/offsite.key` of the secrets repo): the stored
/// one, else a new one made and kept there. A stored key is never made over: a node holding another
/// key than the rest cannot restore the copy ([`azinit::s3d::offsite`] `OtherKey`), and at the
/// one-server stage the copy is the only backup. So a store that did not read stops the run, the
/// new key is stored only if the (pulled) store still holds none, and a key another computer stored
/// meanwhile is the key (X-DELTA-OPS-CMD-5). The key is stored before node.toml gets it.
fn offsite_key(cfg: &CtlConfig, env: &str) -> anyhow::Result<String> {
    offsite_key_with(cfg, env, &|| azlin_proto::b64(&azlin_proto::random_vec(32)))
}

/// [`offsite_key`] with the key maker `make`.
fn offsite_key_with(
    cfg: &CtlConfig,
    env: &str,
    make: &dyn Fn() -> String,
) -> anyhow::Result<String> {
    let path = format!("{env}/offsite.key");
    let stored = |why: &str| secrets::store_not_read("the off-site metadata key", why);
    match secrets::read(cfg, &path) {
        Read::Found(k) => Ok(k),
        Read::Failed(why) => Err(stored(&why)),
        Read::Absent => {
            let k = make();
            if secrets::set_if_absent(cfg, &path, &k)? {
                return Ok(k);
            }
            // the pull brought one in: it is the key, this run's is dropped
            match secrets::read(cfg, &path) {
                Read::Found(k) => Ok(k),
                Read::Absent => Err(anyhow::anyhow!(
                    "{path} was stored meanwhile and is empty now: nothing was changed"
                )),
                Read::Failed(why) => Err(stored(&why)),
            }
        }
    }
}

/// The `[offsite]` a new node's node.toml gets, `t` completed: the key that seals the copy's
/// metadata (the repo's `<env>/offsite.key`, made and kept there the first time a node needs
/// it), and the environment and the repo's recipients its daily export of the control database
/// is named for and encrypted to. A section without a URL (`--no-offsite`) stays empty.
pub fn complete_for_node(
    cfg: &CtlConfig,
    env: &str,
    mut t: OffsiteToml,
) -> anyhow::Result<OffsiteToml> {
    if t.url.is_none() {
        return Ok(t);
    }
    if t.key.is_none() {
        t.key = Some(offsite_key(cfg, env)?.into());
    }
    t.env = Some(env.to_string());
    t.recipients = secrets::recipient_lines(&secrets::repo(cfg, false)?)?;
    Ok(t)
}

/// The `[offsite]` a new node gets (`node provision`, `server add`): `found` (the repo's target),
/// or none when the operator passed `--no-offsite`. Without either the command refuses: at the
/// one-server stage the copy is the only backup, so a node must not start without it by
/// accident. A target without its WebDAV login is refused too, since its copier would fail every
/// round.
pub fn for_new_node(found: Option<OffsiteToml>, no_offsite: bool) -> Result<OffsiteToml, String> {
    if no_offsite {
        return Ok(OffsiteToml::default());
    }
    let t = found.ok_or(
        "no off-site target for the new node: set <env>/offsite.url, offsite.user and offsite.password in the secrets repo (`azctl secrets set`), or pass --no-offsite for a node that keeps no off-site copy",
    )?;
    let password = t.password.as_ref().map(|p| p.expose().as_str());
    for (k, v) in [("user", t.user.as_deref()), ("password", password)] {
        if v.is_none_or(|s| s.trim().is_empty()) {
            return Err(format!(
                "the off-site target {} has no offsite.{k} in the secrets repo",
                t.url.as_deref().unwrap_or("")
            ));
        }
    }
    Ok(t)
}

/// Where the Turso exports go in the copy.
const BACKUPS: &str = "backups/";

/// `backup export --offsite`: the export into the copy's `backups/` (after the probe: the target
/// is a WebDAV server, its base made), then the environment's exports older than its days out of
/// it, the newest always kept. The export's URL and the names deleted.
pub async fn upload_export(
    cfg: &CtlConfig,
    env: &str,
    to: Option<String>,
    name: &str,
    export: Vec<u8>,
    now: i64,
) -> anyhow::Result<(String, Vec<String>)> {
    use azinit::s3d::offsite::{shown_url, DavClient};
    let target = target(cfg, env, to)?;
    // the copy's password travels on it: only the target's pinned roots are trusted
    let http = azinit::s3d::offsite::http_client(&target, None).map_err(|e| anyhow::anyhow!(e))?;
    let dav = DavClient::new(&target, http).map_err(|e| anyhow::anyhow!(e))?;
    let shown = shown_url(dav.target());
    dav.ready()
        .await
        .map_err(|e| anyhow::anyhow!("{shown}: {e}"))?;
    let (at, gone) = put_export(&dav, env, name, export, now, cfg.backup_keep_days(env)).await?;
    Ok((format!("{shown}{at}"), gone))
}

/// Puts `export` into the copy `dav` as `backups/<name>`, then deletes the exports of `env` older
/// than `keep` and what an earlier day's export left unfinished; its path and what went. The
/// upload goes to a name of its own first and takes the export's place once whole (DURABLE27
/// round 2: it went straight to the export's name, so a cut-off upload stood as the newest
/// export, the one [`super::backup::expired`] always keeps).
pub async fn put_export(
    dav: &azinit::s3d::offsite::DavClient,
    env: &str,
    name: &str,
    export: Vec<u8>,
    now: i64,
    keep: azlin_proto::units::Days,
) -> anyhow::Result<(String, Vec<String>)> {
    let at = format!("{BACKUPS}{name}");
    let part = format!("{BACKUPS}{}", super::backup::part_name(name));
    let (len, sha) = (export.len(), azinit::util::sha256_hex(&export));
    dav.put_bytes(&part, bytes::Bytes::from(export))
        .await
        .map_err(|e| anyhow::anyhow!("{part}: {e}"))?;
    dav.rename(&part, &at)
        .await
        .map_err(|e| anyhow::anyhow!("{part} to {at}: {e}"))?;
    // read back before anything older is deleted (C1-7): a copy that answered "stored" and holds
    // other bytes, or none, must not cost the exports it is meant to replace
    let back = dav
        .get(&at, None, azlin_proto::units::ByteSize::of_len(len))
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "{at} was put there but cannot be read back ({e}); no older export was deleted"
            )
        })?;
    read_back_whole(&at, len, &sha, back.as_deref())?;
    let names = dav
        .list(BACKUPS)
        .await
        .map_err(|e| anyhow::anyhow!("{BACKUPS}: {e}"))?;
    let mut gone = super::backup::expired(env, &names, now, keep);
    gone.extend(super::backup::stale_parts(env, &names, now));
    for n in &gone {
        dav.delete(&format!("{BACKUPS}{n}"))
            .await
            .map_err(|e| anyhow::anyhow!("{BACKUPS}{n}: {e}"))?;
    }
    Ok((at, gone))
}

/// The client of `env`'s off-site copy (the secrets repo's target; the copy's password travels on
/// it, so only the target's pinned roots are trusted).
fn copy_client(cfg: &CtlConfig, env: &str) -> anyhow::Result<azinit::s3d::offsite::DavClient> {
    use azinit::s3d::offsite::DavClient;
    let target = target(cfg, env, None)?;
    let http = azinit::s3d::offsite::http_client(&target, None).map_err(|e| anyhow::anyhow!(e))?;
    DavClient::new(&target, http).map_err(|e| anyhow::anyhow!(e))
}

/// Whether what the copy holds at `at` is the `len` bytes of SHA-256 `sha` that were sent: the
/// error says which way it is not (nothing there, another size, other bytes).
pub(crate) fn read_back_whole(
    at: &str,
    len: usize,
    sha: &str,
    back: Option<&[u8]>,
) -> anyhow::Result<()> {
    match back {
        None => anyhow::bail!("{at} was put there and the copy has nothing under that name: no older export was deleted"),
        Some(b) if b.len() != len => anyhow::bail!(
            "{at} was put there as {len} bytes and reads back as {}: no older export was deleted",
            b.len()
        ),
        Some(b) if azinit::util::sha256_hex(b) != sha => anyhow::bail!(
            "{at} reads back as other bytes than were sent: no older export was deleted"
        ),
        Some(_) => Ok(()),
    }
}

/// The names in the off-site copy's backups folder (the exports `backup export --offsite` put
/// there, any environment's).
pub async fn exports(cfg: &CtlConfig, env: &str) -> anyhow::Result<Vec<String>> {
    let dav = copy_client(cfg, env)?;
    let shown = azinit::s3d::offsite::shown_url(dav.target());
    dav.list(BACKUPS)
        .await
        .map_err(|e| anyhow::anyhow!("{shown}{BACKUPS}: {e}"))
}

/// The export `name` of the copy's backups folder: its bytes, at most `cap` of them (more is an
/// error), or none when the copy does not have it. `name` is a file name of `exports`' list.
pub async fn fetch_export(
    cfg: &CtlConfig,
    env: &str,
    name: &str,
    cap: azlin_proto::units::ByteSize,
) -> anyhow::Result<Option<Vec<u8>>> {
    anyhow::ensure!(
        !name.is_empty() && !name.contains(['/', '\\']) && !name.starts_with('.'),
        "{name:?} is no export's name"
    );
    let dav = copy_client(cfg, env)?;
    let shown = azinit::s3d::offsite::shown_url(dav.target());
    dav.get(&format!("{BACKUPS}{name}"), None, cap)
        .await
        .map(|found| found.map(|b| b.to_vec()))
        .map_err(|e| anyhow::anyhow!("{shown}{BACKUPS}{name}: {e}"))
}

/// `offsite status --node N`: the copier's state on that node.
pub async fn status(ops: &Ops, node: &str) -> anyhow::Result<OffsiteStatus> {
    let n = ops.ctl.node_by_name(node).await?;
    status_of(ops, &n).await
}

/// Node `n`'s `/admin/offsite`.
pub async fn status_of(ops: &Ops, n: &Signed<Node>) -> anyhow::Result<OffsiteStatus> {
    let text = ops
        .admin_get(n, "/admin/offsite")
        .await
        .map_err(|e| anyhow::anyhow!("{}: {e}", n.name))?;
    serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{}: /admin/offsite: {e}", n.name))
}

/// The action document of `offsite repair`: its plan under `--dry-run`, which [`repair`]'s
/// answer (`{"version","chunks_fine","chunks_repaired"}`) finishes as its result. It writes back
/// only what the object had, so it neither costs money nor destroys anything.
pub fn repair_action(node: &str, bucket: &str, key: &str, dry_run: bool) -> super::out::Action {
    let mut a = super::out::Action::new(
        "offsite repair",
        dry_run,
        format!("repair {bucket}/{key} from the off-site copy on {node}"),
    );
    a.steps.push(format!(
        "{node} reads the object's chunks and finds those that no longer read"
    ));
    a.steps.push("it reads them back from their range in the off-site copy and writes them where they belong".into());
    a.details = json!({ "node": node, "bucket": bucket, "key": key });
    a
}

/// `offsite repair --node N --bucket B --key K`: the object's chunks that no longer read come
/// back from the copy.
pub async fn repair(ops: &Ops, node: &str, bucket: &str, key: &str) -> anyhow::Result<Value> {
    let n = ops.ctl.node_by_name(node).await?;
    let body = json!({ "bucket": bucket, "key": key });
    let text = super::sites::admin_post(ops, &n, "/admin/offsite/repair", body).await?;
    Ok(serde_json::from_str(&text)?)
}

/// What `offsite restore` leases: the server it restores (`server:<node>`), so two restores of one
/// server never run at once. The one derivation: the command's admission keys the lease on it as
/// the run does.
#[must_use]
pub fn restore_lease_target(node: &str) -> String {
    format!("server:{node}")
}

/// `offsite restore --node N [--wait]`: the node writes every live object of the copy through
/// its normal write path; with `wait`, until it ended: the restore's last state, done or failed
/// (without `wait`, the state just after it started).
///
/// One restore of a server at a time (X-AR1-7); the lease lasts as long as the command waits. It is
/// the lease of the row `offsite restore`, which the command line's run holds from its admission
/// (`op`); the drill's restore of a server takes it through [`restore_announced`].
pub async fn restore_under(
    ops: &Ops,
    node: &str,
    wait: bool,
    op: &Operation,
) -> anyhow::Result<RestoreState> {
    let n = ops.ctl.node_by_name(node).await?;
    restore_held(ops, &n, node, wait, op).await
}

async fn restore_held(
    ops: &Ops,
    n: &Signed<Node>,
    node: &str,
    wait: bool,
    op: &Operation,
) -> anyhow::Result<RestoreState> {
    super::sites::admin_post(
        ops,
        n,
        azlin_proto::admin_doc::Route::OffsiteRestore.path(),
        json!({}),
    )
    .await?;
    if !wait {
        return Ok(RestoreState::Starting);
    }
    let poll = move || async move {
        op.checkpoint()?;
        Ok::<RestoreState, anyhow::Error>(status_of(ops, n).await?.restore)
    };
    // the node's name goes in front as context: the stop of the poll's checkpoint stays the typed
    // stop it is (a string made of it would be sorted by its text, X-DELTA-STRUCT-KIT-3)
    wait_restore(poll, RESTORE_POLL, RESTORE_STALL)
        .await
        .map_err(|e| e.context(node.to_string()))
}

/// How often `offsite restore --wait` asks the node.
const RESTORE_POLL: Duration = Duration::from_secs(5);
/// How long `offsite restore --wait` waits without any change of the restore's state or
/// progress, or without an answer of the node, before it gives up (the restore may still go on).
const RESTORE_STALL: Duration = Duration::from_secs(30 * 60);

/// Asks `poll` (the node's `/admin/offsite` restore) every `every` until the restore ended: its
/// last state, done or failed (the caller judges it: [`RestoreState::passes`]). DURABLE27 round
/// 2: the wait asked forever for a restore the node no longer knew of (a restart before it kept
/// it) and for a node that stopped answering. A restore gone from the node (idle again) and one
/// without a change for `stall` end the wait with an error; a node that does not answer counts
/// toward `stall`. A run that was told to stop is none of these: the poll ends with the checkpoint's
/// [`crate::ctx::Cancelled`] and the wait ends with it at once (X-DELTA-STRUCT-KIT-3: it was kept as
/// "the last answer" of a node that did not answer, and the wait went on, holding the lease, for up
/// to `stall`).
pub async fn wait_restore<F, Fut>(
    mut poll: F,
    every: Duration,
    stall: Duration,
) -> anyhow::Result<RestoreState>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<RestoreState>>,
{
    let mut seen = RestoreState::Idle;
    let mut since = std::time::Instant::now();
    let mut problem = None;
    loop {
        tokio::time::sleep(every).await;
        match poll().await {
            Ok(RestoreState::Idle) => {
                anyhow::bail!("the node no longer knows of the restore (it restarted before it kept it): start it again");
            }
            Ok(st) if st.ended() => return Ok(st),
            Ok(st) => {
                if st != seen {
                    if let RestoreState::Writing(p) = &st {
                        log::info!("restore: {} of {} objects", p.done, p.total);
                    }
                    seen = st;
                    since = std::time::Instant::now();
                }
            }
            Err(e) if crate::ctx::was_cancelled(&e) => return Err(e),
            Err(e) => problem = Some(e.to_string()),
        }
        if since.elapsed() >= stall {
            let last = problem.map_or_else(String::new, |p| format!("; the last answer: {p}"));
            anyhow::bail!(
                "the restore did not move for {} s (it may still go on: `azctl offsite status`){last}",
                stall.as_secs()
            );
        }
    }
}

/// The buckets a finished restore wrote, with the moment each one's data is from (the restore
/// report's `buckets`).
pub fn restored_buckets(report: &RestoreReport) -> Vec<(String, Option<i64>)> {
    report
        .buckets
        .iter()
        .map(|b| (b.bucket.clone(), b.as_of))
        .collect()
}

/// Announces the restore of each bucket of `buckets` to its devices (azlin_proto::announce),
/// signed by the keychain's generation: they take the older index they now meet as this
/// restore, sending again what the restore lacks, instead of refusing it as a rollback.
/// Returns `[{"bucket", "epoch"}]`.
pub async fn announce(
    ctl: &super::control::Ctl,
    buckets: &[(String, Option<i64>)],
    kind: &str,
    now: i64,
) -> anyhow::Result<Value> {
    let master = ctl.token_master()?;
    // a database before `schema apply` reached the table gets it here
    ctl.client
        .execute(&azlin_token::schema_table("restore_announcements"), vec![])
        .await?;
    let mut out = Vec::with_capacity(buckets.len());
    for (bucket, as_of) in buckets {
        let a = azlin_proto::announce::announce(
            &ctl.client,
            &master,
            bucket,
            kind,
            *as_of,
            "",
            "ctl",
            now,
        )
        .await
        .map_err(|e| anyhow::anyhow!("{bucket}: {e}"))?;
        out.push(json!({ "bucket": bucket, "epoch": a.epoch }));
    }
    Ok(Value::Array(out))
}

/// A restore that ended, and the announcement of the buckets it wrote.
#[derive(Debug, Clone, Serialize)]
pub struct Restored {
    pub restore: RestoreState,
    /// `[{"bucket", "epoch"}]`, one per bucket announced.
    pub announced: Value,
}

impl Restored {
    /// Buckets announced.
    pub fn announced(&self) -> usize {
        self.announced.as_array().map_or(0, Vec::len)
    }
}

/// The buckets a restore that ended in `state` is announced for: the ones its report names, or
/// every bucket of the block (`block`) for one that failed on its way - it reports none, yet it
/// may have written some of them, and devices meeting an older index unannounced refuse it as a
/// rollback (TESTREVIEW27 a_failed_restore_announces_every_bucket_of_the_block). None while it
/// has not ended.
pub fn buckets_to_announce(
    state: &RestoreState,
    block: &[(String, Option<i64>)],
) -> Vec<(String, Option<i64>)> {
    match state {
        RestoreState::Done(report) => restored_buckets(report),
        RestoreState::Failed { .. } => block.to_vec(),
        _ => Vec::new(),
    }
}

/// `offsite restore --node N --wait`: the restore to its end, then every bucket it wrote
/// announced to its devices ([`announce`], one epoch up). A restore that ran to its end with
/// objects failed is announced too: the files it did write are older than the devices' index;
/// one that failed on its way announces every bucket of the block ([`buckets_to_announce`]).
pub async fn restore_announced(ops: &Ops, node: &str, now: i64) -> anyhow::Result<Restored> {
    command_spec::within(
        &ops.ctl,
        "offsite restore",
        &restore_lease_target(node),
        false,
        |admitted| async move {
            restore_announced_under(ops, node, UnixSecs::new(now), admitted.held()?).await
        },
    )
    .await
}

/// [`restore_announced`] under the lease of the run that calls it: the announcement is part of the
/// command, so it is made under the lease too.
pub async fn restore_announced_under(
    ops: &Ops,
    node: &str,
    now: UnixSecs<OperatorClock>,
    op: &Operation,
) -> anyhow::Result<Restored> {
    let restore = restore_under(ops, node, true, op).await?;
    let block = match &restore {
        RestoreState::Failed { .. } => block_buckets(ops, node).await?,
        _ => Vec::new(),
    };
    let buckets = buckets_to_announce(&restore, &block);
    let announced = announce(
        &ops.ctl,
        &buckets,
        azlin_proto::announce::KIND_OFFSITE,
        now.get(),
    )
    .await?;
    Ok(Restored { restore, announced })
}

/// The buckets of node `node`'s block that are not deleted: what a restore of that server holds.
pub async fn block_buckets(ops: &Ops, node: &str) -> anyhow::Result<Vec<(String, Option<i64>)>> {
    let n = ops.ctl.node_by_name(node).await?;
    let rows = ops
        .ctl
        .client
        .query(
            "select name from buckets where block_id = ? and deleted_at is null order by name",
            azlin_proto::args![n.block_id],
        )
        .await?;
    Ok(rows.iter().map(|r| (r.str("name"), None)).collect())
}

/// The copier's lag from the servers' `/admin/offsite` documents: the worst one a server reports
/// (only the leader copies; the others report none). None when no server copies.
pub fn lag_of(docs: &[OffsiteStatus]) -> Option<i64> {
    docs.iter()
        .filter_map(|d| d.lag_secs)
        .max()
        .map(azlin_proto::units::Secs::to_i64)
}

/// The versions the copier set aside, from the servers' `/admin/offsite` documents: the most any
/// one server reports (only the leader copies; one that was the leader keeps its last figure).
/// None when no server reports it.
pub fn unreadable_of(docs: &[OffsiteStatus]) -> Option<u64> {
    docs.iter().filter_map(|d| d.unreadable).max()
}

/// The snapshot's part of `offsite status` (X-DELTA-NODE5-12): its index and how long ago it went up
/// ("snapshot 40, up 51 h ago"), the node's word when a restore could not call itself whole from it,
/// and what the node last answered the copier's ask for a fresh one. The age is the node's own
/// span, never a stamp read against this computer's clock.
pub fn snapshot_text(v: &OffsiteStatus) -> String {
    let mut out = match (v.snapshot_index, v.snapshot_age_secs) {
        (None, _) => "-".to_string(),
        (Some(index), Some(age)) => format!("{index}, up {} h ago", age.get() / 3600),
        (Some(index), None) => format!("{index}, its age is not known"),
    };
    if v.snapshot_stale == Some(true) {
        out.push_str(&format!(
            " (STALE: older than {} h while the node applied entries since, so a restore could not be called whole)",
            azlin_proto::admin_doc::SNAPSHOT_STALE.get() / 3600
        ));
    }
    if let Some(why) = v.snapshot_ask_error.as_deref().filter(|e| !e.is_empty()) {
        out.push_str(&format!("\n  the node could not cut a fresh one: {why}"));
    }
    out
}

/// `offsite status`'s text.
pub fn status_text(v: &OffsiteStatus) -> String {
    fn show<T: std::fmt::Display>(x: &Option<T>) -> String {
        x.as_ref().map_or_else(|| "-".to_string(), T::to_string)
    }
    // purged versions that wait to leave the copy (it keeps them a while: REVIEW28 B4-5)
    let purges = match (v.purges_waiting.filter(|n| *n > 0), v.purge_hold) {
        (Some(n), Some(true)) => {
            format!("purges waiting {n} (held: none is applied to the copy)\n")
        }
        (Some(n), _) => format!("purges waiting {n}\n"),
        (None, Some(true)) => "purges held: none is applied to the copy\n".to_string(),
        (None, _) => String::new(),
    };
    // versions the copier set aside: the copy lacks them, however small the lag (REVIEW28 B4-3)
    let aside = match v.unreadable.filter(|n| *n > 0) {
        Some(n) => {
            let bytes = v
                .unreadable_bytes
                .map(|b| format!(" ({} bytes)", b.get()))
                .unwrap_or_default();
            let age = match (v.updated_at, v.unreadable_since) {
                (Some(now), Some(since)) => now
                    .since(since)
                    .map(|d| format!(", the oldest for {} h", d.get() / 3600))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let refused = v
                .refused
                .map(|r| format!(", {r} refused by the target"))
                .unwrap_or_default();
            format!("set aside: {n} version(s){bytes} not in the copy{age}{refused}\n")
        }
        None => String::new(),
    };
    format!(
        "target {}\nlag {} s, {} objects ({} bytes) copied, snapshot {}\nlast error {}\n{}{}{}restore {}\n",
        show(&v.target),
        show(&v.lag_secs.map(azlin_proto::units::Secs::get)),
        show(&v.copied_objects),
        show(&v.copied_bytes.map(azlin_proto::units::ByteSize::get)),
        snapshot_text(v),
        show(&v.last_error),
        aside,
        purges,
        audit_text(v.audit.as_ref()),
        restore_text(&v.restore)
    )
}

/// The restore's part of `offsite status`.
pub fn restore_text(r: &RestoreState) -> String {
    match r {
        RestoreState::Idle => "none since the node started".into(),
        RestoreState::Starting | RestoreState::Listing => format!("{} the copy", r.name()),
        RestoreState::Writing(p) => format!(
            "writing: {} of {} objects ({} bytes), {} kept, {} failed, directory {} of {}",
            p.done,
            p.total,
            p.bytes.get(),
            p.kept,
            p.failed,
            p.dirs,
            p.of_dirs
        ),
        RestoreState::Done(report) => {
            let mut out = match r.passes() {
                Ok(line) => format!("done: {line}"),
                Err(why) => format!("done, not whole: {why}"),
            };
            // what the copy could not confirm, and the snapshots it passed over (never a key)
            for u in &report.unverified {
                out.push_str(&format!("\n  unverified: {u}"));
            }
            for p in &report.passed_over {
                out.push_str(&format!("\n  passed over: {p}"));
            }
            // what it could not put back or verify, by kind and group, with the first of each
            // (a bucket id and a key hash, never a key; REVIEW28 B4-4)
            for s in &report.shortfalls {
                out.push_str(&format!(
                    "\n  {}: {} {}{}",
                    s.kind.name(),
                    s.count,
                    s.kind.what(),
                    s.group
                        .as_deref()
                        .map(|g| format!(" (group {g})"))
                        .unwrap_or_default()
                ));
                for line in s.first.iter().take(5) {
                    out.push_str(&format!("\n    {line}"));
                }
            }
            out
        }
        RestoreState::Failed { error } => format!("FAILED: {error}"),
    }
}

/// The audit's lines of `offsite status`: the last pass, and every gap it could not write again.
pub fn audit_text(a: Option<&OffsiteAudit>) -> String {
    let Some(a) = a else {
        return "audit -\n".into();
    };
    let running = if a.running {
        " (a pass is running)"
    } else {
        ""
    };
    // when the audit last read the whole copy back (REVIEW28 B4-1)
    let swept = a
        .swept_at
        .map(|t| {
            format!(
                "  the whole copy last read back {}\n",
                azlin_proto::time::rfc3339(t.get())
            )
        })
        .unwrap_or_default();
    let Some(last) = &a.last else {
        return format!("audit: no pass finished yet{running}\n{swept}");
    };
    let done = azlin_proto::time::rfc3339(last.done_at.get());
    // how they were verified (REVIEW28 X-AR3-NC4); a pass of a node from before the counts has
    // only the total
    let how = if last.by_blake3 + last.by_md5 > 0 {
        format!(
            " and verified ({} by BLAKE3, {} by MD5)",
            last.by_blake3, last.by_md5
        )
    } else {
        String::new()
    };
    let mut out = format!(
        "audit: last pass {done}{running}: {} versions checked, {} read back{how} ({} bytes read), {} gaps found, {} written again\n",
        last.checked, last.read_back, last.read_bytes.get(), last.found, last.rewritten
    );
    out.push_str(&swept);
    if last.size_only > 0 {
        out.push_str(&format!(
            "  {} version(s) compared by their size alone: no hash vouches for their bytes\n",
            last.size_only
        ));
    }
    if last.unverified > 0 {
        out.push_str(&format!(
            "  {} big version(s) with no chunk hashes were not read back\n",
            last.unverified
        ));
    }
    for g in last.gaps.iter().filter(|g| !g.rewritten) {
        out.push_str(&format!(
            "  open gap {} (version {}): {:?}\n",
            g.path, g.version, g.kind
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// X-DELTA-NODE5-12: the status line says how old the copy's snapshot is ("snapshot 40, up 51 h
    /// ago"), that a restore could not be called whole from it when the node says so, and what the node
    /// last answered the copier's ask for a fresh one. It was "snapshot 40" and nothing else.
    #[test]
    fn x_delta_node5_12_the_status_says_how_old_the_snapshot_is_and_why_it_is_not_newer() {
        use azlin_proto::units::Secs;
        let fresh = status_text(&OffsiteStatus {
            snapshot_index: Some(40),
            snapshot_age_secs: Some(Secs::new(7 * 3_600 + 59)),
            snapshot_stale: Some(false),
            ..Default::default()
        });
        assert!(fresh.contains("snapshot 40, up 7 h ago\n"), "{fresh}");
        assert!(!fresh.contains("STALE"), "{fresh}");
        let stale = status_text(&OffsiteStatus {
            snapshot_index: Some(40),
            snapshot_age_secs: Some(Secs::new(51 * 3_600)),
            snapshot_stale: Some(true),
            snapshot_ask_error: Some("no core running".into()),
            ..Default::default()
        });
        assert!(
            stale.contains("snapshot 40, up 51 h ago (STALE: older than 48 h while the node applied entries since, so a restore could not be called whole)\n  the node could not cut a fresh one: no core running\n"),
            "{stale}"
        );
        let unknown = status_text(&OffsiteStatus {
            snapshot_index: Some(40),
            ..Default::default()
        });
        assert!(
            unknown.contains("snapshot 40, its age is not known"),
            "{unknown}"
        );
        let none = status_text(&OffsiteStatus::default());
        assert!(none.contains("snapshot -"), "{none}");
    }

    /// REVIEW28 B4-3: `offsite status` says when the copy lacks versions the copier set aside, however
    /// small the lag is: how many, their bytes, how long the oldest has waited, how many the target
    /// refuses. Nothing when there are none.
    #[test]
    fn b4_3_the_status_says_how_many_versions_are_set_aside_and_for_how_long() {
        let none = status_text(&OffsiteStatus {
            unreadable: Some(0),
            ..Default::default()
        });
        assert!(!none.contains("set aside"), "{none}");
        let some = status_text(&OffsiteStatus {
            unreadable: Some(3),
            unreadable_since: Some(azlin_proto::units::UnixSecs::new(1)),
            ..Default::default()
        });
        assert!(some.contains("set aside: 3 version(s)"), "{some}");
        let full = status_text(&OffsiteStatus {
            unreadable: Some(3),
            unreadable_since: Some(azlin_proto::units::UnixSecs::new(1_000)),
            unreadable_bytes: Some(azlin_proto::units::ByteSize::new(4096)),
            refused: Some(2),
            updated_at: Some(azlin_proto::units::UnixSecs::new(1_000 + 5 * 3600 + 10)),
            ..Default::default()
        });
        assert!(
            full.contains(
                "set aside: 3 version(s) (4096 bytes) not in the copy, the oldest for 5 h, 2 refused by the target\n"
            ),
            "{full}"
        );
        let doc = |n: Option<u64>| OffsiteStatus {
            unreadable: n,
            ..Default::default()
        };
        assert_eq!(
            unreadable_of(&[doc(None), doc(Some(2)), doc(Some(0))]),
            Some(2)
        );
        assert_eq!(unreadable_of(&[doc(None)]), None, "nobody reports it");
    }

    /// REVIEW28 B4-4: a restore that lacks objects the copy lists says what and where, by kind and
    /// group, with the first of each, and is not whole.
    #[test]
    fn b4_4_the_restore_text_lists_the_shortfalls_by_kind_and_group() {
        use azlin_proto::admin_doc::{Shortfall, ShortfallKind};
        let mut missing = Shortfall::new(ShortfallKind::ObjectsMissing, Some("root"));
        missing.note(
            "d-a: key 00ff00ff00ff00ff version 7: live in the group's snapshot, not in the copy",
        );
        missing.note(
            "d-a: key 11ee11ee11ee11ee version 9: live in the group's snapshot, not in the copy",
        );
        let report = RestoreReport {
            done: 5,
            total: 5,
            shortfalls: vec![missing],
            ..Default::default()
        };
        let text = restore_text(&RestoreState::Done(report));
        assert!(text.contains("done, not whole"), "{text}");
        assert!(
            text.contains("objects_missing: 2 object(s) the copy lists are not in it (group root)"),
            "{text}"
        );
        assert!(text.contains("key 00ff00ff00ff00ff version 7"), "{text}");
    }

    /// A finished restore names each bucket it wrote and the moment its data is from: what the
    /// announcement tells the devices.
    #[test]
    fn a_restore_report_names_the_buckets_to_announce() {
        let report: RestoreReport = serde_json::from_value(json!({
            "done": 2, "total": 2, "bytes": 9, "kept": 0, "failed": [],
            "buckets": [{ "bucket": "d-a", "as_of": 1000 }, { "bucket": "d-b", "as_of": null }],
        }))
        .unwrap();
        assert_eq!(
            restored_buckets(&report),
            vec![("d-a".to_string(), Some(1000)), ("d-b".to_string(), None)]
        );
        assert!(restored_buckets(&RestoreReport::default()).is_empty());
        let failed = RestoreState::Failed { error: "x".into() };
        assert!(failed.report().is_none());
    }

    /// TESTREVIEW27 offsite.rs:386: a restore that failed on its way reports no buckets, so
    /// nothing was announced, and devices refused the partly restored older index as a rollback.
    #[test]
    fn a_failed_restore_announces_every_bucket_of_the_block() {
        let block = vec![("d-a".to_string(), None), ("d-b".to_string(), None)];
        let failed = RestoreState::Failed {
            error: "the copy does not list".into(),
        };
        assert_eq!(buckets_to_announce(&failed, &block), block);
        let report: RestoreReport = serde_json::from_value(json!({
            "done": 1, "total": 1, "bytes": 9, "kept": 0, "failed": [],
            "buckets": [{ "bucket": "d-a", "as_of": 1000 }],
        }))
        .unwrap();
        assert_eq!(
            buckets_to_announce(&RestoreState::Done(report), &block),
            vec![("d-a".to_string(), Some(1000))],
            "a restore that ran to its end announces what it wrote"
        );
        assert!(buckets_to_announce(&RestoreState::Writing(Default::default()), &block).is_empty());
    }

    /// `offsite status` says how the last restore ended: a failed one says FAILED with its
    /// error, never done (ARCH27 K5-12).
    #[test]
    fn k5_12_the_status_says_a_failed_restore_failed() {
        let t = restore_text(&RestoreState::Failed {
            error: "the copy does not list".into(),
        });
        assert!(
            t.starts_with("FAILED") && t.contains("does not list"),
            "{t}"
        );
        let partial = RestoreState::Done(RestoreReport {
            done: 1,
            total: 2,
            failed: vec!["d-a/k: 500".into()],
            ..Default::default()
        });
        assert!(restore_text(&partial).contains("not whole"));
        let whole = RestoreState::Done(RestoreReport {
            done: 2,
            total: 2,
            ..Default::default()
        });
        assert!(restore_text(&whole).starts_with("done: 2 of 2"));
    }

    /// `offsite status` says what the last audit found, and names each gap it could not write
    /// again (the ones a restore would miss).
    #[test]
    fn the_status_names_the_last_audit_and_its_open_gaps() {
        assert_eq!(audit_text(None), "audit -\n");
        let none_yet: OffsiteAudit =
            serde_json::from_value(json!({ "running": true, "checked": 3, "last": null })).unwrap();
        assert!(audit_text(Some(&none_yet)).contains("no pass finished yet (a pass is running)"));
        let a: OffsiteAudit = serde_json::from_value(json!({ "running": false, "checked": 0, "last": {
            "started_at": 1000, "done_at": 1060, "checked": 40, "read_back": 2, "read_bytes": 10,
            "by_blake3": 1, "by_md5": 1, "size_only": 3,
            "found": 2, "rewritten": 1,
            "gaps": [
                { "path": "objects/a/1.obj", "version": 1, "kind": "Missing", "rewritten": true },
                { "path": "objects/a/2.obj", "version": 2, "kind": "NoSidecar", "rewritten": false },
            ],
        }}))
        .unwrap();
        let t = audit_text(Some(&a));
        assert!(
            t.contains(
                "40 versions checked, 2 read back and verified (1 by BLAKE3, 1 by MD5) (10 bytes read), 2 gaps found, 1 written again"
            ),
            "{t}"
        );
        // a size alone is said apart and never as verified (REVIEW28 X-AR3-NC4)
        assert!(
            t.contains(
                "3 version(s) compared by their size alone: no hash vouches for their bytes"
            ),
            "{t}"
        );
        // a node from before the counts: the total only, no size-only line
        let old: OffsiteAudit = serde_json::from_value(json!({ "running": false, "checked": 0, "last": {
            "started_at": 1000, "done_at": 1060, "checked": 40, "read_back": 2, "read_bytes": 10,
            "found": 0, "rewritten": 0, "gaps": [],
        }}))
        .unwrap();
        let before = audit_text(Some(&old));
        assert!(
            before.contains("40 versions checked, 2 read back (10 bytes read), 0 gaps found"),
            "{before}"
        );
        assert!(!before.contains("size alone"), "{before}");
        assert!(t.contains("open gap objects/a/2.obj (version 2)"), "{t}");
        assert!(
            !t.contains("objects/a/1.obj"),
            "a gap written again is closed: {t}"
        );
    }

    /// REVIEW28 B4-5: `offsite status` says how many purged versions still wait to leave the
    /// copy, and that a hold keeps them all.
    #[test]
    fn the_status_says_how_many_purges_wait_and_whether_they_are_held() {
        let st = |waiting: Option<u64>, hold: Option<bool>| {
            status_text(&OffsiteStatus {
                purges_waiting: waiting,
                purge_hold: hold,
                ..Default::default()
            })
        };
        assert!(!st(None, None).contains("purges"));
        assert!(!st(Some(0), Some(false)).contains("purges"));
        assert!(st(Some(12_000), Some(false)).contains("purges waiting 12000\n"));
        let held = st(Some(12_000), Some(true));
        assert!(held.contains("purges waiting 12000 (held"), "{held}");
        assert!(st(None, Some(true)).contains("purges held"));
    }

    #[test]
    fn the_check_takes_the_copiers_lag_from_the_server_that_copies() {
        let lag = |l: Option<i64>| OffsiteStatus {
            lag_secs: l.and_then(azlin_proto::units::Secs::from_i64),
            ..Default::default()
        };
        let docs = vec![lag(None), lag(Some(120)), OffsiteStatus::default()];
        assert_eq!(lag_of(&docs), Some(120));
        assert_eq!(lag_of(&[lag(None)]), None, "nobody copies");
        let two = vec![lag(Some(30)), lag(Some(7200))];
        assert_eq!(lag_of(&two), Some(7200), "the worst lag counts");
    }

    /// The AzCtl GUI plans a repair like every other action: the plan changes nothing and names
    /// the object; the run carries the node's answer as its result.
    #[test]
    fn a_repair_is_planned_as_an_action_and_its_run_carries_the_nodes_answer() {
        let plan = repair_action("n1", "photos", "2026/beach.jpg", true);
        assert!(plan.dry_run && !plan.done);
        assert_eq!(plan.action, "offsite repair");
        assert!(
            plan.summary.contains("photos/2026/beach.jpg") && plan.summary.contains("n1"),
            "{}",
            plan.summary
        );
        assert_eq!(plan.steps.len(), 2);
        assert!(!plan.costs_money && !plan.is_destructive());
        let mut run = repair_action("n1", "photos", "2026/beach.jpg", false);
        run.finish(json!({ "version": 7, "chunks_fine": 3, "chunks_repaired": 1 }));
        assert!(run.done);
        assert_eq!(run.result["chunks_repaired"], 1);
    }

    fn webdav_target() -> OffsiteToml {
        OffsiteToml {
            url: Some("https://dav.example/azlin/".into()),
            user: Some("u123".into()),
            password: Some("pw".into()),
            roots: Vec::new(),
            ..Default::default()
        }
    }

    /// `node provision` and `server add` write the environment's target into the new node's
    /// node.toml, exactly as the secrets repo names it.
    #[test]
    fn a_new_node_gets_the_environment_s_off_site_target() {
        assert_eq!(
            for_new_node(Some(webdav_target()), false),
            Ok(webdav_target())
        );
    }

    /// With no target in the secrets repo the command refuses, naming the secrets to set and the
    /// flag that opts out; `--no-offsite` writes no section on purpose (the node then pages
    /// offsite-missing while it leads its metadata group).
    #[test]
    fn a_new_node_without_a_target_is_refused_unless_the_operator_opts_out() {
        let e = for_new_node(None, false).unwrap_err();
        assert!(
            e.contains("offsite.url") && e.contains("--no-offsite"),
            "{e}"
        );
        assert_eq!(for_new_node(None, true), Ok(OffsiteToml::default()));
        assert_eq!(
            for_new_node(Some(webdav_target()), true),
            Ok(OffsiteToml::default())
        );
    }

    /// A target without its WebDAV login would boot a node whose copier fails on every round:
    /// refused before anything is registered.
    #[test]
    fn a_target_without_its_login_is_refused() {
        for t in [
            OffsiteToml {
                user: None,
                ..webdav_target()
            },
            OffsiteToml {
                password: None,
                ..webdav_target()
            },
        ] {
            let e = for_new_node(Some(t), false).unwrap_err();
            assert!(
                e.contains("offsite.user") || e.contains("offsite.password"),
                "{e}"
            );
        }
    }

    /// The answers of a node, one per poll; the last one again once they run out.
    fn answers(
        list: Vec<anyhow::Result<RestoreState>>,
    ) -> impl FnMut() -> std::future::Ready<anyhow::Result<RestoreState>> {
        let mut list = std::collections::VecDeque::from(list);
        move || {
            let next = if list.len() > 1 {
                list.pop_front().unwrap()
            } else {
                match list.front().unwrap() {
                    Ok(v) => Ok(v.clone()),
                    Err(e) => Err(anyhow::anyhow!("{e}")),
                }
            };
            std::future::ready(next)
        }
    }

    const FAST: Duration = Duration::from_millis(1);
    const STALL: Duration = Duration::from_millis(200);

    fn writing(done: u64, total: u64) -> RestoreState {
        RestoreState::Writing(azlin_proto::admin_doc::RestoreProgress {
            done,
            total,
            ..Default::default()
        })
    }

    /// DURABLE27 round 2: `offsite restore --wait` asked until it saw `done`. A node that
    /// restarted before it kept the restore answers none (idle): the wait asked forever. It ends
    /// now with an error that says so.
    #[tokio::test]
    async fn a_restore_the_node_forgot_ends_the_wait_with_an_error() {
        let poll = answers(vec![Ok(writing(3, 9)), Ok(RestoreState::Idle)]);
        let e = wait_restore(poll, FAST, Duration::from_secs(3600))
            .await
            .expect_err("the wait went on");
        assert!(
            e.to_string().contains("no longer knows of the restore"),
            "{e}"
        );
    }

    /// DURABLE27 round 2 x ARCH27 K5-12: a restore that failed (or a restart cut off) ends the
    /// wait as Failed with its error, which never passes as a whole restore (it was `done` with an
    /// error, answered as a finished restore, and its buckets were announced).
    #[tokio::test]
    async fn a_failed_restore_ends_the_wait_with_its_error() {
        let poll = answers(vec![
            Ok(writing(3, 9)),
            Ok(RestoreState::Failed {
                error: "the restore was cut off by a restart of this server".into(),
            }),
        ]);
        let st = wait_restore(poll, FAST, Duration::from_secs(3600))
            .await
            .expect("the wait ends on the failed state");
        let e = st.passes().expect_err("a failed restore counted as done");
        assert!(e.contains("cut off by a restart"), "{e}");
        assert_eq!(
            st.report(),
            None,
            "a failed restore has no buckets to announce"
        );
    }

    /// X-DELTA-STRUCT-KIT-3: `offsite restore --wait` polls through `op.checkpoint()?`, and once the run
    /// is stopped that poll answers the checkpoint's error. The wait took it for "the node did not
    /// answer", kept its text as the last answer and polled again every five seconds - each poll
    /// failing at once - until the stall time (30 minutes) ran out, holding the lease, and ended with
    /// "the restore did not move ... the last answer: cancelled": a typed stop sorted by its text. It
    /// ends with the stop, typed, at the first poll.
    #[tokio::test]
    async fn x_delta_struct_kit_3_a_stop_ends_the_restore_wait_as_the_stop_not_as_a_silent_node() {
        let io = crate::Io::new(std::io::sink(), std::io::sink());
        io.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let (_run, _entered) = crate::ctx::begin(io);
        // the poll of `restore_held`: the checkpoint first, then the node's answer
        let poll = || async {
            crate::ctx::checkpoint()?;
            Ok::<RestoreState, anyhow::Error>(writing(3, 9))
        };
        let began = std::time::Instant::now();
        let e = wait_restore(poll, FAST, STALL)
            .await
            .expect_err("a stopped run waited on");
        assert!(crate::ctx::was_cancelled(&e), "{e:#}");
        assert!(
            began.elapsed() < STALL,
            "it waited for the stall time: {:?}",
            began.elapsed()
        );
    }

    /// DURABLE27 round 2: a restore that stops moving, or a node that stops answering, ends the
    /// wait after the stall time; one that moves, through a node that misses an answer now and
    /// then, is waited for to its report.
    #[tokio::test]
    async fn a_restore_that_does_not_move_ends_the_wait_and_one_that_moves_is_waited_for() {
        let stuck = answers(vec![Ok(writing(3, 9))]);
        let e = wait_restore(stuck, FAST, STALL)
            .await
            .expect_err("waited without end");
        assert!(e.to_string().contains("did not move"), "{e}");
        let silent = answers(vec![Err(anyhow::anyhow!("connection refused"))]);
        let e = wait_restore(silent, FAST, STALL)
            .await
            .expect_err("waited without end");
        assert!(e.to_string().contains("connection refused"), "{e}");
        let moving = answers(vec![
            Ok(RestoreState::Listing),
            Err(anyhow::anyhow!("timed out")),
            Ok(writing(3, 9)),
            Ok(writing(9, 9)),
            Ok(RestoreState::Done(RestoreReport {
                done: 9,
                total: 9,
                ..Default::default()
            })),
        ]);
        let r = wait_restore(moving, FAST, STALL).await.unwrap();
        assert_eq!(r.report().map(|r| r.done), Some(9));
    }

    // ---- X-DELTA-OPS-CMD-5: the off-site key is not made over the stored one ------------------

    /// A trial store (its identity in `store`) that names an off-site target; the run stays
    /// entered while the guard lives.
    fn trial_store_with_target(
        dir: &std::path::Path,
        store: &std::sync::Arc<super::super::keychain::tests::Counting>,
    ) -> (CtlConfig, crate::ctx::Entered) {
        let (_run, entered) =
            crate::ctx::begin(super::super::keychain::tests::run_with(store, dir));
        let mut cfg = CtlConfig::default();
        secrets::init(&mut cfg, true).expect("secrets init --local");
        secrets::recovery_handed_over().expect("handed over");
        for (k, v) in [
            ("url", "https://dav.example/azlin/"),
            ("user", "u123"),
            ("password", "pw"),
        ] {
            secrets::set(&cfg, &format!("trial/offsite.{k}"), v).expect("set");
        }
        (cfg, entered)
    }

    fn with_url() -> OffsiteToml {
        OffsiteToml {
            url: Some("https://dav.example/azlin/".into()),
            ..Default::default()
        }
    }

    /// The stored key read once and failed (a cancelled prompt on the age identity), the read inside
    /// the write worked: the key was made again and written over the first computer's. A key
    /// sealed with it is a copy the nodes of the old key cannot restore. Now the failed read stops
    /// `node provision`'s completion of the node.toml section, and the stored key stays.
    #[test]
    fn x_delta_ops_cmd_5_a_stored_key_that_did_not_read_is_not_made_over() {
        use super::super::keychain::tests::{Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = trial_store_with_target(dir.path(), &store);
        secrets::set(&cfg, "trial/offsite.key", "THE-FIRST-KEY").unwrap();
        store.fail_next_reads(1);
        let e = complete_for_node(&cfg, "trial", with_url())
            .expect_err("X-DELTA-OPS-CMD-5: a key that did not read was taken for none");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert_eq!(
            secrets::get(&cfg, "trial/offsite.key").unwrap(),
            "THE-FIRST-KEY",
            "the stored key was written over"
        );
        // read again, the stored key is the node's
        let t = complete_for_node(&cfg, "trial", with_url()).expect("complete");
        assert_eq!(
            t.key.as_ref().map(|k| k.expose().as_str()),
            Some("THE-FIRST-KEY")
        );
    }

    /// The first node makes the key and stores it before node.toml names it; the next node gets
    /// the same one.
    #[test]
    fn x_delta_ops_cmd_5_the_first_node_makes_the_key_and_the_next_gets_the_same() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = trial_store_with_target(dir.path(), &store);
        assert!(matches!(
            secrets::read(&cfg, "trial/offsite.key"),
            super::super::keychain::Read::Absent
        ));
        let first = complete_for_node(&cfg, "trial", with_url()).expect("first");
        let key = first.key.as_ref().expect("a key").expose().clone();
        assert!(!key.is_empty());
        assert_eq!(
            secrets::get(&cfg, "trial/offsite.key").unwrap(),
            key,
            "stored"
        );
        let second = complete_for_node(&cfg, "trial", with_url()).expect("second");
        assert_eq!(second.key.as_ref().map(|k| k.expose().clone()), Some(key));
        assert_eq!(second.env.as_deref(), Some("trial"));
        assert!(!second.recipients.is_empty());
    }

    /// A key another computer stored while this run made its own (this clone was behind): the
    /// stored one is the key and this run's is dropped; it used to be written over the stored one.
    #[test]
    fn x_delta_ops_cmd_5_a_key_stored_meanwhile_is_the_key() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = trial_store_with_target(dir.path(), &store);
        let make = || {
            // the other computer's run lands between this run's read and its write
            secrets::set(&cfg, "trial/offsite.key", "THEIR-KEY").expect("their key");
            "MY-KEY".to_string()
        };
        let key = offsite_key_with(&cfg, "trial", &make).expect("the key");
        assert_eq!(
            key, "THEIR-KEY",
            "X-DELTA-OPS-CMD-5: this run's key replaced theirs"
        );
        assert_eq!(
            secrets::get(&cfg, "trial/offsite.key").unwrap(),
            "THEIR-KEY"
        );
    }

    /// No key is made on a copy of the store that could not be brought up to date with its remote.
    #[test]
    fn x_delta_ops_cmd_5_no_key_is_made_on_a_store_that_may_be_behind() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (mut cfg, _entered) = trial_store_with_target(dir.path(), &store);
        cfg.secrets.repo = Some("https://git.example.invalid/secrets.git".into());
        let e = complete_for_node(&cfg, "trial", with_url())
            .expect_err("a creator on a copy that may be behind");
        assert!(format!("{e:#}").contains("brought up to date"), "{e:#}");
        assert!(matches!(
            secrets::read(&cfg, "trial/offsite.key"),
            super::super::keychain::Read::Absent
        ));
    }

    /// The target of a new node is read three ways: a store that did not read is no "no target"
    /// (the node would be provisioned without its off-site copy), a target that is not stored is
    /// none, and the operator's uploads read the same way.
    #[test]
    fn x_delta_ops_cmd_5_the_target_of_a_new_node_is_not_none_when_the_store_did_not_read() {
        use super::super::keychain::tests::{Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = trial_store_with_target(dir.path(), &store);
        let t = repo_target(&cfg, "trial").expect("read").expect("a target");
        assert_eq!(t.url.as_deref(), Some("https://dav.example/azlin/"));
        assert_eq!(t.user.as_deref(), Some("u123"));
        assert!(
            repo_target(&cfg, "live").expect("read").is_none(),
            "nothing stored for live"
        );
        store.lock_up(true);
        let e = repo_target(&cfg, "trial").expect_err("X-DELTA-OPS-CMD-5: no target was read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        let e = target(&cfg, "trial", None).expect_err("the operator's upload target too");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        // `--to` names the url, the login still comes from the store, which cannot be read
        let e = target(&cfg, "trial", Some("https://other.example/".into()))
            .expect_err("the login of a --to target");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        store.lock_up(false);
        let t = target(&cfg, "trial", None).expect("target");
        assert_eq!(t.user.as_deref(), Some("u123"));
    }
}
