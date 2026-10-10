//! Repair (§5): this node rebuilds its missing or corrupt pieces from its peers, rate-capped (50 MB/s
//! by default). Also the leader's retention tick (D48: flag -> cold -> purge, never early) and the cold
//! mover that copies pieces of cold tombstones into cold volumes.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azlin_proto::raft::{
    RaftRequest, RaftResponse, CANCELLED_BUCKET_SECS, DELETE_FLAG_SECS, UPLOAD_EXPIRY_SECS,
};

use super::{datapath, Node, NodeError};
use crate::util::now;

#[derive(Default)]
pub struct RepairState {
    pub bytes_left: AtomicU64,
    pub rate: AtomicU64,
    pub running: AtomicBool,
    pub last_scrub_at: AtomicU64,
    pub repaired: AtomicU64,
    pub kick: tokio::sync::Notify,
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
}

pub async fn run(node: Arc<Node>) {
    let cap = node
        .cfg
        .dev
        .repair_rate_bytes
        .unwrap_or(50 * 1024 * 1024)
        .max(1024);
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            _ = node.repair.kick.notified() => {}
        }
        let (ready, _) = node.is_ready();
        if !ready {
            continue;
        }
        let slot = node.my_slot();
        let ids = match node.sm.lock().missing_for_slot(slot, 64) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("repair: {e}");
                continue;
            }
        };
        if ids.is_empty() {
            node.repair.idle();
            continue;
        }
        let left = node.sm.lock().missing_bytes(slot).unwrap_or(0) as u64;
        if node.repair.busy(left) {
            log::warn!(target: "azlin::repair_started", "repair started: {} chunks to rebuild for slot {slot}", ids.len());
        }
        let started = Instant::now();
        let mut done_bytes = 0u64;
        for id in ids {
            let chunk = match node.sm.lock().chunk(&id) {
                Ok(Some(c)) => c,
                _ => continue,
            };
            match datapath::rebuild_piece(&node, &chunk, slot).await {
                Ok(piece) => {
                    let len = piece.len() as u64;
                    match node.store.put_piece(id, piece, false).await {
                        Ok(loc) => {
                            if let Err(e) = node
                                .propose(RaftRequest::PieceRelocated {
                                    chunk_id: id,
                                    slot,
                                    locator: Some(loc),
                                })
                                .await
                            {
                                log::warn!("repair: could not record piece: {e}");
                            } else {
                                node.repair.repaired.fetch_add(1, Ordering::Relaxed);
                                done_bytes += len;
                            }
                        }
                        Err(e) => log::warn!("repair: store: {e}"),
                    }
                }
                Err(e) => log::debug!(
                    "repair: chunk {} not rebuildable yet: {e}",
                    azlin_proto::hex(&id)
                ),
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
        if node.sm.lock().missing_count(Some(slot)).unwrap_or(0) == 0 {
            log::warn!(target: "azlin::repair_finished", "repair finished for slot {slot}");
            node.repair.finished();
        }
    }
}

/// One retention tick proposed by the leader: windows from the bucket's retention days (dev builds can
/// shorten them through `node.toml`). Returns the apply result.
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
        let _ = node
            .propose(RaftRequest::BucketPurge {
                bucket: b.name.clone(),
                at: t,
            })
            .await;
    }
    Ok(r)
}

/// Restore requests queued by the token server (D38, §18.7): the leader applies them through Raft.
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
        Err(_) => return, // the table only exists once a restore was requested
    };
    for r in rows.iter() {
        let bucket = r.str("bucket");
        if !buckets.contains(&bucket) {
            continue;
        }
        let id = r.str("id");
        let t = now();
        // AZLINSEC17 fix 5: only a request the token server signed (a Turso writer could otherwise
        // tombstone any prefix of any bucket of this block)
        let (prefix, as_of, at) = (r.str("prefix"), r.i64("as_of"), r.i64("requested_at"));
        let msg = azlin_proto::rowsig::restore_msg(&id, &bucket, &prefix, as_of, at);
        let sig = r.opt_str("sig");
        if let Err(why) = st.trust.check_row(&msg, sig.as_deref(), t, st.overlap) {
            let sql = "update restore_requests set status = 'refused', error = ? where id = ? and status = 'queued'";
            let error = format!("refused: {why}");
            let _ = client
                .execute(sql, azlin_proto::args![error, id.clone()])
                .await;
            log::warn!(target: "azlin::restore", "restore {id}: refused ({why})");
            continue;
        }
        let res = node
            .propose(RaftRequest::Restore {
                bucket,
                prefix: r.str("prefix"),
                as_of: r.i64("as_of"),
                at: t,
            })
            .await;
        let (status, objects, error) = match res {
            Ok(RaftResponse::Restored { objects }) => ("done", Some(objects as i64), None),
            Ok(other) => ("failed", None, Some(format!("{other:?}"))),
            Err(e) => ("failed", None, Some(e.to_string())),
        };
        let _ = client
            .execute("update restore_requests set status = ?, done_at = ?, objects = ?, error = ? where id = ?", azlin_proto::args![status, t, objects, error, id.clone()])
            .await;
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

/// Copies pieces of cold tombstones into cold volumes (D48: live volumes stay dense).
pub async fn cold_move(node: &Node) {
    let slot = node.my_slot();
    let pending = match node.sm.lock().cold_pending(slot, 256) {
        Ok(p) => p,
        Err(e) => {
            log::warn!("cold mover: {e}");
            return;
        }
    };
    let mut moves = Vec::new();
    for (chunk, loc) in pending {
        match node.store.get_piece(&loc).await {
            Ok(data) => match node.store.put_piece(chunk.id, data, true).await {
                Ok(new_loc) => moves.push((chunk.id, new_loc)),
                Err(e) => log::warn!("cold mover: write: {e}"),
            },
            Err(e) => log::debug!("cold mover: read: {e}"),
        }
    }
    if !moves.is_empty() {
        let n = moves.len();
        if let Err(e) = node.propose(RaftRequest::ColdMoved { slot, moves }).await {
            log::warn!("cold mover: record: {e}");
        } else {
            log::info!("cold mover: moved {n} pieces to cold volumes");
        }
    }
}

/// SMART values of the disk behind a data directory (ATA PASS-THROUGH over `SG_IO`, Linux only, §7.8).
#[derive(Debug, Clone, Default)]
pub struct Smart {
    pub healthy: bool,
    pub reallocated: Option<i64>,
    pub pending: Option<i64>,
    pub temp_c: Option<i64>,
    pub power_on_hours: Option<i64>,
    pub io_errors: Option<i64>,
}

pub fn smart_snapshot(dir: &std::path::Path) -> Smart {
    #[cfg(target_os = "linux")]
    {
        if let Some(s) = super::smart::read_for_mount(dir) {
            return s;
        }
    }
    let _ = dir;
    Smart {
        healthy: true,
        ..Default::default()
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
    fn a_finished_repair_leaves_nothing_for_the_upgrade_gate_to_wait_for() {
        // chaos mixed-versions: n2 repaired 38 chunks after its re-exec, then waited "own repair
        // still running" for the rest of the run, because bytes_left kept the first pass's figure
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
