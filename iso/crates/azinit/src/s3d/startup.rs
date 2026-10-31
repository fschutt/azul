//! The node's start in stages (ARCH27 RF3; K4-7, K4-8): what serves or acts on the cluster waits
//! until what it rests on is loaded and looked at, instead of each loop guessing on its first pass.
//!
//! - [`Stage::Loaded`]: the state home, the control cache, the release floor, meta.db and the Raft
//!   log are open (`s3d::start` builds the node only then).
//! - [`Stage::PlacedOpen`]: the placed storage is decided: the shard store is open, or the map
//!   names no shard disk of this server and its writes take the block path. Before, a write is
//!   refused (503) instead of landing in the v1 block layout outside the placement (K4-7).
//! - [`Stage::Observed`]: the metadata group's liveness table is in the node's overlay. `/health`
//!   answers ready only from here (with the rest of [`super::Readiness`]), and the first PG pass
//!   waits for it (an [`Observed`]): before, it took every other server's disks as up.
//! - Apart from the stages, the disk monitor's first good look ([`Startup::disks_looked`]): this
//!   server's drain advice goes to the group only after it. A report replaces the reporter's advice,
//!   so an empty one before the look withdrew it cluster-wide (K4-8). A look that fails is no look.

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
    disks_looked: AtomicBool,
    changed: Notify,
}

/// Proof that the placed storage is decided and the cluster's liveness is in the overlay
/// ([`Startup::observed`]).
#[derive(Debug, Clone, Copy)]
pub struct Observed(());

impl Startup {
    pub fn stage(&self) -> Stage {
        if !self.placed_decided.load(Ordering::Acquire) {
            return Stage::Loaded;
        }
        if self.overlay_seen.load(Ordering::Acquire) {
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

    /// The disk monitor's first look ended well (every disk listed and looked at).
    pub fn disks_seen(&self) {
        self.set(&self.disks_looked);
    }

    /// Whether this server's drain advice may go to the group: the disk monitor looked at its
    /// disks once since the start (K4-8).
    pub fn disks_looked(&self) -> bool {
        self.disks_looked.load(Ordering::Acquire)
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

    /// Waits until the placed storage is decided and the liveness is in.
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
        match self.stage() {
            Stage::Loaded => Some("starting: the shard disks are not open yet"),
            Stage::PlacedOpen => Some("starting: the cluster's liveness is not in yet"),
            Stage::Observed => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RF3's start-up order: nothing serves before the placed storage is decided and the
    /// liveness is in, and the first PG pass waits for the same.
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

    /// K4-8: the drain advice waits for the disk monitor's first good look; serving and the first
    /// pass do not.
    #[test]
    fn k4_8_the_first_drain_advice_waits_for_the_disks_first_look() {
        let s = Startup::default();
        s.placed_decided();
        s.overlay_seen();
        assert_eq!(s.not_serving(), None, "serving needs no disk look");
        assert!(s.observed_now().is_some());
        assert!(!s.disks_looked(), "advice before the disks' first look");
        s.disks_seen();
        assert!(s.disks_looked());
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

    /// The text of function `name` in `src`: from its line to the closing brace at its own
    /// indentation.
    fn fn_text<'a>(src: &'a str, name: &str) -> &'a str {
        let at = src
            .find(&format!("fn {name}("))
            .or_else(|| src.find(&format!("fn {name}<")))
            .unwrap_or_else(|| panic!("no fn {name}"));
        let line = src[..at].rfind('\n').map_or(0, |i| i + 1);
        let indent: String = src[line..].chars().take_while(|c| *c == ' ').collect();
        let close = format!("\n{indent}}}");
        let end = src[at..]
            .find(&close)
            .map_or(src.len(), |e| at + e + close.len());
        &src[line..end]
    }

    /// Where `needle` first is in `text` (none: the check fails with its name).
    fn at(text: &str, needle: &str) -> usize {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle:?} is not there"))
    }

    /// Test review 3: the stages were tested as flags only; deleting the call sites that consult
    /// them left every test green. No unit test builds a whole Node (TLS, control plane, stores), so
    /// these check the call sites themselves, each against the step it must come before:
    /// - write_body takes the block path only after `block_path_decided()` (K4-7: a PUT at
    ///   `Loaded` answers 503, nothing lands in the v1 layout);
    /// - the readiness `/health` and `ping.ready` follow carries `not_serving()`;
    /// - pg::run waits for `observed()` before its first DrainAdvice and its first pass, and
    ///   proposes the advice only after `disks_looked()` (K4-8);
    /// - the disk monitor says it looked only after a look that listed the disks.
    #[test]
    fn the_start_stages_are_consulted_before_the_steps_they_hold() {
        let placed = include_str!("placed.rs");
        let body = fn_text(placed, "write_body");
        assert!(
            at(body, "node.startup.block_path_decided()")
                < at(body, "super::datapath::write_body("),
            "write_body takes the block path before the placed decision"
        );
        assert!(
            body.contains("NodeError::Unavailable"),
            "the refusal is a 503"
        );
        let node = include_str!("mod.rs");
        let ready = fn_text(node, "readiness");
        assert!(
            ready.contains("starting: self.startup.not_serving()"),
            "the readiness ignores the start"
        );
        let pg = include_str!("pg/mod.rs");
        let run = fn_text(pg, "run");
        let waits = at(run, "node.startup.observed().await");
        assert!(
            waits < at(run, "RaftRequest::DrainAdvice"),
            "advice before the start"
        );
        assert!(waits < at(run, ".pass("), "a pass before the start");
        assert!(
            at(run, "node.startup.disks_looked()") < at(run, "RaftRequest::DrainAdvice"),
            "advice before the disks' first look"
        );
        let life = include_str!("disklife.rs");
        let looks = fn_text(life, "run");
        assert_eq!(
            looks.matches("node.startup.disks_seen()").count(),
            1,
            "a look that failed counts as a look"
        );
        assert!(at(looks, "look(&node, &disks).await") < at(looks, "node.startup.disks_seen()"));
    }
}
