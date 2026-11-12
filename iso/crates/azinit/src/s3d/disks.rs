//! Disk work while the node runs: evacuate a disk so it can be pulled, rebalance after a disk was
//! added, and pick up disks that appeared after start. Every move is a local copy: read the piece,
//! append it on another disk, and record the new locator through Raft (as a `ColdMoved` entry). So
//! the block's redundancy never drops, and after a finished evacuation the pulled disk holds
//! nothing the node still uses.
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

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::node_toml::labels::{DataLabel, DiskName};
use azlin_proto::placement::{ClusterMap, DiskState};
use azlin_proto::raft::{Locator, RaftRequest};

use crate::contract::requests::InitRequest;

use super::Node;
use crate::util::exclusive::{Exclusive, Running};

/// The names under which the disks' runs are single flight ([`DiskOps::one`]).
const REBALANCE: &str = "rebalance";
/// The run is named as the request it makes to init: one spelling, the typed request's
/// (X-DELTA-NODE-INIT-17: a second literal was flagged by the gate that keeps requests typed).
const RESCAN: &str = crate::contract::requests::RESCAN;

/// Where s3d asks init for mounts and unmounts (the image; process mode has no init).
pub const REQUEST_DIR: &str = crate::contract::files::DISK_REQUESTS;
/// Moves recorded per Raft entry.
const BATCH: usize = 64;
/// Pieces listed from meta.db per query.
const SCAN: usize = 4096;

/// How an evacuation or a rebalance is going, as `GET /admin/disks` shows it: the admin
/// document's type. A second evacuation of a disk is refused while it is running.
pub use azlin_proto::admin_doc::DiskMove as Progress;
use azlin_proto::admin_doc::MoveState;
use azlin_proto::units::{ByteSize, UnixSecs};

/// The node's disk work, shown by `GET /admin/disks` ([`DiskOps::snapshot`]).
#[derive(Default)]
pub struct DiskOps {
    /// The evacuations of this run, by disk label.
    pub evacuations: Mutex<HashMap<String, Progress>>,
    /// Disks whose evacuation finished: the store has let go of them, and they can be pulled.
    pub evacuated: Mutex<Vec<String>>,
    /// What runs on the disks now: a rebalance, a rescan. One run of a kind at a time (ARCH28
    /// RF25): the guard is taken before the work and ends it however the work ends - the
    /// `rebalancing` flag this replaces stayed set for good when its task panicked, and a rescan
    /// had no guard at all.
    pub one: Exclusive<&'static str>,
    /// The running rebalance (`running`, its moves so far) or how the last one ended.
    pub last_rebalance: Mutex<Option<Progress>>,
}

/// Where a move shows its running totals in `GET /admin/disks`.
#[derive(Debug, Clone, Copy)]
pub enum Report<'a> {
    /// The evacuation of this disk: its totals are the move's own (one move per evacuation).
    Evacuation(&'a str),
    /// The running rebalance: its totals are the rounds before this move (`moved` pieces,
    /// `bytes`) and the move's.
    Rebalance { moved: u64, bytes: u64 },
}

impl DiskOps {
    /// The turn for a look at the disks init mounted late ([`adopt_loop`]): the rescan's key, so the
    /// look never runs beside a rescan (which finds the disks as it left them, X-AR1-16, and would
    /// find the ones the look opened a moment ago not new). None while a rescan runs: the look comes
    /// again in 30 seconds.
    fn late_look_turn(&self) -> Option<Running<&'static str>> {
        self.one
            .begin(RESCAN, "the look for late-mounted disks")
            .ok()
    }

    /// A rebalance began at `started_at`: it shows as running from its first move on.
    pub fn begin_rebalance(&self, started_at: i64) {
        *self
            .last_rebalance
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Progress {
            label: "*".into(),
            state: MoveState::Running,
            started_at: UnixSecs::new(started_at),
            ..Default::default()
        });
    }

    /// A move's totals so far (`moved` pieces of `bytes`), shown where `to` says. A rebalance that
    /// ended keeps its final figures.
    pub fn report(&self, to: Report<'_>, moved: u64, bytes: u64) {
        match to {
            Report::Evacuation(label) => {
                if let Some(p) = self
                    .evacuations
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(label)
                {
                    p.moved = moved;
                    p.bytes = ByteSize::new(bytes);
                }
            }
            Report::Rebalance {
                moved: before,
                bytes: before_bytes,
            } => {
                let mut last = self
                    .last_rebalance
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(p) = last.as_mut().filter(|p| p.state == MoveState::Running) {
                    p.moved = before.saturating_add(moved);
                    p.bytes = ByteSize::new(before_bytes.saturating_add(bytes));
                }
            }
        }
    }

    /// `GET /admin/disks`.
    pub fn snapshot(&self, node: &Node) -> azlin_proto::admin_doc::DisksDoc {
        let disks = node
            .store
            .disks()
            .iter()
            .map(|d| {
                let (used, total) = d.usage();
                azlin_proto::admin_doc::DiskUsage {
                    label: d.label.clone(),
                    dir: d.dir.display().to_string(),
                    failed: d.failed.load(Ordering::Relaxed),
                    evacuating: d.evacuating.load(Ordering::Relaxed),
                    used,
                    total,
                }
            })
            .collect();
        azlin_proto::admin_doc::DisksDoc {
            disks,
            evacuations: self
                .evacuations
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .cloned()
                .collect(),
            evacuated: self
                .evacuated
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            rebalancing: self.one.is_held(&REBALANCE),
            last_rebalance: self
                .last_rebalance
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }
}

/// Moves every piece of this node's slot off `from`, onto `to` or round-robin over the writable
/// disks, at most `limit_bytes`, throttled (100 MiB/s by default). Returns `(pieces, bytes,
/// unreadable)`. A piece that does not read there is marked missing, so the repair rebuilds it from
/// the peers before the disk is forgotten.
async fn move_pieces(
    node: &Node,
    from: &str,
    to: Option<&str>,
    limit_bytes: Option<u64>,
    progress: Option<Report<'_>>,
) -> Result<(u64, u64, u64), String> {
    let slot = node.my_slot();
    let cap = node
        .cfg
        .dev
        .repair_rate_bytes
        .map(|r| r.get() * 2)
        .unwrap_or(100 * 1024 * 1024)
        .max(1024);
    let started = Instant::now();
    let (mut moved, mut bytes, mut unreadable) = (0u64, 0u64, 0u64);
    let mut cursor: Option<[u8; 16]> = None;
    // An evacuation reports its progress as a status event once a minute.
    let mut reported = Instant::now();
    loop {
        let (batch, next) = node
            .sm
            .read({
                let from = from.to_string();
                move |db| db.pieces_of_slot(slot, Some(&from), cursor, SCAN)
            })
            .await
            .map_err(|e| e.to_string())?;
        let mut moves: Vec<([u8; 16], Locator)> = Vec::new();
        for (chunk, loc) in batch {
            if limit_bytes.map(|l| bytes >= l).unwrap_or(false) {
                break;
            }
            let data = match node.store.get_piece(&loc).await {
                Ok(d) => d,
                Err(e) => {
                    // Unreadable here: mark it missing now, so the repair rebuilds it from the
                    // peers. The leader keeps the locator if the chunk would fall below k.
                    log::warn!(
                        target: "azlin::disk_move",
                        "disk move: {} v{}@{}: {e}; marked for repair",
                        loc.disk,
                        loc.volume,
                        loc.offset
                    );
                    match node.mark_missing(&chunk, slot).await {
                        Ok(()) => unreadable += 1,
                        Err(m) => log::warn!(
                            target: "azlin::disk_move",
                            "disk move: chunk {}: the missing mark was refused: {m}",
                            azlin_proto::hex(&chunk.id)
                        ),
                    }
                    continue;
                }
            };
            let len = data.len() as u64;
            let cold = super::store::volume::is_cold(loc.volume);
            let new_loc = match to {
                Some(t) => node.store.put_piece_on(t, chunk.id, data, cold).await,
                None => node.store.put_piece(chunk.id, data, cold).await,
            }
            .map_err(|e| format!("write: {e}"))?;
            moves.push((chunk.id, new_loc));
            bytes += len;
            if moves.len() >= BATCH {
                flush(node, slot, &mut moves, &mut moved).await?;
                if let Some(p) = progress {
                    node.disks.report(p, moved, bytes);
                }
            }
            let want = bytes as f64 / cap as f64;
            let elapsed = started.elapsed().as_secs_f64();
            if want > elapsed {
                tokio::time::sleep(Duration::from_secs_f64(want - elapsed)).await;
            }
        }
        flush(node, slot, &mut moves, &mut moved).await?;
        if let Some(p) = progress {
            node.disks.report(p, moved, bytes);
            // a rebalance reports each round as an event of its own
            if let (Report::Evacuation(label), true) =
                (p, reported.elapsed() > Duration::from_secs(60))
            {
                super::status::status_event(
                    azlin_proto::events::EventKind::Evacuation,
                    format!("evacuating {label}: {moved} pieces ({bytes} bytes) moved, {unreadable} unreadable so far"),
                );
                reported = Instant::now();
            }
        }
        let done = limit_bytes.map(|l| bytes >= l).unwrap_or(false);
        match next {
            Some(n) if !done => cursor = Some(n),
            _ => break,
        }
    }
    Ok((moved, bytes, unreadable))
}

async fn flush(
    node: &Node,
    slot: u32,
    moves: &mut Vec<([u8; 16], Locator)>,
    moved: &mut u64,
) -> Result<(), String> {
    if moves.is_empty() {
        return Ok(());
    }
    let n = moves.len() as u64;
    node.propose(RaftRequest::ColdMoved {
        slot,
        moves: std::mem::take(moves),
    })
    .await
    .map_err(|e| format!("record: {e}"))?;
    *moved += n;
    Ok(())
}

/// Starts (or resumes) the evacuation of `label` in the background. Idempotent while it runs.
pub fn evacuate(node: Arc<Node>, label: String) -> Result<(), String> {
    let disk = node
        .store
        .disk(&label)
        .ok_or_else(|| format!("no disk {label}"))?;
    let writable_others = node
        .store
        .disks()
        .iter()
        .filter(|d| d.label != label && d.writable())
        .count();
    if writable_others == 0 {
        return Err("no other writable disk to move the pieces to".into());
    }
    {
        let mut ev = node
            .disks
            .evacuations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if ev
            .get(&label)
            .map(|p| p.state == MoveState::Running)
            .unwrap_or(false)
        {
            return Ok(());
        }
        ev.insert(
            label.clone(),
            Progress {
                label: label.clone(),
                state: MoveState::Running,
                started_at: UnixSecs::new(crate::util::now()),
                ..Default::default()
            },
        );
    }
    node.store
        .set_evacuating(&label, true)
        .map_err(|e| e.to_string())?;
    log::warn!(target: "azlin::disk_evacuating", "evacuating {label} ({})", disk.dir.display());
    let disk_dir = disk.dir.clone();
    tokio::spawn(async move {
        let res = move_pieces(&node, &label, None, None, Some(Report::Evacuation(&label))).await;
        let mut ev = node
            .disks
            .evacuations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let p = ev.entry(label.clone()).or_default();
        match res {
            Ok((moved, bytes, unreadable)) => {
                p.moved = moved;
                p.bytes = ByteSize::new(bytes);
                p.state = MoveState::Done;
                drop(ev);
                // the marker says the evacuation ended: a disk put back serves again
                if let Err(e) = crate::s3d::store::evacuation_done(&disk_dir) {
                    log::warn!(target: "azlin::disk", "{label}: the evacuation's end was not marked: {e}");
                }
                node.store.remove_disk(&label);
                node.disks
                    .evacuated
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(label.clone());
                request_umount(&label);
                log::warn!(target: "azlin::disk_evacuated", "{label} evacuated: {moved} pieces, {bytes} bytes, {unreadable} unreadable (marked for repair from the peers); the disk can be pulled");
            }
            Err(e) => {
                p.state = MoveState::Error;
                p.error = Some(e.clone());
                log::error!(target: "azlin::disk_evacuate_failed", "evacuation of {label} failed: {e}");
            }
        }
    });
    Ok(())
}

/// Resumes evacuations whose marker survived a restart.
pub fn resume(node: &Arc<Node>) {
    for d in node.store.disks() {
        if d.evacuating.load(Ordering::Relaxed) {
            if let Err(e) = evacuate(node.clone(), d.label.clone()) {
                log::warn!("resume evacuation of {}: {e}", d.label);
            }
        }
    }
}

/// Moves pieces from the fullest disk to the emptiest until every disk is within 5 % of the mean
/// fill. A new disk takes new writes on its own; this spreads the old data.
pub fn rebalance(node: Arc<Node>) -> Result<(), String> {
    // one rebalance at a time: asked again while it runs, the one that runs is the answer. The
    // guard goes into the task and ends the run however the task ends.
    let Ok(run) = node.disks.one.begin(REBALANCE, "a rebalance") else {
        return Ok(());
    };
    tokio::spawn(async move {
        let _run = run;
        let started = crate::util::now();
        node.disks.begin_rebalance(started);
        let (mut moved, mut bytes) = (0u64, 0u64);
        let mut err = None;
        for _ in 0..32 {
            let disks: Vec<_> = node
                .store
                .disks()
                .into_iter()
                .filter(|d| d.writable())
                .collect();
            if disks.len() < 2 {
                break;
            }
            let usage: Vec<(String, u64)> = disks
                .iter()
                .map(|d| (d.label.clone(), d.usage().0))
                .collect();
            let mean = usage.iter().map(|u| u.1).sum::<u64>() / usage.len() as u64;
            let slack = (mean / 20).max(1024 * 1024);
            let Some(fullest) = usage.iter().max_by_key(|u| u.1) else {
                break;
            };
            let Some(emptiest) = usage.iter().min_by_key(|u| u.1) else {
                break;
            };
            if fullest.1 <= mean + slack || fullest.0 == emptiest.0 {
                break;
            }
            let excess = (fullest.1 - mean).min(mean - emptiest.1.min(mean));
            match move_pieces(
                &node,
                &fullest.0,
                Some(&emptiest.0),
                Some(excess.max(1)),
                Some(Report::Rebalance { moved, bytes }),
            )
            .await
            {
                Ok((m, b, _)) if m > 0 => {
                    moved += m;
                    bytes += b;
                    super::status::status_event(
                        azlin_proto::events::EventKind::Rebalance,
                        format!("rebalance: {moved} pieces ({bytes} bytes) moved so far"),
                    );
                }
                Ok(_) => break,
                Err(e) => {
                    err = Some(e);
                    break;
                }
            }
        }
        *node
            .disks
            .last_rebalance
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Progress {
            label: "*".into(),
            moved,
            bytes: ByteSize::new(bytes),
            state: if err.is_some() {
                MoveState::Error
            } else {
                MoveState::Done
            },
            error: err.clone(),
            started_at: UnixSecs::new(started),
        });
        match err {
            Some(e) => log::error!(target: "azlin::rebalance_failed", "rebalance failed: {e}"),
            None => super::status::status_event(
                azlin_proto::events::EventKind::Rebalance,
                format!("rebalance done: moved {moved} pieces ({bytes} bytes)"),
            ),
        }
    });
    Ok(())
}

/// What a rescan found: the admin document's type.
pub use azlin_proto::admin_doc::DiskRescan as Rescanned;

/// How long a rescan waits for one returning disk: the check of its id file and the end of its
/// failed instance's last request. The open after it runs to its end even past the answer.
const REJOIN_WAIT: Duration = Duration::from_secs(20);
/// How long the rescan's answer waits for the returning disks' opens.
const REJOIN_ANSWER: Duration = Duration::from_secs(60);

/// Picks up disks that appeared after start: in the image, init mounts new `azlin-data*` filesystems on
/// request; in process mode new directories next to the existing ones are enough. A failed
/// shard disk the map still places that answers again (plugged back) is taken back as the disk
/// it was ([`returning`]).
pub async fn rescan(node: &Node) -> Result<Rescanned, String> {
    // one rescan at a time: a second finds the disks as the first left them (REVIEW28 X-AR1-16)
    let _run = queue_for(&node.disks.one, RESCAN, RESCAN_QUEUE).await?;
    // the failed disks first let go of every file they hold, so the file system under a pulled
    // disk can go before init mounts the disk that came back
    let candidates = failed_placed(node);
    release_failed(node, &candidates).await;
    if Path::new(REQUEST_DIR).is_dir() {
        init_rescan().await;
    }
    let added = node.store.rescan();
    for l in &added {
        log::warn!(target: "azlin::disk_added", "disk {l} added");
    }
    let (returned, not_back) = returning(node, &candidates).await;
    // the report lists blank disks too, so a rescan that only found a blank one is news as well
    node.inventory_due.notify_one();
    Ok(Rescanned {
        added,
        returned,
        not_back,
    })
}

/// How long a rescan waits for the one that runs before it gives up. A rescan after a format must
/// not be skipped for the sake of one that began before the disk was mounted and may not see it:
/// it waits its turn.
const RESCAN_QUEUE: Duration = Duration::from_secs(180);

/// Takes `key` of `one`, waiting up to `wait` for whoever holds it to end.
async fn queue_for(
    one: &Exclusive<&'static str>,
    key: &'static str,
    wait: Duration,
) -> Result<Running<&'static str>, String> {
    let until = tokio::time::Instant::now() + wait;
    loop {
        match one.begin(key, key) {
            Ok(run) => return Ok(run),
            Err(held) if tokio::time::Instant::now() >= until => {
                return Err(format!(
                    "a {} is still running after {} s",
                    held.who,
                    wait.as_secs()
                ));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

/// The disks `map` has on server `me` that hold shards: in or draining. A disk the map has out is
/// a new disk now (burn-in and a new id): nothing of this server is still its.
pub(super) fn placed_on(map: &ClusterMap, me: u32) -> Vec<u32> {
    map.disks
        .iter()
        .filter(|d| d.server == me)
        .filter(|d| matches!(d.state, DiskState::In | DiskState::Draining))
        .map(|d| d.id)
        .collect()
}

/// [`placed_on`] for this node in the map in use; none while it has no map.
pub(super) fn placed_here(node: &Node) -> Option<Vec<u32>> {
    let cur = node.control.map().and_then(|m| m.current())?;
    let me = u32::try_from(node.node_id).unwrap_or(u32::MAX);
    Some(placed_on(&cur.map, me))
}

/// The shard disks that failed (open and failed, or out of service after it) and that the map
/// still has in or draining: the ones a rescan may take back. One the map has out is a new disk
/// now: burn-in and a new id.
fn failed_placed(node: &Node) -> Vec<u32> {
    let (Some(svc), Some(placed)) = (node.shards.get(), placed_here(node)) else {
        return Vec::new();
    };
    let mut out: Vec<u32> = svc
        .store
        .stats()
        .into_iter()
        .filter(|s| s.failed)
        .map(|s| s.disk)
        .chain(svc.store.lost_ids())
        .filter(|id| placed.contains(id))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Takes the failed disks out of service in both stores, so nothing of this process holds a file
/// on their file systems any more.
async fn release_failed(node: &Node, ids: &[u32]) {
    let Some(svc) = node.shards.get() else {
        return;
    };
    for id in ids {
        let label = svc.store.spec(*id).and_then(|spec| {
            spec.dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
        });
        if let Err(e) = svc.store.release(*id, REJOIN_WAIT).await {
            log::warn!(target: "azlin::disk", "map disk {id}: {e}");
        }
        if let Some(label) = label {
            node.store.remove_disk(&label);
        }
    }
}

/// Takes back the failed shard disks (`candidates`) that answer again. A returning disk is the
/// disk it was: its id file names its map disk and the store checks it, its burn-in marker is
/// judged again, every needle carries its checksum. Back in, its groups count its shards again,
/// what was rebuilt elsewhere meanwhile goes as strays, and a deep scrub of it starts at once,
/// so what the pull tore or rotted is found and rebuilt. The block store opens the disk again too.
async fn returning(node: &Node, candidates: &[u32]) -> (Vec<u32>, Vec<(u32, String)>) {
    let Some(svc) = node.shards.get() else {
        return (Vec::new(), Vec::new());
    };
    let mut returned = Vec::new();
    let mut not_back = Vec::new();
    for id in candidates.iter().copied() {
        let store = svc.store.clone();
        let task = tokio::spawn(async move { store.rejoin(id, REJOIN_WAIT).await });
        match tokio::time::timeout(REJOIN_ANSWER, task).await {
            Ok(Ok(Ok(()))) => {
                welcome_back(node, id);
                returned.push(id);
            }
            Ok(Ok(Err(why))) => {
                log::warn!(target: "azlin::disk", "map disk {id} is not taken back: {why}");
                not_back.push((id, why));
            }
            Ok(Err(e)) => not_back.push((id, format!("the rejoin's task: {e}"))),
            Err(_) => not_back.push((
                id,
                "still opening (its index is being rebuilt from the needles); it serves once done and the next rescan reports it".to_string(),
            )),
        }
    }
    (returned, not_back)
}

/// What follows a disk's return: the event, the block store's instance on the new mount, a deep
/// scrub of every needle, a repair pass for its groups.
fn welcome_back(node: &Node, id: u32) {
    let label = node
        .shards
        .get()
        .and_then(|svc| svc.store.spec(id))
        .and_then(|spec| {
            spec.dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .map(|l| (l, spec.dir.clone()))
        });
    // the block store let go of it at the rescan's start (a process-mode rescan may have opened
    // its directory again already)
    if let Some((label, dir)) = &label {
        if node.store.disk(label).is_none() {
            if let Err(e) = node.store.add_disk(dir) {
                log::warn!(target: "azlin::disk", "{label}: the block store does not open it again: {e}");
            }
        }
    }
    super::status::status_event(
        azlin_proto::events::EventKind::DiskReturned,
        format!(
            "map disk {id}{} answers again and is taken back with its shards; a deep scrub of it starts now",
            label
                .as_ref()
                .map(|(l, _)| format!(" ({l})"))
                .unwrap_or_default()
        ),
    );
    node.pg.scrub.request(id, true);
    node.pg.repair_now(Some(super::pg::Focus::Disk(id)));
}

/// How often the node looks for data disks init mounted after this process started.
const ADOPT_EVERY: Duration = Duration::from_secs(30);

/// Whether the kernel's table of mounts (`/proc/self/mounts`, `mounts`) lists `dir` as an XFS mount.
fn mounted_xfs(mounts: &str, dir: &Path) -> bool {
    let target = dir.to_string_lossy();
    mounts.lines().any(|l| {
        let mut f = l.split_whitespace();
        f.next();
        f.next() == Some(&*target) && f.next() == Some("xfs")
    })
}

/// The data disks init says it mounted (`answer`) that this process never had open (`ever`), as
/// (label, directory): the directory is next to a disk it has open (`roots` are the directories those
/// sit in) and the kernel's table of mounts (`mounts`) lists it as an XFS mount. The label list says
/// which disks init considers its own and finished (mounted, given to s3d, tuned); the table is
/// what keeps a stale list from opening a directory with nothing mounted on it - the RAM root under
/// an unmounted disk's mount point, where the disk's files would be written and then hidden.
fn adoptable(
    answer: &super::health::LabelsAnswer,
    ever: &dyn Fn(&str) -> bool,
    roots: &[PathBuf],
    mounts: &str,
) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for d in &answer.disks {
        if d.state != super::health::LabelState::Mounted
            || !super::store::is_data_dir_name(&d.label)
            || ever(&d.label)
            || out.iter().any(|(l, _)| *l == d.label)
        {
            continue;
        }
        let dir = roots
            .iter()
            .map(|r| r.join(&d.label))
            .find(|dir| mounted_xfs(mounts, dir));
        if let Some(dir) = dir {
            out.push((d.label.clone(), dir));
        }
    }
    out
}

/// Opens the data disks init mounted after this process started ([`adoptable`]) in `store`: the
/// labels of the disks opened. The first pass of init's disk reconcilers mounts the data disks one
/// after another, s3d is started when it ends or after ten minutes, and a disk that mounted later was
/// mounted and unseen: s3d opened only what the `--data-dir` arguments of its start named, and a
/// rescan came from an operator. Its placed disk counted `Down` from s3d's start and out after ten
/// minutes, and rebuilding began for a disk that sat mounted (X-DELTA-NODE-INIT-24). One that was
/// open and let go of (evacuated, released) is not adopted again whatever init lists.
fn adopt_into(
    store: &super::store::Store,
    answer: &super::health::LabelsAnswer,
    mounts: &str,
    node_id: u64,
) -> Vec<String> {
    let roots: Vec<PathBuf> = store
        .disks()
        .iter()
        .filter_map(|d| d.dir.parent().map(Path::to_path_buf))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut added = Vec::new();
    for (label, dir) in adoptable(answer, &|l| store.ever_had(l), &roots, mounts) {
        // the owner check a start makes (ARCH27 C36): a disk marked for another node (moved here
        // from another server) or whose mark does not read is not this node's to open - it is left
        // out with a `data_dir` event, as at the start, and looked at again at the next look; a new
        // disk is marked as this node's now (X-DELTA-NODE2-9)
        if super::owner::owned_dirs(vec![dir.clone()], node_id).is_err() {
            continue;
        }
        match store.add_disk(&dir) {
            Ok(l) => added.push(l),
            // opened meanwhile by an operator's rescan
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            // not opened (the mount is not given to s3d yet, say): the next look tries again
            Err(e) => {
                log::warn!(target: "azlin::disk", "{label}: init mounted it and it does not open: {e}")
            }
        }
    }
    added
}

/// One look for late-mounted data disks in `store`: init's list of the labels (the readings
/// directory `health_dir`) and the kernel's table of mounts (`mounts`), both read here, and
/// [`adopt_into`]. Nothing without init (process mode, or init has not looked yet): there is no
/// list. The labels of the disks opened.
fn adopt_once_in(
    store: &super::store::Store,
    health_dir: &Path,
    mounts: &Path,
    node_id: u64,
) -> Vec<String> {
    let Some(answer) = super::inventory::labels_answer_in(health_dir) else {
        return Vec::new();
    };
    let table = match std::fs::read_to_string(mounts) {
        Ok(t) => t,
        Err(e) => {
            log::warn!(target: "azlin::disk", "{} does not read ({e}): a disk init mounted late is not adopted", mounts.display());
            return Vec::new();
        }
    };
    adopt_into(store, &answer, &table, node_id)
}

/// [`adopt_once_in`] on this node: the real readings, an event for each disk opened.
fn adopt_once(node: &Node) {
    let added = adopt_once_in(
        &node.store,
        Path::new(super::health::HEALTH_DIR),
        Path::new("/proc/self/mounts"),
        node.node_id,
    );
    for l in &added {
        log::warn!(target: "azlin::disk_added", "disk {l} added: init mounted it after this process started");
    }
    if !added.is_empty() {
        // the report lists the disks, so a late one is news
        node.inventory_due.notify_one();
    }
}

/// Looks every [`ADOPT_EVERY`] for data disks init mounted after this process started and opens
/// them ([`adopt_into`]); the placed store opens its disk for them in its own loop
/// ([`super::placed::open_new_disks`]). Not while the node drains.
pub async fn adopt_loop(node: Arc<Node>) {
    loop {
        if !node.draining.load(Ordering::Relaxed) {
            if let Some(_turn) = node.disks.late_look_turn() {
                // opening a disk reads its index: off the async threads
                let n = node.clone();
                if let Err(e) = tokio::task::spawn_blocking(move || adopt_once(&n)).await {
                    log::warn!(target: "azlin::disk", "the look for late-mounted disks: {e}");
                }
            }
        }
        tokio::time::sleep(ADOPT_EVERY).await;
    }
}

/// The longest init may take to answer a rescan: mounting the new data disks and reading every
/// disk's head (each bounded to 10 s, quick unless a disk hangs). `azctl disk rescan` waits
/// longer than this for the answer.
const RESCAN_WAIT: Duration = Duration::from_secs(60);

/// Asks init to rescan and waits for its answer: the blank list carrying this request's token,
/// which init writes once the new data disks are mounted.
async fn init_rescan() {
    static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let token = format!(
        "{}-{}",
        crate::util::now(),
        ASKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    if let Err(e) = send_to_init(&InitRequest::Rescan {
        token: token.clone(),
    }) {
        log::error!(target: "azlin::disk_request", "{e}");
        return;
    }
    let deadline = tokio::time::Instant::now() + RESCAN_WAIT;
    loop {
        let answered = tokio::task::spawn_blocking(super::inventory::blank_list)
            .await
            .ok()
            .flatten()
            .is_some_and(|l| l.rescan == token);
        if answered {
            report_unmountable().await;
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            log::warn!(target: "azlin::disk_request", "init did not answer the rescan within {} s: the disks it mounts later are picked up by the next rescan", RESCAN_WAIT.as_secs());
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Says each disk init lists as carrying a data label and not mounted (REVIEW28 B7-15): a format
/// that was cut off leaves one, with a superblock and no file system. An event the operator sees;
/// its label is not given to a new disk ([`super::health::labels_in_use`]), and the disk is wiped
/// outside the node to be used again.
async fn report_unmountable() {
    let Some(answer) = tokio::task::spawn_blocking(super::inventory::labels_answer)
        .await
        // policy: a reading that does not come back is no report; the next rescan looks again
        .ok()
        .flatten()
    else {
        return;
    };
    for d in answer
        .disks
        .iter()
        .filter(|d| d.state != super::health::LabelState::Mounted)
    {
        super::status::status_event(
            azlin_proto::events::EventKind::Disk,
            format!(
                "/dev/{} carries the label {} and init does not mount it ({:?}): no file system to mount (a format that was cut off?) or a second device with the label; no new disk is given that label; wipe the disk outside the node to use it again",
                d.dev, d.label, d.state
            ),
        );
    }
}

/// Asks init to unmount the data disk `label` (evacuated, or out of the map for pulling). A label
/// that is no data disk's is not asked (said): init refuses it anyway.
pub(crate) fn request_umount(label: &str) {
    match DataLabel::parse(label) {
        Some(label) => {
            if let Err(e) = send_to_init(&InitRequest::Umount { label }) {
                log::error!(target: "azlin::disk_request", "{e}");
            }
        }
        None => {
            log::error!(target: "azlin::disk_request", "no unmount asked for {label:?}: it is no data disk's label")
        }
    }
}

/// Asks init to format the blank whole disk `dev` as the data disk `label`. An error when either
/// is not what init takes (said), when there is no request directory (no init) or the file cannot
/// be written.
pub(crate) fn request_format(dev: &str, label: &str) -> Result<(), String> {
    let disk = DiskName::parse(dev).ok_or_else(|| format!("{dev:?} is no whole disk's name"))?;
    let label =
        DataLabel::parse(label).ok_or_else(|| format!("{label:?} is no data disk's label"))?;
    send_to_init(&InitRequest::Format { disk, label })
}

/// Leaves `req` for init: a file named and filled as [`InitRequest::file_name`] and
/// [`InitRequest::content`] say (REVIEW28 X-AR4-2: it was a string built by four callers and
/// recognised by spelling). s3d cannot mount or unmount itself. An error when there is no request
/// directory (no init, process mode) or the file cannot be written.
pub(crate) fn send_to_init(req: &InitRequest) -> Result<(), String> {
    send_to_init_in(Path::new(REQUEST_DIR), req)
}

/// [`send_to_init`] into the request directory `dir` (the tests' own).
pub(crate) fn send_to_init_in(dir: &Path, req: &InitRequest) -> Result<(), String> {
    let what = req.file_name();
    if !dir.is_dir() {
        return Err(format!(
            "asking init for {what}: no {} (no init here)",
            dir.display()
        ));
    }
    crate::util::durable::DurableFile::new(dir.join(&what))
        .replace(&req.content())
        .map_err(|e| format!("asking init for {what}: {e}"))
}

#[cfg(test)]
#[path = "disks_tests.rs"]
mod tests;
