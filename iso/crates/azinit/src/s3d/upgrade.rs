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
//! - As a plain process (`dev up`): the node writes the version into [`NEXT_RELEASE`] beside its
//!   node.toml and ends. The keeper of the local environment (`azctl node-keeper`) starts it again with
//!   `--release VERSION`, so the rolling-upgrade scenario can be tested without a kernel. The node
//!   cannot do it itself: its locks refuse the start of a program.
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

pub mod at_home;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::outcome::Read;
use azlin_proto::release;
use azlin_proto::units::{NodeClock, Secs, UnixSecs};
use serde::{Deserialize, Serialize};

use super::release_floor::Floor;
use super::{BuildKind, Node};
use crate::util::durable::{Durable, DurableFile};
use crate::util::now;

pub const NEXT_DIR: &str = crate::contract::files::next::DIR;
/// The downgrade permission in [`NEXT_DIR`], when the operator allowed this version below the floor.
pub const DOWNGRADE_FILE: &str = crate::contract::files::next::DOWNGRADE;

/// A release that passed its checks, ready to hand over.
pub struct Plan {
    /// The release to run.
    pub version: String,
}

fn trusted_pubkeys(node: &Node) -> Vec<String> {
    trusted_release_keys(&node.cfg.dev.release_pubkeys)
}

/// The approver lists this image was built with (`AZLIN_APPROVERS_ANCHOR`): where the chain of the
/// lists starts for s3d, and for an init that holds none.
pub fn approver_anchors() -> Vec<azlin_proto::approval::Anchor> {
    azlin_proto::approval::Anchor::compiled(option_env!("AZLIN_APPROVERS_ANCHOR"))
}

/// The release keys a node trusts: the compiled-in ones (`AZLIN_RELEASE_PUBKEY`, comma-separated),
/// of them production keys only, and, in a dev build only, node.toml's `[dev] release_pubkeys` (a
/// release build ignores `[dev]`, and a node of the shipped test cluster, which takes the rest of
/// `[dev]`, ignores its keys). A test key that was compiled in by mistake counts nowhere.
/// init checks a hand-over against the same list.
pub fn trusted_release_keys(dev_keys: &[String]) -> Vec<String> {
    let compiled = option_env!("AZLIN_RELEASE_PUBKEY").unwrap_or("");
    let mut v = azlin_proto::relkey::release_only(
        compiled.split(',').map(|k| k.trim().to_string()).collect(),
    );
    if super::BUILD == super::BuildKind::Dev {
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
/// server of the map answers ready and says the same of its own groups and disks ([`at_home`]), so going down leaves
/// each group the shards the rule keeps elsewhere. Without it, the block store's gate: every peer of the block answers its ping ready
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
        let mut me = format!("server {}", node.node_id);
        let mut others = Vec::new();
        for s in current.map.members() {
            if u64::from(s.id) == node.node_id {
                me.clone_from(&s.name);
                continue;
            }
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
            others.push((s.id, s.name.clone()));
        }
        if others.is_empty() {
            return Ok(());
        }
        return at_home::everywhere(node, me, &others).await;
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
    #[expect(
        clippy::disallowed_methods,
        reason = "X-ARCH30-1: settled_under still takes an unnamed-clock time (PgHealth::at is a raw stamp of the node's own clock): type it and this goes"
    )]
    if !alone && !settled_under(Some(h), map_epoch, now.on(), SETTLED_FRESH) {
        if h.paused {
            return Err(
                "the repair is paused, so nobody knows whether every shard is at home".into(),
            );
        }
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
    map.members().count() > 1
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
pub const MANIFEST_FILE: &str = crate::contract::files::next::MANIFEST;
pub const MANIFEST_SIG_FILE: &str = crate::contract::files::next::MANIFEST_SIG;
/// The image's phone approvals, one after the other (each ends with its `sig=` line).
pub const APPROVALS_FILE: &str = crate::contract::files::next::APPROVALS;
/// The approver lists of the control database, as JSON `[{"seq","doc","sigs"}]`.
pub const APPROVERS_FILE: &str = crate::contract::files::next::APPROVERS;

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
        release_build: !node.kind().is_dev(),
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
        let set = azlin_proto::approval::walk_chain(
            None,
            &approver_anchors(),
            lists,
            &keys,
            checked.manifest.approvers_min,
        )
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
    leave_in(
        Path::new(NEXT_DIR),
        &Leave {
            kernel: &kernel,
            manifest,
            sig: &sig,
            approvals,
            lists,
            permission: floor.permission_for(version),
        },
    )?;
    Ok(Plan {
        version: version.to_string(),
    })
}

/// What s3d leaves in the hand-over directory for init, which checks all of it again.
pub struct Leave<'a> {
    /// The kernel, checked against the manifest.
    pub kernel: &'a [u8],
    /// The signed manifest, and the one signature of it that was accepted.
    pub manifest: &'a [u8],
    pub sig: &'a str,
    /// The image's phone approvals, and the approver lists of the control database.
    pub approvals: &'a [String],
    pub lists: &'a [azlin_proto::approval::ListRow],
    /// The release key's permission to run this version below the floor, when the operator gave one.
    pub permission: Option<&'a str>,
}

/// Writes the hand-over into `dir` ([`NEXT_DIR`]; `/run/azlin/next` is s3d's): the kernel, then the
/// manifest, its signature, the approvals and the approver lists, then the downgrade permission, or
/// no permission file when there is none, so that one an earlier hand-over left is not carried over
/// to this version. `ready` ([`ready_in`]) is the signal that all of it is there.
pub fn leave_in(dir: &Path, leave: &Leave<'_>) -> Result<(), String> {
    use crate::contract::files::next;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let staged = dir.join(next::KERNEL);
    DurableFile::new(&staged)
        .replace(leave.kernel)
        .map_err(|e| format!("{}: {e}", staged.display()))?;
    let lists_json = serde_json::to_vec(
        &leave
            .lists
            .iter()
            .map(|l| serde_json::json!({"seq": l.seq, "doc": l.doc, "sigs": l.sigs}))
            .collect::<Vec<_>>(),
    )
    .map_err(|e| e.to_string())?;
    // init checks the hand-over again before it kexecs: the manifest and its signature, the
    // approvals and the approver lists, the kernel, and (for an allowed downgrade) the permission.
    for (name, bytes) in [
        (MANIFEST_FILE, leave.manifest),
        (MANIFEST_SIG_FILE, leave.sig.as_bytes()),
        (APPROVALS_FILE, leave.approvals.concat().as_bytes()),
        (APPROVERS_FILE, lists_json.as_slice()),
    ] {
        DurableFile::new(dir.join(name))
            .replace(bytes)
            .map_err(|e| format!("{}/{name}: {e}", dir.display()))?;
    }
    let downgrade = dir.join(DOWNGRADE_FILE);
    match leave.permission {
        Some(p) => DurableFile::new(&downgrade)
            .replace(p.as_bytes())
            .map_err(|e| format!("{}: {e}", downgrade.display()))?,
        None => match std::fs::remove_file(&downgrade) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", downgrade.display())),
        },
    }
    Ok(())
}

/// The signal for init in `dir`: everything of `version` is staged ([`leave_in`]).
pub fn ready_in(dir: &Path, version: &str) -> Result<(), String> {
    let ready = dir.join(crate::contract::files::next::READY);
    DurableFile::new(&ready)
        .replace(version.as_bytes())
        .map_err(|e| format!("{}: {e}", ready.display()))
}

/// init's refusal of the hand-over in `dir`, when it left one: why. The file is taken away, so the
/// next hand-over does not meet this one's refusal. A refusal that does not read is still a
/// refusal (its text says so), never an absent one.
pub fn take_failure_in(dir: &Path) -> Option<String> {
    let failed = dir.join(crate::contract::files::next::FAILED);
    let why = match std::fs::read_to_string(&failed) {
        Ok(text) => text.trim().to_string(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => format!("(init's reason does not read: {e})"),
    };
    if let Err(e) = std::fs::remove_file(&failed) {
        log::warn!(target: "azlin::upgrade", "{}: {e}; the refusal stays and meets the next hand-over", failed.display());
    }
    Some(why)
}

pub(crate) async fn drain(node: &Node) {
    node.draining
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let secs = node
        .cfg
        .dev
        .drain_secs
        .map_or(node.intervals().drain, azlin_proto::units::Secs::get);
    log::info!(target: "azlin::upgrade", "draining for {secs} s before the handover");
    tokio::time::sleep(Duration::from_secs(secs)).await;
    // in-flight requests finish; the balancer stopped sending new ones after its health pass
    tokio::time::sleep(Duration::from_secs(2)).await;
}

/// The file in which a node of the local environment names the release that it wants to be started as.
/// It lies in the folder of the node's node.toml.
pub const NEXT_RELEASE: &str = "next-release";

/// The longest version in [`NEXT_RELEASE`].
const NEXT_RELEASE_MAX: usize = 64;

/// The version that the text of a [`NEXT_RELEASE`] file names.
///
/// # Errors
/// The text is no version: letters, digits, `.`, `-`, `_` and `+`, 64 of them at most, the first a
/// letter or a digit.
pub fn next_release_of(text: &str) -> Result<String, String> {
    let version = text.trim_end_matches('\n');
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+');
    let begins = version.starts_with(|c: char| c.is_ascii_alphanumeric());
    if begins && version.len() <= NEXT_RELEASE_MAX && version.chars().all(plain) {
        Ok(version.to_string())
    } else {
        Err(format!("{NEXT_RELEASE} names no release"))
    }
}

/// The release that the node wants to be started as; none when there is no such file.
///
/// # Errors
/// The file does not read, or [`next_release_of`] refuses its text.
pub fn read_next_release(file: &Path) -> Result<Option<String>, String> {
    use std::io::Read as _;
    let opened = match std::fs::File::open(file) {
        Ok(opened) => opened,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let mut text = String::new();
    // one line and a little more, so that a long file is refused and not read to its end
    opened
        .take(NEXT_RELEASE_MAX as u64 + 2)
        .read_to_string(&mut text)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    next_release_of(&text).map(Some)
}

/// Leaves `version` in the folder of the node.toml at `node_toml` for the keeper.
///
/// # Errors
/// No release ([`next_release_of`]), or the file cannot be written.
#[cfg(feature = "local")]
fn leave_next_release(node_toml: &Path, version: &str) -> Result<(), String> {
    next_release_of(version)?;
    let file = node_toml.with_file_name(NEXT_RELEASE);
    DurableFile::new(&file)
        .replace(version.as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Takes away the version that an earlier run of the node at `node_toml` left for the keeper, for good: after a
/// power cut the file would otherwise be back, and the keeper would start a release that was asked for long ago.
///
/// # Errors
/// The file is there and cannot be removed.
#[cfg(feature = "local")]
pub(super) fn forget_next_release(node_toml: &Path) -> std::io::Result<()> {
    DurableFile::new(node_toml.with_file_name(NEXT_RELEASE)).remove()
}

/// Under init: leave `ready` and wait to be stopped. As a process: leave the version for the keeper and
/// end.
pub(crate) async fn apply(node: &Node, plan: Plan) -> Result<(), String> {
    if super::platform::Platform::current().under_init() {
        ready_in(Path::new(NEXT_DIR), &plan.version)?;
        super::status::status_event(
            azlin_proto::events::EventKind::Upgrade,
            format!("handing over to init for {}", plan.version),
        );
        // init stages the other slot and kexecs. If it cannot, it leaves `failed`, and the loop
        // tries again later.
        for _ in 0..600 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Some(why) = take_failure_in(Path::new(NEXT_DIR)) {
                return Err(format!("init could not kexec: {why}"));
            }
        }
        return Err("init did not take the handover within 10 minutes".into());
    }
    #[cfg(feature = "local")]
    {
        leave_next_release(&node.node_toml, &plan.version)?;
        super::status::status_event(
            azlin_proto::events::EventKind::Upgrade,
            format!(
                "ending, to be started as release {} (process mode)",
                plan.version
            ),
        );
        // the events not sent yet, this one included, wait on the first disk for the new
        // release's start (LEDGER ST-18)
        super::status::save_unsent(&super::status::unsent_path(node));
        std::process::exit(0);
    }
    #[cfg(not(feature = "local"))]
    {
        let _ = node;
        Err(
            "a node without init is one of the local test cluster, and this build starts none"
                .into(),
        )
    }
}

/// The state-home file that remembers the releases this node handed over to init (K4).
pub const HANDOVER_FILE: &str = "handovers.json";

/// How long a release this node handed over to init, and does not run, is not handed over again
/// while the control row still asks for it. It is init's quiet period between two rollbacks
/// (`init::upgrade::ROLLBACK_QUIET_SECS` is this constant): init rolls a crash-looping release
/// back once a day, so a second hand-over of the same release inside that day could not be rolled
/// back again, and the node would stay on the bad slot with s3d down (REVIEW28 B2-2).
pub const HANDOVER_QUIET: Secs = Secs::new(24 * 3600);

/// The quiet period of a build: a release image keeps init's day; the dev suites (process mode, no
/// init) run in seconds.
pub const fn handover_quiet(kind: BuildKind) -> Secs {
    match kind {
        BuildKind::Dev => Secs::new(30),
        BuildKind::Release => HANDOVER_QUIET,
    }
}

/// The releases handed over to init that the control row still asks for, and when (this node's
/// clock). The node's only memory of a hand-over that worked and whose release did not come up:
/// the process is replaced by the hand-over, so a local of [`run`] forgets it, and after init's
/// rollback the old release would hand the node over to the same bad release again, minutes
/// after the boot (the row still asks for it), until init's quiet period forbids the rollback.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handovers {
    #[serde(default)]
    tried: BTreeMap<String, UnixSecs<NodeClock>>,
}

impl Handovers {
    /// The node hands over to `version` at `at`.
    pub fn record(&mut self, version: &str, at: UnixSecs<NodeClock>) {
        self.tried.insert(version.to_string(), at);
    }

    /// The hand-over to `version` did not happen after all (init took it back at once).
    pub fn forget(&mut self, version: &str) {
        self.tried.remove(version);
    }

    /// Keeps what `desired` still asks for; the row asking for another release (or none) ends the
    /// memory of the others. A release that ran and was rolled back later stays remembered while
    /// the row asks for it.
    pub fn keep_only(&mut self, desired: Option<&str>) {
        self.tried.retain(|v, _| Some(v.as_str()) == desired);
    }

    /// Why `want` is not handed over again: it was, `quiet` has not passed, and the node does not
    /// run it. A stamp from the future (a clock that stepped back) keeps it blocked.
    pub fn blocks(
        &self,
        want: &str,
        running: &str,
        now: UnixSecs<NodeClock>,
        quiet: Secs,
    ) -> Option<String> {
        if want == running {
            return None;
        }
        let at = *self.tried.get(want)?;
        match now.since(at) {
            Some(age) if age >= quiet => None,
            _ => Some(format!(
                "handed over to it at {} and the node runs {running}: not tried again for {} s \
                 unless the row stops asking for it (init rolls a release back once a day)",
                azlin_proto::time::rfc3339(at.get()),
                quiet.get()
            )),
        }
    }
}

/// Writes the hand-over of `want` down before it is made: init may take the machine away at once,
/// and a release that crash-loops must find the record on the next boot. A record that cannot be
/// written means no hand-over.
fn record_handover(
    memory: &Durable<Handovers>,
    want: &str,
    now: UnixSecs<NodeClock>,
) -> Result<(), String> {
    let ((), saved) = memory.update(|h| h.record(want, now));
    saved.map_err(|e| {
        format!(
            "the hand-over to {want} could not be recorded ({HANDOVER_FILE}: {e}): not handed over"
        )
    })
}

/// Ends the memory of every release the control row stopped asking for. Only on a fresh control
/// state that holds this node's row: a cache that lost the row forgets nothing.
fn sync_handovers(memory: &Durable<Handovers>, desired: Option<&str>, fresh: bool) {
    if !fresh {
        return;
    }
    let ((), saved) = memory.update(|h| h.keep_only(desired));
    if let Err(e) = saved {
        log::warn!(target: "azlin::upgrade", "{HANDOVER_FILE}: {e}");
    }
}

/// Whether the loop acts on the row's `want` now. A halt (`rollout_halt`) freezes the way forward;
/// the way back stays open: a downgrade the operator allowed with a release key's permission
/// (`azctl rollback --permission`) is followed under a halt. `azctl rollback` and the runbook call
/// a rollback the way out of a halt, and the alerts send the operator to halt first (REVIEW28 N1:
/// the halt was checked before the row was read, so the rollback was written and never taken).
fn follows_row(halted: bool, want: &str, floor: &Floor, now: UnixSecs<NodeClock>) -> bool {
    !halted || floor.allowed(want, now)
}

pub async fn run(node: Arc<Node>) {
    let poll = Duration::from_secs(
        node.cfg
            .dev
            .upgrade_poll_secs
            .map_or(node.intervals().upgrade_poll, azlin_proto::units::Secs::get),
    );
    let backoff = i64::try_from(node.intervals().handover_backoff).unwrap_or(i64::MAX);
    let quiet = handover_quiet(node.kind());
    let mut failed_at: HashMap<String, i64> = HashMap::new();
    let mut last_wait: Option<(String, i64)> = None;
    // the releases handed over to init, across the restarts a hand-over makes (this loop is its
    // only user): `failed_at` above dies with the process the hand-over replaces
    let (handovers, problem) = Durable::<Handovers>::load(
        Some(DurableFile::new(
            node.home.file(super::state::StateFile::Handovers),
        )),
        1 << 20,
    );
    if let Some(why) = problem {
        log::warn!(target: "azlin::upgrade", "{HANDOVER_FILE}: {why}; starting without a memory of hand-overs");
    }
    tokio::time::sleep(poll).await;
    loop {
        tokio::time::sleep(poll).await;
        if node.control.removed() {
            // Out of the block: nothing to upgrade into.
            continue;
        }
        let (halted, desired, fresh) = {
            let st = node.control.get();
            (
                st.config("rollout_halt") == Some("1"),
                st.my_node.as_ref().and_then(|n| n.desired_release.clone()),
                st.my_node.is_some() && node.control.is_fresh(),
            )
        };
        sync_handovers(&handovers, desired.as_deref(), fresh);
        let want = match desired {
            Some(v) if v != node.release => v,
            _ => continue,
        };
        let followed = {
            let floor = node.floor.lock().unwrap_or_else(|p| p.into_inner());
            follows_row(halted, &want, &floor, UnixSecs::new(now()))
        };
        if !followed {
            continue;
        }
        if failed_at.get(&want).is_some_and(|t| now() - t < backoff) {
            continue;
        }
        if let Some(why) =
            handovers.with(|h| h.blocks(&want, &node.release, UnixSecs::new(now()), quiet))
        {
            let repeat = last_wait
                .as_ref()
                .is_some_and(|(w, at)| w == &why && now() - at < 3600);
            if !repeat {
                log::error!(target: "azlin::upgrade", "upgrade to {want} refused: {why}");
                last_wait = Some((why, now()));
            }
            continue;
        }
        // Never below the highest release this node ran, unless the operator allowed it, and never
        // a version the floor cannot order (a dev build's test labels excepted: the chaos suite
        // rolls them out in process mode, where no init stages anything).
        let refused = if release::version_key(&want).is_none() && !node.kind().is_dev() {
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
                            // written first, handed over second: init may take the machine away
                            // at once, and the release that comes up (or the one init rolls back
                            // to) reads this record before it hands over again
                            let applied =
                                match record_handover(&handovers, &want, UnixSecs::new(now())) {
                                    Ok(()) => apply(&node, plan).await,
                                    Err(e) => Err(e),
                                };
                            if applied.is_err() {
                                // init took it back (`failed`, or 10 minutes): the 600 s backoff
                                // below is the rule then, not the day of a hand-over that worked
                                let ((), saved) = handovers.update(|h| h.forget(&want));
                                if let Err(e) = saved {
                                    log::warn!(target: "azlin::upgrade", "{HANDOVER_FILE}: {e}");
                                }
                                if flagged {
                                    leave_maintenance(&node).await;
                                }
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

    /// A node of the local environment leaves the release it wants for the keeper, and its next start
    /// takes the file away, so that a later stop does not bring it back.
    #[cfg(feature = "local")]
    #[test]
    fn the_next_release_goes_through_a_file_beside_node_toml() {
        let dir = tempfile::tempdir().unwrap();
        let node_toml = dir.path().join("node.toml");
        let file = dir.path().join(NEXT_RELEASE);
        assert_eq!(read_next_release(&file), Ok(None));
        leave_next_release(&node_toml, "v-chaos-7").unwrap();
        assert_eq!(read_next_release(&file), Ok(Some("v-chaos-7".into())));
        forget_next_release(&node_toml).unwrap();
        assert_eq!(read_next_release(&file), Ok(None));
        forget_next_release(&node_toml).unwrap();
        assert!(leave_next_release(&node_toml, "two words").is_err());
        assert_eq!(read_next_release(&file), Ok(None), "nothing was left");
    }

    #[test]
    fn a_release_name_is_one_short_word() {
        let longest = "9".repeat(NEXT_RELEASE_MAX);
        for good in ["2026.12.30", "v-chaos-7", "1.0.0+a_b", longest.as_str()] {
            assert_eq!(next_release_of(good), Ok(good.to_string()));
        }
        assert_eq!(next_release_of("9.9\n"), Ok("9.9".into()), "one line");
        let longer = "9".repeat(NEXT_RELEASE_MAX + 1);
        for bad in ["", "\n", "-x", "a b", "a/b", "a\nb", "é", longer.as_str()] {
            assert!(next_release_of(bad).is_err(), "{bad:?}");
        }
    }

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
        use azlin_proto::placement::map::{Rule, Server, ServerState};
        let mut m = azlin_proto::placement::fixture::first("eu1", Rule::ONE_SERVER, 0);
        let server = |id: u32| Server {
            id,
            dc: 1,
            name: format!("s{id}"),
            ..azlin_proto::placement::fixture::server(id, 1)
        };
        m.servers.push(server(1));
        assert!(!needs_maintenance(&m));
        m.servers.push(server(2));
        assert!(needs_maintenance(&m));
        m.servers[0].state = ServerState::Removed;
        assert!(!needs_maintenance(&m), "the other one was removed");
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

    fn node_time(t: i64) -> UnixSecs<NodeClock> {
        UnixSecs::new(t)
    }

    fn handovers_file(dir: &std::path::Path) -> DurableFile {
        DurableFile::new(dir.join(HANDOVER_FILE))
    }

    /// REVIEW28 B2-2: a hand-over that worked and whose release did not come up never reached the
    /// loop's `failed_at` (the process was replaced); after init's rollback the old release
    /// started again with an empty map, read the same row, and handed the node over to the same
    /// bad release minutes after the boot, until init's quiet period forbade the second rollback
    /// and the node stayed on the bad slot with s3d down. The record of a hand-over is kept until
    /// the row stops asking for the release.
    #[test]
    fn a_release_handed_over_and_not_running_is_not_handed_over_again_within_the_quiet_period() {
        let t = node_time(1_000_000);
        let mut h = Handovers::default();
        assert_eq!(
            h.blocks("vBAD", "vOLD", t, HANDOVER_QUIET),
            None,
            "nothing handed over yet"
        );
        h.record("vBAD", t);
        let why = h
            .blocks("vBAD", "vOLD", t.plus(Secs::new(300)), HANDOVER_QUIET)
            .expect("handed over five minutes ago and the node runs the old release");
        assert!(why.contains("vOLD") && why.contains("86400 s"), "{why}");
        assert_eq!(
            h.blocks("vBAD", "vBAD", t.plus(Secs::new(300)), HANDOVER_QUIET),
            None,
            "the node runs it: nothing to hand over"
        );
        assert_eq!(
            h.blocks("vOTHER", "vOLD", t.plus(Secs::new(300)), HANDOVER_QUIET),
            None,
            "another release is not blocked"
        );
        let last = Secs::new(HANDOVER_QUIET.get() - 1);
        assert!(
            h.blocks("vBAD", "vOLD", t.plus(last), HANDOVER_QUIET)
                .is_some(),
            "one second before the end of the quiet period"
        );
        assert_eq!(
            h.blocks("vBAD", "vOLD", t.plus(HANDOVER_QUIET), HANDOVER_QUIET),
            None,
            "a node that needs a second try gets it after the quiet period"
        );
        assert!(
            h.blocks("vBAD", "vOLD", t.minus(Secs::new(10)), HANDOVER_QUIET)
                .is_some(),
            "a stamp from the future (the clock stepped back) keeps it blocked"
        );
        // the row asking for something else, or nothing, ends the memory; asking for it keeps it
        let mut cleared = h.clone();
        cleared.keep_only(None);
        assert_eq!(cleared, Handovers::default());
        let mut other = h.clone();
        other.keep_only(Some("vOTHER"));
        assert_eq!(other, Handovers::default());
        let mut same = h.clone();
        same.keep_only(Some("vBAD"));
        assert_eq!(same, h);
        // a hand-over init took back at once is forgotten
        let mut taken_back = h.clone();
        taken_back.forget("vBAD");
        assert_eq!(taken_back, Handovers::default());
    }

    /// The record is the one thing the replaced process leaves for the release that comes next:
    /// it must be on disk when the hand-over is made, and read back by the next process.
    #[test]
    fn the_hand_over_memory_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let t = node_time(2_000_000);
        let (first, problem) =
            Durable::<Handovers>::load(Some(handovers_file(dir.path())), 1 << 20);
        assert_eq!(problem, None, "no file yet is an empty memory");
        record_handover(&first, "vBAD", t).unwrap();
        let before = first.get();
        drop(first);
        let (second, problem) =
            Durable::<Handovers>::load(Some(handovers_file(dir.path())), 1 << 20);
        assert_eq!(problem, None);
        assert_eq!(second.get(), before, "the next process finds the record");
        assert!(second
            .with(|h| h.blocks("vBAD", "vOLD", t.plus(Secs::new(60)), HANDOVER_QUIET))
            .is_some());
    }

    /// A hand-over whose record cannot be written is not made: the release that comes up would
    /// find no record, and the old one would hand the node over again after init's rollback.
    #[test]
    fn a_hand_over_whose_record_cannot_be_written_is_not_made() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-dir");
        let (memory, _) = Durable::<Handovers>::load(Some(handovers_file(&missing)), 1 << 20);
        let why = record_handover(&memory, "vBAD", node_time(3_000_000))
            .expect_err("the directory is not there");
        assert!(
            why.contains("vBAD") && why.contains(HANDOVER_FILE) && why.contains("not handed over"),
            "{why}"
        );
        // and one that can be written is
        let (memory, _) = Durable::<Handovers>::load(Some(handovers_file(dir.path())), 1 << 20);
        assert_eq!(
            record_handover(&memory, "vBAD", node_time(3_000_000)),
            Ok(())
        );
    }

    /// A control cache that lost this node's row (or is not fresh) forgets nothing: a release
    /// the row asked for stays remembered across a poll that failed.
    #[test]
    fn a_stale_control_state_does_not_end_the_memory_of_a_hand_over() {
        let t = node_time(4_000_000);
        let (memory, _) = Durable::<Handovers>::load(None, 1 << 20);
        record_handover(&memory, "vBAD", t).unwrap();
        sync_handovers(&memory, None, false);
        assert!(
            memory.with(|h| h.blocks("vBAD", "vOLD", t, HANDOVER_QUIET).is_some()),
            "stale: nothing is forgotten"
        );
        sync_handovers(&memory, Some("vBAD"), true);
        assert!(
            memory.with(|h| h.blocks("vBAD", "vOLD", t, HANDOVER_QUIET).is_some()),
            "still asked for"
        );
        sync_handovers(&memory, None, true);
        assert_eq!(
            memory.with(|h| h.blocks("vBAD", "vOLD", t, HANDOVER_QUIET)),
            None,
            "the row stopped asking (azctl cleared it): a later rollout of it is tried"
        );
    }

    /// One quiet period: s3d's refusal to hand over twice and init's refusal to roll back twice
    /// are the same day, so the old release cannot start the bad one again before init may roll it
    /// back once more. A release image keeps the day; the dev suites run in seconds.
    #[test]
    fn the_quiet_period_is_init_s_day_on_a_release_image() {
        assert_eq!(HANDOVER_QUIET, Secs::hours(24));
        assert_eq!(handover_quiet(BuildKind::Release), HANDOVER_QUIET);
        assert_eq!(handover_quiet(BuildKind::Dev), Secs::new(30));
        #[cfg(target_os = "linux")]
        assert_eq!(crate::init::upgrade::ROLLBACK_QUIET_SECS, HANDOVER_QUIET);
    }

    /// REVIEW28 N1: the loop checked `rollout_halt` before it read `desired_release`, so while a
    /// rollout was halted the node followed no row at all, a rollback included. `azctl rollback`
    /// calls itself "the way out of a halt", the runbook and the alerts say halt first and then
    /// roll back, and followed literally the rollback was written to Turso and never taken.
    #[test]
    fn a_halt_stops_the_way_forward_and_not_a_rollback_the_operator_allowed() {
        let now = node_time(crate::util::now());
        let mut floor = Floor::default();
        assert!(floor.ran("v2"));
        assert!(
            !follows_row(true, "v3", &Floor::default(), now),
            "halted: the way forward waits"
        );
        assert!(
            !follows_row(true, "v1", &floor, now),
            "halted, a downgrade nobody allowed waits"
        );
        floor.allow("v1", "azlin-downgrade-v1 key v1 sig");
        assert!(
            follows_row(true, "v1", &floor, now),
            "halted, a downgrade the operator allowed with a release key's permission is followed"
        );
        assert!(
            !follows_row(true, "v3", &floor, now),
            "the allowance is for that version only"
        );
        let later = now.plus(super::super::release_floor::ALLOW_SECS.saturating_add(Secs::new(1)));
        assert!(
            !follows_row(true, "v1", &floor, later),
            "an allowance past its end holds no more"
        );
        assert!(
            follows_row(false, "v3", &Floor::default(), now),
            "not halted: every row is followed"
        );
        assert!(follows_row(false, "v1", &floor, now));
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
