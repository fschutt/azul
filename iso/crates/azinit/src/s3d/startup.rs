//! The node's start in stages (ARCH27 RF3; K4-7, K4-8): what serves or acts on the cluster waits
//! until what it rests on is loaded and looked at, instead of each loop guessing on its first pass.
//!
//! - [`Stage::Loaded`]: the state home, the control cache, the release floor, meta.db and the Raft
//!   log are open (`s3d::start` builds the node only then).
//! - [`Stage::PlacedOpen`]: the placed storage is decided: the shard store is open, or the map
//!   names no shard disk of this server and its writes take the block path. Before, a write is
//!   refused (503) instead of landing in the v1 block layout outside the placement (K4-7).
//! - [`Stage::Observed`]: the node looked at the cluster and at its disks once: the metadata
//!   group's liveness table is in its overlay, and the disk monitor's first look ended. The first
//!   PG pass, the first drain advice (which replaces this server's advice in the group: before the
//!   first look it withdrew it cluster-wide, K4-8) and a resumed compaction take an [`Observed`].
//! - Serving: `/health` answers ready once the placed storage is decided and the liveness overlay
//!   is in, with the rest of the readiness ([`super::Readiness`]).

use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Notify;

/// How far the node's start got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Loaded,
    PlacedOpen,
    Observed,
}

/// The node's start ([`super::Node::startup`]).
#[derive(Debug, Default)]
pub struct Startup {
    placed_decided: AtomicBool,
    overlay_seen: AtomicBool,
    disks_seen: AtomicBool,
    changed: Notify,
}

/// Proof that the node looked at the cluster's liveness and at its own disks once since it
/// started ([`Startup::observed`]).
#[derive(Debug, Clone, Copy)]
pub struct Observed(());

impl Startup {
    pub fn stage(&self) -> Stage {
        if !self.placed_decided.load(Ordering::Acquire) {
            return Stage::Loaded;
        }
        if self.overlay_seen.load(Ordering::Acquire) && self.disks_seen.load(Ordering::Acquire) {
            Stage::Observed
        } else {
            Stage::PlacedOpen
        }
    }

    fn set(&self, flag: &AtomicBool) {
        if !flag.swap(true, Ordering::AcqRel) {
            self.changed.notify_waiters();
        }
    }

    /// The shard store is open, or the map names no shard disk of this server.
    pub fn placed_decided(&self) {
        self.set(&self.placed_decided);
    }

    /// The liveness loop put the group's table into the overlay (or there is no map to look at).
    pub fn overlay_seen(&self) {
        self.set(&self.overlay_seen);
    }

    /// The disk monitor's first look ended.
    pub fn disks_seen(&self) {
        self.set(&self.disks_seen);
    }

    /// Whether a write may take the block path when the placed storage is not open: only once the
    /// start decided that this server has none (K4-7).
    pub fn block_path_decided(&self) -> bool {
        self.placed_decided.load(Ordering::Acquire)
    }

    /// The proof, when the start got that far.
    pub fn observed_now(&self) -> Option<Observed> {
        (self.stage() == Stage::Observed).then_some(Observed(()))
    }

    /// Waits until the node looked at the cluster and its disks once.
    pub async fn observed(&self) -> Observed {
        loop {
            // registered before the look, so a change in between is not missed
            let changed = self.changed.notified();
            if let Some(o) = self.observed_now() {
                return o;
            }
            changed.await;
        }
    }

    /// Why the node does not serve clients yet; none once it may.
    pub fn not_serving(&self) -> Option<&'static str> {
        if !self.placed_decided.load(Ordering::Acquire) {
            return Some("starting: the shard disks are not open yet");
        }
        if !self.overlay_seen.load(Ordering::Acquire) {
            return Some("starting: the cluster's liveness is not in yet");
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RF3's start-up order: nothing serves before the placed storage is decided and the
    /// liveness is in; what acts on the cluster waits for the disks' first look too.
    #[tokio::test]
    async fn rf3_the_start_goes_through_its_stages_in_order() {
        let s = std::sync::Arc::new(Startup::default());
        assert_eq!(s.stage(), Stage::Loaded);
        assert!(s.not_serving().is_some());
        assert!(!s.block_path_decided());
        let waiter = tokio::spawn({
            let s = s.clone();
            async move {
                s.observed().await;
            }
        });
        s.overlay_seen();
        s.disks_seen();
        assert_eq!(
            s.stage(),
            Stage::Loaded,
            "observed before the placed storage"
        );
        s.placed_decided();
        assert_eq!(s.stage(), Stage::Observed);
        assert_eq!(s.not_serving(), None);
        tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
            .await
            .expect("the waiter woke")
            .unwrap();
    }

    /// K4-8: the first drain advice waits for the disk monitor's first look; before it, this
    /// server's advice in the group (which a report replaces) was withdrawn cluster-wide.
    #[tokio::test]
    async fn k4_8_the_first_drain_advice_waits_for_the_disks_first_look() {
        let s = std::sync::Arc::new(Startup::default());
        s.placed_decided();
        s.overlay_seen();
        assert_eq!(s.not_serving(), None, "serving needs no disk look");
        assert!(s.observed_now().is_none());
        let early = tokio::time::timeout(std::time::Duration::from_millis(200), s.observed()).await;
        assert!(early.is_err(), "observed before the disks' first look");
        s.disks_seen();
        assert!(s.observed_now().is_some());
    }

    /// K4-7: a write takes the block path only once the start decided the server has no
    /// placed storage.
    #[test]
    fn k4_7_the_block_path_waits_for_the_placed_decision() {
        let s = Startup::default();
        assert!(!s.block_path_decided());
        assert_eq!(
            s.not_serving(),
            Some("starting: the shard disks are not open yet")
        );
        s.placed_decided();
        assert!(s.block_path_decided());
    }
}
