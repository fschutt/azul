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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::outcome::Read;
use azlin_proto::placement::sign::Pause;
use azlin_proto::raft::{
    Locator, RaftRequest, RaftResponse, CANCELLED_BUCKET_SECS, DELETE_FLAG_SECS, UPLOAD_EXPIRY_SECS,
};
use azlin_proto::restore_latch::{
    self as rl, db_now_stmt, page_stmt, PageClock, ReportStatus, RestoreReport, REPORT_SQL,
    RUNNING_REPORT_SQL,
};
use azlin_proto::restore_status::{self as rs, Request, RestoreRan};
use futures::StreamExt;

use super::map::MayDelete;
use super::placed::Trash;
use super::store::shard::order_refused;
use super::{datapath, Node, NodeError};
use crate::util::now;
use azlin_proto::units::UnixSecs;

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
pub const AUDIT_INTERVAL_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(7 * 86_400);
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

    /// `/admin/status` `audit`.
    pub fn status(&self) -> azlin_proto::admin_doc::SlotAudit {
        let r = |a: &AtomicU64| a.load(Ordering::Relaxed);
        azlin_proto::admin_doc::SlotAudit {
            newcomer: self.newcomer.load(Ordering::Relaxed),
            first_pass_done: self.first_pass_done.load(Ordering::Relaxed),
            running: self.running.load(Ordering::Relaxed),
            passes: r(&self.passes),
            checked: r(&self.checked),
            absent: r(&self.absent),
            last_checked: r(&self.last_checked),
            last_absent: r(&self.last_absent),
            last_errors: r(&self.last_errors),
            last_pass_at: UnixSecs::new(i64::try_from(r(&self.last_pass_at)).unwrap_or(i64::MAX)),
        }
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

/// How many log entries a node may be behind its leader and still count as caught up.
const CATCH_UP_SLACK: u64 = 64;

/// Whether a node that applied `mine` entries is within [`CATCH_UP_SLACK`] of a leader that applied
/// `leader_applied`.
pub(crate) fn within_slack(leader_applied: u64, mine: u64) -> bool {
    leader_applied <= mine.saturating_add(CATCH_UP_SLACK)
}

/// This node knows a leader, is in its membership and applied about what the leader did: the state
/// machine it audits against is the block's (a newcomer before its snapshot has an empty one). The
/// answer the slot audit waits for and HeadBucket's usage proof is signed on (REVIEW28 B5-5).
pub(crate) async fn caught_up_with_leader(node: &Node) -> bool {
    let m = node.raft.metrics();
    // a core a storage failure stopped keeps its last leader in the metrics (R04)
    if m.running_state.is_err() {
        return false;
    }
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
        Ok(p) => within_slack(p.applied, mine),
        Err(_) => false,
    }
}

/// Seconds between slot audit passes (node_config `audit_interval_secs`, at least a minute).
fn audit_interval(node: &Node) -> u64 {
    config_u64(node, "audit_interval_secs")
        .unwrap_or(node.intervals().audit)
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
            azlin_proto::events::EventKind::Audit,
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
            super::status::status_event(azlin_proto::events::EventKind::Audit, msg);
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
            .read(move |db| db.pieces_of_slot(slot, None, cursor, AUDIT_BATCH))
            .await;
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
        .map_or(50 * 1024 * 1024, azlin_proto::units::ByteSize::get)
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
        // unread: no verdict this round (read as 0, the repair would call itself finished and
        // the heartbeat would say no work is left)
        let total = match node.sm.read(move |db| db.missing_bytes(slot)).await {
            Read::Found(b) => b.max(0) as u64,
            Read::Absent | Read::Failed(_) => {
                log::warn!(target: "azlin::repair", "repair: the missing pieces' bytes do not read; tried again");
                continue;
            }
        };
        let left = total.saturating_sub(lost_bytes);
        if left == 0 {
            if node.repair.running.load(Ordering::Relaxed) {
                log::warn!(target: "azlin::repair_finished", "repair finished for slot {slot}{}", lost_note(&lost));
            }
            node.repair.idle();
            cursor = None;
            continue;
        }
        let page = node
            .sm
            .read(move |db| db.missing_for_slot(slot, cursor, 64))
            .await;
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
            let chunk = match node.sm.read(move |db| db.chunk(&id)).await {
                Read::Found(c) => c,
                Read::Absent => continue,
                // unread: neither rebuilt nor counted lost on a doubt; the next pass reads it again
                Read::Failed(e) => {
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
                // pieces that did not answer (CHAOSBLOCK28 packet-loss: the links dropped every
                // fetch, five such passes with the peers' pings ready called the chunk lost, and a
                // lost chunk is never tried again, so it stayed missing on a healed network)
                Err(datapath::RebuildFailed::Unreached(e)) => {
                    log::debug!(
                        "repair: chunk {} not rebuilt now, its pieces did not answer: {e}",
                        azlin_proto::hex(&id)
                    );
                }
                Err(datapath::RebuildFailed::Failed(e)) => {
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
        // unread: the bytes left stay as last counted, and no pass ends on a doubt
        let total = match node.sm.read(move |db| db.missing_bytes(slot)).await {
            Read::Found(b) => b.max(0) as u64,
            Read::Absent | Read::Failed(_) => {
                log::warn!(target: "azlin::repair", "repair: the missing pieces' bytes do not read; tried again");
                continue;
            }
        };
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
                azlin_proto::events::EventKind::Repair,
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

/// The most days a bucket's deleted versions are kept: a retention setting past it is taken as
/// this (K8-6: `days * 86_400` of an absurd setting wrapped, and the tick purged every deleted
/// version of the bucket at once).
pub const RETENTION_DAYS_MAX: i64 = 3650;
/// The fewest days a bucket's deleted versions are kept, whatever its setting says (D48).
pub const RETENTION_DAYS_MIN: i64 = 14;
/// Rows one page of a purge or a retention tick takes at most (K7-2).
pub const PURGE_PAGE_ROWS: u32 = 500;
/// Keys one page of a restore takes at most (K7-2).
pub const RESTORE_PAGE_KEYS: u32 = 500;
/// The most pages one purge or tick proposes; the next tick goes on where it stopped.
const PAGES_MAX: u32 = 100_000;
/// The buckets without a window one `retention` event names; the rest of them are counted.
const NO_WINDOW_NAMED: usize = 5;

/// How long a bucket keeps a deleted version (K8-6), from its row's retention (`retention`, a
/// count of days as the row holds it): the setting within
/// [`RETENTION_DAYS_MIN`]..=[`RETENTION_DAYS_MAX`] days, as a span that never wraps (RF8). None
/// when that count is no `Days` (the clamp sits inside their range, so no setting does that
/// today): the bucket then has NO window, and a window that cannot be computed purges nothing
/// (planning/architecture.md §2.16: nothing purges early). It was a span of 0 s, a cutoff of
/// `now`, which took every deleted version of the bucket (P1-7).
pub fn purge_window(retention: i64) -> Option<azlin_proto::units::Secs> {
    window_of(azlin_proto::units::Days::from_i64(
        retention.clamp(RETENTION_DAYS_MIN, RETENTION_DAYS_MAX),
    ))
}

/// The span of `days`, none for none: never a span of 0 s, which is a cutoff of `now`
/// ([`purge_window`]).
fn window_of(days: Option<azlin_proto::units::Days>) -> Option<azlin_proto::units::Secs> {
    days.map(azlin_proto::units::Days::secs)
}

/// What a retention tick purges, from [`retention_cutoffs`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RetentionCutoffs {
    /// Each bucket's purge cutoff: its deleted versions older than it go.
    pub purge: Vec<(String, i64)>,
    /// The buckets with no window ([`purge_window`]): no cutoff, so the tick keeps every deleted
    /// version of each, and says so ([`retention_run`]).
    pub no_window: Vec<String>,
}

/// Each bucket's purge cutoff for a retention tick at `t` (its deleted versions older than it go),
/// from the bucket's window (`buckets`, [`purge_window`] of its retention), `dev_window` replacing
/// every bucket's window in dev builds. A bucket with no window gets no cutoff and is named in
/// `no_window`. None while this node's clock sync fails (`time_sync_failed`): a leader whose clock
/// may run ahead purges nothing, since a cutoff from a clock ahead takes deleted versions still
/// inside their window. The time of the settled disputes `pauses` does not count ([`active_time_ago`]).
pub fn retention_cutoffs(
    t: i64,
    buckets: &[(String, Option<azlin_proto::units::Secs>)],
    dev_window: Option<i64>,
    pauses: &[Pause],
    time_sync_failed: bool,
) -> Option<RetentionCutoffs> {
    if time_sync_failed {
        return None;
    }
    let mut cut = RetentionCutoffs::default();
    for (name, window) in buckets {
        // a dev build's window is its own choice: it stands where the row's window is none
        match dev_window.or_else(|| window.map(azlin_proto::units::Secs::to_i64)) {
            Some(span) => cut
                .purge
                .push((name.clone(), active_time_ago(t, span, pauses))),
            None => cut.no_window.push(name.clone()),
        }
    }
    Some(cut)
}

/// The time `window` before `t`, where the time of a dispute between two maps does not count: a person
/// cannot fetch a file back from the trash while the drive stands still, so the file's days wait too.
/// Example: a file has 3 of its 30 days left when a dispute begins, and the dispute lasts a week. At its
/// end the file still has 3 days. `pauses` are the settled disputes. Each second counts once, also when two
/// of them overlap, and one that is not over at `t` counts as far as it lies before `t`.
pub(super) fn active_time_ago(t: i64, window: i64, pauses: &[Pause]) -> i64 {
    let mut newest_first = pauses.to_vec();
    newest_first.sort_by_key(|pause| std::cmp::Reverse(pause.until));
    let (mut at, mut left) = (t, window.max(0));
    for pause in newest_first {
        let (from, until) = (pause.from, pause.until.min(at));
        if from >= until {
            continue;
        }
        let since = at.saturating_sub(until);
        if left <= since {
            break;
        }
        left = left.saturating_sub(since);
        at = from;
    }
    at.saturating_sub(left)
}

/// Why nothing is purged now: two maps are in dispute, or the control state is too old
/// ([`purge_control_refusal`]). None when a purge may go on.
pub fn purge_refusal(may: &MayDelete, age: azlin_proto::units::Secs) -> Option<String> {
    match may {
        MayDelete::No(dispute) => Some(format!("nothing is deleted now: {dispute}")),
        MayDelete::Yes => purge_control_refusal(age),
    }
}

/// How old the control state may be for a purge (REVIEW28 B3-2): ten polls. A purge acts on what the
/// control rows say (a cancelled drive, a bucket's retention), and cannot be taken back. A leader
/// whose polls fail for longer purges nothing: a ban lifted, a payment, a longer retention since
/// its last good poll must count.
pub const PURGE_CONTROL_MAX_AGE: azlin_proto::units::Secs = azlin_proto::units::Secs::mins(5);

/// How old the node's control state is, with the `control_age_secs` test fault's; `u64::MAX` seconds when it has no age:
/// before any read, or stamped ahead of the clock by more than a step (D11, X-AR2-C1: a clock that stepped back). The one
/// age [`super::control::Control::is_fresh`] judges.
pub fn control_age(node: &Node) -> azlin_proto::units::Secs {
    node.control
        .age()
        .unwrap_or(azlin_proto::units::Secs::new(u64::MAX))
}

/// Why a purge waits for a control state of `age`: none while it is within
/// [`PURGE_CONTROL_MAX_AGE`].
pub fn purge_control_refusal(age: azlin_proto::units::Secs) -> Option<String> {
    (age > PURGE_CONTROL_MAX_AGE).then(|| {
        if age.get() == u64::MAX {
            "the control state was never read, or is stamped in the future (a clock that stepped back)".to_string()
        } else {
            format!(
                "the control state is {} s old (Turso unreachable from this leader?), and a purge acts on what it says",
                age.get()
            )
        }
    })
}

/// One retention tick proposed by the leader: windows from the bucket's retention days (dev builds can
/// shorten them through `node.toml`). Returns the apply result. It covers every bucket the control
/// state holds: the cluster's other blocks' too, whichever block the leader stands in (REVIEW27
/// R03). Once every node reads protocol 6 it goes in pages (K7-2); a leader whose clock sync
/// fails runs none.
pub async fn retention_tick(node: &Node) -> Result<RaftResponse, NodeError> {
    // a purge acts on what the control rows say, and the purge of a cancelled drive cannot be
    // taken back: read them again first (a ban lifted, a longer retention since the last poll
    // must count), B3-2. The age is checked after it, never assumed: a forced poll that finds
    // another running returns without polling.
    node.control.refresh_now().await;
    let st = node.control.get();
    let t = now();
    let trash = node.maps.trash();
    let cancelled_before = active_time_ago(t, CANCELLED_BUCKET_SECS.to_i64(), &trash.pauses);
    let inputs = RetentionInputs {
        t,
        control_age: control_age(node),
        trash,
        flag: node
            .cfg
            .dev
            .delete_flag_secs
            .unwrap_or(DELETE_FLAG_SECS)
            .to_i64(),
        buckets: st
            .snap
            .buckets
            .iter()
            .map(|b| (b.name.clone(), purge_window(b.retention_days.to_i64())))
            .collect(),
        cancelled: st
            .snap
            .buckets
            .iter()
            .filter(|b| b.deleted_at.is_some_and(|d| d < cancelled_before))
            .map(|b| b.name.clone())
            .collect(),
        dev_window: node
            .cfg
            .dev
            .delete_purge_secs
            .map(azlin_proto::units::Secs::to_i64),
        init_status: super::netops::status(),
        paged: node.raft.speaks(azlin_proto::raft::PAGED_PROTOCOL).await,
        limit: PURGE_PAGE_ROWS,
    };
    retention_run(&inputs, |req| node.propose(req)).await
}

/// What a retention tick works from ([`retention_tick`] reads it off the leader): its clock,
/// the age of its control state, the cold flag's delay, each bucket's purge window, the buckets
/// cancelled long enough to purge, a dev build's window, init's status document (whose clock
/// sync may fail), whether every node reads the paged entries, and a page's rows.
pub struct RetentionInputs {
    pub t: i64,
    /// How old the control state is ([`control_age`]): a purge waits for a fresh one
    /// ([`PURGE_CONTROL_MAX_AGE`]).
    pub control_age: azlin_proto::units::Secs,
    /// While two maps are in dispute the tick purges nothing, and the time of a settled dispute does not count for a
    /// deleted version, a cancelled bucket or an upload that was begun.
    pub trash: Trash,
    pub flag: i64,
    /// Each bucket's window ([`purge_window`] of its retention days): none where that makes no
    /// span, and the tick keeps every deleted version of such a bucket.
    pub buckets: Vec<(String, Option<azlin_proto::units::Secs>)>,
    pub cancelled: Vec<String>,
    pub dev_window: Option<i64>,
    pub init_status: Option<azlin_proto::admin_doc::NetStatus>,
    pub paged: bool,
    pub limit: u32,
}

/// The retention tick's loop over `propose` (the node's, or a test's): nothing at all while
/// init's status says the clock sync fails (a clock ahead would purge versions inside their
/// window); else the tick in pages until one says nothing is left (or whole, before protocol 6),
/// then each cancelled bucket's purge. A bucket with no window keeps every deleted version, and
/// one event says so. The tick's answer.
pub async fn retention_run<P, F>(
    i: &RetentionInputs,
    mut propose: P,
) -> Result<RaftResponse, NodeError>
where
    P: FnMut(RaftRequest) -> F,
    F: std::future::Future<Output = Result<RaftResponse, NodeError>>,
{
    let t = i.t;
    let time_sync_failed = super::netops::time_sync_failed_since(i.init_status.as_ref()).is_some();
    let Some(RetentionCutoffs { purge, no_window }) = retention_cutoffs(
        t,
        &i.buckets,
        i.dev_window,
        &i.trash.pauses,
        time_sync_failed,
    ) else {
        crate::event!(
            log::Level::Warn,
            "retention",
            "the retention tick is skipped: this leader's clock sync fails, and a clock that runs ahead would purge deleted versions inside their window"
        );
        return Ok(RaftResponse::Purged {
            objects: 0,
            bytes: 0,
        });
    };
    if let Some(why) = purge_refusal(&i.trash.may_delete, i.control_age) {
        crate::event!(
            log::Level::Warn,
            "retention",
            "the retention tick is skipped: {why}"
        );
        return Ok(RaftResponse::Purged {
            objects: 0,
            bytes: 0,
        });
    }
    if !no_window.is_empty() {
        let n = no_window.len();
        let named: Vec<&str> = no_window
            .iter()
            .take(NO_WINDOW_NAMED)
            .map(String::as_str)
            .collect();
        let more = n.saturating_sub(NO_WINDOW_NAMED);
        crate::event!(
            log::Level::Warn,
            "retention",
            "the retention tick keeps every deleted version of {n} bucket(s) ({}{}): the retention window of each cannot be computed, and a window that cannot be computed purges nothing",
            named.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        );
    }
    let uploads_before = active_time_ago(t, UPLOAD_EXPIRY_SECS.to_i64(), &i.trash.pauses);
    let r = if i.paged {
        let (mut objects, mut bytes) = (0u64, 0u64);
        let mut done = false;
        for _ in 0..PAGES_MAX {
            let page = RaftRequest::RetentionPage {
                at: t,
                uploads_before,
                cold_before: t - i.flag,
                purge: purge.clone(),
                limit: i.limit,
            };
            match propose(page).await? {
                RaftResponse::PurgedPage {
                    objects: o,
                    bytes: b,
                    more,
                } => {
                    objects += o;
                    bytes += b;
                    if !more {
                        done = true;
                        break;
                    }
                }
                other => return Err(NodeError::Internal(format!("a retention page: {other:?}"))),
            }
        }
        if !done {
            log::warn!(target: "azlin::retention", "the retention tick stopped after {PAGES_MAX} pages; the next one goes on");
        }
        RaftResponse::Purged { objects, bytes }
    } else {
        propose(RaftRequest::Retention {
            at: t,
            uploads_before,
            cold_before: t - i.flag,
            purge,
        })
        .await?
    };
    for b in &i.cancelled {
        if let Err(e) = purge_bucket_with(&mut propose, i.paged, b, t, i.limit).await {
            log::warn!(target: "azlin::retention", "purging the cancelled bucket {b}: {e} (the next tick tries again)");
        }
    }
    Ok(r)
}

/// Purges every version, upload and counter of `bucket` (a cancelled drive's after its 30 days,
/// a moved-away copy, an archived drive's live copy), refused with the reason while two maps are in
/// dispute: in pages of [`PURGE_PAGE_ROWS`] once every
/// node reads protocol 6 (K7-2), in one entry before. The versions and bytes purged.
pub async fn purge_bucket(node: &Node, bucket: &str, at: i64) -> Result<(u64, u64), NodeError> {
    // the same rule as the tick's (B3-2): the control rows are read again, and a purge waits for a
    // fresh state
    node.control.refresh_now().await;
    purge_order(bucket, &node.maps.may_delete(), control_age(node))?;
    let paged = node.raft.speaks(azlin_proto::raft::PAGED_PROTOCOL).await;
    purge_bucket_with(
        &mut |req| node.propose(req),
        paged,
        bucket,
        at,
        PURGE_PAGE_ROWS,
    )
    .await
}

/// Whether the purge of a whole bucket that somebody ordered may begin. An error says why not.
fn purge_order(
    bucket: &str,
    may: &MayDelete,
    age: azlin_proto::units::Secs,
) -> Result<(), NodeError> {
    match may {
        MayDelete::Yes => {}
        MayDelete::No(dispute) => {
            let order = format!("the purge of {bucket}");
            return Err(NodeError::Unavailable(order_refused(&order, dispute)));
        }
    }
    match purge_control_refusal(age) {
        None => Ok(()),
        Some(why) => Err(NodeError::Unavailable(format!(
            "purging {bucket}: {why}; tried again"
        ))),
    }
}

/// [`purge_bucket`] over `propose` (the node's, or a test's), in pages of `limit` rows when
/// `paged`.
pub async fn purge_bucket_with<P, F>(
    propose: &mut P,
    paged: bool,
    bucket: &str,
    at: i64,
    limit: u32,
) -> Result<(u64, u64), NodeError>
where
    P: FnMut(RaftRequest) -> F,
    F: std::future::Future<Output = Result<RaftResponse, NodeError>>,
{
    if !paged {
        let whole = RaftRequest::BucketPurge {
            bucket: bucket.to_string(),
            at,
        };
        return match propose(whole).await? {
            RaftResponse::Purged { objects, bytes } => Ok((objects, bytes)),
            other => Err(NodeError::Internal(format!("purging {bucket}: {other:?}"))),
        };
    }
    let (mut objects, mut bytes) = (0u64, 0u64);
    for _ in 0..PAGES_MAX {
        let page = RaftRequest::PurgeBucketPage {
            bucket: bucket.to_string(),
            at,
            limit,
        };
        match propose(page).await? {
            RaftResponse::PurgedPage {
                objects: o,
                bytes: b,
                more,
            } => {
                objects += o;
                bytes += b;
                if !more {
                    return Ok((objects, bytes));
                }
            }
            other => return Err(NodeError::Internal(format!("purging {bucket}: {other:?}"))),
        }
    }
    Err(NodeError::Unavailable(format!(
        "purging {bucket}: not done after {PAGES_MAX} pages ({objects} versions so far)"
    )))
}

/// A restore request older than this is not proposed (REVIEW28 B3-1). The answers kept under its
/// pages' request ids go after `REQUEST_TTL_SECS`; a page proposed after that applies again and
/// rolls the prefix back to `as_of`, taking every later write with it. A row put back to `queued`
/// by anyone who can write the table (any node token), or one whose `done` never reached Turso,
/// would do that. A day short of the TTL for the clocks of the token server and the leader.
pub const RESTORE_MAX_AGE: azlin_proto::units::Secs =
    azlin_proto::raft::REQUEST_TTL_SECS.saturating_sub(azlin_proto::units::Secs::hours(24));
const _: () = assert!(RESTORE_MAX_AGE.get() < azlin_proto::raft::REQUEST_TTL_SECS.get());

/// The text the request id of a restore request's page comes from (K2-4, K7-2): the request's
/// id and where the page starts.
pub fn restore_page_id(request: &str, after: Option<&str>) -> String {
    match after {
        None => format!("restore_requests:{request}:first"),
        Some(k) => format!("restore_requests:{request}:after:{k}"),
    }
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

/// How many rows of one round the leader tells by name that do not verify: the rest are counted and told in one event
/// ([`RestoreMemory::say_unsaid`]). A node token that fills the window with rows of its own costs the leader a check each and the
/// operator one event, not a thousand a minute that push out the events the operator needs (the buffer holds
/// [`crate::util::logging::EVENTS_MAX`]).
pub const RESTORE_TELL_MAX: usize = 20;

/// How many rounds (3 s each: about an hour) pass between two `schema_behind` events of one spell: the page closes a day after the
/// last notice, so a database that stays behind keeps it open.
pub const SCHEMA_SAY_EVERY: u32 = 1_200;

/// How many rounds in a row the page may fail to read before it is told: 100 rounds of three seconds, five minutes, so a control
/// database that restarts pages nobody (X-DELTA-OFFSITE5-2).
pub const UNREAD_QUEUE_ROUNDS: u32 = 100;

/// How often the leader's round runs: it reads the page every round.
pub const RESTORE_ROUND: Duration = Duration::from_secs(3);

/// The most request ids [`RestoreMemory`] keeps of each kind: a memory that is full forgets and tells again rather than not at all.
const TOLD_MAX: usize = 1_000;

/// What one read of the restore page came to: the rows; `Absent` when the control database's schema is behind this release (a table
/// or a column a statement names is not there: `HranaError::is_schema_gap`, the one classifier), which is no empty window: the leader
/// works no request while it lasts and says so as a paged event ([`RestoreMemory::say_behind`]); any other failure is `Failed`.
fn restore_read(
    answer: Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError>,
) -> Read<azlin_proto::hrana::Rows> {
    match answer {
        Ok(rows) => Read::Found(rows),
        Err(e) if e.is_schema_gap() => Read::Absent,
        Err(e) => Read::Failed(format!("the restore requests do not read: {e}")),
    }
}

/// Whether the `n`-th failure in a row is one to tell: the `first`, and every `every` after it.
fn say_nth(n: u32, first: u32, every: u32) -> bool {
    n >= first && (n - first).is_multiple_of(every)
}

/// What the leader's restore loop keeps between its rounds, dropped when it stops leading (a leader that takes over tells again what
/// it finds and reaches back an hour from its first look): R3 asked it to keep the floor, the pass, what it reported and what it
/// told, and no more (ARCH29 9.11.2).
#[derive(Debug, Default)]
pub struct RestoreMemory {
    /// This round began at (the loop's monotonic clock): the retry of a report is counted from it.
    now: Option<Instant>,
    /// The stint's floor: the control database's clock at this leader's first read, minus [`rl::RESTORE_REACH`], kept while the stint
    /// is unbroken. A request made since it is `Reach`.
    floor: Option<i64>,
    /// Where the pass over the older rows stands: the position of the last row the cursor page visited; none: the next cursor page
    /// starts after the head page.
    cursor: Option<rl::Position>,
    /// The replica's answer for the requests whose chain ENDED (`Whole`, `Failed`): it cannot change, so a finished request costs no
    /// replica read after its first. The latch is not cached: it comes with every page.
    ended: BTreeMap<String, RestoreRan>,
    /// Per request: the (replica, latch) a report was last written for and when, so a report is written once per transition and again
    /// only after [`rl::REPORT_RETRY`] while the latch has not caught up.
    acted: BTreeMap<String, (rl::Replica, rl::Latch, Instant)>,
    /// The requests whose `running` report this stint wrote: once per (request, stint), however often a run re-enters (X-DELTA-4RD-11).
    begun: BTreeSet<String>,
    /// The requests whose row did not verify and was told to the operator: one `restore_altered` event each (X-DELTA-NODE5-1).
    told: BTreeSet<String>,
    /// What was told of a request that verifies, per reason (X-DELTA-4RD-5).
    said: BTreeSet<(String, rl::Why)>,
    /// The requests an ended latch covers that this replica holds no answer of: ONE aggregated event for the stint (4RD-5), told again
    /// when the set grows.
    no_answers: BTreeSet<String>,
    no_answers_said: usize,
    /// Rounds since the control database was first found behind this release in this spell (a table or a column the restore statements
    /// name is not there), none while it reads: the page's event is said at the first and then every [`SCHEMA_SAY_EVERY`] rounds.
    behind: Option<u32>,
    /// How many rounds in a row the page could not be read.
    queue_failing: u32,
    /// Rows told one by one in this round, and rows that did not verify and were left unsaid because the round had its
    /// [`RESTORE_TELL_MAX`]; rows of this round that did not read as a request though SQL keeps out what it can.
    said_names: usize,
    unsaid: usize,
    unreadable: usize,
}

impl RestoreMemory {
    /// A new round, begun at `now` on the loop's monotonic clock: its tellings are counted from nothing.
    fn begin_round(&mut self, now: Instant) {
        self.now = Some(now);
        self.said_names = 0;
        self.unsaid = 0;
        self.unreadable = 0;
        if self.told.len() >= TOLD_MAX {
            self.told.clear();
        }
        if self.said.len() >= TOLD_MAX {
            self.said.clear();
        }
        if self.acted.len() >= TOLD_MAX {
            self.acted.clear();
        }
        if self.ended.len() >= TOLD_MAX {
            self.ended.clear();
        }
    }

    /// Whether `id`, a row that does not verify, is told now: the first time only, and while the round has words left. A row not told
    /// for want of them is counted and told in [`RestoreMemory::say_unsaid`]'s one event.
    fn first_telling(&mut self, id: &str) -> bool {
        if self.told.contains(id) {
            return false;
        }
        if self.said_names >= RESTORE_TELL_MAX {
            self.unsaid += 1;
            return false;
        }
        self.said_names += 1;
        self.told.insert(id.to_string());
        true
    }

    /// The rows that did not verify and were not told one by one in this round, told in one event, and the rows that did not read as a
    /// request at all (by number: such a row has no id to name).
    fn say_unsaid(&mut self) {
        let n = std::mem::take(&mut self.unsaid);
        if n > 0 {
            crate::event!(
                log::Level::Warn,
                "restore_altered",
                "restore: {n} more rows of the window do not verify and are not told one by one (at most {RESTORE_TELL_MAX} a round): a node token wrote rows of its own into restore_requests, or edited customers' requests; nothing is run for them and nothing is written, and a restore a customer asked for may not have run: look at who wrote them, rotate that node's token, and have the customers ask again"
            );
        }
        let unread = std::mem::take(&mut self.unreadable);
        if unread > 0 {
            crate::event!(
                log::Level::Warn,
                "restore_altered",
                "restore requests: {unread} rows of the window did not read as a request (a column of a type or a size the token server does not write, or a text that is no UTF-8, which no statement can tell) though the statement keeps out what it can; nothing is run for them and nothing is written: look at who wrote them and at `azctl incident list`"
            );
        }
    }

    /// The restore statements met a database whose schema is behind this release: this leader works no customer's restore. Said as a
    /// `schema_behind` event (a paged kind: the watcher opens the page) at the first round of the spell and then every
    /// [`SCHEMA_SAY_EVERY`] rounds.
    fn say_behind(&mut self) {
        let round = self.behind.map_or(0, |r| r.wrapping_add(1));
        self.behind = Some(round);
        if round.is_multiple_of(SCHEMA_SAY_EVERY) {
            crate::event!(
                log::Level::Error,
                "schema_behind",
                "the control database lacks a table or a column the restore queue reads (restore_requests, restore_outcomes): this leader works no customer's restore until `azctl schema apply` has brought the database to the schema of this release; it says so again in an hour"
            );
        }
    }

    /// The page read: the spell of failures is over.
    fn queue_read(&mut self) {
        self.queue_failing = 0;
        self.behind = None;
    }

    /// The page could not be read this round, for `why`. Said as a paged `restore_altered` event when it has failed
    /// [`UNREAD_QUEUE_ROUNDS`] rounds in a row and every [`SCHEMA_SAY_EVERY`] after.
    fn queue_unread(&mut self, why: &str) {
        log::warn!(target: "azlin::restore", "{why}; tried again on the next round");
        self.queue_failing = self.queue_failing.saturating_add(1);
        if say_nth(self.queue_failing, UNREAD_QUEUE_ROUNDS, SCHEMA_SAY_EVERY) {
            let n = self.queue_failing;
            crate::event!(
                log::Level::Error,
                "restore_altered",
                "restore requests: the restore requests could not be read for {n} rounds in a row ({why}): no customer request is run while that lasts. A control database that does not answer is the first thing to look at; so is a row a node token wrote into restore_requests that the answer cannot hold (`azctl incident list`)"
            );
        }
    }

    /// Whether a terminal `Report` of `id` is due now: when the (replica, latch) it was last written for differs, and again after
    /// [`rl::REPORT_RETRY`] while the latch has not caught up (a write that failed, a latch a node token deleted, a tick that has not run).
    fn report_due(&mut self, id: &str, replica: rl::Replica, latch: rl::Latch) -> bool {
        let now = self.now.unwrap_or_else(Instant::now);
        let retry = rl::REPORT_RETRY.to_duration();
        if let Some((r, l, at)) = self.acted.get(id) {
            if *r == replica && *l == latch && now.saturating_duration_since(*at) < retry {
                return false;
            }
        }
        self.acted.insert(id.to_string(), (replica, latch, now));
        true
    }

    /// `id` was reported by a run that ended: the next round's `Report` of it is not due until the retry.
    fn reported(&mut self, id: &str, replica: rl::Replica, latch: rl::Latch) {
        let now = self.now.unwrap_or_else(Instant::now);
        self.acted.insert(id.to_string(), (replica, latch, now));
    }

    /// A telling of a request that verifies: one event per (request, reason) per stint. The cells that leave a half-done or a false
    /// restore behind are Warn events of the paged kind (`restore_altered`: the page says so); `Unreported` is the operator's record
    /// (`restore`); `NoAnswers` is aggregated ([`RestoreMemory::say_no_answers`]).
    fn tell(&mut self, id: &str, why: rl::Why) {
        if why == rl::Why::NoAnswers {
            self.no_answers.insert(id.to_string());
            return;
        }
        if !self.said.insert((id.to_string(), why)) {
            return;
        }
        match why {
            rl::Why::Unreported => crate::event!(
                log::Level::Warn,
                "restore",
                "restore {id}: older than this leader's reach, and a leader began it and its answers are gone (a group rebuilt from an older snapshot, or a leader that stopped before its first page), or it is past the six days a request can be told from its repeat: nothing is run for it; look at the drive and have the customer ask again if the restore did not happen"
            ),
            rl::Why::EndedInPart => crate::event!(
                log::Level::Warn,
                "restore_altered",
                "restore {id}: the token server's record says it ended and this replica applied only part of it (a snapshot taken mid-restore, or a record a node key made false): nothing is run for it; the prefix may be half restored: look at the drive"
            ),
            rl::Why::HalfDone => crate::event!(
                log::Level::Warn,
                "restore_altered",
                "restore {id}: this replica applied part of it and the answers it keeps for it are about to go: nothing can finish it; the prefix is half restored: look at the drive and have the customer ask again"
            ),
            rl::Why::Contradicts => crate::event!(
                log::Level::Warn,
                "restore_altered",
                "restore {id}: this replica's answers and the token server's record disagree on how it ended (every page applied and the record says failed, or the other way round): a node key signed a false report, or a bug: look at the drive and at `azctl incident list`"
            ),
            rl::Why::NoAnswers => {}
        }
    }

    /// The requests an ended latch covers that this replica has no answer of, in ONE event, again when the set grew: a group rebuilt from
    /// an older snapshot (the latch kept it from running them again), or a record a node key made false.
    fn say_no_answers(&mut self) {
        if self.no_answers.len() > self.no_answers_said {
            self.no_answers_said = self.no_answers.len();
            let n = self.no_answers.len();
            crate::event!(
                log::Level::Warn,
                "restore",
                "restore: {n} request(s) ended according to the token server's record and this replica holds no answer of them: a group rebuilt from an older snapshot, where the record kept them from running again, or a false record a node key signed; nothing is run for them"
            );
        }
    }
}

/// What one round of the leader's restore loop is to do ([`RestoreLoop::begin`]).
pub struct RestorePlan<'a> {
    /// When the round began, on the loop's monotonic clock.
    pub now: Instant,
    /// What the loop remembers.
    pub memory: &'a mut RestoreMemory,
}

/// The leader's restore loop between its 3-second rounds: what it remembers. [`retention_loop`] calls [`RestoreLoop::begin`] every round
/// and a test does the same.
#[derive(Debug, Default)]
pub struct RestoreLoop {
    memory: RestoreMemory,
}

impl RestoreLoop {
    /// The next round, begun now ([`RestoreLoop::begin_at`]).
    pub fn begin(&mut self, leader: bool) -> Option<RestorePlan<'_>> {
        self.begin_at(leader, Instant::now())
    }

    /// The next round, begun at `now` on the loop's monotonic clock: none while this node does not lead (what a leader remembers is
    /// dropped, so one that takes over reaches back the hour only and says again what it finds); else the round. A test gives the clock.
    pub fn begin_at(&mut self, leader: bool, now: Instant) -> Option<RestorePlan<'_>> {
        if !leader {
            *self = RestoreLoop::default();
            return None;
        }
        Some(RestorePlan {
            now,
            memory: &mut self.memory,
        })
    }
}

/// One round of restore requests as the node runs it: the node's control client and group give the arguments of [`restore_pass`],
/// which decides everything.
pub async fn restore_requests(node: &Node, plan: RestorePlan<'_>) {
    let Some(client) = node.control.client() else {
        return;
    };
    let st = node.control.get();
    let buckets: Vec<String> = st.snap.buckets.iter().map(|b| b.name.clone()).collect();
    let blocks: Vec<i64> = st
        .block()
        .map(|b| b.id)
        .into_iter()
        .chain(st.snap.cluster_blocks.iter().map(|c| c.block.id))
        .collect();
    if buckets.is_empty() || blocks.is_empty() {
        return;
    }
    let t = now();
    restore_pass(
        plan,
        &blocks,
        |stmt| async move { client.query(&stmt.sql, stmt.args).await },
        || async {
            RestoreRound {
                buckets: &buckets,
                trust: &st.trust,
                overlap: st.overlap,
                // Until every node reads protocol 6 a restore waits; asked only once a request was found (the question has side
                // effects: it asks the group)
                speaks: node.raft.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await,
                t,
                page_keys: RESTORE_PAGE_KEYS,
                signer: Some((&node.cfg.seed, node.node_id)),
            }
        },
        |page, rid| node.propose_with_id(page, rid),
        |sql, values, id| async move { set_restore_status(client, sql, values, &id).await },
        |id| node.sm.read(move |db| db.restore_ran(&id, PAGES_MAX)),
    )
    .await;
}

/// Why a page did not come.
enum Stop {
    Behind,
    Failed(String),
}

/// One page of the restore window of the blocks `blocks` after `after` ([`rl::page_stmt`]: ONE statement, whose work does not grow with
/// what the table holds).
async fn read_one_page<Q, QF>(
    query: &mut Q,
    blocks: &[i64],
    after: Option<&rl::Position>,
) -> Result<rl::Page, Stop>
where
    Q: FnMut(azlin_proto::hrana::Stmt) -> QF,
    QF: std::future::Future<
        Output = Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError>,
    >,
{
    match restore_read(query(page_stmt(Some(blocks), after, PageClock::Database)).await) {
        Read::Found(rows) => rl::read_page(&rows)
            .map_err(|e| Stop::Failed(format!("a row's position does not read: {e}"))),
        Read::Absent => Err(Stop::Behind),
        Read::Failed(e) => Err(Stop::Failed(e)),
    }
}

/// One round over the leader's requests, the node's part given as arguments (a test gives a control database of its own): the first
/// round of a stint reads the database's clock and sets the floor; every round reads the HEAD page (the newest rows) and, when it was
/// full, the next page of the pass over the older ones; each request that verifies is decided by [`rl::decide`] from its age, what the
/// leader's own replica holds of it and what the token server's latch says, and the round's runs go OLDEST FIRST (X-DELTA-4RD-2).
///
/// The word of a row is read by nothing (X-AR2-A4, P-A); a request that is no signed request is told once and nothing is written for it.
#[allow(clippy::too_many_arguments)]
pub async fn restore_pass<'a, Q, QF, R, RF, P, F, S, G, A, AF>(
    plan: RestorePlan<'_>,
    blocks: &[i64],
    mut query: Q,
    round: R,
    propose: P,
    set_status: S,
    applied: A,
) where
    Q: FnMut(azlin_proto::hrana::Stmt) -> QF,
    QF: std::future::Future<
        Output = Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError>,
    >,
    R: FnOnce() -> RF,
    RF: std::future::Future<Output = RestoreRound<'a>>,
    P: FnMut(RaftRequest, [u8; 16]) -> F,
    F: std::future::Future<Output = Result<RaftResponse, NodeError>>,
    S: FnMut(&'static str, Vec<azlin_proto::hrana::Value>, String) -> G,
    G: std::future::Future<Output = ()>,
    A: FnMut(String) -> AF,
    AF: std::future::Future<Output = Read<RestoreRan>>,
{
    let RestorePlan { now, memory } = plan;
    memory.begin_round(now);
    if memory.floor.is_none() {
        match restore_read(query(db_now_stmt()).await) {
            Read::Found(rows) => match rows.first().map(|r| r.int("now")) {
                Some(Ok(n)) => memory.floor = Some(n.saturating_sub(rl::RESTORE_REACH.to_i64())),
                _ => {
                    memory.queue_unread("the control database's clock does not read");
                    return;
                }
            },
            Read::Absent => {
                memory.say_behind();
                return;
            }
            Read::Failed(e) => {
                memory.queue_unread(&e);
                return;
            }
        }
    }
    let Some(floor) = memory.floor else {
        return;
    };
    let mut entries: Vec<rl::Entry> = Vec::new();
    let head = match read_one_page(&mut query, blocks, None).await {
        Ok(page) => page,
        Err(Stop::Behind) => {
            memory.say_behind();
            return;
        }
        Err(Stop::Failed(e)) => {
            memory.queue_unread(&e);
            return;
        }
    };
    memory.queue_read();
    // a page that is not full is the window's end: the pass wraps. A full one means the window goes on: the older rows are read a
    // page a round from where the cursor stands (a pass that is not begun starts after the head page)
    if head.full() {
        let from = memory.cursor.clone().or_else(|| head.last().cloned());
        entries.extend(head.entries);
        match read_one_page(&mut query, blocks, from.as_ref()).await {
            Ok(page) => {
                memory.cursor = if page.full() {
                    page.last().cloned()
                } else {
                    None
                };
                entries.extend(page.entries);
            }
            Err(Stop::Behind) => {
                memory.say_behind();
                return;
            }
            Err(Stop::Failed(e)) => memory.queue_unread(&e),
        }
    } else {
        memory.cursor = None;
        entries.extend(head.entries);
    }
    let round = round().await;
    restore_rows(
        &entries, floor, &round, memory, propose, set_status, applied,
    )
    .await;
}

/// What a round of restore requests needs besides the rows: this block's buckets, the trust that checks a row's signature, whether every
/// node of the group reads protocol 6, the time, and the node's key and id that sign its reports.
pub struct RestoreRound<'a> {
    pub buckets: &'a [String],
    pub trust: &'a azlin_proto::master::Trust,
    pub overlap: i64,
    pub speaks: bool,
    pub t: i64,
    /// Keys per page ([`RESTORE_PAGE_KEYS`]).
    pub page_keys: u32,
    /// The node's identity seed and id: a report is signed with them; none, no report is written (a test of the decisions alone).
    pub signer: Option<(&'a azlin_proto::keys::Seed, u64)>,
}

/// The furthest VERIFIED latch of `request` among the rows its page entry carries: a terminal row the leader's `Trust` accepts for this
/// request's digest, else a `running` one, else none. A row that does not verify is none (a node token can write this table too).
fn latch_of(outcomes: &[rl::Outcome], request: &Request, round: &RestoreRound<'_>) -> rl::Latch {
    let digest = rl::request_digest(request);
    let mut latch = rl::Latch::None;
    for o in outcomes.iter().filter(|o| o.request_id == request.id) {
        if round
            .trust
            .check_row(
                &rl::outcome_msg(o, &digest),
                o.sig.as_deref(),
                round.t,
                round.overlap,
            )
            .is_err()
        {
            continue;
        }
        match o.status.latch() {
            rl::Latch::Done => return rl::Latch::Done,
            rl::Latch::Failed if latch != rl::Latch::Done => latch = rl::Latch::Failed,
            rl::Latch::Running if latch == rl::Latch::None => latch = rl::Latch::Running,
            _ => {}
        }
    }
    latch
}

/// The first `rs::ERROR_MAX` bytes of `error`, cut at a character: what the report signs is what the poll can show.
fn cut_error(error: String) -> String {
    if error.len() <= rs::ERROR_MAX {
        return error;
    }
    error
        .char_indices()
        .take_while(|(i, c)| i + c.len_utf8() <= rs::ERROR_MAX)
        .map(|(_, c)| c)
        .collect()
}

/// Signs and writes a report of `request`: the four report columns, the node and its signature in one UPDATE of its own row. A
/// terminal one ends the request in the token server's eyes once its tick has latched it; a `running` one is informational and is
/// written only over a row that still says `queued`.
async fn write_report<S, G>(
    round: &RestoreRound<'_>,
    set_status: &mut S,
    request: &Request,
    status: ReportStatus,
    objects: Option<i64>,
    error: Option<String>,
) where
    S: FnMut(&'static str, Vec<azlin_proto::hrana::Value>, String) -> G,
    G: std::future::Future<Output = ()>,
{
    let Some((seed, node_id)) = round.signer else {
        return;
    };
    let done_at = status
        .terminal()
        .then_some(azlin_proto::units::UnixSecs::<azlin_proto::units::NodeClock>::new(round.t));
    let report = RestoreReport {
        node_id,
        request_id: request.id.clone(),
        digest: rl::request_digest(request),
        status,
        done_at,
        objects,
        error: error.map(cut_error),
    };
    let sig = azlin_proto::nodesig::NodeSigned::sign(report.clone(), seed)
        .sig()
        .to_string();
    let node = i64::try_from(node_id).unwrap_or(-1);
    let id = request.id.clone();
    if status.terminal() {
        let values = azlin_proto::args![
            status.as_str(),
            done_at.map(azlin_proto::units::UnixSecs::get),
            objects,
            report.error,
            node,
            sig,
            id.clone()
        ];
        set_status(REPORT_SQL, values, id).await;
    } else {
        set_status(
            RUNNING_REPORT_SQL,
            azlin_proto::args![node, sig, id.clone()],
            id,
        )
        .await;
    }
}

/// The leader's loop over the requests of its page (`restore_pass` reads them and runs this): each row that is no signed request of the
/// token server is told once and nothing is written for it; a signed request of this block is decided by [`rl::decide`] from its age, what
/// `applied`, the leader's own replica, says of it and what the verified latch says, never by the word its row carries (X-AR2-A4): one the
/// replica did not apply wholly is proposed in pages, each under the request id of the request and the page's start, in the order of the
/// requests (oldest first); one it applied is told to the token server by a signed report; its status is written once it ended, never
/// when a proposal failed (the request is proposed again under the same ids). A replica that cannot be read is no answer: the request waits
/// for the next round.
pub async fn restore_rows<P, F, S, G, A, AF>(
    entries: &[rl::Entry],
    floor: i64,
    round: &RestoreRound<'_>,
    memory: &mut RestoreMemory,
    mut propose: P,
    mut set_status: S,
    mut applied: A,
) where
    P: FnMut(RaftRequest, [u8; 16]) -> F,
    F: std::future::Future<Output = Result<RaftResponse, NodeError>>,
    S: FnMut(&'static str, Vec<azlin_proto::hrana::Value>, String) -> G,
    G: std::future::Future<Output = ()>,
    A: FnMut(String) -> AF,
    AF: std::future::Future<Output = Read<RestoreRan>>,
{
    let t = round.t;
    let mut seen = BTreeSet::new();
    let mut runs: Vec<(i64, Request, rl::Latch)> = Vec::new();
    for entry in entries {
        if !entry.mine {
            continue;
        }
        // The row as a request, read STRICTLY (X-DELTA-OFFSITE5-1): a column that is not of the type and the size the token server
        // writes makes it no request: counted and told by its number, never named by an id that is no id
        let Some(request) = &entry.request else {
            memory.unreadable += 1;
            continue;
        };
        if !round.buckets.contains(&request.bucket) || !seen.insert(request.id.clone()) {
            continue;
        }
        // Only a request the token server signed counts. Otherwise a Turso writer could tombstone any prefix of any bucket of this block.
        if let Err(why) =
            round
                .trust
                .check_row(&request.msg(), entry.sig.as_deref(), t, round.overlap)
        {
            if memory.first_telling(&request.id) {
                crate::event!(
                    log::Level::Warn,
                    "restore_altered",
                    "restore {}: its row says {:?} and does not verify ({why}): a column the token server signed, or the signature, was edited after the request was queued, another writer made the row, or the generation that signed it has retired; nothing is run for it and nothing is written, and a restore a customer asked for may not have run: look at who wrote it, and have the customer ask again",
                    request.id,
                    entry.word
                );
            }
            continue;
        }
        let Some(age_secs) = entry.age else {
            memory.unreadable += 1;
            continue;
        };
        let age = if age_secs > RESTORE_MAX_AGE {
            rl::Age::Past
        } else if request.requested_at.get() >= floor {
            rl::Age::Reach
        } else {
            rl::Age::Within
        };
        let latch = latch_of(&entry.outcomes, request, round);
        // what this replica holds of it: the answers kept under its pages' request ids, never the word of the row (X-AR2-A4). A read
        // that failed is not "never applied": the request waits for the next round, and nothing is proposed or written for it
        let ran = match memory.ended.get(&request.id) {
            Some(ran) => ran.clone(),
            None => match applied(request.id.clone()).await {
                Read::Found(ran) => {
                    if matches!(ran, RestoreRan::Whole { .. } | RestoreRan::Failed { .. }) {
                        memory.ended.insert(request.id.clone(), ran.clone());
                    }
                    ran
                }
                Read::Absent => RestoreRan::Not,
                Read::Failed(e) => {
                    log::warn!(target: "azlin::restore", "restore {}: this replica's answers do not read ({e}); tried again on the next round", request.id);
                    continue;
                }
            },
        };
        let replica = rl::Replica::of(&ran);
        match rl::decide(age, replica, latch) {
            rl::Action::Leave => {}
            rl::Action::Run => runs.push((request.requested_at.get(), request.clone(), latch)),
            rl::Action::Tell(why) => memory.tell(&request.id, why),
            rl::Action::Report(end) => {
                if !memory.report_due(&request.id, replica, latch) {
                    continue;
                }
                let (status, objects, error) = match (&ran, end) {
                    (RestoreRan::Whole { objects }, rl::Ends::Done) => (
                        ReportStatus::Done,
                        Some(i64::try_from(*objects).unwrap_or(i64::MAX)),
                        None,
                    ),
                    (RestoreRan::Failed { why }, rl::Ends::Failed) => {
                        (ReportStatus::Failed, None, Some(why.clone()))
                    }
                    _ => continue,
                };
                write_report(round, &mut set_status, request, status, objects, error).await;
                log::warn!(target: "azlin::restore", "restore {}: this replica applied it ({}): its report is written", request.id, status.as_str());
            }
        }
    }
    // the round's runs, OLDEST FIRST: the page is newest first (the cursor walks down from the newest), and two restores of one prefix
    // run in the order the customer asked them or the last request is undone by the first (X-DELTA-4RD-2). The residual: a request the
    // cursor finds late runs after a newer one the head page found first
    runs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
    for (_, request, seen_latch) in runs {
        let id = &request.id;
        // one restore request applies once only while the node still holds the answers of its pages (K2-4): its request id is the
        // request's own, whichever leader proposes it and however often
        if !round.speaks {
            log::info!(target: "azlin::restore", "restore {id}: waits until every node of the group runs a release that reads protocol {}", azlin_proto::raft::PROPOSED_PROTOCOL);
            continue;
        }
        // a `running` report, once per (request, stint): an interrupted run re-enters every round and must not write it every time
        if memory.begun.insert(id.clone()) {
            write_report(
                round,
                &mut set_status,
                &request,
                ReportStatus::Running,
                None,
                None,
            )
            .await;
        }
        // in pages of keys (K7-2), each under the request id of the request and the page's start, which every leader derives alike: a
        // page proposed again gets its first answer, with the same next page
        let mut restored = 0u64;
        let mut after: Option<String> = None;
        let mut outcome: Option<Result<u64, String>> = None;
        for _ in 0..PAGES_MAX {
            let page = RaftRequest::RestorePage {
                bucket: request.bucket.clone(),
                prefix: request.prefix.clone(),
                as_of: request.as_of,
                at: t,
                after: after.clone(),
                limit: round.page_keys,
            };
            let rid = azlin_proto::raft::request_id_of(&restore_page_id(id, after.as_deref()));
            match propose(page, rid).await {
                Ok(RaftResponse::RestoredPage { objects, next }) => {
                    restored += objects;
                    match next {
                        Some(k) => after = Some(k),
                        None => {
                            outcome = Some(Ok(restored));
                            break;
                        }
                    }
                }
                Ok(other) => {
                    outcome = Some(Err(format!("{other:?}")));
                    break;
                }
                // it may still apply: the request stays as it is, and its pages proposed again get their answers
                Err(e) => {
                    log::warn!(target: "azlin::restore", "restore {id}: {e} (proposed again under its request ids)");
                    break;
                }
            }
        }
        let Some(outcome) = outcome else {
            continue;
        };
        let (status, objects, error, replica) = match outcome {
            Ok(objects) => (
                ReportStatus::Done,
                Some(i64::try_from(objects).unwrap_or(i64::MAX)),
                None,
                rl::Replica::Whole,
            ),
            Err(why) => (ReportStatus::Failed, None, Some(why), rl::Replica::Failed),
        };
        write_report(round, &mut set_status, &request, status, objects, error).await;
        memory.reported(id, replica, seen_latch);
        log::warn!(target: "azlin::restore", "restore {id}: {} {}", status.as_str(), objects.map(|o| format!("{o} objects")).unwrap_or_default());
    }
    // the rows that did not verify and had no word left this round, in one event; and the ended requests this replica has no answer of
    memory.say_unsaid();
    memory.say_no_answers();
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
    let restore_every = RESTORE_ROUND;
    let mut last_retention = Instant::now();
    // which round the next sweep of restore requests is on and what the leader has told: the
    // first round sweeps (a leader that has just taken over looks at once, REVIEW28 X-AR2-A4)
    let mut restores = RestoreLoop::default();
    loop {
        tokio::time::sleep(restore_every).await;
        if let Some(plan) = restores.begin(node.raft.is_leader().await) {
            restore_requests(&node, plan).await;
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
    let page = node
        .sm
        .read(move |db| db.cold_pending(slot, after, 256))
        .await;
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
    /// The disk's own verdict (SMART RETURN STATUS). True when it gave none; false when init's
    /// reading of it did not read (K5: no word is no clean bill of health).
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
    smart_of(super::health::HealthFiles::detect().read(dir))
}

/// The hourly row's SMART values from init's reading. No reading yet says nothing against the
/// disk; a reading that does not read is reported apart from it: not healthy, with no counters,
/// the reason in the log (K5, TESTREVIEW27 health_tests.rs:138: it was reported as a healthy
/// disk nobody could read).
pub(crate) fn smart_of(read: Read<azlin_proto::disklife::health::DiskHealth>) -> Smart {
    match read {
        Read::Found(h) => super::health::to_smart(Some(&h)),
        Read::Absent => super::health::to_smart(None),
        Read::Failed(e) => {
            log::warn!(target: "azlin::disk_health", "{e}");
            Smart {
                healthy: false,
                ..Smart::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REVIEW28 B5-5: HeadBucket signed the drive's usage from the answering node's own meta.db with
    /// a fresh timestamp even when that node was behind, and the token server takes the statement
    /// for a downgrade. It signs only when the node is within the slack of what its leader
    /// applied (asked of the leader: `/health`'s own check compares with the node's OWN last log
    /// entry and sees no lag). The rule of the comparison, at its edges. (The proof's wiring in
    /// HeadBucket needs a node: `head_bucket` passes the answer of `caught_up_with_leader` to
    /// `current.then_some(proof)`, and no test runs a handler.)
    #[test]
    fn b5_5_a_node_is_current_within_the_slack_of_its_leader_and_not_one_entry_past_it() {
        assert!(within_slack(1_000, 1_000), "level with the leader");
        assert!(within_slack(1_000, 2_000), "ahead of the ping's answer");
        assert!(within_slack(1_064, 1_000), "exactly the slack behind");
        assert!(!within_slack(1_065, 1_000), "one entry past it");
        assert!(!within_slack(u64::MAX, 0), "a node that applied nothing");
        assert!(
            within_slack(5, 0),
            "a young log is within the slack of a small one"
        );
    }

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

    /// K8-6: a bucket's retention days came from the operator unchecked, and `days * 86_400`
    /// of an absurd setting wrapped: the cutoff landed in the future and the next tick purged
    /// every deleted version of the bucket. The window is held to 14..=3650 days now.
    #[test]
    fn k8_6_an_absurd_retention_setting_never_purges_a_version_inside_its_window() {
        let t = 2_000_000_000;
        let cut = retention_cutoffs(
            t,
            &[
                ("huge".into(), purge_window(i64::MAX)),
                ("neg".into(), purge_window(i64::MIN)),
                ("ok".into(), purge_window(30)),
            ],
            None,
            &[],
            false,
        )
        .unwrap()
        .purge;
        assert_eq!(cut[0], ("huge".into(), t - RETENTION_DAYS_MAX * 86_400));
        assert!(
            cut[0].1 < t,
            "K8-6: a cutoff in the future purges everything"
        );
        assert_eq!(cut[1], ("neg".into(), t - RETENTION_DAYS_MIN * 86_400));
        assert_eq!(cut[2], ("ok".into(), t - 30 * 86_400));
        // a dev build's short window stays the dev build's
        let dev = retention_cutoffs(t, &[("b".into(), purge_window(30))], Some(60), &[], false)
            .unwrap()
            .purge;
        assert_eq!(dev[0].1, t - 60);
    }

    /// P1-7: the arm of `purge_window` that no setting reaches (the clamp sits inside the range of
    /// `Days`) read a count of days that is no `Days` as a span of 0 s: a cutoff of `now`, and the
    /// tick took every deleted version of the bucket. The property, which planning/architecture.md
    /// §2.16 keeps ("nothing purges early") and §5.8 states (deleted objects stay recoverable for
    /// the retention): a retention window that cannot be computed purges nothing. The arm is
    /// reached through `window_of`, the step the clamp keeps `None` out of; and every setting
    /// still makes a window inside the clamp, so no bucket stops purging because of this.
    #[test]
    fn p1_7_a_window_that_cannot_be_computed_is_none_and_never_a_span_of_zero() {
        use azlin_proto::units::{Days, Secs};
        assert_eq!(window_of(None), None, "a span of 0 s is a cutoff of now");
        assert_eq!(window_of(Some(Days::new(14))), Some(Secs::new(14 * 86_400)));
        let (lo, hi) = (RETENTION_DAYS_MIN * 86_400, RETENTION_DAYS_MAX * 86_400);
        for days in [
            i64::MIN,
            -1,
            0,
            RETENTION_DAYS_MIN - 1,
            RETENTION_DAYS_MIN,
            30,
            RETENTION_DAYS_MAX,
            RETENTION_DAYS_MAX + 1,
            i64::from(Days::MAX.get()),
            i64::from(Days::MAX.get()) + 1,
            i64::MAX,
        ] {
            let window = purge_window(days)
                .unwrap_or_else(|| {
                    panic!("a setting of {days} days makes no window: its bucket would never purge")
                })
                .to_i64();
            assert!((lo..=hi).contains(&window), "{days} days: {window} s");
        }
    }

    /// P1-7 through `retention_cutoffs`, which the tick calls: a bucket with no window gets NO
    /// cutoff and is named, and the buckets with a window keep theirs (a window that cannot be
    /// computed purges nothing, planning/architecture.md §2.16). The old tick gave it `t - 0`, a
    /// cutoff of now.
    #[test]
    fn p1_7_a_bucket_with_no_window_gets_no_cutoff_and_the_others_keep_theirs() {
        use azlin_proto::units::Days;
        let t = 2_000_000_000;
        let days = |n: u32| Some(Days::new(n).secs());
        let buckets = [
            ("short".to_string(), days(14)),
            ("lost".to_string(), None),
            ("long".to_string(), days(3650)),
        ];
        let cut = retention_cutoffs(t, &buckets, None, &[], false).unwrap();
        assert_eq!(
            cut.purge,
            [
                ("short".to_string(), t - 14 * 86_400),
                ("long".to_string(), t - 3650 * 86_400)
            ],
            "the buckets with a window keep their cutoffs: {cut:?}"
        );
        assert_eq!(cut.no_window, ["lost"]);
        assert!(
            cut.purge.iter().all(|(_, before)| *before < t),
            "a cutoff of now takes every deleted version: {cut:?}"
        );
        // a dev build's window is its own choice: it stands for a bucket with none too
        let dev = retention_cutoffs(t, &buckets, Some(60), &[], false).unwrap();
        assert_eq!(dev.purge.len(), 3);
        assert!(dev.purge.iter().all(|(_, before)| *before == t - 60));
        assert!(dev.no_window.is_empty());
        // a leader whose clock sync fails still purges nothing at all
        assert_eq!(retention_cutoffs(t, &buckets, None, &[], true), None);
    }

    /// A file has 3 of its 30 days left when a dispute of 7 days begins. RED when its days run on meanwhile: it is then gone
    /// at the moment the dispute is settled. RED too when a second is left out twice because two disputes overlap, or
    /// when the order of the list decides.
    #[test]
    fn the_time_of_the_trash_stands_still_during_a_dispute() {
        const DAY: i64 = 86_400;
        let window = 30 * DAY;
        let begins = 500 * DAY;
        let deleted = begins - 27 * DAY;
        let ends = begins + 7 * DAY;
        let pause = |from, until| Pause { from, until };
        let one = [pause(begins, ends)];
        let kept = |t: i64, pauses: &[Pause]| deleted > active_time_ago(t, window, pauses);
        assert!(kept(ends, &one));
        assert!(kept(ends + 3 * DAY - 1, &one));
        assert!(!kept(ends + 3 * DAY, &one));
        assert!(!kept(ends, &[]), "setup: without the pause it is gone");
        // a dispute that was over before the file was deleted gives it no days
        assert!(!kept(
            begins + 3 * DAY,
            &[pause(deleted - 9 * DAY, deleted - DAY)]
        ));
        // the same 7 days in two parts that overlap, in both orders
        let mut parts = [
            pause(begins, begins + 5 * DAY),
            pause(begins + 2 * DAY, ends),
        ];
        for _ in 0..2 {
            assert!(kept(ends + 3 * DAY - 1, &parts));
            assert!(!kept(ends + 3 * DAY, &parts));
            parts.reverse();
        }
        // the tick goes by it, for every bucket with a window
        let buckets = [("b".to_string(), purge_window(30))];
        let cut = retention_cutoffs(ends, &buckets, None, &one, false).unwrap();
        assert_eq!(cut.purge, [("b".to_string(), ends - 37 * DAY)]);
    }

    /// RED when the tick or the purge of a whole bucket, also the one an operator orders, goes on during a dispute, or when it
    /// does not say why it waits.
    #[tokio::test]
    async fn nothing_is_purged_during_a_dispute_and_the_reason_is_said() {
        let t = 500 * 86_400;
        let mut inputs = RetentionInputs {
            t,
            control_age: azlin_proto::units::Secs::ZERO,
            trash: Trash {
                may_delete: MayDelete::No(super::super::store::shard::a_dispute()),
                pauses: vec![Pause {
                    from: t - 10 * 86_400,
                    until: t - 86_400,
                }],
            },
            flag: DELETE_FLAG_SECS.to_i64(),
            buckets: vec![("b".into(), purge_window(30))],
            cancelled: vec!["gone".into()],
            dev_window: None,
            init_status: None,
            paged: false,
            limit: 2,
        };
        let asked = std::cell::RefCell::new(Vec::new());
        let propose = |req: RaftRequest| {
            asked.borrow_mut().push(req);
            std::future::ready(Ok(RaftResponse::Purged {
                objects: 0,
                bytes: 0,
            }))
        };
        retention_run(&inputs, propose).await.unwrap();
        assert!(asked.borrow().is_empty());
        let fresh = azlin_proto::units::Secs::ZERO;
        let why = purge_order("gone", &inputs.trash.may_delete, fresh).unwrap_err();
        let why = why.to_string();
        for part in [
            "the purge of gone is refused",
            "2 signed maps have the number 2",
            "azctl map settle",
            "give it again afterwards",
        ] {
            assert!(why.contains(part), "{part}: {why}");
        }
        assert!(purge_order("gone", &MayDelete::Yes, fresh).is_ok());
        // the same tick once it is settled: the 9 days of the dispute do not count for an upload that was begun either
        inputs.trash.may_delete = MayDelete::Yes;
        retention_run(&inputs, propose).await.unwrap();
        let first = asked.borrow().first().cloned();
        let Some(RaftRequest::Retention { uploads_before, .. }) = first else {
            panic!("{first:?}");
        };
        let expiry = UPLOAD_EXPIRY_SECS.to_i64();
        assert_eq!(uploads_before, t - expiry - 9 * 86_400);
    }

    /// P1-7 through the leader's own loop (`retention_run`, what `retention_tick` runs) over a
    /// meta.db, in pages and whole: a bucket with no window keeps every deleted version, the old
    /// and the late, while the tick still purges the version past the window of the bucket that
    /// has one, and says so in ONE event (not one per page). Given a window, the same rows are
    /// purged: the missing window is the only difference. The property is the one of
    /// planning/architecture.md §2.16: a retention window that cannot be computed purges nothing.
    /// The old tick read the missing window as a span of 0 s, proposed a cutoff of now for the
    /// bucket and purged all of it.
    #[tokio::test]
    async fn p1_7_a_retention_tick_keeps_every_deleted_version_of_a_bucket_with_no_window_and_says_so_once(
    ) {
        use crate::s3d::meta::db::MetaDb;
        use azlin_proto::raft::{ObjectMeta, QuotaCheck, StoredBytes};
        use std::cell::{Cell, RefCell};
        const DAY: i64 = 86_400;
        let t = 500 * DAY;
        for paged in [true, false] {
            let db = RefCell::new(MetaDb::open_memory().unwrap());
            let index = Cell::new(0u64);
            let apply = |req: RaftRequest| {
                index.set(index.get() + 1);
                let mut db = db.borrow_mut();
                let tx = db.conn.transaction().unwrap();
                let r = MetaDb::apply(&tx, index.get(), &req).unwrap();
                tx.commit().unwrap();
                r
            };
            // "kept" has no window: a version deleted 400 days ago and one deleted 40 days ago.
            // "b" keeps 30 days: one deleted 40 days ago (past its window), one 10 days ago.
            for (bucket, key, ago) in [
                ("kept", "old", 400),
                ("kept", "mid", 40),
                ("b", "old", 40),
                ("b", "young", 10),
            ] {
                apply(RaftRequest::Put {
                    bucket: bucket.into(),
                    key: key.into(),
                    meta: ObjectMeta {
                        size: azlin_proto::units::ByteSize::new(10),
                        etag: "e".into(),
                        created_at: 1,
                        ..Default::default()
                    },
                    if_match: None,
                    if_none_match_any: false,
                    quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
                });
                apply(RaftRequest::Delete {
                    bucket: bucket.into(),
                    key: key.into(),
                    at: t - ago * DAY,
                    if_match: None,
                });
            }
            let rows = |bucket: &str| -> i64 {
                db.borrow()
                    .conn
                    .query_row(
                        "select count(*) from objects where bucket=?1",
                        [bucket],
                        |r| r.get(0),
                    )
                    .unwrap()
            };
            let mut inputs = RetentionInputs {
                t,
                control_age: azlin_proto::units::Secs::ZERO,
                trash: Trash::always(),
                flag: DELETE_FLAG_SECS.to_i64(),
                buckets: vec![("b".into(), purge_window(30)), ("kept".into(), None)],
                cancelled: vec![],
                dev_window: None,
                init_status: None,
                paged,
                limit: 2,
            };
            crate::util::logging::tap();
            let r = retention_run(&inputs, |req| std::future::ready(Ok(apply(req))))
                .await
                .unwrap();
            let said: Vec<_> = crate::util::logging::tapped()
                .into_iter()
                .filter(|e| e.kind == "retention")
                .collect();
            assert_eq!(
                r,
                RaftResponse::Purged {
                    objects: 1,
                    bytes: 10
                },
                "paged={paged}: only the old version of the bucket with a window goes"
            );
            assert_eq!(
                rows("kept"),
                2,
                "paged={paged}: a bucket with no window keeps every deleted version"
            );
            assert_eq!(rows("b"), 1, "paged={paged}: the other bucket still purges");
            assert_eq!(
                said.len(),
                1,
                "paged={paged}: one event for the tick, not one per page: {said:?}"
            );
            assert_eq!(said[0].level, log::Level::Warn);
            for words in [
                "(kept)",
                "1 bucket(s)",
                "cannot be computed",
                "purges nothing",
            ] {
                assert!(
                    said[0].message.contains(words),
                    "{words}: {}",
                    said[0].message
                );
            }
            // the same rows with a window are purged, and there is nothing to say
            inputs.buckets[1].1 = purge_window(30);
            crate::util::logging::tap();
            let r = retention_run(&inputs, |req| std::future::ready(Ok(apply(req))))
                .await
                .unwrap();
            let said = crate::util::logging::tapped();
            assert_eq!(
                r,
                RaftResponse::Purged {
                    objects: 2,
                    bytes: 20
                },
                "paged={paged}: with a window both versions are past it"
            );
            assert_eq!(rows("kept"), 0, "paged={paged}");
            assert!(said.iter().all(|e| e.kind != "retention"), "{said:?}");
        }
    }

    /// P1-7: the event names a few buckets with no window and counts the rest (a line of ten
    /// thousand names helps nobody), and it is still ONE event for the tick.
    #[tokio::test]
    async fn p1_7_the_event_names_a_few_buckets_with_no_window_and_counts_the_rest() {
        let inputs = RetentionInputs {
            t: 500 * 86_400,
            control_age: azlin_proto::units::Secs::ZERO,
            trash: Trash::always(),
            flag: DELETE_FLAG_SECS.to_i64(),
            buckets: (0..NO_WINDOW_NAMED + 2)
                .map(|n| (format!("lost{n}"), None))
                .collect(),
            cancelled: vec![],
            dev_window: None,
            init_status: None,
            paged: false,
            limit: 2,
        };
        crate::util::logging::tap();
        retention_run(&inputs, |_| {
            std::future::ready(Ok(RaftResponse::Purged {
                objects: 0,
                bytes: 0,
            }))
        })
        .await
        .unwrap();
        let said: Vec<_> = crate::util::logging::tapped()
            .into_iter()
            .filter(|e| e.kind == "retention")
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        let named = (0..NO_WINDOW_NAMED)
            .map(|n| format!("lost{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        let m = &said[0].message;
        assert!(
            m.contains(&format!("{} bucket(s)", NO_WINDOW_NAMED + 2)),
            "{m}"
        );
        assert!(m.contains(&format!("({named} and 2 more)")), "{m}");
        assert!(!m.contains(&format!("lost{NO_WINDOW_NAMED}")), "{m}");
    }

    /// The tick's cutoff is the leader's clock less the window: a leader whose clock runs ahead
    /// (its sync fails) purged deleted versions still inside their window. TESTREVIEW27 (report
    /// 5, P3): the leader's own loop (`retention_run`, what `retention_tick` runs) over a meta.db,
    /// its clock sync read from init's status document as the node reads it. While the sync
    /// fails it proposes nothing and purges nothing; once it works the tick goes in pages,
    /// purges only the version past its window, and purges the cancelled bucket in pages too.
    #[tokio::test]
    async fn a_retention_tick_from_a_leader_clock_ahead_purges_nothing_inside_the_window() {
        use crate::s3d::meta::db::MetaDb;
        use azlin_proto::admin_doc::{NetStatus, TimeStatus};
        use azlin_proto::raft::{ObjectMeta, QuotaCheck, StoredBytes};
        use std::cell::{Cell, RefCell};
        const DAY: i64 = 86_400;
        let t = 100 * DAY;
        let db = RefCell::new(MetaDb::open_memory().unwrap());
        let index = Cell::new(0u64);
        let apply = |req: RaftRequest| {
            index.set(index.get() + 1);
            let mut db = db.borrow_mut();
            let tx = db.conn.transaction().unwrap();
            let r = MetaDb::apply(&tx, index.get(), &req).unwrap();
            tx.commit().unwrap();
            r
        };
        let put = |bucket: &str, key: &str| RaftRequest::Put {
            bucket: bucket.into(),
            key: key.into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(10),
                etag: "e".into(),
                created_at: 1,
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        };
        let delete = |bucket: &str, key: &str, at: i64| RaftRequest::Delete {
            bucket: bucket.into(),
            key: key.into(),
            at,
            if_match: None,
        };
        // b keeps 30 days: "old" was deleted 40 days ago, "young" 10 days ago
        apply(put("b", "old"));
        apply(delete("b", "old", t - 40 * DAY));
        apply(put("b", "young"));
        apply(delete("b", "young", t - 10 * DAY));
        // a cancelled drive's bucket of three versions
        for k in ["x", "y", "z"] {
            apply(put("gone", k));
        }
        let rows = |bucket: &str| -> i64 {
            db.borrow()
                .conn
                .query_row(
                    "select count(*) from objects where bucket=?1",
                    [bucket],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let mut inputs = RetentionInputs {
            t,
            control_age: azlin_proto::units::Secs::ZERO,
            trash: Trash::always(),
            flag: DELETE_FLAG_SECS.to_i64(),
            buckets: vec![
                ("b".into(), purge_window(30)),
                ("gone".into(), purge_window(30)),
            ],
            cancelled: vec!["gone".into()],
            dev_window: None,
            init_status: Some(NetStatus {
                time: TimeStatus {
                    sync_failed_since: Some(t - 60),
                },
                ..Default::default()
            }),
            paged: true,
            limit: 2,
        };
        let proposed = Cell::new(0u32);
        let propose = |req: RaftRequest| {
            proposed.set(proposed.get() + 1);
            std::future::ready(Ok(apply(req)))
        };
        let r = retention_run(&inputs, propose).await.unwrap();
        assert_eq!(
            proposed.get(),
            0,
            "a leader whose clock sync fails proposed {r:?}"
        );
        assert_eq!(rows("b"), 2, "nothing purged");
        assert_eq!(rows("gone"), 3);
        // the sync works again
        inputs.init_status = Some(NetStatus::default());
        let propose = |req: RaftRequest| {
            proposed.set(proposed.get() + 1);
            std::future::ready(Ok(apply(req)))
        };
        let r = retention_run(&inputs, propose).await.unwrap();
        assert_eq!(
            r,
            RaftResponse::Purged {
                objects: 1,
                bytes: 10
            },
            "only the old version"
        );
        assert_eq!(rows("b"), 1, "the version inside its window stays");
        assert_eq!(rows("gone"), 0, "the cancelled bucket is purged");
        assert!(proposed.get() >= 3, "pages of 2 rows: {}", proposed.get());
    }

    /// K2-4, K7-2: every leader derives the same request id for a restore request's page, from
    /// the request and where the page starts; the pages of one request, and two requests, differ.
    #[test]
    fn k2_4_a_restore_page_s_request_id_is_the_same_for_every_leader() {
        let first = restore_page_id("r1", None);
        assert_eq!(first, restore_page_id("r1", None));
        assert_ne!(first, restore_page_id("r1", Some("a")));
        assert_ne!(first, restore_page_id("r2", None));
        assert_ne!(
            restore_page_id("r1", Some("first")),
            first,
            "a key named like the first page's mark"
        );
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

    /// The constants B3-1 rests on: a request is refused a day before the node forgets its
    /// answers, so the gate and the forgetting do not meet at the same second.
    #[test]
    fn b3_1_the_restore_age_gate_closes_a_day_before_the_answers_are_forgotten() {
        assert_eq!(
            RESTORE_MAX_AGE.get() + 86_400,
            azlin_proto::raft::REQUEST_TTL_SECS.get()
        );
    }

    /// REVIEW28 B3-2: `retention_tick` acted on whatever snapshot the last good poll installed;
    /// a purge of a cancelled drive cannot be taken back, so a tick on a control state older than
    /// [`PURGE_CONTROL_MAX_AGE`] purges nothing and says so (a ban lifted since the last poll
    /// must count). Fresh again, the same inputs purge.
    #[tokio::test]
    async fn b3_2_a_retention_tick_on_a_control_state_a_day_old_purges_nothing() {
        use crate::s3d::meta::db::MetaDb;
        use azlin_proto::raft::{ObjectMeta, QuotaCheck, StoredBytes};
        use azlin_proto::units::Secs;
        use std::cell::{Cell, RefCell};
        let t = 100 * 86_400;
        let db = RefCell::new(MetaDb::open_memory().unwrap());
        let index = Cell::new(0u64);
        let apply = |req: RaftRequest| {
            index.set(index.get() + 1);
            let mut db = db.borrow_mut();
            let tx = db.conn.transaction().unwrap();
            let r = MetaDb::apply(&tx, index.get(), &req).unwrap();
            tx.commit().unwrap();
            r
        };
        for k in ["x", "y", "z"] {
            apply(RaftRequest::Put {
                bucket: "gone".into(),
                key: k.into(),
                meta: ObjectMeta {
                    size: azlin_proto::units::ByteSize::new(10),
                    etag: "e".into(),
                    created_at: 1,
                    ..Default::default()
                },
                if_match: None,
                if_none_match_any: false,
                quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
            });
        }
        let rows = || -> i64 {
            db.borrow()
                .conn
                .query_row(
                    "select count(*) from objects where bucket='gone'",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let mut inputs = RetentionInputs {
            t,
            control_age: Secs::new(86_400),
            trash: Trash::always(),
            flag: DELETE_FLAG_SECS.to_i64(),
            buckets: vec![("gone".into(), purge_window(30))],
            cancelled: vec!["gone".into()],
            dev_window: None,
            init_status: None,
            paged: true,
            limit: 2,
        };
        let proposed = Cell::new(0u32);
        let r = retention_run(&inputs, |req| {
            proposed.set(proposed.get() + 1);
            std::future::ready(Ok(apply(req)))
        })
        .await
        .unwrap();
        assert_eq!(
            r,
            RaftResponse::Purged {
                objects: 0,
                bytes: 0
            }
        );
        assert_eq!(proposed.get(), 0, "a stale control state proposed a purge");
        assert_eq!(rows(), 3, "nothing purged");
        // fresh: the same inputs purge the cancelled bucket
        inputs.control_age = Secs::ZERO;
        retention_run(&inputs, |req| {
            proposed.set(proposed.get() + 1);
            std::future::ready(Ok(apply(req)))
        })
        .await
        .unwrap();
        assert_eq!(
            rows(),
            0,
            "a fresh control state purges the cancelled bucket"
        );
        assert!(proposed.get() > 0);
    }

    /// The boundary of the freshness a purge needs, and what it says when the state was never read.
    #[test]
    fn b3_2_a_purge_waits_for_a_control_state_within_five_minutes() {
        use azlin_proto::units::Secs;
        assert_eq!(purge_control_refusal(Secs::ZERO), None);
        assert_eq!(purge_control_refusal(PURGE_CONTROL_MAX_AGE), None);
        let late = purge_control_refusal(PURGE_CONTROL_MAX_AGE.saturating_add(Secs::new(1)))
            .expect("one second past the limit");
        assert!(late.contains("301 s old"), "{late}");
        let never = purge_control_refusal(Secs::new(u64::MAX)).expect("never read");
        assert!(never.contains("never read"), "{never}");
    }
}

#[cfg(test)]
#[path = "restore_loop_tests.rs"]
mod restore_loop_tests;
