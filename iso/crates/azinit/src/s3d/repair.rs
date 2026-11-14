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

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::outcome::Read;
use azlin_proto::raft::{
    Locator, RaftRequest, RaftResponse, CANCELLED_BUCKET_SECS, DELETE_FLAG_SECS, UPLOAD_EXPIRY_SECS,
};
use azlin_proto::restore_status::{
    self as rs, leader_next, sig_of, status_of, Request, RestoreNext, RestoreRan, RestoreStatus,
    FINISH_SQL, REFUSE_BYTES_SQL, REFUSE_ODD_SQL, REFUSE_SQL,
};
use futures::StreamExt;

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
        .unwrap_or(super::Intervals::AS_BUILT.audit)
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
/// inside their window.
pub fn retention_cutoffs(
    t: i64,
    buckets: &[(String, Option<azlin_proto::units::Secs>)],
    dev_window: Option<i64>,
    time_sync_failed: bool,
) -> Option<RetentionCutoffs> {
    if time_sync_failed {
        return None;
    }
    let mut cut = RetentionCutoffs::default();
    for (name, window) in buckets {
        // a dev build's window is its own choice: it stands where the row's window is none
        match dev_window.or_else(|| window.map(azlin_proto::units::Secs::to_i64)) {
            Some(span) => cut.purge.push((name.clone(), t.saturating_sub(span))),
            None => cut.no_window.push(name.clone()),
        }
    }
    Some(cut)
}

/// How old the control state may be for a purge (REVIEW28 B3-2): ten polls. A purge acts on what the
/// control rows say (a cancelled drive, a bucket's retention), and cannot be taken back. A leader
/// whose polls fail for longer purges nothing: a ban lifted, a payment, a longer retention since
/// its last good poll must count.
pub const PURGE_CONTROL_MAX_AGE: azlin_proto::units::Secs = azlin_proto::units::Secs::mins(5);

/// How old the node's control state is, with the `control_age_secs` test fault's; `u64::MAX`
/// seconds before any read. The same age [`super::control::Control::is_fresh`] judges.
pub fn control_age(node: &Node) -> azlin_proto::units::Secs {
    let st = node.control.get();
    if st.snap.fetched_at <= 0 {
        return azlin_proto::units::Secs::new(u64::MAX);
    }
    let extra = node
        .control
        .extra_age
        .load(std::sync::atomic::Ordering::Relaxed);
    // a snapshot stamped after this clock (it stepped back) is as fresh as one just read, as
    // `is_fresh` takes it
    azlin_proto::units::Secs::from_i64(st.age(now()).saturating_add(extra))
        .unwrap_or(azlin_proto::units::Secs::ZERO)
}

/// Why a purge waits for a control state of `age`: none while it is within
/// [`PURGE_CONTROL_MAX_AGE`].
pub fn purge_control_refusal(age: azlin_proto::units::Secs) -> Option<String> {
    (age > PURGE_CONTROL_MAX_AGE).then(|| {
        if age.get() == u64::MAX {
            "the control state was never read".to_string()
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
    let inputs = RetentionInputs {
        t,
        control_age: control_age(node),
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
            .filter(|b| {
                b.deleted_at
                    .is_some_and(|d| t - d > CANCELLED_BUCKET_SECS.to_i64())
            })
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
    let Some(RetentionCutoffs { purge, no_window }) =
        retention_cutoffs(t, &i.buckets, i.dev_window, time_sync_failed)
    else {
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
    if let Some(why) = purge_control_refusal(i.control_age) {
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
    let r = if i.paged {
        let (mut objects, mut bytes) = (0u64, 0u64);
        let mut done = false;
        for _ in 0..PAGES_MAX {
            let page = RaftRequest::RetentionPage {
                at: t,
                uploads_before: t - UPLOAD_EXPIRY_SECS.to_i64(),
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
            uploads_before: t - UPLOAD_EXPIRY_SECS.to_i64(),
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
/// a moved-away copy, an archived drive's live copy): in pages of [`PURGE_PAGE_ROWS`] once every
/// node reads protocol 6 (K7-2), in one entry before. The versions and bytes purged.
pub async fn purge_bucket(node: &Node, bucket: &str, at: i64) -> Result<(u64, u64), NodeError> {
    // the same rule as the tick's (B3-2): the control rows are read again, and a purge waits for a
    // fresh state
    node.control.refresh_now().await;
    if let Some(why) = purge_control_refusal(control_age(node)) {
        return Err(NodeError::Unavailable(format!(
            "purging {bucket}: {why}; tried again"
        )));
    }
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

/// Restore requests queued by the token server: the leader applies them through Raft.
/// What one read of them came to ([`restore_pass`]'s statements): the rows; `Absent` when the control
/// database's schema is behind this release (a table or a column the statement names is not there:
/// `HranaError::is_schema_gap`, the one classifier - the earlier `msg.contains("no such table")`
/// was an error sorted by its text, X-AR3-N6); any other failure is `Failed` (K5, ARCH27 PATTERN
/// repair.rs:731: every error read as "no table", so a request that could not be read waited
/// without a word). `Absent` is no empty queue: the leader works no request while it lasts, and says
/// so as a paged event ([`RestoreMemory::say_behind`]).
fn queued_restores(
    answer: Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError>,
) -> Read<azlin_proto::hrana::Rows> {
    match answer {
        Ok(rows) => Read::Found(rows),
        Err(e) if e.is_schema_gap() => Read::Absent,
        Err(e) => Read::Failed(format!("the queued restore requests do not read: {e}")),
    }
}

/// How many queued restore requests one round reads.
const RESTORE_WINDOW: u32 = 20;

/// The queued restore requests of the buckets the leader holds (`blocks`: its block and the
/// cluster's other blocks), oldest first, [`RESTORE_WINDOW`] at a time. A row for a bucket nobody
/// here holds is skipped by the round and stays queued for good, so twenty of them filled the
/// window and no real request was read again: a node token may insert any `restore_requests` row,
/// and a bucket purged or moved away since leaves its requests behind (REVIEW28 B3-1, found while
/// verifying it).
///
/// What is selected is TYPED AND BOUNDED IN SQL (X-DELTA-OFFSITE5-1, -2): the seven columns the leader uses and no
/// other ([`azlin_proto::restore_status::leader_columns_sql`]: the report columns, which a node token can fill with a
/// megabyte or a BLOB, are not selected, so no row can fail the page), and only the rows whose five signed columns are
/// of the shape the token server writes ([`azlin_proto::restore_status::signed_shape_sql`]: a text id of one to 64
/// bytes, not the BLOB or NULL that [`azlin_proto::hrana::Row::str`] reads as `""` - 20 such queued rows were read
/// every round, could not be refused by an id that is no id, and starved the queue for good). A row of another shape is
/// no request: it is counted and told ([`unshaped_restores_stmt`]) and the token server's tick drops it. The order is the
/// oldest stamp: a node token's junk with a small stamp comes first and is refused 20 a round, which X-AR1-23 holds open.
///
/// Every text column comes back as the HEX of its bytes: SQL cannot tell a text that is no UTF-8 from one that is, so a
/// queued row with such an id passes the shape, is no request to the strict read ([`Request::of_row`]) and is refused by
/// the BYTES of its id ([`REFUSE_BYTES_SQL`]: the id is the one name of a row that is signed, and a text that is no UTF-8
/// is a name no `String` holds) or it would stay in the window of twenty for good (X-DELTA-OFFSITE6-6). The statement
/// selects no `rowid`: nothing names a row by a number a node token reassigns (X-DELTA-OFFSITE7-1).
pub fn queued_restores_stmt(blocks: &[i64]) -> azlin_proto::hrana::Stmt {
    let marks = vec!["?"; blocks.len()].join(", ");
    let queued = RestoreStatus::Queued.as_str();
    azlin_proto::hrana::Stmt::new(
        format!(
            "select {} from restore_requests r join buckets b on b.name = r.bucket \
             where r.status = '{queued}' and b.block_id in ({marks}) and {} \
             order by r.requested_at limit {RESTORE_WINDOW}",
            rs::leader_columns_sql("r"),
            rs::signed_shape_sql("r")
        ),
        blocks
            .iter()
            .map(|b| azlin_proto::hrana::Value::Integer(*b))
            .collect(),
    )
}

/// How far back a sweep looks for a signed request whose row no longer says `queued` (REVIEW28
/// X-AR2-A4): the status is a report any node token can write, so a request a node put to `done`
/// before the leader ran it is found here and run. An hour covers a leaderless stretch (an election,
/// an upgrade's restart); the answers of a request's pages are kept for days, so a request this
/// young that this replica never applied was never applied by this group. A longer reach for a
/// `done` row would re-run, on a group rebuilt from an older snapshot, a restore that did run: the
/// answers it never saw are the only thing that tells the two apart. Cut by the control database's
/// clock in the statement ([`swept_restores_stmt`]), never by the leader's: a leader an hour ahead
/// selected nothing and one two days behind a window of 49 hours (X-DELTA-NODE5-6).
///
/// The hour is the reach of a leader that has just taken over. One that has led without a break
/// since its last sweep reaches back an hour from THAT sweep: the hour plus the time since it, up
/// to [`RESTORE_MAX_AGE`] ([`RestoreMemory::open_pass`]). The loop is sequential, so a leader inside
/// one large restore (up to 100,000 pages of 500 keys: hours) does not sweep for as long as it
/// works, and a request a node put to `done` meanwhile would otherwise leave the window unworked
/// (X-DELTA-OFFSITE4-1). It is never longer than that: an unbroken stint is the only time this
/// replica is known to hold every answer the group kept, and past [`RESTORE_MAX_AGE`] the answers may
/// be gone. What it does not run it still TELLS: a leader's first sweep also reads, without running
/// anything, the requests of the last [`RESTORE_MAX_AGE`] outside this hour that say they ended and
/// asks its replica about each ([`older_restores_stmt`], [`RestoreMemory::lookback_note`]).
pub const RESTORE_SWEEP_WINDOW: azlin_proto::units::Secs = azlin_proto::units::Secs::hours(1);
/// The most rows one page of a sweep reads, newest first.
pub const RESTORE_SWEEP_ROWS: u32 = 200;
/// The most pages one sweep reads: 5 of [`RESTORE_SWEEP_ROWS`] rows, so a sweep reads and checks at
/// most 1,000 rows (the seven columns are bounded in SQL and selected as hex, so a page is at most about 0.5 MB
/// whatever a node token stored - measured by
/// `x_delta_offsite5_2_the_largest_page_the_shape_allows_is_far_below_the_limit` - and 115 KB for requests of the usual
/// size, and a few hundred milliseconds of signature checks, once a minute),
/// whatever a node token wrote into the table (X-DELTA-OFFSITE4-1, X-DELTA-OFFSITE5-2). An honest window holds a
/// handful of rows (a customer's restore is rare and a leader ends each within seconds), so one page was all a sweep
/// ever read until 200 junk rows hid a real request behind them. Now SQL keeps out the rows that have no shape the
/// token server writes ([`azlin_proto::restore_status::request_shape_sql`], [`azlin_proto::restore_status::stamp_shape_sql`]),
/// and a junk row that has it costs one failed check of the thousand: a pass that does not end in one
/// sweep goes on from where it stopped at the next ([`SweepPass`]), so every row of the window is
/// reached, and the work of a sweep never grows. A request is first read by sweep number
/// ceil((rows in front of it + 1) / 1,000), in the order the sweep reads: a window that needs more than the hour's 60 sweeps
/// (60,000 well-formed rows in front of one request, which no honest drive writes and a node token writes in one statement)
/// outlasts the budget; it is answered by saying so ([`RestoreMemory::say_unsaid`]), not by more work. The budget is the
/// price of keeping a request out of the sweep, and it is two prices (the allowance of `authority.rs` states both and two tests
/// run them): 60,000 rows written ONCE in front of the request (`x_delta_offsite8_5_a_flood_written_once_takes_sixty_thousand_rows_to_hide_a_signed_request_a_sweep_reads_a_thousand`:
/// the sixtieth sweep reads the request over 59,999 rows, the sixty-first over 60,000), or ONE budget, 1,000 rows, that a node
/// token moves in front of the request again after each sweep with one UPDATE (X-DELTA-OFFSITE8B-4, open:
/// `x_delta_offsite8_5_open_one_thousand_rows_restamped_after_each_sweep_keep_a_request_out_of_every_sweep_of_its_hour`).
pub const RESTORE_SWEEP_PAGES: u32 = 5;
/// How often the leader's restore loop runs a round: it reads the queue every round.
pub const RESTORE_ROUND: Duration = Duration::from_secs(3);
/// Rounds of [`retention_loop`] ([`RESTORE_ROUND`] each) between two sweeps: about a minute. A leader
/// that has just taken over sweeps at once.
pub const RESTORE_SWEEP_EVERY: u32 = 20;
/// How long after the round before it a round may begin and still be on time. A round that begins later found the loop
/// busy with one long thing (a restore of hours, a control database that did not answer for a minute): the pass in
/// progress is not gone on with, a new one starts from the top with a longer reach ([`RestoreMemory::open_pass`]). It
/// measures ONE round against the one before it, not the time between two sweeps: the test it replaces (120 s between
/// sweeps) called every sweep late once the control database put three seconds of work in each round, and every sweep
/// was then a new pass that read the first 1,000 rows and no more (X-DELTA-OFFSITE5-3).
const ROUND_LATE: Duration = Duration::from_secs(60);

/// Whether round number `round` of the leader's loop sweeps (the first one, then every
/// [`RESTORE_SWEEP_EVERY`]).
pub fn sweeps(round: u32) -> bool {
    round.is_multiple_of(RESTORE_SWEEP_EVERY)
}

/// Where a pass over the sweep's window stands: the last row of the page read before, in the order the
/// sweep reads (newest first, the KEY of the row - the hex of its id's bytes, [`rs::key_sql`] - breaking a tie), so the
/// next page is the rows after it. A position and no row, and a position on SIGNED columns alone: the place of a signed request
/// against it is fixed by its `requested_at` and its `id`, which the token server signs, so no write of a node token moves a
/// request from the unread side of the cursor to the read side. Deleting or editing a row meanwhile moves nothing; an edit of a
/// signed column makes it another row, one that does not verify. The cursor stood on the `rowid` once (X-DELTA-OFFSITE7-1): the
/// one key of a row a node token CAN change with a plain UPDATE, while the pass is parked for a minute between two sweeps - 1,000
/// junk rows at the request's stamp and two UPDATEs of its `rowid` a pass kept the request in no page of an hour. What the key
/// does not fix is the rows BETWEEN the cursor and a request: they are the node token's own and it moves them, so a cursor that
/// goes on from sweep to sweep can be kept off a request for as long as the token takes its junk, after each sweep, to a place
/// behind the cursor and in front of the request (X-DELTA-OFFSITE8B-4, open).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepCursor {
    /// The row's `requested_at`: the token server's stamp.
    stamp: UnixSecs<azlin_proto::units::WorkerClock>,
    /// The row's key: the hex of its id, as the select list gives it ([`rs::key_of`]). A text whatever the id holds (a BLOB, a
    /// NULL or a text that is no UTF-8 is no row of the shape the statements keep it to), so no id is ever read as `""`.
    key: String,
}

impl SweepCursor {
    /// The position of `row`, a row of [`swept_restores_stmt`]: its stamp, read as the integer it is, and its key. A row whose
    /// stamp or key does not read is an ERROR of the pass, never a position: the lenient `Row::str` read a BLOB or NULL id as
    /// `""`, which put the cursor before every text id of its stamp, and the next page skipped every later row of it - 200
    /// junk rows hid a signed request that way (X-DELTA-OFFSITE5-1). The order is the statement's: `requested_at`, then the
    /// key ([`rs::key_sql`]), both over every row of the shape, so it is total (`id` is the primary key).
    pub fn of(
        row: azlin_proto::hrana::Row<'_>,
    ) -> Result<SweepCursor, azlin_proto::hrana::ColumnError> {
        Ok(SweepCursor {
            stamp: UnixSecs::new(row.int("requested_at")?),
            key: rs::key_of(&row)?,
        })
    }
}

/// A pass over the sweep's window: the rows of the leader's blocks whose word is not `queued`, read
/// a page at a time from the newest ([`RESTORE_SWEEP_PAGES`] pages a sweep), the cursor wrapping
/// around when the window has been read to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepPass {
    /// Where the next page starts; none before the first page.
    pub cursor: Option<SweepCursor>,
    /// How far back the pass reaches for a row that says `done`, `failed` or `refused`
    /// ([`RESTORE_SWEEP_WINDOW`] and, after a stretch the loop did not sweep in, that much more).
    pub window: azlin_proto::units::Secs,
}

/// One page of [`RESTORE_SWEEP_ROWS`] requests of the blocks `blocks` that satisfy `predicate`, newest first, after
/// `after`: the keyset page every look at the table's window is made of. The shape is the whole of
/// [`azlin_proto::restore_status::request_shape_sql`] (the five signed columns and a signature's length: a row without
/// them cannot verify, and a BLOB id would not page) and the stamp's, cut by the control database's clock; the columns are
/// the leader's seven, bounded ([`azlin_proto::restore_status::leader_columns_sql`]).
///
/// The order and the page both stand on `(requested_at, key)` with the key of [`rs::key_sql`] - `hex(cast(r.id as blob))`, the
/// signed id - and on no number a node token can reassign (X-DELTA-OFFSITE7-1): the page after `(stamp, key)` is `requested_at < stamp`
/// or `requested_at = stamp and key < the key`, the order `requested_at desc, key desc`, the same expression in both, so the
/// rows of a page are exactly the ones after the cursor in the order. Every row of the shape has a TEXT id of 1 to 64 bytes
/// and ids are unique, so the key is unique and the order total. The `rowid` is no key of any read of this table.
fn paged_stmt(
    blocks: &[i64],
    predicate: &str,
    after: Option<&SweepCursor>,
) -> azlin_proto::hrana::Stmt {
    use azlin_proto::hrana::Value;
    let marks = vec!["?"; blocks.len()].join(", ");
    let now = azlin_proto::control::DB_NOW_SQL;
    let stamp = rs::stamp_shape_sql("r.requested_at", now);
    let shape = rs::request_shape_sql("r");
    let key = rs::key_sql("r");
    let page = if after.is_some() {
        format!("and (r.requested_at < ? or (r.requested_at = ? and {key} < ?))")
    } else {
        String::new()
    };
    let mut args: Vec<Value> = blocks.iter().map(|b| Value::Integer(*b)).collect();
    if let Some(c) = after {
        args.push(Value::Integer(c.stamp.get()));
        args.push(Value::Integer(c.stamp.get()));
        args.push(Value::Text(c.key.clone()));
    }
    azlin_proto::hrana::Stmt::new(
        format!(
            "select {} from restore_requests r join buckets b on b.name = r.bucket \
             where b.block_id in ({marks}) and {shape} and {stamp} and {predicate} \
             {page} order by r.requested_at desc, {key} desc limit {RESTORE_SWEEP_ROWS}",
            rs::leader_columns_sql("r")
        ),
        args,
    )
}

/// The requests of the blocks the leader holds whose row does NOT say `queued`, newest first, one page
/// of [`RESTORE_SWEEP_ROWS`] after `after` (the index `restore_requests_window`): what a sweep asks the
/// replica about, because the word may be a node's (REVIEW28 X-AR2-A4). Only rows of the shape the
/// token server writes ([`azlin_proto::restore_status::request_shape_sql`]: the signed columns, a `sig` of a
/// signature's length; [`azlin_proto::restore_status::stamp_shape_sql`]: an integer stamp, not after
/// the database's now plus five minutes): a node token's junk row with a text stamp, a far-future one, no `sig` or a
/// short one sorted before every real request of a newest-first read, and 200 of them hid a real
/// request for good (X-DELTA-OFFSITE4-1); a BLOB id or a megabyte of prefix is of no shape either (X-DELTA-OFFSITE5-1,
/// -2). Two reaches, both cut by the control database's clock
/// ([`azlin_proto::control::DB_NOW_SQL`], QUALITY rule 7):
///
/// | the row says                                  | selected when it was made            |
/// |-----------------------------------------------|--------------------------------------|
/// | anything but `queued`                         | within `window` ([`SweepPass::window`]) |
/// | a word no leader ends a request with (`running`, garbage) | within [`RESTORE_MAX_AGE`] |
///
/// A leader ends a request with `done`, `failed` or `refused` ([`RestoreStatus::finished`]): such a
/// row older than the window is as likely a restore that ran as one a node put the word on, and the
/// replica of a group rebuilt from an older snapshot cannot tell them apart. A word none of them
/// writes was never a leader's end, so a leaderless stretch up to the age after which a request is
/// refused anyway still gets such a row worked by the next leader (X-OFFSITE2-4, X-DELTA-NODE5-6).
pub fn swept_restores_stmt(
    blocks: &[i64],
    window: azlin_proto::units::Secs,
    after: Option<&SweepCursor>,
) -> azlin_proto::hrana::Stmt {
    let queued = RestoreStatus::Queued.as_str();
    let ended = rs::ended_words_sql();
    let now = azlin_proto::control::DB_NOW_SQL;
    let (window, max_age) = (window.get(), RESTORE_MAX_AGE.get());
    paged_stmt(
        blocks,
        &format!(
            "r.status <> '{queued}' and (r.requested_at >= {now} - {window} \
             or (r.requested_at >= {now} - {max_age} and r.status not in ({ended})))"
        ),
        after,
    )
}

/// The requests of the blocks the leader holds that SAY they ended (`done`, `failed`, `refused`) and were made
/// outside the `window` the sweep reads and within [`RESTORE_MAX_AGE`], newest first, a page after `after`: what a
/// leader that took over reads once, WITHOUT running anything, to tell the operator which of them its replica never
/// applied (X-DELTA-OFFSITE5-4). Running them is not safe - a group rebuilt from an older snapshot cannot tell a
/// restore that ran from one a node's word ended, and a repeat takes every later write with it - but saying nothing of
/// them was not either: the sentence "nobody can make a restore silently not run" had a hole of exactly this size.
pub fn older_restores_stmt(
    blocks: &[i64],
    window: azlin_proto::units::Secs,
    after: Option<&SweepCursor>,
) -> azlin_proto::hrana::Stmt {
    let ended = rs::ended_words_sql();
    let now = azlin_proto::control::DB_NOW_SQL;
    let (window, max_age) = (window.get(), RESTORE_MAX_AGE.get());
    paged_stmt(
        blocks,
        &format!(
            "r.status in ({ended}) and r.requested_at < {now} - {window} and r.requested_at >= {now} - {max_age}"
        ),
        after,
    )
}

/// The most rows [`unshaped_restores_stmt`] counts: a count past it says "more than this".
pub const RESTORE_UNSHAPED_MAX: usize = 1_000;

/// How many rows of the buckets of the leader's blocks no read of the leader can select: a count, in one `n`, at most
/// [`RESTORE_UNSHAPED_MAX`] + 1. The queue takes a row whose five signed columns have the shape the token server
/// writes ([`azlin_proto::restore_status::signed_shape_sql`]) and the sweep one that has the whole shape, a signature of
/// its length and a stamp not past the clock ([`azlin_proto::restore_status::request_shape_sql`]): the rest - a BLOB or NULL
/// id, a megabyte in a column, a text stamp, a `done` row without a signature - is no request. It is told in one event, by
/// its number ([`RestoreMemory::say_unshaped`]), and never by an id (it has none that is usable: X-DELTA-OFFSITE5-1); the
/// token server's tick drops it.
pub fn unshaped_restores_stmt(blocks: &[i64]) -> azlin_proto::hrana::Stmt {
    let marks = vec!["?"; blocks.len()].join(", ");
    let queued = RestoreStatus::Queued.as_str();
    let now = azlin_proto::control::DB_NOW_SQL;
    azlin_proto::hrana::Stmt::new(
        format!(
            "select count(*) as n from (select 1 from restore_requests r join buckets b on b.name = r.bucket \
             where b.block_id in ({marks}) and (not {} or (r.status <> '{queued}' and (not {} or not {}))) \
             limit {})",
            rs::signed_shape_sql("r"),
            rs::sig_shape_sql("r.sig"),
            rs::stamp_shape_sql("r.requested_at", now),
            RESTORE_UNSHAPED_MAX + 1
        ),
        blocks
            .iter()
            .map(|b| azlin_proto::hrana::Value::Integer(*b))
            .collect(),
    )
}

/// Where the one-time look at the requests older than the sweep's window stands ([`RestoreMemory::lookback`]).
#[derive(Debug, Default)]
enum Lookback {
    /// The leader has not read them yet: its first sweep starts.
    #[default]
    Pending,
    /// A pass over them is in progress, at this position.
    Reading(SweepCursor),
    /// Read to the end, once for this stint of leading.
    Done,
}

/// What the leader's restore loop keeps between its rounds, dropped when it stops leading (a leader
/// that takes over tells again what it finds, and its reach starts at the hour).
#[derive(Debug, Default)]
pub struct RestoreMemory {
    /// The requests whose row did not verify and was told to the operator: one `restore` event
    /// each, never one a minute for the hour the sweep finds it (X-DELTA-NODE5-1). The flag says the
    /// pass in progress met the request again; a request a whole pass did not meet has left the
    /// window and is forgotten ([`RestoreMemory::after_round`]).
    told: BTreeMap<String, bool>,
    /// Rounds since the control database was first found behind this release in this spell (a table
    /// or a column the restore statements name is not there), none while it reads: the page's event
    /// is said at the first and then every [`SCHEMA_SAY_EVERY`] rounds (X-AR3-N6).
    behind: Option<u32>,
    /// The pass over the sweep's window in progress: it goes on at the next sweep from where this
    /// one stopped. None between passes.
    pass: Option<SweepPass>,
    /// When this leader's last sweep that read began, on the loop's monotonic clock: none for a
    /// leader that has just taken over. The time since it is how long the loop did not look
    /// (X-DELTA-OFFSITE4-1).
    last_sweep: Option<Instant>,
    /// When the round before this one began: a round that begins more than [`ROUND_LATE`] after it makes the pass in
    /// progress stale ([`RestoreMemory::late`]).
    prev_round: Option<Instant>,
    /// A round began more than [`ROUND_LATE`] after the one before it since the last sweep opened a pass: that
    /// pass is not gone on with (X-DELTA-OFFSITE5-3).
    late: bool,
    /// Rows told one by one in this round, and rows that did not verify and were left unsaid because
    /// the round had its [`RESTORE_TELL_MAX`] ([`RestoreMemory::first_telling`]).
    said: usize,
    unsaid: usize,
    /// Rows of this round that did not read as a request though SQL keeps such rows out: counted, and told in one event.
    unreadable: usize,
    /// Rows of this round refused for a word nobody ends a request with ([`RESTORE_REFUSE_ODD_MAX`] at most).
    refused_odd: usize,
    /// The sweep of this round read the window to its end: the told requests it did not meet are
    /// forgotten once the round has met the ones it did ([`RestoreMemory::after_round`]).
    pass_ended: bool,
    /// How many rounds in a row the queue could not be read, and how many sweeps in a row the sweep could not: each is its
    /// own read and says so on its own ([`RestoreMemory::queue_unread`], [`RestoreMemory::sweep_unread`]).
    queue_failing: u32,
    sweep_failing: u32,
    /// Sweeps since the rows no read can select were first told in this spell, none while there are none
    /// ([`RestoreMemory::say_unshaped`]).
    unshaped: Option<u32>,
    /// The one-time look at the requests older than the window.
    lookback: Lookback,
    /// What the look found: how many requests whose replica never applied them wholly, and the first ids.
    lookback_not: usize,
    lookback_ids: Vec<String>,
}

/// How many rows of one round are told one by one that do not verify: the rest are counted and told
/// in one event ([`RestoreMemory::say_unsaid`]). A node token that fills the window with rows of its
/// own costs the leader a check each and the operator one event, not a thousand a minute that push
/// out the events the operator needs (the buffer holds [`crate::util::logging::EVENTS_MAX`]).
pub const RESTORE_TELL_MAX: usize = 20;

/// How many rows of one round the leader refuses that say a word nobody ends a request with and do not verify
/// (X-DELTA-OFFSITE5-3): each is one write to the control database, so a flood is drained a few at a time, the rest
/// left to the token server's tick.
pub const RESTORE_REFUSE_ODD_MAX: usize = 20;

/// How many rounds (3 s each: about an hour) pass between two `schema_behind` events of one spell:
/// the page closes a day after the last notice, so a database that stays behind keeps it open.
pub const SCHEMA_SAY_EVERY: u32 = 1_200;

/// How many rounds in a row the queue may fail to read before it is told: 100 rounds of three seconds, five minutes,
/// so a control database that restarts pages nobody (X-DELTA-OFFSITE5-2). The sweep's own is [`UNREAD_SWEEPS`].
pub const UNREAD_QUEUE_ROUNDS: u32 = 100;
/// How many sweeps (about a minute apart) in a row may fail to read before they are told: five minutes.
pub const UNREAD_SWEEPS: u32 = 5;
/// How many sweeps (about a minute apart) pass between two tellings of rows no read selects: an hour; the page closes a
/// day after the last notice.
pub const UNSHAPED_SAY_EVERY: u32 = 60;
/// How many ids the one event of the look at older requests names.
const LOOKBACK_NAMES: usize = 5;

/// The most request ids [`RestoreMemory`] keeps. A memory cleared at the end of every pass holds at
/// most what the window held and what the queue's rounds refused since, so it never gets here; if it
/// did, a row is told again rather than not at all.
const TOLD_MAX: usize = 1_000;

/// Whether the `n`-th failure in a row is one to tell: the `first`, and every `every` after it.
fn say_nth(n: u32, first: u32, every: u32) -> bool {
    n >= first && (n - first).is_multiple_of(every)
}

impl RestoreMemory {
    /// A new round, begun at `now` on the loop's monotonic clock: its tellings are counted from nothing, and a round that
    /// begins more than [`ROUND_LATE`] after the one before it marks the pass in progress stale.
    fn begin_round(&mut self, now: Instant) {
        self.said = 0;
        self.unsaid = 0;
        self.unreadable = 0;
        self.refused_odd = 0;
        if self
            .prev_round
            .is_some_and(|prev| now.saturating_duration_since(prev) > ROUND_LATE)
        {
            self.late = true;
        }
        self.prev_round = Some(now);
    }

    /// Whether `id` is told now: the first time only (it is remembered, and counts as met in this
    /// pass), and while the round has words left. A row not told for want of them is counted, and
    /// told in [`RestoreMemory::say_unsaid`]'s one event; it is told one by one once a later round
    /// has words and still meets it.
    fn first_telling(&mut self, id: &str) -> bool {
        if let Some(met) = self.told.get_mut(id) {
            *met = true;
            return false;
        }
        if self.said >= RESTORE_TELL_MAX {
            self.unsaid += 1;
            return false;
        }
        self.said += 1;
        if self.told.len() < TOLD_MAX {
            self.told.insert(id.to_string(), true);
        }
        true
    }

    /// `id` was told another way (a refusal is its own telling): remembered, and met in this pass.
    fn remember(&mut self, id: &str) {
        if let Some(met) = self.told.get_mut(id) {
            *met = true;
        } else if self.told.len() < TOLD_MAX {
            self.told.insert(id.to_string(), true);
        }
    }

    /// The rows that did not verify and were not told one by one in this round, told in one event, and the rows that did
    /// not read as a request at all (by number: such a row has no id to name).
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
                "restore requests: {unread} rows of the restore queue did not read as a request (a column of a type or a size the token server does not write, or a text that is no UTF-8, which no statement can tell) though the statements keep out what they can; nothing is run for them, the queued ones are refused by their id and the rest is left to the token server's tick: look at who wrote them and at `azctl incident list`"
            );
        }
    }

    /// The restore statements met a database whose schema is behind this release: this leader works
    /// no customer's restore. Said as a `schema_behind` event (a paged kind: the watcher opens the
    /// page) at the first round of the spell and then every [`SCHEMA_SAY_EVERY`] rounds.
    fn say_behind(&mut self) {
        let round = self.behind.map_or(0, |r| r.wrapping_add(1));
        self.behind = Some(round);
        if round.is_multiple_of(SCHEMA_SAY_EVERY) {
            crate::event!(
                log::Level::Error,
                "schema_behind",
                "the control database lacks a table or a column the restore queue reads (restore_requests): this leader works no customer's restore until `azctl schema apply` has brought the database to the schema of this release; it says so again in an hour"
            );
        }
    }

    /// The queue read: it came back. The spell of failures is over.
    fn queue_read(&mut self) {
        self.queue_failing = 0;
    }

    /// The queue could not be read this round, for `why`. It is its own read: the sweep, on its own, goes on. Said as a
    /// paged `restore_altered` event when it has failed [`UNREAD_QUEUE_ROUNDS`] rounds in a row and every
    /// [`SCHEMA_SAY_EVERY`] after: a page that fails every time it is read is what a node token's rows that the answer
    /// cannot hold look like, and the remedy of that page is the first look (X-DELTA-OFFSITE5-2). The kind is reused: a
    /// restore the leader cannot read is a restore that may not run, and a second rule beside the first would say the
    /// same to the same people.
    fn queue_unread(&mut self, why: &str) {
        self.queue_failing = self.queue_failing.saturating_add(1);
        if say_nth(self.queue_failing, UNREAD_QUEUE_ROUNDS, SCHEMA_SAY_EVERY) {
            let n = self.queue_failing;
            crate::event!(
                log::Level::Error,
                "restore_altered",
                "restore requests: the queue of restore requests could not be read for {n} rounds in a row ({why}): no queued customer request is run while that lasts; the sweep of the rows that no longer say queued is read on its own. A control database that does not answer is the first thing to look at; so is a row a node token wrote into restore_requests that the answer cannot hold (`azctl incident list`)"
            );
        }
    }

    /// The sweep read (a page of it): the spell of failures is over.
    fn sweep_read(&mut self) {
        self.sweep_failing = 0;
    }

    /// The sweep could not be read this sweep, for `why`. Its own read, as [`RestoreMemory::queue_unread`] is the queue's:
    /// the queue, on its own, goes on; said when it has failed [`UNREAD_SWEEPS`] sweeps in a row and every hour after
    /// (X-DELTA-OFFSITE5-2).
    fn sweep_unread(&mut self, why: &str) {
        self.sweep_failing = self.sweep_failing.saturating_add(1);
        if say_nth(self.sweep_failing, UNREAD_SWEEPS, UNSHAPED_SAY_EVERY) {
            let n = self.sweep_failing;
            crate::event!(
                log::Level::Error,
                "restore_altered",
                "restore requests: the sweep of restore requests (the requests that no longer say queued) could not be read for {n} sweeps in a row ({why}): a request a node put to done is not found while that lasts, and a customer's restore may not have run; the queue of the requests that say queued is read on its own. Look at the control database and at the rows a node token wrote into restore_requests (`azctl incident list`)"
            );
        }
    }

    /// `n` rows of the buckets of this leader's blocks have a shape no read of the leader can select
    /// ([`unshaped_restores_stmt`]); at most [`RESTORE_UNSHAPED_MAX`] + 1. Told once for the spell and then every
    /// [`UNSHAPED_SAY_EVERY`] sweeps, in ONE event by the number and never by an id (they have none that is usable); the
    /// spell is over when there are none.
    fn say_unshaped(&mut self, n: usize) {
        if n == 0 {
            self.unshaped = None;
            return;
        }
        let sweeps = self.unshaped.map_or(0, |s| s.wrapping_add(1));
        self.unshaped = Some(sweeps);
        if sweeps.is_multiple_of(UNSHAPED_SAY_EVERY) {
            let count = if n > RESTORE_UNSHAPED_MAX {
                format!("more than {RESTORE_UNSHAPED_MAX}")
            } else {
                n.to_string()
            };
            crate::event!(
                log::Level::Warn,
                "restore_altered",
                "restore requests: {count} rows of restore_requests that name a bucket of this leader's blocks have a shape no request of the token server has (an id that is no text of 1 to 64 bytes, a column of a type or a size it does not write, a stamp that is no integer or lies in the future, no signature): a node token wrote them or edited customers' requests; nothing is run for them and nothing is written; the token server's tick drops them, and a restore a customer asked for may not have run: look at who wrote them, rotate that node's token, and have the customers ask again"
            );
        }
    }

    /// The pass this sweep reads, at `now` on the loop's monotonic clock. The one in progress goes on
    /// where it stopped while the loop is on time ([`ROUND_LATE`]). Otherwise a new one starts from the top
    /// (the cursor wraps around), reaching back the hour plus the time since this leader's last
    /// sweep, up to [`RESTORE_MAX_AGE`] (X-DELTA-OFFSITE4-1): the rows made since the window of that
    /// sweep began were all in it, and a leader that led without a break since knows no restore ran
    /// for them but its own. A leader that has just taken over has no last sweep and reaches back the
    /// hour. The span is the loop's own monotonic one: no wall clock decides what is selected, and the
    /// statement's bounds are the database's. "On time" is a round that began soon after the one before it, not a sweep
    /// that began soon after the sweep before it: a control database that takes seconds to answer makes every sweep
    /// two minutes after the last and still lets a pass go on (X-DELTA-OFFSITE5-3).
    fn open_pass(&mut self, now: Instant) -> SweepPass {
        let gap = self.last_sweep.map(|t| now.saturating_duration_since(t));
        let late = std::mem::take(&mut self.late);
        match (self.pass.take(), gap) {
            (Some(pass), Some(_)) if !late => pass,
            (_, gap) => {
                // a pass given up has met some of the told rows and not the others: it forgets nothing
                for met in self.told.values_mut() {
                    *met = false;
                }
                let since = azlin_proto::units::Secs::from_duration(gap.unwrap_or_default());
                SweepPass {
                    cursor: None,
                    window: RESTORE_SWEEP_WINDOW
                        .saturating_add(since)
                        .min(RESTORE_MAX_AGE),
                }
            }
        }
    }

    /// The sweep that began at `now` read what it read of `pass`: `read` when at least one page read,
    /// `done` when the window was read to its end (the cursor wraps around: the next sweep starts a
    /// new pass), else the pass goes on at the next sweep.
    fn close_pass(&mut self, now: Instant, pass: SweepPass, done: bool, read: bool) {
        if read {
            self.last_sweep = Some(now);
        }
        if done {
            self.pass = None;
            self.pass_ended = true;
        } else {
            self.pass = Some(pass);
        }
    }

    /// The round's rows have been met: when the sweep of this round ended a pass, a told request the pass
    /// did not meet again has left the window and is forgotten, so it is told again if it comes back. After
    /// the rows, never before: they are what marks a told request as met.
    fn after_round(&mut self) {
        if std::mem::take(&mut self.pass_ended) {
            self.told.retain(|_, met| *met);
            for met in self.told.values_mut() {
                *met = false;
            }
        }
    }

    /// Where the look at the older requests stands: none when it is done (it runs once for a stint of leading), else the
    /// position to read from (none: from the top).
    fn lookback_position(&self) -> Option<Option<SweepCursor>> {
        match &self.lookback {
            Lookback::Pending => Some(None),
            Lookback::Reading(c) => Some(Some(c.clone())),
            Lookback::Done => None,
        }
    }

    /// The request `id` says it ended and this leader's replica never applied it wholly (X-DELTA-OFFSITE5-4).
    fn lookback_note(&mut self, id: &str) {
        self.lookback_not += 1;
        if self.lookback_ids.len() < LOOKBACK_NAMES {
            self.lookback_ids.push(id.to_string());
        }
    }

    /// The look at the older requests read a page that was not the last: it goes on at the next sweep from `cursor`.
    fn lookback_goes_on(&mut self, cursor: SweepCursor) {
        self.lookback = Lookback::Reading(cursor);
    }

    /// The look at the older requests is over. It says what it found in ONE event, when it found any: requests that say
    /// they ended and this group never applied wholly. Nothing is run for them (X-DELTA-OFFSITE5-4: tell, never run).
    fn lookback_done(&mut self) {
        self.lookback = Lookback::Done;
        let n = std::mem::take(&mut self.lookback_not);
        let ids = std::mem::take(&mut self.lookback_ids);
        if n == 0 {
            return;
        }
        let days = RESTORE_MAX_AGE.get() / 86_400;
        let names = ids.join(", ");
        let more = if n > ids.len() {
            format!(" and {} more", n - ids.len())
        } else {
            String::new()
        };
        crate::event!(
            log::Level::Warn,
            "restore_altered",
            "restore requests: {n} requests of the last {days} days, made before the hour this leader reads, say they ended (done, failed or refused) and this group never applied them wholly ({names}{more}): they ran before this group was built, or a node's word ended them; nothing is run for a request that old (a repeat rolls the prefix back to its as_of and takes every later write with it): look at the drive of each (`azctl incident list`) and have the customer ask again if the restore did not happen"
        );
    }
}

/// What one round of the leader's restore loop is to do ([`RestoreLoop::begin`]).
pub struct RestorePlan<'a> {
    /// Whether the round also sweeps the signed requests whose row does not say `queued`.
    pub sweep: bool,
    /// When the round began, on the loop's monotonic clock: the time since the last sweep that read
    /// is how long the loop did not look ([`RestoreMemory::open_pass`]).
    pub now: Instant,
    /// What the loop remembers.
    pub memory: &'a mut RestoreMemory,
}

/// The leader's restore loop between its 3-second rounds: which round sweeps, and what it
/// remembers. [`retention_loop`] calls [`RestoreLoop::begin`] every round and a test does the same,
/// so the cadence and the reset are tested where they are decided (X-DELTA-NODE5-13).
#[derive(Debug, Default)]
pub struct RestoreLoop {
    /// The leader's rounds since it took over.
    rounds: u32,
    memory: RestoreMemory,
}

impl RestoreLoop {
    /// The next round, begun now ([`RestoreLoop::begin_at`]).
    pub fn begin(&mut self, leader: bool) -> Option<RestorePlan<'_>> {
        self.begin_at(leader, Instant::now())
    }

    /// The next round, begun at `now` on the loop's monotonic clock: none while this node does not lead
    /// (what a leader counts and remembers is dropped, so one that takes over sweeps at once, reaches
    /// back the hour only and says again what it finds); else the round, which sweeps the first time and
    /// every [`RESTORE_SWEEP_EVERY`]th after it. A test gives the clock: a leader that worked one restore
    /// for three hours is a `now` three hours on.
    pub fn begin_at(&mut self, leader: bool, now: Instant) -> Option<RestorePlan<'_>> {
        if !leader {
            *self = RestoreLoop::default();
            return None;
        }
        let sweep = sweeps(self.rounds);
        self.rounds = self.rounds.wrapping_add(1);
        Some(RestorePlan {
            sweep,
            now,
            memory: &mut self.memory,
        })
    }
}

/// One round of restore requests as the node runs it: the node's control client and group give the
/// arguments of [`restore_pass`], which decides everything.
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
                // Until every node reads protocol 6 a restore waits, queued; asked only once a
                // request was found (the question has side effects: it asks the group)
                speaks: node.raft.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await,
                t,
                page_keys: RESTORE_PAGE_KEYS,
            }
        },
        |page, rid| node.propose_with_id(page, rid),
        |sql, values, id| async move { set_restore_status(client, sql, values, &id).await },
        |id| node.sm.read(move |db| db.restore_ran(&id, PAGES_MAX)),
    )
    .await;
}

/// One round over the leader's requests, the node's part given as arguments (a test gives a control
/// database of its own, X-DELTA-NODE5-13): the queued ones, and on a sweep the signed ones whose
/// row says anything else (a node's word, REVIEW28 X-AR2-A4), read a page at a time
/// ([`RESTORE_SWEEP_PAGES`] pages, then the pass goes on at the next sweep: X-DELTA-OFFSITE4-1).
/// `query` runs [`queued_restores_stmt`] and the pages of [`swept_restores_stmt`] against the control
/// database (the sweep's window is cut there, on that database's clock, never on the leader's), `round`
/// says what the rows are decided with.
///
/// The reads are INDEPENDENT (X-DELTA-OFFSITE5-2): the queue and the sweep are two statements, each read on its own and
/// each told on its own when it keeps failing, so a page that cannot be read stops neither the sweep behind the queue nor
/// the queue behind the sweep; a statement whose table or column is missing (`schema_behind`) stops the round, as every
/// restore statement would fail. On a sweep it also counts the rows no read can select
/// ([`unshaped_restores_stmt`]) and, once for this stint of leading, looks at the older requests that say they ended
/// and tells the ones its replica never applied ([`lookback_pass`], X-DELTA-OFFSITE5-4).
#[allow(clippy::too_many_arguments)]
pub async fn restore_pass<'a, Q, QF, R, RF, P, F, S, G, A, AF>(
    plan: RestorePlan<'_>,
    blocks: &[i64],
    mut query: Q,
    round: R,
    propose: P,
    set_status: S,
    mut applied: A,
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
    let RestorePlan { sweep, now, memory } = plan;
    memory.begin_round(now);
    let mut rows = azlin_proto::hrana::Rows::default();
    // some statement read: the database has what this release needs
    let mut proved = false;
    // the queue, every round: a failure is said and the round goes on with what it has, never "nothing queued"
    match queued_restores(query(queued_restores_stmt(blocks)).await) {
        Read::Found(found) => {
            memory.queue_read();
            proved = true;
            rows = found;
        }
        // the schema is behind: no empty queue, an event that pages and a round without work
        Read::Absent => {
            memory.say_behind();
            return;
        }
        Read::Failed(e) => {
            log::warn!(target: "azlin::restore", "{e}; tried again on the next round");
            memory.queue_unread(&e);
        }
    }
    if sweep {
        // the sweep is a second look: a page that does not read is said and the pass goes on at the
        // next sweep, the queue is still worked
        let mut pass = memory.open_pass(now);
        let (mut pages, mut read, mut done) = (0u32, false, false);
        let mut failed: Option<String> = None;
        while pages < RESTORE_SWEEP_PAGES && !done {
            pages += 1;
            let stmt = swept_restores_stmt(blocks, pass.window, pass.cursor.as_ref());
            match queued_restores(query(stmt).await) {
                Read::Found(page) => {
                    // a row whose position does not read is an error of the pass, never a position (X-DELTA-OFFSITE5-1)
                    match page.iter().last().map(SweepCursor::of).transpose() {
                        Ok(cursor) => {
                            read = true;
                            proved = true;
                            // a page that is not full is the window's end: the cursor wraps around
                            done = page.rows.len() < RESTORE_SWEEP_ROWS as usize;
                            pass.cursor = cursor;
                            if rows.cols.is_empty() {
                                rows.cols = page.cols.clone();
                            }
                            rows.rows.extend(page.rows);
                        }
                        Err(e) => {
                            failed = Some(format!("a row's position does not read: {e}"));
                            break;
                        }
                    }
                }
                // the table or a column is gone: no empty window, and the pass starts again at the
                // top once the database is back (the pass in hand is dropped)
                Read::Absent => {
                    memory.say_behind();
                    return;
                }
                Read::Failed(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        match failed {
            Some(why) => {
                log::warn!(target: "azlin::restore", "the sweep of restore requests: {why}; tried again in a minute");
                memory.sweep_unread(&why);
            }
            None => memory.sweep_read(),
        }
        memory.close_pass(now, pass, done, read);
        // what no read can select: counted and told in one event, never by an id
        match queued_restores(query(unshaped_restores_stmt(blocks)).await) {
            Read::Found(found) => match found.first().map(|r| r.int("n")) {
                // a count is never negative: the cast of a value that is not is no count to tell
                Some(Ok(n)) => memory.say_unshaped(n.max(0) as usize),
                _ => {
                    log::warn!(target: "azlin::restore", "the count of restore requests that have no shape does not read")
                }
            },
            Read::Absent => {
                memory.say_behind();
                return;
            }
            Read::Failed(e) => {
                log::warn!(target: "azlin::restore", "the count of restore requests that have no shape: {e}; tried again in a minute");
            }
        }
    }
    // every statement that ran read: the database has what this release needs, a spell is over
    if proved {
        memory.behind = None;
    }
    let round = round().await;
    if sweep {
        lookback_pass(memory, blocks, &mut query, &round, &mut applied).await;
    }
    restore_rows(&rows, &round, memory, propose, set_status, applied).await;
    memory.after_round();
}

/// The one-time look at the requests older than the sweep's window (X-DELTA-OFFSITE5-4), WITHOUT running anything: a
/// leader that took over reads the requests of the last [`RESTORE_MAX_AGE`] outside its hour that say they ended
/// ([`older_restores_stmt`]), [`RESTORE_SWEEP_PAGES`] pages a sweep until the window's end, keeps the ones whose signature
/// verifies and asks its replica about each; the ones it never applied wholly are told in ONE `restore_altered` event when
/// the pass ends. A request a node put to `done` in a stretch the leader did not see (a leaderless one, a failover after
/// a long restore) is what this finds: the sweep's reach cannot grow past the hour, since a group rebuilt from an older
/// snapshot cannot tell a restore that ran from one a node's word ended and a repeat takes every later write with it,
/// but the owner's sentence "nobody can make a restore silently not run" needs that it say so. It runs once for a stint of
/// leading; a read that fails is told as the sweep's is and tried again at the next sweep.
async fn lookback_pass<Q, QF, A, AF>(
    memory: &mut RestoreMemory,
    blocks: &[i64],
    query: &mut Q,
    round: &RestoreRound<'_>,
    applied: &mut A,
) where
    Q: FnMut(azlin_proto::hrana::Stmt) -> QF,
    QF: std::future::Future<
        Output = Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError>,
    >,
    A: FnMut(String) -> AF,
    AF: std::future::Future<Output = Read<RestoreRan>>,
{
    let Some(mut cursor) = memory.lookback_position() else {
        return;
    };
    for _ in 0..RESTORE_SWEEP_PAGES {
        let stmt = older_restores_stmt(blocks, RESTORE_SWEEP_WINDOW, cursor.as_ref());
        let page = match queued_restores(query(stmt).await) {
            Read::Found(page) => page,
            Read::Absent => {
                memory.say_behind();
                return;
            }
            Read::Failed(e) => {
                log::warn!(target: "azlin::restore", "the look at the older restore requests: {e}; tried again at the next sweep");
                return;
            }
        };
        for r in page.iter() {
            let Some(request) = Request::of_row(&r) else {
                continue;
            };
            // only a request the token server signed is told as one that ended without this group's word
            if round
                .trust
                .check_row(
                    &request.msg(),
                    sig_of(&r).as_deref(),
                    round.t,
                    round.overlap,
                )
                .is_err()
            {
                continue;
            }
            match applied(request.id.clone()).await {
                Read::Found(RestoreRan::Not | RestoreRan::Partly) | Read::Absent => {
                    memory.lookback_note(&request.id);
                }
                Read::Found(RestoreRan::Whole { .. } | RestoreRan::Failed { .. }) => {}
                // an answer that cannot be read is not an answer: never told as "never applied"
                Read::Failed(e) => {
                    log::warn!(target: "azlin::restore", "restore {}: this replica's answers do not read ({e}); not counted", request.id);
                }
            }
        }
        // the window's end: a page that is not full
        if page.rows.len() < RESTORE_SWEEP_ROWS as usize {
            memory.lookback_done();
            return;
        }
        match page.iter().last().map(SweepCursor::of).transpose() {
            Ok(next) => {
                cursor = next;
                if let Some(c) = cursor.clone() {
                    memory.lookback_goes_on(c);
                }
            }
            Err(e) => {
                // a position that does not read ends the look: it is told what it found so far
                log::warn!(target: "azlin::restore", "the look at the older restore requests: a row's position does not read: {e}");
                memory.lookback_done();
                return;
            }
        }
    }
}

/// What a round of restore requests needs besides the rows: this block's buckets, the trust
/// that checks a row's signature, whether every node of the group reads protocol 6, the time.
pub struct RestoreRound<'a> {
    pub buckets: &'a [String],
    pub trust: &'a azlin_proto::master::Trust,
    pub overlap: i64,
    pub speaks: bool,
    pub t: i64,
    /// Keys per page ([`RESTORE_PAGE_KEYS`]).
    pub page_keys: u32,
}

/// Whether `word`, as a read gave it, is a whole stored word nobody ends a request with: not `queued` (the queue's), not
/// one a leader ends a request with (`done`, `failed`, `refused`), and not [`azlin_proto::restore_status::NOT_A_WORD`], which
/// is what a status that is longer than a word, has a NUL in it or is no text reads as: the refusal is written
/// `where status = <the word>`, which the stored text of such a row would never match.
fn refusable_odd_word(word: &str) -> bool {
    RestoreStatus::parse(word).is_none_or(RestoreStatus::waiting)
        && word != RestoreStatus::Queued.as_str()
        && word != rs::NOT_A_WORD
}

/// The leader's loop over restore requests (`restore_requests` reads them and runs this;
/// TESTREVIEW27 repair.rs:1364: it ran in no test): a row the token server did not sign is
/// refused with its status written (a queued one: the word of any other is a report nobody
/// acts on); a signed request of this block is decided by what `applied`, the leader's own
/// replica, says of it, never by the word its row carries now (REVIEW28 X-AR2-A4:
/// [`azlin_proto::restore_status::leader_next`]): one the replica did not apply wholly is proposed
/// in pages, each under the request id of the request and the page's start; one it applied is not
/// proposed again and its row is told what the replica says; its status is written once it ended,
/// never when a proposal failed (the request is proposed again under the same ids). A replica
/// that cannot be read is no answer: the request waits for the next round.
pub async fn restore_rows<P, F, S, G, A, AF>(
    rows: &azlin_proto::hrana::Rows,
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
    for r in rows.iter() {
        // The row as a request, read STRICTLY (X-DELTA-OFFSITE5-1): a column that is not of the type and the size the
        // token server writes makes it no request. It is counted and told by its number, never named by an id that is
        // no id - the lenient reads took a BLOB or NULL id for `""`, and the refusal `where id = ''` matched nothing -
        // and never read as a default a signature could match.
        let Some(request) = Request::of_row(&r) else {
            memory.unreadable += 1;
            // a queued row of this kind passes the shape in SQL (a text that is no UTF-8 is one SQL cannot tell) and would
            // stay in the queue's window of twenty for good: it is refused by the BYTES of its id, the one name of a row
            // that is signed and the only one a text that is no UTF-8 has, and only while it still says `queued`
            // (X-DELTA-OFFSITE6-6). It was refused by its `rowid`, a number a node token reassigns between this read and the
            // write: the refusal then landed on the row that held it by then (X-DELTA-OFFSITE7-1)
            if status_of(&r) == RestoreStatus::Queued.as_str() {
                if let Some(id) = rs::id_bytes_of(&r) {
                    let why =
                        "refused: the row is no request the token server wrote (a column is not UTF-8 text)";
                    let label = format!("id 0x{}", azlin_proto::hex(&id));
                    set_status(REFUSE_BYTES_SQL, azlin_proto::args![why, id], label).await;
                }
            }
            continue;
        };
        let msg = request.msg();
        let Request {
            id,
            bucket,
            prefix,
            as_of,
            requested_at,
        } = request;
        let at = requested_at.get();
        if !round.buckets.contains(&bucket) {
            continue;
        }
        // what the row says now: a report, a node may have written it (a word of at most 16 bytes, else no word:
        // `status_of`). It selects which rows are worth a refusal below and is told to `leader_next`; it never cancels
        // a request
        let word = status_of(&r);
        let queued = word == RestoreStatus::Queued.as_str();
        // Only a request the token server signed counts. Otherwise a Turso writer could tombstone
        // any prefix of any bucket of this block.
        let sig = sig_of(&r);
        if let Err(why) = round
            .trust
            .check_row(&msg, sig.as_deref(), t, round.overlap)
        {
            // a row that says anything but `queued` and is no signed request is nobody's order and
            // gets no write: its word is somebody's report, and the refusal takes `queued` only
            if queued {
                let error = format!("refused: {why}");
                set_status(
                    REFUSE_SQL,
                    azlin_proto::args![error, id.clone()],
                    id.clone(),
                )
                .await;
                // the refusal is the telling: the sweep finds this row again as `refused`
                memory.remember(&id);
                // a node token's write, or a generation this node does not trust: the paged kind (X-DELTA-OFFSITE4-7)
                log::warn!(target: "azlin::restore_altered", "restore {id}: refused ({why})");
            } else if memory.said < RESTORE_TELL_MAX
                && memory.refused_odd < RESTORE_REFUSE_ODD_MAX
                && refusable_odd_word(&word)
            {
                // A word nobody ends a request with (`running`, or a node's own) on a row that does not verify: the sweep
                // would read it for six days, a flood of such rows hid a signed request behind them, and nothing cleared
                // them (X-DELTA-OFFSITE5-3). Refused - written only while the row still says that word and never over an
                // end - it leaves the six days for the hour and the 30 days of an ended request. The refusal IS the telling,
                // so it counts against the round's RESTORE_TELL_MAX names, and at most RESTORE_REFUSE_ODD_MAX a round, each a
                // write to the control database; the rest is counted below and left to the token server's tick.
                memory.said += 1;
                memory.refused_odd += 1;
                let error = format!("refused: {why}");
                set_status(
                    REFUSE_ODD_SQL,
                    azlin_proto::args![error, id.clone(), word.clone()],
                    id.clone(),
                )
                .await;
                // the refusal is the telling: the sweep finds this row again as `refused`
                memory.remember(&id);
                log::warn!(target: "azlin::restore_altered", "restore {id}: refused ({why}); its row said {word:?}");
            } else if memory.first_telling(&id) {
                // A node token edited a signed column (or the signature) of a request together
                // with a word, or made a row of its own: nothing is run for it and nothing is
                // written, so the operator is told - once, not every sweep (X-DELTA-NODE5-1). The
                // token server's poll refuses the same row when it does not verify there either.
                // the paged kind: the first sign of a compromised node token was a customer's complaint
                // (X-DELTA-OFFSITE4-7); `restore` keeps the completions and the node's word over a request
                // nothing applied
                crate::event!(
                    log::Level::Warn,
                    "restore_altered",
                    "restore {id}: its row says {word:?} and does not verify ({why}): a column the token server signed, or the signature, was edited after the request was queued, another writer made the row, or the generation that signed it has retired; nothing is run for it and nothing is written, and a restore a customer asked for may not have run: look at who wrote it, and have the customer ask again"
                );
            }
            continue;
        }
        // a request applies once only while the node still holds the answers of its pages (K2-4):
        // a row put back to 'queued', or one whose status never got written, would roll the
        // prefix back again once they are gone (B3-1). Before the protocol check: a request that
        // waits for protocol 6 expires too.
        if t.saturating_sub(at) > RESTORE_MAX_AGE.to_i64() {
            if queued {
                let error = format!(
                    "refused: requested {} days ago, past the {} days a request can be told from its repeat; it may have been applied (look at the drive), ask again if not",
                    t.saturating_sub(at) / 86_400,
                    RESTORE_MAX_AGE.get() / 86_400
                );
                set_status(
                    REFUSE_SQL,
                    azlin_proto::args![error, id.clone()],
                    id.clone(),
                )
                .await;
                log::warn!(target: "azlin::restore", "restore {id}: refused (older than {} days)", RESTORE_MAX_AGE.get() / 86_400);
            }
            continue;
        }
        // whether this replica applied it: the answers kept under its pages' request ids, never
        // the word of the row (REVIEW28 X-AR2-A4). A read that failed is not "never applied": the
        // request waits for the next round, and nothing is proposed or written for it
        let ran = match applied(id.clone()).await {
            Read::Found(ran) => ran,
            Read::Absent => RestoreRan::Not,
            Read::Failed(e) => {
                log::warn!(target: "azlin::restore", "restore {id}: this replica's answers do not read ({e}); tried again on the next round");
                continue;
            }
        };
        match leader_next(&word, &ran) {
            RestoreNext::Leave => continue,
            // applied, and the row does not say so (a leader that stopped before its write, or a
            // word a node put there): the row is told, nothing is proposed again
            RestoreNext::Report(w) => {
                let values =
                    azlin_proto::args![w.status.as_str(), t, w.objects, w.error, id.clone()];
                set_status(FINISH_SQL, values, id.clone()).await;
                log::warn!(target: "azlin::restore", "restore {id}: the row said {word:?}, this replica applied it ({}): the row says {} now", w.status.as_str(), w.status.as_str());
                continue;
            }
            RestoreNext::Run => {}
        }
        // one restore request applies once, whichever leader proposes it and however often
        // (its status write failing, a new leader reading it queued): its request id is the
        // request's own (K2-4)
        if !round.speaks {
            log::info!(target: "azlin::restore", "restore {id}: waits until every node of the group runs a release that reads protocol {}", azlin_proto::raft::PROPOSED_PROTOCOL);
            continue;
        }
        if !queued {
            // a node's word over a request nothing applied: it is worked all the same
            crate::event!(
                log::Level::Warn,
                "restore",
                "restore {id}: its row says {word:?} but this group never applied it; a status is a report and no order, so it runs now"
            );
        }
        // in pages of keys (K7-2), each under the request id of the request and the page's start,
        // which every leader derives alike: a page proposed again gets its first answer, with
        // the same next page
        let mut restored = 0u64;
        let mut after: Option<String> = None;
        let mut outcome: Option<Result<u64, String>> = None;
        for _ in 0..PAGES_MAX {
            let page = RaftRequest::RestorePage {
                bucket: bucket.clone(),
                prefix: prefix.clone(),
                as_of,
                at: t,
                after: after.clone(),
                limit: round.page_keys,
            };
            let rid = azlin_proto::raft::request_id_of(&restore_page_id(&id, after.as_deref()));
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
                // it may still apply: the request stays queued, and its pages proposed again get
                // their answers
                Err(e) => {
                    log::warn!(target: "azlin::restore", "restore {id}: {e} (proposed again under its request ids)");
                    break;
                }
            }
        }
        let Some(outcome) = outcome else {
            continue;
        };
        let (status, objects, error) = match outcome {
            Ok(objects) => (RestoreStatus::Done.as_str(), Some(objects as i64), None),
            Err(why) => (RestoreStatus::Failed.as_str(), None, Some(why)),
        };
        let values = azlin_proto::args![status, t, objects, error, id.clone()];
        set_status(FINISH_SQL, values, id.clone()).await;
        log::warn!(target: "azlin::restore", "restore {id}: {status} {}", objects.map(|o| format!("{o} objects")).unwrap_or_default());
    }
    // the rows that did not verify and had no word left this round, in one event
    memory.say_unsaid();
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

    /// `req` as the leader logs it: under its request id, which the state machine keeps the answer
    /// under (K2-4), so a replica can say what ran ([`MetaDb::restore_ran`]).
    fn proposed(id: [u8; 16], req: RaftRequest) -> RaftRequest {
        RaftRequest::Proposed {
            id,
            from: 0,
            at: 0,
            inner: Box::new(req),
        }
    }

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

    /// TESTREVIEW27 repair.rs:1364 (P3): the leader's loop over restore requests ran in no test.
    /// Over a meta.db: a request whose row the token server did not sign is refused with its
    /// status and proposes nothing; another block's request is left alone; a signed one restores
    /// its prefix (and nothing outside it) in pages, each under the id `restore_page_id` derives,
    /// and its status says done with the count; a request whose proposal fails writes no status
    /// (it stays queued).
    #[tokio::test]
    async fn the_restore_loop_refuses_unsigned_rows_and_restores_a_signed_prefix_in_pages() {
        use crate::s3d::meta::db::MetaDb;
        use azlin_proto::hrana::{Rows, Value};
        use azlin_proto::master::{evaluate, GenerationRow, MasterKey, Pin};
        use azlin_proto::raft::{ObjectMeta, QuotaCheck, StoredBytes};
        use std::cell::{Cell, RefCell};
        let t = 1_800_000_000i64;
        let master = MasterKey::new(0, [7; 32]);
        let trust = evaluate(
            &[Pin::parse_anchor(&master.anchor()).unwrap()],
            &[],
            &[GenerationRow::root(&master, t - 3600)],
        );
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
        for k in ["p/a", "p/b", "p/c", "q/x"] {
            apply(RaftRequest::Put {
                bucket: "b".into(),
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
            apply(RaftRequest::Delete {
                bucket: "b".into(),
                key: k.into(),
                at: t - 10,
                if_match: None,
            });
        }
        let live = |key: &str| -> i64 {
            db.borrow()
                .conn
                .query_row(
                    "select count(*) from objects where bucket='b' and key=?1 and deleted_at is null",
                    [key],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let sig = |id: &str, bucket: &str| {
            master.sign_row(&azlin_proto::rowsig::restore_msg(
                id,
                bucket,
                "p/",
                t - 20,
                t - 5,
            ))
        };
        // the rows as the select lists make them: the text columns are the hex of their bytes
        let row = |id: &str, bucket: &str, sig: Option<String>| {
            vec![
                matrix::selected_text(id),
                matrix::selected_text(bucket),
                matrix::selected_text("p/"),
                Value::Integer(t - 20),
                Value::Integer(t - 5),
                matrix::selected_text("queued"),
                sig.map(|s| matrix::selected_text(&s))
                    .unwrap_or(Value::Null),
            ]
        };
        let rows = Rows {
            cols: [
                "id",
                "bucket",
                "prefix",
                "as_of",
                "requested_at",
                "status",
                "sig",
            ]
            .map(String::from)
            .to_vec(),
            rows: vec![
                row("forged", "b", None),
                row("tampered", "b", Some(sig("tampered", "other-bucket"))),
                row("elsewhere", "c", Some(sig("elsewhere", "c"))),
                row("r1", "b", Some(sig("r1", "b"))),
            ],
            ..Default::default()
        };
        let buckets = vec!["b".to_string()];
        let round = RestoreRound {
            buckets: &buckets,
            trust: &trust,
            overlap: 0,
            speaks: true,
            t,
            page_keys: 2,
        };
        let ids = RefCell::new(Vec::new());
        let statuses = RefCell::new(Vec::new());
        restore_rows(
            &rows,
            &round,
            &mut RestoreMemory::default(),
            |req, rid| {
                ids.borrow_mut().push(rid);
                std::future::ready(Ok(apply(proposed(rid, req))))
            },
            |sql, values, id| {
                statuses.borrow_mut().push((id, sql, values));
                std::future::ready(())
            },
            |id| std::future::ready(db.borrow().restore_ran(&id, PAGES_MAX)),
        )
        .await;
        let statuses = statuses.into_inner();
        let refused: Vec<&str> = statuses
            .iter()
            .filter(|(_, sql, _)| sql.contains("'refused'"))
            .map(|(id, _, _)| id.as_str())
            .collect();
        assert_eq!(refused, ["forged", "tampered"], "{statuses:?}");
        assert!(
            !statuses.iter().any(|(id, _, _)| id == "elsewhere"),
            "another block's request: {statuses:?}"
        );
        let done: Vec<_> = statuses.iter().filter(|(id, _, _)| id == "r1").collect();
        assert_eq!(done.len(), 1, "{statuses:?}");
        assert_eq!(done[0].2[0], Value::Text("done".into()), "{:?}", done[0]);
        assert_eq!(
            done[0].2[2],
            Value::Integer(3),
            "three keys restored: {:?}",
            done[0]
        );
        // two pages, under the ids every leader derives alike
        let want: Vec<[u8; 16]> = [None, Some("p/b")]
            .iter()
            .map(|after| azlin_proto::raft::request_id_of(&restore_page_id("r1", *after)))
            .collect();
        assert_eq!(ids.borrow().as_slice(), want.as_slice());
        for k in ["p/a", "p/b", "p/c"] {
            assert_eq!(live(k), 1, "{k} restored");
        }
        assert_eq!(live("q/x"), 0, "outside the prefix: still deleted");

        // a proposal that fails: no status, the request stays queued for the next round
        let statuses = RefCell::new(Vec::new());
        let rows = Rows {
            cols: rows.cols.clone(),
            rows: vec![row("r2", "b", Some(sig("r2", "b")))],
            ..Default::default()
        };
        restore_rows(
            &rows,
            &round,
            &mut RestoreMemory::default(),
            |_, _| std::future::ready(Err(NodeError::Unavailable("no leader".into()))),
            |sql, values, id| {
                statuses.borrow_mut().push((id, sql, values));
                std::future::ready(())
            },
            |id| std::future::ready(db.borrow().restore_ran(&id, PAGES_MAX)),
        )
        .await;
        assert!(statuses.borrow().is_empty(), "{:?}", statuses.borrow());
    }

    /// K5 (ARCH27 PATTERN repair.rs:731): restore requests that do not read are an error the
    /// node says, never "no table"; only a database whose schema is behind (a table or a column
    /// the statement names is not there, the one classifier `HranaError::is_schema_gap`, X-AR3-N6)
    /// reads as Absent, which is no empty queue.
    #[test]
    fn k5_restore_requests_that_do_not_read_are_no_empty_table() {
        use azlin_proto::hrana::{HranaError, Rows};
        let said = |m: &str| HranaError::Stmt(m.into(), "select *".into());
        for gap in [
            "no such table: restore_requests",
            "no such column: r.sig",
            "SQLite error: No Such Table: restore_requests",
        ] {
            assert!(
                matches!(queued_restores(Err(said(gap))), Read::Absent),
                "{gap}"
            );
        }
        assert!(matches!(
            queued_restores(Ok(Rows::default())),
            Read::Found(_)
        ));
        let locked = said("database is locked");
        for e in [locked, HranaError::Transport("connection reset".into())] {
            assert!(
                matches!(queued_restores(Err(e)), Read::Failed(_)),
                "K5: restore requests that do not read read as no table"
            );
        }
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
        let dev = retention_cutoffs(t, &[("b".into(), purge_window(30))], Some(60), false)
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
        let cut = retention_cutoffs(t, &buckets, None, false).unwrap();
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
        let dev = retention_cutoffs(t, &buckets, Some(60), false).unwrap();
        assert_eq!(dev.purge.len(), 3);
        assert!(dev.purge.iter().all(|(_, before)| *before == t - 60));
        assert!(dev.no_window.is_empty());
        // a leader whose clock sync fails still purges nothing at all
        assert_eq!(retention_cutoffs(t, &buckets, None, true), None);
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

    /// REVIEW28 B3-1: the answers kept under a restore page's request id go after the request id
    /// TTL (7 days); a page proposed after that applies again and rolls the prefix back to
    /// `as_of`, taking every later write with it. A signed request older than the window is
    /// refused, with its status written, and proposes nothing; this holds for a request that waits
    /// for protocol 6 too. The row one second inside the window is proposed as before.
    #[tokio::test]
    async fn b3_1_a_signed_restore_request_older_than_the_request_id_window_is_refused_not_proposed(
    ) {
        use azlin_proto::hrana::{Rows, Value};
        use azlin_proto::master::{evaluate, GenerationRow, MasterKey, Pin};
        use std::cell::RefCell;
        let t = 1_800_000_000i64;
        let master = MasterKey::new(0, [7; 32]);
        let trust = evaluate(
            &[Pin::parse_anchor(&master.anchor()).unwrap()],
            &[],
            &[GenerationRow::root(&master, t - 3600)],
        );
        let max = RESTORE_MAX_AGE.to_i64();
        let row = |id: &str, requested_at: i64| {
            let sig = master.sign_row(&azlin_proto::rowsig::restore_msg(
                id,
                "b",
                "p/",
                requested_at - 10,
                requested_at,
            ));
            vec![
                matrix::selected_text(id),
                matrix::selected_text("b"),
                matrix::selected_text("p/"),
                Value::Integer(requested_at - 10),
                Value::Integer(requested_at),
                matrix::selected_text("queued"),
                matrix::selected_text(&sig),
            ]
        };
        let rows = Rows {
            cols: [
                "id",
                "bucket",
                "prefix",
                "as_of",
                "requested_at",
                "status",
                "sig",
            ]
            .map(String::from)
            .to_vec(),
            rows: vec![
                row("old", t - max - 1),
                row("young", t - max + 3600),
                row("edge", t - max),
            ],
            ..Default::default()
        };
        let buckets = vec!["b".to_string()];
        let round = |speaks: bool| RestoreRound {
            buckets: &buckets,
            trust: &trust,
            overlap: 0,
            speaks,
            t,
            page_keys: 10,
        };
        let run = |speaks: bool| {
            let ids = RefCell::new(Vec::new());
            let statuses = RefCell::new(Vec::new());
            let rows = &rows;
            let round = round(speaks);
            async move {
                restore_rows(
                    rows,
                    &round,
                    &mut RestoreMemory::default(),
                    |_page, rid| {
                        ids.borrow_mut().push(rid);
                        std::future::ready(Ok(RaftResponse::RestoredPage {
                            objects: 2,
                            next: None,
                        }))
                    },
                    |sql, values, id| {
                        statuses.borrow_mut().push((id, sql, values));
                        std::future::ready(())
                    },
                    // nothing applied any of them
                    |_| std::future::ready(Read::Absent),
                )
                .await;
                (ids.into_inner(), statuses.into_inner())
            }
        };
        let first_page = |id: &str| azlin_proto::raft::request_id_of(&restore_page_id(id, None));

        let (ids, statuses) = run(true).await;
        assert_eq!(
            ids,
            [first_page("young"), first_page("edge")],
            "only the requests inside the window are proposed"
        );
        let old: Vec<_> = statuses.iter().filter(|(id, _, _)| id == "old").collect();
        assert_eq!(
            old.len(),
            1,
            "one status write for the old request: {statuses:?}"
        );
        assert!(old[0].1.contains("'refused'"), "{:?}", old[0]);
        assert!(
            old[0].1.contains("status = 'queued'"),
            "a late refusal never overwrites a done: {:?}",
            old[0]
        );
        let Value::Text(why) = &old[0].2[0] else {
            panic!("{:?}", old[0]);
        };
        assert!(
            why.contains("days ago") && why.contains("look at the drive"),
            "{why}"
        );
        for id in ["young", "edge"] {
            let done: Vec<_> = statuses.iter().filter(|(i, _, _)| i == id).collect();
            assert_eq!(done.len(), 1, "{id}: {statuses:?}");
            assert_eq!(done[0].2[0], Value::Text("done".into()), "{:?}", done[0]);
        }

        // a request that waits for protocol 6 expires too: refused, not applied late
        let (ids, statuses) = run(false).await;
        assert!(
            ids.is_empty(),
            "nothing is proposed while a node lacks protocol 6"
        );
        assert_eq!(statuses.len(), 1, "{statuses:?}");
        assert_eq!(statuses[0].0, "old");
        assert!(statuses[0].1.contains("'refused'"));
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

    /// REVIEW28 B3-1 (found while verifying it): the round reads the 20 oldest queued requests
    /// and skips the ones whose bucket the cluster does not hold, leaving them queued for good;
    /// 20 such rows (a node token may insert any `restore_requests` row; a bucket purged or moved
    /// away leaves its requests behind) filled the window, and no real request was read again.
    /// The statement selects only requests for buckets of the blocks the leader holds.
    #[test]
    fn b3_1_junk_rows_do_not_fill_the_restore_queue_window() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../../schema/control.sql"))
            .unwrap();
        for (id, name) in [(1, "b1"), (2, "b2"), (9, "b9")] {
            db.execute(
                "insert into blocks(id, name, endpoint, box_pubkey, created_at) values (?1, ?2, 'http://x', 'k', 0)",
                rusqlite::params![id, name],
            )
            .unwrap();
        }
        for (name, block) in [("mine", 1), ("sibling", 2), ("foreign", 9)] {
            db.execute(
                "insert into buckets(name, block_id, quota_bytes, created_at) values (?1, ?2, 100, 0)",
                rusqlite::params![name, block],
            )
            .unwrap();
        }
        let request = |id: &str, bucket: &str, requested_at: i64, status: &str| {
            db.execute(
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (?1, ?2, '', 0, ?3, ?4)",
                rusqlite::params![id, bucket, requested_at, status],
            )
            .unwrap();
        };
        // 25 requests for a bucket nobody holds and 5 for another cluster's, all older than the real ones
        for i in 0..25 {
            request(&format!("junk{i}"), "nowhere", 0, "queued");
        }
        for i in 0..5 {
            request(&format!("foreign{i}"), "foreign", 1, "queued");
        }
        request("done-one", "mine", 2, "done");
        request("real", "mine", 1000, "queued");
        request("sibling-real", "sibling", 2000, "queued");
        let stmt = queued_restores_stmt(&[1, 2]);
        let params: Vec<rusqlite::types::Value> = stmt
            .args
            .iter()
            .map(|v| match v {
                azlin_proto::hrana::Value::Integer(i) => rusqlite::types::Value::Integer(*i),
                other => panic!("an argument of {other:?}"),
            })
            .collect();
        let mut q = db.prepare(&stmt.sql).unwrap();
        // the select lists carry the hex of the id's bytes
        let ids: Vec<String> = q
            .query_map(rusqlite::params_from_iter(params), |r| {
                r.get::<_, String>("id")
            })
            .unwrap()
            .map(|hex| {
                String::from_utf8(azlin_proto::hex_decode(&hex.unwrap()).expect("hex"))
                    .expect("UTF-8")
            })
            .collect();
        assert_eq!(
            ids,
            ["real", "sibling-real"],
            "oldest first, held buckets only: {ids:?}"
        );
    }

    // ---- REVIEW28 X-AR2-A4: a node's word over a signed restore request ----------------------------

    /// A replica with the keys `p/a`, `p/b`, `p/c` and `q/x`, each written and deleted, the trust of
    /// one token-master generation and the leader's loop over them: the pages go in as the leader
    /// logs them ([`proposed`]), so the replica keeps the answers it decides from.
    struct RestoreBed {
        db: std::cell::RefCell<crate::s3d::meta::db::MetaDb>,
        index: std::cell::Cell<u64>,
        master: azlin_proto::master::MasterKey,
        trust: azlin_proto::master::Trust,
        t: i64,
    }

    /// What one run of the loop proposed (the request ids of its pages) and wrote.
    struct RestoreRun {
        ids: Vec<[u8; 16]>,
        writes: Vec<(String, &'static str, Vec<azlin_proto::hrana::Value>)>,
    }

    impl RestoreBed {
        fn new() -> RestoreBed {
            use crate::s3d::meta::db::MetaDb;
            use azlin_proto::master::{evaluate, GenerationRow, MasterKey, Pin};
            use azlin_proto::raft::{ObjectMeta, QuotaCheck, StoredBytes};
            // the machine's clock: the sweep's window is cut on the control database's, which in a
            // test is the same one (a leader's own clock is moved by the tests that are about it)
            let t = azlin_proto::time::unix_now();
            let master = MasterKey::new(0, [7; 32]);
            let trust = evaluate(
                &[Pin::parse_anchor(&master.anchor()).unwrap()],
                &[],
                &[GenerationRow::root(&master, t - 3600)],
            );
            let bed = RestoreBed {
                db: std::cell::RefCell::new(MetaDb::open_memory().unwrap()),
                index: std::cell::Cell::new(0),
                master,
                trust,
                t,
            };
            for k in ["p/a", "p/b", "p/c", "q/x"] {
                bed.apply(RaftRequest::Put {
                    bucket: "b".into(),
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
                bed.apply(RaftRequest::Delete {
                    bucket: "b".into(),
                    key: k.into(),
                    at: t - 10,
                    if_match: None,
                });
            }
            bed
        }

        fn apply(&self, req: RaftRequest) -> RaftResponse {
            use crate::s3d::meta::db::MetaDb;
            self.index.set(self.index.get() + 1);
            let mut db = self.db.borrow_mut();
            let tx = db.conn.transaction().unwrap();
            let r = MetaDb::apply(&tx, self.index.get(), &req).unwrap();
            tx.commit().unwrap();
            r
        }

        /// Keys of `key` that are live.
        fn live(&self, key: &str) -> i64 {
            self.db
                .borrow()
                .conn
                .query_row(
                    "select count(*) from objects where bucket='b' and key=?1 and deleted_at is null",
                    [key],
                    |r| r.get(0),
                )
                .unwrap()
        }

        /// The columns of the leader's select of `restore_requests` the loop reads (no `rowid`: a row is named by its id).
        fn cols() -> Vec<String> {
            [
                "id",
                "bucket",
                "prefix",
                "as_of",
                "requested_at",
                "status",
                "sig",
            ]
            .map(String::from)
            .to_vec()
        }

        /// The row `restore_insert` writes for request `id` made `ago` seconds before now, with the
        /// word `status` in its report column.
        fn row(&self, id: &str, ago: i64, status: &str) -> Vec<azlin_proto::hrana::Value> {
            use azlin_proto::hrana::Value;
            let at = self.t - ago;
            let sig = self.master.sign_row(&azlin_proto::rowsig::restore_msg(
                id,
                "b",
                "p/",
                at - 15,
                at,
            ));
            // as the select lists make them: the text columns are the hex of their bytes
            vec![
                matrix::selected_text(id),
                matrix::selected_text("b"),
                matrix::selected_text("p/"),
                Value::Integer(at - 15),
                Value::Integer(at),
                matrix::selected_text(status),
                matrix::selected_text(&sig),
            ]
        }

        fn rows(&self, rows: Vec<Vec<azlin_proto::hrana::Value>>) -> azlin_proto::hrana::Rows {
            azlin_proto::hrana::Rows {
                cols: RestoreBed::cols(),
                rows,
                ..Default::default()
            }
        }

        /// One run of the loop over `rows`; the leader's proposals fail after `fail_after` of
        /// them (a leader that stopped half way), the replica is read as it is (`unread`: it
        /// cannot be).
        async fn run(
            &self,
            rows: &azlin_proto::hrana::Rows,
            fail_after: Option<usize>,
            unread: bool,
        ) -> RestoreRun {
            use std::cell::RefCell;
            let buckets = vec!["b".to_string()];
            let round = RestoreRound {
                buckets: &buckets,
                trust: &self.trust,
                overlap: 0,
                speaks: true,
                t: self.t,
                page_keys: 2,
            };
            let ids = RefCell::new(Vec::new());
            let writes = RefCell::new(Vec::new());
            restore_rows(
                rows,
                &round,
                &mut RestoreMemory::default(),
                |req, rid| {
                    let proposals = ids.borrow().len();
                    if fail_after.is_some_and(|n| proposals >= n) {
                        return std::future::ready(Err(NodeError::Unavailable("no leader".into())));
                    }
                    ids.borrow_mut().push(rid);
                    std::future::ready(Ok(self.apply(proposed(rid, req))))
                },
                |sql, values, id| {
                    writes.borrow_mut().push((id, sql, values));
                    std::future::ready(())
                },
                |id| {
                    std::future::ready(if unread {
                        Read::Failed("every reader connection of meta.db stayed busy".into())
                    } else {
                        self.db.borrow().restore_ran(&id, PAGES_MAX)
                    })
                },
            )
            .await;
            RestoreRun {
                ids: ids.into_inner(),
                writes: writes.into_inner(),
            }
        }

        fn first_page(id: &str) -> [u8; 16] {
            azlin_proto::raft::request_id_of(&restore_page_id(id, None))
        }
    }

    /// A `select r.*` of `stmt` over a control database `db` as the node reads it.
    fn control_rows(
        db: &rusqlite::Connection,
        stmt: &azlin_proto::hrana::Stmt,
    ) -> azlin_proto::hrana::Rows {
        control_query(db, stmt).expect("the statement reads")
    }

    /// [`control_rows`] with the database's refusal as the Hrana error the node would get (a
    /// statement over a table the database lacks says `no such table`).
    fn control_query(
        db: &rusqlite::Connection,
        stmt: &azlin_proto::hrana::Stmt,
    ) -> Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError> {
        use azlin_proto::hrana::{HranaError, Value};
        let refused = |e: rusqlite::Error| HranaError::Stmt(e.to_string(), stmt.sql.clone());
        let params: Vec<rusqlite::types::Value> = stmt
            .args
            .iter()
            .map(|v| match v {
                Value::Integer(i) => rusqlite::types::Value::Integer(*i),
                Value::Text(t) => rusqlite::types::Value::Text(t.clone()),
                other => panic!("an argument of {other:?}"),
            })
            .collect();
        let mut q = db.prepare(&stmt.sql).map_err(refused)?;
        let cols: Vec<String> = q.column_names().iter().map(|c| c.to_string()).collect();
        let rows = q
            .query_map(rusqlite::params_from_iter(params), |r| {
                (0..cols.len())
                    .map(|i| {
                        // every storage class as the control database's answer carries it: a BLOB and a REAL
                        // are not a NULL (X-DELTA-OFFSITE5-1: a stand-in that read them as NULL could not show
                        // what the lenient reads did to a BLOB id)
                        Ok(match r.get_ref(i)? {
                            rusqlite::types::ValueRef::Null => Value::Null,
                            rusqlite::types::ValueRef::Integer(n) => Value::Integer(n),
                            rusqlite::types::ValueRef::Real(f) => Value::Float(f),
                            // what the pinned sqld answers for a text that is no UTF-8 is not known (an error, a replacement
                            // character, a panic): the stand-in refuses the whole answer, the harshest of them, so a read that
                            // selects such a column as it is fails here (X-DELTA-OFFSITE6-6)
                            rusqlite::types::ValueRef::Text(t) => Value::Text(
                                std::str::from_utf8(t)
                                    .map_err(|e| rusqlite::Error::Utf8Error(i, e))?
                                    .to_string(),
                            ),
                            rusqlite::types::ValueRef::Blob(b) => Value::Blob(b.to_vec()),
                        })
                    })
                    .collect::<rusqlite::Result<Vec<Value>>>()
            })
            .map_err(refused)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(refused)?;
        let answer = azlin_proto::hrana::Rows {
            cols,
            rows,
            ..Default::default()
        };
        // The control database is sqld: it answers no more than its limit, and the client refuses a value that does not
        // read (X-DELTA-OFFSITE5-2: ten rows of a megabyte, a REAL infinity that JSON writes as null).
        if answer_bytes(&answer) > azlin_proto::release::SQLD_MAX_RESPONSE_BYTES.to_usize() {
            return Err(HranaError::Http(
                500,
                r#"{"message":"Response is too large"}"#.into(),
            ));
        }
        if answer
            .rows
            .iter()
            .flatten()
            .any(|v| matches!(v, Value::Float(f) if !f.is_finite()))
        {
            return Err(HranaError::Protocol(format!(
                "a value that does not read (in: {})",
                stmt.sql
                    .split_whitespace()
                    .take(12)
                    .collect::<Vec<_>>()
                    .join(" ")
            )));
        }
        Ok(answer)
    }

    /// The size of an answer as the control database's JSON carries it (what its limit is counted over): each value as
    /// the wire writes it, `{"type":"text","value":"..."}` and a comma, a NUL or another control character six bytes of
    /// its text (`\u0000`).
    fn answer_bytes(rows: &azlin_proto::hrana::Rows) -> usize {
        rows.rows
            .iter()
            .flatten()
            .map(|v| v.to_json().to_string().len() + 1)
            .sum()
    }

    /// A control database holding the bucket `b` (block 1) and the signed requests `rows` as
    /// `restore_insert` writes them, each then given the word a node may write.
    fn control_with(bed: &RestoreBed, requests: &[(&str, i64, &str)]) -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../../schema/control.sql"))
            .unwrap();
        db.execute(
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values (1, 'b1', 'http://x', 'k', 0)",
            [],
        )
        .unwrap();
        db.execute(
            "insert into buckets(name, block_id, quota_bytes, created_at) values ('b', 1, 100, 0)",
            [],
        )
        .unwrap();
        for (id, ago, word) in requests {
            let insert = azlin_proto::rowsig::restore_insert(
                &bed.master,
                id,
                "b",
                "p/",
                bed.t - ago - 15,
                bed.t - ago,
            );
            let params: Vec<rusqlite::types::Value> = insert
                .args
                .iter()
                .map(|v| match v {
                    azlin_proto::hrana::Value::Integer(i) => rusqlite::types::Value::Integer(*i),
                    azlin_proto::hrana::Value::Text(t) => rusqlite::types::Value::Text(t.clone()),
                    other => panic!("an argument of {other:?}"),
                })
                .collect();
            db.execute(&insert.sql, rusqlite::params_from_iter(params))
                .unwrap();
            // what a node token may do to the report column of the row
            db.execute(
                "update restore_requests set status = ?1 where id = ?2",
                rusqlite::params![word, id],
            )
            .unwrap();
        }
        db
    }

    /// REVIEW28 X-AR2-A4: a node token set a signed, queued request to `done`; the leader read only
    /// the rows that said `queued`, so the customer's restore never ran and nothing said so. The
    /// round's own statements (the queue's and the sweep's first page) over a control database where a
    /// node did exactly that: the queue alone finds nothing (the old selection), the sweep finds the
    /// request, and the loop restores the prefix and writes what the replica says. Mutant by hand: a
    /// pass that reads the queue alone turns the last two assertions red.
    #[tokio::test]
    async fn x_ar2_a4_a_signed_request_a_node_token_set_to_done_is_restored_all_the_same() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[("r_cancelled", 5, "done")]);
        let queue = control_rows(&control, &queued_restores_stmt(&[1]));
        assert!(
            queue.rows.is_empty(),
            "setup: the queue the old loop worked is empty: {queue:?}"
        );
        let mut rows = azlin_proto::hrana::Rows::default();
        for stmt in [
            queued_restores_stmt(&[1]),
            swept_restores_stmt(&[1], RESTORE_SWEEP_WINDOW, None),
        ] {
            let got = control_rows(&control, &stmt);
            rows.cols = got.cols;
            rows.rows.extend(got.rows);
        }
        assert_eq!(rows.rows.len(), 1, "the sweep reads the request: {rows:?}");
        let run = bed.run(&rows, None, false).await;
        assert_eq!(
            run.ids.first(),
            Some(&RestoreBed::first_page("r_cancelled")),
            "the cancelled request was proposed"
        );
        for k in ["p/a", "p/b", "p/c"] {
            assert_eq!(bed.live(k), 1, "{k} restored");
        }
        assert_eq!(bed.live("q/x"), 0, "outside the prefix");
        let done: Vec<_> = run.writes.iter().filter(|w| w.0 == "r_cancelled").collect();
        assert_eq!(done.len(), 1, "{:?}", run.writes);
        assert_eq!(done[0].2[0], azlin_proto::hrana::Value::Text("done".into()));
        assert_eq!(done[0].2[2], azlin_proto::hrana::Value::Integer(3));
    }

    /// The truth table of `leader_next` through the loop, every word a node may leave: a request
    /// the replica never applied is restored whatever the row says; one it applied is not proposed
    /// again, and its row is told `done` with the count (nothing is written when the row says it).
    #[tokio::test]
    async fn x_ar2_a4_the_replica_and_never_the_word_decides_whether_a_request_runs() {
        use azlin_proto::hrana::Value;
        for word in [
            "queued",
            "running",
            "done",
            "failed",
            "refused",
            "cancelled",
            "",
        ] {
            let bed = RestoreBed::new();
            let rows = bed.rows(vec![bed.row("r1", 5, word)]);
            let first = bed.run(&rows, None, false).await;
            assert_eq!(
                first.ids.len(),
                2,
                "a request nothing applied, row says {word:?}: {:?}",
                first.writes
            );
            for k in ["p/a", "p/b", "p/c"] {
                assert_eq!(bed.live(k), 1, "{word:?}: {k} restored");
            }
            // applied now: never again, and the row is told what the replica says
            let again = bed.run(&rows, None, false).await;
            assert!(
                again.ids.is_empty(),
                "{word:?}: proposed again: {again:?}",
                again = again.ids
            );
            if word == "done" {
                assert!(again.writes.is_empty(), "{word:?}: {:?}", again.writes);
            } else {
                assert_eq!(again.writes.len(), 1, "{word:?}: {:?}", again.writes);
                assert_eq!(again.writes[0].2[0], Value::Text("done".into()));
                assert_eq!(
                    again.writes[0].2[2],
                    Value::Integer(3),
                    "the count the replica kept"
                );
            }
        }
    }

    /// A leader that stopped half way leaves the first page applied and no status: a node's `done`
    /// over it does not cancel the rest, and the pages applied answer again.
    #[tokio::test]
    async fn x_ar2_a4_a_request_applied_in_part_is_finished_whatever_a_node_wrote() {
        let bed = RestoreBed::new();
        let queued = bed.rows(vec![bed.row("r1", 5, "queued")]);
        let stopped = bed.run(&queued, Some(1), false).await;
        assert_eq!(
            stopped.ids.len(),
            1,
            "the leader stopped after the first page"
        );
        assert!(
            stopped.writes.is_empty(),
            "no status while a proposal failed"
        );
        assert_eq!(bed.live("p/c"), 0, "setup: the last key is not back yet");
        let ran = bed.db.borrow().restore_ran("r1", PAGES_MAX);
        assert_eq!(ran, Read::Found(RestoreRan::Partly));
        // a node's word over the half-applied request
        let cancelled = bed.rows(vec![bed.row("r1", 5, "done")]);
        let finished = bed.run(&cancelled, None, false).await;
        assert_eq!(
            finished.ids.len(),
            2,
            "the pages applied answer again, the rest applies"
        );
        for k in ["p/a", "p/b", "p/c"] {
            assert_eq!(bed.live(k), 1, "{k} restored");
        }
        let ran = bed.db.borrow().restore_ran("r1", PAGES_MAX);
        assert_eq!(ran, Read::Found(RestoreRan::Whole { objects: 3 }));
    }

    /// The replica that cannot be read is no answer: nothing is proposed and nothing is written, for
    /// a queued request and for a node's word alike (K5: unknown is not "never applied").
    #[tokio::test]
    async fn x_ar2_a4_a_replica_that_cannot_be_read_runs_and_reports_nothing() {
        let bed = RestoreBed::new();
        let rows = bed.rows(vec![bed.row("r1", 5, "queued"), bed.row("r2", 5, "done")]);
        let run = bed.run(&rows, None, true).await;
        assert!(run.ids.is_empty(), "{:?}", run.ids);
        assert!(run.writes.is_empty(), "{:?}", run.writes);
        assert_eq!(bed.live("p/a"), 0);
    }

    /// A row nobody signed that says anything but `queued` is no request: no run, and no write (a
    /// refusal takes `queued` rows only, so a node cannot make the leader write at will); one that
    /// says `queued` is refused as before. A row past the answers' memory is refused only while it
    /// says `queued`.
    #[tokio::test]
    async fn x_ar2_a4_a_forged_or_old_row_with_a_node_word_is_left_alone() {
        use azlin_proto::hrana::Value;
        let bed = RestoreBed::new();
        let mut forged = bed.row("forged", 5, "done");
        forged[6] = Value::Null;
        let mut forged_queued = bed.row("forged_queued", 5, "queued");
        forged_queued[6] = Value::Null;
        let old = RESTORE_MAX_AGE.to_i64() + 10;
        let rows = bed.rows(vec![
            forged,
            forged_queued,
            bed.row("old_done", old, "done"),
            bed.row("old_queued", old, "queued"),
        ]);
        let run = bed.run(&rows, None, false).await;
        assert!(run.ids.is_empty(), "{:?}", run.ids);
        let written: Vec<&str> = run.writes.iter().map(|w| w.0.as_str()).collect();
        assert_eq!(written, ["forged_queued", "old_queued"], "{:?}", run.writes);
        assert!(run
            .writes
            .iter()
            .all(|w| w.1 == azlin_proto::restore_status::REFUSE_SQL));
    }

    /// The sweep's statement: the signed rows of the leader's blocks that do not say `queued`, made
    /// inside the window - cut on the control database's clock - newest first and no more than the
    /// cap; never another block's, never the queue's own rows, never an old one. A word no leader ends
    /// a request with (`running`, garbage) reaches back to the age after which a request is refused,
    /// so a leaderless stretch up to there still gets its rows worked; a `done`, `failed` or `refused`
    /// row does not (a rebuilt group's replica cannot tell it from a restore that ran).
    #[test]
    fn x_ar2_a4_the_sweep_reads_the_window_of_the_blocks_it_holds_and_not_the_queue() {
        let bed = RestoreBed::new();
        let hour = RESTORE_SWEEP_WINDOW.to_i64();
        let control = control_with(
            &bed,
            &[
                ("done_new", 60, "done"),
                ("refused_newer", 30, "refused"),
                ("queued_new", 20, "queued"),
                ("done_old", hour + 60, "done"),
                ("failed_old", hour + 120, "failed"),
                ("refused_old", hour + 180, "refused"),
                ("running_3h", 3 * 3_600, "running"),
                ("garbage_5h", 5 * 3_600, "cancelled"),
                (
                    "running_ancient",
                    RESTORE_MAX_AGE.to_i64() + 3_600,
                    "running",
                ),
            ],
        );
        control
            .execute(
                "insert into blocks(id, name, endpoint, box_pubkey, created_at) values (9, 'b9', 'http://y', 'k', 0)",
                [],
            )
            .unwrap();
        control
            .execute(
                "insert into buckets(name, block_id, quota_bytes, created_at) values ('other', 9, 100, 0)",
                [],
            )
            .unwrap();
        control
            .execute(
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values ('elsewhere', 'other', '', 0, ?1, 'done')",
                [bed.t - 10],
            )
            .unwrap();
        let ids = |stmt: azlin_proto::hrana::Stmt| -> Vec<String> {
            control_rows(&control, &stmt)
                .iter()
                .map(|r| rs::lossy_of(&r, "id").expect("an id"))
                .collect()
        };
        assert_eq!(
            ids(swept_restores_stmt(&[1], RESTORE_SWEEP_WINDOW, None)),
            ["refused_newer", "done_new", "running_3h", "garbage_5h"],
            "newest first; the hour for every word, the age of a refusal for a word no leader ends with; this block's"
        );
        assert_eq!(ids(queued_restores_stmt(&[1])), ["queued_new"]);
        // a page is RESTORE_SWEEP_ROWS: 250 more rows of the shape the token server writes (a signature's
        // length of garbage: SQL cannot tell it from a signature) fill it, and the next page starts after the
        // last row of this one, so nothing is read twice and nothing is left out
        let junk_sig = "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN);
        for i in 0..250 {
            control
                .execute(
                    "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values (?1, 'b', '', 0, ?2, 'done', ?3)",
                    rusqlite::params![format!("many{i}"), bed.t - 100 - i, junk_sig],
                )
                .unwrap();
        }
        let first = ids(swept_restores_stmt(&[1], RESTORE_SWEEP_WINDOW, None));
        assert_eq!(first.len(), RESTORE_SWEEP_ROWS as usize);
        let page = control_rows(
            &control,
            &swept_restores_stmt(&[1], RESTORE_SWEEP_WINDOW, None),
        );
        let after =
            SweepCursor::of(page.iter().last().expect("a full page")).expect("its position reads");
        let second = ids(swept_restores_stmt(
            &[1],
            RESTORE_SWEEP_WINDOW,
            Some(&after),
        ));
        assert_eq!(
            second.len(),
            254 - RESTORE_SWEEP_ROWS as usize,
            "the rest of the window: {second:?}"
        );
        assert!(
            second.iter().all(|id| !first.contains(id)),
            "no row on both pages: {first:?} {second:?}"
        );
        assert_eq!(
            second.last().map(String::as_str),
            Some("garbage_5h"),
            "newest first to the end"
        );
    }

    /// X-DELTA-NODE5-6: the sweep's window is the control database's, not the leader's. A leader
    /// whose clock is an hour ahead computed a lower bound at or past every request's stamp and
    /// selected nothing (the word route X-AR2-A4 closed was open again); one two days behind read a
    /// window of 49 hours and ran, on a rebuilt group, a restore that had run already. Through the
    /// loop: the queued request and the one a node put `done` on a minute ago run, the one it
    /// put `done` on two hours ago does not, whatever the leader's clock says. On the old code the
    /// ahead leader runs only the queued one and the behind one also runs `done_old`.
    #[tokio::test]
    async fn x_delta_node5_6_a_leader_s_clock_moves_no_row_in_or_out_of_the_sweep() {
        let day = 86_400;
        for (what, offset) in [
            ("on time", 0),
            ("an hour ahead", 3_600),
            ("two days behind", -2 * day),
        ] {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            queue_signed(&control, &bed, "queued_q", "p/", 30);
            queue_signed(&control, &bed, "done_new", "q/", 60);
            queue_signed(&control, &bed, "done_old", "p/", 2 * 3_600);
            for id in ["done_new", "done_old"] {
                control
                    .execute(
                        "update restore_requests set status = 'done' where id = ?1",
                        [id],
                    )
                    .unwrap();
            }
            let mut restores = RestoreLoop::default();
            let plan = restores.begin(true).expect("a leader works");
            let run = bed.pass(&control, plan, bed.t + offset).await;
            let ran = |id: &str| run.ids.contains(&RestoreBed::first_page(id));
            assert!(
                ran("queued_q"),
                "{what}: the queued request runs: {:?}",
                run.ids
            );
            assert!(
                ran("done_new"),
                "{what}: the word a node put on a minute-old request cancels nothing: {:?}",
                run.ids
            );
            assert!(
                !ran("done_old"),
                "{what}: a finished row of two hours ago is not run again: {:?}",
                run.ids
            );
        }
        // the negative control, at the same size: the window the old code cut by the leader's own
        // clock (`requested_at >= leader's now - 1 h`) selected nothing for a leader an hour ahead
        // (the minute-old request is below its lower bound) and the two-hour-old one for a leader
        // two days behind (its window was 49 hours)
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        queue_signed(&control, &bed, "done_new", "q/", 60);
        queue_signed(&control, &bed, "done_old", "p/", 2 * 3_600);
        for id in ["done_new", "done_old"] {
            control
                .execute(
                    "update restore_requests set status = 'done' where id = ?1",
                    [id],
                )
                .unwrap();
        }
        let old = |leader_clock: i64| -> Vec<String> {
            let since = leader_clock - RESTORE_SWEEP_WINDOW.to_i64();
            let stmt = azlin_proto::hrana::Stmt::new(
                "select r.* from restore_requests r join buckets b on b.name = r.bucket where r.status <> 'queued' and r.requested_at >= ? and b.block_id in (?) order by r.requested_at desc limit 200",
                vec![
                    azlin_proto::hrana::Value::Integer(since),
                    azlin_proto::hrana::Value::Integer(1),
                ],
            );
            control_rows(&control, &stmt)
                .iter()
                .map(|r| r.str("id"))
                .collect()
        };
        assert_eq!(old(bed.t), ["done_new"], "the old window on time");
        assert!(
            old(bed.t + 3_600).is_empty(),
            "the old window of a leader an hour ahead selects nothing"
        );
        assert_eq!(
            old(bed.t - 2 * day),
            ["done_new", "done_old"],
            "the old window of a leader two days behind reads a finished row of two hours ago"
        );
    }

    /// X-OFFSITE2-4: a leaderless stretch of three hours. A request a node wrote the word `running`
    /// on, or garbage, is found by the next leader's first sweep and run; the `done` one of the same
    /// age is not (the replica of a group rebuilt from an older snapshot cannot tell it from a
    /// restore that ran). A request past [`RESTORE_MAX_AGE`] is refused when it still says `queued`
    /// and never selected when it says anything else.
    #[tokio::test]
    async fn x_offsite2_4_a_leaderless_stretch_still_gets_its_rows_worked_up_to_the_max_age() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        let ancient = RESTORE_MAX_AGE.to_i64() + 3_600;
        for (id, ago, word) in [
            ("running_3h", 3 * 3_600, "running"),
            ("cancelled_3h", 3 * 3_600, "cancelled"),
            ("done_3h", 3 * 3_600, "done"),
            ("queued_3h", 3 * 3_600, "queued"),
            ("running_old", ancient, "running"),
            ("queued_old", ancient, "queued"),
        ] {
            queue_signed(&control, &bed, id, "p/", ago);
            control
                .execute(
                    "update restore_requests set status = ?1 where id = ?2",
                    rusqlite::params![word, id],
                )
                .unwrap();
        }
        // the next leader: a fresh loop, its first round sweeps
        let mut restores = RestoreLoop::default();
        let plan = restores.begin(true).expect("a leader works");
        let run = bed.pass(&control, plan, bed.t).await;
        let ran = |id: &str| run.ids.contains(&RestoreBed::first_page(id));
        for id in ["running_3h", "cancelled_3h", "queued_3h"] {
            assert!(ran(id), "{id} is worked by the next leader: {:?}", run.ids);
        }
        assert!(
            !ran("done_3h"),
            "a done row of three hours is left: {:?}",
            run.ids
        );
        assert!(!ran("running_old") && !ran("queued_old"), "{:?}", run.ids);
        // the old queued request is refused, with the sentence that says why; the old `running`
        // one is not even selected
        let refused: Vec<&(String, &'static str, Vec<azlin_proto::hrana::Value>)> = run
            .writes
            .iter()
            .filter(|w| w.1 == azlin_proto::restore_status::REFUSE_SQL)
            .collect();
        assert_eq!(refused.len(), 1, "{:?}", run.writes);
        assert_eq!(refused[0].0, "queued_old");
        match &refused[0].2[0] {
            azlin_proto::hrana::Value::Text(why) => {
                assert!(
                    why.contains("days ago") && why.contains("ask again"),
                    "{why}"
                )
            }
            other => panic!("{other:?}"),
        }
    }

    /// `restore_ran` over a replica, cell by cell: nothing, the first page, the whole chain, and a
    /// page whose answer is no restored page.
    #[test]
    fn x_ar2_a4_the_replica_says_how_far_a_request_got() {
        let bed = RestoreBed::new();
        let ran = |id: &str| bed.db.borrow().restore_ran(id, PAGES_MAX);
        assert_eq!(ran("r1"), Read::Found(RestoreRan::Not));
        let page = |after: Option<&str>, id: &str| {
            let rid = azlin_proto::raft::request_id_of(&restore_page_id(id, after));
            bed.apply(proposed(
                rid,
                RaftRequest::RestorePage {
                    bucket: "b".into(),
                    prefix: "p/".into(),
                    as_of: bed.t - 20,
                    at: bed.t,
                    after: after.map(String::from),
                    limit: 2,
                },
            ))
        };
        let first = page(None, "r1");
        assert!(
            matches!(first, RaftResponse::RestoredPage { next: Some(_), .. }),
            "{first:?}"
        );
        assert_eq!(ran("r1"), Read::Found(RestoreRan::Partly));
        page(Some("p/b"), "r1");
        assert_eq!(ran("r1"), Read::Found(RestoreRan::Whole { objects: 3 }));
        // a page that did not restore: the entry applied as another one's (its id taken)
        let rid = azlin_proto::raft::request_id_of(&restore_page_id("r2", None));
        let taken = bed.apply(proposed(
            rid,
            RaftRequest::RestorePage {
                bucket: "b".into(),
                prefix: "q/".into(),
                as_of: bed.t - 20,
                at: bed.t,
                after: None,
                limit: 2,
            },
        ));
        assert!(matches!(taken, RaftResponse::RestoredPage { .. }));
        let other = bed.apply(proposed(
            rid,
            RaftRequest::RestorePage {
                bucket: "b".into(),
                prefix: "p/".into(),
                as_of: bed.t - 20,
                at: bed.t,
                after: None,
                limit: 2,
            },
        ));
        assert!(matches!(other, RaftResponse::Error(_)), "{other:?}");
        // the stored answer is the first one: the request ran, as the first entry said
        assert!(
            matches!(ran("r2"), Read::Found(RestoreRan::Whole { .. })),
            "{:?}",
            ran("r2")
        );
        // a cap of pages shorter than the chain reads as not known to be whole
        assert_eq!(
            bed.db.borrow().restore_ran("r1", 1),
            Read::Found(RestoreRan::Partly)
        );
    }

    /// The sweep runs on the first round of a leader and then every [`RESTORE_SWEEP_EVERY`].
    #[test]
    fn x_ar2_a4_the_sweep_is_the_first_round_and_every_twentieth() {
        assert!(sweeps(0));
        assert!((1..RESTORE_SWEEP_EVERY).all(|r| !sweeps(r)));
        assert!(sweeps(RESTORE_SWEEP_EVERY));
        assert!(!sweeps(RESTORE_SWEEP_EVERY + 1));
        // the window is shorter than the answers' memory, a day before it ends
        assert!(RESTORE_SWEEP_WINDOW.get() < RESTORE_MAX_AGE.get());
    }

    // ---- X-DELTA-NODE5-1: a node token that edits a SIGNED column of a signed request ----------------

    /// `v` as a rusqlite parameter (the values the leader writes are text, integers and NULL).
    fn param(v: &azlin_proto::hrana::Value) -> rusqlite::types::Value {
        use azlin_proto::hrana::Value;
        match v {
            Value::Integer(i) => rusqlite::types::Value::Integer(*i),
            Value::Text(t) => rusqlite::types::Value::Text(t.clone()),
            Value::Blob(b) => rusqlite::types::Value::Blob(b.clone()),
            Value::Null => rusqlite::types::Value::Null,
            other => panic!("a value of {other:?}"),
        }
    }

    /// A signed request `id` of `prefix` made `ago` seconds before the bed's now, as the token server
    /// queues it (`restore_insert`), into `control`.
    fn queue_signed(
        control: &rusqlite::Connection,
        bed: &RestoreBed,
        id: &str,
        prefix: &str,
        ago: i64,
    ) {
        let insert = azlin_proto::rowsig::restore_insert(
            &bed.master,
            id,
            "b",
            prefix,
            bed.t - ago - 15,
            bed.t - ago,
        );
        control
            .execute(
                &insert.sql,
                rusqlite::params_from_iter(insert.args.iter().map(param)),
            )
            .unwrap();
    }

    /// What the control database's answers cost the leader over one or more passes: the rows of the answers that carry
    /// requests (the count statement's one row is no request), the size of the largest answer, and the answers that
    /// were errors (X-DELTA-OFFSITE5-2: the matrix asserts that no read fails and none is large).
    #[derive(Default)]
    struct Meter {
        rows: std::cell::Cell<usize>,
        largest: std::cell::Cell<usize>,
        errors: std::cell::RefCell<Vec<String>>,
        /// A statement whose text this says is answered with a transport failure (the answer was lost): the queue's, the
        /// sweep's.
        fail_when: std::cell::Cell<Option<fn(&str) -> bool>>,
    }

    impl Meter {
        fn note(&self, answer: &Result<azlin_proto::hrana::Rows, azlin_proto::hrana::HranaError>) {
            match answer {
                Ok(rows) => {
                    if rows.cols.iter().any(|c| c == "id") {
                        self.rows.set(self.rows.get() + rows.rows.len());
                    }
                    self.largest.set(self.largest.get().max(answer_bytes(rows)));
                }
                Err(e) => self.errors.borrow_mut().push(e.to_string()),
            }
        }
    }

    impl RestoreBed {
        /// One round of the production pass ([`restore_pass`]) against the control database
        /// `control`, as the loop runs it: the leader's own clock is `clock`, its statements read
        /// `control` and its writes land in it (so the next round reads what this one wrote).
        async fn pass(
            &self,
            control: &rusqlite::Connection,
            plan: RestorePlan<'_>,
            clock: i64,
        ) -> RestoreRun {
            self.pass_counting(control, plan, clock, &std::cell::Cell::new(0))
                .await
        }

        /// [`RestoreBed::pass`], adding the rows the control database's answers held to `read`: what a
        /// round cost the leader to read (X-DELTA-OFFSITE4-1).
        async fn pass_counting(
            &self,
            control: &rusqlite::Connection,
            plan: RestorePlan<'_>,
            clock: i64,
            read: &std::cell::Cell<usize>,
        ) -> RestoreRun {
            let meter = Meter::default();
            let run = self.pass_metered(control, plan, clock, &meter).await;
            read.set(read.get() + meter.rows.get());
            run
        }

        /// [`RestoreBed::pass`] with every answer of the control database measured ([`Meter`]).
        async fn pass_metered(
            &self,
            control: &rusqlite::Connection,
            plan: RestorePlan<'_>,
            clock: i64,
            meter: &Meter,
        ) -> RestoreRun {
            use std::cell::RefCell;
            let buckets = vec!["b".to_string(), "b2".to_string()];
            let ids = RefCell::new(Vec::new());
            let writes = RefCell::new(Vec::new());
            restore_pass(
                plan,
                &[1],
                |stmt| {
                    let answer = match meter.fail_when.get() {
                        Some(fail) if fail(&stmt.sql) => {
                            Err(azlin_proto::hrana::HranaError::Transport(
                                "injected: the control database did not answer".into(),
                            ))
                        }
                        _ => control_query(control, &stmt),
                    };
                    meter.note(&answer);
                    std::future::ready(answer)
                },
                || {
                    std::future::ready(RestoreRound {
                        buckets: &buckets,
                        trust: &self.trust,
                        overlap: 0,
                        speaks: true,
                        t: clock,
                        page_keys: 2,
                    })
                },
                |req, rid| {
                    ids.borrow_mut().push(rid);
                    std::future::ready(Ok(self.apply(proposed(rid, req))))
                },
                |sql, values, id| {
                    control
                        .execute(sql, rusqlite::params_from_iter(values.iter().map(param)))
                        .unwrap();
                    writes.borrow_mut().push((id, sql, values));
                    std::future::ready(())
                },
                |id| std::future::ready(self.db.borrow().restore_ran(&id, PAGES_MAX)),
            )
            .await;
            RestoreRun {
                ids: ids.into_inner(),
                writes: writes.into_inner(),
            }
        }
    }

    /// A control database as the token server leaves it: block 1 with the buckets `b` and `b2`
    /// and, signed, the honest request `ok` (prefix `p/`) and the request `r1` (prefix `q/`).
    fn two_signed_requests(bed: &RestoreBed) -> rusqlite::Connection {
        let control = control_with(bed, &[]);
        control
            .execute(
                "insert into buckets(name, block_id, quota_bytes, created_at) values ('b2', 1, 100, 0)",
                [],
            )
            .unwrap();
        queue_signed(&control, bed, "ok", "p/", 6);
        queue_signed(&control, bed, "r1", "q/", 5);
        control
    }

    /// The events of kind `restore` this thread logged since its last `tap()` that name request
    /// `id` (the tap is off again after this; start it again before the next look).
    fn told(id: &str) -> Vec<String> {
        crate::util::logging::tapped()
            .into_iter()
            .filter(|e| {
                (e.kind == "restore" || e.kind == "restore_altered")
                    && e.message.contains(&format!("restore {id}:"))
            })
            .map(|e| e.message)
            .collect()
    }

    /// What a node token can do to a signed, queued request: each statement is a node's own SQL
    /// (it holds all four verbs on the table). All of them leave the row verifying NOTHING (REVIEW28
    /// X-DELTA-NODE5-1: the signed columns are id, bucket, prefix, as_of and requested_at, and the
    /// signature), and all but the two signature-only edits write a word that makes the row look finished.
    /// The signature edited to `AAAA` is of no signature's length: the sweep reads no such row
    /// (X-DELTA-OFFSITE4-1), the other signature edit keeps the length.
    const TAMPERS: [(&str, &str); 7] = [
        (
            "as_of and the word",
            "update restore_requests set as_of = as_of + 1, status = 'done' where id = 'r1'",
        ),
        (
            "the signature only",
            "update restore_requests set sig = 'AAAA' where id = 'r1'",
        ),
        (
            "the prefix and the word",
            "update restore_requests set prefix = 'p/', status = 'done' where id = 'r1'",
        ),
        (
            "the bucket and the word",
            "update restore_requests set bucket = 'b2', status = 'done' where id = 'r1'",
        ),
        (
            "requested_at and the word",
            "update restore_requests set requested_at = requested_at + 1, status = 'done' where id = 'r1'",
        ),
        (
            "the signature of the other request",
            "update restore_requests set status = 'done', sig = (select sig from restore_requests where id = 'ok') where id = 'r1'",
        ),
        (
            "the signature only, of the right length",
            "update restore_requests set sig = (case when substr(sig, 1, 1) = 'A' then 'B' else 'A' end) || substr(sig, 2) where id = 'r1'",
        ),
    ];

    /// X-DELTA-NODE5-1 through the loop the leader runs: a node token's SQL against a really signed,
    /// queued request. The edited request is NOT run - not for its old values, which nobody knows any
    /// more, not for the edited ones - the honest request beside it is, and the operator is told once:
    /// a row that says `done` by an event of the pass that finds it, one that still says `queued`
    /// (only the signature was edited) by the refusal the leader writes, and the sweep that finds
    /// that refusal again says nothing more; a leader that took over tells again, once, the row its
    /// sweep reads (a signature of no signature's length is read by none: the refusal told it,
    /// X-DELTA-OFFSITE4-1). On the old code the row is dropped without a word: the first assertion
    /// about the events fails (`left` is empty) for every tamper that writes a word.
    #[tokio::test]
    async fn x_delta_node5_1_an_edited_signed_request_is_not_run_and_is_told_once() {
        for (what, tamper) in TAMPERS {
            let bed = RestoreBed::new();
            let control = two_signed_requests(&bed);
            control.execute(tamper, []).unwrap();
            crate::util::logging::tap();
            let mut restores = RestoreLoop::default();
            let plan = restores.begin(true).expect("a leader works");
            let run = bed.pass(&control, plan, bed.t).await;
            let left = told("r1");
            assert_eq!(
                left.len(),
                1,
                "{what}: the operator is told once, in the pass that finds it: {left:?} {:?}",
                run.writes
            );
            assert!(
                !run.ids.contains(&RestoreBed::first_page("r1")),
                "{what}: the edited request was proposed: {:?}",
                run.ids
            );
            assert!(
                run.ids.contains(&RestoreBed::first_page("ok")),
                "{what}: the honest request beside it runs: {:?}",
                run.ids
            );
            assert_eq!(
                bed.live("q/x"),
                0,
                "{what}: the prefix of the old values is back"
            );
            assert_eq!(bed.live("p/a"), 1, "{what}: the honest request ran");
            // an hour of sweeps says nothing more about it
            crate::util::logging::tap();
            for _ in 0..(60 * RESTORE_SWEEP_EVERY) {
                let plan = restores.begin(true).expect("a leader works");
                bed.pass(&control, plan, bed.t).await;
            }
            let more = told("r1");
            assert!(
                more.is_empty(),
                "{what}: told again by a later sweep: {more:?}"
            );
            // a leader that took over finds the same row and tells it again, once - the row the sweep reads.
            // A signature of no signature's length is read by no sweep (X-DELTA-OFFSITE4-1: junk costs the
            // leader nothing): the refusal told it, and the customer's poll says it was altered
            let read: bool = control
                .query_row(
                    &format!(
                        "select {} from restore_requests where id = 'r1'",
                        azlin_proto::restore_status::sig_shape_sql("sig")
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(restores.begin(false).is_none());
            crate::util::logging::tap();
            let plan = restores.begin(true).expect("a leader works");
            bed.pass(&control, plan, bed.t).await;
            let again = told("r1");
            assert_eq!(
                again.len(),
                usize::from(read),
                "{what}: the new leader tells once the row its sweep reads: {again:?}"
            );
            assert_eq!(bed.live("q/x"), 0, "{what}: still not run");
        }
    }

    /// The row a node edited that still says `done` is told in words that name what happened: the
    /// row does not verify, and the customer has to ask again.
    #[tokio::test]
    async fn x_delta_node5_1_the_event_names_the_request_and_what_to_do() {
        let bed = RestoreBed::new();
        let control = two_signed_requests(&bed);
        control.execute(TAMPERS[0].1, []).unwrap();
        crate::util::logging::tap();
        let mut restores = RestoreLoop::default();
        let plan = restores.begin(true).expect("a leader works");
        bed.pass(&control, plan, bed.t).await;
        let left = told("r1");
        assert_eq!(left.len(), 1, "{left:?}");
        assert!(
            left[0].contains("does not verify")
                && left[0].contains("\"done\"")
                && left[0].contains("ask again"),
            "{left:?}"
        );
    }

    /// The control of the test above: the same two requests, nobody edits anything. Both run, nothing
    /// is told, and the row a node put `done` on (word only, signature intact) is still restored as
    /// before (X-AR2-A4).
    #[tokio::test]
    async fn x_delta_node5_1_unedited_requests_run_and_say_nothing() {
        let bed = RestoreBed::new();
        let control = two_signed_requests(&bed);
        control
            .execute(
                "update restore_requests set status = 'done' where id = 'r1'",
                [],
            )
            .unwrap();
        crate::util::logging::tap();
        let mut restores = RestoreLoop::default();
        let plan = restores.begin(true).expect("a leader works");
        let run = bed.pass(&control, plan, bed.t).await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("ok")),
            "{:?}",
            run.ids
        );
        assert!(
            run.ids.contains(&RestoreBed::first_page("r1")),
            "a word alone cancels nothing: {:?}",
            run.ids
        );
        assert_eq!(bed.live("q/x"), 1);
        assert_eq!(bed.live("p/a"), 1);
        // the word of a row nothing applied is told as before; nothing says a row does not verify
        let all = told("r1");
        assert!(
            all.iter().all(|e| !e.contains("does not verify")),
            "a row that verifies is no altered one: {all:?}"
        );
    }

    // ---- X-DELTA-OFFSITE4-7: the telling of an altered row is a page ------------------------------------

    /// The pages the REAL watcher opens from one event of `kind` told by node 1 an hour ago.
    fn pages_of(kind: &str) -> Vec<String> {
        use azlin_proto::alerts::{evaluate, Alert};
        use azlin_proto::hrana::{Rows, Value};
        let now = 1_800_000_000i64;
        let rows = |cols: &[&str], data: Vec<Vec<Value>>| Rows {
            cols: cols.iter().map(|c| c.to_string()).collect(),
            rows: data,
            ..Default::default()
        };
        let tables = azlin_proto::watcher::Tables {
            blocks: rows(
                &[
                    "id",
                    "name",
                    "endpoint",
                    "box_pubkey",
                    "k",
                    "m",
                    "created_at",
                ],
                vec![azlin_proto::args![
                    1i64,
                    "b1",
                    "https://b1.example",
                    "pk",
                    2i64,
                    1i64,
                    now - 90 * 86_400
                ]],
            ),
            nodes: rows(
                &[
                    "id",
                    "block_id",
                    "slot",
                    "name",
                    "cluster_addr",
                    "datacenter",
                    "created_at",
                ],
                vec![azlin_proto::args![
                    1i64,
                    1i64,
                    0i64,
                    "n1",
                    "203.0.113.9:7000",
                    "DC-A",
                    now - 30 * 86_400
                ]],
            ),
            events: rows(
                &["node_id", "kind", "at"],
                vec![azlin_proto::args![1i64, kind, now - 600]],
            ),
            ..Default::default()
        };
        let facts = azlin_proto::watcher::facts_from(
            &tables,
            now,
            azlin_proto::units::Secs::new(120),
            Some(now + 3 * 86_400),
        );
        evaluate(&facts).iter().map(Alert::key).collect()
    }

    /// X-DELTA-OFFSITE4-7: a compromised storage node edits fifty customers' pending requests; the leader
    /// found each row not to verify and said so as an Info event no rule read, among the completions, and
    /// nobody was paged. Through `RestoreLoop::begin` + `restore_pass` over a control database where a node
    /// token edited a signed request: the leader's telling is the paged kind `restore_altered` (the one a
    /// queued row's refusal and a finished row's telling both use) and the REAL watcher opens
    /// `restore-altered:n1` from it; a completion stays an Info event of the kind `restore`, which opens
    /// nothing. On the old code the telling is of the kind `restore`: the first assertion (the kind of the
    /// telling) fails.
    #[tokio::test]
    async fn x_delta_offsite4_7_a_node_tokens_edit_of_a_customers_request_opens_a_page() {
        use azlin_proto::events::{EventClass, EventKind};
        // a word on a row the signature covers differently, and the signature only: the finished row's telling and
        // the queued row's refusal
        for (what, tamper) in [TAMPERS[0], TAMPERS[1]] {
            let bed = RestoreBed::new();
            let control = two_signed_requests(&bed);
            control.execute(tamper, []).unwrap();
            crate::util::logging::tap();
            let mut restores = RestoreLoop::default();
            let plan = restores.begin(true).expect("a leader works");
            bed.pass(&control, plan, bed.t).await;
            let said = crate::util::logging::tapped();
            let told: Vec<_> = said
                .iter()
                .filter(|e| e.message.contains("restore r1:"))
                .collect();
            assert!(
                !told.is_empty() && told.iter().all(|e| e.kind == "restore_altered"),
                "{what}: the telling of an altered row is the paged kind: {told:?}"
            );
            let kind = EventKind::parse("restore_altered").expect("the kind exists");
            assert_eq!(kind.class(), EventClass::Paged);
            assert!(
                pages_of(&told[0].kind).contains(&"restore-altered:n1".to_string()),
                "{what}: the real watcher opens the page from what the loop wrote"
            );
            // the honest request beside it ran: its completion is an Info event and opens no page
            let done: Vec<_> = said
                .iter()
                .filter(|e| e.message.contains("restore ok:"))
                .collect();
            assert!(
                !done.is_empty() && done.iter().all(|e| e.kind == "restore"),
                "{what}: a completion keeps the kind `restore`: {done:?}"
            );
            assert!(
                !pages_of("restore")
                    .iter()
                    .any(|k| k.starts_with("restore-altered")),
                "{what}: a completion opens no altered-row page"
            );
        }
    }

    // ---- X-AR3-N6: a leader whose control database lacks the restore queue's table --------------------

    /// X-AR3-N6: the leader read a missing `restore_requests` table as "nothing queued" with
    /// `msg.contains("no such table")` and said nothing, so customers' restores went unrun with no page.
    /// Through the production pass over a control database without the table: no request is worked and
    /// nothing is written (a missing table is no empty queue), and the leader says so as a PAGED event
    /// (`schema_behind`) at its first round and again every [`SCHEMA_SAY_EVERY`] rounds - not every three
    /// seconds; the REAL consumer (`watcher::facts_from`, `alerts::evaluate`) opens `schema-behind:n1` from
    /// the event the pass produced; when the table is back the spell is over and the next absence says so
    /// at once. On the old code the pass is silent: the first assertion about the events fails (0 of 2).
    #[tokio::test]
    async fn x_ar3_n6_a_leader_whose_control_database_lacks_the_restore_table_says_so_and_pages() {
        use azlin_proto::alerts::{evaluate, Alert};
        use azlin_proto::events::{EventClass, EventKind};
        use azlin_proto::hrana::{Rows, Value};
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        queue_signed(&control, &bed, "waits", "p/", 30);
        control
            .execute_batch("alter table restore_requests rename to restore_requests_gone;")
            .unwrap();
        crate::util::logging::tap();
        let mut restores = RestoreLoop::default();
        for _ in 0..=SCHEMA_SAY_EVERY {
            let plan = restores.begin(true).expect("a leader works");
            let run = bed.pass(&control, plan, bed.t).await;
            assert!(
                run.ids.is_empty() && run.writes.is_empty(),
                "a missing table is no empty queue and nothing is worked: {:?} {:?}",
                run.ids,
                run.writes
            );
        }
        let said: Vec<_> = crate::util::logging::tapped()
            .into_iter()
            .filter(|e| e.kind == "schema_behind")
            .collect();
        assert_eq!(
            said.len(),
            2,
            "told at the first round and an hour later, never every round: {said:?}"
        );
        assert!(
            said[0].message.contains("restore_requests")
                && said[0].message.contains("azctl schema apply"),
            "{said:?}"
        );
        // a paged kind, and the watcher's reader opens a page from what the pass produced
        let kind = EventKind::parse("schema_behind").expect("the kind exists");
        assert_eq!(kind.class(), EventClass::Paged);
        let now = bed.t;
        let rows = |cols: &[&str], data: Vec<Vec<Value>>| Rows {
            cols: cols.iter().map(|c| c.to_string()).collect(),
            rows: data,
            ..Default::default()
        };
        let tables = azlin_proto::watcher::Tables {
            blocks: rows(
                &[
                    "id",
                    "name",
                    "endpoint",
                    "box_pubkey",
                    "k",
                    "m",
                    "created_at",
                ],
                vec![azlin_proto::args![
                    1i64,
                    "b1",
                    "https://b1.example",
                    "pk",
                    2i64,
                    1i64,
                    now - 90 * 86_400
                ]],
            ),
            nodes: rows(
                &[
                    "id",
                    "block_id",
                    "slot",
                    "name",
                    "cluster_addr",
                    "datacenter",
                    "created_at",
                ],
                vec![azlin_proto::args![
                    1i64,
                    1i64,
                    0i64,
                    "n1",
                    "203.0.113.9:7000",
                    "DC-A",
                    now - 30 * 86_400
                ]],
            ),
            events: rows(
                &["node_id", "kind", "at"],
                vec![azlin_proto::args![1i64, kind.as_str(), now - 600]],
            ),
            ..Default::default()
        };
        let facts = azlin_proto::watcher::facts_from(
            &tables,
            now,
            azlin_proto::units::Secs::new(120),
            Some(now + 3 * 86_400),
        );
        let pages: Vec<String> = evaluate(&facts).iter().map(Alert::key).collect();
        assert!(
            pages.contains(&"schema-behind:n1".to_string()),
            "the event pages: {pages:?}"
        );
        // the table is back: the request is worked, and the next absence says so at once
        control
            .execute_batch("alter table restore_requests_gone rename to restore_requests;")
            .unwrap();
        let plan = restores.begin(true).expect("a leader works");
        let run = bed.pass(&control, plan, bed.t).await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("waits")),
            "{:?}",
            run.ids
        );
        control
            .execute_batch("alter table restore_requests rename to restore_requests_gone;")
            .unwrap();
        crate::util::logging::tap();
        let plan = restores.begin(true).expect("a leader works");
        bed.pass(&control, plan, bed.t).await;
        let again: Vec<_> = crate::util::logging::tapped()
            .into_iter()
            .filter(|e| e.kind == "schema_behind")
            .collect();
        assert_eq!(again.len(), 1, "a new spell says so at once: {again:?}");
    }

    // ---- X-DELTA-NODE5-13 (a): the loop's query phase and cadence, entered through the loop ------------

    /// The pass reads the queue and, on a sweep, the signed rows whose word is not `queued`, and works
    /// BOTH: the sweep's rows join the queue's and never replace them. Mutant by hand: the merge
    /// `Ok(Some(r)) => rows = Some(r)` (the sweep overwrites the queue) leaves the queued request
    /// unrun and the first assertion red.
    #[tokio::test]
    async fn x_delta_node5_13_the_sweeps_rows_join_the_queues_rows() {
        let bed = RestoreBed::new();
        let control = two_signed_requests(&bed);
        // `ok` still says queued; a node put `done` on r1
        control
            .execute(
                "update restore_requests set status = 'done' where id = 'r1'",
                [],
            )
            .unwrap();
        let mut restores = RestoreLoop::default();
        let plan = restores.begin(true).expect("a leader works");
        assert!(plan.sweep, "the first round sweeps");
        let run = bed.pass(&control, plan, bed.t).await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("ok")),
            "the queued request is worked on a sweeping round: {:?}",
            run.ids
        );
        assert!(
            run.ids.contains(&RestoreBed::first_page("r1")),
            "and the request a node put to done: {:?}",
            run.ids
        );
        assert_eq!(bed.live("p/a"), 1);
        assert_eq!(bed.live("q/x"), 1);
    }

    /// The loop's cadence as the production loop decides it: a leader's first round sweeps and every
    /// twentieth after it, a round that is not a sweep reads the queue alone (the word a node put on
    /// a request waits for the sweep), and a node that stops leading starts over (its first round as
    /// leader sweeps at once). Mutants by hand: `sweeps(rounds)` -> `false` (the first assertion:
    /// the request a node put to done is not restored in the first round), the reset dropped (the
    /// last: no sweep after the leader came back).
    #[tokio::test]
    async fn x_delta_node5_13_the_loop_sweeps_on_its_first_round_and_every_twentieth_and_starts_over(
    ) {
        let bed = RestoreBed::new();
        let control = two_signed_requests(&bed);
        control
            .execute(
                "update restore_requests set status = 'done' where id = 'r1'",
                [],
            )
            .unwrap();
        let mut restores = RestoreLoop::default();
        let plan = restores.begin(true).expect("a leader works");
        let first = bed.pass(&control, plan, bed.t).await;
        assert!(
            first.ids.contains(&RestoreBed::first_page("r1")),
            "the first round of a leader sweeps: the request a node put to done is restored: {:?}",
            first.ids
        );
        // the nineteen rounds after it read the queue alone: a request a node put to done in the
        // meantime waits for the next sweep
        queue_signed(&control, &bed, "late", "q/", 4);
        control
            .execute(
                "update restore_requests set status = 'done' where id = 'late'",
                [],
            )
            .unwrap();
        for round in 1..RESTORE_SWEEP_EVERY {
            let plan = restores.begin(true).expect("a leader works");
            assert!(!plan.sweep, "round {round} reads the queue alone");
            let run = bed.pass(&control, plan, bed.t).await;
            assert!(
                !run.ids.contains(&RestoreBed::first_page("late")),
                "round {round} read a row the queue does not hold"
            );
        }
        let plan = restores.begin(true).expect("a leader works");
        assert!(plan.sweep, "the twentieth round sweeps");
        let run = bed.pass(&control, plan, bed.t).await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("late")),
            "the sweep finds what the queue could not: {:?}",
            run.ids
        );
        // two more rounds, so the count does not stand on a sweep when the node stops leading
        for _ in 0..2 {
            let plan = restores.begin(true).expect("a leader works");
            assert!(!plan.sweep);
            bed.pass(&control, plan, bed.t).await;
        }
        // a node that is no leader works nothing, and its next round as leader sweeps at once
        for _ in 0..3 {
            assert!(restores.begin(false).is_none());
        }
        control
            .execute(
                "update restore_requests set status = 'done' where id = 'r1'",
                [],
            )
            .unwrap();
        queue_signed(&control, &bed, "after", "q/", 3);
        control
            .execute(
                "update restore_requests set status = 'done' where id = 'after'",
                [],
            )
            .unwrap();
        let plan = restores.begin(true).expect("a leader works");
        assert!(plan.sweep, "a leader that took over sweeps at once");
        let run = bed.pass(&control, plan, bed.t).await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("after")),
            "{:?}",
            run.ids
        );
    }

    // ---- X-DELTA-OFFSITE4-1: a sweep a node token cannot blind, and a busy leader's reach ----------------

    /// A row a node token wrote into `restore_requests` (it holds all four verbs on the table): the
    /// stamp, word and `sig` as the test gives them, SQLite keeps any value in any column. It asks for
    /// the prefix `q/`, so a restore that ran for it would show: `bed.live("q/x")` is 1 then.
    fn junk_row(
        control: &rusqlite::Connection,
        id: &str,
        stamp: rusqlite::types::Value,
        word: &str,
        sig: rusqlite::types::Value,
    ) {
        control
            .execute(
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values (?1, 'b', 'q/', 0, ?2, ?3, ?4)",
                rusqlite::params![id, stamp, word, sig],
            )
            .unwrap();
    }

    /// A really signed request `id` (prefix `p/`) made `ago` seconds before the bed's now that a node token
    /// then put to `done` before any leader worked it: a word edit leaves the five signed columns intact, so
    /// the row verifies (X-AR2-A4).
    fn signed_then_done(control: &rusqlite::Connection, bed: &RestoreBed, id: &str, ago: i64) {
        queue_signed(control, bed, id, "p/", ago);
        control
            .execute(
                "update restore_requests set status = 'done' where id = ?1",
                [id],
            )
            .unwrap();
    }

    /// A signature's length of text no generation signed.
    fn junk_sig() -> String {
        "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN)
    }

    /// Junk row number `i` of the shape `shape` (the names are [`JUNK_SHAPES`]), made by a node token while
    /// the bed's now is `t`: a (stamp, signature) that no real request of the token server has. Each of the
    /// first six sorts before every real request in a newest-first read, or cannot be checked at all.
    fn junk_of(shape: usize, i: usize, t: i64) -> (rusqlite::types::Value, rusqlite::types::Value) {
        use rusqlite::types::Value::{Blob, Integer, Null, Text};
        let newer = Integer(t - 1 - (i as i64 % 100));
        match shape {
            0 => (Text("z".into()), Text(junk_sig())),
            1 => (Integer(9_000_000_000_000), Text(junk_sig())),
            2 => (newer, Null),
            3 => (newer, Text(junk_sig()[1..].to_string())),
            4 => (newer, Blob(vec![0; azlin_proto::keys::ed::SIG_B64_LEN])),
            5 => (Integer(t + 600), Text(junk_sig())),
            _ => (newer, Text(junk_sig())),
        }
    }

    /// The first six shapes of [`junk_of`] SQL keeps out of the sweep; the seventh has the shape the
    /// token server writes and SQL cannot tell it from a real row.
    const JUNK_SHAPES: [&str; 7] = [
        "a text stamp",
        "a stamp far in the future",
        "no signature",
        "a signature one character short",
        "a blob of a signature's length",
        "a stamp ten minutes ahead of the database's clock",
        "a well-formed row (an integer stamp in the window and a signature's length of garbage)",
    ];

    /// The control database's rows `junk_of` made, each as the word the review's scenario used.
    fn plant_junk(control: &rusqlite::Connection, bed: &RestoreBed, shape: usize, n: usize) {
        for i in 0..n {
            let (stamp, sig) = junk_of(shape, i, bed.t);
            junk_row(control, &format!("junk{shape}_{i:05}"), stamp, "x", sig);
        }
    }

    /// The rounds of a leader's loop between two sweeps, begun at `now` and not run: nothing is queued.
    fn skip_to_the_next_sweep(restores: &mut RestoreLoop, now: Instant) {
        for _ in 1..RESTORE_SWEEP_EVERY {
            let plan = restores.begin_at(true, now).expect("a leader works");
            assert!(!plan.sweep);
        }
    }

    /// Sweep number `n` of a leader that began leading at `base` and sweeps every minute: the rounds
    /// before it are skipped (the first sweep is the leader's first round), then its plan.
    fn sweep_round(restores: &mut RestoreLoop, base: Instant, n: u64) -> RestorePlan<'_> {
        let at = base + Duration::from_secs(60 * n);
        if n > 0 {
            skip_to_the_next_sweep(restores, at);
        }
        let plan = restores.begin_at(true, at).expect("a leader works");
        assert!(plan.sweep);
        plan
    }

    /// X-DELTA-OFFSITE4-1 (a): the sweep read the newest 200 rows that do not say `queued`, ordered by a
    /// stamp a node token writes. A token that inserted 200 rows of the right kind (a text stamp, which
    /// SQLite sorts after every number; a stamp in the far future; a row without a signature or with a
    /// short one, newer than any real request) filled the page, and the customer's signed request that
    /// the same token then put to `done` was never read again: it never ran, and the poll said `done`.
    /// Through the loop the leader runs, for every shape: the real request under 250 junk rows is worked
    /// in the first sweep, and no junk row is ever run. On the old statement the first assertion fails
    /// for the first shape ("a text stamp": the page held 200 junk rows and not the request).
    #[tokio::test]
    async fn x_delta_offsite4_1_a_signed_request_edited_to_done_is_worked_under_junk_of_every_shape(
    ) {
        for (shape, what) in JUNK_SHAPES.iter().enumerate() {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            signed_then_done(&control, &bed, "r_real", 600);
            plant_junk(&control, &bed, shape, 250);
            let mut restores = RestoreLoop::default();
            let plan = restores.begin(true).expect("a leader works");
            let run = bed.pass(&control, plan, bed.t).await;
            assert!(
                run.ids.contains(&RestoreBed::first_page("r_real")),
                "{what}: the signed request a node put to done under 250 junk rows is worked: {} proposals",
                run.ids.len()
            );
            assert_eq!(bed.live("p/a"), 1, "{what}: the request's prefix is back");
            assert_eq!(bed.live("q/x"), 0, "{what}: no junk row is ever run");
        }
    }

    /// The control of the test above, at the same size: the same 250 junk rows over an UNEDITED signed
    /// request that waits in the queue. The queue's own statement never read the junk, the request runs,
    /// and the leader's `leader_next` truth table is untouched: once it ran the row says `done`, and a
    /// sweep that selects it again - in the window, under the junk - proposes nothing.
    #[tokio::test]
    async fn x_delta_offsite4_1_an_unedited_request_under_junk_runs_once_and_is_never_run_again() {
        for (shape, what) in JUNK_SHAPES.iter().enumerate() {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            queue_signed(&control, &bed, "r_real", "p/", 600);
            plant_junk(&control, &bed, shape, 250);
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            let first = {
                let plan = restores.begin_at(true, base).expect("a leader works");
                bed.pass(&control, plan, bed.t).await
            };
            assert!(
                first.ids.contains(&RestoreBed::first_page("r_real")),
                "{what}: the queued request runs: {:?}",
                first.ids
            );
            assert_eq!(bed.live("p/a"), 1);
            // the leader wrote `done`; three more sweeps find that row among the junk and run nothing
            for n in 1..=3 {
                skip_to_the_next_sweep(&mut restores, base + Duration::from_secs(60 * n));
                let plan = restores
                    .begin_at(true, base + Duration::from_secs(60 * n))
                    .expect("a leader works");
                assert!(plan.sweep);
                let again = bed.pass(&control, plan, bed.t).await;
                assert!(
                    again.ids.is_empty(),
                    "{what}: sweep {n} proposed a request that ran: {:?}",
                    again.ids
                );
            }
            assert_eq!(bed.live("q/x"), 0, "{what}: no junk row is ever run");
        }
    }

    /// X-DELTA-OFFSITE4-1 (a), the statement: only the shape the token server writes is selected. The real
    /// request, a well-formed junk row and a stamp two minutes ahead (a Worker's clock a little fast: inside
    /// the five minutes) come back; every other shape does not.
    #[test]
    fn x_delta_offsite4_1_the_sweep_selects_only_the_shape_the_token_server_writes() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_real", 600);
        for (shape, _) in JUNK_SHAPES.iter().enumerate() {
            plant_junk(&control, &bed, shape, 1);
        }
        let near = "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values ('near', 'b', 'q/', 0, ?1, 'done', ?2)";
        control
            .execute(near, rusqlite::params![bed.t + 120, junk_sig()])
            .unwrap();
        let ids: Vec<String> = control_rows(
            &control,
            &swept_restores_stmt(&[1], RESTORE_SWEEP_WINDOW, None),
        )
        .iter()
        .map(|r| rs::lossy_of(&r, "id").expect("an id"))
        .collect();
        assert_eq!(
            ids,
            ["near", "junk6_00000", "r_real"],
            "newest first: a stamp a little ahead, the well-formed row, the request"
        );
    }

    /// X-DELTA-OFFSITE4-1 (a), the budget: 1,300 well-formed junk rows, all newer than the real request, are
    /// rows SQL cannot keep out. One sweep reads RESTORE_SWEEP_PAGES pages and no more however many there
    /// are; the pass goes on from where it stopped at the next sweep and reaches the request (the cursor
    /// wraps around when the window has been read to its end, so the sweep after starts at the top
    /// again); and what is said about the junk is a few lines and one event, not 1,000 a sweep. On the
    /// old statement there is one page: the request is never read (first assertion: 200 rows read, not
    /// 1,000).
    #[tokio::test]
    async fn x_delta_offsite4_1_well_formed_junk_costs_a_bounded_read_a_sweep_and_hides_nothing() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_real", 600);
        plant_junk(&control, &bed, 6, 1_300);
        let budget = (RESTORE_SWEEP_PAGES * RESTORE_SWEEP_ROWS) as usize;
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        // the first sweep: one budget of rows, no more, and the request is not yet reached
        crate::util::logging::tap();
        let read = std::cell::Cell::new(0);
        let plan = sweep_round(&mut restores, base, 0);
        let one = bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(
            read.get(),
            budget,
            "a sweep reads RESTORE_SWEEP_PAGES pages of junk and stops"
        );
        assert!(
            !one.ids.contains(&RestoreBed::first_page("r_real")),
            "the request is 1,301st: not yet reached"
        );
        assert!(restores.memory.pass.is_some(), "the pass goes on");
        let said = crate::util::logging::tapped();
        let single = said
            .iter()
            .filter(|e| e.kind == "restore_altered" && e.message.starts_with("restore junk6_"))
            .count();
        assert_eq!(
            single, RESTORE_TELL_MAX,
            "{budget} rows that do not verify are told {RESTORE_TELL_MAX} by name"
        );
        let summary: Vec<&str> = said
            .iter()
            .filter(|e| e.kind == "restore_altered" && e.message.starts_with("restore: "))
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(summary.len(), 1, "and the rest in one event: {summary:?}");
        assert!(
            summary[0].contains(&format!("{} more rows", budget - RESTORE_TELL_MAX)),
            "{summary:?}"
        );
        // the next sweep goes on from the cursor: 300 junk rows and the request, then the window's end
        read.set(0);
        let plan = sweep_round(&mut restores, base, 1);
        let two = bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(
            read.get(),
            301,
            "the rest of the window: 300 junk rows and the request"
        );
        assert!(
            two.ids.contains(&RestoreBed::first_page("r_real")),
            "the second sweep reaches the request: {:?}",
            two.ids
        );
        assert_eq!(bed.live("p/a"), 1);
        assert_eq!(bed.live("q/x"), 0, "no junk row is ever run");
        assert!(restores.memory.pass.is_none(), "the pass is over");
        // the cursor wrapped around: the third sweep reads from the top, and the work does not grow
        read.set(0);
        let plan = sweep_round(&mut restores, base, 2);
        let three = bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(
            read.get(),
            budget,
            "a new pass: one budget again, never more"
        );
        assert!(three.ids.is_empty(), "{:?}", three.ids);
    }

    /// X-DELTA-OFFSITE4-1 (b): a leader inside one large restore does not sweep for as long as it
    /// works. A request a node put to `done` in the first hour of a three-hour restore left the
    /// one-hour window unworked. The leader that has led without a break since its last sweep reaches
    /// back the hour plus the time since it, so the same request is found and run. On the old window
    /// (the hour) it is two hours old and never selected: the first assertion fails.
    #[tokio::test]
    async fn x_delta_offsite4_1_a_leader_that_worked_one_restore_for_three_hours_finds_the_row_edited_in_hour_one(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let first = restores.begin_at(true, base).expect("a leader works");
        assert!(first.sweep);
        bed.pass(&control, first, bed.t).await;
        // one large restore keeps the loop for three hours; in its first hour a node token put a
        // customer's signed request to `done`, and it is two hours old when the leader looks again
        signed_then_done(&control, &bed, "r_hour_one", 2 * 3_600);
        let after = base + Duration::from_secs(3 * 3_600);
        for _ in 1..RESTORE_SWEEP_EVERY {
            let plan = restores.begin_at(true, after).expect("a leader works");
            assert!(
                !plan.sweep,
                "the rounds between sweeps read the queue alone"
            );
            let run = bed.pass(&control, plan, bed.t).await;
            assert!(run.ids.is_empty(), "{:?}", run.ids);
        }
        let plan = restores.begin_at(true, after).expect("a leader works");
        assert!(plan.sweep);
        let run = bed.pass(&control, plan, bed.t).await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("r_hour_one")),
            "the leader that was busy for three hours finds the request edited in hour one: {:?}",
            run.ids
        );
        assert_eq!(bed.live("p/a"), 1);
        // and the leader wrote how it ended, once
        let done: Vec<_> = run.writes.iter().filter(|w| w.0 == "r_hour_one").collect();
        assert_eq!(done.len(), 1, "{:?}", run.writes);
    }

    /// X-DELTA-OFFSITE4-1 (b), the controls: a leader that has just taken over, or whose stint was broken,
    /// reaches back the hour as before. A `done` row of two hours is NOT run: the replica of a group
    /// rebuilt since cannot tell it from a restore that ran, and running it again rolls the prefix back
    /// a second time (1d13c6e97). Only an unbroken stint knows it holds every answer.
    #[tokio::test]
    async fn x_delta_offsite4_1_a_leader_that_just_took_over_does_not_run_a_done_row_older_than_an_hour(
    ) {
        let three_hours = Duration::from_secs(3 * 3_600);
        for (what, stint) in [
            ("a leader that has just taken over", false),
            ("a leader that stopped leading and took over again", true),
        ] {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            if stint {
                let first = restores.begin_at(true, base).expect("a leader works");
                bed.pass(&control, first, bed.t).await;
                assert!(restores.begin_at(false, base + three_hours / 2).is_none());
            }
            signed_then_done(&control, &bed, "r_two_hours", 2 * 3_600);
            let plan = restores
                .begin_at(true, base + three_hours)
                .expect("a leader works");
            assert!(plan.sweep, "the first round of a leader sweeps");
            let run = bed.pass(&control, plan, bed.t).await;
            assert!(
                run.ids.is_empty() && run.writes.is_empty(),
                "{what}: a done row of two hours is not run: {:?} {:?}",
                run.ids,
                run.writes
            );
            assert_eq!(bed.live("p/a"), 0, "{what}");
        }
    }

    /// X-DELTA-OFFSITE4-1 (b), the limits of the reach: it stops at RESTORE_MAX_AGE, the age after which a
    /// request is refused anyway and the replica's answers may be gone, however long the leader was
    /// away; inside it a request that RAN is never run again, whatever the row says now.
    #[tokio::test]
    async fn x_delta_offsite4_1_the_reach_stops_at_the_max_age_and_a_restore_that_ran_is_never_run_again(
    ) {
        let hour = 3_600;
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        queue_signed(&control, &bed, "ran_before", "q/", 2 * hour);
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        // the first round works the queued request, as a leader does
        let plan = restores.begin_at(true, base).expect("a leader works");
        let first = bed.pass(&control, plan, bed.t).await;
        assert!(first.ids.contains(&RestoreBed::first_page("ran_before")));
        assert_eq!(bed.live("q/x"), 1);
        // a month later: two requests a node put to done, one just inside the max age and one just
        // outside it, and the one that ran, whose row says `done` since the leader wrote it
        signed_then_done(&control, &bed, "inside", RESTORE_MAX_AGE.to_i64() - hour);
        signed_then_done(&control, &bed, "outside", RESTORE_MAX_AGE.to_i64() + hour);
        let month = base + Duration::from_secs(30 * 86_400);
        skip_to_the_next_sweep(&mut restores, month);
        let plan = restores.begin_at(true, month).expect("a leader works");
        assert!(plan.sweep);
        let run = bed.pass(&control, plan, bed.t).await;
        let ran = |id: &str| run.ids.contains(&RestoreBed::first_page(id));
        assert!(
            ran("inside"),
            "inside the max age the reach is as far as the gap: {:?}",
            run.ids
        );
        assert!(!ran("outside"), "never past the max age: {:?}", run.ids);
        assert!(
            !ran("ran_before"),
            "a restore that ran is never run again: {:?}",
            run.ids
        );
    }

    /// X-DELTA-OFFSITE4-1, the cells: the leader changes in the middle of a pass (its memory goes, the next
    /// leader starts from the top and at the hour), and a restore that finishes while the sweep reads
    /// its row is told and not run again.
    #[tokio::test]
    async fn x_delta_offsite4_1_a_leader_that_changes_in_the_middle_of_a_pass_starts_the_next_from_the_top(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_real", 600);
        plant_junk(&control, &bed, 6, 1_300);
        let budget = (RESTORE_SWEEP_PAGES * RESTORE_SWEEP_ROWS) as usize;
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let read = std::cell::Cell::new(0);
        let plan = restores.begin_at(true, base).expect("a leader works");
        bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(read.get(), budget);
        assert!(restores.memory.pass.is_some(), "mid-pass");
        // it stops leading: the pass is gone with the memory
        assert!(restores
            .begin_at(false, base + Duration::from_secs(30))
            .is_none());
        assert!(restores.memory.pass.is_none() && restores.memory.last_sweep.is_none());
        // the next leader reads from the top: the same 1,000 rows again, not the rest of the window
        read.set(0);
        let plan = restores
            .begin_at(true, base + Duration::from_secs(60))
            .expect("a leader works");
        assert!(plan.sweep);
        let run = bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(read.get(), budget, "from the top: one budget again");
        assert!(
            !run.ids.contains(&RestoreBed::first_page("r_real")),
            "a pass that went on from the old cursor would have reached the request"
        );
    }

    /// X-DELTA-OFFSITE4-1, the cell: the schema is applied between two sweeps. A leader whose pass stood at
    /// a cursor finds the table gone (a database behind this release): it works nothing and says so; when
    /// the table is back after longer than a sweep's pause the pass starts again from the top, with the
    /// longer reach.
    #[tokio::test]
    async fn x_delta_offsite4_1_the_schema_applied_between_two_sweeps_starts_a_new_pass() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        plant_junk(&control, &bed, 6, 1_300);
        let budget = (RESTORE_SWEEP_PAGES * RESTORE_SWEEP_ROWS) as usize;
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let read = std::cell::Cell::new(0);
        let plan = restores.begin_at(true, base).expect("a leader works");
        bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(read.get(), budget);
        control
            .execute_batch("alter table restore_requests rename to restore_requests_gone;")
            .unwrap();
        crate::util::logging::tap();
        let plan = sweep_round(&mut restores, base, 3);
        let run = bed.pass(&control, plan, bed.t).await;
        assert!(run.ids.is_empty() && run.writes.is_empty());
        let behind = crate::util::logging::tapped()
            .into_iter()
            .filter(|e| e.kind == "schema_behind")
            .count();
        assert_eq!(behind, 1, "a database behind this release says so");
        control
            .execute_batch("alter table restore_requests_gone rename to restore_requests;")
            .unwrap();
        read.set(0);
        let plan = sweep_round(&mut restores, base, 4);
        bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(
            read.get(),
            budget,
            "the pass starts again from the top (the old cursor was a pause of minutes ago)"
        );
    }

    /// X-DELTA-OFFSITE4-1, the clock cell: the extended reach is cut on the control database's clock, never
    /// the leader's. A leader whose own clock is an hour ahead, on time, or two days behind selects the
    /// same rows: the request of two hours is run, the one of five hours (outside the four-hour reach of
    /// a three-hour gap) is not.
    #[tokio::test]
    async fn x_delta_offsite4_1_the_extended_reach_is_the_databases_whatever_the_leaders_clock_says(
    ) {
        let day = 86_400;
        for (what, offset) in [
            ("on time", 0),
            ("an hour ahead", 3_600),
            ("two days behind", -2 * day),
        ] {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            let plan = restores.begin_at(true, base).expect("a leader works");
            bed.pass(&control, plan, bed.t + offset).await;
            signed_then_done(&control, &bed, "two_hours", 2 * 3_600);
            signed_then_done(&control, &bed, "five_hours", 5 * 3_600);
            let after = base + Duration::from_secs(3 * 3_600);
            skip_to_the_next_sweep(&mut restores, after);
            let plan = restores.begin_at(true, after).expect("a leader works");
            let run = bed.pass(&control, plan, bed.t + offset).await;
            let ran = |id: &str| run.ids.contains(&RestoreBed::first_page(id));
            assert!(ran("two_hours"), "{what}: {:?}", run.ids);
            assert!(!ran("five_hours"), "{what}: {:?}", run.ids);
        }
    }

    /// X-DELTA-OFFSITE4-1, what is said: a window of junk is told by name only up to RESTORE_TELL_MAX rows
    /// a round and in one event for the rest, and a row told is not told again by a later sweep (the
    /// next sweep names the next rows).
    #[tokio::test]
    async fn x_delta_offsite4_1_junk_is_told_a_few_by_name_and_the_rest_in_one_event() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        plant_junk(&control, &bed, 6, 300);
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let mut named: Vec<Vec<String>> = Vec::new();
        let mut summaries = Vec::new();
        for n in 0..2u64 {
            crate::util::logging::tap();
            let plan = sweep_round(&mut restores, base, n);
            bed.pass(&control, plan, bed.t).await;
            let said = crate::util::logging::tapped();
            named.push(
                said.iter()
                    .filter(|e| {
                        e.kind == "restore_altered" && e.message.starts_with("restore junk6_")
                    })
                    .map(|e| e.message.split(':').next().unwrap_or("").to_string())
                    .collect(),
            );
            summaries.push(
                said.iter()
                    .filter(|e| e.kind == "restore_altered" && e.message.starts_with("restore: "))
                    .count(),
            );
        }
        assert_eq!(named[0].len(), RESTORE_TELL_MAX, "{named:?}");
        assert_eq!(named[1].len(), RESTORE_TELL_MAX, "{named:?}");
        assert!(
            named[1].iter().all(|id| !named[0].contains(id)),
            "a row told is not told again: {named:?}"
        );
        assert_eq!(summaries, [1, 1], "one event for the rest of each sweep");
    }
    // ---- X-DELTA-OFFSITE5: the adversarial shape matrix, through the loop the leader runs -----------------

    use azlin_proto::restore_matrix as matrix;

    /// The most bytes any one answer of the control database may hold for the leader in the matrix: a page of 200 rows of
    /// the seven bounded columns is about 115 KB for a request of the usual size, which is what the matrix's junk is (the
    /// worst text the shape allows has a test of its own).
    const ANSWER_MAX: usize = 400_000;

    /// A value of the kit as SQLite stores it.
    fn to_sql(v: &azlin_proto::hrana::Value) -> rusqlite::types::Value {
        use azlin_proto::hrana::Value;
        match v {
            Value::Null => rusqlite::types::Value::Null,
            Value::Integer(i) => rusqlite::types::Value::Integer(*i),
            Value::Float(f) => rusqlite::types::Value::Real(*f),
            Value::Text(t) => rusqlite::types::Value::Text(t.clone()),
            Value::Blob(b) => rusqlite::types::Value::Blob(b.clone()),
        }
    }

    /// Plants the junk rows of `shape` into `control`, `small` of a shape of small values and `fat` of one with a megabyte in
    /// each, in the roles the shape allows (a primary key holds one empty id, so such a shape plants one row): how many
    /// rows the table took. A shape the table's own `not null` refuses plants none, and that is asserted.
    fn plant_shape(
        control: &rusqlite::Connection,
        shape: &matrix::Shape,
        tag: usize,
        w: &matrix::World,
        small: usize,
        fat: usize,
    ) -> usize {
        let roles: &[matrix::Role] = if shape.most == usize::MAX {
            &[matrix::Role::Sweep, matrix::Role::Queue]
        } else {
            &[matrix::Role::Sweep]
        };
        let mut planted = 0;
        for role in roles {
            for i in 0..shape.count(small, fat) {
                let v = shape.row(tag, *role, i, w);
                match control.execute(
                    &shape.insert_sql(),
                    rusqlite::params_from_iter(v.iter().map(to_sql)),
                ) {
                    Ok(_) => planted += 1,
                    Err(e) => {
                        assert!(
                            shape.refused,
                            "{}: the table refused a row it should keep: {e}",
                            shape.name
                        );
                        return planted;
                    }
                }
            }
        }
        assert!(
            !shape.refused,
            "{}: the table's `not null` must refuse this shape",
            shape.name
        );
        planted
    }

    /// The request id a `restore_altered` event names (`restore <id>: ...`): none for one that names no request
    /// (the summaries start `restore:` or `restore requests:`); an empty id would be `restore : ...`.
    fn id_named(message: &str) -> Option<String> {
        let rest = message.strip_prefix("restore ")?;
        let (id, _) = rest.split_once(':')?;
        (id != "requests").then(|| id.to_string())
    }

    /// What the leader's loop did over a control database holding a matrix of junk, a request a node token put to
    /// `done` (`r_edited`, prefix `p/`) and one still queued (`r_queued`).
    struct MatrixRun {
        /// The round (from 0) in which each legitimate request was proposed.
        edited_ran_at: Option<usize>,
        queued_ran_at: Option<usize>,
        /// A junk row's prefix (`q/`) came back: a junk row was run.
        junk_ran: bool,
        meter: Meter,
        /// Per round, the ids the `restore_altered` events of the round name.
        named: Vec<Vec<String>>,
        /// Every event, with the round it was said in.
        events: Vec<(usize, crate::util::logging::Event)>,
        /// Rows the table took, and how many of them are queued rows the queue can read (it refuses [`RESTORE_WINDOW`] a
        /// round: X-AR1-23).
        planted: usize,
        queue_junk: usize,
        /// The writes that refused a queued row by the bytes of its id ([`REFUSE_BYTES_SQL`]).
        bytes_refusals: usize,
    }

    /// Plants every shape of `shapes` (`small` rows of a shape of small values, `fat` of a fat one, in the sweep's role and
    /// the queue's), beside the two legitimate requests, and runs the leader's loop `rounds` rounds three seconds apart
    /// (the first round and every twentieth sweep), at least as many as the queue needs to refuse the junk it can read.
    async fn matrix_run(
        shapes: &[(usize, matrix::Shape)],
        small: usize,
        fat: usize,
        rounds: usize,
    ) -> MatrixRun {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        let w = matrix::World {
            bucket: "b".into(),
            now: UnixSecs::new(bed.t),
            request_at: UnixSecs::new(bed.t - 600),
        };
        // the request a node token put to `done` (a word edit keeps the five signed columns), and one still queued
        signed_then_done(&control, &bed, "r_edited", 600);
        queue_signed(&control, &bed, "r_queued", "p/", 30);
        let mut planted = 0;
        for (tag, shape) in shapes {
            planted += plant_shape(&control, shape, *tag, &w, small, fat);
        }
        let readable: i64 = control
            .query_row(
                &format!(
                    "select count(*) from restore_requests r where r.status = 'queued' and {}",
                    azlin_proto::restore_status::signed_shape_sql("r")
                ),
                [],
                |r| r.get(0),
            )
            .expect("the count of queued rows the queue can read");
        let queue_junk = usize::try_from(readable).unwrap_or(0).saturating_sub(1);
        let rounds = rounds.max(queue_junk.div_ceil(RESTORE_WINDOW as usize) + 3);
        let meter = Meter::default();
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let (mut edited_ran_at, mut queued_ran_at) = (None, None);
        let (mut named, mut events) = (Vec::new(), Vec::new());
        let mut bytes_refusals = 0;
        for round in 0..rounds {
            crate::util::logging::tap();
            let plan = restores
                .begin_at(true, base + Duration::from_secs(3 * round as u64))
                .expect("a leader works");
            let run = bed.pass_metered(&control, plan, bed.t, &meter).await;
            bytes_refusals += run
                .writes
                .iter()
                .filter(|w| w.1 == REFUSE_BYTES_SQL)
                .count();
            if edited_ran_at.is_none() && run.ids.contains(&RestoreBed::first_page("r_edited")) {
                edited_ran_at = Some(round);
            }
            if queued_ran_at.is_none() && run.ids.contains(&RestoreBed::first_page("r_queued")) {
                queued_ran_at = Some(round);
            }
            let said = crate::util::logging::tapped();
            named.push(
                said.iter()
                    .filter(|e| e.kind == "restore_altered")
                    .filter_map(|e| id_named(&e.message))
                    .collect(),
            );
            events.extend(said.into_iter().map(|e| (round, e)));
        }
        MatrixRun {
            edited_ran_at,
            queued_ran_at,
            junk_ran: bed.live("q/x") == 1,
            meter,
            named,
            events,
            planted,
            queue_junk,
            bytes_refusals,
        }
    }

    /// The properties of the brief's matrix, for one run: (a) the sweep works the request a node edited, in a sweep before
    /// round `first_sweeps`; (b) the queue runs the queued one, within the rounds it needs to refuse the junk it can
    /// read; no junk row runs; (d) no read of the control database failed and none was larger than [`ANSWER_MAX`]; (e) what
    /// the leader tells it tells once, never by an empty id, never more than the cap a round, and never about a request
    /// that verifies. Returns the events that tell the rows no read can select (one count, never an id).
    fn check_matrix_run(what: &str, run: &MatrixRun, first_sweeps: usize) -> usize {
        assert!(
            run.edited_ran_at.is_some_and(|at| at < first_sweeps),
            "{what}: (a) the signed request a node put to done is worked by a sweep before round {first_sweeps}: {:?}",
            run.edited_ran_at
        );
        let bound = run.queue_junk.div_ceil(RESTORE_WINDOW as usize);
        assert!(
            run.queued_ran_at.is_some_and(|at| at <= bound),
            "{what}: (b) the queued request runs within {bound} rounds (the junk the queue can read is refused {RESTORE_WINDOW} a round): {:?}",
            run.queued_ran_at
        );
        assert!(!run.junk_ran, "{what}: no junk row ran");
        assert!(
            run.meter.errors.borrow().is_empty(),
            "{what}: (d) a read of the control database failed: {:?}",
            run.meter.errors.borrow().first()
        );
        assert!(
            run.meter.largest.get() <= ANSWER_MAX,
            "{what}: (d) an answer of {} bytes",
            run.meter.largest.get()
        );
        let all: Vec<&String> = run.named.iter().flatten().collect();
        assert!(
            all.iter().all(|id| !id.is_empty()),
            "{what}: (e) a telling names an empty id: {:?}",
            run.events
                .iter()
                .find(|(_, e)| e.message.starts_with("restore :"))
        );
        for (round, names) in run.named.iter().enumerate() {
            assert!(
                names.len() <= 3 * RESTORE_TELL_MAX,
                "{what}: (e) round {round} names {} requests",
                names.len()
            );
        }
        let mut seen = std::collections::BTreeSet::new();
        for id in &all {
            assert!(seen.insert(id.as_str()), "{what}: (e) {id} is told twice");
        }
        assert!(
            !seen.contains("r_edited") && !seen.contains("r_queued"),
            "{what}: (e) a request that verifies is told as one that does not"
        );
        run.events
            .iter()
            .filter(|(_, e)| {
                e.kind == "restore_altered" && e.message.contains("have a shape no request")
            })
            .count()
    }

    /// The control database's own storage rules, once: a primary key holds one empty id, many NULLs, and the table's `not
    /// null` refuses a NULL in five columns - the matrix's claims about each shape are what the table does.
    #[test]
    fn x_delta_offsite5_the_table_keeps_every_shape_the_matrix_says_and_refuses_the_five_nulls() {
        let bed = RestoreBed::new();
        let w = matrix::World {
            bucket: "b".into(),
            now: UnixSecs::new(bed.t),
            request_at: UnixSecs::new(bed.t - 600),
        };
        for (tag, shape) in matrix::shapes().iter().enumerate() {
            let control = control_with(&bed, &[]);
            let planted = plant_shape(&control, shape, tag, &w, 3, 1);
            assert_eq!(planted == 0, shape.refused, "{}", shape.name);
        }
    }

    /// X-DELTA-OFFSITE5-1, -2: the shape in SQL and the strict read in Rust are ONE definition. For a row of every shape
    /// of the matrix the statement's verdict of the five signed columns, its verdict of the whole shape (a signature's length
    /// besides), what [`Request::of_row`] and [`sig_of`] make of the columns the leader selects, and what the kit says of the
    /// shape agree. A SQL that kept a row out and a read that took it (or the other way round) is how a BLOB prefix, which
    /// the lenient read took for the signed `""` of a whole-drive request, would reach a verdict nobody asked for.
    #[test]
    fn x_delta_offsite5_the_sql_shape_and_the_strict_read_agree_on_every_shape() {
        let bed = RestoreBed::new();
        let w = matrix::World {
            bucket: "b".into(),
            now: UnixSecs::new(bed.t),
            request_at: UnixSecs::new(bed.t - 600),
        };
        for (tag, shape) in matrix::shapes().iter().enumerate() {
            if shape.refused {
                continue;
            }
            let control = control_with(&bed, &[]);
            assert!(plant_shape(&control, shape, tag, &w, 1, 1) >= 1);
            let stmt = azlin_proto::hrana::Stmt::new(
                format!(
                    "select {} as signed_ok, {} as whole_ok, {} from restore_requests r",
                    azlin_proto::restore_status::signed_shape_sql("r"),
                    azlin_proto::restore_status::request_shape_sql("r"),
                    azlin_proto::restore_status::leader_columns_sql("r")
                ),
                vec![],
            );
            let rows = control_rows(&control, &stmt);
            assert!(!rows.rows.is_empty(), "{}", shape.name);
            for row in rows.iter() {
                let signed_sql = row.i64("signed_ok") == 1;
                let whole_sql = row.i64("whole_ok") == 1;
                let read = Request::of_row(&row);
                let sig88 =
                    sig_of(&row).is_some_and(|s| s.len() == azlin_proto::keys::ed::SIG_B64_LEN);
                // SQL cannot state that a text is UTF-8: where the odd value is bytes that are none, in a column the reads hold,
                // the Rust read is the stricter one (X-DELTA-OFFSITE6-6), and only there
                let utf8_id =
                    !(shape.not_utf8 && matches!(shape.column, "id" | "bucket" | "prefix"));
                let utf8_sig = !(shape.not_utf8 && shape.column == "sig");
                assert_eq!(
                    signed_sql && utf8_id,
                    read.is_some(),
                    "{}: SQL and Rust read the five signed columns alike",
                    shape.name
                );
                assert_eq!(
                    whole_sql && utf8_id && utf8_sig,
                    read.is_some() && sig88,
                    "{}: SQL and Rust read the whole shape alike",
                    shape.name
                );
                assert_eq!(
                    signed_sql, shape.signed_ok,
                    "{}: the kit's claim",
                    shape.name
                );
                assert_eq!(
                    whole_sql,
                    shape.well_formed(),
                    "{}: the kit's claim",
                    shape.name
                );
                // what is selected is small, whatever the table holds: the hex of at most 1,024 bytes
                for v in row.values {
                    if let azlin_proto::hrana::Value::Text(t) = v {
                        assert!(
                            t.len() <= 2_100,
                            "{}: a selected text of {} bytes",
                            shape.name,
                            t.len()
                        );
                    }
                }
            }
        }
    }

    /// X-DELTA-OFFSITE5-1, -2 (the matrix, shape by shape): beside 250 junk rows of each storage shape of each column - a
    /// BLOB or a NULL id, an empty one, a megabyte, a REAL or `9e999` or a text or a far-future stamp, a megabyte in a
    /// text column, a signature of 88 bytes and a megabyte behind a NUL, a word of a megabyte, a BLOB in the report - a
    /// request that a node token put to `done` and one still queued: (a) the sweep works the first, (b) the queue the second,
    /// (d) no read fails or is large, (e) what is told is told once and never by an empty id. On the old code the first
    /// shape that fails is "an empty id" ... and the first fat one, "an id of 1 MiB": the page that holds ten of them is an
    /// answer the control database refuses, and the sweep stops silently.
    #[tokio::test]
    async fn x_delta_offsite5_1_a_signed_request_edited_to_done_and_a_queued_one_run_under_junk_of_every_shape(
    ) {
        for (tag, shape) in matrix::shapes().iter().enumerate() {
            let run = matrix_run(&[(tag, *shape)], matrix::ROWS, matrix::FAT_ROWS, 22).await;
            if shape.refused {
                assert_eq!(run.planted, 0, "{}", shape.name);
            }
            let said = check_matrix_run(shape.name, &run, 1);
            // the rows no read of the leader can select are told ONCE, by their number: for a shape that is not a request
            // of the token server's (and that names a bucket of the leader's block), never an id
            let selects_none = !shape.refused
                && shape.column != "bucket"
                && (!shape.signed_ok || !shape.sig_ok || shape.ahead);
            assert_eq!(
                said,
                usize::from(selects_none),
                "{}: told once by a count, for the rows of a shape no read selects",
                shape.name
            );
            // bytes that are no UTF-8 in the id or the prefix pass the shape in SQL (which cannot state UTF-8) and are no
            // request to the strict read: counted and told by their number, never by an id (X-DELTA-OFFSITE6-6)
            let unreadable = shape.not_utf8 && matches!(shape.column, "id" | "prefix");
            let told = run
                .events
                .iter()
                .filter(|(_, e)| {
                    e.kind == "restore_altered" && e.message.contains("did not read as a request")
                })
                .count();
            assert_eq!(
                told > 0,
                unreadable,
                "{}: the rows that do not read as a request are told by their number",
                shape.name
            );
        }
    }

    /// The whole matrix at once: every shape in one table (8 rows of a shape of small values, one of a fat one), the two
    /// legitimate requests below all of it. The same five properties; the request a node edited is reached within the first
    /// passes (the junk a sweep reads is bounded at a thousand rows a sweep, and the junk of the queue is refused twenty a
    /// round, X-AR1-23).
    #[tokio::test]
    async fn x_delta_offsite5_1_the_whole_matrix_in_one_table_hides_nothing_and_fails_no_read() {
        let all: Vec<(usize, matrix::Shape)> = matrix::shapes().into_iter().enumerate().collect();
        let run = matrix_run(&all, 8, 1, 70).await;
        assert!(run.planted > 400, "{} rows planted", run.planted);
        let said = check_matrix_run("the whole matrix", &run, 61);
        assert_eq!(
            said, 1,
            "the rows no read selects are told once for the stint, not once a sweep"
        );
    }

    /// X-DELTA-OFFSITE5-1 (a), the review's scenario: 200 BLOB ids at the very stamp of a signed request a node token put to
    /// `done`. SQLite sorts a BLOB after every text, so the junk comes first in the sweep's newest-first read; the page
    /// boundary fell on a BLOB row, the cursor read its id as `""`, and the next page asked for ids below `""` at that stamp:
    /// the request was skipped, in every pass, for the price of 200 INSERTs (run on SQLite 3.43.2). Through the loop the leader
    /// runs: the request is worked in the first sweep and the junk is told by a count, never as `""`.
    #[tokio::test]
    async fn x_delta_offsite5_1_200_blob_ids_at_the_requests_stamp_do_not_hide_it() {
        let all = matrix::shapes();
        let at = all
            .iter()
            .position(|s| s.name == "a BLOB id at the request's stamp")
            .expect("the shape");
        let shape = *all.get(at).expect("the shape");
        let run = matrix_run(&[(at, shape)], 200, matrix::FAT_ROWS, 3).await;
        assert_eq!(
            run.edited_ran_at,
            Some(0),
            "the request is worked in the first sweep, 200 BLOB ids at its stamp above it"
        );
        assert!(run.named.iter().flatten().all(|id| !id.is_empty()));
        assert_eq!(check_matrix_run("200 BLOB ids", &run, 1), 1);
    }

    /// X-DELTA-OFFSITE5-1 (b), the review's scenario: 20 queued rows with a NULL id, a small stamp and a bucket of the
    /// block. The queue (oldest 20) returned them every round, `check_row` failed, and the refusal `where id = ''` matched
    /// no row, so they stayed for good and no request behind them was ever read - with twenty events a round. Now SQL keeps
    /// them out: the queued request runs in the first round, the junk is told once by a count.
    #[tokio::test]
    async fn x_delta_offsite5_1_twenty_null_id_queued_rows_do_not_starve_the_queue() {
        let all = matrix::shapes();
        let at = all
            .iter()
            .position(|s| s.name == "a NULL id")
            .expect("the shape");
        let shape = *all.get(at).expect("the shape");
        let run = matrix_run(&[(at, shape)], 20, 1, 3).await;
        assert_eq!(
            run.queued_ran_at,
            Some(0),
            "the queued request runs in the first round, 20 NULL-id queued rows before it"
        );
        assert_eq!(run.queue_junk, 0, "the queue can read none of them");
        assert!(run.named.iter().flatten().all(|id| !id.is_empty()));
        assert_eq!(check_matrix_run("20 NULL ids", &run, 1), 1);
    }

    /// X-DELTA-OFFSITE6-6 (b), the queue's twin of the review's scenario above: 20 queued rows with an id that is no UTF-8,
    /// a small stamp and a bucket of the block. SQL cannot state UTF-8, so such a row passes the shape: the queue returned
    /// them every round, no statement can name their id (a refusal `where id = ?` has no text to bind), and they stayed in
    /// the window of twenty for good with the request behind them. Now each is refused by the bytes of its id, written only while
    /// it still says queued: the queued request runs in the second round, the twenty are told in one event by their number.
    #[tokio::test]
    async fn x_delta_offsite6_6_twenty_queued_rows_with_an_id_that_is_no_utf8_do_not_starve_the_queue(
    ) {
        let all = matrix::shapes();
        let at = all
            .iter()
            .position(|s| s.name == "an id that is no UTF-8")
            .expect("the shape");
        let shape = *all.get(at).expect("the shape");
        let run = matrix_run(&[(at, shape)], 20, 1, 3).await;
        assert_eq!(run.queue_junk, 20, "SQL cannot keep them out of the queue");
        assert_eq!(
            run.bytes_refusals, 20,
            "each is refused by the bytes of its id, once"
        );
        assert!(
            run.queued_ran_at.is_some_and(|round| round <= 1),
            "the queued request runs in the second round at the latest: {:?}",
            run.queued_ran_at
        );
        assert!(run.named.iter().flatten().all(|id| !id.is_empty()));
        check_matrix_run("20 ids that are no UTF-8", &run, 1);
    }

    /// X-DELTA-OFFSITE6-6 (a), the sweep's twin: 200 rows with an id that is no UTF-8 at the very stamp of a signed request a
    /// node token put to `done`. The cursor of the sweep stands on the hex of the id (a cursor on the text of an id that is no
    /// UTF-8 is a cursor nobody can write, and the `rowid` is a key a node token renumbers: X-DELTA-OFFSITE7-1): the request is
    /// worked in the first sweep.
    #[tokio::test]
    async fn x_delta_offsite6_6_200_ids_that_are_no_utf8_at_the_requests_stamp_do_not_hide_it() {
        let all = matrix::shapes();
        let at = all
            .iter()
            .position(|s| s.name == "an id that is no UTF-8, at the request's stamp")
            .expect("the shape");
        let shape = *all.get(at).expect("the shape");
        let run = matrix_run(&[(at, shape)], 200, matrix::FAT_ROWS, 3).await;
        assert_eq!(
            run.edited_ran_at,
            Some(0),
            "the request is worked in the first sweep, 200 ids that are no UTF-8 at its stamp above it"
        );
        check_matrix_run("200 ids that are no UTF-8", &run, 1);
    }

    /// The refusal by the bytes of the id is conditional as the others are: only a row that still says `queued` takes it,
    /// never an end and never another word (X-DELTA-OFFSITE6-6). And it names the ROW and no number (X-DELTA-OFFSITE7-1):
    /// the same write bound to the id of a row a node token renumbered meanwhile refuses that row and no other, a row whose id
    /// is the same bytes stored as a BLOB is not it, and an id that is no UTF-8 is named by its bytes. On the code it replaces
    /// (`where rowid = ?`) the swap case refuses the signed request that took the number: the second block's first assertion.
    #[test]
    fn x_delta_offsite6_6_the_refusal_by_the_bytes_of_the_id_takes_a_queued_row_only() {
        use azlin_proto::restore_status::REFUSE_BYTES_SQL;
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        let refuse = |id: &[u8]| {
            control
                .execute(
                    REFUSE_BYTES_SQL,
                    rusqlite::params!["refused: x", id.to_vec()],
                )
                .unwrap()
        };
        for (id, word) in [
            ("w_queued", "queued"),
            ("w_running", "running"),
            ("w_done", "done"),
            ("w_failed", "failed"),
            ("w_refused", "refused"),
            ("w_garbage", "cancelled"),
        ] {
            queue_signed(&control, &bed, id, "p/", 600);
            control
                .execute(
                    "update restore_requests set status = ?1 where id = ?2",
                    rusqlite::params![word, id],
                )
                .unwrap();
            assert_eq!(
                refuse(id.as_bytes()),
                usize::from(word == "queued"),
                "{word}: written only for a row that says queued"
            );
        }
        // the row, not a number: a signed queued request and a junk row trade their `rowid`s between the leader's read of the
        // junk row and its write; the refusal of the junk row's id lands on the junk row alone
        queue_signed(&control, &bed, "r_signed", "p/", 600);
        control
            .execute(
                &format!(
                    "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig, rowid) values ('zz_junk', 'b', 'q/', 0, {}, 'queued', '{}', 4000)",
                    bed.t - 600,
                    junk_sig()
                ),
                [],
            )
            .unwrap();
        let number_of = |id: &str| -> i64 {
            control
                .query_row(
                    "select rowid from restore_requests where id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let junk_number = number_of("zz_junk");
        // the swap a node token makes: the signed request takes the number the leader read for the junk row
        control
            .execute_batch(&format!(
                "update restore_requests set rowid = 5000 where id = 'zz_junk'; update restore_requests set rowid = {junk_number} where id = 'r_signed';"
            ))
            .unwrap();
        assert_eq!(number_of("r_signed"), junk_number);
        assert_eq!(refuse(b"zz_junk"), 1, "the junk row is refused");
        let word = |id: &str| -> String {
            control
                .query_row(
                    "select status from restore_requests where id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(word("zz_junk"), "refused");
        assert_eq!(
            word("r_signed"),
            "queued",
            "the signed request that took the number is untouched"
        );
        // the same bytes as a BLOB id are another value: no refusal for it
        control
            .execute(
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (x'6162', 'b', 'q/', 0, 1, 'queued')",
                [],
            )
            .unwrap();
        assert_eq!(refuse(b"ab"), 0, "a BLOB id is no text id");
        // an id that is no UTF-8 is named by its bytes
        control
            .execute(
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (cast(x'fffe3031' as text), 'b', 'q/', 0, 1, 'queued')",
                [],
            )
            .unwrap();
        assert_eq!(refuse(&[0xFF, 0xFE, b'0', b'1']), 1);
        assert_eq!(
            refuse(&[0xFF, 0xFE, b'0', b'1']),
            0,
            "once: it says refused now"
        );
    }

    /// X-DELTA-OFFSITE5-2, the review's scenario: ten rows of a megabyte each above the request. `select r.*` of a page that
    /// holds them is an answer above the control database's 10,000,000 bytes (the test client answers sqld's error), the sweep
    /// stopped at that page for good and the request below was never run, with an Info event a minute. The seven columns the
    /// leader uses are bounded, and the report columns are not selected at all.
    #[tokio::test]
    async fn x_delta_offsite5_2_ten_rows_of_a_megabyte_do_not_fail_the_page() {
        for name in [
            "an error of 1 MiB",
            "a prefix of 1 MiB",
            "an id of 1 MiB",
            "a signature of 1 MiB",
            "a word of 1 MiB",
        ] {
            let all = matrix::shapes();
            let at = all.iter().position(|s| s.name == name).expect("the shape");
            let shape = *all.get(at).expect("the shape");
            let run = matrix_run(&[(at, shape)], matrix::ROWS, 10, 3).await;
            assert!(
                run.meter.errors.borrow().is_empty(),
                "{name}: ten rows of a megabyte fail a read: {:?}",
                run.meter.errors.borrow().first()
            );
            assert_eq!(run.edited_ran_at, Some(0), "{name}: the request is worked");
            assert!(run.meter.largest.get() <= ANSWER_MAX, "{name}");
        }
    }

    /// X-DELTA-OFFSITE5-2, the largest page the shape allows, measured: 250 rows whose id, prefix, status and signature are as
    /// long as the shape lets them be and made of NULs (which the control database's JSON would write as six bytes each; a
    /// text is selected as the hex of its bytes, two each whatever they are: X-DELTA-OFFSITE6-6; the bucket is the one the join
    /// needs). 200 of them are one page of the sweep: about 0.53 MB, a nineteenth of the 10,000,000 bytes the control database
    /// answers, whatever a node token stored - and the request below them is still worked in the first sweep. This is the
    /// figure the allowance in `authority.rs` and the doc of `leader_columns_sql` state.
    #[tokio::test]
    async fn x_delta_offsite5_2_the_largest_page_the_shape_allows_is_far_below_the_limit() {
        use azlin_proto::hrana::Value;
        use azlin_proto::restore_status as status;
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_edited", 600);
        for i in 0..250usize {
            let row = [
                Value::Text(format!("{i:05}{}", "\0".repeat(status::ID_MAX - 5))),
                Value::Text("b".into()),
                Value::Text("\0".repeat(status::PREFIX_MAX)),
                Value::Integer(0),
                Value::Integer(bed.t - 500),
                // as long as a status is read: a word that is none of the five
                Value::Text("\0".repeat(status::STATUS_MAX)),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Text("\0".repeat(azlin_proto::keys::ed::SIG_B64_LEN)),
            ];
            control
                .execute(
                    "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects, error, sig) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    rusqlite::params_from_iter(row.iter().map(to_sql)),
                )
                .expect("the table keeps a row of any text");
        }
        let meter = Meter::default();
        let mut restores = RestoreLoop::default();
        let plan = restores
            .begin_at(true, Instant::now())
            .expect("a leader works");
        let run = bed.pass_metered(&control, plan, bed.t, &meter).await;
        assert!(
            meter.errors.borrow().is_empty(),
            "a read failed: {:?}",
            meter.errors.borrow().first()
        );
        let limit = azlin_proto::release::SQLD_MAX_RESPONSE_BYTES.to_usize();
        let largest = meter.largest.get();
        assert!(
            (400_000..=limit / 10).contains(&largest),
            "the worst page is above 400 KB (the test fills it) and a tenth of the limit at most: {largest} bytes"
        );
        assert!(
            run.ids.contains(&RestoreBed::first_page("r_edited")),
            "the request a node put to done is worked under the worst page"
        );
    }

    /// X-DELTA-OFFSITE5-2: a value the client refuses. `done_at = 9e999` is a REAL infinity in an INTEGER column; the
    /// control database writes it as JSON `null` and `try_from_json` refuses it: ONE row failed the page (`Protocol`, "a
    /// value that does not read"). The report columns are not selected, so no such value reaches the client from them; a
    /// REAL stamp or `as_of` is out of the shape in SQL and never selected either.
    #[tokio::test]
    async fn x_delta_offsite5_2_a_value_the_client_refuses_does_not_fail_the_page() {
        for name in [
            "an infinite done_at (9e999)",
            "an infinite objects (9e999)",
            "an infinite stamp (9e999)",
            "an infinite as_of (9e999)",
        ] {
            let all = matrix::shapes();
            let at = all.iter().position(|s| s.name == name).expect("the shape");
            let shape = *all.get(at).expect("the shape");
            let run = matrix_run(&[(at, shape)], 20, 1, 3).await;
            assert!(
                run.meter.errors.borrow().is_empty(),
                "{name}: a read failed: {:?}",
                run.meter.errors.borrow().first()
            );
            assert_eq!(run.edited_ran_at, Some(0), "{name}");
        }
    }

    /// The control client fails the statements whose text `fail` says: an answer the transport lost.
    fn failing(meter: &Meter, fail: fn(&str) -> bool) {
        meter.fail_when.set(Some(fail));
    }

    /// X-DELTA-OFFSITE5-2: a read that STILL fails must not stop the queue behind the sweep or the sweep behind the queue.
    /// The queue fails every round: the sweep, its own read, still finds the request a node put to done and runs it in the
    /// first round, and the queue is told as unread once, after UNREAD_QUEUE_ROUNDS rounds in a row, by a paged event - not
    /// at once, not every round. The old code returned at the queue's failure: nothing ran, and the only word was an Info
    /// event a round. When the queue reads again the queued request runs.
    #[tokio::test]
    async fn x_delta_offsite5_2_a_queue_that_cannot_be_read_stops_neither_the_sweep_nor_itself_unheard(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_edited", 600);
        queue_signed(&control, &bed, "r_queued", "p/", 30);
        let meter = Meter::default();
        failing(&meter, |sql| {
            sql.contains("r.status = 'queued'") && sql.contains("limit 20")
        });
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let mut said: Vec<(usize, String)> = Vec::new();
        let (mut edited, mut queued) = (None, None);
        for round in 0..=(UNREAD_QUEUE_ROUNDS as usize + 3) {
            crate::util::logging::tap();
            let plan = restores
                .begin_at(true, base + Duration::from_secs(3 * round as u64))
                .expect("a leader works");
            let run = bed.pass_metered(&control, plan, bed.t, &meter).await;
            if edited.is_none() && run.ids.contains(&RestoreBed::first_page("r_edited")) {
                edited = Some(round);
            }
            if queued.is_none() && run.ids.contains(&RestoreBed::first_page("r_queued")) {
                queued = Some(round);
            }
            said.extend(
                crate::util::logging::tapped()
                    .into_iter()
                    .filter(|e| {
                        e.kind == "restore_altered" && e.message.contains("could not be read")
                    })
                    .map(|e| (round, e.message)),
            );
        }
        assert_eq!(
            edited,
            Some(0),
            "the sweep works the edited request though the queue cannot be read"
        );
        assert_eq!(queued, None, "the queue is down");
        assert_eq!(said.len(), 1, "told once: {said:?}");
        assert_eq!(
            said.first().map(|(round, _)| *round),
            Some(UNREAD_QUEUE_ROUNDS as usize - 1),
            "on the {}th failed round, not before",
            UNREAD_QUEUE_ROUNDS
        );
        assert!(
            said.first().is_some_and(|(_, m)| m.contains("queue")),
            "{said:?}"
        );
        // the queue reads again: the queued request runs, and the spell is over
        meter.fail_when.set(None);
        crate::util::logging::tap();
        let plan = restores
            .begin_at(true, base + Duration::from_secs(3 * 200))
            .expect("a leader works");
        let run = bed.pass_metered(&control, plan, bed.t, &meter).await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("r_queued")),
            "the queued request runs once the queue reads: {:?}",
            run.ids
        );
        assert_eq!(restores.memory.queue_failing, 0);
    }

    /// The sweep fails (every sweep for five sweeps): the queue, its own read, goes on and runs the queued request in the
    /// first round, and the sweep is told as unread once, at the fifth sweep in a row, never earlier. The queue is not stopped by it.
    #[tokio::test]
    async fn x_delta_offsite5_2_a_sweep_that_cannot_be_read_stops_neither_the_queue_nor_itself_unheard(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_edited", 600);
        queue_signed(&control, &bed, "r_queued", "p/", 30);
        let meter = Meter::default();
        failing(&meter, |sql| {
            sql.contains("r.status <> 'queued'") && sql.contains("order by r.requested_at desc")
        });
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let mut said: Vec<usize> = Vec::new();
        let (mut edited, mut queued) = (None, None);
        for round in 0..(RESTORE_SWEEP_EVERY as usize * (UNREAD_SWEEPS as usize + 1)) {
            crate::util::logging::tap();
            let plan = restores
                .begin_at(true, base + Duration::from_secs(3 * round as u64))
                .expect("a leader works");
            let run = bed.pass_metered(&control, plan, bed.t, &meter).await;
            if edited.is_none() && run.ids.contains(&RestoreBed::first_page("r_edited")) {
                edited = Some(round);
            }
            if queued.is_none() && run.ids.contains(&RestoreBed::first_page("r_queued")) {
                queued = Some(round);
            }
            if crate::util::logging::tapped().iter().any(|e| {
                e.kind == "restore_altered" && e.message.contains("sweep of restore requests")
            }) {
                said.push(round);
            }
        }
        assert_eq!(
            queued,
            Some(0),
            "the queue works the queued request though the sweep cannot be read"
        );
        assert_eq!(edited, None, "the sweep is down");
        assert_eq!(
            said,
            [RESTORE_SWEEP_EVERY as usize * (UNREAD_SWEEPS as usize - 1)],
            "told once, at the fifth sweep in a row"
        );
    }

    // ---- X-DELTA-OFFSITE5-3: a slow database, a flood of garbage words ---------------------------------

    /// X-DELTA-OFFSITE5-3: a control database slow enough to put seconds of work in every round made the time between two
    /// sweeps more than the 120 seconds after which the pass in progress was dropped, so every sweep was a NEW pass that read
    /// the first thousand rows and no more: with 1,300 well-formed junk rows above a request it was never reached. Rounds seven
    /// seconds apart (the sweeps 140 s apart): the second sweep goes on where the first stopped and works the request. A round
    /// that began a minute late (one long restore) still starts a new pass: the control.
    #[tokio::test]
    async fn x_delta_offsite5_3_a_loop_whose_sweeps_are_more_than_two_minutes_apart_still_reaches_the_request(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_real", 600);
        plant_junk(&control, &bed, 6, 1_300);
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let mut ran_at = None;
        for round in 0..(2 * RESTORE_SWEEP_EVERY as usize + 1) {
            let plan = restores
                .begin_at(true, base + Duration::from_secs(7 * round as u64))
                .expect("a leader works");
            let run = bed.pass(&control, plan, bed.t).await;
            if ran_at.is_none() && run.ids.contains(&RestoreBed::first_page("r_real")) {
                ran_at = Some(round);
            }
        }
        assert_eq!(
            ran_at,
            Some(RESTORE_SWEEP_EVERY as usize),
            "the second sweep, 140 s after the first, goes on at the cursor and reaches the request"
        );
        // the control, one long round: the pass in progress is dropped and a new one starts from the top
        let mut restores = RestoreLoop::default();
        let read = std::cell::Cell::new(0);
        let plan = restores.begin_at(true, base).expect("a leader works");
        bed.pass_counting(&control, plan, bed.t, &read).await;
        assert!(restores.memory.pass.is_some(), "mid-pass");
        for _ in 1..RESTORE_SWEEP_EVERY {
            restores
                .begin_at(true, base + Duration::from_secs(600))
                .expect("a leader works");
        }
        read.set(0);
        let plan = restores
            .begin_at(true, base + Duration::from_secs(600))
            .expect("a leader works");
        assert!(plan.sweep);
        bed.pass_counting(&control, plan, bed.t, &read).await;
        assert_eq!(
            read.get(),
            (RESTORE_SWEEP_PAGES * RESTORE_SWEEP_ROWS) as usize,
            "a round ten minutes late starts a new pass: one budget from the top"
        );
    }

    /// X-DELTA-OFFSITE5-3: the leader refuses a row that does not verify and says a word nobody ends a request with
    /// (`running`, a node's own), written `where status = <the word it read>` so it cannot overwrite an end, at most twenty a
    /// round. 100 junk rows with a garbage word above a request: the first sweep refuses twenty, each a conditional write
    /// that lands, the next sweeps twenty more, until none says the word; a signed request that says the word is run, never
    /// refused. On the old code no row is ever written: the first assertion (twenty writes) fails with none.
    #[tokio::test]
    async fn x_delta_offsite5_3_the_leader_refuses_junk_with_a_word_nobody_ends_a_request_with_twenty_a_round(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        queue_signed(&control, &bed, "r_odd", "p/", 600);
        control
            .execute(
                "update restore_requests set status = 'cancelled' where id = 'r_odd'",
                [],
            )
            .unwrap();
        plant_junk(&control, &bed, 6, 100);
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let mut refused_per_sweep = Vec::new();
        let mut ran = false;
        for n in 0..6u64 {
            let plan = sweep_round(&mut restores, base, n);
            let run = bed.pass(&control, plan, bed.t).await;
            ran |= run.ids.contains(&RestoreBed::first_page("r_odd"));
            refused_per_sweep.push(
                run.writes
                    .iter()
                    .filter(|w| w.1 == azlin_proto::restore_status::REFUSE_ODD_SQL)
                    .count(),
            );
        }
        assert_eq!(
            refused_per_sweep,
            [
                RESTORE_REFUSE_ODD_MAX,
                RESTORE_REFUSE_ODD_MAX,
                RESTORE_REFUSE_ODD_MAX,
                RESTORE_REFUSE_ODD_MAX,
                RESTORE_REFUSE_ODD_MAX,
                0
            ],
            "twenty a sweep, 100 rows"
        );
        let left: i64 = control
            .query_row(
                "select count(*) from restore_requests where status = 'x'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "every junk row ended as refused");
        assert!(
            ran,
            "the signed request that says a word of a node's own is run, not refused"
        );
        let still: String = control
            .query_row(
                "select status from restore_requests where id = 'r_odd'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(
            still, "refused",
            "a request that verifies is never refused for its word"
        );
    }

    /// The refusal of an odd word is conditional: only a row that still says the word read takes it, never an end - the
    /// words are the vocabulary's, so no word of this table can be turned into a lost report (X-DELTA-OFFSITE5-3).
    #[test]
    fn x_delta_offsite5_3_the_refusal_of_an_odd_word_never_overwrites_an_end() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        for (id, word) in [
            ("w_done", "done"),
            ("w_failed", "failed"),
            ("w_refused", "refused"),
            ("w_queued", "queued"),
            ("w_running", "running"),
            ("w_garbage", "cancelled"),
        ] {
            queue_signed(&control, &bed, id, "p/", 600);
            control
                .execute(
                    "update restore_requests set status = ?1 where id = ?2",
                    rusqlite::params![word, id],
                )
                .unwrap();
            let changed = control
                .execute(
                    azlin_proto::restore_status::REFUSE_ODD_SQL,
                    rusqlite::params!["refused: x", id, word],
                )
                .unwrap();
            let odd = matches!(word, "running" | "cancelled");
            assert_eq!(
                changed,
                usize::from(odd),
                "{word}: written only for a word nobody ends a request with"
            );
        }
        // a word that changed since it was read is not overwritten either
        control
            .execute(
                "update restore_requests set status = 'done' where id = 'w_running'",
                [],
            )
            .unwrap();
        let changed = control
            .execute(
                azlin_proto::restore_status::REFUSE_ODD_SQL,
                rusqlite::params!["refused: x", "w_running", "running"],
            )
            .unwrap();
        assert_eq!(changed, 0);
    }

    /// X-DELTA-OFFSITE5-3: a status that SQL's `substr` cuts at a NUL read as a word of the table. `queued`, a NUL and more
    /// was the word `queued` to a select that cuts: the leader took the row for a queued request that does not verify,
    /// wrote the refusal `where status = 'queued'` - which the stored text of the row never matches - logged "refused" and
    /// told nobody. It reads as no word now, as does a text longer than a word: nothing is written for it, and it is told by
    /// name as every row that does not verify is. Through the loop; on the cutting select the first assertion fails with the
    /// refusal that matched nothing.
    #[tokio::test]
    async fn x_delta_offsite5_3_a_status_with_a_nul_in_it_is_no_word_and_is_told_not_refused() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        for (id, word) in [
            ("j_nul", "queued\0more".to_string()),
            ("j_long", format!("queued{}", "x".repeat(20))),
        ] {
            junk_row(
                &control,
                id,
                rusqlite::types::Value::Integer(bed.t - 600),
                &word,
                rusqlite::types::Value::Text(junk_sig()),
            );
        }
        let mut restores = RestoreLoop::default();
        crate::util::logging::tap();
        let plan = restores
            .begin_at(true, Instant::now())
            .expect("a leader works");
        let run = bed.pass(&control, plan, bed.t).await;
        let said = crate::util::logging::tapped();
        assert!(
            run.writes.is_empty(),
            "nothing is written for a row whose status is no word: {:?}",
            run.writes.iter().map(|w| w.1).collect::<Vec<_>>()
        );
        for id in ["j_nul", "j_long"] {
            assert!(
                said.iter().any(|e| e.kind == "restore_altered"
                    && e.message.starts_with(&format!("restore {id}:"))),
                "{id} is told by name: {:?}",
                said.iter().map(|e| e.message.as_str()).collect::<Vec<_>>()
            );
        }
    }

    /// X-DELTA-OFFSITE5-7: the allowance of `restore_requests` in `authority.rs` is text, and a text that states a number the code
    /// no longer has is a lie the next reader believes. It names the numbers of the leader's loop, of the token server's tick and
    /// of the matrix, and each is derived here from its constant: the page of 200 rows, the five pages a sweep, the 60 sweeps of a
    /// request's hour and the 60,000 rows written once that outlast their budget (and the 1,000 that need only one move a sweep:
    /// the budget itself), the batches of 1,000 rows and the five of each kind, the 100,000
    /// rows the twenty ticks clear, the 2,500 signatures a tick, the twenty names and refusals a round, the minute after which
    /// a round is late, the 69 shapes and the twelve fat rows, the 400 KB of an answer. A constant that moves fails this test until
    /// the text says so too.
    #[test]
    fn x_delta_offsite5_7_the_allowance_text_states_the_numbers_the_code_has() {
        let why = azlin_proto::authority::UNSIGNED_ACTED_ON
            .iter()
            .find(|a| a.table == "restore_requests")
            .expect("the allowance of restore_requests")
            .why;
        let grouped = |n: usize| {
            let digits = n.to_string();
            let mut out = String::new();
            for (i, c) in digits.chars().enumerate() {
                if i > 0 && (digits.len() - i).is_multiple_of(3) {
                    out.push(',');
                }
                out.push(c);
            }
            out
        };
        // the numbers the text spells as words
        let word = |n: usize| match n {
            5 => "five",
            12 => "twelve",
            20 => "twenty",
            n => panic!("the text spells {n} as a number: say so here"),
        };
        let pages = RESTORE_SWEEP_PAGES as usize;
        let rows = RESTORE_SWEEP_ROWS as usize;
        // the sweeps of a request's hour: the window over the time between two sweeps
        let sweeps = (RESTORE_SWEEP_WINDOW.to_i64()
            / (i64::from(RESTORE_SWEEP_EVERY) * RESTORE_ROUND.as_secs() as i64))
            as usize;
        let per_sweep = pages * rows;
        let price = per_sweep * sweeps;
        let batches = azlin_proto::restore_status::DROP_BATCHES;
        let batch = azlin_proto::restore_status::DROP_BATCH_ROWS;
        let flood: usize = 100_000;
        let must = [
            format!(
                "a page of {rows} rows at a time, {} pages a sweep",
                word(pages)
            ),
            // the two prices of hiding a request, from the constants (X-DELTA-OFFSITE7-1, X-DELTA-OFFSITE8B-4; the full-scale tests
            // are `x_delta_offsite8_5_a_flood_written_once_takes_sixty_thousand_rows_..` and `x_delta_offsite8_5_open_one_thousand_rows_..`)
            format!(
                "A sweep reads {} rows (five pages of {rows}) and its hour holds {sweeps} sweeps",
                grouped(per_sweep)
            ),
            format!(
                "A node token that writes rows ONCE needs {} well-formed ones (a signature's length of garbage",
                grouped(price)
            ),
            format!("and {} do not", grouped(price - 1)),
            format!(
                "A node token that writes AGAIN between two sweeps needs {}: after each sweep",
                grouped(per_sweep)
            ),
            format!(
                "takes any {} rows of the table (each a customer's request that no longer verifies",
                grouped(per_sweep)
            ),
            format!(
                "the leader refuses at most {} rows of an odd word a round",
                word(RESTORE_REFUSE_ODD_MAX)
            ),
            format!(
                "in batches of {} rows and {} batches of each kind a tick",
                grouped(batch),
                word(batches)
            ),
            format!(
                "a flood of {} rows takes {} ticks",
                grouped(flood),
                word(flood.div_ceil(batches * batch))
            ),
            format!(
                "{} rows a tick",
                grouped(azlin_proto::restore_status::CANDIDATES_ROWS * batches)
            ),
            format!("{} names a round", word(RESTORE_TELL_MAX)),
            format!(
                "never over an end, {} a round",
                word(RESTORE_REFUSE_ODD_MAX)
            ),
            format!(
                "within the queue's {} rows a round",
                word(RESTORE_WINDOW as usize)
            ),
            "more than a minute after the one before it".to_string(),
            format!(
                "each of {} shapes of the eleven columns (the ten of the table and its rowid",
                matrix::shapes().len()
            ),
            format!("; {} rows of a megabyte each", word(matrix::FAT_ROWS)),
            format!("none is larger than {} KB", ANSWER_MAX / 1_000),
            format!(
                "against the {} bytes the control database answers",
                grouped(azlin_proto::release::SQLD_MAX_RESPONSE_BYTES.to_usize())
            ),
        ];
        // the claims the text states that are not numbers: gone are the sentences that were false
        for gone in [
            "more than 60,000 well-formed rows written within an hour",
            "so it takes 60,000 well-formed rows",
            "requests made inside the request's hour",
            "a sustained",
            "so rows a node adds do not use it up",
            "by their row number",
            "refused by its row number",
        ] {
            assert!(!why.contains(gone), "the text still says {gone:?}");
        }
        assert_eq!(ROUND_LATE.as_secs(), 60, "the text says a minute");
        for says in must {
            assert!(why.contains(&says), "the allowance does not say {says:?}");
        }
    }

    // ---- X-DELTA-OFFSITE5-4: a leader that took over TELLS, never runs --------------------------------

    /// X-DELTA-OFFSITE5-4: a leader that took over reads `done` rows one hour back and said nothing of older ones: a request a
    /// node put to `done` in a stretch no leader saw (a failover after a long restore, a block without a leader for an hour)
    /// was silently not run, which the owner's sentence ("nobody can make a restore silently not run") does not allow.
    /// Running it is wrong (a group rebuilt from an older snapshot cannot tell a restore that ran from a word a node put there,
    /// and a repeat takes every later write with it), so the leader TELLS. Through the loop: a request this group ran two hours
    /// ago (its replica says Whole) and one a node put to `done` three hours ago (the replica never saw it) and one signed
    /// by nobody and one past the age of the answers: the new leader's first sweep proposes and writes nothing, and says ONE
    /// event that names the second only; the next sweeps say nothing more. On the old code the pass says nothing at all.
    #[tokio::test]
    async fn x_delta_offsite5_4_a_leader_that_took_over_tells_the_ended_requests_its_group_never_applied(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        let hour = 3_600;
        // this group ran `r_ran` (the first leader), whose row says done
        queue_signed(&control, &bed, "r_ran", "q/", 2 * hour);
        let base = Instant::now();
        let mut first = RestoreLoop::default();
        let plan = first.begin_at(true, base).expect("a leader works");
        let ran = bed.pass(&control, plan, bed.t).await;
        assert!(ran.ids.contains(&RestoreBed::first_page("r_ran")));
        // a node put its word on a request three hours old that no leader ran, a forged row, and one past the answers' age
        signed_then_done(&control, &bed, "r_node", 3 * hour);
        junk_row(
            &control,
            "r_forged",
            rusqlite::types::Value::Integer(bed.t - 3 * hour),
            "done",
            rusqlite::types::Value::Text(junk_sig()),
        );
        signed_then_done(&control, &bed, "r_ancient", RESTORE_MAX_AGE.to_i64() + hour);
        // the next leader
        let mut next = RestoreLoop::default();
        crate::util::logging::tap();
        let plan = next
            .begin_at(true, base + Duration::from_secs(10))
            .expect("a leader works");
        let run = bed.pass(&control, plan, bed.t).await;
        let said = crate::util::logging::tapped();
        assert!(
            run.ids.is_empty() && run.writes.is_empty(),
            "nothing is run and nothing is written for a request older than the hour: {:?} {:?}",
            run.ids,
            run.writes
        );
        let told: Vec<&str> = said
            .iter()
            .filter(|e| {
                e.kind == "restore_altered" && e.message.contains("never applied them wholly")
            })
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(told.len(), 1, "ONE event: {told:?}");
        assert!(
            told[0].contains("1 requests") || told[0].contains("1 request"),
            "{}",
            told[0]
        );
        assert!(
            told[0].contains("r_node"),
            "it names the request a node's word ended: {}",
            told[0]
        );
        for not_told in ["r_ran", "r_forged", "r_ancient"] {
            assert!(
                !told[0].contains(not_told),
                "{not_told} is no such request: {}",
                told[0]
            );
        }
        // the look is over for this stint: the next sweeps say nothing more
        for n in 1..=3u64 {
            crate::util::logging::tap();
            let plan = sweep_round(&mut next, base + Duration::from_secs(10), n);
            let run = bed.pass(&control, plan, bed.t).await;
            assert!(run.ids.is_empty() && run.writes.is_empty());
            assert!(
                !crate::util::logging::tapped()
                    .iter()
                    .any(|e| e.message.contains("never applied them wholly")),
                "sweep {n} says it again"
            );
        }
        assert_eq!(
            bed.live("q/x"),
            1,
            "only the request this group ran is back"
        );
    }

    /// X-DELTA-OFFSITE5-4: the look is a pass of its own, five pages a sweep: 1,300 older rows that say `done` and are no
    /// request of the token server's (a signature's length of garbage) and, at the end of the window, one request a node put
    /// its word on: the first sweep reads 1,000 rows and says nothing, the second reaches the request and says it in ONE event.
    #[tokio::test]
    async fn x_delta_offsite5_4_the_look_at_older_requests_goes_on_across_sweeps_and_says_one_event(
    ) {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        let hour = 3_600;
        signed_then_done(&control, &bed, "r_node", 5 * hour);
        for i in 0..1_300 {
            junk_row(
                &control,
                &format!("j{i:05}"),
                rusqlite::types::Value::Integer(bed.t - 2 * hour - i),
                "done",
                rusqlite::types::Value::Text(junk_sig()),
            );
        }
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let mut said = Vec::new();
        for n in 0..3u64 {
            crate::util::logging::tap();
            let plan = sweep_round(&mut restores, base, n);
            bed.pass(&control, plan, bed.t).await;
            let events = crate::util::logging::tapped();
            if events
                .iter()
                .any(|e| e.message.contains("never applied them wholly"))
            {
                said.push(n);
            }
        }
        assert_eq!(said, [1], "told at the sweep that reaches it, once");
    }

    // ---- X-DELTA-OFFSITE7-1: a node token that changes the table BETWEEN two reads ------------------------------------
    //
    // The shape matrix of the third round held static rows: every test planted its table and ran the loop once over it. A pass
    // keeps its cursor for a minute between two sweeps, and a node token holds UPDATE: the sweep's cursor stood on the one key of
    // a row it can change, and a table that changes under the reader is the dimension no static matrix has. These tests run the
    // production pass (`RestoreLoop::begin_at` and `restore_pass` over a SQLite holding `schema/control.sql`) and change the
    // table from the test, between two sweeps, with the node token's own statements.

    /// `n` junk rows at `stamp`, word `word`, a signature's length of garbage, ids `zz_<tag>_<i>`: every id sorts ABOVE the ids of
    /// the requests of these tests (`r_...`), so in the sweep's newest-first order they all come before the request - the
    /// worst place for it, and the one a node token chooses.
    fn plant_ahead(control: &rusqlite::Connection, tag: &str, n: usize, stamp: i64, word: &str) {
        for i in 0..n {
            junk_row(
                control,
                &format!("zz_{tag}_{i:05}"),
                rusqlite::types::Value::Integer(stamp),
                word,
                rusqlite::types::Value::Text(junk_sig()),
            );
        }
    }

    /// One sweep's budget of junk rows: five pages of 200.
    const SWEEP_BUDGET: usize = (RESTORE_SWEEP_PAGES * RESTORE_SWEEP_ROWS) as usize;

    /// The stamp of the cursor the sweep's pass is parked on, if it is parked.
    fn parked_at(restores: &RestoreLoop) -> Option<i64> {
        restores
            .memory
            .pass
            .as_ref()
            .and_then(|p| p.cursor.as_ref())
            .map(|c| c.stamp.get())
    }

    /// X-DELTA-OFFSITE7-1, the review's scenario through the production pass: R (`r_edited`) is a signed request a node token put
    /// to `done`, inserted FIRST; a thousand junk rows at R's own stamp follow it (a signature's length of garbage, the word
    /// `done`, ids above R's: after R in the table, before R in the sweep's order), so R is the 1,001st row and the first sweep reads
    /// 1,000 and parks. The node token's two UPDATEs a pass: R's `rowid` above every other, after the sweep that read the junk
    /// (above the cursor, when the cursor stands on it), and below every other before the next pass. The cursor stood on the
    /// `rowid`, so R fell on the read side of it and was in no page of 60 sweeps (the review emulated the statement on SQLite
    /// 3.43.2). Now the cursor stands on `(requested_at, the hex of the id)`: R is read by the SECOND sweep, wherever the node
    /// token puts its `rowid`, in every pass. On the old code the second sweep's page held nothing and `proposed[1]` is false.
    #[tokio::test]
    async fn x_delta_offsite7_1_two_updates_a_pass_do_not_hide_a_signed_request_from_the_sweep() {
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_edited", 600);
        plant_ahead(&control, "x", SWEEP_BUDGET, bed.t - 600, "done");
        let (above, below) = (
            "update restore_requests set rowid = (select max(rowid) from restore_requests) + 1 where id = 'r_edited'",
            "update restore_requests set rowid = (select min(rowid) from restore_requests) - 1 where id = 'r_edited'",
        );
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let mut proposed = Vec::new();
        for n in 0..4u64 {
            let plan = sweep_round(&mut restores, base, n);
            let run = bed.pass(&control, plan, bed.t).await;
            proposed.push(run.ids.contains(&RestoreBed::first_page("r_edited")));
            if n == 0 {
                assert_eq!(
                    parked_at(&restores),
                    Some(bed.t - 600),
                    "the first sweep read one budget of junk and parked on a row of R's own stamp"
                );
            }
            // the reviewer's attacker: above the cursor when the pass is parked, below every row before a pass begins
            let after_pass = restores.memory.pass.is_none();
            control
                .execute(if after_pass { below } else { above }, [])
                .unwrap();
        }
        assert_eq!(
            &proposed[..2],
            [false, true],
            "R is the 1,001st row: not in the first sweep, in the second, whatever its rowid is"
        );
        assert_eq!(bed.live("p/a"), 1, "R's prefix is back");
        assert_eq!(bed.live("q/x"), 0, "no junk row ran");
    }

    /// X-DELTA-OFFSITE7-1, the matrix's second dimension for the sweep: every edit of the kit (`matrix::edits`: the eleventh
    /// column to both ends of the table and of the integers, the word to every word and to values no leader writes, the report,
    /// each signed column and the signature) applied by the node token to R BETWEEN two sweeps, with a thousand junk rows
    /// ahead of R at its stamp. An edit that leaves R signed leaves it FOUND by the second sweep and run; an edit that breaks the
    /// signature leaves nothing to run, and nothing is. The `rowid` edits are asked more: R is found by the VERY NEXT sweep, in the
    /// page after the cursor. On the code it replaces (the cursor on the `rowid`) the two edits that put R above the cursor ("the
    /// rowid above every other row", "the largest rowid") lose R for that sweep: its page is empty, the pass ends, and the pass
    /// that begins at the top finds R a sweep later. The test asked only whether R was proposed in either of two sweeps after the
    /// edit, and stayed GREEN under that mutant (the replay of `iso/mutants/X-DELTA-OFFSITE7-1.patch` said SURVIVED); the
    /// question about the very next sweep is the one that fails there.
    #[tokio::test]
    async fn x_delta_offsite7_1_no_edit_of_a_node_token_between_two_sweeps_hides_a_signed_request()
    {
        let mut moved = 0;
        for e in matrix::edits() {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            control
                .execute(
                    "insert into buckets(name, block_id, quota_bytes, created_at) values ('b2', 1, 100, 0)",
                    [],
                )
                .unwrap();
            signed_then_done(&control, &bed, "r_edited", 600);
            plant_ahead(&control, "x", SWEEP_BUDGET, bed.t - 600, "done");
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            let first = bed
                .pass(&control, sweep_round(&mut restores, base, 0), bed.t)
                .await;
            assert!(
                first.ids.is_empty(),
                "{}: R is the 1,001st row, not in the first sweep: {:?}",
                e.name,
                first.ids
            );
            assert!(parked_at(&restores).is_some(), "{}: parked", e.name);
            assert_eq!(
                control.execute(e.sql, ["r_edited"]).unwrap(),
                1,
                "{}: the node token's statement changed the row",
                e.name
            );
            let mut ran = Vec::new();
            // whether R is proposed by the sweep right after the change: the one a cursor on the `rowid` loses it in
            let mut next = false;
            for n in 1..=2u64 {
                let run = bed
                    .pass(&control, sweep_round(&mut restores, base, n), bed.t)
                    .await;
                if n == 1 {
                    next = run.ids.contains(&RestoreBed::first_page("r_edited"));
                }
                ran.extend(run.ids);
            }
            let proposed = |id: &str| ran.contains(&RestoreBed::first_page(id));
            if e.breaks_signature {
                assert!(
                    !proposed("r_edited") && !proposed("r_edited_x"),
                    "{}: a row that does not verify is not run",
                    e.name
                );
                assert_eq!(bed.live("p/a"), 0, "{}: nothing is restored", e.name);
            } else {
                assert!(
                    proposed("r_edited"),
                    "{}: the signed request is found by the second sweep and run",
                    e.name
                );
                assert_eq!(bed.live("p/a"), 1, "{}", e.name);
                if e.column == "rowid" {
                    assert!(
                        next,
                        "{}: the signed request is found by the VERY NEXT sweep, wherever its rowid is (a cursor on the rowid reaches it a sweep later, when the pass wraps)",
                        e.name
                    );
                }
                moved += usize::from(e.column == "rowid");
            }
            assert_eq!(bed.live("q/x"), 0, "{}: no junk row ran", e.name);
        }
        assert!(moved >= 6, "the eleventh column's edits ran: {moved}");
    }

    /// X-DELTA-OFFSITE7-1, the other cells of the table that changes: what else a node token does to the rows between two
    /// sweeps - a delete, an `insert or replace` of the request itself, a renumbering of the whole table, rows inserted BEHIND
    /// the cursor and rows inserted between the cursor and the request - and a leader that takes over in between (its pass
    /// starts at the top). R is found by the sweep after the first in every cell but two: junk inserted between the cursor and
    /// R is the flood's price - a thousand rows, one more sweep's budget, for one more sweep (R at the second sweep after the
    /// first) - and a new leader reads from the top, so its second sweep reaches R (the second one counted from the change).
    /// Rows inserted behind the cursor, rows deleted and the table renumbered move R nowhere it would not be.
    #[tokio::test]
    async fn x_delta_offsite7_1_the_other_changes_of_the_table_between_two_sweeps_move_the_request_nowhere(
    ) {
        // (what the node token does, the sweep after the change that reads R: 1 = the next one, 2 = the one after it)
        let cells: [(&str, &str, u64); 6] = [
            (
                "insert or replace of R itself (a new rowid)",
                "insert or replace into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) select id, bucket, prefix, as_of, requested_at, status, sig from restore_requests where id = 'r_edited'",
                1,
            ),
            (
                "every row renumbered (the order of the rowids turned over)",
                "update restore_requests set rowid = -rowid - 100000",
                1,
            ),
            (
                "a hundred junk rows deleted",
                "delete from restore_requests where id in (select id from restore_requests where id like 'zz_x_%' limit 100)",
                1,
            ),
            (
                "a thousand junk rows inserted BEHIND the cursor (their ids sort below R's)",
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) select 'aa_' || value, 'b', 'q/', 0, (select requested_at from restore_requests where id = 'r_edited'), 'done', (select sig from restore_requests where id = 'zz_x_00000') from (with recursive c(value) as (select 1 union all select value + 1 from c where value < 1000) select value from c)",
                1,
            ),
            (
                "a thousand junk rows inserted between the cursor and R (the flood's price: one sweep)",
                "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) select 'zy_' || value, 'b', 'q/', 0, (select requested_at from restore_requests where id = 'r_edited'), 'done', (select sig from restore_requests where id = 'zz_x_00000') from (with recursive c(value) as (select 1 union all select value + 1 from c where value < 1000) select value from c)",
                2,
            ),
            (
                "the leader that read the first sweep stops leading and another takes over (its pass starts at the top)",
                "select 1",
                2,
            ),
        ];
        for (what, sql, reads_at) in cells {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            signed_then_done(&control, &bed, "r_edited", 600);
            plant_ahead(&control, "x", SWEEP_BUDGET, bed.t - 600, "done");
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            let first = bed
                .pass(&control, sweep_round(&mut restores, base, 0), bed.t)
                .await;
            assert!(first.ids.is_empty(), "{what}: not in the first sweep");
            control.execute_batch(sql).unwrap();
            if what.starts_with("the leader") {
                restores = RestoreLoop::default();
            }
            let mut found = None;
            for n in 1..=3u64 {
                let at = if what.starts_with("the leader") {
                    n - 1
                } else {
                    n
                };
                let run = bed
                    .pass(&control, sweep_round(&mut restores, base, at), bed.t)
                    .await;
                if run.ids.contains(&RestoreBed::first_page("r_edited")) {
                    found = Some(n);
                    break;
                }
            }
            assert_eq!(
                found,
                Some(reads_at),
                "{what}: R is read by sweep {reads_at} after the first (and by no other)"
            );
            assert_eq!(bed.live("q/x"), 0, "{what}: no junk row ran");
        }
    }

    /// X-DELTA-OFFSITE7-1 for the look at older requests (`lookback_pass` reads the same pages through the same cursor): a signed
    /// request a node put to `done` three hours ago and that no leader ran, a thousand junk rows at its stamp (ended word,
    /// garbage signature), the node token's `rowid` UPDATEs between the sweeps. The look reads one budget in the first sweep,
    /// parks, and the second reaches R and says it in ONE event; the same for `insert or replace` of R. On the code it replaces the
    /// second sweep's page is empty and the event is never said, for every one of them.
    #[tokio::test]
    async fn x_delta_offsite7_1_the_look_at_older_requests_is_not_hidden_by_a_renumbered_row_either(
    ) {
        let renumbering = matrix::edits()
            .into_iter()
            .filter(|e| e.column == "rowid")
            .map(|e| (e.name, e.sql))
            .chain([(
                "insert or replace of R itself",
                "insert or replace into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) select id, bucket, prefix, as_of, requested_at, status, sig from restore_requests where id = ?1",
            )]);
        let mut n = 0;
        for (what, sql) in renumbering {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            let hour = 3_600;
            signed_then_done(&control, &bed, "r_node", 3 * hour);
            plant_ahead(&control, "x", SWEEP_BUDGET, bed.t - 3 * hour, "done");
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            let mut said = Vec::new();
            for sweep in 0..3u64 {
                crate::util::logging::tap();
                bed.pass(&control, sweep_round(&mut restores, base, sweep), bed.t)
                    .await;
                let events = crate::util::logging::tapped();
                if let Some(e) = events
                    .iter()
                    .find(|e| e.message.contains("never applied them wholly"))
                {
                    assert!(
                        e.message.contains("r_node"),
                        "{what}: names R: {}",
                        e.message
                    );
                    said.push(sweep);
                }
                if sweep == 0 {
                    assert!(
                        matches!(restores.memory.lookback, Lookback::Reading(_)),
                        "{what}: the look is parked after one budget"
                    );
                    assert_eq!(control.execute(sql, ["r_node"]).unwrap(), 1, "{what}");
                }
            }
            assert_eq!(said, [1], "{what}: told by the second sweep, once");
            n += 1;
        }
        assert_eq!(n, 7);
    }

    /// X-DELTA-OFFSITE7-1, the ids the brief names. A text with a NUL in it is a short text id like any other: it passes the shape
    /// (its length is counted in bytes), reads as a request, verifies as none, and its key - the hex, `00` for the NUL - pages as any
    /// other; a BLOB id never reaches the cursor (the shape keeps it out: its hex would be the one of a text with the same bytes).
    /// 200 of each ahead of R at its stamp: the first sweep reads the 200 NUL-bearing ids and R, no BLOB row. Then a thousand
    /// NUL-bearing ids: the pass parks on a key with a `00` in it and R, which the node token moved, is read by the second sweep.
    #[tokio::test]
    async fn x_delta_offsite7_1_ids_with_a_nul_page_like_any_other_and_a_blob_id_never_reaches_the_cursor(
    ) {
        use rusqlite::types::Value::{Integer, Text};
        let nul_id = |i: usize| format!("zz\0{i:05}");
        // (1) 200 NUL-bearing ids and 200 BLOB ids ahead of R
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_edited", 600);
        for i in 0..200usize {
            junk_row(
                &control,
                &nul_id(i),
                Integer(bed.t - 600),
                "done",
                Text(junk_sig()),
            );
            control
                .execute(
                    "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values (?1, 'b', 'q/', 0, ?2, 'done', ?3)",
                    rusqlite::params![vec![0xABu8, (i >> 8) as u8, i as u8], bed.t - 600, junk_sig()],
                )
                .unwrap();
        }
        let base = Instant::now();
        let mut restores = RestoreLoop::default();
        let run = bed
            .pass(&control, sweep_round(&mut restores, base, 0), bed.t)
            .await;
        assert!(
            run.ids.contains(&RestoreBed::first_page("r_edited")),
            "R is the 201st row of the sweep (the BLOB ids are no rows of it): read in the first sweep"
        );
        assert_eq!(parked_at(&restores), None, "the window was read to its end");
        // (2) a thousand NUL-bearing ids ahead of R, R's rowid moved above the cursor between the sweeps
        let bed = RestoreBed::new();
        let control = control_with(&bed, &[]);
        signed_then_done(&control, &bed, "r_edited", 600);
        for i in 0..SWEEP_BUDGET {
            junk_row(
                &control,
                &nul_id(i),
                Integer(bed.t - 600),
                "done",
                Text(junk_sig()),
            );
        }
        let mut restores = RestoreLoop::default();
        let first = bed
            .pass(&control, sweep_round(&mut restores, base, 0), bed.t)
            .await;
        assert!(first.ids.is_empty(), "R is the 1,001st row");
        assert_eq!(parked_at(&restores), Some(bed.t - 600));
        control
            .execute(
                "update restore_requests set rowid = (select max(rowid) from restore_requests) + 1 where id = 'r_edited'",
                [],
            )
            .unwrap();
        let second = bed
            .pass(&control, sweep_round(&mut restores, base, 1), bed.t)
            .await;
        assert!(
            second.ids.contains(&RestoreBed::first_page("r_edited")),
            "R is read by the second sweep, behind a thousand ids with a NUL in them: {:?}",
            second.ids
        );
        assert_eq!(bed.live("q/x"), 0, "no junk row ran");
    }

    /// X-DELTA-OFFSITE7-1, a request of exactly one hour (the sweep takes `requested_at >= now - 1 h`, the look `< now - 1 h`, each
    /// with its own `now`, a statement apart): at the boundary the request is in the sweep and not in the look (or in the look
    /// and not the sweep when the clock ticked between the two statements): told as "never applied" once at most and run at most
    /// once, never missed. The database's clock ticks in real time, so the test goes on only while two reads of it agree.
    #[tokio::test]
    async fn x_delta_offsite7_1_a_request_of_exactly_one_hour_is_in_the_sweep_or_the_look_never_in_neither(
    ) {
        for attempt in 0..20 {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            let db_now = |c: &rusqlite::Connection| -> i64 {
                c.query_row("select cast(strftime('%s', 'now') as integer)", [], |r| {
                    r.get(0)
                })
                .unwrap()
            };
            let at = db_now(&control);
            // a request made exactly an hour before the database's second
            let insert = azlin_proto::rowsig::restore_insert(
                &bed.master,
                "r_hour",
                "b",
                "p/",
                at - 3_600 - 15,
                at - 3_600,
            );
            control
                .execute(
                    &insert.sql,
                    rusqlite::params_from_iter(insert.args.iter().map(param)),
                )
                .unwrap();
            control
                .execute(
                    "update restore_requests set status = 'done' where id = 'r_hour'",
                    [],
                )
                .unwrap();
            let in_sweep = control_rows(
                &control,
                &swept_restores_stmt(&[1], RESTORE_SWEEP_WINDOW, None),
            )
            .len();
            let in_look = control_rows(
                &control,
                &older_restores_stmt(&[1], RESTORE_SWEEP_WINDOW, None),
            )
            .len();
            if db_now(&control) != at {
                assert!(attempt < 19, "the clock ticked in every attempt");
                continue;
            }
            assert_eq!(
                (in_sweep, in_look),
                (1, 0),
                "within one second: the sweep's `>=` holds the boundary and the look's `<` does not"
            );
            return;
        }
    }

    // ---- unit 5: the price of hiding a signed request from the sweep, measured -----------------------------------------

    /// The sweeps a request's hour holds: the window over the time between two sweeps (`RESTORE_SWEEP_EVERY` rounds of
    /// `RESTORE_ROUND`).
    fn sweeps_in_the_window() -> usize {
        (RESTORE_SWEEP_WINDOW.to_i64()
            / (i64::from(RESTORE_SWEEP_EVERY) * RESTORE_ROUND.as_secs() as i64)) as usize
    }

    /// X-DELTA-OFFSITE7-1 (the price of a flood written ONCE) at the real constants. A request is hidden from the sweep by the rows
    /// between the cursor and itself in the order the sweep reads and by nothing else, and each sweep reads one budget: five pages
    /// of 200. The request's hour holds 60 sweeps, so a node token that writes its junk once needs 60,000 well-formed rows in front
    /// of the request to keep it out of every one - the first of the two figures the allowance text of `authority.rs` states (the
    /// second, 1,000 rows moved after each sweep, is the next test), which the lane before it priced at "61,000, sustained" and the
    /// review at 1,000 and two UPDATEs a pass of the request's rowid.
    /// The request is made fifty minutes ago, the junk in the forty-eight minutes after it (a stamp between the request's and the
    /// database's clock, a signature's length of garbage, the word `done`, which nothing clears inside the hour): through the
    /// production pass, 59,999 rows in front of it and the sixtieth sweep reads it; 60,000 and it is the sixty-first. (The table has
    /// no more than a few thousand distinct stamps in a window, so the junk shares them, about twenty rows each: the order inside a
    /// stamp is the key's, as it is for the junk of any other price.)
    #[tokio::test]
    async fn x_delta_offsite8_5_a_flood_written_once_takes_sixty_thousand_rows_to_hide_a_signed_request_a_sweep_reads_a_thousand(
    ) {
        let sweeps = sweeps_in_the_window();
        assert_eq!(sweeps, 60, "the window over the time between two sweeps");
        let price = SWEEP_BUDGET * sweeps;
        assert_eq!(price, 60_000);
        for (junk, read_by) in [(price - 1, sweeps), (price, sweeps + 1)] {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            signed_then_done(&control, &bed, "r_edited", 3_000);
            // one statement, as a node token writes them: junk ids that sort above R's, stamps after R's
            control
                .execute(
                    "with recursive c(i) as (select 0 union all select i + 1 from c where i < ?1 - 1) \
                     insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) \
                     select 'zz_' || printf('%06d', i), 'b', 'q/', 0, ?2 + 1 + (i % ?3), 'done', ?4 from c",
                    rusqlite::params![junk as i64, bed.t - 3_000, 2_900i64, junk_sig()],
                )
                .unwrap();
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            let mut first = None;
            for n in 0..=sweeps as u64 {
                let run = bed
                    .pass(&control, sweep_round(&mut restores, base, n), bed.t)
                    .await;
                if run.ids.contains(&RestoreBed::first_page("r_edited")) {
                    first = Some(n as usize + 1);
                    break;
                }
            }
            assert_eq!(
                first,
                Some(read_by),
                "{junk} rows in front of the request: it is first read by sweep number {read_by}"
            );
            assert_eq!(
                bed.live("p/a"),
                1,
                "{junk}: the request ran when it was read"
            );
            assert_eq!(bed.live("q/x"), 0, "{junk}: no junk row ran");
        }
    }

    /// X-DELTA-OFFSITE8B-4 (OPEN), the price of a node token that writes BETWEEN two sweeps: the test above prices a flood written
    /// once, 60,000 rows. The pass is parked for a minute between two sweeps, the junk rows are the node token's own and it holds
    /// UPDATE: after a sweep it takes the rows that sweep read to a stamp behind the cursor and in front of the request, and the
    /// next sweep reads the same thousand rows again - one budget, 1,000 rows, and ONE statement a sweep (here
    /// `update .. set requested_at = requested_at - 1 where ..`, every junk row a second further back: 13 ms on SQLite 3.43.2),
    /// for as long as it repeats it, in no sweep of the request's hour. The key of the cursor fixes where a SIGNED row stands, not
    /// the rows before it. Three cells, each through the production pass: (1) the thousand rows INSERTed by the node token and
    /// moved after each of sixty-one sweeps (the hour's sixty and one more): the request is read by none, and nothing runs;
    /// (2) the experiment C04's grant, UPDATE only (no INSERT, no DELETE): the thousand rows are old finished rows of the table, ten
    /// days old, outside every window, that the node token's first UPDATE takes into the window, then moves after each sweep - the
    /// grant ends the flood of the test above and not this; (3) the same thousand rows left where they are: the first sweep reads
    /// them and the second the request. This test states a WEAKNESS as it is, as `x_offsite2_1_open_*` of the token server's cap
    /// do: it turns red when the hiding is cured and is then replaced by the cured form.
    #[tokio::test]
    async fn x_delta_offsite8_5_open_one_thousand_rows_restamped_after_each_sweep_keep_a_request_out_of_every_sweep_of_its_hour(
    ) {
        assert_eq!(SWEEP_BUDGET, 1_000, "one budget of junk rows");
        let sweeps = sweeps_in_the_window();
        // (what the cell is, whether the rows are there before the node token writes, sweeps to run, whether it moves them)
        for (cell, old_rows, run, moves) in [
            ("INSERT then one UPDATE a sweep", false, sweeps + 1, true),
            (
                "UPDATE only (C04): the table's old finished rows",
                true,
                6,
                true,
            ),
            ("the same rows left where they are", false, 2, false),
        ] {
            let bed = RestoreBed::new();
            let control = control_with(&bed, &[]);
            signed_then_done(&control, &bed, "r_edited", 3_000);
            // the thousand rows: well-formed, the word `done`; in the window just before the database's clock - or, for the
            // UPDATE-only cell, ten days old: rows of the table no sweep reads
            let (top, old) = (bed.t - 60, bed.t - 10 * 86_400);
            for i in 0..SWEEP_BUDGET {
                junk_row(
                    &control,
                    &format!("zz_m_{i:05}"),
                    rusqlite::types::Value::Integer(if old_rows { old } else { top }),
                    "done",
                    rusqlite::types::Value::Text(junk_sig()),
                );
            }
            let restamp = |by: i64| {
                control
                    .execute(
                        "update restore_requests set requested_at = requested_at + ?1 where substr(id, 1, 5) = 'zz_m_'",
                        rusqlite::params![by],
                    )
                    .unwrap()
            };
            if old_rows {
                // the node token's first UPDATE: ten days of rows into the window
                assert_eq!(restamp(top - old), SWEEP_BUDGET);
            }
            let base = Instant::now();
            let mut restores = RestoreLoop::default();
            let (mut first, mut statements) = (None, 0usize);
            for n in 0..run as u64 {
                let read = bed
                    .pass(&control, sweep_round(&mut restores, base, n), bed.t)
                    .await;
                if read.ids.contains(&RestoreBed::first_page("r_edited")) {
                    first = Some(n as usize);
                    break;
                }
                if moves {
                    // the one statement of the sweep: every junk row a second further back, behind the cursor
                    // (which stands on the stamp the rows had) and in front of the request
                    assert_eq!(
                        restamp(-1),
                        SWEEP_BUDGET,
                        "{cell}: one budget of rows moves"
                    );
                    statements += 1;
                }
            }
            if moves {
                assert_eq!(
                    first, None,
                    "{cell}: {run} sweeps, {statements} UPDATE statements of {SWEEP_BUDGET} rows: the request is read by none"
                );
                assert_eq!(bed.live("p/a"), 0, "{cell}: the request never ran");
                assert_eq!(statements, run, "{cell}: one statement a sweep");
            } else {
                assert_eq!(
                    first,
                    Some(1),
                    "{cell}: the first sweep reads the thousand rows, the second the request"
                );
                assert_eq!(bed.live("p/a"), 1, "{cell}: the request ran");
            }
        }
    }
}
