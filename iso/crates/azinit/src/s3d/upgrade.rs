//! The node's side of an upgrade. `azctl rollout start` sets `nodes.desired_release`, and this loop
//! sees it on the next control poll. When the gate is open ([`gate`]: with placed storage every
//! placement group whole under the current map and every other server ready; on the block store
//! every peer healthy and no missing pieces in the block; rollouts not halted), it fetches the release's `SHA256SUMS` and signature, checks
//! them against the compiled-in keys (plus `dev.release_pubkeys` in a dev build), downloads this
//! target's kernel, checks its SHA-256, drains, and hands over:
//!
//! - Under `init` (the image): the kernel and its evidence go to `/run/azlin/next/`, and `ready`
//!   is the signal. init writes the other slot, loads the kernel with `kexec_file_load` and kexecs
//!   into it.
//! - As a plain process (`dev up`): the node re-executes itself with `AZLIN_RELEASE_OVERRIDE` set,
//!   so the rolling-upgrade scenario can be tested without a kernel.
//!
//! A failed check is an error event; the node backs off and stays on its release.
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

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::release;
use sha2::Digest;

use super::Node;
use crate::util::now;

pub const NEXT_DIR: &str = "/run/azlin/next";
/// The downgrade permission in [`NEXT_DIR`], when the operator allowed this version below the floor.
pub const DOWNGRADE_FILE: &str = "downgrade.sig";

/// A release that passed its checks, ready to hand over.
pub struct Plan {
    /// The release to run.
    pub version: String,
}

fn trusted_pubkeys(node: &Node) -> Vec<String> {
    trusted_release_keys(&node.cfg.dev.release_pubkeys)
}

/// The release keys a node trusts: the compiled-in ones (`AZLIN_RELEASE_PUBKEY`, comma-separated)
/// and, in a dev build only, node.toml's `[dev] release_pubkeys` (a release build ignores `[dev]`).
/// init checks a hand-over against the same list.
pub fn trusted_release_keys(dev_keys: &[String]) -> Vec<String> {
    let mut v: Vec<String> = option_env!("AZLIN_RELEASE_PUBKEY")
        .map(|s| {
            s.split(',')
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if super::dev_build() {
        v.extend(dev_keys.iter().cloned());
    }
    v
}

pub fn cmdline_value(key: &str) -> Option<String> {
    let text = std::fs::read_to_string("/proc/cmdline").ok()?;
    text.split_whitespace()
        .find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(String::from))
}

/// The command line init kexecs the next kernel with: this one's (`current`, `/proc/cmdline`)
/// rebuilt with each token once and `azlin.slot` set to `next_slot`. x86 puts the kernel's
/// built-in line before the one it is handed, so passing `/proc/cmdline` on as it is would grow
/// it by the built-in line on every upgrade until the kernel cut its tail. An `azlin.*` key keeps
/// its last value; any other token is kept once, so `console=` lines that differ all stay.
pub fn kexec_cmdline(current: &str, next_slot: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for kv in current.split_whitespace() {
        match kv.split_once('=') {
            Some(("azlin.slot", _)) => continue,
            Some((key, _)) if key.starts_with("azlin.") => {
                out.retain(|t| t.split_once('=').map(|(k, _)| k) != Some(key));
            }
            _ if out.contains(&kv) => continue,
            _ => {}
        }
        out.push(kv);
    }
    let slot = format!("azlin.slot={next_slot}");
    out.push(&slot);
    out.join(" ")
}

/// The image target (`azlin.target=` on the kernel command line); `None` as a plain process.
pub fn image_target() -> Option<String> {
    cmdline_value("azlin.target")
}

/// Whether s3d runs under the image's init (PID 1) rather than as a plain process: a Linux parent
/// of pid 1 that made init's request directory. A plain process re-parented to pid 1 (launchd on
/// macOS, once the `azctl` that started it exited) is not under init.
pub(crate) fn under_init() -> bool {
    #[cfg(unix)]
    {
        cfg!(target_os = "linux")
            && std::os::unix::process::parent_id() == 1
            && std::path::Path::new(super::admin::CONFIG_DIR).is_dir()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// The upgrade gate. The metadata group has a leader; with placed storage (the v1 store) every
/// group this server acts for is whole under the map it holds ([`placed_gate`]) and every other
/// server of the map answers ready, so going down leaves each group the shards the rule keeps
/// elsewhere. Without it, the block store's gate: every peer of the block answers its ping ready
/// and not draining (a newcomer is not ready until its first slot audit ended), the block has no
/// missing piece that could still be rebuilt (a lost chunk does not hold up a rollout), and this
/// node's own repair is done.
async fn gate(node: &Node) -> Result<(), String> {
    if node.raft.leader().await.is_none() {
        return Err("no raft leader".into());
    }
    if node.shards.get().is_some() {
        let current = node
            .control
            .map()
            .and_then(|m| m.current())
            .ok_or("placed storage without a map")?;
        placed_gate(&node.pg.health(), current.memory.epoch)?;
        for s in current
            .map
            .servers
            .iter()
            .filter(|s| u64::from(s.id) != node.node_id)
        {
            match node.cluster.ping(u64::from(s.id)).await {
                Ok(p) if p.ready && !p.draining => {}
                Ok(p) => {
                    return Err(format!(
                        "server {} is {}",
                        s.name,
                        if p.draining { "draining" } else { "not ready" }
                    ))
                }
                Err(e) => return Err(format!("server {} does not answer: {e}", s.name)),
            }
        }
        return Ok(());
    }
    let st = node.control.get();
    for n in st.snap.nodes.iter().filter(|n| n.id as u64 != node.node_id) {
        match node.cluster.ping(n.id as u64).await {
            Ok(p) if p.ready && !p.draining => {}
            Ok(p) => {
                return Err(format!(
                    "{} is {}",
                    n.name,
                    if p.draining { "draining" } else { "not ready" }
                ))
            }
            Err(e) => return Err(format!("{} does not answer: {e}", n.name)),
        }
    }
    let k = node.layout().k;
    let rebuildable = node.sm.lock().missing_rebuildable(k, 10_000);
    match rebuildable {
        Ok(Some(false)) => {}
        Ok(Some(true)) => {
            let n = node.sm.lock().missing_count(None).unwrap_or(-1);
            return Err(format!(
                "{n} missing piece(s) in the block, rebuildable ones among them"
            ));
        }
        Ok(None) => return Err("more than 10000 missing pieces in the block".into()),
        Err(e) => return Err(format!("the missing pieces do not read: {e}")),
    }
    if node
        .repair
        .bytes_left
        .load(std::sync::atomic::Ordering::Relaxed)
        > 0
    {
        return Err("own repair still running".into());
    }
    Ok(())
}

/// The part of the v1 gate a node judges from its own placement-group engine (`h`, its last
/// report) under the map epoch it holds: every group it acts for is whole and settled under that
/// epoch, nothing waits for repair and no chunk is lost. Going down then leaves each group the
/// shards the rule keeps on the other servers (at stage 0 the server is the whole cluster and the
/// reboot is its planned maintenance).
pub fn placed_gate(h: &azlin_proto::pghealth::PgHealth, map_epoch: u64) -> Result<(), String> {
    let Some(at) = h.epoch else {
        return Err("the placement-group engine has not reported yet".into());
    };
    if at != map_epoch {
        return Err(format!(
            "the placement-group engine last reported under epoch {at}, the node holds {map_epoch}"
        ));
    }
    let short = h.histogram.below(azlin_proto::placement::SHARDS as u8);
    if short > 0 {
        return Err(format!("{short} group(s) below 6 of 6"));
    }
    if h.lost_chunks > 0 {
        return Err(format!(
            "{} chunk(s) lost here, waiting for the off-site copy",
            h.lost_chunks
        ));
    }
    let waiting: u64 = h.backlog.values().sum();
    if waiting > 0 {
        return Err(format!("{waiting} group(s) wait for repair"));
    }
    if !h.settled {
        return Err("the placement-group engine has not settled under the current map".into());
    }
    Ok(())
}

/// How long the maintenance flag the upgrade gate sets holds: a reboot takes minutes. It ends on
/// its own, so a server that never comes back from its upgrade is rebuilt after all.
pub const MAINTENANCE_SECS: i64 = 30 * 60;

/// Whether the upgrade of a server of `map` goes down behind a maintenance flag: from two servers
/// on, where the others would otherwise count it down (at one server nothing else could count it
/// or rebuild for it).
pub fn needs_maintenance(map: &azlin_proto::placement::ClusterMap) -> bool {
    map.servers.len() > 1
}

/// Sets this server's maintenance flag before it goes down for its upgrade, where the map needs
/// one ([`needs_maintenance`]), and waits until the metadata group committed it: its own report
/// (its disks and its flag) goes out now instead of at the liveness loop's next beat. The other
/// servers then count it in maintenance (writes use substitutes, nothing is rebuilt) until it is
/// back, whose first report clears the flag, or the flag ends. True when a flag was set.
async fn enter_maintenance(node: &Node) -> Result<bool, String> {
    use azlin_proto::placement::liveness::{Liveness, Subject};
    use azlin_proto::raft::{LiveFact, RaftRequest};
    let (Some(svc), Some(cur)) = (
        node.shards.get(),
        node.control.map().and_then(|m| m.current()),
    ) else {
        return Ok(false);
    };
    if !needs_maintenance(&cur.map) {
        return Ok(false);
    }
    let me = u32::try_from(node.node_id).map_err(|_| "a node id above u32".to_string())?;
    let t = now();
    let until = t + MAINTENANCE_SECS;
    node.maintenance_until
        .store(until, std::sync::atomic::Ordering::Relaxed);
    let mut entries = node.pg.overlay.entries(&cur.map, me, &svc.store, t);
    entries.push((Subject::Server(me), Liveness::Maintenance { until }));
    let req = RaftRequest::Liveness {
        reporter: me,
        at: 0,
        entries: entries.into_iter().map(LiveFact::from).collect(),
    };
    match node.propose(req).await {
        Ok(_) => Ok(true),
        Err(e) => {
            node.maintenance_until
                .store(0, std::sync::atomic::Ordering::Relaxed);
            Err(format!("its maintenance flag was not committed: {e}"))
        }
    }
}

/// Clears the flag of an upgrade that failed before its reboot: the report without it goes out
/// now, and the group's table drops the flag with it.
async fn leave_maintenance(node: &Node) {
    use azlin_proto::raft::{LiveFact, RaftRequest};
    node.maintenance_until
        .store(0, std::sync::atomic::Ordering::Relaxed);
    let (Some(svc), Some(cur), Ok(me)) = (
        node.shards.get(),
        node.control.map().and_then(|m| m.current()),
        u32::try_from(node.node_id),
    ) else {
        return;
    };
    let entries = node.pg.overlay.entries(&cur.map, me, &svc.store, now());
    let req = RaftRequest::Liveness {
        reporter: me,
        at: 0,
        entries: entries.into_iter().map(LiveFact::from).collect(),
    };
    if let Err(e) = node.propose(req).await {
        log::warn!(target: "azlin::upgrade", "the maintenance flag stays until its end or the next report: {e}");
    }
}

/// `SHA256SUMS` and the kernel are read up to these sizes, because their URLs come from Turso.
pub const SUMS_MAX: usize = 1024 * 1024;
/// The largest kernel a node downloads and init stages: one limit for both halves. The download
/// lands in `/run`, which is RAM, so a release row naming anything larger is refused on its
/// `Content-Length` before the body is read. A built kernel with its initramfs is about 18 MiB.
pub const KERNEL_MAX: usize = 64 * 1024 * 1024;

/// What a node tells its peers in `ping.ready`: ready, and not preparing an upgrade. So two nodes
/// never pass the gate and drain at the same time.
pub fn ping_ready(ready: bool, preparing: bool) -> bool {
    ready && !preparing
}

/// 0-5 s, from random bytes: two nodes that prepared at once do not re-check in step.
pub fn jitter(random: [u8; 8]) -> Duration {
    Duration::from_millis(u64::from_le_bytes(random) % 5001)
}

/// One place a release file is fetched from: a URL, and the address its host is pinned to (the
/// TLS name stays the URL's host).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The URL to fetch.
    pub url: String,
    /// The host and the address it is dialled at, or None to resolve the host through DNS.
    pub pin: Option<(String, SocketAddr)>,
}

/// Where a release file at `url` is fetched from, in order: the URL (through the node's resolver,
/// stale answers included); when its host is this block's (`block_host`), each of the block's
/// nodes by IP with the URL's host as the TLS name; then the release mirror (node config
/// `release_mirror`, the same paths). Every file is checked against the signed `SHA256SUMS`, so a
/// source cannot change what is installed.
pub fn release_sources(
    url: &str,
    block_host: Option<&str>,
    node_ips: &[IpAddr],
    mirror: Option<&str>,
) -> Vec<Source> {
    let mut out = vec![Source {
        url: url.to_string(),
        pin: None,
    }];
    let host = crate::util::http::host_of(url);
    if let (Some(host), Some(block_host)) = (host, block_host) {
        if host.parse::<IpAddr>().is_err() && host.eq_ignore_ascii_case(block_host) {
            for ip in node_ips {
                out.push(Source {
                    url: url.to_string(),
                    pin: Some((host.clone(), SocketAddr::new(*ip, 0))),
                });
            }
        }
    }
    if let Some(m) = mirror.and_then(|m| crate::util::http::rebase(url, m)) {
        if m != url {
            out.push(Source { url: m, pin: None });
        }
    }
    out
}

/// Where a release file can come from: the control database's `release_blobs`, or an HTTP
/// [`Source`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The control database (`azlin_proto::release::read_blob`).
    Control,
    /// A URL, perhaps pinned to an address.
    Http(Source),
}

/// The origins of a release file, in the order they are tried: the control database first, then
/// [`release_sources`]. The control database is where the release is published to; the others
/// stay so that a control-plane outage does not also stop a fix from rolling out.
pub fn release_origins(
    url: &str,
    block_host: Option<&str>,
    node_ips: &[IpAddr],
    mirror: Option<&str>,
) -> Vec<Origin> {
    std::iter::once(Origin::Control)
        .chain(
            release_sources(url, block_host, node_ips, mirror)
                .into_iter()
                .map(Origin::Http),
        )
        .collect()
}

/// The bytes of the first of `origins` that `get` serves, or every error in order.
pub async fn first_that_serves<F, Fut>(
    origins: Vec<Origin>,
    mut get: F,
) -> Result<(Vec<u8>, Origin), String>
where
    F: FnMut(Origin) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<u8>, String>>,
{
    let mut errors = Vec::new();
    for o in origins {
        match get(o.clone()).await {
            Ok(bytes) => return Ok((bytes, o)),
            Err(e) => errors.push(e),
        }
    }
    Err(errors.join("; "))
}

/// A release file from the first of [`release_sources`] that serves it.
/// Release `version`'s file for `target` (`SHA256SUMS` under [`release::SUMS_TARGET`]), at most
/// `cap` bytes, from the first of [`release_origins`] that serves it.
async fn fetch(
    node: &Node,
    version: &str,
    target: &str,
    url: &str,
    cap: usize,
) -> Result<Vec<u8>, String> {
    let (block_host, ips, mirror) = {
        let st = node.control.get();
        let ips: Vec<IpAddr> = st
            .snap
            .nodes
            .iter()
            .filter_map(|n| n.ipv4.as_deref()?.parse::<IpAddr>().ok())
            .collect();
        (
            st.block()
                .and_then(|b| crate::util::http::host_of(&b.endpoint)),
            ips,
            st.config("release_mirror").map(String::from),
        )
    };
    let origins = release_origins(url, block_host.as_deref(), &ips, mirror.as_deref());
    let first = origins.first().cloned();
    let (bytes, from) = first_that_serves(origins, |o| async move {
        match o {
            Origin::Control => node
                .control
                .release_blob(version, target, cap)
                .await
                .map_err(|e| format!("the control database: {e}")),
            Origin::Http(src) => {
                let http = match &src.pin {
                    None => node.http.clone(),
                    Some(pin) => crate::util::http::build_client_pinned(
                        Duration::from_secs(60),
                        Some(&node.dns),
                        std::slice::from_ref(pin),
                    ),
                };
                get_capped(&http, &src.url, cap).await
            }
        }
    })
    .await?;
    if Some(&from) != first.as_ref() {
        let from = match &from {
            Origin::Control => "the control database".to_string(),
            Origin::Http(Source {
                pin: Some((host, addr)),
                ..
            }) => format!("{host} at {}", addr.ip()),
            Origin::Http(src) => src.url.clone(),
        };
        log::warn!(target: "azlin::upgrade", "{version}/{target}: fetched from {from}, the control database did not serve it");
    }
    Ok(bytes)
}

/// GET `url`, at most `cap` bytes ([`SUMS_MAX`], [`KERNEL_MAX`]).
async fn get_capped(http: &reqwest::Client, url: &str, cap: usize) -> Result<Vec<u8>, String> {
    let r = http
        .get(url)
        .send()
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("{url}: {}", r.status()));
    }
    crate::util::http::read_capped(r, cap)
        .await
        .map(|b| b.to_vec())
        .map_err(|e| format!("{url}: {e}"))
}

/// Fetches and verifies the release; downloads this target's kernel when running from the image.
pub async fn prepare(node: &Node, version: &str) -> Result<Plan, String> {
    let rows = node
        .control
        .release_rows(version)
        .await
        .map_err(|e| format!("release rows: {e}"))?;
    let first = rows
        .first()
        .ok_or_else(|| format!("no release rows for {version}"))?;
    let base = first
        .url
        .rsplit_once('/')
        .map(|(b, _)| b.to_string())
        .ok_or_else(|| format!("bad release url {}", first.url))?;
    let sums = fetch(
        node,
        version,
        release::SUMS_TARGET,
        &format!("{base}/SHA256SUMS"),
        SUMS_MAX,
    )
    .await?;
    // The signature names the version, so an older release's files cannot pass as `version`.
    release::verify_release(&trusted_pubkeys(node), version, &sums, &first.sig)
        .map_err(|e| format!("SHA256SUMS signature for {version}: {e}"))?;
    let entries = release::parse_sums(&String::from_utf8_lossy(&sums));
    let Some(target) = image_target() else {
        return Ok(Plan {
            version: version.to_string(),
        });
    };
    let row = rows
        .iter()
        .find(|r| r.target == target)
        .ok_or_else(|| format!("release {version} has no {target} kernel"))?;
    let file = row
        .url
        .rsplit_once('/')
        .map(|(_, f)| f.to_string())
        .unwrap_or_default();
    let listed = entries
        .iter()
        .find(|e| e.file == file)
        .ok_or_else(|| format!("{file} is not in SHA256SUMS"))?;
    if listed.sha256 != row.sha256 {
        return Err(format!("{file}: the release row and SHA256SUMS disagree"));
    }
    let bytes = fetch(node, version, &row.target, &row.url, KERNEL_MAX).await?;
    let got = azlin_proto::hex(&sha2::Sha256::digest(&bytes));
    if got != row.sha256 {
        return Err(format!("{file}: SHA-256 {got} != {}", row.sha256));
    }
    std::fs::create_dir_all(NEXT_DIR).map_err(|e| format!("{NEXT_DIR}: {e}"))?;
    let tmp = PathBuf::from(NEXT_DIR).join("kernel.tmp");
    let kernel = PathBuf::from(NEXT_DIR).join("kernel");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &kernel).map_err(|e| e.to_string())?;
    // init checks the hand-over again before it kexecs: the signed list, its signature, which
    // file of it the kernel is, and (for an allowed downgrade) the release key's permission.
    for (name, bytes) in [
        ("SHA256SUMS", sums.as_slice()),
        ("SHA256SUMS.sig", first.sig.as_bytes()),
        ("file", file.as_bytes()),
    ] {
        std::fs::write(PathBuf::from(NEXT_DIR).join(name), bytes)
            .map_err(|e| format!("{NEXT_DIR}/{name}: {e}"))?;
    }
    let permission = node
        .floor
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .permission_for(version)
        .map(String::from);
    let downgrade = PathBuf::from(NEXT_DIR).join(DOWNGRADE_FILE);
    match permission {
        Some(p) => {
            std::fs::write(&downgrade, p).map_err(|e| format!("{}: {e}", downgrade.display()))?
        }
        None => match std::fs::remove_file(&downgrade) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", downgrade.display())),
        },
    }
    Ok(Plan {
        version: version.to_string(),
    })
}

async fn drain(node: &Node) {
    node.draining
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let secs = node
        .cfg
        .dev
        .drain_secs
        .unwrap_or(if cfg!(feature = "dev") { 2 } else { 60 });
    log::info!(target: "azlin::upgrade", "draining for {secs} s before the handover");
    tokio::time::sleep(Duration::from_secs(secs)).await;
    // in-flight requests finish; the balancer stopped sending new ones after its health pass
    tokio::time::sleep(Duration::from_secs(2)).await;
}

/// Under init: leave `ready` and wait to be stopped. As a process: become the new release in place.
async fn apply(node: &Node, plan: Plan) -> Result<(), String> {
    let _ = node;
    if under_init() {
        let ready = PathBuf::from(NEXT_DIR).join("ready");
        std::fs::write(&ready, &plan.version).map_err(|e| format!("{}: {e}", ready.display()))?;
        super::status::status_event(
            "upgrade",
            format!("handing over to init for {}", plan.version),
        );
        // init stages the other slot and kexecs. If it cannot, it leaves `failed`, and the loop
        // tries again later.
        let failed = PathBuf::from(NEXT_DIR).join("failed");
        for _ in 0..600 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if failed.exists() {
                let why = std::fs::read_to_string(&failed).unwrap_or_default();
                let _ = std::fs::remove_file(&failed);
                return Err(format!("init could not kexec: {}", why.trim()));
            }
        }
        return Err("init did not take the handover within 10 minutes".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        super::status::status_event(
            "upgrade",
            format!("re-executing as release {} (process mode)", plan.version),
        );
        let err = std::process::Command::new(exe)
            .args(std::env::args().skip(1))
            .env("AZLIN_RELEASE_OVERRIDE", &plan.version)
            .exec();
        Err(format!("exec: {err}"))
    }
    #[cfg(not(unix))]
    {
        Err("in-place re-exec needs a Unix host".into())
    }
}

pub async fn run(node: Arc<Node>) {
    let poll = Duration::from_secs(
        node.cfg
            .dev
            .upgrade_poll_secs
            .unwrap_or(if cfg!(feature = "dev") { 3 } else { 60 }),
    );
    let backoff = if cfg!(feature = "dev") { 20 } else { 600 };
    let mut failed_at: HashMap<String, i64> = HashMap::new();
    let mut last_wait: Option<(String, i64)> = None;
    tokio::time::sleep(poll).await;
    loop {
        tokio::time::sleep(poll).await;
        if node.control.removed() {
            // Out of the block: nothing to upgrade into.
            continue;
        }
        let want = {
            let st = node.control.get();
            if st.config("rollout_halt") == Some("1") {
                continue;
            }
            match st.my_node.as_ref().and_then(|n| n.desired_release.clone()) {
                Some(v) if v != node.release => v,
                _ => continue,
            }
        };
        if failed_at.get(&want).is_some_and(|t| now() - t < backoff) {
            continue;
        }
        // Never below the highest release this node ran, unless the operator allowed it, and never
        // a version the floor cannot order (a dev build's test labels excepted: the chaos suite
        // rolls them out in process mode, where no init stages anything).
        let refused = if release::version_key(&want).is_none() && !super::dev_build() {
            Some(format!(
                "{want} is not an ordered release version (v1, v1.2, v1.2.3): the floor could not \
                 hold it"
            ))
        } else {
            node.floor
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .refuses(&want)
        };
        if let Some(why) = refused {
            let repeat = last_wait
                .as_ref()
                .is_some_and(|(w, at)| w == &why && now() - at < 3600);
            if !repeat {
                log::error!(target: "azlin::upgrade", "upgrade to {want} refused: {why}");
                last_wait = Some((why, now()));
            }
            continue;
        }
        if let Err(why) = gate(&node).await {
            let repeat = last_wait
                .as_ref()
                .is_some_and(|(w, at)| w == &why && now() - at < 300);
            if !repeat {
                super::status::status_event("upgrade", format!("upgrade to {want} waits: {why}"));
                last_wait = Some((why, now()));
            }
            continue;
        }
        // From here on the peers see this node as not ready. After the download the gate is
        // checked again: a peer that prepared at the same time is not ready either, so both back
        // off.
        node.preparing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        super::status::status_event(
            "upgrade",
            format!(
                "upgrade {} -> {want}: gate open, verifying the release",
                node.release
            ),
        );
        let outcome = match prepare(&node, &want).await {
            Ok(plan) => {
                let mut r = [0u8; 8];
                azlin_proto::random_bytes(&mut r);
                tokio::time::sleep(jitter(r)).await;
                match gate(&node).await {
                    Ok(()) => match enter_maintenance(&node).await {
                        Ok(flagged) => {
                            super::status::status_event(
                                "upgrade",
                                format!(
                                    "upgrade to {want}: verified, {}draining and handing over",
                                    if flagged {
                                        "in maintenance for the reboot, "
                                    } else {
                                        ""
                                    }
                                ),
                            );
                            drain(&node).await;
                            let applied = apply(&node, plan).await;
                            if applied.is_err() && flagged {
                                leave_maintenance(&node).await;
                            }
                            applied
                        }
                        Err(why) => {
                            super::status::status_event(
                                "upgrade",
                                format!("upgrade to {want}: {why}; later"),
                            );
                            node.preparing
                                .store(false, std::sync::atomic::Ordering::Relaxed);
                            continue;
                        }
                    },
                    Err(why) => {
                        super::status::status_event(
                            "upgrade",
                            format!("upgrade to {want}: the gate closed while the release was fetched ({why}); later"),
                        );
                        node.preparing
                            .store(false, std::sync::atomic::Ordering::Relaxed);
                        continue;
                    }
                }
            }
            Err(e) => Err(e),
        };
        node.preparing
            .store(false, std::sync::atomic::Ordering::Relaxed);
        if let Err(e) = outcome {
            crate::event!(
                log::Level::Error,
                "upgrade",
                "upgrade to {want} failed: {e}"
            );
            node.draining
                .store(false, std::sync::atomic::Ordering::Relaxed);
            failed_at.insert(want, now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The v1 gate opens only when every group this server acts for is whole and settled under
    /// the map epoch the node holds, with no repair waiting and no chunk lost; the block store's
    /// missing pieces no longer count.
    #[test]
    fn the_v1_gate_waits_for_every_group_whole_under_the_current_map() {
        use azlin_proto::pghealth::PgHealth;
        let mut h = PgHealth {
            epoch: Some(2),
            acting_pgs: 16384,
            settled: true,
            ..PgHealth::default()
        };
        h.histogram.pgs[6] = 16384;
        assert_eq!(placed_gate(&h, 2), Ok(()));
        assert!(placed_gate(&h, 3).is_err(), "a report under an older epoch");
        let mut short = h.clone();
        short.histogram.pgs[6] -= 1;
        short.histogram.pgs[5] = 1;
        assert!(placed_gate(&short, 2).is_err(), "a group at 5 of 6");
        let mut moving = h.clone();
        moving.settled = false;
        assert!(placed_gate(&moving, 2).is_err(), "not settled");
        let mut lost = h.clone();
        lost.lost_chunks = 1;
        assert!(placed_gate(&lost, 2).is_err(), "a lost chunk");
        let mut none = h.clone();
        none.epoch = None;
        assert!(placed_gate(&none, 2).is_err(), "no report yet");
    }

    /// From two servers on the gate puts a server into maintenance for its reboot; a single
    /// server is the whole cluster, with nobody to count it down or rebuild for it.
    #[test]
    fn the_gate_puts_a_server_into_maintenance_from_two_servers_on() {
        use azlin_proto::placement::map::{ClusterMap, Rule, Server};
        let mut m = ClusterMap::first("eu1", Rule::ONE_SERVER, 0);
        let server = |id: u32| Server {
            id,
            dc: 1,
            name: format!("s{id}"),
            sign_pubkey: String::new(),
            cluster_addr: String::new(),
            public_url: String::new(),
        };
        m.servers.push(server(1));
        assert!(!needs_maintenance(&m));
        m.servers.push(server(2));
        assert!(needs_maintenance(&m));
        const { assert!(MAINTENANCE_SECS >= 600, "longer than a reboot") };
    }

    #[test]
    fn a_node_preparing_an_upgrade_tells_its_peers_it_is_not_ready() {
        // Otherwise two nodes could pass the gate while each fetched the release, and then drain
        // together.
        assert!(ping_ready(true, false));
        assert!(!ping_ready(true, true), "preparing: the peers' gates wait");
        assert!(!ping_ready(false, false));
        for seed in [0u8, 1, 200, 255] {
            assert!(jitter([seed; 8]) <= Duration::from_secs(5));
        }
        const {
            assert!(
                SUMS_MAX <= 1024 * 1024 && KERNEL_MAX <= 64 * 1024 * 1024,
                "RC21"
            )
        };
    }

    /// A local HTTP server answering one GET with a `Content-Length` of `announced` and `sent`
    /// zero bytes of body, then holding the connection open: a client that waits for the rest
    /// of an over-cap body hangs instead of failing.
    async fn serve_once(announced: usize, sent: usize) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 1024];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut buf).await.unwrap();
                if n == 0 {
                    return;
                }
                req.extend_from_slice(&buf[..n]);
            }
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {announced}\r\n\r\n");
            if s.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            let chunk = vec![0u8; 1 << 20];
            let mut left = sent;
            while left > 0 {
                let n = left.min(chunk.len());
                if s.write_all(&chunk[..n]).await.is_err() {
                    return;
                }
                left -= n;
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        });
        format!("http://{addr}/azlin-releases/v9/azlin-v9-cloud-x86.kernel")
    }

    /// `/run` is RAM: a release file announced over init's own limit is refused on its header,
    /// before a byte of it is held, and one of exactly the limit still comes through.
    #[tokio::test]
    async fn a_release_file_announced_over_64_mib_is_refused_before_its_body() {
        assert_eq!(KERNEL_MAX, 64 * 1024 * 1024, "one cap, init's");
        let http = crate::util::http::build_client(Duration::from_secs(30));
        let url = serve_once(64 * 1024 * 1024 + 1, 0).await;
        let refused =
            tokio::time::timeout(Duration::from_secs(10), get_capped(&http, &url, KERNEL_MAX))
                .await
                .expect("refused on the announced length, not after waiting for the body");
        let why = refused.expect_err("over the cap");
        assert!(why.contains("over"), "{why}");

        let url = serve_once(64 * 1024 * 1024, 64 * 1024 * 1024).await;
        let bytes = get_capped(&http, &url, KERNEL_MAX)
            .await
            .expect("at the cap");
        assert_eq!(bytes.len(), 64 * 1024 * 1024);
    }

    /// x86 puts the kernel's built-in command line before the one it is handed, so each kexec
    /// would add it again: the line keeps one token per azlin key and no repeated token, and
    /// stays the same length over any number of upgrades (at 2048 bytes the kernel cuts the
    /// tail, where `azlin.slot` sits).
    #[test]
    fn a_kexec_command_line_holds_each_key_once() {
        let builtin = "console=ttyS0,115200 panic=10 loglevel=5 init=/init azlin.target=cloud-x86";
        // what the kernel shows in /proc/cmdline: its built-in line, then the one it was handed
        let mut proc_cmdline = format!("{builtin} console=tty0 azlin.slot=a");
        let mut lengths = Vec::new();
        let mut handed = String::new();
        for i in 0..40 {
            let next = if i % 2 == 0 { "b" } else { "a" };
            handed = kexec_cmdline(&proc_cmdline, next);
            lengths.push(handed.len());
            proc_cmdline = format!("{builtin} {handed}");
        }
        let tokens: Vec<&str> = handed.split_whitespace().collect();
        for key in ["azlin.slot=", "azlin.target="] {
            let n = tokens.iter().filter(|t| t.starts_with(key)).count();
            assert_eq!(n, 1, "{key}: {handed}");
        }
        assert!(tokens.contains(&"console=tty0") && tokens.contains(&"console=ttyS0,115200"));
        assert!(
            lengths.windows(2).all(|w| w[0] == w[1]),
            "the handed line does not grow: {lengths:?}"
        );
        assert_eq!(
            cmdline_value_in(&handed, "azlin.slot").as_deref(),
            Some("a")
        );
    }

    fn cmdline_value_in(line: &str, key: &str) -> Option<String> {
        line.split_whitespace()
            .find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(String::from))
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    const URL: &str = "https://b1.s3.example/azlin-releases/v2/SHA256SUMS";

    #[test]
    fn a_release_file_comes_from_its_url_then_the_block_s_nodes_by_ip_then_the_mirror() {
        let s = release_sources(
            URL,
            Some("b1.s3.example"),
            &[ip("203.0.113.10"), ip("203.0.113.11")],
            Some("https://mirror.example"),
        );
        assert_eq!(
            s,
            vec![
                Source {
                    url: URL.into(),
                    pin: None
                },
                Source {
                    url: URL.into(),
                    pin: Some(("b1.s3.example".into(), "203.0.113.10:0".parse().unwrap()))
                },
                Source {
                    url: URL.into(),
                    pin: Some(("b1.s3.example".into(), "203.0.113.11:0".parse().unwrap()))
                },
                Source {
                    url: "https://mirror.example/azlin-releases/v2/SHA256SUMS".into(),
                    pin: None
                },
            ]
        );
    }

    /// The control database is asked first; when it cannot answer (down, or no rows for the
    /// version) the URL, the block's nodes and the mirror still serve, so a control-plane outage
    /// is not also an outage of fixes.
    #[tokio::test]
    async fn a_release_file_comes_from_the_control_database_first_and_falls_back_to_the_peers() {
        let origins = release_origins(URL, Some("b1.s3.example"), &[ip("203.0.113.10")], None);
        assert_eq!(origins.first(), Some(&Origin::Control), "{origins:?}");
        assert_eq!(
            origins.len(),
            3,
            "the control database, the URL, one node: {origins:?}"
        );
        // the control plane serves
        let (bytes, from) = first_that_serves(origins.clone(), |o| async move {
            match o {
                Origin::Control => Ok(b"from turso".to_vec()),
                Origin::Http(_) => Err("not asked".to_string()),
            }
        })
        .await
        .unwrap();
        assert_eq!(
            (bytes.as_slice(), from),
            (&b"from turso"[..], Origin::Control)
        );
        // it does not: the URL is down too, the block's node serves
        let (bytes, from) = first_that_serves(origins, |o| async move {
            match o {
                Origin::Control => Err("control plane unreachable".to_string()),
                Origin::Http(Source { pin: None, .. }) => Err("503".to_string()),
                Origin::Http(Source { pin: Some(_), .. }) => Ok(b"from a peer".to_vec()),
            }
        })
        .await
        .unwrap();
        assert_eq!(bytes, b"from a peer");
        assert!(matches!(from, Origin::Http(Source { pin: Some(_), .. })));
    }

    #[test]
    fn another_block_s_release_url_gets_no_ip_fallback_and_no_mirror_none() {
        let s = release_sources(URL, Some("b2.s3.example"), &[ip("203.0.113.20")], None);
        assert_eq!(
            s,
            vec![Source {
                url: URL.into(),
                pin: None
            }],
            "this block's nodes do not serve another block's bucket"
        );
    }

    #[test]
    fn a_release_url_by_address_is_not_pinned_again() {
        let url = "http://127.0.0.1:9001/azlin-releases/v2/SHA256SUMS";
        let s = release_sources(url, Some("127.0.0.1"), &[ip("127.0.0.1")], None);
        assert_eq!(s.len(), 1, "{s:?}");
    }
}
