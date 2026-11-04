//! The node's side of an upgrade. `azctl rollout start` sets `nodes.desired_release`, and this loop
//! sees it on the next control poll. When the gate is open ([`gate`]: with placed storage every
//! placement group whole under the current map and every other server ready; on the block store
//! every peer healthy and no missing pieces in the block; rollouts not halted), it reads the active
//! image of this node's hardware profile at that version from the control database, checks its
//! signed manifest and its phone approval against the compiled-in keys (plus `dev.release_pubkeys`
//! in a dev build), reads the kernel chunk by chunk against the manifest, drains, and hands over:
//!
//! - Under `init` (the image): the kernel and its evidence go to `/run/azlin/next/`, and `ready`
//!   is the signal. init checks everything again, writes the other slot, loads the kernel with
//!   `kexec_file_load` and kexecs into it.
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
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::outcome::Read;
use azlin_proto::release;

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

/// The upgrade gate. The metadata group has a leader; with placed storage (the v1 store) every
/// group this server acts for is whole under the map it holds ([`placed_gate`]) and every other
/// server of the map answers ready, so going down leaves each group the shards the rule keeps
/// elsewhere. Without it, the block store's gate: every peer of the block answers its ping ready
/// and not draining (a newcomer is not ready until its first slot audit ended), the block has no
/// missing piece that could still be rebuilt (a lost chunk does not hold up a rollout), and this
/// node's own repair is done.
pub(crate) async fn gate(node: &Node) -> Result<(), String> {
    if node.raft.leader().await.is_none() {
        return Err("no raft leader".into());
    }
    if node.shards.get().is_some() {
        let current = node
            .control
            .map()
            .and_then(|m| m.current())
            .ok_or("placed storage without a map")?;
        let alone = !needs_maintenance(&current.map);
        placed_gate(
            &node.pg.health(),
            current.memory.epoch,
            alone,
            azlin_proto::units::UnixSecs::new(now()),
        )?;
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
    // the block's missing pieces by the rule `azctl release` reads the heartbeats with: the
    // ones repair can rebuild hold it, a lost chunk's do not (ARCH27 K1-5)
    let k = node.layout().k;
    let missing = match node
        .sm
        .read(move |db| db.missing_rebuildable(None, k, super::status::MISSING_SCAN))
        .await
    {
        Read::Found(n) => Some(n),
        Read::Absent | Read::Failed(_) => Some(azlin_proto::control::MISSING_UNKNOWN),
    };
    let blockers = azlin_proto::control::rollout_blockers(missing, None);
    if !blockers.is_empty() {
        return Err(format!("the block: {}", blockers.join(", ")));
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
/// report, judged at `now`) under the map epoch it holds: the report is fresh, every group it
/// acts for is whole and settled under that epoch
/// ([`azlin_proto::pghealth::settled_under`], the rule azctl's watch and `map apply` use), nothing
/// waits for repair and no chunk is lost. Going down then leaves each group the
/// shards the rule keeps on the other servers. A server that is the whole cluster (`alone`, stage
/// 0) goes down whole anyway, as its planned maintenance: only its groups' redundancy counts
/// then, and a backfill (a disk joined, a disk draining) or a balance move goes on after the
/// reboot where it was (chaos upgrade-during-backfill: the rollout waited for the backfill).
pub fn placed_gate(
    h: &azlin_proto::pghealth::PgHealth,
    map_epoch: u64,
    alone: bool,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
) -> Result<(), String> {
    use azlin_proto::pghealth::{settled_under, SETTLED_FRESH};
    let Some(at) = h.epoch else {
        return Err("the placement-group engine has not reported yet".into());
    };
    if now.get().abs_diff(h.at) > SETTLED_FRESH.get() {
        return Err(format!(
            "the placement-group engine's last report is from {}, more than {} s from now",
            h.at,
            SETTLED_FRESH.get()
        ));
    }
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
    use azlin_proto::pghealth::Priority;
    // a group whose six shards are all at home holds no reboot, whatever copies substitutes
    // still keep (Home: dropped once it is back): under a steady load the writes that met a
    // slow server keep a few such groups waiting, and the rollout waited for good
    // (CHAOSSTORE28 upgrade-in-maintenance: "N group(s) wait for repair" grew 2 -> 1080)
    let holds = |p: &Priority| match p {
        Priority::Lost | Priority::Critical | Priority::Degraded => true,
        Priority::Home => false,
        Priority::Backfill | Priority::Balance | Priority::Scrub => !alone,
    };
    let held: Vec<String> = h
        .backlog
        .iter()
        .filter(|(p, n)| holds(p) && **n > 0)
        .map(|(p, n)| format!("{} {n}", p.as_str()))
        .collect();
    if !held.is_empty() {
        let waiting: u64 = h
            .backlog
            .iter()
            .filter(|(p, _)| holds(p))
            .map(|(_, n)| *n)
            .sum();
        return Err(format!(
            "{waiting} group(s) wait for repair ({})",
            held.join(", ")
        ));
    }
    if !alone && !settled_under(Some(h), map_epoch, now.on(), SETTLED_FRESH) {
        return Err("the placement-group engine has not settled under the current map".into());
    }
    Ok(())
}

/// How long the maintenance flag the upgrade gate sets holds: a reboot takes minutes. It ends on
/// its own, so a server that never comes back from its upgrade is rebuilt after all.
pub const MAINTENANCE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 60);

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
pub(crate) async fn enter_maintenance(node: &Node) -> Result<bool, String> {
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
    let until = t + MAINTENANCE_SECS.to_i64();
    // this server's own facts carry the flag from here on, the report below and the liveness
    // loop's alike
    node.pg.set_server_maintenance(until);
    let entries = node.pg.own_liveness(
        &cur.map,
        me,
        &svc.store,
        azlin_proto::units::UnixSecs::new(t),
    );
    let req = RaftRequest::Liveness {
        reporter: me,
        at: 0,
        entries: entries.into_iter().map(LiveFact::from).collect(),
    };
    match node.propose(req).await {
        Ok(_) => Ok(true),
        Err(e) => {
            node.pg.set_server_maintenance(0);
            Err(format!("its maintenance flag was not committed: {e}"))
        }
    }
}

/// Clears the flag of an upgrade that failed before its reboot: the report without it goes out
/// now, and the group's table drops the flag with it.
pub(crate) async fn leave_maintenance(node: &Node) {
    use azlin_proto::raft::{LiveFact, RaftRequest};
    node.pg.set_server_maintenance(0);
    let (Some(svc), Some(cur), Ok(me)) = (
        node.shards.get(),
        node.control.map().and_then(|m| m.current()),
        u32::try_from(node.node_id),
    ) else {
        return;
    };
    let entries = node.pg.own_liveness(
        &cur.map,
        me,
        &svc.store,
        azlin_proto::units::UnixSecs::new(now()),
    );
    let req = RaftRequest::Liveness {
        reporter: me,
        at: 0,
        entries: entries.into_iter().map(LiveFact::from).collect(),
    };
    if let Err(e) = node.propose(req).await {
        log::warn!(target: "azlin::upgrade", "the maintenance flag stays until its end or the next report: {e}");
    }
}

/// The largest kernel a node fetches and init stages: one limit for both halves, the manifest's
/// check 6. The kernel lands in `/run`, which is RAM.
pub const KERNEL_MAX: usize = azlin_proto::image::KERNEL_CAP as usize;

/// What a node tells its peers in `ping.ready`: ready, and not preparing an upgrade. So two nodes
/// never pass the gate and drain at the same time.
pub fn ping_ready(ready: bool, preparing: bool) -> bool {
    ready && !preparing
}

/// 0-5 s, from random bytes: two nodes that prepared at once do not re-check in step.
pub fn jitter(random: [u8; 8]) -> Duration {
    Duration::from_millis(u64::from_le_bytes(random) % 5001)
}

/// The files s3d leaves in [`NEXT_DIR`] for init, which checks them all again.
pub const MANIFEST_FILE: &str = "manifest.json";
pub const MANIFEST_SIG_FILE: &str = "manifest.sig";
/// The image's phone approvals, one after the other (each ends with its `sig=` line).
pub const APPROVALS_FILE: &str = "approvals";
/// The approver lists of the control database, as JSON `[{"seq","doc","sigs"}]`.
pub const APPROVERS_FILE: &str = "approvers.json";

/// The PCI functions of this machine from sysfs (`<root>/bus/pci/devices/*/class` and the name
/// of each `driver` link): what check 5 holds an image's drivers to. Absent when sysfs has no PCI
/// devices directory (a process-mode node); failed when it, or a function's class, does not read
/// (K5: read as none, check 5 passed an image without the machine's drivers).
pub fn pci_functions(sys: &std::path::Path) -> Read<Vec<azlin_proto::profile::PciFunction>> {
    let dir = match std::fs::read_dir(sys.join("bus/pci/devices")) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Absent,
        Err(e) => return Read::Failed(format!("{}/bus/pci/devices: {e}", sys.display())),
    };
    let mut out = Vec::new();
    for e in dir {
        let e = match e {
            Ok(e) => e,
            Err(e) => return Read::Failed(format!("a PCI device: {e}")),
        };
        let p = e.path();
        let class = match std::fs::read_to_string(p.join("class")) {
            Ok(c) => c.trim().to_string(),
            Err(e) => return Read::Failed(format!("{}/class: {e}", p.display())),
        };
        // no driver link: no driver bound, which check 5 judges as such
        let driver = std::fs::read_link(p.join("driver"))
            .ok()
            .and_then(|l| l.file_name().map(|n| n.to_string_lossy().to_string()));
        out.push(azlin_proto::profile::PciFunction { class, driver });
    }
    Read::Found(out)
}

/// This machine's CPU level from `/proc/cpuinfo`, for check 4.
pub fn cpu_level(arch: azlin_proto::profile::Arch) -> Option<azlin_proto::profile::CpuLevel> {
    let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    azlin_proto::profile::cpu_level_from_cpuinfo(arch, &text)
}

/// The image for `version` from the control database alone: the active image of this node's
/// profile and arch at that version, its manifest checked (checks 1-6: signature and channel,
/// arch, floors, CPU, drivers, size), the phone's approval checked for a release image (check 7),
/// and, under init, the kernel read chunk by chunk against the manifest and handed over in
/// [`NEXT_DIR`] with its evidence. No other source exists: a control plane that does not serve it
/// is an error, and `azctl image push` brings a fix through the admin port instead.
pub async fn prepare(node: &Node, version: &str) -> Result<Plan, String> {
    let profile = node
        .control
        .get()
        .my_node
        .as_ref()
        .and_then(|n| n.profile.clone())
        .ok_or("this node's row names no hardware profile (`azctl node set-site --profile`)")?;
    let arch =
        azlin_proto::profile::Arch::of_this_build().ok_or("this build's arch has no images")?;
    let rows = node
        .control
        .active_images(&profile, arch.as_str())
        .await
        .map_err(|e| format!("images: {e}"))?;
    let row = azlin_proto::image::pick_image(&rows, |r| r.version.as_str(), version, &profile)?;
    let (sigs, approvals) = node
        .control
        .image_evidence(row.id)
        .await
        .map_err(|e| format!("the image's evidence: {e}"))?;
    let lists = node
        .control
        .approver_lists()
        .await
        .map_err(|e| format!("approver lists: {e}"))?;
    stage(
        node,
        version,
        &row.image_slug,
        row.manifest.as_bytes(),
        &sigs,
        &approvals,
        &lists,
        None,
    )
    .await
}

/// An image to install, from the control database ([`prepare`]) or pushed to the admin port
/// (`azctl image push`, `POST /admin/image`): the same checks 1-7 either way, then, under init,
/// the kernel (`kernel`, or read from the control database chunk by chunk) is checked against
/// the manifest and handed over in [`NEXT_DIR`] with its evidence.
#[allow(clippy::too_many_arguments)]
pub async fn stage(
    node: &Node,
    version: &str,
    image_slug: &str,
    manifest: &[u8],
    sigs: &[String],
    approvals: &[String],
    lists: &[azlin_proto::approval::ListRow],
    kernel: Option<Vec<u8>>,
) -> Result<Plan, String> {
    let arch =
        azlin_proto::profile::Arch::of_this_build().ok_or("this build's arch has no images")?;
    let staging = super::platform::Platform::current().under_init();
    let floor = node.floor.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let held = match (&floor.unreadable, &floor.highest) {
        (Some(why), _) => release::HandoverFloor::Unreadable(why.clone()),
        (None, Some(h)) => release::HandoverFloor::At(h.clone()),
        (None, None) => release::HandoverFloor::Open,
    };
    // K5: functions that do not read refuse the staging; check 5 never runs on a guess
    let pci = match staging.then(|| pci_functions(std::path::Path::new("/sys"))) {
        None => None,
        Some(Read::Found(f)) => Some(f),
        Some(Read::Absent) => Some(Vec::new()),
        Some(Read::Failed(e)) => {
            return Err(format!(
                "this machine's PCI functions do not read ({e}): no image is staged on a guess"
            ))
        }
    };
    let view = azlin_proto::image::NodeView {
        arch: Some(arch),
        cpu: staging.then(|| cpu_level(arch)).flatten(),
        pci: pci.as_deref(),
        running: &node.release,
        floor: &held,
        signed_floor: None,
        permission: floor.permission_for(version),
        release_build: !super::dev_build(),
    };
    let keys = trusted_pubkeys(node);
    let mut why = Vec::new();
    let mut accepted = None;
    for sig in sigs {
        match azlin_proto::image::check_manifest(manifest, sig, &keys, &view) {
            Ok(c) => {
                accepted = Some((c, sig.clone()));
                break;
            }
            Err(e) => why.push(e),
        }
    }
    let (checked, sig) = accepted.ok_or_else(|| {
        if why.is_empty() {
            format!("{image_slug} {version} has no signature")
        } else {
            why.join("; ")
        }
    })?;
    if checked.manifest.version != version || checked.manifest.image_slug != image_slug {
        return Err(format!(
            "the image is named {image_slug} {version}, its signed manifest {} {}",
            checked.manifest.image_slug, checked.manifest.version
        ));
    }
    if checked.manifest.channel == azlin_proto::image::Channel::Release || view.release_build {
        let set =
            azlin_proto::approval::walk_chain(None, lists, &keys, checked.manifest.approvers_min)
                .map_err(|e| format!("check 7: {e}"))?;
        azlin_proto::approval::check_activation(
            approvals,
            manifest,
            &checked.manifest,
            &checked.key_id,
            &set,
            now(),
        )?;
    }
    if !staging {
        return Ok(Plan {
            version: version.to_string(),
        });
    }
    let kernel_entry = checked
        .manifest
        .artifact("kernel")
        .ok_or("the manifest lists no kernel")?;
    let kernel = match kernel {
        Some(k) => k,
        None => {
            node.control
                .image_artifact(image_slug, version, kernel_entry)
                .await?
        }
    };
    azlin_proto::image::check_kernel(&checked.manifest, &kernel)?;
    std::fs::create_dir_all(NEXT_DIR).map_err(|e| format!("{NEXT_DIR}: {e}"))?;
    let staged = PathBuf::from(NEXT_DIR).join("kernel");
    crate::util::durable::DurableFile::new(&staged)
        .replace(&kernel)
        .map_err(|e| format!("{}: {e}", staged.display()))?;
    let lists_json = serde_json::to_vec(
        &lists
            .iter()
            .map(|l| serde_json::json!({"seq": l.seq, "doc": l.doc, "sigs": l.sigs}))
            .collect::<Vec<_>>(),
    )
    .map_err(|e| e.to_string())?;
    // init checks the hand-over again before it kexecs: the manifest and its signature, the
    // approvals and the approver lists, the kernel, and (for an allowed downgrade) the permission.
    for (name, bytes) in [
        (MANIFEST_FILE, manifest),
        (MANIFEST_SIG_FILE, sig.as_bytes()),
        (APPROVALS_FILE, approvals.concat().as_bytes()),
        (APPROVERS_FILE, lists_json.as_slice()),
    ] {
        crate::util::durable::DurableFile::new(PathBuf::from(NEXT_DIR).join(name))
            .replace(bytes)
            .map_err(|e| format!("{NEXT_DIR}/{name}: {e}"))?;
    }
    let downgrade = PathBuf::from(NEXT_DIR).join(DOWNGRADE_FILE);
    match floor.permission_for(version) {
        Some(p) => crate::util::durable::DurableFile::new(&downgrade)
            .replace(p.as_bytes())
            .map_err(|e| format!("{}: {e}", downgrade.display()))?,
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

pub(crate) async fn drain(node: &Node) {
    node.draining
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let secs = node.cfg.dev.drain_secs.map_or(
        super::Intervals::AS_BUILT.drain,
        azlin_proto::units::Secs::get,
    );
    log::info!(target: "azlin::upgrade", "draining for {secs} s before the handover");
    tokio::time::sleep(Duration::from_secs(secs)).await;
    // in-flight requests finish; the balancer stopped sending new ones after its health pass
    tokio::time::sleep(Duration::from_secs(2)).await;
}

/// Under init: leave `ready` and wait to be stopped. As a process: become the new release in place.
pub(crate) async fn apply(node: &Node, plan: Plan) -> Result<(), String> {
    if super::platform::Platform::current().under_init() {
        let ready = PathBuf::from(NEXT_DIR).join("ready");
        crate::util::durable::DurableFile::new(&ready)
            .replace(plan.version.as_bytes())
            .map_err(|e| format!("{}: {e}", ready.display()))?;
        super::status::status_event(
            azlin_proto::events::EventKind::Upgrade,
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
            azlin_proto::events::EventKind::Upgrade,
            format!("re-executing as release {} (process mode)", plan.version),
        );
        // the events not sent yet, this one included, wait on the first disk for the new
        // release's start (LEDGER ST-18); exec keeps nothing of this process's memory
        super::status::save_unsent(&super::status::unsent_path(node));
        let err = std::process::Command::new(exe)
            .args(std::env::args().skip(1))
            .env("AZLIN_RELEASE_OVERRIDE", &plan.version)
            .exec();
        Err(format!("exec: {err}"))
    }
    #[cfg(not(unix))]
    {
        let _ = node;
        Err("in-place re-exec needs a Unix host".into())
    }
}

pub async fn run(node: Arc<Node>) {
    let poll = Duration::from_secs(node.cfg.dev.upgrade_poll_secs.map_or(
        super::Intervals::AS_BUILT.upgrade_poll,
        azlin_proto::units::Secs::get,
    ));
    let backoff = i64::try_from(super::Intervals::AS_BUILT.handover_backoff).unwrap_or(i64::MAX);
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
                super::status::status_event(
                    azlin_proto::events::EventKind::Upgrade,
                    format!("upgrade to {want} waits: {why}"),
                );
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
            azlin_proto::events::EventKind::Upgrade,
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
                                azlin_proto::events::EventKind::Upgrade,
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
                                azlin_proto::events::EventKind::Upgrade,
                                format!("upgrade to {want}: {why}; later"),
                            );
                            node.preparing
                                .store(false, std::sync::atomic::Ordering::Relaxed);
                            continue;
                        }
                    },
                    Err(why) => {
                        super::status::status_event(
                            azlin_proto::events::EventKind::Upgrade,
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
        assert_eq!(
            placed_gate(&h, 2, false, azlin_proto::units::UnixSecs::new(0)),
            Ok(())
        );
        assert!(
            placed_gate(&h, 3, false, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "a report under an older epoch"
        );
        let mut short = h.clone();
        short.histogram.pgs[6] -= 1;
        short.histogram.pgs[5] = 1;
        assert!(
            placed_gate(&short, 2, false, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "a group at 5 of 6"
        );
        assert!(
            placed_gate(&short, 2, true, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "alone too"
        );
        let mut moving = h.clone();
        moving.settled = false;
        assert!(
            placed_gate(&moving, 2, false, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "not settled"
        );
        let mut lost = h.clone();
        lost.lost_chunks = 1;
        assert!(
            placed_gate(&lost, 2, false, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "a lost chunk"
        );
        let mut none = h.clone();
        none.epoch = None;
        assert!(
            placed_gate(&none, 2, false, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "no report yet"
        );
    }

    /// ARCH27 K1-4 (RF6): the gate read the engine's `settled` alone, so a report that stopped
    /// coming (an engine stuck for an hour) still opened it; it judges by the rule azctl's watch
    /// and `map apply` use, freshness included.
    #[test]
    fn k1_4_the_v1_gate_takes_no_stale_engine_report_as_settled() {
        use azlin_proto::pghealth::{PgHealth, SETTLED_FRESH};
        let at = 4_000_000_000;
        let mut h = PgHealth {
            at,
            epoch: Some(2),
            settled_epoch: Some(2),
            acting_pgs: 16384,
            settled: true,
            ..PgHealth::default()
        };
        h.histogram.pgs[6] = 16384;
        assert_eq!(
            placed_gate(&h, 2, false, azlin_proto::units::UnixSecs::new(at + 30)),
            Ok(())
        );
        let late = at + SETTLED_FRESH.to_i64() + 1;
        assert!(
            placed_gate(&h, 2, false, azlin_proto::units::UnixSecs::new(late)).is_err(),
            "a stale report"
        );
        assert!(
            placed_gate(&h, 2, true, azlin_proto::units::UnixSecs::new(late)).is_err(),
            "alone too"
        );
        h.settled_epoch = Some(1);
        assert!(
            placed_gate(&h, 2, false, azlin_proto::units::UnixSecs::new(at + 30)).is_err(),
            "settled only under an older epoch"
        );
    }

    /// A server that is the whole cluster (stage 0) goes down whole for its upgrade whatever it
    /// does: a backfill of a disk that joined (whole groups moving) does not hold its rollout,
    /// and goes on after the reboot (chaos upgrade-during-backfill waited 90 s on "N group(s)
    /// wait for repair"); a group short of shards still does. With other servers the moves hold
    /// it: a group mid-move may keep a third shard on the server going down.
    #[test]
    fn a_lone_server_upgrades_during_a_backfill_but_not_while_a_group_is_short() {
        use azlin_proto::pghealth::{PgHealth, Priority};
        let mut h = PgHealth {
            epoch: Some(2),
            acting_pgs: 16384,
            settled: false,
            ..PgHealth::default()
        };
        h.histogram.pgs[6] = 16384;
        h.backlog.insert(Priority::Backfill, 26);
        assert_eq!(
            placed_gate(&h, 2, true, azlin_proto::units::UnixSecs::new(0)),
            Ok(())
        );
        assert!(
            placed_gate(&h, 2, false, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "with other servers"
        );
        h.backlog.insert(Priority::Degraded, 1);
        assert!(
            placed_gate(&h, 2, true, azlin_proto::units::UnixSecs::new(0)).is_err(),
            "a group at 5 of 6 waits"
        );
    }

    /// CHAOSSTORE28 upgrade-in-maintenance: groups whose six shards are home and whose
    /// substitutes still hold copies (Home) held the rollout of the last server for good under
    /// the load. They hold nobody now; a group mid-move still does, and the wait names its kind.
    #[test]
    fn chaosstore28_groups_at_home_hold_no_reboot() {
        use azlin_proto::pghealth::{PgHealth, Priority};
        let mut h = PgHealth {
            epoch: Some(2),
            acting_pgs: 5380,
            settled: true,
            ..PgHealth::default()
        };
        h.histogram.pgs[6] = 5380;
        h.backlog.insert(Priority::Home, 1080);
        assert_eq!(
            placed_gate(&h, 2, false, azlin_proto::units::UnixSecs::new(0)),
            Ok(())
        );
        h.backlog.insert(Priority::Backfill, 3);
        let why = placed_gate(&h, 2, false, azlin_proto::units::UnixSecs::new(0)).unwrap_err();
        assert!(
            why.starts_with("3 group(s)") && why.contains("backfill 3"),
            "{why}"
        );
        assert!(!why.contains("home"), "{why}");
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
        const { assert!(MAINTENANCE_SECS.to_i64() >= 600, "longer than a reboot") };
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
        const { assert!(KERNEL_MAX <= 64 * 1024 * 1024, "RC21") };
    }

    /// x86 puts the kernel's built-in command line before the one it is handed, so each kexec
    /// would add it again: the line keeps one token per azlin key and no repeated token, and
    /// stays the same length over any number of upgrades (at 2048 bytes the kernel cuts the
    /// tail, where `azlin.slot` sits).
    #[test]
    fn a_kexec_command_line_holds_each_key_once() {
        let builtin = "console=ttyS0,115200 panic=10 loglevel=5 init=/init azlin.soak=600";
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
        for key in ["azlin.slot=", "azlin.soak="] {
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

    /// The node reads what its own sysfs says about its disk and NIC controllers: the class and the
    /// driver each is bound to, which check 5 holds an image's drivers to.
    #[test]
    fn the_pci_functions_come_from_sysfs_with_their_drivers() {
        let sys = tempfile::tempdir().unwrap();
        let devs = sys.path().join("bus/pci/devices");
        let drivers = sys.path().join("bus/pci/drivers");
        for (addr, class, driver) in [
            ("0000:18:00.0", "0x010700\n", Some("mpt3sas")),
            ("0000:02:00.0", "0x020000\n", None),
        ] {
            std::fs::create_dir_all(devs.join(addr)).unwrap();
            std::fs::write(devs.join(addr).join("class"), class).unwrap();
            if let Some(d) = driver {
                std::fs::create_dir_all(drivers.join(d)).unwrap();
                std::os::unix::fs::symlink(drivers.join(d), devs.join(addr).join("driver"))
                    .unwrap();
            }
        }
        let mut f = pci_functions(sys.path()).required("the functions").unwrap();
        f.sort_by(|a, b| a.class.cmp(&b.class));
        assert_eq!(f.len(), 2);
        assert_eq!(
            (f[0].class.as_str(), f[0].driver.as_deref()),
            ("0x010700", Some("mpt3sas"))
        );
        assert_eq!(f[1].driver, None);
        assert_eq!(pci_functions(&sys.path().join("nothing")), Read::Absent);
    }

    /// K5 (ARCH27 PATTERN upgrade.rs:340): a PCI function whose class does not read fails the
    /// read, never "no functions": read as none, check 5 passed an image without the machine's
    /// drivers, and the node would boot without its disk or NIC controller.
    #[test]
    fn k5_a_pci_function_that_does_not_read_is_no_empty_machine() {
        let sys = tempfile::tempdir().unwrap();
        let dev = sys.path().join("bus/pci/devices/0000:18:00.0");
        std::fs::create_dir_all(&dev).unwrap();
        // the class is a directory: it does not read as a file
        std::fs::create_dir(dev.join("class")).unwrap();
        let read = pci_functions(sys.path());
        assert!(
            read.is_failed(),
            "K5: an unreadable function reads as {read:?}"
        );
    }
}
