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
    leader_next, RestoreNext, RestoreRan, RestoreStatus, FINISH_SQL, REFUSE_SQL,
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

/// How long a bucket keeps a deleted version (K8-6), from its row's retention (`retention`, a
/// count of days as the row holds it): the setting within
/// [`RETENTION_DAYS_MIN`]..=[`RETENTION_DAYS_MAX`] days, as a span that never wraps (RF8).
pub fn purge_window(retention: i64) -> azlin_proto::units::Secs {
    let days = retention.clamp(RETENTION_DAYS_MIN, RETENTION_DAYS_MAX);
    azlin_proto::units::Days::from_i64(days).map_or(
        azlin_proto::units::Secs::ZERO,
        azlin_proto::units::Days::secs,
    )
}

/// Each bucket's purge cutoff for a retention tick at `t` (its deleted versions older than it go),
/// `dev_window` replacing every bucket's window in dev builds. None while this node's clock sync
/// fails (`time_sync_failed`): a leader whose clock may run ahead purges nothing, since a cutoff
/// from a clock ahead takes deleted versions still inside their window.
pub fn retention_cutoffs(
    t: i64,
    buckets: &[(String, i64)],
    dev_window: Option<i64>,
    time_sync_failed: bool,
) -> Option<Vec<(String, i64)>> {
    if time_sync_failed {
        return None;
    }
    Some(
        buckets
            .iter()
            .map(|(name, days)| {
                let window = dev_window.unwrap_or_else(|| purge_window(*days).to_i64());
                (name.clone(), t.saturating_sub(window))
            })
            .collect(),
    )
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
            .map(|b| (b.name.clone(), b.retention_days.to_i64()))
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
/// the age of its control state, the cold flag's delay, each bucket's retention days, the buckets
/// cancelled long enough to purge, a dev build's window, init's status document (whose clock
/// sync may fail), whether every node reads the paged entries, and a page's rows.
pub struct RetentionInputs {
    pub t: i64,
    /// How old the control state is ([`control_age`]): a purge waits for a fresh one
    /// ([`PURGE_CONTROL_MAX_AGE`]).
    pub control_age: azlin_proto::units::Secs,
    pub flag: i64,
    pub buckets: Vec<(String, i64)>,
    pub cancelled: Vec<String>,
    pub dev_window: Option<i64>,
    pub init_status: Option<azlin_proto::admin_doc::NetStatus>,
    pub paged: bool,
    pub limit: u32,
}

/// The retention tick's loop over `propose` (the node's, or a test's): nothing at all while
/// init's status says the clock sync fails (a clock ahead would purge versions inside their
/// window); else the tick in pages until one says nothing is left (or whole, before protocol 6),
/// then each cancelled bucket's purge. The tick's answer.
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
    let Some(purge) = retention_cutoffs(t, &i.buckets, i.dev_window, time_sync_failed) else {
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
pub fn queued_restores_stmt(blocks: &[i64]) -> azlin_proto::hrana::Stmt {
    let marks = vec!["?"; blocks.len()].join(", ");
    let queued = RestoreStatus::Queued.as_str();
    azlin_proto::hrana::Stmt::new(
        format!(
            "select r.* from restore_requests r join buckets b on b.name = r.bucket \
             where r.status = '{queued}' and b.block_id in ({marks}) \
             order by r.requested_at limit {RESTORE_WINDOW}"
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
/// be gone.
pub const RESTORE_SWEEP_WINDOW: azlin_proto::units::Secs = azlin_proto::units::Secs::hours(1);
/// The most rows one page of a sweep reads, newest first.
pub const RESTORE_SWEEP_ROWS: u32 = 200;
/// The most pages one sweep reads: 5 of [`RESTORE_SWEEP_ROWS`] rows, so a sweep reads and checks at
/// most 1,000 rows (about 150 KB and a few hundred milliseconds of signature checks at the very
/// worst, once a minute), whatever a node token wrote into the table (X-DELTA-OFFSITE4-1). An
/// honest window holds a handful of rows (a customer's restore is rare and a leader ends each within
/// seconds), so one page was all a sweep ever read until 200 junk rows hid a real request behind
/// them. Now SQL keeps out the rows that have no shape the token server writes
/// ([`azlin_proto::restore_status::stamp_shape_sql`], [`azlin_proto::restore_status::sig_shape_sql`]),
/// and a junk row that has it costs one failed check of the thousand: a pass that does not end in one
/// sweep goes on from where it stopped at the next ([`SweepPass`]), so every row of the window is
/// reached, and the work of a sweep never grows. A window that needs more than the hour's 60 sweeps
/// (60,000 well-formed rows no honest drive writes) outlasts the budget; it is answered by saying so
/// ([`RestoreMemory::say_unsaid`]), not by more work.
pub const RESTORE_SWEEP_PAGES: u32 = 5;
/// How often the leader's restore loop runs a round: it reads the queue every round.
pub const RESTORE_ROUND: Duration = Duration::from_secs(3);
/// Rounds of [`retention_loop`] ([`RESTORE_ROUND`] each) between two sweeps: about a minute. A leader
/// that has just taken over sweeps at once.
pub const RESTORE_SWEEP_EVERY: u32 = 20;
/// Twice the time between two sweeps of a loop nothing delays. A longer gap is a delay (one large
/// restore, a control database that did not answer): the pass in progress is not gone on with, a new
/// one starts from the top with a longer reach ([`RestoreMemory::open_pass`]).
const SWEEP_ON_TIME: Duration =
    Duration::from_secs(RESTORE_SWEEP_EVERY as u64 * RESTORE_ROUND.as_secs() * 2);

/// Whether round number `round` of the leader's loop sweeps (the first one, then every
/// [`RESTORE_SWEEP_EVERY`]).
pub fn sweeps(round: u32) -> bool {
    round.is_multiple_of(RESTORE_SWEEP_EVERY)
}

/// Where a pass over the sweep's window stands: the last row of the page read before, in the order the
/// sweep reads (newest first, the id breaking a tie), so the next page is the rows after it. A
/// position and no row: a row deleted or edited meanwhile moves nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepCursor {
    /// The row's `requested_at`: the token server's stamp.
    stamp: UnixSecs<azlin_proto::units::WorkerClock>,
    id: String,
}

impl SweepCursor {
    /// The position of `row`, a row of [`swept_restores_stmt`].
    pub fn of(row: azlin_proto::hrana::Row<'_>) -> SweepCursor {
        SweepCursor {
            stamp: UnixSecs::new(row.i64("requested_at")),
            id: row.str("id"),
        }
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

/// The requests of the blocks the leader holds whose row does NOT say `queued`, newest first, one page
/// of [`RESTORE_SWEEP_ROWS`] after `after` (the index `restore_requests_window`): what a sweep asks the
/// replica about, because the word may be a node's (REVIEW28 X-AR2-A4). Only rows of the shape the
/// token server writes ([`azlin_proto::restore_status::stamp_shape_sql`]: an integer stamp, not after
/// the database's now plus five minutes; [`azlin_proto::restore_status::sig_shape_sql`]: a `sig` of a
/// signature's length): a node token's junk row with a text stamp, a far-future one, no `sig` or a
/// short one sorted before every real request of a newest-first read, and 200 of them hid a real
/// request for good (X-DELTA-OFFSITE4-1). Two reaches, both cut by the control database's clock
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
    use azlin_proto::hrana::Value;
    let marks = vec!["?"; blocks.len()].join(", ");
    let queued = RestoreStatus::Queued.as_str();
    let ended = RestoreStatus::ALL
        .iter()
        .filter(|s| s.finished())
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let now = azlin_proto::control::DB_NOW_SQL;
    let (window, max_age) = (window.get(), RESTORE_MAX_AGE.get());
    let stamp = azlin_proto::restore_status::stamp_shape_sql("r.requested_at", now);
    let sig = azlin_proto::restore_status::sig_shape_sql("r.sig");
    let page = if after.is_some() {
        "and (r.requested_at < ? or (r.requested_at = ? and r.id < ?))"
    } else {
        ""
    };
    let mut args: Vec<Value> = blocks.iter().map(|b| Value::Integer(*b)).collect();
    if let Some(c) = after {
        args.push(Value::Integer(c.stamp.get()));
        args.push(Value::Integer(c.stamp.get()));
        args.push(Value::Text(c.id.clone()));
    }
    azlin_proto::hrana::Stmt::new(
        format!(
            "select r.* from restore_requests r join buckets b on b.name = r.bucket \
             where r.status <> '{queued}' and b.block_id in ({marks}) and {stamp} and {sig} \
             and (r.requested_at >= {now} - {window} \
                  or (r.requested_at >= {now} - {max_age} and r.status not in ({ended}))) \
             {page} order by r.requested_at desc, r.id desc limit {RESTORE_SWEEP_ROWS}"
        ),
        args,
    )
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
    /// Rows told one by one in this round, and rows that did not verify and were left unsaid because
    /// the round had its [`RESTORE_TELL_MAX`] ([`RestoreMemory::first_telling`]).
    said: usize,
    unsaid: usize,
    /// The sweep of this round read the window to its end: the told requests it did not meet are
    /// forgotten once the round has met the ones it did ([`RestoreMemory::after_round`]).
    pass_ended: bool,
}

/// How many rows of one round are told one by one that do not verify: the rest are counted and told
/// in one event ([`RestoreMemory::say_unsaid`]). A node token that fills the window with rows of its
/// own costs the leader a check each and the operator one event, not a thousand a minute that push
/// out the events the operator needs (the buffer holds [`crate::util::logging::EVENTS_MAX`]).
pub const RESTORE_TELL_MAX: usize = 20;

/// How many rounds (3 s each: about an hour) pass between two `schema_behind` events of one spell:
/// the page closes a day after the last notice, so a database that stays behind keeps it open.
pub const SCHEMA_SAY_EVERY: u32 = 1_200;

/// The most request ids [`RestoreMemory`] keeps. A memory cleared at the end of every pass holds at
/// most what the window held and what the queue's rounds refused since, so it never gets here; if it
/// did, a row is told again rather than not at all.
const TOLD_MAX: usize = 1_000;

impl RestoreMemory {
    /// A new round: its tellings are counted from nothing.
    fn begin_round(&mut self) {
        self.said = 0;
        self.unsaid = 0;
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

    /// The rows that did not verify and were not told one by one in this round, told in one event.
    fn say_unsaid(&mut self) {
        let n = std::mem::take(&mut self.unsaid);
        if n == 0 {
            return;
        }
        crate::event!(
            log::Level::Warn,
            "restore_altered",
            "restore: {n} more rows of the window do not verify and are not told one by one (at most {RESTORE_TELL_MAX} a round): a node token wrote rows of its own into restore_requests, or edited customers' requests; nothing is run for them and nothing is written, and a restore a customer asked for may not have run: look at who wrote them, rotate that node's token, and have the customers ask again"
        );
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

    /// The pass this sweep reads, at `now` on the loop's monotonic clock. The one in progress goes on
    /// where it stopped while the loop swept on schedule. Otherwise a new one starts from the top
    /// (the cursor wraps around), reaching back the hour plus the time since this leader's last
    /// sweep, up to [`RESTORE_MAX_AGE`] (X-DELTA-OFFSITE4-1): the rows made since the window of that
    /// sweep began were all in it, and a leader that led without a break since knows no restore ran
    /// for them but its own. A leader that has just taken over has no last sweep and reaches back the
    /// hour. The span is the loop's own monotonic one: no wall clock decides what is selected, and the
    /// statement's bounds are the database's.
    fn open_pass(&mut self, now: Instant) -> SweepPass {
        let gap = self.last_sweep.map(|t| now.saturating_duration_since(t));
        match (self.pass.take(), gap) {
            (Some(pass), Some(gap)) if gap <= SWEEP_ON_TIME => pass,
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
/// is asked only once a request was found and says what the rows are decided with.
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
    let RestorePlan { sweep, now, memory } = plan;
    memory.begin_round();
    // the queue, every round: a failure is said and the round tried again, never "nothing queued"
    let mut rows = match queued_restores(query(queued_restores_stmt(blocks)).await) {
        Read::Found(rows) => rows,
        // the schema is behind: no empty queue, an event that pages and a round without work
        Read::Absent => {
            memory.say_behind();
            return;
        }
        Read::Failed(e) => {
            log::warn!(target: "azlin::restore", "{e}; tried again on the next round");
            return;
        }
    };
    if sweep {
        // the sweep is a second look: a page that does not read is said and the pass goes on at the
        // next sweep, the queue is still worked
        let mut pass = memory.open_pass(now);
        let (mut pages, mut read, mut done) = (0u32, false, false);
        while pages < RESTORE_SWEEP_PAGES && !done {
            pages += 1;
            let stmt = swept_restores_stmt(blocks, pass.window, pass.cursor.as_ref());
            match queued_restores(query(stmt).await) {
                Read::Found(page) => {
                    read = true;
                    // a page that is not full is the window's end: the cursor wraps around
                    done = page.rows.len() < RESTORE_SWEEP_ROWS as usize;
                    pass.cursor = page.iter().last().map(SweepCursor::of);
                    rows.rows.extend(page.rows);
                }
                // the table or a column is gone: no empty window, and the pass starts again at the
                // top once the database is back (the pass in hand is dropped)
                Read::Absent => {
                    memory.say_behind();
                    return;
                }
                Read::Failed(e) => {
                    log::warn!(target: "azlin::restore", "the sweep of restore requests: {e}; tried again in a minute");
                    break;
                }
            }
        }
        memory.close_pass(now, pass, done, read);
    }
    // every statement read: the database has what this release needs, a spell is over
    memory.behind = None;
    let round = round().await;
    restore_rows(&rows, &round, memory, propose, set_status, applied).await;
    memory.after_round();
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
        let bucket = r.str("bucket");
        if !round.buckets.contains(&bucket) {
            continue;
        }
        let id = r.str("id");
        // what the row says now: a report, a node may have written it. It selects which rows are
        // worth a refusal below and is told to `leader_next`; it never cancels a request
        let word = r.str("status");
        let queued = word == RestoreStatus::Queued.as_str();
        // Only a request the token server signed counts. Otherwise a Turso writer could tombstone
        // any prefix of any bucket of this block.
        let (prefix, as_of, at) = (r.str("prefix"), r.i64("as_of"), r.i64("requested_at"));
        let msg = azlin_proto::rowsig::restore_row_msg(&r);
        let sig = r.opt_str("sig");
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
        let row = |id: &str, bucket: &str, sig: Option<String>| {
            vec![
                Value::Text(id.into()),
                Value::Text(bucket.into()),
                Value::Text("p/".into()),
                Value::Integer(t - 20),
                Value::Integer(t - 5),
                Value::Text("queued".into()),
                sig.map(Value::Text).unwrap_or(Value::Null),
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
                ("huge".into(), i64::MAX),
                ("neg".into(), i64::MIN),
                ("ok".into(), 30),
            ],
            None,
            false,
        )
        .unwrap();
        assert_eq!(cut[0], ("huge".into(), t - RETENTION_DAYS_MAX * 86_400));
        assert!(
            cut[0].1 < t,
            "K8-6: a cutoff in the future purges everything"
        );
        assert_eq!(cut[1], ("neg".into(), t - RETENTION_DAYS_MIN * 86_400));
        assert_eq!(cut[2], ("ok".into(), t - 30 * 86_400));
        // a dev build's short window stays the dev build's
        let dev = retention_cutoffs(t, &[("b".into(), 30)], Some(60), false).unwrap();
        assert_eq!(dev[0].1, t - 60);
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
            buckets: vec![("b".into(), 30), ("gone".into(), 30)],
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
                Value::Text(id.into()),
                Value::Text("b".into()),
                Value::Text("p/".into()),
                Value::Integer(requested_at - 10),
                Value::Integer(requested_at),
                Value::Text("queued".into()),
                Value::Text(sig),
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
            buckets: vec![("gone".into(), 30)],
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
        let ids: Vec<String> = q
            .query_map(rusqlite::params_from_iter(params), |r| r.get("id"))
            .unwrap()
            .map(Result::unwrap)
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

        /// The columns of a `select r.*` of `restore_requests` the loop reads.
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
            vec![
                Value::Text(id.into()),
                Value::Text("b".into()),
                Value::Text("p/".into()),
                Value::Integer(at - 15),
                Value::Integer(at),
                Value::Text(status.into()),
                Value::Text(sig),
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
                        Ok(match r.get_ref(i)? {
                            rusqlite::types::ValueRef::Integer(n) => Value::Integer(n),
                            rusqlite::types::ValueRef::Text(t) => {
                                Value::Text(String::from_utf8_lossy(t).into_owned())
                            }
                            _ => Value::Null,
                        })
                    })
                    .collect::<rusqlite::Result<Vec<Value>>>()
            })
            .map_err(refused)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(refused)?;
        Ok(azlin_proto::hrana::Rows {
            cols,
            rows,
            ..Default::default()
        })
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
                .map(|r| r.str("id"))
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
        let after = SweepCursor::of(page.iter().last().expect("a full page"));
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
            use std::cell::RefCell;
            let buckets = vec!["b".to_string(), "b2".to_string()];
            let ids = RefCell::new(Vec::new());
            let writes = RefCell::new(Vec::new());
            restore_pass(
                plan,
                &[1],
                |stmt| {
                    let answer = control_query(control, &stmt);
                    if let Ok(rows) = &answer {
                        read.set(read.get() + rows.rows.len());
                    }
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
        .map(|r| r.str("id"))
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
}
