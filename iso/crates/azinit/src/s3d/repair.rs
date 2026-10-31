//! Repair: this node rebuilds its missing or corrupt pieces from its peers, rate-capped (50 MB/s
//! by default). The slot audit finds the pieces this node's slot should hold and does not (a
//! replacement's fresh disks, a dead disk, an evacuation that could not read a piece) and marks
//! them missing.
//!
//! Also here: the leader's retention tick (flag, then cold, then purge, never early) and the cold
//! mover, which copies the pieces of cold tombstones into cold volumes.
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

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::raft::{
    Locator, RaftRequest, RaftResponse, CANCELLED_BUCKET_SECS, DELETE_FLAG_SECS, UPLOAD_EXPIRY_SECS,
};
use futures::StreamExt;

use super::{datapath, Node, NodeError};
use crate::util::now;

/// What the repair and the slot audit are doing, for `/admin/status`, the heartbeat and the
/// upgrade gate.
#[derive(Default)]
pub struct RepairState {
    /// Bytes still to rebuild in this node's slot, lost chunks not counted. The upgrade gate waits
    /// until it is 0, and the heartbeat reports it.
    pub bytes_left: AtomicU64,
    /// The rebuild rate of the current pass in bytes per second, 0 when idle (for `/admin/status`
    /// and the heartbeat).
    pub rate: AtomicU64,
    /// A repair is running. The loop logs the start and the end of a repair once each by it.
    pub running: AtomicBool,
    /// Chunks of this slot that cannot be rebuilt (fewer than k pieces left, or every rebuild failed
    /// with every peer up): each one an `azlin::piece_lost` error event.
    pub lost: AtomicU64,
    /// When the last slot audit pass ended (`node_status.last_scrub_at`).
    pub last_scrub_at: AtomicU64,
    /// Pieces rebuilt since start, for the progress events.
    pub repaired: AtomicU64,
    /// Wakes the repair loop (after the audit marked pieces missing, or `/admin/repair-now`), so it
    /// need not wait for its next 2 s round.
    pub kick: tokio::sync::Notify,
    /// The slot audit's state.
    pub audit: AuditState,
    /// Where the cold mover goes on: the rowid of the last tombstone it read.
    pub cold_cursor: std::sync::atomic::AtomicI64,
}

/// Pieces the audit checks per second at most (node_config `audit_rate_per_sec`): one 64-byte
/// read each, so a fresh node's absent volumes cost no seek.
pub const AUDIT_RATE: u64 = 2000;
/// Days between passes on a node that is not new (node_config `audit_interval_secs`).
pub const AUDIT_INTERVAL_SECS: u64 = 7 * 86_400;
const AUDIT_BATCH: usize = 512;
/// Missing marks proposed at once by one pass.
const AUDIT_MARKS_IN_FLIGHT: usize = 32;
/// When the last pass ended, and whether a newcomer's first full pass is still owed, in the
/// node's state home: a restart neither starts a pass at once nor forgets a newcomer (K4-1).
pub const AUDIT_FILE: &str = "audit.json";

/// The slot audit's state (`/admin/status` `audit`).
#[derive(Default)]
pub struct AuditState {
    /// This node started with an empty Raft log (a new block, a replacement, a wiped meta disk). It
    /// is not ready until its first full pass marked what its slot misses.
    pub newcomer: AtomicBool,
    /// The first full pass ended. Until then a newcomer is not ready ([`AuditState::gating`]).
    pub first_pass_done: AtomicBool,
    /// A pass is running now.
    pub running: AtomicBool,
    /// A pass asked for (`/admin/audit`).
    pub requested: AtomicBool,
    /// Finished passes since start.
    pub passes: AtomicU64,
    /// Pieces checked by the pass in progress.
    pub checked: AtomicU64,
    /// Pieces the pass in progress found absent.
    pub absent: AtomicU64,
    /// Pieces the last finished pass checked.
    pub last_checked: AtomicU64,
    /// Pieces the last finished pass found absent.
    pub last_absent: AtomicU64,
    /// Read errors in the last finished pass.
    pub last_errors: AtomicU64,
    /// Unix seconds when the last pass ended; also kept in [`AUDIT_FILE`].
    pub last_pass_at: AtomicU64,
    /// Wakes the audit loop for a requested pass.
    pub kick: tokio::sync::Notify,
}

impl AuditState {
    /// A newcomer before its first full pass: it holds none of the slot's older pieces, and the
    /// block does not know yet which ones it misses.
    pub fn gating(&self) -> bool {
        self.newcomer.load(Ordering::Relaxed) && !self.first_pass_done.load(Ordering::Relaxed)
    }

    pub fn pass_finished(&self, checked: u64, absent: u64, errors: u64, at: u64) {
        self.last_checked.store(checked, Ordering::Relaxed);
        self.last_absent.store(absent, Ordering::Relaxed);
        self.last_errors.store(errors, Ordering::Relaxed);
        self.last_pass_at.store(at, Ordering::Relaxed);
        self.passes.fetch_add(1, Ordering::Relaxed);
        self.first_pass_done.store(true, Ordering::Relaxed);
        self.running.store(false, Ordering::Relaxed);
    }

    pub fn json(&self) -> serde_json::Value {
        let r = |a: &AtomicU64| a.load(Ordering::Relaxed);
        serde_json::json!({
            "newcomer": self.newcomer.load(Ordering::Relaxed),
            "first_pass_done": self.first_pass_done.load(Ordering::Relaxed),
            "running": self.running.load(Ordering::Relaxed),
            "passes": r(&self.passes),
            "checked": r(&self.checked),
            "absent": r(&self.absent),
            "last_checked": r(&self.last_checked),
            "last_absent": r(&self.last_absent),
            "last_errors": r(&self.last_errors),
            "last_pass_at": r(&self.last_pass_at),
        })
    }
}

/// Whether marking `slot` missing leaves the chunk at least `k` other locators. A mark
/// forgets the locator; below k, a piece that only looked absent (a disk that did not mount) would
/// make the chunk unreadable for good, so the locator stays. A slot that is missing already changes
/// nothing.
pub fn mark_keeps_k(pieces: &[Option<Locator>], slot: u32, k: usize) -> bool {
    let Some(this) = pieces.get(slot as usize) else {
        return false;
    };
    this.is_none() || rebuildable(pieces, slot, k)
}

/// Whether the piece of `slot` can be rebuilt: at least k other slots hold a locator. A chunk with
/// fewer is lost: neither the repair nor the upgrade gate waits for it.
pub fn rebuildable(pieces: &[Option<Locator>], slot: u32, k: usize) -> bool {
    let others = pieces
        .iter()
        .enumerate()
        .filter(|(s, p)| *s != slot as usize && p.is_some())
        .count();
    others >= k
}

fn config_u64(node: &Node, key: &str) -> Option<u64> {
    node.control.get().config(key).and_then(|v| v.parse().ok())
}

/// This node knows a leader, is in its membership and applied about what the leader did: the state
/// machine it audits against is the block's (a newcomer before its snapshot has an empty one).
async fn caught_up_with_leader(node: &Node) -> bool {
    let m = node.raft.metrics();
    let Some(leader) = m.current_leader else {
        return false;
    };
    if !m
        .membership_config
        .nodes()
        .any(|(id, _)| *id == node.node_id)
    {
        return false;
    }
    if leader == node.node_id {
        return true;
    }
    let mine = m.last_applied.map(|l| l.index).unwrap_or(0);
    match node.cluster.ping(leader).await {
        Ok(p) => p.applied <= mine.saturating_add(64),
        Err(_) => false,
    }
}

/// Seconds between slot audit passes (node_config `audit_interval_secs`, at least a minute).
fn audit_interval(node: &Node) -> u64 {
    config_u64(node, "audit_interval_secs")
        .unwrap_or(if cfg!(feature = "dev") {
            600
        } else {
            AUDIT_INTERVAL_SECS
        })
        .max(60)
}

fn audit_file(node: &Node) -> std::path::PathBuf {
    node.home.file(super::state::StateFile::Audit)
}

/// [`AUDIT_FILE`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AuditFile {
    /// When the last full pass ended (unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pass_at: Option<u64>,
    /// A newcomer's first full pass is still owed: the node started with an empty Raft log, and
    /// is not ready until that pass marked what its slot misses.
    #[serde(default)]
    pub newcomer: bool,
}

/// What [`AUDIT_FILE`] at `path` says; a file that is not there says nothing. One that is there
/// and does not read is an error, never "no newcomer" (test review 3: a replacement restarted
/// mid-audit would report ready and never mark the old slot's pieces missing, K4-1 itself).
pub fn read_audit(path: &std::path::Path) -> Result<AuditFile, String> {
    match crate::util::safe_fs::read_regular(path, 4096) {
        Ok(b) => serde_json::from_slice(&b)
            .map_err(|e| format!("{}: does not decode: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AuditFile::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write_audit(path: &std::path::Path, f: &AuditFile) -> std::io::Result<()> {
    let body = serde_json::to_vec(f).map_err(std::io::Error::other)?;
    crate::util::durable::DurableFile::new(path).replace(&body)
}

/// Whether this start is a newcomer's (K4-1): `fresh_log` (no Raft log yet: a new block, a
/// replacement, a wiped meta disk), or a newcomer whose first full pass a restart interrupted. The
/// Raft log this start creates says nothing about that pass, so a fresh start writes the mark
/// before the log exists; an error here is the start's, since the node could not keep the mark.
pub fn newcomer_at_start(path: &std::path::Path, fresh_log: bool) -> std::io::Result<bool> {
    if fresh_log {
        write_audit(
            path,
            &AuditFile {
                last_pass_at: None,
                newcomer: true,
            },
        )?;
        return Ok(true);
    }
    read_audit(path)
        .map(|a| a.newcomer)
        .map_err(|why| std::io::Error::new(std::io::ErrorKind::InvalidData, why))
}

/// Records a full pass that ended at `at`: a newcomer's audit is no longer owed.
pub fn write_last_pass(path: &std::path::Path, at: u64) -> std::io::Result<()> {
    write_audit(
        path,
        &AuditFile {
            last_pass_at: Some(at),
            newcomer: false,
        },
    )
}

fn load_last_pass(node: &Node) -> Option<u64> {
    // the start refused a file that does not read (newcomer_at_start)
    read_audit(&audit_file(node)).ok()?.last_pass_at
}

fn save_last_pass(node: &Node, at: u64) {
    let path = audit_file(node);
    if let Err(e) = write_last_pass(&path, at) {
        log::warn!(target: "azlin::audit", "{}: {e}", path.display());
    }
}

/// The slot audit: a pass at once on a newcomer, then every `audit_interval_secs`, or when
/// `/admin/audit` asks. A pass reads every piece of this node's slot from the state machine in chunk
/// id order and checks its needle header; an absent piece is marked missing (the leader keeps a
/// chunk at k locators at least) and the repair loop rebuilds it.
pub async fn audit_loop(node: Arc<Node>) {
    let st = &node.repair.audit;
    let last = match load_last_pass(&node) {
        Some(t) => t,
        // A node without a recorded pass makes its first one somewhere within one interval, so a
        // rollout does not start every node's pass at once.
        None if !st.newcomer.load(Ordering::Relaxed) => {
            let mut b = [0u8; 8];
            azlin_proto::random_bytes(&mut b);
            let spread = u64::from_le_bytes(b) % audit_interval(&node);
            (now().max(0) as u64).saturating_sub(spread)
        }
        None => 0,
    };
    st.last_pass_at.store(last, Ordering::Relaxed);
    node.repair.last_scrub_at.store(last, Ordering::Relaxed);
    if super::remote::client(&node).is_some() {
        // an overflow block keeps every chunk in the remote bucket: nothing local to audit
        st.first_pass_done.store(true, Ordering::Relaxed);
        return;
    }
    loop {
        let t = now().max(0) as u64;
        let due = st.gating()
            || st.requested.swap(false, Ordering::Relaxed)
            || t.saturating_sub(st.last_pass_at.load(Ordering::Relaxed)) >= audit_interval(&node);
        if !due {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                _ = st.kick.notified() => {}
            }
            continue;
        }
        let (ready, _) = node.is_ready_to_work();
        if !ready || node.control.get().my_slot.is_none() || !caught_up_with_leader(&node).await {
            // asked for: keep the request until the node can do it
            if !st.gating() {
                st.requested.store(true, Ordering::Relaxed);
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }
        let started = Instant::now();
        let slot = node.my_slot();
        super::status::status_event(
            "audit",
            format!(
                "slot audit pass started for slot {slot}{}",
                if st.gating() {
                    " (a newcomer: not ready until it ends)"
                } else {
                    ""
                }
            ),
        );
        let (checked, absent, errors) = audit_pass(&node, slot).await;
        let at = now().max(0) as u64;
        st.pass_finished(checked, absent, errors, at);
        node.repair.last_scrub_at.store(at, Ordering::Relaxed);
        save_last_pass(&node, at);
        let msg = format!(
            "slot audit pass for slot {slot} done in {} s: {checked} pieces checked, {absent} absent and marked for repair, {errors} unreadable",
            started.elapsed().as_secs()
        );
        if errors > 0 {
            log::warn!(target: "azlin::audit", "{msg}");
        } else {
            super::status::status_event("audit", msg);
        }
        if absent > 0 {
            node.repair.kick.notify_one();
        }
    }
}

/// One pass over this node's slot: `(checked, absent, errors)`.
async fn audit_pass(node: &Arc<Node>, slot: u32) -> (u64, u64, u64) {
    let st = &node.repair.audit;
    st.running.store(true, Ordering::Relaxed);
    st.checked.store(0, Ordering::Relaxed);
    st.absent.store(0, Ordering::Relaxed);
    let rate = config_u64(node, "audit_rate_per_sec")
        .unwrap_or(AUDIT_RATE)
        .max(1);
    let started = Instant::now();
    let (mut checked, mut absent, mut errors) = (0u64, 0u64, 0u64);
    let mut first_error: Option<String> = None;
    let mut cursor: Option<[u8; 16]> = None;
    loop {
        let page = node
            .sm
            .lock()
            .pieces_of_slot(slot, None, cursor, AUDIT_BATCH);
        let (batch, next) = match page {
            Ok(p) => p,
            Err(e) => {
                errors += 1;
                log::error!(target: "azlin::audit", "slot audit: the state machine does not read: {e}");
                break;
            }
        };
        let mut gone = Vec::new();
        for (chunk, loc) in batch {
            if super::remote::is_remote(&chunk) {
                continue;
            }
            checked += 1;
            match node.store.has_piece(chunk.id, &loc).await {
                Ok(true) => {}
                Ok(false) => gone.push(chunk),
                Err(e) => {
                    errors += 1;
                    if first_error.is_none() {
                        first_error = Some(format!(
                            "chunk {} on {} v{}@{}: {e}",
                            azlin_proto::hex(&chunk.id),
                            loc.disk,
                            loc.volume,
                            loc.offset
                        ));
                    }
                }
            }
            let want = checked as f64 / rate as f64;
            let elapsed = started.elapsed().as_secs_f64();
            if want > elapsed {
                tokio::time::sleep(Duration::from_secs_f64(want - elapsed)).await;
            }
        }
        absent += gone.len() as u64;
        let marked = futures::stream::iter(gone)
            .map(|c| async move { node.mark_missing(&c, slot).await })
            .buffer_unordered(AUDIT_MARKS_IN_FLIGHT)
            .collect::<Vec<_>>()
            .await;
        for r in marked {
            if let Err(e) = r {
                errors += 1;
                if first_error.is_none() {
                    first_error = Some(format!("mark: {e}"));
                }
            }
        }
        st.checked.store(checked, Ordering::Relaxed);
        st.absent.store(absent, Ordering::Relaxed);
        match next {
            Some(n) => cursor = Some(n),
            None => break,
        }
    }
    if let Some(e) = first_error {
        log::warn!(target: "azlin::audit", "slot audit: {errors} piece(s) not checked or not marked, the first: {e}");
    }
    (checked, absent, errors)
}

impl RepairState {
    /// Nothing is missing in this node's slot: no repair runs. The upgrade gate and the heartbeat
    /// (`repair_bytes_left`) read `bytes_left`.
    pub fn idle(&self) {
        self.running.store(false, Ordering::Relaxed);
        self.rate.store(0, Ordering::Relaxed);
        self.bytes_left.store(0, Ordering::Relaxed);
    }

    /// A pass starts with `left` bytes missing in this node's slot. Whether the repair just started.
    pub fn busy(&self, left: u64) -> bool {
        self.bytes_left.store(left, Ordering::Relaxed);
        !self.running.swap(true, Ordering::Relaxed)
    }

    /// The pass rebuilt everything this node's slot missed.
    pub fn finished(&self) {
        self.running.store(false, Ordering::Relaxed);
        self.bytes_left.store(0, Ordering::Relaxed);
    }

    /// A pass over the slot's missing pieces ended with `left` rebuildable bytes still missing:
    /// none left is a finished repair, whatever lost chunks remain.
    pub fn pass_done(&self, left: u64) {
        if left == 0 {
            self.finished();
        } else {
            self.bytes_left.store(left, Ordering::Relaxed);
        }
    }
}

/// Rebuild attempts of one chunk, with every peer up, before it counts as lost.
const LOST_AFTER_FAILURES: u32 = 5;
/// Chunks the repair loop remembers as lost or failing (memory).
const REMEMBERED_CHUNKS: usize = 100_000;

/// Every peer of the block answers its ping ready: a rebuild that fails then fails for good.
async fn peers_all_ready(node: &Node) -> bool {
    let peers: Vec<u64> = node
        .control
        .get()
        .snap
        .nodes
        .iter()
        .map(|n| n.id as u64)
        .filter(|id| *id != node.node_id)
        .collect();
    for p in peers {
        match node.cluster.ping(p).await {
            Ok(ping) if ping.ready => {}
            _ => return false,
        }
    }
    true
}

pub async fn run(node: Arc<Node>) {
    let cap = node
        .cfg
        .dev
        .repair_rate_bytes
        .unwrap_or(50 * 1024 * 1024)
        .max(1024);
    // A cursor through the slot's missing rows (it wraps at the end of the table), so chunks that
    // cannot be rebuilt now never hold up the ones behind them.
    let mut cursor: Option<[u8; 16]> = None;
    let mut failures: std::collections::HashMap<[u8; 16], u32> = Default::default();
    let mut lost: std::collections::HashSet<[u8; 16]> = Default::default();
    let mut lost_bytes = 0u64;
    let mut reported = (Instant::now(), 0u64);
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            _ = node.repair.kick.notified() => {}
        }
        let (ready, _) = node.is_ready_to_work();
        if !ready {
            continue;
        }
        let slot = node.my_slot();
        let k = node.layout().k;
        let total = node.sm.lock().missing_bytes(slot).unwrap_or(0).max(0) as u64;
        let left = total.saturating_sub(lost_bytes);
        if left == 0 {
            if node.repair.running.load(Ordering::Relaxed) {
                log::warn!(target: "azlin::repair_finished", "repair finished for slot {slot}{}", lost_note(&lost));
            }
            node.repair.idle();
            cursor = None;
            continue;
        }
        let page = node.sm.lock().missing_for_slot(slot, cursor, 64);
        let (ids, next) = match page {
            Ok(p) => p,
            Err(e) => {
                log::warn!(target: "azlin::repair", "repair: the missing pieces do not read: {e}");
                continue;
            }
        };
        if node.repair.busy(left) {
            log::warn!(target: "azlin::repair_started", "repair started: {} bytes to rebuild for slot {slot}", left);
            reported = (Instant::now(), left);
        }
        let started = Instant::now();
        let mut done_bytes = 0u64;
        for id in ids {
            if lost.contains(&id) {
                continue;
            }
            let chunk = match node.sm.lock().chunk(&id) {
                Ok(Some(c)) => c,
                Ok(None) => continue,
                Err(e) => {
                    log::warn!(target: "azlin::repair", "repair: chunk {} does not read: {e}", azlin_proto::hex(&id));
                    continue;
                }
            };
            if !rebuildable(&chunk.pieces, slot, k) {
                let have = chunk.pieces.iter().filter(|p| p.is_some()).count();
                crate::event!(
                    log::Level::Error,
                    "piece_lost",
                    "chunk {} is lost: {have} piece(s) left, {k} needed to rebuild slot {slot}",
                    azlin_proto::hex(&id)
                );
                if lost.len() < REMEMBERED_CHUNKS {
                    lost.insert(id);
                    lost_bytes += chunk.piece_len as u64;
                }
                node.repair.lost.store(lost.len() as u64, Ordering::Relaxed);
                continue;
            }
            match datapath::rebuild_piece(&node, &chunk, slot).await {
                Ok(piece) => {
                    failures.remove(&id);
                    let len = piece.len() as u64;
                    match node.store.put_piece(id, piece, false).await {
                        Ok(loc) => {
                            if let Err(e) = node
                                .propose(RaftRequest::PieceRelocated {
                                    chunk_id: id,
                                    slot,
                                    locator: Some(loc.clone()),
                                })
                                .await
                            {
                                // The bytes written are garbage until a later pass.
                                node.store.add_garbage(&loc);
                                log::warn!(target: "azlin::repair", "repair: could not record piece: {e}");
                            } else {
                                node.repair.repaired.fetch_add(1, Ordering::Relaxed);
                                done_bytes += len;
                            }
                        }
                        Err(e) => log::warn!(target: "azlin::repair", "repair: store: {e}"),
                    }
                }
                Err(e) => {
                    let n = failures.entry(id).or_insert(0);
                    *n += 1;
                    let tries = *n;
                    log::debug!(
                        "repair: chunk {} not rebuildable yet ({tries}): {e}",
                        azlin_proto::hex(&id)
                    );
                    if tries >= LOST_AFTER_FAILURES && peers_all_ready(&node).await {
                        crate::event!(log::Level::Error, "piece_lost", "chunk {} is lost: {tries} rebuilds of slot {slot} failed with every peer up ({e})", azlin_proto::hex(&id));
                        failures.remove(&id);
                        if lost.len() < REMEMBERED_CHUNKS {
                            lost.insert(id);
                            lost_bytes += chunk.piece_len as u64;
                        }
                        node.repair.lost.store(lost.len() as u64, Ordering::Relaxed);
                    }
                    if failures.len() > REMEMBERED_CHUNKS {
                        failures.clear();
                    }
                }
            }
            // rate cap
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let want = done_bytes as f64 / cap as f64;
            if want > elapsed {
                tokio::time::sleep(Duration::from_secs_f64(want - elapsed)).await;
            }
            node.repair.rate.store(
                (done_bytes as f64 / started.elapsed().as_secs_f64().max(0.001)) as u64,
                Ordering::Relaxed,
            );
        }
        cursor = next;
        let total = node.sm.lock().missing_bytes(slot).unwrap_or(0).max(0) as u64;
        let left = total.saturating_sub(lost_bytes);
        if cursor.is_none() {
            // the end of the table: a pass is over
            if left == 0 {
                log::warn!(target: "azlin::repair_finished", "repair finished for slot {slot}{}", lost_note(&lost));
            }
            node.repair.pass_done(left);
        } else {
            node.repair.bytes_left.store(left, Ordering::Relaxed);
        }
        // Progress every 10 % of what was left at the last report, or every 10 minutes.
        let (at, then) = reported;
        if left > 0
            && (left.saturating_mul(10) < then.saturating_mul(9)
                || at.elapsed() > Duration::from_secs(600))
        {
            super::status::status_event(
                "repair",
                format!(
                    "repair of slot {slot}: {left} bytes left, {} B/s, {} pieces rebuilt so far, {} chunk(s) lost",
                    node.repair.rate.load(Ordering::Relaxed),
                    node.repair.repaired.load(Ordering::Relaxed),
                    lost.len()
                ),
            );
            reported = (Instant::now(), left);
        }
    }
}

fn lost_note(lost: &std::collections::HashSet<[u8; 16]>) -> String {
    if lost.is_empty() {
        String::new()
    } else {
        format!(" ({} chunk(s) lost: see the piece_lost events)", lost.len())
    }
}

/// One retention tick proposed by the leader: windows from the bucket's retention days (dev builds can
/// shorten them through `node.toml`). Returns the apply result. It covers every bucket the control
/// state holds: the cluster's other blocks' too, whichever block the leader stands in (REVIEW27
/// R03).
pub async fn retention_tick(node: &Node) -> Result<RaftResponse, NodeError> {
    let t = now();
    let flag = node.cfg.dev.delete_flag_secs.unwrap_or(DELETE_FLAG_SECS);
    let st = node.control.get();
    let purge: Vec<(String, i64)> = st
        .snap
        .buckets
        .iter()
        .map(|b| {
            let window = node
                .cfg
                .dev
                .delete_purge_secs
                .unwrap_or(b.retention_days.max(14) * 86_400);
            (b.name.clone(), t - window)
        })
        .collect();
    let r = node
        .propose(RaftRequest::Retention {
            at: t,
            uploads_before: t - UPLOAD_EXPIRY_SECS,
            cold_before: t - flag,
            purge,
        })
        .await?;
    for b in st.snap.buckets.iter().filter(|b| {
        b.deleted_at
            .map(|d| t - d > CANCELLED_BUCKET_SECS)
            .unwrap_or(false)
    }) {
        if let Err(e) = node
            .propose(RaftRequest::BucketPurge {
                bucket: b.name.clone(),
                at: t,
            })
            .await
        {
            log::warn!(target: "azlin::retention", "purging the cancelled bucket {}: {e} (the next tick tries again)", b.name);
        }
    }
    Ok(r)
}

/// A restore request's status, written with three tries; a failure is logged (the request stays
/// queued in Turso, and is proposed again under its request id: it gets its first answer and is
/// not applied again, K2-4).
async fn set_restore_status(
    client: &crate::util::http::ControlClient,
    sql: &str,
    args: Vec<azlin_proto::hrana::Value>,
    id: &str,
) {
    let mut last = String::new();
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(500 * attempt)).await;
        }
        match client.execute(sql, args.clone()).await {
            Ok(_) => return,
            Err(e) => last = e.to_string(),
        }
    }
    log::warn!(target: "azlin::restore", "restore {id}: the status did not reach Turso: {last}");
}

/// Restore requests queued by the token server: the leader applies them through Raft.
pub async fn restore_requests(node: &Node) {
    let Some(client) = node.control.client() else {
        return;
    };
    let st = node.control.get();
    let buckets: Vec<String> = st.snap.buckets.iter().map(|b| b.name.clone()).collect();
    if buckets.is_empty() {
        return;
    }
    let rows = match client
        .query(
            "select * from restore_requests where status = 'queued' order by requested_at limit 20",
            vec![],
        )
        .await
    {
        Ok(r) => r,
        // the table only exists once a restore was requested: nothing to do, nothing to report
        Err(_) => return,
    };
    for r in rows.iter() {
        let bucket = r.str("bucket");
        if !buckets.contains(&bucket) {
            continue;
        }
        let id = r.str("id");
        let t = now();
        // Only a request the token server signed counts. Otherwise a Turso writer could tombstone
        // any prefix of any bucket of this block.
        let (prefix, as_of, at) = (r.str("prefix"), r.i64("as_of"), r.i64("requested_at"));
        let msg = azlin_proto::rowsig::restore_msg(&id, &bucket, &prefix, as_of, at);
        let sig = r.opt_str("sig");
        if let Err(why) = st.trust.check_row(&msg, sig.as_deref(), t, st.overlap) {
            let sql = "update restore_requests set status = 'refused', error = ? where id = ? and status = 'queued'";
            let error = format!("refused: {why}");
            set_restore_status(client, sql, azlin_proto::args![error, id.clone()], &id).await;
            log::warn!(target: "azlin::restore", "restore {id}: refused ({why})");
            continue;
        }
        // one restore request applies once, whichever leader proposes it and however often
        // (its status write failing, a new leader reading it queued): its request id is the
        // request's own (K2-4). Until every node reads protocol 6 a restore waits, queued.
        if !node.raft.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await {
            log::info!(target: "azlin::restore", "restore {id}: waits until every node of the group runs a release that reads protocol {}", azlin_proto::raft::PROPOSED_PROTOCOL);
            continue;
        }
        let request = RaftRequest::Restore {
            bucket,
            prefix: r.str("prefix"),
            as_of: r.i64("as_of"),
            at: t,
        };
        let rid = azlin_proto::raft::request_id_of(&format!("restore_requests:{id}"));
        let res = node.propose_with_id(request, rid).await;
        let (status, objects, error) = match res {
            Ok(RaftResponse::Restored { objects }) => ("done", Some(objects as i64), None),
            Ok(other) => ("failed", None, Some(format!("{other:?}"))),
            // it may still apply: it stays queued, and proposed again it gets its answer
            Err(e) => {
                log::warn!(target: "azlin::restore", "restore {id}: {e} (proposed again under its request id)");
                continue;
            }
        };
        let sql = "update restore_requests set status = ?, done_at = ?, objects = ?, error = ? where id = ?";
        let values = azlin_proto::args![status, t, objects, error, id.clone()];
        set_restore_status(client, sql, values, &id).await;
        log::warn!(target: "azlin::restore", "restore {id}: {status} {}", objects.map(|o| format!("{o} objects")).unwrap_or_default());
    }
}

/// The leader runs retention hourly and restore requests every few seconds; every node moves its own
/// cold pieces.
pub async fn retention_loop(node: Arc<Node>) {
    let interval = Duration::from_secs(
        node.control
            .get()
            .config("retention_interval_secs")
            .and_then(|v| v.parse().ok())
            .unwrap_or(3600),
    );
    let restore_every = Duration::from_secs(3);
    let mut last_retention = Instant::now();
    loop {
        tokio::time::sleep(restore_every).await;
        if node.raft.is_leader().await {
            restore_requests(&node).await;
        }
        if last_retention.elapsed() < interval {
            continue;
        }
        last_retention = Instant::now();
        if node.raft.is_leader().await {
            match retention_tick(&node).await {
                Ok(RaftResponse::Purged { objects, bytes }) if objects > 0 => {
                    log::info!("retention: purged {objects} versions ({bytes} bytes)")
                }
                Ok(_) => {}
                Err(e) => log::warn!("retention: {e}"),
            }
        }
        cold_move(&node).await;
    }
}

/// Copies pieces of cold tombstones into cold volumes, so the live volumes stay dense. 256
/// tombstones a pass, continuing where the last pass ended (the cursor wraps at the end).
pub async fn cold_move(node: &Node) {
    let slot = node.my_slot();
    let after = node.repair.cold_cursor.load(Ordering::Relaxed);
    let page = node.sm.lock().cold_pending(slot, after, 256);
    let pending = match page {
        Ok((p, next)) => {
            node.repair
                .cold_cursor
                .store(next.unwrap_or(0), Ordering::Relaxed);
            p
        }
        Err(e) => {
            log::warn!(target: "azlin::cold_mover", "cold mover: {e}");
            return;
        }
    };
    let mut moves = Vec::new();
    for (chunk, loc) in pending {
        match node.store.get_piece(&loc).await {
            Ok(data) => match node.store.put_piece(chunk.id, data, true).await {
                Ok(new_loc) => moves.push((chunk.id, new_loc)),
                Err(e) => log::warn!(target: "azlin::cold_mover", "cold mover: write: {e}"),
            },
            // an unreadable piece stays where it is; the slot audit and the repair look after it
            Err(e) => log::debug!("cold mover: read: {e}"),
        }
    }
    if !moves.is_empty() {
        let n = moves.len();
        let moves_copy = moves.clone();
        if let Err(e) = node.propose(RaftRequest::ColdMoved { slot, moves }).await {
            // The copies are garbage until a later pass moves them again.
            for (_, loc) in &moves_copy {
                node.store.add_garbage(loc);
            }
            log::warn!(target: "azlin::cold_mover", "cold mover: record: {e}");
        } else {
            log::info!("cold mover: moved {n} pieces to cold volumes");
        }
    }
}

/// SMART values of the disk behind a data directory (init's reading, `s3d::health`), for the
/// hourly `disk_health` report. None means the disk did not say.
#[derive(Debug, Clone, Default)]
pub struct Smart {
    /// The disk's own verdict (SMART RETURN STATUS). True when it gave none.
    pub healthy: bool,
    /// Reallocated sectors (attribute 5).
    pub reallocated: Option<i64>,
    /// Sectors waiting to be reallocated (attribute 197).
    pub pending: Option<i64>,
    /// Temperature in degrees Celsius (attribute 194).
    pub temp_c: Option<i64>,
    /// Power-on hours (attribute 9).
    pub power_on_hours: Option<i64>,
    /// Uncorrectable transfer errors (attribute 199, UDMA CRC errors).
    pub io_errors: Option<i64>,
}

pub fn smart_snapshot(dir: &std::path::Path) -> Smart {
    // init reads the disk (s3d may not talk to its firmware) and leaves the reading for us
    match super::health::HealthFiles::detect().read(dir) {
        Ok(h) => super::health::to_smart(h.as_ref()),
        Err(e) => {
            log::warn!(target: "azlin::disk_health", "{e}");
            super::health::to_smart(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc(disk: &str) -> Option<azlin_proto::raft::Locator> {
        Some(azlin_proto::raft::Locator {
            disk: disk.into(),
            volume: 1,
            offset: 0,
            len: 64,
            blake3: [1; 32],
        })
    }

    #[test]
    fn a_piece_is_marked_missing_only_while_the_chunk_keeps_k_other_pieces() {
        // 2+1: three locators, one mark leaves two
        let full = vec![loc("d0"), loc("d0"), loc("d0")];
        assert!(mark_keeps_k(&full, 2, 2));
        // one already missing: a second mark would leave one, below k, while the bytes may still
        // be on a disk that did not mount: the locator stays
        let one_gone = vec![loc("d0"), None, loc("d0")];
        assert!(!mark_keeps_k(&one_gone, 2, 2));
        assert!(
            mark_keeps_k(&one_gone, 1, 2),
            "the missing slot itself: nothing changes"
        );
        // 4+2: a third mark is refused
        let two_gone = vec![loc("d"), loc("d"), None, None, loc("d"), loc("d")];
        assert!(!mark_keeps_k(&two_gone, 0, 4));
        let one_of_six_gone = vec![loc("d"), loc("d"), None, loc("d"), loc("d"), loc("d")];
        assert!(mark_keeps_k(&one_of_six_gone, 0, 4));
        assert!(!mark_keeps_k(&full, 7, 2), "a slot outside the chunk");
    }

    /// K4-1: a node was a newcomer only while its Raft log did not exist yet. A replacement that
    /// restarted during its first slot audit had a log by then: it reported ready, its next
    /// pass landed anywhere in 7 days, and the old slot's pieces were never marked missing. The
    /// owed audit is kept in the state home until the first full pass ends.
    #[test]
    fn k4_1_a_newcomer_stays_one_across_a_restart_until_its_first_full_audit() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(AUDIT_FILE);
        // the first start: no Raft log yet
        assert!(newcomer_at_start(&p, true).unwrap());
        // the restart in the middle of the audit: the log exists now
        assert!(
            newcomer_at_start(&p, false).unwrap(),
            "a restart mid-audit made the newcomer an old node"
        );
        let st = AuditState::default();
        st.newcomer
            .store(newcomer_at_start(&p, false).unwrap(), Ordering::Relaxed);
        assert!(st.gating(), "ready before its first full pass");
        // the first full pass ends
        write_last_pass(&p, 1_700_000_000).unwrap();
        assert!(!newcomer_at_start(&p, false).unwrap());
        assert_eq!(read_audit(&p).unwrap().last_pass_at, Some(1_700_000_000));
        // an old file (before the mark) reads as before
        std::fs::write(&p, br#"{"last_pass_at":5}"#).unwrap();
        assert_eq!(
            read_audit(&p),
            Ok(AuditFile {
                last_pass_at: Some(5),
                newcomer: false
            })
        );
    }

    /// Test review 3: a damaged audit.json read as `newcomer: false`, with no event. A replacement
    /// restarted mid-audit then reported ready and never marked the old slot's pieces missing. It is
    /// an error now, and the start refuses to go on with it.
    #[test]
    fn a_damaged_audit_mark_keeps_the_newcomer_gated_and_says_so() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(AUDIT_FILE);
        assert!(newcomer_at_start(&p, true).unwrap());
        std::fs::write(&p, b"{torn").unwrap();
        let e = newcomer_at_start(&p, false).expect_err("a damaged mark read as no newcomer");
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        assert!(e.to_string().contains(AUDIT_FILE), "{e}");
        assert!(read_audit(&p).is_err());
        // a fresh log writes the mark anew whatever was there
        assert!(newcomer_at_start(&p, true).unwrap());
        assert!(newcomer_at_start(&p, false).unwrap());
    }

    #[test]
    fn a_newcomer_serves_only_after_its_first_slot_audit_and_an_old_node_at_once() {
        let st = AuditState::default();
        assert!(!st.gating(), "a node that had a Raft log serves at once");
        st.newcomer.store(true, Ordering::Relaxed);
        assert!(st.gating(), "a fresh node in a slot audits first");
        st.pass_finished(10, 10, 0, 1_000);
        assert!(!st.gating(), "after its first full pass");
        assert_eq!(st.passes.load(Ordering::Relaxed), 1);
        assert_eq!(st.last_absent.load(Ordering::Relaxed), 10);
        assert_eq!(st.last_pass_at.load(Ordering::Relaxed), 1_000);
    }

    #[test]
    fn a_chunk_without_k_other_pieces_is_lost_and_never_holds_the_repair_or_the_gate() {
        // 2+1: slot 2 missing, two others: rebuildable
        let one = vec![loc("d0"), loc("d0"), None];
        assert!(rebuildable(&one, 2, 2));
        // two missing: one piece left, lost for good
        let two = vec![loc("d0"), None, None];
        assert!(!rebuildable(&two, 2, 2) && !rebuildable(&two, 1, 2));
        let st = RepairState::default();
        assert!(st.busy(1000));
        // A pass that ends with only lost chunks left is a finished repair: the gate sees 0 left.
        st.lost.store(3, Ordering::Relaxed);
        st.pass_done(0);
        assert!(!st.running.load(Ordering::Relaxed));
        assert_eq!(st.bytes_left.load(Ordering::Relaxed), 0);
        assert_eq!(
            st.lost.load(Ordering::Relaxed),
            3,
            "reported, not waited for"
        );
        assert!(st.busy(4096));
        st.pass_done(4096);
        assert!(
            st.running.load(Ordering::Relaxed),
            "rebuildable bytes left: still running"
        );
        assert_eq!(st.bytes_left.load(Ordering::Relaxed), 4096);
    }

    #[test]
    fn a_finished_repair_leaves_nothing_for_the_upgrade_gate_to_wait_for() {
        // A finished repair must reset bytes_left. If it kept the first pass's figure, the upgrade
        // gate would wait for "own repair still running" for ever.
        let st = RepairState::default();
        assert!(st.busy(38 * 64 * 1024), "the first pass starts the repair");
        assert!(!st.busy(20 * 64 * 1024), "a second pass of the same repair");
        assert_eq!(st.bytes_left.load(Ordering::Relaxed), 20 * 64 * 1024);
        st.finished();
        assert!(!st.running.load(Ordering::Relaxed));
        assert_eq!(
            st.bytes_left.load(Ordering::Relaxed),
            0,
            "nothing is left once the slot misses nothing"
        );
        // missing rows that went away without a pass (their chunk was purged) read 0
        // on the next tick
        assert!(st.busy(4096));
        st.idle();
        assert_eq!(st.bytes_left.load(Ordering::Relaxed), 0);
        assert_eq!(st.rate.load(Ordering::Relaxed), 0);
        assert!(st.busy(4096), "a later repair starts again");
    }
}
