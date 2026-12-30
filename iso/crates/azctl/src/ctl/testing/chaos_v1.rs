//! `azctl test chaos --store`: the fault catalogue of the v1 store. Stage 0 is one server with 4+2
//! over its 12 disks (the failure domain is a disk); a few scenarios need the growth stages. Each
//! scenario says what it injects, what must hold afterwards, which `node_events` kinds must reach
//! Turso (no fault may fail silently) and which alert must open. Every scenario ends with the
//! invariants (no acknowledged object lost, never wrong bytes, linearizable CAS keys, every PG
//! healed, bounded resources).
//!
//! A scenario whose features the node does not report yet is pending: `--store` lists it without
//! running it, `--scenario <name>` runs it and fails with what is missing. Most scenarios inject
//! through the per-disk fault layer (`/admin/fault`); the ones that edit files on disk run in
//! process mode only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use azinit::s3d::health::FAKE_FILE;
use azinit::s3d::store::shard::volume as shard_volume;
use azlin_proto::admin_doc::{AuditPass, BurnInView, OffsiteStatus, RestoreState};
use azlin_proto::disklife::burnin::MARKER_FILE;
use azlin_proto::disklife::health::{DiskHealth, Identity, Protocol};
use azlin_proto::disklife::monitor::Level;
use azlin_proto::inventory::BurnInResult;
use azlin_proto::inventory::SmartSummary;
use azlin_proto::needle::{shard_needle_size, shard_payload_at, ShardHeader};
use azlin_proto::outcome::Evidence;
use azlin_proto::pghealth::{ChunkCheck, NodeCheck, Priority, RepairRun, ShardState};
use azlin_proto::placement::liveness::{Liveness, Subject};
use azlin_proto::placement::sign::{MapKey, MapRow};
use azlin_proto::placement::ClusterMap;
use azlin_proto::units::{ByteSize, Millis};
use serde_json::{json, Value};

use super::super::canary::pattern;
use super::super::dev::{self, DevNode};
use super::chaos::{self, Ctx};
use super::dev_helpers::{self as dh, DevView};
use super::invariants::Expect;
use super::load::LoadGen;
use super::proof::{self, Unrun};
use super::store_view::{self as sv, feature as f, kind as k};
use super::window::{self, Acted, Verdict, Window};
use super::{send, Suite};

mod ops;
/// REVIEW27's regression scenarios (`rNN-*`), with the open findings' pending markers.
pub mod review27;
/// REVIEW27's off-site restore scenarios (R15, R44), listed through [`review27`].
mod review27_offsite;

/// Which shape of cluster a scenario runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// One server, 12 disks, 4+2 across the disks.
    Zero,
    /// Three servers in three datacenters (2 shards per datacenter).
    OnePrime,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Zero => "0",
            Stage::OnePrime => "1'",
        }
    }

    /// The fewest nodes the stage needs.
    fn nodes(self) -> usize {
        match self {
            Stage::Zero => 1,
            Stage::OnePrime => 3,
        }
    }
}

/// How a scenario runs.
#[derive(Debug, Clone, Copy)]
pub enum Body {
    /// Under load: set `fault` (a `/admin/fault` disk fault, JSON) on `count` disks, `gap` seconds
    /// apart; hold `hold` seconds; then heal the disks (`heal`) or leave them out (marked failed)
    /// and finish.
    Disks {
        count: usize,
        fault: &'static str,
        gap: u64,
        hold: u64,
        heal: bool,
    },
    /// Under load: arm a crash point on the write path, let the node die there, restart it and
    /// finish.
    Crash { point: &'static str },
    /// Under load: cut the power (every write since its last real sync is lost; `torn`: a random
    /// part of each unsynced tail survives with its last sector scrambled), restart and finish.
    PowerCut { torn: bool },
    /// A block-store scenario that applies unchanged, run against the v1 stack.
    Reuse(&'static str),
    /// A body of its own ([`own`] matches the name).
    Own,
}

/// One scenario of the catalogue: what it injects, what must hold, how it is observed.
#[derive(Debug, Clone, Copy)]
pub struct StoreScenario {
    pub name: &'static str,
    /// What the scenario does to the store.
    pub injects: &'static str,
    /// What must hold afterwards, in words: the expected outcome. Read by people (the
    /// catalogue is its own documentation), not by the code.
    #[allow(dead_code)]
    pub expect: &'static str,
    /// The `node_events` kinds that must reach Turso ([`k`]).
    pub events: &'static [&'static str],
    /// The alert class (`azctl alerts rules`) that must open at the worst moment, if any.
    pub alert: Option<&'static str>,
    /// The features the node must report ([`f`]).
    pub needs: &'static [&'static str],
    pub stage: Stage,
    /// In the quick subset (CI).
    pub quick: bool,
    pub body: Body,
}

// The feature sets most scenarios need.
const INGEST: &[&str] = &[f::INGEST];
const HEALS: &[&str] = &[f::INGEST, f::REPAIR];
const SCRUBS: &[&str] = &[f::INGEST, f::REPAIR, f::SCRUB];
const DRAINS: &[&str] = &[f::INGEST, f::REPAIR, f::LIFECYCLE];
const OFFSITE: &[&str] = &[f::INGEST, f::OFFSITE];
const MAPS: &[&str] = &[f::INGEST, f::PLACEMENT];
const GROWTH: &[&str] = &[f::INGEST, f::PLACEMENT, f::REPAIR, f::MULTI_SERVER];

/// The words every crash scenario must keep.
const CRASH_EXPECT: &str = "every object acknowledged before the crash reads back; the object in flight is whole or absent, never partial; the client's retry succeeds; shards without a commit become garbage, never data";

pub const CATALOGUE: &[StoreScenario] = &[
    // ---- disks dying ------------------------------------------------------------------------
    StoreScenario {
        name: "one-disk-dies",
        injects: "one of the 12 disks is pulled under load and stays out",
        expect: "writes go on (5 receipts from other disks, the next candidate for the dead one); reads go on (any 4 shards); the dead disk's PGs fall to 5 of 6 and heal into the other 11 disks' free space; no page",
        events: &[k::DISK_FAILED, k::REPAIR_STARTED, k::REPAIR_FINISHED],
        alert: Some("disk-failed"),
        needs: HEALS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Disks { count: 1, fault: r#"{"removed": true}"#, gap: 0, hold: 20, heal: false },
    },
    StoreScenario {
        name: "two-disks-die",
        injects: "two disks are pulled 5 s apart under load, before the first has healed",
        expect: "nothing acknowledged is lost; the PGs on both disks fall to 4 of 6 and are repaired before the PGs at 5 of 6; never wrong bytes",
        events: &[k::DISK_FAILED, k::REPAIR_FINISHED],
        alert: Some("disk-failed"),
        needs: HEALS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Disks { count: 2, fault: r#"{"removed": true}"#, gap: 5, hold: 20, heal: false },
    },
    StoreScenario {
        name: "three-disks-die",
        injects: "three disks are pulled within seconds, before any has healed",
        expect: "the PGs holding all three (about 9 % of PGs, C(9,3)/C(12,6)) fall to 3 of 6: their chunks read as errors, never wrong bytes, until the off-site copy restores them; afterwards every acknowledged object reads back and every PG is at 6 of 6 on the 9 disks left",
        events: &[k::DISK_FAILED, k::CHUNK_LOST, k::OFFSITE_REPAIR],
        alert: Some("chunks-lost"),
        needs: &[f::INGEST, f::REPAIR, f::OFFSITE],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "disk-bad-sectors",
        injects: "one disk answers 2 % of reads and writes with EIO (seeded), like a disk with growing bad areas",
        expect: "a read that hits a bad sector is rebuilt from other shards; a failed write goes to the next candidate; no acknowledged shard sits on a write that failed",
        events: &[k::DISK_FAILED],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Disks { count: 1, fault: r#"{"read_eio": {"per_million": 20000}, "write_eio": {"per_million": 20000}, "seed": 1}"#, gap: 0, hold: 15, heal: true },
    },
    StoreScenario {
        name: "disk-latency-tail",
        injects: "one disk at 5-25 ms per I/O with spikes of 2 s on half its I/Os",
        expect: "no acknowledgement waits on the slow disk: the writer acks at 5 receipts and sends the sixth shard later; reads use the first 4 of 5 shards; p99 stays far below the spike",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "disk-slow-then-dead",
        injects: "one disk gets 50 ms slower every 20 I/Os and dies after 200",
        expect: "acknowledgements never wait for the dying disk; when it stops answering it is marked failed and its PGs heal",
        events: &[k::DISK_FAILED],
        alert: Some("disk-failed"),
        needs: HEALS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Disks { count: 1, fault: r#"{"slow_then_dead": {"start_ms": 10, "step_ms": 50, "every": 20, "dead_after": 200}}"#, gap: 0, hold: 30, heal: false },
    },
    StoreScenario {
        name: "disk-vanishes-mid-write",
        injects: "one disk disappears (ENODEV) in the middle of its 20th write",
        expect: "the write in flight fails on that disk only and its shard goes to the next candidate; the half-written needle is never served; the disk's PGs heal",
        events: &[k::DISK_FAILED],
        alert: Some("disk-failed"),
        needs: HEALS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Disks { count: 1, fault: r#"{"vanish_after_writes": 20}"#, gap: 0, hold: 15, heal: false },
    },
    StoreScenario {
        name: "disk-flips-bits-on-write",
        injects: "one disk flips a bit in 5 shards on their way to the platter (a bad cable or controller)",
        expect: "each flipped shard fails its BLAKE3 at its first read or scrub, counts as missing and is rebuilt; no read returns it",
        events: &[k::SHARD_CORRUPT],
        alert: None,
        needs: SCRUBS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Disks { count: 1, fault: r#"{"bitflip_writes": 5, "seed": 3}"#, gap: 0, hold: 10, heal: true },
    },
    StoreScenario {
        name: "disk-misdirected-writes",
        injects: "every 7th write of one disk lands 1 MiB before its place and the disk says it worked",
        expect: "every shard a misdirected write overwrote and every shard that never reached its place is found (a hash mismatch, a hole) and rebuilt; a restart keeps every intact needle after the damage",
        events: &[k::SHARD_CORRUPT],
        alert: None,
        needs: SCRUBS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Disks { count: 1, fault: r#"{"misdirected": {"every": 7, "shift_bytes": 1048576, "backward": true}}"#, gap: 0, hold: 10, heal: true },
    },
    StoreScenario {
        name: "bit-rot-data-shard",
        injects: "a byte of a data shard (position 0-3) rots on disk; a deep scrub runs",
        expect: "reads before the scrub decode around the bad shard and never return its bytes; the deep scrub finds it and repair rewrites it",
        events: &[k::SHARD_CORRUPT],
        alert: None,
        needs: SCRUBS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "bit-rot-parity-shard",
        injects: "a byte of a parity shard (position 4-5) rots on disk; a deep scrub runs",
        expect: "reads never touch a parity shard while the data shards are fine, so only the scrub (or the codeword audit) can find it; it does, and repair rewrites it",
        events: &[k::SHARD_CORRUPT],
        alert: None,
        needs: SCRUBS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "wrong-parity-writer",
        injects: "the ingest path writes 3 chunks with a wrong but self-consistent parity shard (its own hash matches), as a buggy encoder would",
        expect: "`azctl check` and the codeword audit find each one by the chunk BLAKE3 after a decode that uses the parity; repair rewrites them; a degraded read that would need one fails closed instead of returning wrong bytes",
        events: &[k::CHUNK_MISMATCH],
        alert: None,
        needs: &[f::INGEST, f::REPAIR, f::CHECK],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "check-finds-every-fault",
        injects: "on a stopped node: a wrong parity shard (written live before), a shard with a bad hash, a shard whose header names an older epoch, a missing shard",
        expect: "`azctl check` reports each fault in its own class and nothing on the clean store before; repair fixes all four and a second check is clean",
        events: &[k::CHUNK_MISMATCH, k::SHARD_CORRUPT],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS, f::REPAIR, f::CHECK],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    // ---- crashes on the write path ----------------------------------------------------------
    StoreScenario {
        name: "crash-before-append",
        injects: "the node dies just before a shard's bytes are appended",
        expect: CRASH_EXPECT,
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Crash { point: "before_append" },
    },
    StoreScenario {
        name: "crash-after-append",
        injects: "the node dies after a shard is appended and before its batch is synced",
        expect: CRASH_EXPECT,
        events: &[k::STORE_RECOVERED],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Crash { point: "after_append" },
    },
    StoreScenario {
        name: "crash-after-fsync",
        injects: "the node dies after a batch's fdatasync and before any receipt is signed",
        expect: CRASH_EXPECT,
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Crash { point: "after_fsync" },
    },
    StoreScenario {
        name: "crash-after-receipt",
        injects: "the node dies after signing a shard's receipt and before the object's commit",
        expect: CRASH_EXPECT,
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS, f::SESSIONS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Crash { point: "after_receipt" },
    },
    StoreScenario {
        name: "crash-before-commit",
        injects: "the node dies with 5 receipts in hand, before the commit reaches the metadata group",
        expect: CRASH_EXPECT,
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Crash { point: "before_commit" },
    },
    StoreScenario {
        name: "crash-after-commit",
        injects: "the node dies after the commit and before the client hears 200",
        expect: "the object is committed exactly once: the client's retry of the same PUT or commit finds it (a new version for a plain PUT, the first result for a session commit); every acknowledged object reads back",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Crash { point: "after_commit" },
    },
    StoreScenario {
        name: "power-cut",
        injects: "the power is cut under load right after a write, before its sync: every write since its file's last real sync is lost",
        expect: "no receipted shard is lost (a receipt is signed only after the fdatasync, the index row only after it too); every acknowledged object reads back; the cut volume ends where its index ends, so the start has nothing to recover and says nothing",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS],
        stage: Stage::Zero,
        quick: true,
        body: Body::PowerCut { torn: false },
    },
    StoreScenario {
        name: "power-cut-torn-tails",
        injects: "the power is cut and every unsynced tail survives in part, sector-aligned, with its last sector scrambled",
        expect: "the torn needles are cut off or cleared on start, never served and never appended after; no receipted shard is lost",
        events: &[k::STORE_RECOVERED],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS],
        stage: Stage::Zero,
        quick: true,
        body: Body::PowerCut { torn: true },
    },
    StoreScenario {
        name: "lying-fsync-power-cut",
        injects: "one disk's fdatasync lies; then the power is cut, so that disk loses shards it had receipted",
        expect: "the lost shards are found (the light scrub's digests differ, reads miss them) and rebuilt from the other members; no acknowledged object is lost, because 5 receipts never all sit on one disk",
        events: &[k::SHARD_MISSING, k::STORE_RECOVERED],
        alert: None,
        needs: SCRUBS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    // ---- metadata and the control plane ----------------------------------------------------
    StoreScenario {
        name: "ssd-lost",
        injects: "the metadata SSD dies: the node stops, the Raft log and state on the SSD are deleted, the node starts",
        expect: "the Raft log comes back from its second, synchronous copy on an HDD; every object committed before the loss reads back, none is missing",
        events: &[k::META_RESTORED],
        alert: None,
        needs: &[f::INGEST, f::META_SSD, f::META_PROTECT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "raft-log-entry-corrupt",
        injects: "on a stopped node, bytes of committed entries in the Raft log on the SSD are flipped",
        expect: "the entry checksums catch it at start; the node takes the entries from the second copy (never applies a damaged one); every committed object reads back",
        events: &[k::META_CORRUPT, k::META_RESTORED],
        alert: Some("meta-corrupt"),
        needs: &[f::INGEST, f::META_SSD, f::META_PROTECT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "snapshot-corrupt-or-missing",
        injects: "on a stopped node, the newest metadata snapshot is corrupted (then, in a second round, deleted)",
        expect: "the node verifies the snapshot, refuses it, falls back to an older verified one and replays the log from there; every committed object reads back",
        events: &[k::META_CORRUPT, k::META_RESTORED],
        alert: Some("meta-corrupt"),
        needs: &[f::INGEST, f::META_PROTECT],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "sqlite-integrity-fail",
        injects: "on a stopped node, pages of the metadata state database (meta.db) are overwritten",
        expect: "SQLite's integrity check fails at start; the node rebuilds the state from a verified snapshot and the log instead of serving from a damaged file; every committed object reads back",
        events: &[k::META_CORRUPT, k::META_RESTORED],
        alert: Some("meta-corrupt"),
        needs: &[f::INGEST, f::META_PROTECT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "disk-index-corrupt",
        injects: "on a stopped node, one disk's shard index is overwritten (and on a second disk, deleted)",
        expect: "the index is rebuilt from the needles and matches a dump of the old one exactly; every shard is found; reads are right",
        events: &[k::STORE_RECOVERED],
        alert: None,
        needs: &[f::INGEST, f::RECEIPTS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "turso-restore-drill",
        injects: "the control plane is lost: a fresh sqld is filled from our own daily encrypted export",
        expect: "the export decrypts and its drill loads every table; accounts, drives, keys, the signed maps and the disk ledger come back; the nodes keep working against the restored database",
        events: &[],
        alert: None,
        // azctl's own command: no node reports it
        needs: &[],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "abandoned-upload",
        injects: "an upload stops after its shards were receipted and before the commit (the node dies there); the session's expiry passes",
        expect: "the receipted shards no commit names are queued for deletion when the session expires and are gone after GC; the quota they reserved is held after the crash and free again after the GC, to the byte (the room of a bucket with a quota is read before the upload, after the crash and after the GC); nothing committed is touched",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS, f::GC],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "leader-loss-mid-commit",
        injects: "the metadata group's leader is killed while commits are in flight (three voters)",
        expect: "a new leader takes over; each commit in flight is applied once or not at all, and its retry is answered with the first result",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS, f::MULTI_SERVER],
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "turso-down-writes",
        injects: "sqld (Turso) is stopped under load",
        expect: "writes and reads go on: Turso is not in the data path; the events of the outage reach Turso once it is back",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Reuse("turso-down"),
    },
    StoreScenario {
        name: "turso-stale-writes",
        injects: "the node's control cache is older than 24 h",
        expect: "writes are refused with a clear error, reads go on",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Reuse("turso-stale"),
    },
    StoreScenario {
        name: "ingest-crash-mid-upload",
        injects: "the ingest node is killed during a multipart upload, after some parts were acknowledged",
        expect: "after the restart the upload goes on from the acknowledged parts and completes; the object reads back whole",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "client-crash-mid-chunk",
        injects: "a mode (a) client sends 3 of a chunk's 6 shards and dies; it resumes from its journal",
        expect: "the resumed client sends only the positions without a receipt and commits; the shards of the dead attempt that no commit names become garbage after the session expires",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS, f::MODE_A],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    // ---- capacity ---------------------------------------------------------------------------
    StoreScenario {
        name: "disk-full-next-candidate",
        injects: "one disk is full (ENOSPC)",
        expect: "the full disk answers 507 and its shards go to the next candidate, where reads find them; no write fails",
        events: &[k::DISK_FULL],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Disks { count: 1, fault: r#"{"enospc": true}"#, gap: 0, hold: 15, heal: true },
    },
    StoreScenario {
        name: "all-candidates-full",
        injects: "every disk is full",
        expect: "PUTs fail cleanly (507 or 503, never a 200 for an object that is not stored); reads and listings go on; once space is back, writes work again",
        events: &[k::DISK_FULL],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "fill-then-add-bays",
        injects: "the 12 disks are filled to 75 %; 5 disks join in one signed epoch while the load runs",
        expect: "backfill moves about 5/17 of the shards onto the new disks (within 1.2x of `azctl map plan`), one read per shard; the fill drops; nothing is lost and reads go on",
        events: &[k::REPAIR_FINISHED],
        alert: None,
        needs: &[f::INGEST, f::PLACEMENT, f::REPAIR],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "weight-change-storm",
        injects: "six epochs that move disk weights back and forth are signed and published quickly",
        expect: "`azctl map sign` refuses a third unsettled epoch; the nodes settle on the newest epoch; nothing is lost and no PG drops below 5 of 6 because of a move",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::PLACEMENT, f::REPAIR],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    // ---- the disk lifecycle -----------------------------------------------------------------
    StoreScenario {
        name: "smr-disk-refused",
        injects: "a new disk reports itself rotational with TRIM and an SMR model name",
        expect: "admission refuses it with the reason; it never becomes In and receives no shard",
        events: &[k::DISK_REFUSED],
        alert: None,
        needs: &[f::LIFECYCLE],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "burn-in-fails-on-smart-growth",
        injects: "a new disk passes admission, but its reallocated sectors (SMART 5) climb during burn-in",
        expect: "burn-in fails on the SMART comparison and the disk is refused; it never becomes In",
        events: &[k::BURNIN],
        alert: Some("disk-attention"),
        needs: &[f::LIFECYCLE],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "no-burn-in-record-never-in",
        injects: "a disk without our signed burn-in record is set In (`azctl disk state <d> in`, a hand-made map)",
        expect: "`azctl` refuses to sign the map; a map that says In anyway is not honoured by the node for that disk; the disk gets no shard",
        events: &[k::DISK_REFUSED],
        alert: None,
        needs: &[f::PLACEMENT, f::LIFECYCLE],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "no-passed-marker-no-writes",
        injects: "a disk is In in the map, but its burn-in marker is missing; then another disk's marker is copied onto it",
        expect: "the node gives that disk no shards and says why in its status, both times (the writer takes the next candidate); shards already there read; with its own marker back it takes shards again",
        events: &[k::SHARD_DISK, k::DISK_ATTENTION],
        alert: Some("disk-attention"),
        needs: &[f::INGEST, f::LIFECYCLE],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "burn-in-refuses-live-disk",
        injects: "burn-in is started on a disk that holds live shards: while it is In, and once a map takes it Out before its shards moved",
        expect: "burn-in refuses to start both times, naming why (In; live shards); the shards are untouched and read back",
        events: &[k::BURNIN],
        alert: None,
        needs: &[f::INGEST, f::LIFECYCLE],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "drain-on-smart-5",
        injects: "one disk's reallocated sectors (SMART 5) climb from report to report",
        expect: "the disk is drained automatically: its shards are copied away (one read each) while it keeps serving, so no PG drops below 6 of 6 because of the drain",
        events: &[k::DISK_DRAINING],
        alert: Some("disk-attention"),
        needs: DRAINS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "drain-on-smart-197",
        injects: "one disk's pending sectors (SMART 197) climb",
        expect: "drained automatically, as for SMART 5",
        events: &[k::DISK_DRAINING],
        alert: Some("disk-attention"),
        needs: DRAINS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "drain-on-smart-198",
        injects: "one disk's offline uncorrectable sectors (SMART 198) climb",
        expect: "drained automatically, as for SMART 5",
        events: &[k::DISK_DRAINING],
        alert: Some("disk-attention"),
        needs: DRAINS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "drain-on-read-errors",
        injects: "one disk answers 5 % of reads with EIO, past the weekly I/O-error limit",
        expect: "drained automatically; the failed reads were rebuilt from other shards",
        events: &[k::DISK_DRAINING],
        alert: Some("disk-attention"),
        needs: DRAINS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "drain-on-scrub-errors",
        injects: "bytes rot in many needles of one disk; a deep scrub runs",
        expect: "the scrub's bad needles pass the threshold and the disk is drained; the bad shards are rebuilt",
        events: &[k::SHARD_CORRUPT, k::DISK_DRAINING],
        alert: Some("disk-attention"),
        needs: &[f::INGEST, f::REPAIR, f::SCRUB, f::LIFECYCLE],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "drain-on-latency",
        injects: "one disk's reads take 300-800 ms for long enough to count as persistent outliers",
        expect: "drained automatically; user reads stopped waiting on it (first 4 of 5)",
        events: &[k::DISK_DRAINING],
        alert: Some("disk-attention"),
        needs: DRAINS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "drain-on-bad-sectors",
        injects: "every read of one disk's first volume fails with EIO, as bad sectors do; the disk's id file reads fine",
        expect: "drained automatically for its I/O errors; the shards it cannot read are rebuilt at their new homes from the other shards and its copies dropped unread; the disk ends empty and every object reads back",
        events: &[k::DISK_DRAINING],
        alert: Some("disk-attention"),
        needs: DRAINS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "stale-disk-returns",
        injects: "a disk is pulled, its PGs heal elsewhere, objects are deleted; then the disk returns with its old contents",
        expect: "nothing deleted comes back; the returning disk's shards that were rebuilt elsewhere are strays and are deleted once the new holders report them settled; every read is right",
        events: &[k::DISK_FAILED],
        alert: None,
        needs: &[f::INGEST, f::REPAIR, f::GC],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "disk-returns",
        injects: "a disk is pulled under load and its groups heal into the others; objects are written meanwhile; then the same disk is plugged back and `azctl disk rescan` runs",
        expect: "the rescan takes the disk back under its map id (its id file names it); it serves again and takes shards; a deep scrub of it starts; what was rebuilt elsewhere meanwhile goes as strays; every PG at 6 of 6; everything written before, while and after it was out reads back",
        events: &[k::DISK_FAILED, k::DISK_RETURNED],
        alert: Some("disk-failed"),
        needs: HEALS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    // ---- the off-site copy -------------------------------------------------------------------
    StoreScenario {
        name: "offsite-lag",
        injects: "the WebDAV target answers every request 3 s late",
        expect: "writes are not slowed (the copy is not in the ack rule); the lag grows past the test threshold and the offsite-lag alert opens; when the target is fast again the lag returns to near 0",
        events: &[k::OFFSITE_LAG],
        alert: Some("offsite-lag"),
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "offsite-target-down",
        injects: "the WebDAV target answers 503 to everything",
        expect: "writes go on; the copier logs and retries with backoff; it catches up after the target returns, with nothing skipped",
        events: &[k::OFFSITE_ERROR],
        alert: None,
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "offsite-target-full",
        injects: "the WebDAV target answers 507 Insufficient Storage",
        expect: "writes go on; the copier reports the full target as an error event and an alert; nothing counts as copied that was not",
        events: &[k::OFFSITE_ERROR],
        alert: Some("offsite-lag"),
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "offsite-restore-drill",
        injects: "the server is lost: its disks and metadata are wiped; the off-site restore rebuilds it from the copy",
        expect: "every object committed before the copy's lag reads back with its bytes; objects committed within the lag are the only ones that may be missing, and the drill names them",
        events: &[k::OFFSITE_REPAIR],
        alert: None,
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "offsite-replace-drill",
        injects: "the server is lost and rebuilt from the copy (a new metadata group, its log from 1); new objects are written and overwrite old ones; then it is lost again and rebuilt again",
        expect: "the new group copies into its own directory, so the writes after the first rebuild reach the copy although their versions are below the lost group's cursor; the second rebuild reads every object back with its newest bytes, never an older version",
        events: &[k::OFFSITE_REPAIR],
        alert: None,
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "offsite-copy-audit",
        injects: "the WebDAV target loses a copied object and a sidecar and rots another object's bytes behind the copier's back (a lying provider, rot at the provider)",
        expect: "within one audit period (30 s here) an offsite_gap event names the gaps and each is written again from the server; the next audit has nothing to write again; a restore drill afterwards puts back every object with an empty failed list",
        events: &[k::OFFSITE_GAP],
        alert: Some("offsite-gap"),
        needs: OFFSITE,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "offsite-single-chunk-repair",
        injects: "one chunk loses 3 of its 6 shards (beyond parity) while the node serves",
        expect: "reads of that chunk fail closed until the copier fetches its 4 MiB range from the copy and writes 6 new shards; then it reads back; other objects are served throughout",
        events: &[k::CHUNK_LOST, k::OFFSITE_REPAIR],
        alert: Some("chunks-lost"),
        needs: &[f::INGEST, f::OFFSITE, f::REPAIR],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    // ---- S3 semantics under faults ----------------------------------------------------------
    StoreScenario {
        name: "quota-exact-boundary",
        injects: "a bucket with a quota of stored bytes is filled to exactly the quota, then one byte more is written; at the full quota a key is written again at its size, and a multipart upload's part holds bytes until the upload is aborted",
        expect: "the write that reaches the quota exactly succeeds; the next byte is refused with quota_exceeded; the open sessions' reserved bytes count; a re-PUT of a key at its size fits a full bucket; an open upload's part keeps a PUT out until the upload is aborted, then the PUT fits; reads and deletes go on",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "expired-sessions",
        injects: "upload sessions are opened and never committed; the clock passes their expiry",
        expect: "their reserved bytes return to the quota and their chunk ids are queued for deletion; the space comes back after GC",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS, f::GC],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "gc-grace",
        injects: "an object is deleted and, within the retention, copied from its old version; another is deleted for good",
        expect: "the re-referenced chunks are never purged; the other object's bytes come back after retention plus GC; no live shard is ever deleted",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::GC],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "multipart-abort",
        injects: "multipart uploads are aborted after some parts",
        expect: "the parts' reserved bytes return at once; their shards become garbage; the key stays absent",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "edge-sizes",
        injects: "objects of 0 B, 1 B, 4 MiB - 1, 4 MiB, 4 MiB + 1, 3 chunks + 1 B and a large one; ranges across chunk borders",
        expect: "every object and every range reads back exactly, with the right size and ETag",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "small-file-storm",
        injects: "100,000 objects under 16 KiB (5,000 in the quick run)",
        expect: "every one reads back; a full listing has each exactly once; the node's memory stays bounded",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "store-list-under-churn",
        injects: "keys are added and deleted while listings page through them",
        expect: "listing pages stay sorted and free of duplicates",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Reuse("list-under-churn"),
    },
    StoreScenario {
        name: "conflicting-if-match",
        injects: "16 clients compare-and-swap one key with If-Match in rounds",
        expect: "exactly one swap per round wins, the others get 412; the history is linearizable",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "duplicate-commits",
        injects: "the same commit (one session) is sent five times at once, as after lost answers",
        expect: "one object version exists; every answer carries the same ETag",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS, f::MODE_A],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "bad-receipts",
        injects: "commits carrying a forged receipt, a receipt replayed from another chunk, one from an older epoch and one for a disk that is not a candidate",
        expect: "each commit is refused and nothing is committed; each refusal is an event",
        events: &[k::RECEIPT_REFUSED],
        alert: None,
        needs: &[f::INGEST, f::SESSIONS, f::RECEIPTS, f::MODE_A],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "expired-and-banned-tokens",
        injects: "an expired session token on a shard PUT; replayed, tampered and expired credentials; a banned drive",
        expect: "each is refused (401 or 403) and nothing is stored",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Reuse("tampered-creds"),
    },
    StoreScenario {
        name: "slowloris",
        injects: "200 connections that send their headers one byte a second",
        expect: "the load is served throughout; the slow connections are dropped at the header timeout; the open connections stay under the cap",
        events: &[],
        alert: None,
        needs: &[],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "conn-reset-mid-upload",
        injects: "client connections are reset in the middle of request bodies (a proxy in front of the S3 port resets 1 % of the chunks it forwards, about half of the 1 MiB PUTs)",
        expect: "a reset PUT is never stored in part; its retry stores it whole; nothing acknowledged is lost",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "store-dns-outage",
        injects: "the node's resolvers fail",
        expect: "Turso through the fallback, then the last good answer, then the cache file after a restart; the data path never needs DNS",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Reuse("dns-outage"),
    },
    StoreScenario {
        name: "clock-jump",
        injects: "the node's clock jumps 10 minutes ahead under load, then back",
        expect: "uploads, sessions and receipts are unaffected (timeouts use the monotonic clock); requests within SigV4's window keep working",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "fd-cap",
        injects: "the node runs with 256 file descriptors while many clients connect (Linux: prlimit)",
        expect: "connections past the cap are refused or answered 503, never a crash; the node serves again when the clients go",
        events: &[],
        alert: None,
        needs: &[],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "upgrade-during-backfill",
        injects: "a disk joins (backfill runs); then the node is upgraded to a new release",
        expect: "the upgrade costs about a minute of downtime at stage 0 and nothing else; the backfill resumes where it was and finishes; nothing is lost",
        events: &[],
        alert: None,
        needs: &[f::INGEST, f::PLACEMENT, f::REPAIR],
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    // ---- the map ------------------------------------------------------------------------------
    StoreScenario {
        name: "stale-client-map",
        injects: "a client sends a request with an older map epoch",
        expect: "the node answers 409 with the newer epoch and its hash; the client's retry with the new map succeeds",
        events: &[],
        alert: None,
        needs: MAPS,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "two-maps-one-epoch",
        injects: "two operators publish different maps for the same next epoch at the same moment",
        expect: "exactly one lands (the epoch is the primary key of cluster_maps), the other is refused with a hint to look at `azctl map show`; every node takes the one that landed and none ever holds the other",
        events: &[],
        alert: None,
        needs: &[f::PLACEMENT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "replayed-old-map",
        injects: "the newest epoch's row vanishes from Turso, so an older signed map is the newest a poll sees (lost rows, or a rollback attempt)",
        expect: "every node keeps the epoch it holds and refuses the older map as older; placement does not change",
        events: &[k::MAP_REFUSED],
        alert: Some("map-refused"),
        needs: &[f::PLACEMENT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "forged-map",
        injects: "a map signed by a key nobody vouched for is inserted into Turso as the next epoch",
        expect: "every node refuses it (the signature does not verify) and keeps its epoch; placement does not change",
        events: &[k::MAP_REFUSED],
        alert: Some("map-refused"),
        needs: &[f::PLACEMENT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "replayed-old-map-wrong-clock",
        injects: "an older signed map is the newest a poll sees (the newest epoch's row vanishes from Turso) while the node's clock is a year ahead, and again a year behind (clock_offset)",
        expect: "every node keeps the epoch it holds and its last poll refused the older map as older, whatever its clock says: the decision is the chain's, never the time's",
        // the node's events carry its own clock, a year off: the evidence is its poll report
        events: &[],
        alert: None,
        needs: &[f::PLACEMENT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "forged-map-wrong-clock",
        injects: "a map signed by a key nobody vouched for is inserted into Turso as the next epoch while the node's clock is a year ahead, and again a year behind (clock_offset)",
        expect: "every node's last poll refused it as forged and the node keeps its epoch, whatever its clock says",
        events: &[],
        alert: None,
        needs: &[f::PLACEMENT],
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    // ---- repair order and budgets ----------------------------------------------------------
    StoreScenario {
        name: "repair-priority",
        injects: "two disks die; the load follows once the repair order is judged",
        expect: "while PGs wait at 4 of 6, no PG at 5 of 6 is repaired (the count at 5 of 6 never falls but for a small slack); then every PG heals (redundancy left decides the order)",
        events: &[k::DISK_FAILED],
        alert: None,
        needs: HEALS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "repair-budget",
        injects: "one disk dies while readers keep the disks busy",
        expect: "user GETs stay within 3x their latency before the failure while repair runs; a pause stops repair within seconds and a resume finishes it",
        events: &[k::REPAIR_FINISHED],
        alert: None,
        needs: HEALS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "maintenance-compaction",
        injects: "one disk is compacted under load (it leaves service, its volumes are rewritten, it comes back); then a second disk's compaction runs while a third disk dies",
        expect: "while away the disk's PGs read at 5 of 6 and new shards go to substitutes; it comes back judged by its burn-in marker again and takes shards; the substitutes move home; a compaction stops at once when another disk fails and its disk comes back as it was; every object reads back",
        events: &[k::COMPACTION, k::DISK_FAILED],
        alert: None,
        needs: HEALS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "pg-at-4-pages",
        injects: "two disks die and repair is paused; the node's clock is moved past one hour",
        expect: "exactly one page for PGs at 4 of 6 for more than an hour; it resolves once repair runs",
        events: &[k::PG_AT_RISK],
        alert: Some("pg-at-risk"),
        needs: HEALS,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    // ---- the growth stages ------------------------------------------------------------------
    StoreScenario {
        name: "dc-down-substitutes",
        injects: "one datacenter of three (one server) is unreachable for longer than 5 minutes",
        expect: "before 5 minutes writes wait and retry; after it, new chunks go 3 + 3 into the other two datacenters and are acked at 5; existing data reads at 4 of 6; when the datacenter returns, the substitutes move home",
        // no event says a datacenter is away (K9-8: `pg_degraded` was never written): the
        // liveness the survivors report and the `dc-loss` page say it
        events: &[],
        alert: Some("dc-loss"),
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "upgrade-in-maintenance",
        injects: "a release rolls out over the three servers under load, one at a time",
        expect: "each server goes into maintenance before it restarts into the new release (the v1 gate sets the flag from two servers on): the others count it in maintenance, never down, and rebuild nothing for it; after it is back its flag is gone; every PG at 6 of 6",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "server-drain",
        injects: "`azctl server drain` on one of three servers under load",
        expect: "its shards are copied away by backfill while it serves; no PG drops below 6 of 6 because of the drain; then it is removed and nothing is lost",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "conn-reset-mid-shard",
        injects: "5 % of the shard RPC transfers between servers are reset",
        expect: "the ingest retries the same (chunk, position), then the next candidate; every acknowledged object reads back",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "store-mixed-versions",
        injects: "one server on the new release, two on the old, under load; then the rest follow",
        expect: "shards, receipts and maps written by either release are read by both; nothing is lost",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Reuse("mixed-versions"),
    },
    StoreScenario {
        name: "store-restart-loop",
        injects: "every node is restarted, one after the other, under load",
        expect: "requests the node took before it began to drain are answered before its Raft stops (never a 500); every acknowledged object reads back",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Reuse("restart-loop"),
    },
    StoreScenario {
        name: "store-restart-all",
        injects: "every node is killed at once (SIGKILL) under load, then started again",
        expect: "the nodes come back from their logs and indexes; every acknowledged object reads back; every PG at 6 of 6",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Reuse("restart-all"),
    },
    StoreScenario {
        name: "store-sqld-restart",
        injects: "sqld (Turso) is stopped and started three times under load",
        expect: "the data path goes on; the control cache and the events catch up after each restart",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Reuse("sqld-restart"),
    },
    StoreScenario {
        name: "store-mass-delete",
        injects: "500 deletes in a burst against the delete throttle",
        expect: "some deletes are answered SlowDown (503), none fails otherwise; the rest of the load is not slowed",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Reuse("mass-delete"),
    },
    StoreScenario {
        name: "store-big-object-kill",
        injects: "a follower is killed while a big object is uploaded to the leader",
        expect: "the PUT completes or fails cleanly, never half an object; the object reads back whole when acknowledged",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Reuse("big-object-kill"),
    },
    StoreScenario {
        name: "store-multipart-leader-kill",
        injects: "the metadata leader is killed between two parts of a multipart upload",
        expect: "the upload continues on the new leader and completes; the object reads back whole",
        events: &[],
        alert: None,
        needs: GROWTH,
        stage: Stage::OnePrime,
        quick: false,
        body: Body::Reuse("multipart-leader-kill"),
    },
    // ---- running a server: the SSD, the control plane, freezes, clients ----------------------
    StoreScenario {
        name: "meta-ssd-full",
        injects: "the metadata SSD fills up under load (a small filesystem of its own: an HFS+ image on macOS, a tmpfs on Linux), a snapshot is asked for, then the space comes back",
        expect: "reads go on and a write is acknowledged or refused with 503 within a minute, never a 500 or a hang; or the node exits so that init starts it again (REVIEW27 R04), never runs on with its Raft stopped; once there is space, writes resume without an operator and a snapshot succeeds; nothing acknowledged is lost",
        events: &["meta_corrupt|disk_full|meta_full"],
        alert: Some("meta-disk-full"),
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "meta-ssd-inodes",
        injects: "the metadata SSD runs out of inodes under load (Linux: a tmpfs with nr_inodes), a snapshot is asked for, then the files go",
        expect: "as meta-ssd-full: a new file that cannot be made fails one operation, never the node",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "control-db-locked",
        injects: "another connection holds the control database's write lock for 45 s under load (\"database is locked\": an operator's sqlite3 left in a transaction, a stuck migration)",
        expect: "the data path goes on; nothing that talks to Turso exits; the node's heartbeat and events reach Turso within a minute of the release, none of them twice",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "control-db-slow",
        injects: "the node reaches the control database through a link that answers 2-3 s late, then later than the node waits (25 s against its 20 s), under load",
        expect: "the data path goes on from the cache; heartbeats go through the slow link; after the link is fast again they resume within a minute; a write the node retried after its timeout is not in Turso twice",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "store-cold-start",
        injects: "the control database is stopped, then the node is killed and started under load",
        expect: "the node comes up from its control cache, serves reads and takes writes while the cache is fresh; once the control database is back its heartbeat follows",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "store-token-down",
        injects: "the token server is down under load",
        expect: "S3 goes on with the credentials the clients hold",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Reuse("token-down"),
    },
    StoreScenario {
        name: "store-freeze",
        injects: "the node is frozen (SIGSTOP) for 20 s under load, as a VM stall or a swap storm freezes it, then thawed",
        expect: "it answers within 30 s of the thaw; reads and writes go on; nothing acknowledged is lost",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "oversized-put",
        injects: "request heads past S3's limits, without a body: a PutObject of 5 GiB + 1 B and of 5 TB + 1 B, a part of 5 GiB + 1 B, part number 10,001",
        expect: "each is refused with a 4xx within 10 s, before a body byte is sent or stored (S3 caps a PutObject and a part at 5 GiB); the node writes on",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: true,
        body: Body::Own,
    },
    StoreScenario {
        name: "slow-readers",
        injects: "16 clients each GET an object of 32 MiB of their own and read it at 32 KiB/s for 30 s; the load starts after them (alone it adds about 550 MiB)",
        expect: "the node holds a few chunks per reader, not whole objects: its RSS grows by less than 320 MiB (whole objects would be 512 MiB); the objects read back whole under the load",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
    StoreScenario {
        name: "memory-pressure",
        injects: "Linux: the node's cgroup gets memory.high 96 MiB above what it uses, so the kernel reclaims from it all the time, under load and 16 readers of a 16 MiB object",
        expect: "the node keeps running (slower); nothing acknowledged is lost; it serves at full speed once the cap is gone",
        events: &[],
        alert: None,
        needs: INGEST,
        stage: Stage::Zero,
        quick: false,
        body: Body::Own,
    },
];

/// Scenarios that edit a node's files directly; in VM mode the disks are inside the guest.
const LOCAL_FILES: &[&str] = &[
    "bit-rot-data-shard",
    "bit-rot-parity-shard",
    "check-finds-every-fault",
    "ssd-lost",
    "raft-log-entry-corrupt",
    "snapshot-corrupt-or-missing",
    "sqlite-integrity-fail",
    "disk-index-corrupt",
    "stale-disk-returns",
    "offsite-restore-drill",
    "offsite-replace-drill",
    "offsite-single-chunk-repair",
    "offsite-copy-audit",
    "drain-on-scrub-errors",
    "fill-then-add-bays",
    "no-passed-marker-no-writes",
    "meta-ssd-full",
    "meta-ssd-inodes",
    "control-db-locked",
    "control-db-slow",
];

/// The store scenarios whose faults go through the environment's fault proxy between the
/// servers (`dev up --fault-proxy`): `test chaos --scenario` brings their environment up with it
/// (CHAOSSTORE28: the catalogue started conn-reset-mid-shard without one, and it failed on the
/// missing proxy before any fault).
pub const PROXIED: &[&str] = &["conn-reset-mid-shard"];

/// The proxy's loss for conn-reset-mid-shard, in percent per chunk forwarded. The proxy draws once
/// per read of up to 16 KiB (`proxy_doc::Rule::loss_pct`) and a 1 MiB shard transfer takes about
/// 64 reads, so 0.08 % a chunk resets about 5 % of the transfers: the catalogue's "5 % of the shard
/// RPC transfers", as packet-loss and conn-reset-mid-upload have it. 5 % a chunk reset 96 % of
/// them (TESTROUND29: 8 of 106 operations failed after their retries, one waited 82 s).
pub const SHARD_RESET_LOSS_PCT: f64 = 0.08;

/// Whether scenario `name` needs the environment's fault proxy ([`PROXIED`]).
pub fn needs_proxy(name: &str) -> bool {
    PROXIED.contains(&name)
}

pub fn find(name: &str) -> Option<&'static StoreScenario> {
    CATALOGUE
        .iter()
        .find(|s| s.name == name)
        .or_else(|| review27::find(name))
}

pub fn list() {
    say!(
        "{:<30} {:<5} {:<40} injects",
        "store scenario",
        "stage",
        "needs"
    );
    for s in CATALOGUE.iter().chain(review27::all()) {
        say!(
            "{:<30} {:<5} {:<40} {}",
            s.name,
            s.stage.name(),
            s.needs.join(","),
            s.injects
        );
    }
}

/// What a scenario waits for on this environment: in words, and whether it waits by design.
pub struct Waiting {
    /// What it misses (`pending: needs mode_a (P7 mode (a))`).
    pub words: String,
    /// The reason of the closed list the wait is by design for (X-AR3-NE2): the client-side
    /// coding mode is not built, or an open REVIEW27 finding holds the scenario. None: the
    /// environment lacks something it should have, and the wait fails the run.
    pub allowed: Option<Unrun>,
}

impl Waiting {
    /// Records the wait as the pending check of `suite`.
    pub fn record(&self, suite: &mut Suite) {
        const NAME: &str = "the environment has what the scenario needs";
        match self.allowed {
            Some(why) => suite.pending_for(NAME, why, &self.words),
            None => suite.pending(NAME, &self.words),
        }
    }
}

/// Whether a wait for the features `missing` (and a stage the environment lacks) is by design:
/// only the client-side coding mode (mode (a), phase P7) is not built, and a scenario that waits
/// for that alone waits for nothing the environment could have.
pub(crate) fn by_design(missing: &[String], stage_short: bool) -> Option<Unrun> {
    (!stage_short && !missing.is_empty() && missing.iter().all(|m| m.as_str() == f::MODE_A))
        .then_some(Unrun::ModeA)
}

/// What features a scenario misses on this environment; none when it can run.
pub async fn pending(dev: &DevView, sc: &StoreScenario) -> Option<Waiting> {
    // a regression scenario of an open REVIEW27 finding waits for its fix
    if let Some(why) = review27::open(sc.name) {
        return Some(Waiting {
            words: format!("pending: {why}"),
            allowed: Some(Unrun::OpenReview27),
        });
    }
    // a feature shows in the node's reports once its loop has run: the disk monitor's rows, the
    // PG engine's report; give a fresh stack a minute before calling one missing
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut missing = sv::missing_features(dev, sc.needs).await;
    while !missing.is_empty()
        && Instant::now() < deadline
        && missing
            .iter()
            .all(|m| !matches!(m.as_str(), f::GC | f::MODE_A | f::MULTI_SERVER))
    {
        tokio::time::sleep(Duration::from_secs(3)).await;
        missing = sv::missing_features(dev, sc.needs).await;
    }
    let mut why: Vec<String> = missing
        .iter()
        .map(|m| format!("{m} ({})", f::phase(m)))
        .collect();
    let stage_short = dev.nodes.len() < sc.stage.nodes();
    if stage_short {
        why.push(format!(
            "a stage {} environment ({} servers)",
            sc.stage.name(),
            sc.stage.nodes()
        ));
    }
    if why.is_empty() {
        None
    } else {
        Some(Waiting {
            words: format!("pending: needs {}", why.join(", ")),
            allowed: by_design(&missing, stage_short),
        })
    }
}

/// The scenarios `--store` runs here, and the pending ones with what they wait for.
/// Brings a fresh dev stack to stage 0 as an operator would: every directory disk of every node
/// is burned in (the bounded process-mode run, seconds each), the node's disks are confirmed into
/// the map's draft, the map is signed and published, and the nodes open placed storage from it.
/// A stack that runs placed storage already is left as it is.
pub async fn bootstrap_stage0(dev: &DevView) -> Result<String, String> {
    let mut done = Vec::new();
    let mut burned = false;
    for n in &dev.nodes {
        // `dev up` with a stage-0 layout publishes the map itself and the node opens its disks
        // on its next poll; burning them in again would be refused (the map has them in)
        let soon = Instant::now() + Duration::from_secs(60);
        let mut placed = dh::placed(n).await?;
        while !placed && Instant::now() < soon && map_has_disks().await {
            tokio::time::sleep(Duration::from_secs(2)).await;
            placed = dh::placed(n).await?;
        }
        if placed {
            done.push(format!("{}: placed storage on already", n.name));
            continue;
        }
        burned = true;
        let disks = wait_disk_rows(n, Duration::from_secs(120)).await?;
        for (label, tag) in &disks {
            // the wipe is confirmed with the disk's tag, as the operator types it
            let body = json!({"disk": label, "confirm": tag, "wipe": true});
            if let Err(e) = dh::admin_post(n, "/admin/disks/burnin", body).await {
                return Err(format!("{}: burn-in of {label}: {e}", n.name));
            }
        }
        let labels: Vec<String> = disks.iter().map(|(l, _)| l.clone()).collect();
        wait_burnins(n, &labels, Duration::from_secs(600)).await?;
        // the hardware report with the burned-in disks goes out with the next heartbeats
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let doc = azctl(&["server", "confirm", &n.id.to_string()]).await?;
            if find_array(&doc, "added").is_some_and(|a| !a.is_empty()) {
                break;
            }
            if Instant::now() > deadline {
                return Err(format!("{}: `server confirm` added no disk: {doc}", n.name));
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        done.push(format!("{}: {} disks burned in", n.name, labels.len()));
    }
    if burned {
        apply().await?;
    }
    let deadline = Instant::now() + Duration::from_secs(180);
    for n in &dev.nodes {
        while !dh::placed(n).await.unwrap_or(false) {
            if Instant::now() > deadline {
                return Err(format!(
                    "{}: no placed storage 180 s after the map ({:?})",
                    n.name,
                    dh::placed(n).await
                ));
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    // the scenarios read repair, scrub and check from the PG engine's report, which its first
    // pass writes: ask for that pass now instead of waiting for the engine's beat
    for n in &dev.nodes {
        dh::admin_post(n, "/admin/pg/repair", json!({"action": "now"})).await?;
        while !matches!(sv::pg_health(n).await, Ok(Some(_))) {
            if Instant::now() > deadline {
                return Err(format!(
                    "{}: the PG engine reported nothing ({:?})",
                    n.name,
                    sv::pg_health(n).await
                ));
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    if dev.nodes.is_empty() {
        return Err("the environment has no node".into());
    }
    Ok(done.join("; "))
}

/// Grows a stage 0 environment to stage 1' as an operator grows a cluster: two more servers in
/// two more datacenters (`azctl dev add-server`: a node in a one-node block of its own, its disks
/// burned in), taken into the map's draft (`server adopt`, `server confirm` once their hardware
/// reports arrived), the rule `three-dcs-one-server`, `map apply`. The metadata group's leader
/// adds the two new servers as voters once the map lists them. Waits until every node holds the
/// new epoch and every group is in place on it. An environment of three servers is left as it is.
pub async fn bootstrap_stage1(dev: &DevView) -> Result<String, String> {
    if dev.nodes.len() >= 3 {
        return Ok(format!("{} servers already", dev.nodes.len()));
    }
    let mut added = Vec::new();
    for dc in ["dev2", "dev3"] {
        let doc = azctl(&["dev", "add-server", "--dc", dc]).await?;
        let id = doc["result"]["id"]
            .as_i64()
            .ok_or_else(|| format!("dev add-server named no node: {doc}"))?
            .to_string();
        azctl(&["server", "adopt", &id, "--dc", dc]).await?;
        added.push(id);
    }
    // the hardware reports with the burned-in disks go out with the new nodes' next heartbeats
    let deadline = Instant::now() + Duration::from_secs(120);
    for id in &added {
        loop {
            let doc = azctl(&["server", "confirm", id]).await?;
            if find_array(&doc, "added").is_some_and(|a| !a.is_empty()) {
                break;
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "server {id}: `server confirm` added no disk: {doc}"
                ));
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
    azctl(&["map", "rule", "three-dcs-one-server"]).await?;
    let epoch = apply().await?["result"]["epoch"].as_u64().unwrap_or(0);
    let grown = DevView::load().map_err(|e| format!("{e:#}"))?;
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        let progress = azctl(&["map", "progress"]).await?;
        let current = progress["current"].as_u64().unwrap_or(0);
        if current as usize >= grown.nodes.len() {
            break;
        }
        if Instant::now() > deadline {
            return Err(format!("epoch {epoch}: {progress}"));
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    sv::wait_settled(&grown, epoch, Duration::from_secs(1800)).await?;
    Ok(format!(
        "servers {} added in dev2 and dev3, epoch {epoch} with the rule three-dcs-one-server, settled",
        added.join(", ")
    ))
}

/// A map is published that names disks (`dev up` published stage 0's).
async fn map_has_disks() -> bool {
    azctl(&["map", "show"])
        .await
        .is_ok_and(|doc| find_array(&doc, "disks").is_some_and(|a| !a.is_empty()))
}

/// The node runs placed storage: its map named its disks and the shard store opened them.
/// The (label, tag) of the data disks the node's disk monitor reports, once it reports them
/// all.
async fn wait_disk_rows(n: &DevNode, timeout: Duration) -> Result<Vec<(String, String)>, String> {
    let want = sv::disk_labels(n).await?;
    let deadline = Instant::now() + timeout;
    loop {
        let seen: Vec<(String, String)> = life_rows(n).await;
        if !want.is_empty() && want.iter().all(|w| seen.iter().any(|(l, _)| l == w)) {
            return Ok(seen.into_iter().filter(|(l, _)| want.contains(l)).collect());
        }
        if Instant::now() > deadline {
            return Err(format!(
                "{}: the disk monitor reports {seen:?}, the node has {want:?}",
                n.name
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// The (label, tag) of every disk in `labels` once the node's disk monitor reports it. A disk a
/// rescan just added shows at the monitor's next look, so a look is asked for each round (the
/// rows of the disks the node had before say nothing about the new ones).
async fn wait_disks_reported(
    n: &DevNode,
    labels: &[String],
    timeout: Duration,
) -> Result<Vec<(String, String)>, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let seen: Vec<(String, String)> = life_rows(n)
            .await
            .into_iter()
            .filter(|(_, tag)| !tag.is_empty())
            .collect();
        let found: Vec<(String, String)> = labels
            .iter()
            .filter_map(|l| seen.iter().find(|(s, _)| s == l).cloned())
            .collect();
        if found.len() == labels.len() {
            return Ok(found);
        }
        if Instant::now() > deadline {
            return Err(format!(
                "{}: the disk monitor reports {seen:?}, not every one of {labels:?}",
                n.name
            ));
        }
        dh::set_fault(n, json!({"smart_report_now": true})).await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// The (label, tag) of each disk the node's monitor reports now; none while the node does not
/// answer (the callers wait, and say what they saw when the wait ends).
async fn life_rows(n: &DevNode) -> Vec<(String, String)> {
    match dh::admin_doc::<azlin_proto::admin_doc::DiskLifeDoc>(n, "/admin/disks/life").await {
        Ok(v) => v.disks.into_iter().map(|d| (d.label, d.tag)).collect(),
        Err(_) => Vec::new(),
    }
}

/// Waits until the burn-in of every disk in `labels` passed; the first one that did not. The
/// newest run of each disk counts: an earlier run that passed is not this one (the last run with
/// a result was taken, so a run still going read as the one before it).
async fn wait_burnins(n: &DevNode, labels: &[String], timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        let runs = match dh::admin_doc::<azlin_proto::admin_doc::DiskLifeDoc>(
            n,
            "/admin/disks/life",
        )
        .await
        {
            Ok(v) => v.burnins,
            Err(e) => {
                if Instant::now() > deadline {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        let newest = |label: &str| runs.iter().rfind(|b| b.label == label);
        let mut waiting = Vec::new();
        for label in labels {
            match newest(label).map(|b| (b.result, b.reason.clone())) {
                Some((Some(BurnInResult::Passed), _)) => {}
                Some((Some(other), why)) => {
                    return Err(format!("{}: burn-in of {label} {other:?}: {why}", n.name))
                }
                Some((None, _)) | None => waiting.push(label.clone()),
            }
        }
        if waiting.is_empty() {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("{}: burn-ins still running: {waiting:?}", n.name));
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

pub async fn plan(dev: &DevView, quick: bool) -> (Vec<&'static str>, Vec<(&'static str, Waiting)>) {
    let mut run = Vec::new();
    let mut waiting = Vec::new();
    for sc in CATALOGUE
        .iter()
        .chain(review27::all())
        .filter(|s| !quick || s.quick)
    {
        match pending(dev, sc).await {
            None => run.push(sc.name),
            Some(wait) => waiting.push((sc.name, wait)),
        }
    }
    (run, waiting)
}

/// Sends the request `make` builds until the node stops asking to slow down: a 503 with a
/// Retry-After is a drive over its share of the node (ENTERPRISE27 M23), and a client waits as
/// asked, as an S3 SDK does, for a minute at most. Any other answer comes back as it is, a 503
/// that asks no pause too (a full disk, writes waiting for a DC). TESTROUND28: the load beside
/// a scenario spends the drive's share, and the scenario's own writes were refused for it.
async fn send_slowed(
    http: &reqwest::Client,
    make: impl Fn() -> azlin_proto::s3req::SignedRequest,
) -> anyhow::Result<super::Reply> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let r = send(http, make()).await?;
        match pause_asked(&r) {
            Some(pause) if Instant::now() < deadline => tokio::time::sleep(pause).await,
            _ => return Ok(r),
        }
    }
}

/// The pause a reply asks for: a 503 whose Retry-After is at least a second (a share refusal says
/// 1 or more), at most 10 s. `Retry-After: 0` is every other `unavailable` (no disk with room, no
/// majority: "retry on another node"), which is the scenario's to judge. TESTROUND29: it was
/// taken as a pause, so all-candidates-full's PUT came back after the 60 s deadline and held the
/// disks full for over a minute, and a multipart upload of the load beside it hung 68 s (I6).
fn pause_asked(r: &super::Reply) -> Option<Duration> {
    let secs = super::header(&r.1, "retry-after")?
        .trim()
        .parse::<u64>()
        .ok()?;
    (r.0 == 503 && secs >= 1).then(|| Duration::from_secs(secs.min(10)))
}

/// The drive of the chaos runs' own bucket (its target's credentials).
const CHAOS_DRIVE: &str = "d_chaos";

/// A client of a bucket as it is `secs` from now, for a node whose clock the scenario moved
/// ahead: its credentials issued then and its requests signed then. The scenario's own
/// credentials expired there (they live 12 h) and a signature 15 minutes off is refused
/// (TESTROUND28: gc-grace read its copy with 403, expired-sessions' PUT was reset).
struct Ahead {
    client: azlin_proto::s3req::S3Client,
    secs: i64,
}

impl Ahead {
    fn new(r: &Run<'_>, bucket: &str, drive: &str, secs: i64) -> Result<Ahead, String> {
        let dev = &r.dev().dev;
        let at = azlin_proto::units::UnixSecs::new(azinit::util::now() + secs);
        let creds = dev::dev_creds_at(dev, bucket, drive, at)
            .map_err(|e| format!("credentials {secs} s ahead: {e:#}"))?;
        Ok(Ahead {
            client: azlin_proto::s3req::S3Client::new(&dev.endpoint, bucket, &creds),
            secs,
        })
    }

    fn now(&self) -> i64 {
        azinit::util::now() + self.secs
    }

    async fn get(&self, r: &Run<'_>, key: &str) -> Result<(u16, Vec<u8>), String> {
        let http = &r.cx.target.http;
        let got = send_slowed(http, || {
            self.client.get_object(self.now(), key, None, vec![])
        })
        .await
        .map_err(|e| format!("GET {key}: {e:#}"))?;
        Ok((got.0, got.2))
    }

    /// The PUT's status and its `x-azlin-error`.
    async fn put(
        &self,
        r: &Run<'_>,
        key: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Option<String>), String> {
        let http = &r.cx.target.http;
        let put = send_slowed(http, || {
            self.client
                .put_object(self.now(), key, body.clone(), "", vec![])
        })
        .await
        .map_err(|e| format!("PUT {key}: {e:#}"))?;
        Ok((
            put.0,
            super::header(&put.1, "x-azlin-error").map(String::from),
        ))
    }
}

/// One run of a scenario: the chaos context, the node the faults go to and when it began.
struct Run<'a> {
    cx: &'a Ctx,
    sc: &'static StoreScenario,
    /// The node the faults go to: the only one at stage 0, the first at the growth stages.
    node: DevNode,
    /// Unix seconds when the scenario began: events at or after it count.
    since: i64,
    /// The node's data disks in order.
    disks: Vec<String>,
    /// Where each node's s3d log ended as the scenario began ([`proof::log_ends`]): the lines after
    /// it are the scenario's, scanned for panics at its end.
    logs: Vec<(String, Option<u64>)>,
}

impl Run<'_> {
    fn dev(&self) -> &DevView {
        &self.cx.dev
    }

    /// `n` disks to break, from the last one down: the first disk keeps whatever process mode
    /// keeps there besides shards.
    fn pick(&self, n: usize) -> Vec<String> {
        self.disks.iter().skip(1).rev().take(n).cloned().collect()
    }

    fn disk_dir(&self, label: &str) -> std::path::PathBuf {
        std::path::Path::new(&self.node.dir).join(label)
    }

    async fn put(&self, key: &str, body: Vec<u8>) -> Result<(u16, String), String> {
        let t = &self.cx.target;
        let r = send_slowed(&t.http, || {
            t.client
                .put_object((t.now)(), key, body.clone(), "", vec![])
        })
        .await
        .map_err(|e| format!("PUT {key}: {e:#}"))?;
        let etag = super::header(&r.1, "etag").unwrap_or("").to_string();
        Ok((r.0, etag))
    }

    async fn get(&self, key: &str) -> Result<(u16, Vec<u8>), String> {
        let t = &self.cx.target;
        let r = send_slowed(&t.http, || {
            t.client.get_object((t.now)(), key, None, vec![])
        })
        .await
        .map_err(|e| format!("GET {key}: {e:#}"))?;
        Ok((r.0, r.2))
    }

    /// PUTs `count` objects of `size` bytes under `prefix` and returns their keys and hashes.
    async fn seed(
        &self,
        prefix: &str,
        count: usize,
        size: usize,
    ) -> Result<Vec<(String, [u8; 32])>, String> {
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let key = format!("{prefix}{i:06}");
            let body = pattern(&key, ByteSize::of_len(size));
            let hash = *blake3::hash(&body).as_bytes();
            let (st, _) = self.put(&key, body).await?;
            if st != 200 {
                return Err(format!("PUT {key}: {st}"));
            }
            out.push((key, hash));
        }
        Ok(out)
    }

    /// Every object in `objs` reads back with its hash; a read that fails is an error, wrong
    /// bytes are always one.
    /// Waits until the load balancer routes to the node again: it takes a restarted node back
    /// on its next health pass, and until then closes connections, which is no answer about the
    /// data. A GET of a key nobody wrote answers 404 once the node is routed.
    async fn routed(&self, limit: Duration) -> Result<String, String> {
        let deadline = Instant::now() + limit;
        loop {
            let got = self
                .get(&format!("chaos-store/{}/routing-probe", self.sc.name))
                .await;
            match got {
                Ok((st, _)) if st != 502 && st != 503 => return Ok(format!("routed ({st})")),
                other if Instant::now() > deadline => {
                    return Err(format!(
                        "the balancer does not route to {} after {} s: {:?}",
                        self.node.name,
                        limit.as_secs(),
                        other.map(|(st, _)| st)
                    ))
                }
                _ => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        }
    }

    async fn reads_back(&self, objs: &[(String, [u8; 32])]) -> Result<String, String> {
        let mut bad = Vec::new();
        for (key, hash) in objs {
            // the balancer takes a restarted node back on its next health pass (2 s): until then
            // it closes connections, which is no answer about the data
            let mut got = self.get(key).await;
            for _ in 0..10 {
                if !matches!(got, Err(_) | Ok((503, _))) {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
                got = self.get(key).await;
            }
            match got {
                Ok((200, body)) if blake3::hash(&body).as_bytes() == hash => {}
                Ok((200, _)) => bad.push(format!("{key}: WRONG BYTES")),
                Ok((st, _)) => bad.push(format!("{key}: {st}")),
                Err(e) => bad.push(e),
            }
        }
        if bad.is_empty() {
            Ok(format!("{} objects read back", objs.len()))
        } else {
            Err(format!(
                "{} of {}: {:?}",
                bad.len(),
                objs.len(),
                &bad[..bad.len().min(5)]
            ))
        }
    }

    /// The node's store status; an error when one of its reports does not answer or read
    /// (it was a default status: no disk, no PG, nothing to check).
    async fn status(&self) -> Result<sv::StoreStatus, String> {
        sv::status(&self.node).await
    }

    /// [`Run::status`], recorded as a failed check `what` when it is an error, for the steps
    /// outside a check that need it.
    async fn status_or(&self, suite: &mut Suite, what: &str) -> Option<sv::StoreStatus> {
        match self.status().await {
            Ok(st) => Some(st),
            Err(e) => {
                suite.add(what, Instant::now(), Err(e));
                None
            }
        }
    }

    /// `n` disks to break, as [`Run::pick`] takes them; an error when the node has fewer (a
    /// fault on an empty label acted on nothing).
    fn pick_exact(&self, n: usize) -> Result<Vec<String>, String> {
        let picked = self.pick(n);
        if picked.len() == n {
            Ok(picked)
        } else {
            Err(format!(
                "{} disks to break, the node has {} besides its first",
                n,
                picked.len()
            ))
        }
    }

    /// [`Run::pick_exact`] as `N` labels; None, recorded as a failed check, when the node has
    /// fewer.
    fn picked<const N: usize>(&self, suite: &mut Suite) -> Option<[String; N]> {
        let picked = self.pick_exact(N).and_then(|v| {
            <[String; N]>::try_from(v).map_err(|v| format!("{} disks picked of {N}", v.len()))
        });
        match picked {
            Ok(p) => Some(p),
            Err(e) => {
                suite.add(&format!("{N} disks to break"), Instant::now(), Err(e));
                None
            }
        }
    }

    async fn admin(&self, path: &str, body: Value) -> Result<String, String> {
        dh::admin_post(&self.node, path, body).await
    }

    /// Moves the node's clock `secs` on and waits until its control snapshot is fresh by that
    /// clock: until the next poll after the jump the snapshot is `secs` old and every write is
    /// refused (`control cache too old`). TESTROUND29: expired-sessions wrote 3 ms after an
    /// 8-day jump and met that refusal.
    async fn clock_ahead(&self, secs: i64) -> Result<String, String> {
        dh::set_fault(&self.node, json!({"clock_offset": secs})).await?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let st = dh::node_status(&self.node).await?;
            if st.clock_offset == secs && st.control_fresh {
                return Ok(format!("{secs:+} s, the control snapshot fresh again"));
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "30 s after a {secs:+} s jump: offset {}, control snapshot fresh {} ({:?})",
                    st.clock_offset, st.control_fresh, st.control_error
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Pauses repair for an hour, or resumes it.
    async fn pause_repair(&self, on: bool) -> Result<String, String> {
        let body = if on {
            json!({"action": "pause", "for_secs": 3600})
        } else {
            json!({"action": "resume"})
        };
        self.admin("/admin/pg/repair", body).await
    }

    /// Asks the PG engine for a repair pass now.
    async fn repair_now(&self) -> Result<String, String> {
        self.admin("/admin/pg/repair", json!({"action": "now"}))
            .await
    }

    /// The PG engine's report. A node that just started writes its first one with its first
    /// pass: ask for that pass and wait for the report (90 s at most).
    async fn pg_report(&self) -> Result<azlin_proto::pghealth::PgHealth, String> {
        if let Some(h) = sv::pg_health(&self.node).await? {
            return Ok(h);
        }
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            self.repair_now().await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
            if let Some(h) = sv::pg_health(&self.node).await? {
                return Ok(h);
            }
            if Instant::now() > deadline {
                return Err("the node has no PG engine report after 90 s".to_string());
            }
        }
    }

    /// Asks for a scrub of one disk now: light (headers against the index) or deep (every byte
    /// against its hash).
    async fn scrub(&self, label: &str, deep: bool) -> Result<String, String> {
        let h = self.pg_report().await?;
        let d = h
            .disks
            .iter()
            .find(|d| d.label == label)
            .ok_or_else(|| format!("the PG engine does not report {label}"))?;
        self.admin("/admin/pg/scrub", json!({"disk": d.disk, "deep": deep}))
            .await
    }

    /// Asks for a scrub of every disk now.
    async fn scrub_all(&self, deep: bool) -> Result<String, String> {
        let h = self.pg_report().await?;
        if h.disks.is_empty() {
            return Err("the PG engine reports no disks".into());
        }
        for d in &h.disks {
            self.admin("/admin/pg/scrub", json!({"disk": d.disk, "deep": deep}))
                .await?;
        }
        Ok(format!("{} disks", h.disks.len()))
    }

    /// `azctl check --deep` over every group, as the operator runs it: each node reads all 6
    /// shards of its chunks where they lie, each against its hash, recomputes the parity and
    /// checks the chunk hash. The node's own check answers when azctl cannot run it.
    /// Every node's answer to a deep check of every PG: `azctl check`'s, else the node's own.
    /// An error when a node did not answer, or one could not check a group: a check that left
    /// something out finds nothing there (ARCH27 K13).
    async fn node_check(&self) -> Result<Vec<NodeCheck>, String> {
        /// What the harness reads of `azctl check --json`.
        #[derive(serde::Deserialize)]
        struct Answer {
            nodes: Vec<NodeCheck>,
            unreachable: Vec<String>,
        }
        let sample = azlin_proto::placement::PG_COUNT.to_string();
        let nodes = match azctl(&["check", "--deep", "--sample", &sample]).await {
            Ok(doc) => {
                let a: Answer = serde_json::from_value(doc)
                    .map_err(|e| format!("`azctl check`'s document: {e}"))?;
                if !a.unreachable.is_empty() {
                    return Err(format!(
                        "`azctl check` reached no answer from {:?}",
                        a.unreachable
                    ));
                }
                a.nodes
            }
            Err(e) => {
                say!("  azctl check: {e}; asking the node");
                let body = json!({"sample": azlin_proto::placement::PG_COUNT, "deep": true});
                let text = self.admin("/admin/pg/check", body).await?;
                vec![serde_json::from_str(&text).map_err(|e| format!("the check's answer: {e}"))?]
            }
        };
        if let Some(n) = nodes.iter().find(|n| !n.errors.is_empty()) {
            return Err(format!(
                "{} could not check everything: {:?}",
                n.name, n.errors
            ));
        }
        Ok(nodes)
    }

    /// Stops the node the way an operator does, and waits until its process is gone.
    async fn stop(&self) -> Result<String, String> {
        dh::kill_node(&self.node, false)
    }

    /// Starts the node and waits until its admin port answers, or its process exits (a scenario
    /// whose node must not come up checks that itself): a check right after a bare spawn found
    /// nothing listening (TESTROUND28: abandoned-upload, no-passed-marker-no-writes).
    async fn start(&self) -> Result<String, String> {
        dh::restart_node(self.dev(), &self.node).map_err(|e| format!("{e:#}"))?;
        let t0 = Instant::now();
        loop {
            if self.status().await.is_ok() {
                return Ok(format!(
                    "started, answering after {} ms",
                    t0.elapsed().as_millis()
                ));
            }
            if dh::node_pid(&self.node).is_some_and(|pid| !dev::pid_alive(pid)) {
                return Ok(format!("started; {} exited", self.node.name));
            }
            if t0.elapsed() > Duration::from_secs(60) {
                return Err(format!(
                    "{}: its admin port does not answer 60 s after its start",
                    self.node.name
                ));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

/// Waits until the node's process has exited; an error when there is no pid file to watch (a
/// node without one read as "down", so a crash point that never fired passed).
async fn wait_dead(n: &DevNode, timeout: Duration) -> Result<String, String> {
    let pid = dh::node_pid(n).ok_or_else(|| format!("{}: no pid file to watch", n.name))?;
    let deadline = Instant::now() + timeout;
    loop {
        if !dev::pid_alive(pid) {
            return Ok(format!("{} (pid {pid}) is down", n.name));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "{} still runs after {} s",
                n.name,
                timeout.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Runs `azctl --json --env dev --yes <args>` (this binary) and returns its document. A document
/// with an `error` is an error.
pub async fn azctl(args: &[&str]) -> Result<Value, String> {
    let mut cmd = crate::ctx::async_self_command();
    cmd.args(["--json", "--env", dev::DEV_ENV, "--yes"])
        .args(args);
    let out = tokio::time::timeout(Duration::from_secs(600), cmd.output())
        .await
        .map_err(|_| format!("azctl {} did not finish in 10 min", args.join(" ")))?
        .map_err(|e| format!("azctl {}: {e}", args.join(" ")))?;
    let doc: Value = serde_json::from_slice(&out.stdout).map_err(|e| {
        format!(
            "azctl {}: no JSON document ({e}); stderr: {}",
            args.join(" "),
            super::truncate(&String::from_utf8_lossy(&out.stderr), 400)
        )
    })?;
    // a failure's `error` is an object; some documents have an `error` of their own (null, or a
    // plan's reason)
    if let Some(err) = doc.get("error").filter(|e| e.is_object()) {
        return Err(format!("azctl {}: {err}", args.join(" ")));
    }
    Ok(doc)
}

/// The expectations of a scenario's finish.
fn expect_of(nodes_down: usize, heal_to: u8) -> Expect {
    Expect {
        nodes_down,
        m: 2,
        heal_to,
        ..Default::default()
    }
}

/// The alert check at the worst moment, while the fault still holds.
async fn worst_moment(r: &Run<'_>, suite: &mut Suite) {
    let started = Instant::now();
    let st = r.status().await.map(|st| {
        format!(
            "PGs {:?}; repair queued {} running {}",
            st.pgs, st.repair.queued, st.repair.running
        )
    });
    suite.add("the store at the worst moment", started, st);
    if let Some(id) = r.sc.alert {
        suite
            .run_text(&format!("the watcher opens {id}"), || {
                sv::expect_alert(r.dev(), id, Duration::from_secs(180))
            })
            .await;
    }
}

/// The common end: the invariants, then no silent failure.
async fn finish(r: &Run<'_>, suite: &mut Suite, load: LoadGen, exp: Expect) {
    chaos::finish(r.cx, suite, load, exp).await;
    events(r, suite).await;
}

/// Every event kind of the scenario reached Turso.
async fn events(r: &Run<'_>, suite: &mut Suite) {
    if r.sc.events.is_empty() {
        return;
    }
    let what = format!(
        "no silent failure: {} in node_events",
        r.sc.events.join(", ")
    );
    suite
        .run_text(&what, || {
            sv::expect_events(r.dev(), r.since, r.sc.events, Duration::from_secs(120))
        })
        .await;
}

pub async fn run_scenario(cx: &Ctx, name: &str) -> Suite {
    let mut suite = Suite::new(&format!("chaos-store/{name}"));
    let started = Instant::now();
    let Some(sc) = find(name) else {
        suite.add(
            "a scenario of the catalogue",
            started,
            Err(format!("unknown scenario {name}")),
        );
        return suite;
    };
    if let Some(wait) = pending(&cx.dev, sc).await {
        wait.record(&mut suite);
        return suite;
    }
    if cx.dev.dev.mode == "vms" && LOCAL_FILES.contains(&name) {
        suite.skip_for(
            "skipped in VM mode",
            Unrun::VmMode,
            "skipped in VM mode (the files live inside the guest)",
        );
        return suite;
    }
    let Some(node) = cx.dev.nodes.first().cloned() else {
        suite.add("a node to inject into", started, Err("no node".into()));
        return suite;
    };
    // the node's data disks: a scenario that breaks "the first disks" of none broke nothing
    let disks = match sv::disk_labels(&node).await {
        Ok(d) if !d.is_empty() => d,
        Ok(_) => {
            suite.add(
                "the node's data disks",
                started,
                Err("it reports none".into()),
            );
            return suite;
        }
        Err(e) => {
            suite.add("the node's data disks", started, Err(e));
            return suite;
        }
    };
    let r = Run {
        cx,
        sc,
        node,
        since: azinit::util::now(),
        disks,
        logs: proof::log_ends(&cx.dev.nodes),
    };
    match sc.body {
        Body::Disks {
            count,
            fault,
            gap,
            hold,
            heal,
        } => disks_body(&r, &mut suite, count, fault, gap, hold, heal).await,
        Body::Crash { point } => crash_body(&r, &mut suite, point).await,
        Body::PowerCut { torn } => power_cut_body(&r, &mut suite, torn).await,
        Body::Reuse(old) => {
            let inner = chaos::run_scenario(cx, old).await;
            suite.checks.extend(inner.checks);
            events(&r, &mut suite).await;
        }
        Body::Own => own(&r, &mut suite).await,
    }
    no_panic(&r, &mut suite).await;
    suite
}

/// Every scenario ends with the nodes' logs scanned for a panic since it began (REVIEW28 C3-TS11):
/// a node that panicked and was started again by init passed every scenario, its crash in a log
/// nobody read. In VM mode the logs are inside the guest.
async fn no_panic(r: &Run<'_>, suite: &mut Suite) {
    let name = "no node log shows a panic since the scenario began";
    if r.cx.dev.dev.mode == "vms" {
        suite.skip_for(
            name,
            Unrun::VmMode,
            "the nodes' logs live inside the guest in VM mode",
        );
        return;
    }
    suite
        .run(name, || async {
            proof::no_panic_since(&r.cx.dev.nodes, &r.logs)
        })
        .await;
}

/// Faults on `count` disks under load, `gap` seconds apart; hold; heal or leave them out.
async fn disks_body(
    r: &Run<'_>,
    suite: &mut Suite,
    count: usize,
    fault: &str,
    gap: u64,
    hold: u64,
    heal: bool,
) {
    // fewer victims than the catalogue names judged a smaller fault (ARCH27 K13)
    let victims = match r.pick_exact(count) {
        Ok(v) => v,
        Err(e) => {
            suite.add(
                &format!("{count} disks for {fault}"),
                Instant::now(),
                Err(e),
            );
            return;
        }
    };
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    let parsed: Result<Value, String> = serde_json::from_str(fault).map_err(|e| e.to_string());
    for (i, label) in victims.iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(gap))).await;
        }
        suite
            .run_text(&format!("{label}: {fault}"), || async {
                let f = parsed
                    .clone()
                    .map_err(|e| format!("the catalogue's fault: {e}"))?;
                sv::disk_fault(&r.node, label, f)
                    .await
                    .map(|()| "set".to_string())
            })
            .await;
    }
    // a rate of write errors is judged once it has hit: the load runs until the fault layer
    // failed a write of every victim (a failed write is what marks a disk failed), within a bound
    if parsed
        .as_ref()
        .is_ok_and(|f| f["write_eio"]["per_million"].as_u64().unwrap_or(0) > 0)
    {
        suite
            .run_text(
                "the load runs until the rate failed a write on each disk",
                || wait_fired(r, &victims, Duration::from_secs(300)),
            )
            .await;
    }
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(hold))).await;
    // every victim's fault changed an I/O: a fault that never fired judged a healthy store
    // (ARCH27 K13: every Body::Disks proves its fault)
    suite
        .run_text("the fault fired on every victim", || {
            wait_hit(r, &victims, Duration::from_secs(120))
        })
        .await;
    // the window of the fault: it opened when the layer of the first victim reported a changed I/O,
    // and the load must keep writing THROUGH it, or its invariants judge a quiet store (REVIEW28
    // C3-2); `finish` ends the window where the faults are cleared
    let window = match victims.first() {
        Some(v) => {
            match Window::of_disk_fault(&r.node, v, Acted::Io, Duration::from_secs(30)).await {
                Ok(w) => Some(w),
                Err(e) => {
                    suite.add("the fault's window opened", Instant::now(), Err(e));
                    None
                }
            }
        }
        None => None,
    };
    worst_moment(r, suite).await;
    if !heal {
        // a dead disk stays dead after the faults are cleared: the store marks it failed
        for label in &victims {
            suite
                .run_text(&format!("{label} stays out (marked failed)"), || async {
                    let mark = json!({"mark_disk_failed": label});
                    dh::set_fault(&r.node, mark)
                        .await
                        .map(|()| "out".to_string())
                })
                .await;
        }
    }
    let exp = Expect {
        fault_window: window,
        ..expect_of(0, 6)
    };
    finish(r, suite, load, exp).await;
}

/// Each disk of `labels` with its fault layer's counter `count` takes (None: the node reports
/// no fault on it).
async fn fault_counts(
    r: &Run<'_>,
    labels: &[String],
    count: impl Fn(&azlin_proto::admin_doc::DiskFaultState) -> u64,
) -> Result<Vec<(String, Option<u64>)>, String> {
    let st = dh::node_status(&r.node).await?;
    let disks = st.fault_state.disks;
    Ok(labels
        .iter()
        .map(|l| (l.clone(), disks.get(l).map(&count)))
        .collect())
}

/// Waits until the fault on each disk of `labels` changed at least one I/O (its fault state's
/// `hits`), at most `limit`.
async fn wait_hit(r: &Run<'_>, labels: &[String], limit: Duration) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    loop {
        let hits = fault_counts(r, labels, |d| d.hits).await?;
        if !hits.is_empty() && hits.iter().all(|(_, n)| n.is_some_and(|n| n > 0)) {
            return Ok(format!("{hits:?}"));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "a fault that changed no I/O in {} s: {hits:?}",
                limit.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Waits until the fault layer failed at least one write on each disk of `labels` (its status'
/// `failed_writes`), at most `limit`.
async fn wait_fired(r: &Run<'_>, labels: &[String], limit: Duration) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    loop {
        let fired = fault_counts(r, labels, |d| d.failed_writes).await?;
        if !fired.is_empty() && fired.iter().all(|(_, n)| n.is_some_and(|n| n > 0)) {
            return Ok(format!("{fired:?}"));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "no failed write after {} s of load: {fired:?}",
                limit.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// The node dies at a crash point under load and comes back.
async fn crash_body(r: &Run<'_>, suite: &mut Suite, point: &str) {
    let log = Path::new(&r.node.dir).join("s3d.log");
    let logged = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    // the harness's writes just before the crash: with the load running, a crash after 3 passes
    // often comes before any write of the loop below is answered (TESTROUND28: crash-after-fsync
    // "no write of the harness was answered before the crash")
    let mut acked: Vec<(String, [u8; 32])> = Vec::new();
    suite
        .run_text("3 writes of the harness just before the crash", || async {
            for i in 0..3 {
                let key = format!("chaos-store/{}/before/{i}", r.sc.name);
                let body = pattern(&key, ByteSize::of_len(256 * 1024 + i));
                match r.put(&key, body.clone()).await {
                    Ok((200, _)) => acked.push((key, *blake3::hash(&body).as_bytes())),
                    Ok((st, _)) => return Err(format!("PUT {key}: {st}")),
                    Err(e) => return Err(e),
                }
            }
            Ok("3 answered".to_string())
        })
        .await;
    suite
        .run_text(
            &format!("arm a crash at {point} (after 3 passes)"),
            || async {
                let arm = json!({"crash_at": {"point": point, "after": 3}});
                dh::set_fault(&r.node, arm)
                    .await
                    .map(|()| "armed".to_string())
            },
        )
        .await;
    // the harness writes too while the node dies: the writes it got no answer to were in flight
    // at the crash (TESTREVIEW27 crash_point_fired_inflight_whole_or_absent)
    let mut inflight: Vec<(String, Vec<u8>)> = Vec::new();
    suite
        .run_text("the node dies there under load", || async {
            let pid = dh::node_pid(&r.node)
                .ok_or_else(|| format!("{}: no pid file to watch", r.node.name))?;
            let deadline = Instant::now() + Duration::from_secs(90);
            let mut i = 0usize;
            while dev::pid_alive(pid) {
                if Instant::now() > deadline {
                    return Err(format!("{} still runs after 90 s", r.node.name));
                }
                let key = format!("chaos-store/{}/inflight/{i:06}", r.sc.name);
                let body = pattern(&key, ByteSize::of_len(256 * 1024 + i));
                match r.put(&key, body.clone()).await {
                    Ok((200, _)) => acked.push((key, *blake3::hash(&body).as_bytes())),
                    _ => inflight.push((key, body)),
                }
                i += 1;
            }
            Ok(format!(
                "pid {pid} is down; of its {i} own writes {} were answered",
                acked.len().saturating_sub(3)
            ))
        })
        .await;
    suite
        .run_text(&format!("restart {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text(
            &format!("the crash was the one armed at {point}"),
            || async { crash_logged(&log, logged, point) },
        )
        .await;
    suite
        .run_text("the harness's acknowledged writes read back", || async {
            if acked.is_empty() {
                return Err("no write of the harness was answered before the crash".into());
            }
            r.reads_back(&acked).await
        })
        .await;
    suite
        .run_text(
            "the writes in flight at the crash are whole or absent, and a retry succeeds",
            || async {
                if inflight.is_empty() {
                    return Err("no write of the harness was in flight at the crash".into());
                }
                let (mut whole, mut absent) = (0, 0);
                for (key, body) in &inflight {
                    // the balancer takes the restarted node back on its next health pass
                    let mut got = r.get(key).await;
                    for _ in 0..30 {
                        if matches!(got, Ok((200 | 404, _))) {
                            break;
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        got = r.get(key).await;
                    }
                    match got? {
                        (200, b) if b == *body => whole += 1,
                        (200, b) => {
                            return Err(format!(
                                "{key}: PARTIAL, {} of {} bytes or other bytes",
                                b.len(),
                                body.len()
                            ))
                        }
                        (404, _) => absent += 1,
                        (st, _) => return Err(format!("{key}: {st}")),
                    }
                    let (st, _) = r.put(key, body.clone()).await?;
                    if st != 200 {
                        return Err(format!("the retry of {key}: {st}"));
                    }
                }
                let back: Vec<(String, [u8; 32])> = inflight
                    .iter()
                    .map(|(k, b)| (k.clone(), *blake3::hash(b).as_bytes()))
                    .collect();
                r.reads_back(&back).await?;
                Ok(format!(
                    "{whole} whole, {absent} absent; every retry reads back"
                ))
            },
        )
        .await;
    // stage 0 has one server: while it is down nothing is served, so only data invariants count
    let exp = Expect {
        expect_serving: false,
        ..expect_of(1, 6)
    };
    finish(r, suite, load, exp).await;
}

/// The node's log since byte `from` names the crash at `point`: the node died there, not of
/// something else (TESTREVIEW27 crash_point_fired_inflight_whole_or_absent).
fn crash_logged(log: &Path, from: u64, point: &str) -> Result<String, String> {
    let text = std::fs::read(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let tail = text
        .get(usize::try_from(from).unwrap_or(usize::MAX)..)
        .ok_or("the node's log is shorter than before the crash")?;
    let want = format!("simulated crash: crash point {point}");
    if String::from_utf8_lossy(tail).contains(&want) {
        Ok(want)
    } else {
        Err(format!(
            "the node's log has no {want:?}: it died of something else"
        ))
    }
}

/// The power goes under load; the node comes back with what its disks kept.
async fn power_cut_body(r: &Run<'_>, suite: &mut Suite, torn: bool) {
    suite
        .run_text("track the writes no sync covered yet", || async {
            dh::set_fault(&r.node, json!({"track_unsynced": true}))
                .await
                .map(|()| "on".to_string())
        })
        .await;
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(6))).await;
    let log = Path::new(&r.node.dir).join("s3d.log");
    let logged = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    suite
        .run_text(
            &format!("cut the power right after a write, before its sync (torn tails: {torn})"),
            || async {
                // armed: the next write under the load cuts, so the cut always takes a write no
                // sync covered
                let cut = json!({"power_cut_at_write": {"torn_tail": torn, "seed": 7}});
                dh::set_fault(&r.node, cut).await?;
                wait_dead(&r.node, Duration::from_secs(30)).await
            },
        )
        .await;
    suite
        .run_text("the cut took writes no sync covered", || async {
            let text = std::fs::read(&log).map_err(|e| format!("{}: {e}", log.display()))?;
            let tail = String::from_utf8_lossy(
                text.get(usize::try_from(logged).unwrap_or(usize::MAX)..)
                    .ok_or("the node's log is shorter than before the cut")?,
            );
            let line = tail
                .lines()
                .rev()
                .find_map(|l| l.split_once("simulated power cut: ").map(|(_, j)| j))
                .ok_or("the node's log names no power cut")?;
            let cuts: Vec<Value> =
                serde_json::from_str(line).map_err(|e| format!("{e}: {line}"))?;
            let lost: u64 = cuts
                .iter()
                .map(|c| {
                    c["was"]
                        .as_u64()
                        .unwrap_or(0)
                        .saturating_sub(c["now"].as_u64().unwrap_or(0))
                })
                .sum();
            if lost == 0 && !torn {
                return Err(format!("nothing was unsynced: {line}"));
            }
            Ok(format!("{} files cut, {lost} bytes gone", cuts.len()))
        })
        .await;
    suite
        .run_text(&format!("restart {}", r.node.name), || async {
            r.start().await
        })
        .await;
    let exp = Expect {
        expect_serving: false,
        ..expect_of(1, 6)
    };
    finish(r, suite, load, exp).await;
}

// ---- files on disk (process mode) ------------------------------------------------------------

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The needles on a disk: (volume file, offset, header), in volume and offset order. All of them:
/// a delete record (`is_tombstone`) and a needle marked void (`is_void`: a stray copy the node took
/// out, or a torn one) are in the list too, and neither holds a shard. What a disk holds as shards
/// is [`live_shards`] (TR29-stale-disk-returns-strays).
fn needles(disk_dir: &Path) -> Result<Vec<(PathBuf, u64, ShardHeader)>, String> {
    let dir = shard_volume::shard_dir(disk_dir);
    let mut out = Vec::new();
    for n in shard_volume::volume_numbers(&dir).map_err(|e| e.to_string())? {
        let path = shard_volume::volume_path(&dir, n);
        // payloads are not verified here: the scenarios look for needles, not for damage
        shard_volume::scan(&path, 0, u64::MAX, |found| {
            out.push((path.clone(), found.offset, found.header));
            Ok(())
        })
        .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(out)
}

/// Rewrites `len` bytes at `offset` of `path` with `f(old bytes)` and syncs the file.
fn rewrite(path: &Path, offset: u64, len: usize, f: impl FnOnce(&mut [u8])) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let io = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(io)?;
    let mut buf = vec![0u8; len];
    file.seek(SeekFrom::Start(offset)).map_err(io)?;
    file.read_exact(&mut buf).map_err(io)?;
    f(&mut buf);
    file.seek(SeekFrom::Start(offset)).map_err(io)?;
    file.write_all(&buf).map_err(io)?;
    file.sync_all().map_err(io)
}

/// Flips bits in the middle of one shard's payload on disk: a data shard, or a parity one.
fn rot_shard(disk_dir: &Path, parity: bool) -> Result<String, String> {
    rot_one(disk_dir, parity).map(|(text, _)| text)
}

/// Rots one byte of the payload of the first data (or parity) shard of a disk: what it did,
/// and the shard (its volume file, its needle's offset, its header).
fn rot_one(disk_dir: &Path, parity: bool) -> Result<(String, (PathBuf, u64, ShardHeader)), String> {
    let (path, at, h) = needles(disk_dir)?
        .into_iter()
        .find(|(_, _, h)| !h.is_tombstone() && h.len > 0 && (h.pos >= h.k) == parity)
        .ok_or_else(|| {
            format!(
                "no {} shard on {}",
                if parity { "parity" } else { "data" },
                disk_dir.display()
            )
        })?;
    let off = at + shard_payload_at(h.len) + u64::from(h.len / 2);
    rewrite(&path, off, 1, |b| b.iter_mut().for_each(|x| *x ^= 0x5a))?;
    let text = format!(
        "{} @ {off}: chunk {} position {}",
        path.display(),
        hex(&h.chunk),
        h.pos
    );
    Ok((text, (path, at, h)))
}

/// `len` bytes of `path` at `offset`.
fn read_at(path: &Path, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let io = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::File::open(path).map_err(io)?;
    file.seek(SeekFrom::Start(offset)).map_err(io)?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).map_err(io)?;
    Ok(buf)
}

/// A copy of shard `pos` of `chunk` on one of the node's disks other than the rotted needle
/// `(path, at)`, whose payload hashes to its header's BLAKE3: the repair wrote it again (the
/// other five shards read back right whether or not it did).
fn rewritten_copy(
    r: &Run<'_>,
    chunk: [u8; 16],
    pos: u8,
    rotted: (&Path, u64),
) -> Result<String, String> {
    let mut seen = 0;
    for label in &r.disks {
        for (path, at, h) in needles(&r.disk_dir(label))? {
            if h.is_tombstone() || h.chunk != chunk || h.pos != pos {
                continue;
            }
            if path == rotted.0 && at == rotted.1 {
                continue;
            }
            seen += 1;
            let payload = read_at(&path, at + shard_payload_at(h.len), h.len as usize)?;
            if blake3::hash(&payload).as_bytes() == &h.blake3 {
                return Ok(format!(
                    "{label}: a whole copy at {} @ {at}",
                    path.display()
                ));
            }
        }
    }
    Err(format!(
        "no whole copy of chunk {} position {pos} besides the rotted one ({seen} others, none whole)",
        hex(&chunk)
    ))
}

/// Rots one byte in `count` shards of a disk.
fn rot_many(disk_dir: &Path, count: usize) -> Result<String, String> {
    let all = needles(disk_dir)?;
    let mut done = 0;
    for (path, at, h) in all
        .iter()
        .filter(|(_, _, h)| !h.is_tombstone() && h.len > 0)
        .take(count)
    {
        let off = at + shard_payload_at(h.len) + u64::from(h.len / 3);
        rewrite(path, off, 1, |b| b.iter_mut().for_each(|x| *x ^= 0xa5))?;
        done += 1;
    }
    Ok(format!("{done} shards rotted"))
}

/// Rewrites one shard's header with the epoch before its own (0, before any map, for a shard of
/// the first map, which is all stage 0 has): bytes on the disk that are not the write the store
/// indexed, a shard placed under a map that is no longer the settled one.
fn age_epoch(disk_dir: &Path) -> Result<String, String> {
    let (path, at, mut h) = needles(disk_dir)?
        .into_iter()
        .find(|(_, _, h)| !h.is_tombstone() && h.epoch >= 1)
        .ok_or("no shard placed under a map")?;
    h.epoch -= 1;
    let enc = h.encode();
    rewrite(&path, at, enc.len(), |b| b.copy_from_slice(&enc))?;
    Ok(format!(
        "chunk {} position {} now says epoch {}",
        hex(&h.chunk),
        h.pos,
        h.epoch
    ))
}

/// The chunk id (hex) a damage's text names after `chunk `.
fn chunk_named(text: &str) -> Option<String> {
    let rest = &text[text.find("chunk ")? + "chunk ".len()..];
    let id: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    (!id.is_empty()).then_some(id)
}

/// Cuts a disk's newest volume before its last shard: the shard is gone with the tail, as a
/// power cut takes what a lying disk never synced. The disk's open finds its index naming bytes
/// the volume no longer has and forgets them, so the shard is missing, not broken (zeros in
/// its place read as a shard with a bad hash).
fn drop_last_shard(disk_dir: &Path) -> Result<String, String> {
    let (path, at, h) = needles(disk_dir)?
        .into_iter()
        .rfind(|(_, _, h)| !h.is_tombstone())
        .ok_or("no shard on the disk")?;
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.set_len(at)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!(
        "chunk {} position {}: {} cut at {at}",
        hex(&h.chunk),
        h.pos,
        path.display()
    ))
}

/// Overwrites `len` bytes at `frac` (0..1) of a file's length with a pattern.
fn smash(path: &Path, frac: f64, len: usize) -> Result<String, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if size == 0 {
        return Err(format!("{} is empty", path.display()));
    }
    let len = len.min(size as usize);
    let at = ((size as f64 * frac) as u64).min(size - len as u64);
    rewrite(path, at, len, |b| {
        for (i, x) in b.iter_mut().enumerate() {
            *x = (i as u8).wrapping_mul(37) ^ 0xc3;
        }
    })?;
    Ok(format!("{} bytes of {} at {at}", len, path.display()))
}

/// Files named `name` under `root`, at most three levels down.
fn find_files(root: &Path, name: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, name: &str, depth: u32, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && depth > 0 {
                walk(&p, name, depth - 1, out);
            } else if p.file_name().and_then(|n| n.to_str()) == Some(name) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, name, 3, &mut out);
    out.sort();
    out
}

/// Copies a directory tree (a disk's contents, for a stale return later).
fn copy_tree(from: &Path, to: &Path) -> Result<u64, String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut bytes = 0;
    for e in std::fs::read_dir(from)
        .map_err(|e| format!("{}: {e}", from.display()))?
        .flatten()
    {
        let p = e.path();
        let dest = to.join(e.file_name());
        if p.is_dir() {
            bytes += copy_tree(&p, &dest)?;
        } else {
            bytes += std::fs::copy(&p, &dest).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    Ok(bytes)
}

// ---- the off-site target (the mock host's WebDAV stand-in, crate::davmock) -------------------

/// The admin address of the WebDAV stand-in for the off-site target: `AZLIN_DEV_DAV_ADMIN`, else
/// 127.0.0.1:8798 on the environment's port base (the mock host's `--dav-admin`).
fn dav_admin() -> String {
    crate::ctx::var("AZLIN_DEV_DAV_ADMIN")
        .unwrap_or_else(|_| format!("127.0.0.1:{}", dev::port(8798)))
}

/// Sets the WebDAV stand-in's faults: `{"latency_ms": 3000}`, `{"status": 503}`, `{}` to clear.
async fn dav_fault(v: Value) -> Result<String, String> {
    let r = crate::ctl::http::shared()
        .post(format!("http://{}/_fault", dav_admin()))
        .timeout(Duration::from_secs(5))
        .json(&v)
        .send()
        .await
        .map_err(|e| format!("the WebDAV stand-in at {}: {e}", dav_admin()))?;
    if r.status().is_success() {
        Ok(format!("{v}"))
    } else {
        Err(format!("the WebDAV stand-in: {}", r.status()))
    }
}

/// Waits until the node reports no group below 4 of 6: its PG engine rebuilt what it could and
/// brought the rest back from the off-site copy.
async fn no_lost_groups(r: &Run<'_>, timeout: Duration) -> Result<String, String> {
    // a survey after the call with nothing in flight, at no group below 4 of 6 (sv::wait_pgs): a
    // report from before the fault healed read as healed
    sv::wait_pgs(r.dev(), 4, timeout).await
}

/// Waits until the copy holds every version: none waits for the copier and none was set aside
/// unread. (A lag of 0 does not say it: a version written this second has one.)
async fn wait_copied(r: &Run<'_>, timeout: Duration) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let st = r.status().await?;
        let copy = st.offsite.as_ref();
        let waiting = copy.and_then(|o| o.waiting);
        let unreadable = copy.and_then(|o| o.unreadable);
        if waiting == Some(false) && unreadable == Some(0) {
            return Ok(format!(
                "every version copied (lag {} s)",
                copy.and_then(|o| o.lag_secs)
                    .map_or(-1, azlin_proto::units::Secs::to_i64)
            ));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "after {} s: waiting {waiting:?}, unreadable {unreadable:?}",
                timeout.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Takes a metadata snapshot now and waits until the copy has it. A delete makes no new version,
/// so [`wait_copied`] passes before the copy knows of it: deletes reach the copy with the next
/// snapshot (hourly), and a restore takes its tombstones from there. TESTROUND28: 13 ms after
/// five deletes the copy had none of them, and the restore brought all five back.
async fn snapshot_copied(r: &Run<'_>, timeout: Duration) -> Result<String, String> {
    let before = r
        .status()
        .await?
        .meta
        .snapshots
        .current
        .and_then(|s| s.index);
    r.admin("/admin/snapshot", json!({})).await?;
    let deadline = Instant::now() + timeout;
    loop {
        let st = r.status().await?;
        let taken = st.meta.snapshots.current.and_then(|s| s.index);
        let copied = st.offsite.and_then(|o| o.snapshot_index);
        if let Some(i) = taken.filter(|i| Some(*i) > before && copied >= Some(*i)) {
            return Ok(format!("snapshot {i} in the copy"));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "after {} s: snapshot {taken:?} (before {before:?}), the copy's {copied:?}",
                timeout.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Waits until the off-site lag satisfies `ok`.
async fn wait_lag(
    r: &Run<'_>,
    ok: impl Fn(i64) -> bool,
    timeout: Duration,
) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let st = r.status().await?;
        let lag = st
            .offsite
            .as_ref()
            .and_then(|o| o.lag_secs)
            .map_or(-1, azlin_proto::units::Secs::to_i64);
        if ok(lag) {
            return Ok(format!("lag {lag} s"));
        }
        if Instant::now() > deadline {
            let err = st.offsite.and_then(|o| o.last_error);
            return Err(format!(
                "lag {lag} s after {} s ({err:?})",
                timeout.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ---- the bodies of their own --------------------------------------------------------------

async fn own(r: &Run<'_>, suite: &mut Suite) {
    match r.sc.name {
        "three-disks-die" => three_disks_die(r, suite).await,
        "bit-rot-data-shard" => bit_rot(r, suite, false).await,
        "bit-rot-parity-shard" => bit_rot(r, suite, true).await,
        "wrong-parity-writer" => wrong_parity(r, suite).await,
        "check-finds-every-fault" => check_finds_every_fault(r, suite).await,
        "lying-fsync-power-cut" => lying_fsync(r, suite).await,
        "ssd-lost" => meta_damage(r, suite, MetaDamage::SsdLost).await,
        "raft-log-entry-corrupt" => meta_damage(r, suite, MetaDamage::LogEntries).await,
        "snapshot-corrupt-or-missing" => meta_damage(r, suite, MetaDamage::Snapshot).await,
        "sqlite-integrity-fail" => meta_damage(r, suite, MetaDamage::StateDb).await,
        "disk-index-corrupt" => disk_index(r, suite).await,
        "turso-restore-drill" => turso_restore(r, suite).await,
        "abandoned-upload" => abandoned_upload(r, suite).await,
        "leader-loss-mid-commit" => leader_loss(r, suite).await,
        "ingest-crash-mid-upload" => ingest_crash(r, suite).await,
        "client-crash-mid-chunk" | "duplicate-commits" | "bad-receipts" => mode_a(r, suite).await,
        "all-candidates-full" => all_full(r, suite).await,
        "fill-then-add-bays" => add_bays(r, suite).await,
        "weight-change-storm" => weight_storm(r, suite).await,
        "disk-latency-tail" => latency_tail(r, suite).await,
        "smr-disk-refused"
        | "burn-in-fails-on-smart-growth"
        | "no-burn-in-record-never-in"
        | "burn-in-refuses-live-disk" => admission(r, suite).await,
        "no-passed-marker-no-writes" => no_marker(r, suite).await,
        "drain-on-smart-5" => drain(r, suite, Drain::Smart(5)).await,
        "drain-on-smart-197" => drain(r, suite, Drain::Smart(197)).await,
        "drain-on-smart-198" => drain(r, suite, Drain::Smart(198)).await,
        "drain-on-read-errors" => drain(r, suite, Drain::ReadErrors).await,
        "drain-on-scrub-errors" => drain(r, suite, Drain::Scrub).await,
        "drain-on-latency" => drain(r, suite, Drain::Latency).await,
        "drain-on-bad-sectors" => drain(r, suite, Drain::BadSectors).await,
        "stale-disk-returns" => stale_return(r, suite).await,
        "disk-returns" => disk_returns(r, suite).await,
        "offsite-lag" | "offsite-target-down" | "offsite-target-full" => {
            offsite_target(r, suite).await
        }
        "offsite-restore-drill" => offsite_restore(r, suite).await,
        "offsite-replace-drill" => offsite_replace(r, suite).await,
        "offsite-single-chunk-repair" => offsite_chunk(r, suite).await,
        "offsite-copy-audit" => offsite_audit(r, suite).await,
        "quota-exact-boundary" => quota_boundary(r, suite).await,
        "expired-sessions" => expired_sessions(r, suite).await,
        "gc-grace" => gc_grace(r, suite).await,
        "multipart-abort" => multipart_abort(r, suite).await,
        "edge-sizes" => edge_sizes(r, suite).await,
        "small-file-storm" => small_files(r, suite).await,
        "conflicting-if-match" => cas_storm(r, suite).await,
        "slowloris" => slowloris(r, suite).await,
        "conn-reset-mid-upload" => conn_reset(r, suite).await,
        "clock-jump" => clock_jump(r, suite).await,
        "fd-cap" => fd_cap(r, suite).await,
        "upgrade-during-backfill" => upgrade_during_backfill(r, suite).await,
        "stale-client-map"
        | "two-maps-one-epoch"
        | "replayed-old-map"
        | "forged-map"
        | "replayed-old-map-wrong-clock"
        | "forged-map-wrong-clock" => maps(r, suite).await,
        "repair-priority" => repair_priority(r, suite).await,
        "repair-budget" => repair_budget(r, suite).await,
        "maintenance-compaction" => compaction(r, suite).await,
        "pg-at-4-pages" => pg_at_4_pages(r, suite).await,
        "dc-down-substitutes" => dc_down(r, suite).await,
        "upgrade-in-maintenance" => upgrade_in_maintenance(r, suite).await,
        "server-drain" => server_drain(r, suite).await,
        "conn-reset-mid-shard" => conn_reset_shards(r, suite).await,
        "meta-ssd-full" => ops::ssd_full(r, suite, false).await,
        "meta-ssd-inodes" => ops::ssd_full(r, suite, true).await,
        "control-db-locked" => ops::control_locked(r, suite).await,
        "control-db-slow" => ops::control_slow(r, suite).await,
        "store-cold-start" => ops::cold_start(r, suite).await,
        "store-freeze" => ops::freeze(r, suite).await,
        "oversized-put" => ops::oversized(r, suite).await,
        "slow-readers" => ops::slow_readers(r, suite).await,
        "memory-pressure" => ops::memory_pressure(r, suite).await,
        name if review27::find(name).is_some() => review27::own(r, suite).await,
        other => {
            suite.add(
                "a body for the scenario",
                Instant::now(),
                Err(format!("{other} is marked Own but has no body")),
            );
        }
    }
}

/// The classes of one chunk check: `wrong_parity` (the parity recomputed from the data differs),
/// `bad_hash` (a shard's bytes fail its own hash), `missing_shard`, `stale_epoch` (a shard placed
/// under an epoch the group has moved on from) and `header_mismatch`.
fn chunk_classes(c: &ChunkCheck) -> Vec<&'static str> {
    let mut out = Vec::new();
    if c.parity_ok == Some(false) || c.chunk_hash_ok == Some(false) {
        out.push("wrong_parity");
    }
    for (state, class) in [
        (ShardState::Corrupt, "bad_hash"),
        (ShardState::Missing, "missing_shard"),
        (ShardState::Stale, "stale_epoch"),
        (ShardState::Mismatch, "header_mismatch"),
    ] {
        if c.shards.iter().any(|s| s.state == state) {
            out.push(class);
        }
    }
    out
}

/// The findings of `azctl check --deep` over every chunk: (class, chunk).
async fn check_findings(r: &Run<'_>) -> Result<Vec<(String, String)>, String> {
    let nodes = r.node_check().await?;
    let checks: Vec<&ChunkCheck> = nodes.iter().flat_map(|n| &n.chunks).collect();
    // a clean answer about no chunk at all says nothing (ARCH27 K13: the clean-check helpers)
    if checks.is_empty() {
        return Err("the check sampled no chunk".into());
    }
    Ok(checks
        .iter()
        .flat_map(|c| {
            chunk_classes(c)
                .into_iter()
                .map(move |class| (class.to_string(), c.chunk.clone()))
        })
        .collect())
}

/// Runs repair now and waits until `azctl check` finds nothing.
async fn repaired_and_clean(r: &Run<'_>) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        r.repair_now().await?;
        let left = check_findings(r).await?;
        if left.is_empty() {
            return Ok("a second check is clean".into());
        }
        if Instant::now() > deadline {
            return Err(format!("still found after 300 s: {left:?}"));
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Seeds objects and records the step.
async fn seed_step(
    r: &Run<'_>,
    suite: &mut Suite,
    count: usize,
    size: usize,
) -> Vec<(String, [u8; 32])> {
    seed_step_in(r, suite, "seed", count, size).await
}

/// Seeds objects under the scenario's `part/` and records the step.
async fn seed_step_in(
    r: &Run<'_>,
    suite: &mut Suite,
    part: &str,
    count: usize,
    size: usize,
) -> Vec<(String, [u8; 32])> {
    let started = Instant::now();
    let prefix = format!("chaos-store/{}/{part}/", r.sc.name);
    let seeded = r.seed(&prefix, count, size).await;
    let what = format!("write {count} objects of {size} B");
    match seeded {
        Ok(objs) => {
            suite.add(&what, started, Ok(format!("{} written", objs.len())));
            objs
        }
        Err(e) => {
            suite.add(&what, started, Err(e));
            Vec::new()
        }
    }
}

async fn three_disks_die(r: &Run<'_>, suite: &mut Suite) {
    // a chunk loses three of its six shards on three given disks one time in eleven: 400 committed
    // one-chunk objects make sure some of them do (none would one time in 10^16), whatever the
    // load managed to write on a busy machine
    let objs = seed_step(r, suite, 400, 1024).await;
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(8))).await;
    // repair is paused, so the three failures overlap as they would within one rebuild
    suite
        .run_text("pause repair", || r.pause_repair(true))
        .await;
    // a chunk written within the copier's lag before its three disks die exists nowhere else
    // (the runbook's known window): the node takes no new writes until the copy holds every
    // version, so each chunk the disks take must come back from the copy
    suite
        .run_text(
            "new writes held until the copy holds every version",
            || async {
                dh::set_fault(&r.node, json!({"refuse_writes": true})).await?;
                wait_copied(r, Duration::from_secs(300)).await
            },
        )
        .await;
    let Some(three) = r.picked::<3>(suite) else {
        return;
    };
    for label in three {
        suite
            .run_text(&format!("{label} dies"), || async {
                sv::disk_fault(&r.node, &label, json!({"removed": true})).await?;
                dh::set_fault(&r.node, json!({"mark_disk_failed": label})).await?;
                Ok("out".to_string())
            })
            .await;
    }
    suite
        .run_text("writes taken again", || async {
            dh::set_fault(&r.node, json!({"refuse_writes": false}))
                .await
                .map(|()| "taken".to_string())
        })
        .await;
    // a PG engine pass must have seen the deaths before the worst moment is judged: wait for
    // one that counts groups below 4 of 6 (REVIEW27 R46: a sample 5 s after the deaths came
    // before any pass and read "0 lost", and the check passed anyway)
    suite
        .run_text(
            "PGs below 4 of 6 (about 9 % of the PGs that hold chunks)",
            || async {
                let deadline = Instant::now() + Duration::from_secs(180);
                loop {
                    let st = r.status().await?;
                    let lost = st.pgs_at("lost");
                    if lost > 0 {
                        return Ok(format!("{lost} lost of {:?}", st.pgs));
                    }
                    if Instant::now() > deadline {
                        return Err(format!(
                            "no pass counted a PG below 4 of 6 within 180 s: {:?}",
                            st.pgs
                        ));
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            },
        )
        .await;
    worst_moment(r, suite).await;
    suite
        .run_text("resume repair", || r.pause_repair(false))
        .await;
    suite
        .run_text(
            "the PG engine brings the lost chunks back from the off-site copy",
            || no_lost_groups(r, Duration::from_secs(600)),
        )
        .await;
    suite
        .run_text("every seeded object reads back", || r.reads_back(&objs))
        .await;
    // three disks at once lose chunks: the scenario pages (chunks-lost) by design, and a read of
    // a lost chunk fails until the copy has given it back (the scenario's own expectation), so
    // not every operation is served
    let exp = Expect {
        allow_integrity: true,
        expect_page: true,
        expect_serving: false,
        ..expect_of(0, 6)
    };
    finish(r, suite, load, exp).await;
}

async fn bit_rot(r: &Run<'_>, suite: &mut Suite, parity: bool) {
    let objs = seed_step(r, suite, 24, 4 * 1024 * 1024 + 11).await;
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    let load = r.cx.load(r.sc.name);
    let what = if parity { "parity" } else { "data" };
    let mut rotted: Option<(PathBuf, u64, ShardHeader)> = None;
    suite
        .run_text(
            &format!("a byte of a {what} shard on {label} rots"),
            || async {
                let (text, shard) = rot_one(&r.disk_dir(&label), parity)?;
                rotted = Some(shard);
                Ok(text)
            },
        )
        .await;
    suite
        .run_text("every object reads back right before the scrub", || {
            r.reads_back(&objs)
        })
        .await;
    suite
        .run_text("a deep scrub now", || r.scrub_all(true))
        .await;
    suite
        .run_text("the scrub finds it and repair rewrites it", || {
            sv::expect_events(
                r.dev(),
                r.since,
                &[k::SHARD_CORRUPT],
                Duration::from_secs(300),
            )
        })
        .await;
    // the event may name any shard and the read-back succeeds from the other five: the rotted
    // shard itself is written again (TESTREVIEW27 bit_rot_shard_rewritten)
    suite
        .run_text(
            "bit_rot_shard_rewritten: the rotted shard is whole again on the node",
            || async {
                let (path, at, h) = rotted.clone().ok_or("nothing was rotted")?;
                let deadline = Instant::now() + Duration::from_secs(300);
                loop {
                    match rewritten_copy(r, h.chunk, h.pos, (&path, at)) {
                        Ok(found) => return Ok(found),
                        Err(e) if Instant::now() > deadline => return Err(e),
                        Err(_) => {
                            let _ = r.repair_now().await;
                            tokio::time::sleep(Duration::from_secs(5)).await;
                        }
                    }
                }
            },
        )
        .await;
    suite
        .run_text("every object reads back after the repair", || {
            r.reads_back(&objs)
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

async fn wrong_parity(r: &Run<'_>, suite: &mut Suite) {
    suite
        .run_text(
            "the ingest codes the next 3 chunks with a wrong parity shard",
            || async {
                dh::set_fault(&r.node, json!({"corrupt_parity": 3}))
                    .await
                    .map(|()| "armed".to_string())
            },
        )
        .await;
    // one chunk each, written before the load, so the three bad chunks are these objects'
    let objs = seed_step(r, suite, 3, 4 * 1024 * 1024).await;
    let load = r.cx.load(r.sc.name);
    suite
        .run_text(
            "every object reads back (the data shards are right)",
            || r.reads_back(&objs),
        )
        .await;
    suite
        .run_text(
            "`azctl check` names the 3 chunks as wrong parity",
            || async {
                let found = check_findings(r).await?;
                let bad = found.iter().filter(|(c, _)| c == "wrong_parity").count();
                if bad >= 3 {
                    Ok(format!("{bad} wrong parity: {found:?}"))
                } else {
                    Err(format!("{bad} wrong parity of 3: {found:?}"))
                }
            },
        )
        .await;
    suite
        .run_text("repair rewrites them", || repaired_and_clean(r))
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

async fn check_finds_every_fault(r: &Run<'_>, suite: &mut Suite) {
    // the faults below take the oldest and the newest shard of a disk: the wrong-parity chunk is
    // written between two halves of the seed, so none of them lands on it and hides the wrong
    // parity the check is asked to find (the newest shard was the wrong-parity chunk's whenever
    // the disk held one of its shards)
    let Some([a, b, c]) = r.picked::<3>(suite) else {
        return;
    };
    let mut objs = seed_step(r, suite, 12, 4 * 1024 * 1024 + 1).await;
    suite
        .run_text("a clean store: `azctl check` finds nothing", || async {
            let found = check_findings(r).await?;
            if found.is_empty() {
                Ok("clean".to_string())
            } else {
                Err(format!("{found:?}"))
            }
        })
        .await;
    suite
        .run_text("one chunk written with a wrong parity shard", || async {
            dh::set_fault(&r.node, json!({"corrupt_parity": 1})).await?;
            let key = format!("chaos-store/{}/wrong-parity", r.sc.name);
            let (st, _) = r
                .put(&key, pattern(&key, ByteSize::of_len(4 * 1024 * 1024)))
                .await?;
            if st == 200 {
                Ok(key)
            } else {
                Err(format!("PUT {st}"))
            }
        })
        .await;
    objs.extend(seed_step_in(r, suite, "seed-after", 12, 4 * 1024 * 1024 + 1).await);
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    // each damage names its chunk: the check is to name that chunk, not only the class
    // (TESTREVIEW27 check_names_the_damaged_chunks)
    let mut damaged: Vec<(&str, String)> = Vec::new();
    suite
        .run_text(&format!("a shard with a bad hash on {a}"), || async {
            let text = rot_shard(&r.disk_dir(&a), false)?;
            damaged.extend(chunk_named(&text).map(|c| ("bad_hash", c)));
            Ok(text)
        })
        .await;
    suite
        .run_text(&format!("a shard under an older epoch on {b}"), || async {
            let text = age_epoch(&r.disk_dir(&b))?;
            damaged.extend(chunk_named(&text).map(|c| ("stale_epoch", c)));
            Ok(text)
        })
        .await;
    suite
        .run_text(&format!("a missing shard on {c}"), || async {
            let text = drop_last_shard(&r.disk_dir(&c))?;
            damaged.extend(chunk_named(&text).map(|c| ("missing_shard", c)));
            Ok(text)
        })
        .await;
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text("the node is back", || async {
            if super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                Ok("healthy".to_string())
            } else {
                Err("not healthy after 120 s".to_string())
            }
        })
        .await;
    suite
        .run_text("`azctl check` reports each fault in its class", || async {
            let found = check_findings(r).await?;
            let want = ["wrong_parity", "bad_hash", "stale_epoch", "missing_shard"];
            let missing: Vec<&str> = want
                .iter()
                .filter(|w| !found.iter().any(|(c, _)| c == *w))
                .copied()
                .collect();
            if !missing.is_empty() {
                return Err(format!("not reported: {missing:?}; found {found:?}"));
            }
            if damaged.len() != 3 {
                return Err(format!(
                    "the damage named {} chunks of 3: {damaged:?}",
                    damaged.len()
                ));
            }
            let unnamed: Vec<&(&str, String)> = damaged
                .iter()
                .filter(|(class, chunk)| !found.iter().any(|(c, k)| c == class && k == chunk))
                .collect();
            if unnamed.is_empty() {
                Ok(format!("{found:?}"))
            } else {
                Err(format!(
                    "the damaged chunks not named in their class: {unnamed:?}; found {found:?}"
                ))
            }
        })
        .await;
    suite
        .run_text("repair fixes all four", || repaired_and_clean(r))
        .await;
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    events(r, suite).await;
}

async fn lying_fsync(r: &Run<'_>, suite: &mut Suite) {
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    suite
        .run_text(&format!("{label}'s fdatasync lies from now on"), || async {
            sv::disk_fault(&r.node, &label, json!({"lying_fsync": true}))
                .await
                .map(|()| "set".to_string())
        })
        .await;
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    suite
        .run_text("cut the power", || async {
            // the node dies without answering: a transport error is the expected reply
            let _ = dh::set_fault(&r.node, json!({"power_cut": {"seed": 11}})).await;
            wait_dead(&r.node, Duration::from_secs(30)).await
        })
        .await;
    suite
        .run_text(&format!("restart {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text("a light scrub compares the PG members", || async {
            if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                return Err("not healthy after 120 s".into());
            }
            r.scrub_all(false).await
        })
        .await;
    let exp = Expect {
        expect_serving: false,
        ..expect_of(1, 6)
    };
    finish(r, suite, load, exp).await;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetaDamage {
    /// The SSD with the primary log and state is gone.
    SsdLost,
    /// Bytes of the primary Raft log are flipped.
    LogEntries,
    /// The newest snapshot is corrupted, then deleted.
    Snapshot,
    /// Pages of the state database are overwritten.
    StateDb,
}

/// Objects written after the snapshot (or just before the damage).
const SUFFIX_WRITES: usize = 10;
/// Seeded objects deleted then.
const SUFFIX_DELETES: usize = 5;

/// What only the log's suffix holds: a restore that drops it, or brings deleted objects back,
/// still reads every seeded object back.
struct MetaSuffix {
    written: Vec<(String, [u8; 32])>,
    deleted: Vec<String>,
}

/// Writes [`SUFFIX_WRITES`] new objects and deletes [`SUFFIX_DELETES`] of `objs` (taken out of
/// it), each step recorded.
async fn meta_suffix_step(
    r: &Run<'_>,
    suite: &mut Suite,
    objs: &mut Vec<(String, [u8; 32])>,
    when: &str,
) -> MetaSuffix {
    let written = seed_step_in(r, suite, "suffix", SUFFIX_WRITES, 64 * 1024).await;
    let n = SUFFIX_DELETES.min(objs.len());
    let doomed: Vec<String> = objs.drain(..n).map(|(key, _)| key).collect();
    let started = Instant::now();
    let t = &r.cx.target;
    let mut deleted = Vec::new();
    let mut failed = None;
    for key in &doomed {
        match send(&t.http, t.client.delete_object((t.now)(), key)).await {
            Ok(resp) if resp.0 == 204 || resp.0 == 200 => deleted.push(key.clone()),
            Ok(resp) => {
                failed = Some(format!("DELETE {key}: {}", resp.0));
                break;
            }
            Err(e) => {
                failed = Some(format!("DELETE {key}: {e:#}"));
                break;
            }
        }
    }
    let done = match failed {
        None if deleted.len() == SUFFIX_DELETES => Ok(format!("{} deleted", deleted.len())),
        None => Err(format!(
            "{} of {SUFFIX_DELETES} seeded objects to delete",
            deleted.len()
        )),
        Some(e) => Err(e),
    };
    suite.add(
        &format!("delete {SUFFIX_DELETES} seeded objects {when}"),
        started,
        done,
    );
    MetaSuffix { written, deleted }
}

/// A GET once the balancer routes to the node again (as [`Run::reads_back`] waits for it).
async fn get_routed(r: &Run<'_>, key: &str) -> Result<(u16, Vec<u8>), String> {
    let mut got = r.get(key).await;
    for _ in 0..10 {
        if !matches!(got, Err(_) | Ok((502 | 503, _))) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        got = r.get(key).await;
    }
    got
}

/// After a metadata restore: every object of the log's suffix reads back with its bytes, every
/// key deleted there answers 404. Passes only once all [`SUFFIX_WRITES`] and [`SUFFIX_DELETES`]
/// were seen so (a setup that wrote or deleted fewer fails it too).
async fn meta_restore_keeps_suffix_and_deletes(
    r: &Run<'_>,
    s: &MetaSuffix,
) -> Result<String, String> {
    let (mut read, mut gone, mut bad) = (0usize, 0usize, Vec::new());
    for (key, hash) in &s.written {
        match get_routed(r, key).await {
            Ok((200, body)) if blake3::hash(&body).as_bytes() == hash => read += 1,
            Ok((200, _)) => bad.push(format!("{key}: WRONG BYTES")),
            Ok((st, _)) => bad.push(format!("{key}: {st}, the log's suffix is lost")),
            Err(e) => bad.push(e),
        }
    }
    for key in &s.deleted {
        match get_routed(r, key).await {
            Ok((404, _)) => gone += 1,
            Ok((st, _)) => bad.push(format!("{key}: {st} after its delete")),
            Err(e) => bad.push(e),
        }
    }
    let seen = format!(
        "{read} of {SUFFIX_WRITES} written read back, {gone} of {SUFFIX_DELETES} deleted answer 404"
    );
    if read == SUFFIX_WRITES && gone == SUFFIX_DELETES && bad.is_empty() {
        Ok(seen)
    } else {
        Err(format!("{seen}: {:?}", &bad[..bad.len().min(5)]))
    }
}

async fn meta_damage(r: &Run<'_>, suite: &mut Suite, how: MetaDamage) {
    let mut objs = seed_step(r, suite, 30, 64 * 1024).await;
    if how == MetaDamage::Snapshot {
        // the node snapshots its metadata once an hour; a fresh stack has none to damage yet
        suite
            .run_text("take a metadata snapshot now", || async {
                r.admin("/admin/snapshot", json!({})).await?;
                let deadline = Instant::now() + Duration::from_secs(60);
                loop {
                    if r.status().await?.meta.snapshots.current.is_some() {
                        return Ok("taken".to_string());
                    }
                    if Instant::now() > deadline {
                        return Err("no snapshot 60 s after asking".to_string());
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            })
            .await;
    }
    // the log's suffix: the seed alone passes a restore that drops it or brings deletes back
    let when = if how == MetaDamage::Snapshot {
        "after the snapshot"
    } else {
        "before the damage"
    };
    let suffix = meta_suffix_step(r, suite, &mut objs, when).await;
    let Some(meta) = r
        .status_or(suite, "the node names its metadata files")
        .await
        .map(|st| st.meta)
    else {
        return;
    };
    let started = Instant::now();
    if meta.primary.is_empty() {
        suite.add(
            "the node names its metadata files",
            started,
            Err("store_v1.meta.primary is empty".into()),
        );
        return;
    }
    let primary = PathBuf::from(&meta.primary);
    let rounds: &[&str] = match how {
        MetaDamage::Snapshot => &["corrupt", "delete"],
        _ => &["once"],
    };
    for round in rounds {
        suite
            .run_text(&format!("stop {}", r.node.name), || r.stop())
            .await;
        let damage = || -> Result<String, String> {
            match how {
                MetaDamage::SsdLost => std::fs::remove_dir_all(&primary)
                    .map(|()| format!("{} deleted", primary.display()))
                    .map_err(|e| format!("{}: {e}", primary.display())),
                MetaDamage::LogEntries => {
                    let log = find_files(&primary, "raft.db")
                        .into_iter()
                        .next()
                        .ok_or("no raft.db in the primary metadata directory")?;
                    smash(&log, 0.5, 64)?;
                    smash(&log, 0.8, 64)
                }
                MetaDamage::Snapshot => {
                    let file = meta
                        .snapshots
                        .current
                        .as_ref()
                        .map(|c| c.file.clone())
                        .ok_or("the node reports no snapshot")?;
                    let snap = find_files(&primary, &file)
                        .into_iter()
                        .next()
                        .ok_or_else(|| format!("no {file} under {}", primary.display()))?;
                    if *round == "corrupt" {
                        smash(&snap, 0.5, 4096)
                    } else {
                        std::fs::remove_file(&snap)
                            .map(|()| format!("{} deleted", snap.display()))
                            .map_err(|e| format!("{}: {e}", snap.display()))
                    }
                }
                MetaDamage::StateDb => {
                    let db = find_files(&primary, "meta.db")
                        .into_iter()
                        .next()
                        .ok_or("no meta.db in the primary metadata directory")?;
                    smash(&db, 0.3, 8192)
                }
            }
        };
        let started = Instant::now();
        suite.add(
            &format!("damage the metadata ({how:?}, {round})"),
            started,
            damage(),
        );
        suite
            .run_text(&format!("start {}", r.node.name), || async {
                r.start().await
            })
            .await;
        suite
            .run_text(
                "the node comes back from the copy or a verified snapshot",
                || async {
                    if super::invariants::wait_healthy(r.dev(), Duration::from_secs(180)).await {
                        Ok("healthy".to_string())
                    } else {
                        Err("not healthy after 180 s".to_string())
                    }
                },
            )
            .await;
        suite
            .run_text("every committed object reads back", || r.reads_back(&objs))
            .await;
        suite
            .run_text(
                &format!(
                    "the {SUFFIX_WRITES} written {when} read back, the {SUFFIX_DELETES} deleted answer 404"
                ),
                || meta_restore_keeps_suffix_and_deletes(r, &suffix),
            )
            .await;
    }
    events(r, suite).await;
}

/// The shard index of the disk `label` at `dir`: `index.db` on the disk itself, or `disk-<id>.db`
/// in the SSD's index directory beside the metadata directory.
fn index_files(st: &sv::StoreStatus, dir: &Path, label: &str) -> Vec<PathBuf> {
    let on_disk = find_files(dir, "index.db");
    if !on_disk.is_empty() {
        return on_disk;
    }
    let (Some(id), Some(ssd)) = (
        st.disk(label).and_then(|d| d.id),
        Path::new(&st.meta.primary).parent(),
    ) else {
        return Vec::new();
    };
    find_files(&ssd.join("index"), &format!("disk-{id}.db"))
}

async fn disk_index(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 30, 1024 * 1024 + 5).await;
    let disks = match r.pick_exact(2) {
        Ok(d) => d,
        Err(e) => {
            suite.add("two disks to damage", Instant::now(), Err(e));
            return;
        }
    };
    let Some(before) = r.status_or(suite, "the store before the damage").await else {
        return;
    };
    // each disk's index in short, from the node (it reads the whole index, so only on demand);
    // an index the node cannot summarize is an error, never "equal to before"
    let digest = |st: &sv::StoreStatus, l: &str| {
        let id = st.disk(l).and_then(|d| d.id);
        let label = l.to_string();
        async move {
            let id = id.ok_or_else(|| format!("{label} has no map id"))?;
            let v = r.admin("/admin/pg/index", json!({ "disk": id })).await?;
            let v: azlin_proto::admin_doc::PgIndexDoc =
                serde_json::from_str(&v).map_err(|e| format!("{label}: {e}"))?;
            Ok::<String, String>(format!("{} rows {}", v.rows, v.blake3))
        }
    };
    let mut was = Vec::new();
    for l in &disks {
        was.push(digest(&before, l.as_str()).await);
    }
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    for (i, label) in disks.iter().enumerate() {
        let dir = r.disk_dir(label);
        suite
            .run_text(
                &format!(
                    "{label}: the shard index is {}",
                    if i == 0 { "overwritten" } else { "deleted" }
                ),
                || async {
                    let files = index_files(&before, &dir, label);
                    let file = files.first().ok_or("no index of the disk")?;
                    if i == 0 {
                        smash(file, 0.5, 8192)
                    } else {
                        for f in &files {
                            for suffix in ["", "-wal", "-shm"] {
                                let p = PathBuf::from(format!("{}{suffix}", f.display()));
                                if p.exists() {
                                    std::fs::remove_file(&p)
                                        .map_err(|e| format!("{}: {e}", p.display()))?;
                                }
                            }
                        }
                        Ok(format!("{} deleted", file.display()))
                    }
                },
            )
            .await;
    }
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text(
            "the indexes are rebuilt from the needles, equal to before",
            || async {
                if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(180)).await {
                    return Err("not healthy after 180 s".into());
                }
                let after = r.status().await?;
                let mut diffs = Vec::new();
                for (l, b) in disks.iter().zip(&was) {
                    let a = digest(&after, l.as_str()).await;
                    if b.is_err() || *b != a {
                        diffs.push(format!("{l}: {b:?} -> {a:?}"));
                    }
                }
                if diffs.is_empty() {
                    Ok(format!("{} disks rebuilt identically", disks.len()))
                } else {
                    Err(diffs.join("; "))
                }
            },
        )
        .await;
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    events(r, suite).await;
}

/// The control plane's tables that the drill restores and nothing rewrites meanwhile, each as
/// (table, rows, a digest of its rows sorted): a restore with the right counts and wrong contents
/// (keys, tokens, signatures) passed a comparison of counts (TESTREVIEW27 turso_restore_rows_equal).
async fn table_digests(dev: &DevView) -> Result<Vec<(String, usize, String)>, String> {
    const STABLE: [&str; 6] = [
        "accounts",
        "drives",
        "drive_tokens",
        "buckets",
        "cluster_maps",
        "map_keys",
    ];
    let ctl = dev.ctl();
    let e = azlin_proto::backup::read_export(&ctl.client, dev::DEV_ENV, azinit::util::now())
        .await
        .map_err(|e| format!("the control plane's tables: {e}"))?;
    let mut out = Vec::new();
    for t in e
        .tables
        .iter()
        .filter(|t| STABLE.contains(&t.name.as_str()))
    {
        let mut rows = t.rows.clone();
        rows.sort_by_key(|r| Value::Array(r.clone()).to_string());
        out.push((
            t.name.clone(),
            rows.len(),
            azlin_proto::backup::digest(&t.cols, &rows),
        ));
    }
    if out.iter().all(|(_, n, _)| *n == 0) {
        return Err(format!("no rows in {STABLE:?}: nothing to restore"));
    }
    Ok(out)
}

async fn turso_restore(r: &Run<'_>, suite: &mut Suite) {
    let export = std::env::temp_dir().join(format!("azlin-turso-drill-{}.bin", std::process::id()));
    let before = match table_digests(r.dev()).await {
        Ok(b) => b,
        Err(e) => {
            suite.add(
                "the control plane's tables before the loss",
                Instant::now(),
                Err(e),
            );
            return;
        }
    };
    suite
        .run_text("the daily encrypted export", || async {
            let path = export.to_string_lossy().to_string();
            azctl(&["backup", "export", "--out", &path])
                .await
                .map(|d| d.to_string())
        })
        .await;
    suite
        .run_text("its drill loads every table", || async {
            let path = export.to_string_lossy().to_string();
            azctl(&["backup", "drill", "--from", &path])
                .await
                .map(|d| super::truncate(&d.to_string(), 300))
        })
        .await;
    suite
        .run_text(
            "the control plane is lost: sqld stopped, its data moved aside",
            || async {
                dh::stop_sqld()?;
                let data = dev::state_dir().join("sqld");
                let aside = dev::state_dir().join("sqld.lost");
                // a copy left by an earlier drill, if any
                let _ = std::fs::remove_dir_all(&aside);
                std::fs::rename(&data, &aside).map_err(|e| format!("{}: {e}", data.display()))?;
                dh::start_sqld().map_err(|e| format!("{e:#}"))?;
                Ok("a fresh, empty sqld".to_string())
            },
        )
        .await;
    suite
        .run_text("restore from the export", || async {
            let path = export.to_string_lossy().to_string();
            // the fresh database may hold the nodes' first heartbeats already
            azctl(&[
                "backup",
                "restore",
                "--from",
                &path,
                "--into-env",
                dev::DEV_ENV,
                "--force",
            ])
            .await
            .map(|d| d.to_string())
        })
        .await;
    suite
        .run_text(
            "turso_restore_rows_equal: every table has its very rows again",
            || async {
                let after = table_digests(r.dev()).await?;
                let differ: Vec<String> = before
                    .iter()
                    .filter(|b| !after.contains(b))
                    .map(|(t, n, _)| {
                        let now = after.iter().find(|a| a.0 == *t).map(|a| a.1);
                        format!("{t}: {n} rows before, {now:?} after, other contents")
                    })
                    .collect();
                if differ.is_empty() {
                    let rows: usize = after.iter().map(|a| a.1).sum();
                    Ok(format!("{} tables, {rows} rows, equal", after.len()))
                } else {
                    Err(differ.join("; "))
                }
            },
        )
        .await;
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    finish(r, suite, load, expect_of(0, 6)).await;
    // a temp file: the next drill writes its own
    let _ = std::fs::remove_file(&export);
}

/// Whether the bucket of `c` has room for `size` more bytes now, read the way the quota shows
/// it: a multipart upload's one part of that size is taken or refused with `quota_exceeded`, and
/// the upload is aborted either way (the part's hold ends at once), so the probe holds nothing
/// when it is done. A bytes-exact reading of what the open sessions hold, as no admin route
/// answers it (X-DELTA-EDGE-8). Anything but those two answers is an error.
async fn room_for(
    r: &Run<'_>,
    c: &azlin_proto::s3req::S3Client,
    size: ByteSize,
) -> Result<bool, String> {
    let t = &r.cx.target;
    let key = format!("probe-{}", size.get());
    let created = send(&t.http, c.create_multipart((t.now)(), &key, ""))
        .await
        .map_err(|e| format!("{e:#}"))?;
    let id = azlin_proto::s3req::xml_text(&String::from_utf8_lossy(&created.2), "UploadId")
        .ok_or("no UploadId")?
        .to_string();
    let part = send(
        &t.http,
        c.upload_part((t.now)(), &key, &id, 1, pattern(&key, size)),
    )
    .await
    .map_err(|e| format!("{e:#}"))?;
    let fits = match (part.0, super::header(&part.1, "x-azlin-error")) {
        (200, _) => true,
        (status, Some("quota_exceeded")) if status >= 400 => false,
        (status, code) => {
            return Err(format!("a part of {} B: {status} {code:?}", size.get()));
        }
    };
    let aborted = send(&t.http, c.abort_multipart((t.now)(), &key, &id))
        .await
        .map_err(|e| format!("{e:#}"))?;
    if aborted.0 != 204 && aborted.0 != 200 {
        return Err(format!(
            "aborting the probe of {} B: {}",
            size.get(),
            aborted.0
        ));
    }
    Ok(fits)
}

/// The room of the bucket of `c` is `size` bytes exactly: a part of that size fits and one byte
/// more does not.
async fn room_is(
    r: &Run<'_>,
    c: &azlin_proto::s3req::S3Client,
    size: ByteSize,
) -> Result<azlin_proto::outcome::Evidence, String> {
    let one_more = size.saturating_add(ByteSize::new(1));
    if !room_for(r, c, size).await? {
        return Err(format!(
            "no room for {} B: less is free than expected",
            size.get()
        ));
    }
    if room_for(r, c, one_more).await? {
        return Err(format!(
            "room for {} B: more is free than expected",
            one_more.get()
        ));
    }
    azlin_proto::outcome::Evidence::looked(
        2,
        "probes of the bucket's room",
        format!("room for {} B and not one byte more", size.get()),
    )
}

async fn abandoned_upload(r: &Run<'_>, suite: &mut Suite) {
    // the quota the abandoned upload's session reserves against, in a bucket of its own: its room
    // is read before the upload, after the crash and after the GC (X-DELTA-EDGE-8: the scenario
    // claimed "the quota they reserved is free again" and no step read it)
    const QUOTA: ByteSize = ByteSize::mib(12);
    const ABANDONED: ByteSize = ByteSize::mib(9);
    let c = match quota_bucket(r, QUOTA.to_i64()).await {
        Ok(c) => c,
        Err(e) => {
            suite.add("a bucket with a 12 MiB quota", Instant::now(), Err(e));
            return;
        }
    };
    // live objects GC must keep: a GC that deleted live data passed when only counts were read
    let objs = seed_step(r, suite, 5, 256 * 1024 + 1).await;
    suite
        .run("the bucket's room before the upload is its quota", || {
            room_is(r, &c, QUOTA)
        })
        .await;
    let shards = |st: &sv::StoreStatus| st.disks.iter().map(|d| d.shards).sum::<u64>();
    let Some(used_before) = r
        .status_or(suite, "the store before the upload")
        .await
        .map(|st| shards(&st))
    else {
        return;
    };
    let log = Path::new(&r.node.dir).join("s3d.log");
    let logged = std::fs::metadata(&log).map(|m| m.len()).unwrap_or(0);
    suite
        .run_text(
            "the node dies with receipts in hand, before the commit",
            || async {
                dh::set_fault(
                    &r.node,
                    json!({"crash_at": {"point": "before_commit", "after": 0}}),
                )
                .await?;
                let key = format!("chaos-store/{}/abandoned", r.sc.name);
                // the PUT never gets an answer: the node dies first
                let _ = put_on(r, &c, &key, ABANDONED.to_usize()).await;
                wait_dead(&r.node, Duration::from_secs(30)).await?;
                crash_logged(&log, logged, "before_commit")
            },
        )
        .await;
    suite
        .run_text(&format!("restart {}", r.node.name), || async {
            r.start().await
        })
        .await;
    // the crash left the upload's receipted shards on the disks: what GC is to drop (when none
    // appeared, "dropped" below proved nothing)
    let mut after_crash = 0;
    suite
        .run_text(
            "the abandoned upload left its shards on the disks",
            || async {
                let deadline = Instant::now() + Duration::from_secs(120);
                loop {
                    let now = shards(&r.status().await?);
                    if now > used_before {
                        after_crash = now;
                        return Ok(format!("shards {used_before} -> {now}"));
                    }
                    if Instant::now() > deadline {
                        return Err(format!("shards {used_before} -> {now}: none left behind"));
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            },
        )
        .await;
    suite
        .run(
            "the abandoned session still holds its bytes: the room is the quota less them",
            || room_is(r, &c, QUOTA.saturating_sub(ABANDONED)),
        )
        .await;
    suite
        .run_text("the uncommitted object does not exist", || async {
            let key = format!("chaos-store/{}/abandoned", r.sc.name);
            let t = &r.cx.target;
            let got = send(&t.http, c.get_object((t.now)(), &key, None, vec![]))
                .await
                .map_err(|e| format!("{e:#}"))?;
            match got.0 {
                404 => Ok("404".to_string()),
                st => Err(format!("GET {st}")),
            }
        })
        .await;
    suite
        .run_text(
            "the session expires (the node's clock moves 8 days on)",
            || async {
                dh::set_fault(&r.node, json!({"clock_offset": 8 * 86_400})).await?;
                r.admin("/admin/gc-now", json!({})).await
            },
        )
        .await;
    suite
        .run_text("GC deletes the receipted shards, and only them", || async {
            let deadline = Instant::now() + Duration::from_secs(300);
            loop {
                let now = shards(&r.status().await?);
                if after_crash > used_before && now <= used_before {
                    return Ok(format!("shards {used_before} -> {after_crash} -> {now}"));
                }
                if Instant::now() > deadline {
                    return Err(format!(
                        "shards {used_before} -> {after_crash} -> {now} after 300 s"
                    ));
                }
                // a busy node takes the next round's request
                let _ = r.admin("/admin/gc-now", json!({})).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        })
        .await;
    // the node's clock back before the reads: requests signed now are 8 days early for it (403,
    // TESTROUND28), and a clock left 8 days on skews every later scenario
    suite
        .run_text("the node's clock is this machine's again", || async {
            dh::set_fault(&r.node, json!({"clock_offset": 0}))
                .await
                .map(|()| "reset".to_string())
        })
        .await;
    suite
        .run(
            "the reserved bytes are free again: the room is the first value",
            || room_is(r, &c, QUOTA),
        )
        .await;
    suite
        .run_text("the live objects read back after the GC", || {
            r.reads_back(&objs)
        })
        .await;
    events(r, suite).await;
}

async fn leader_loss(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    let leader = r.dev().leader().await;
    let victim = leader.as_deref().and_then(|l| r.dev().node(l)).cloned();
    let Some(victim) = victim else {
        suite.add(
            "a metadata leader",
            Instant::now(),
            Err(format!("leader {leader:?}")),
        );
        // nothing was injected and no invariant can judge a load that never met its fault: the
        // failed check above is the verdict (REVIEW28 C3-1: said, not silent)
        load.stop()
            .await
            .waive("no metadata leader: the failed check above is the verdict");
        return;
    };
    suite
        .run_text(
            &format!("kill -9 the leader {} with commits in flight", victim.name),
            || async { dh::kill_node(&victim, true) },
        )
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    suite
        .run_text("a new leader took over", || async {
            match r.dev().leader().await {
                Some(l) if l != victim.name => Ok(l),
                other => Err(format!("leader {other:?}")),
            }
        })
        .await;
    suite
        .run_text(&format!("restart {}", victim.name), || async {
            dh::restart_node(r.dev(), &victim)
                .map(|()| "started".to_string())
                .map_err(|e| format!("{e:#}"))
        })
        .await;
    // while its server was down the writes waited (no ack at 4 of 6): they are taken again
    suite
        .run_text("writes are taken again once the server is back", || async {
            if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                return Err("not healthy after 120 s".into());
            }
            let key = format!("chaos-store/{}/after", r.sc.name);
            let mut last = 0;
            for _ in 0..10 {
                last = r.put(&key, pattern(&key, ByteSize::of_len(4096))).await?.0;
                if last == 200 {
                    return Ok("200".to_string());
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            Err(format!("PUT {last}"))
        })
        .await;
    let exp = Expect {
        writes_wait: true,
        ..expect_of(1, 6)
    };
    finish(r, suite, load, exp).await;
}

async fn ingest_crash(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    let t = &r.cx.target;
    let key = format!("chaos-store/{}/multipart", r.sc.name);
    let part = |i: u32| {
        pattern(
            &format!("{key}#{i}"),
            ByteSize::of_len(5 * 1024 * 1024 + i as usize),
        )
    };
    let mut etags: Vec<(u32, String)> = Vec::new();
    let mut upload = String::new();
    let started = Instant::now();
    let begun = async {
        let resp = send(&t.http, t.client.create_multipart((t.now)(), &key, ""))
            .await
            .map_err(|e| format!("{e:#}"))?;
        let id = azlin_proto::s3req::xml_text(&String::from_utf8_lossy(&resp.2), "UploadId")
            .ok_or("no UploadId")?
            .to_string();
        let mut tags = Vec::new();
        for i in 1..=3u32 {
            let r2 = send(
                &t.http,
                t.client.upload_part((t.now)(), &key, &id, i, part(i)),
            )
            .await
            .map_err(|e| format!("part {i}: {e:#}"))?;
            if r2.0 != 200 {
                return Err(format!("part {i}: {}", r2.0));
            }
            tags.push((i, super::header(&r2.1, "etag").unwrap_or("").to_string()));
        }
        Ok::<_, String>((id, tags))
    }
    .await;
    match begun {
        Ok((id, tags)) => {
            suite.add("three parts acknowledged", started, Ok(id.clone()));
            upload = id;
            etags = tags;
        }
        Err(e) => suite.add("three parts acknowledged", started, Err(e)),
    }
    suite
        .run_text(&format!("kill -9 {} mid-upload", r.node.name), || async {
            dh::kill_node(&r.node, true)
        })
        .await;
    suite
        .run_text(&format!("restart {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text(
            "the upload goes on from the acknowledged parts and completes",
            || async {
                if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                    return Err("not healthy after 120 s".into());
                }
                let r4 = send(
                    &t.http,
                    t.client.upload_part((t.now)(), &key, &upload, 4, part(4)),
                )
                .await
                .map_err(|e| format!("part 4: {e:#}"))?;
                if r4.0 != 200 {
                    return Err(format!("part 4: {}", r4.0));
                }
                let mut all = etags.clone();
                all.push((4, super::header(&r4.1, "etag").unwrap_or("").to_string()));
                let done = send(
                    &t.http,
                    t.client
                        .complete_multipart((t.now)(), &key, &upload, &all, vec![]),
                )
                .await
                .map_err(|e| format!("complete: {e:#}"))?;
                if done.0 != 200 {
                    return Err(format!(
                        "complete: {} {}",
                        done.0,
                        String::from_utf8_lossy(&done.2)
                    ));
                }
                let want: Vec<u8> = (1..=4).flat_map(part).collect();
                match r.get(&key).await? {
                    (200, body) if body == want => Ok(format!("{} B whole", body.len())),
                    (200, body) => Err(format!(
                        "WRONG BYTES: {} B, want {}",
                        body.len(),
                        want.len()
                    )),
                    (st, _) => Err(format!("GET {st}")),
                }
            },
        )
        .await;
    let exp = Expect {
        expect_serving: false,
        ..expect_of(1, 6)
    };
    finish(r, suite, load, exp).await;
}

/// The mode (a) scenarios drive the client's shard path (sessions, shard PUTs, receipts,
/// commits), which lives with the mode (a) client; `azctl test client --mode-a <scenario>` runs
/// it against this environment.
async fn mode_a(r: &Run<'_>, suite: &mut Suite) {
    let name = r.sc.name;
    suite
        .run_text(&format!("the mode (a) client's {name} run"), || async {
            azctl(&["test", "client", "--mode-a", name])
                .await
                .map(|d| super::truncate(&d.to_string(), 300))
        })
        .await;
    events(r, suite).await;
}

async fn all_full(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 5, 100 * 1024).await;
    let load = r.cx.load(r.sc.name);
    // the load writes, deletes and swaps its hot keys before the disks fill and again once
    // there is room: I1b and I3 judge what it did (CHAOSSTORE28: the disks filled at once, its
    // first writes waited out the fault, and the run ended with 8 writes, no delete and no CAS)
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    for label in r.disks.clone() {
        suite
            .run_text(&format!("{label} is full"), || async {
                sv::disk_fault(&r.node, &label, json!({"enospc": true}))
                    .await
                    .map(|()| "full".to_string())
            })
            .await;
    }
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    suite
        .run_text("a PUT fails cleanly, never 200", || async {
            let key = format!("chaos-store/{}/no-room", r.sc.name);
            let (st, _) = r
                .put(&key, pattern(&key, ByteSize::of_len(300 * 1024)))
                .await?;
            if st == 507 || st == 503 {
                Ok(format!("{st}"))
            } else {
                Err(format!("PUT {st} with every disk full"))
            }
        })
        .await;
    suite.run_text("reads go on", || r.reads_back(&objs)).await;
    suite
        .run_text("listings go on", || async {
            let t = &r.cx.target;
            let resp = send(
                &t.http,
                t.client
                    .list_v2((t.now)(), "chaos-store/", None, 100, None, None),
            )
            .await
            .map_err(|e| format!("{e:#}"))?;
            if resp.0 == 200 {
                Ok("200".to_string())
            } else {
                Err(format!("LIST {}", resp.0))
            }
        })
        .await;
    suite
        .run_text("the disks' faults are cleared", || {
            dh::clear_faults(r.dev())
        })
        .await;
    suite
        .run_text("with space back, writes work again", || async {
            let key = format!("chaos-store/{}/room-again", r.sc.name);
            let (st, _) = r
                .put(&key, pattern(&key, ByteSize::of_len(300 * 1024)))
                .await?;
            if st == 200 {
                Ok("200".to_string())
            } else {
                Err(format!("PUT {st}"))
            }
        })
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(15))).await;
    let exp = Expect {
        expect_serving: false,
        allowed_errors: vec![
            "507*".into(),
            "put-507".into(),
            "503*".into(),
            "put-503".into(),
        ],
        ..expect_of(0, 6)
    };
    finish(r, suite, load, exp).await;
}

/// Writes `<node dir>/disk-total` and restarts the node, so its disks report that size.
async fn small_disks(r: &Run<'_>, suite: &mut Suite, bytes: u64) {
    suite
        .run_text(
            &format!("disks of {} for this run", azinit::util::human_bytes(bytes)),
            || async {
                let file = Path::new(&r.node.dir).join(dev::DISK_TOTAL_FILE);
                std::fs::write(&file, bytes.to_string())
                    .map_err(|e| format!("{}: {e}", file.display()))?;
                r.stop().await?;
                r.start().await?;
                if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                    return Err("not healthy after 120 s".to_string());
                }
                // healthy is not yet routed: the balancer takes the node back on its next
                // health pass, and a write before it meets a closed connection
                r.routed(Duration::from_secs(30)).await
            },
        )
        .await;
}

/// The node's disks back at their normal size.
async fn normal_disks(r: &Run<'_>) {
    let file = Path::new(&r.node.dir).join(dev::DISK_TOTAL_FILE);
    if file.exists() {
        if let Err(e) = std::fs::remove_file(&file) {
            say!("  {}: {e}", file.display());
        }
    }
}

/// Fill of the node's disks: used / total over all of them; an error when the node does not
/// answer or reports no size (it read 0 %, and a fill loop went on writing).
async fn fill(r: &Run<'_>) -> Result<f64, String> {
    let st = r.status().await?;
    let used: u64 = st.disks.iter().map(|d| d.used).sum();
    let total: u64 = st.disks.iter().map(|d| d.total).sum();
    if total == 0 {
        Err("the node reports no disk size".into())
    } else {
        Ok(used as f64 / total as f64)
    }
}

/// New disk directories reach the map's draft the way the operator's flow takes them: the node
/// opens them (rescan), reports them with its hardware, and `server confirm` takes them into the
/// draft. `map apply --dev-skip-burnin` then publishes them (process-mode disks have no burn-in).
/// New disks join as an operator adds them: the bays filled (new directories here), `disk
/// rescan`, each disk burned in with its wipe confirmed by its tag (a directory takes seconds),
/// then `server confirm` puts them into the draft. `map plan` then counts them in, as their
/// burn-in records are in Turso.
async fn disks_confirm(r: &Run<'_>, labels: &[String]) -> Result<Value, String> {
    for label in labels {
        let dir = Path::new(&r.node.dir).join(label);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    azctl(&["disk", "rescan", &r.node.name]).await?;
    let rows = wait_disks_reported(&r.node, labels, Duration::from_secs(180)).await?;
    for label in labels {
        let tag = rows
            .iter()
            .find(|(l, _)| l == label)
            .map(|(_, t)| t.clone())
            .ok_or_else(|| format!("{label}: the disk monitor does not report it"))?;
        let body = json!({"disk": label, "confirm": tag, "wipe": true});
        dh::admin_post(&r.node, "/admin/disks/burnin", body)
            .await
            .map_err(|e| format!("burn-in of {label}: {e}"))?;
    }
    wait_burnins(&r.node, labels, Duration::from_secs(600)).await?;
    // the hardware report with the burned-in disks goes out with the node's next heartbeats
    let server = r.node.id.to_string();
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let doc = azctl(&["server", "confirm", &server]).await?;
        let added = find_array(&doc, "added").map_or(0, |a| a.len());
        if added >= labels.len() {
            return Ok(doc);
        }
        if Instant::now() > deadline {
            return Err(format!(
                "`server confirm` added {added} of {} disks: {doc}",
                labels.len()
            ));
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// `map apply` for the dev stack's directory disks.
async fn apply() -> Result<Value, String> {
    azctl(&["map", "apply", "--dev-skip-burnin"]).await
}

/// The share of all shard positions `map plan` moves.
fn planned_share(plan: &Value) -> f64 {
    let all = f64::from(azlin_proto::placement::PG_COUNT) * azlin_proto::placement::SHARDS as f64;
    plan["plan"]["moved"].as_f64().unwrap_or(0.0) / all
}

async fn add_bays(r: &Run<'_>, suite: &mut Suite) {
    const DISK: u64 = 64 * 1024 * 1024;
    const OBJECT: u64 = 4 * 1024 * 1024;
    small_disks(r, suite, DISK).await;
    suite
        .run_text("fill the 12 disks to 75 %", || async {
            // the disks hold 12 x 64 MiB and every object takes 1.5 times its size: writing past
            // twice that means the node does not see its disks fill, and in process mode the bytes
            // land on this machine's own disk, so the fill stops there
            let cap = (2 * 12 * DISK) / (OBJECT * 3 / 2);
            let mut i = 0u64;
            while fill(r).await? < 0.75 {
                if i >= cap {
                    let st = r.status().await?;
                    let total: u64 = st.disks.iter().map(|d| d.total).sum();
                    return Err(format!(
                        "{i} objects did not fill the disks to 75 % ({:.0} %, {} reported in all): the node does not see its disks' size",
                        fill(r).await? * 100.0,
                        azinit::util::human_bytes(total)
                    ));
                }
                let key = format!("chaos-store/{}/fill/{i:06}", r.sc.name);
                let (st, _) = r.put(&key, pattern(&key, ByteSize::of_len(OBJECT as usize))).await?;
                if st != 200 {
                    return Err(format!("PUT {key}: {st} at {:.0} %", fill(r).await? * 100.0));
                }
                i += 1;
            }
            Ok(format!("{i} objects, {:.0} %", fill(r).await? * 100.0))
        })
        .await;
    let Some(before) = r.status_or(suite, "the store before the disks join").await else {
        normal_disks(r).await;
        return;
    };
    let load = r.cx.load(r.sc.name);
    let mut planned = 0.0f64;
    let mut epoch = 0u64;
    suite
        .run_text(
            "5 disks join the free bays: rescan, burn-in, `server confirm`, `map plan`, `map apply`",
            || async {
                let labels: Vec<String> = (12..17).map(|n| format!("azlin-data{n}")).collect();
                disks_confirm(r, &labels).await?;
                planned = planned_share(&azctl(&["map", "plan"]).await?);
                epoch = apply().await?["result"]["epoch"].as_u64().unwrap_or(0);
                Ok(format!(
                    "epoch {epoch} planned to move {:.1} % of the shards",
                    planned * 100.0
                ))
            },
        )
        .await;
    suite
        .run_text(
            "`azctl map progress`: every node holds the new epoch",
            || async {
                let progress = azctl(&["map", "progress"]).await?;
                Ok(super::truncate(&progress.to_string(), 200))
            },
        )
        .await;
    suite
        .run_text(
            "backfill settles: every group in place on the new epoch, every PG at 6 of 6",
            || async {
                sv::wait_settled(r.dev(), epoch, Duration::from_secs(900)).await?;
                sv::wait_pgs(r.dev(), 6, Duration::from_secs(60)).await
            },
        )
        .await;
    suite
        .run_text(
            "the new disks hold about 5/17 of the shards, within 1.2x of the plan",
            || async {
                let after = r.status().await?;
                let total: u64 = after.disks.iter().map(|d| d.shards).sum();
                let new: u64 = after
                    .disks
                    .iter()
                    .filter(|d| before.disk(&d.label).is_none())
                    .map(|d| d.shards)
                    .sum();
                let moved = if total == 0 {
                    0.0
                } else {
                    new as f64 / total as f64
                };
                let reference = if planned > 0.0 { planned } else { 5.0 / 17.0 };
                if moved > 0.0 && moved <= reference * 1.2 && moved >= reference / 1.2 {
                    Ok(format!(
                        "{:.1} % moved, plan {:.1} %",
                        moved * 100.0,
                        reference * 100.0
                    ))
                } else {
                    Err(format!(
                        "{:.1} % moved, plan {:.1} %",
                        moved * 100.0,
                        reference * 100.0
                    ))
                }
            },
        )
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
    normal_disks(r).await;
}

async fn weight_storm(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    let ids: Vec<u32> = match r.status().await {
        Ok(st) => st.disks.iter().filter_map(|d| d.id).collect(),
        Err(e) => {
            suite.add("the disks to weigh", Instant::now(), Err(e));
            Vec::new()
        }
    };
    if ids.is_empty() {
        suite.add(
            "the disks to weigh",
            Instant::now(),
            Err("no disk has a map id".into()),
        );
        finish(r, suite, load, expect_of(0, 6)).await;
        return;
    }
    let mut refused = 0;
    let mut lowest = u64::MAX;
    // each round's PGs as a survey after that round saw them: an unreadable status or one
    // without a histogram read as 6 of 6 (ARCH27 K13)
    let mut surveyed = Vec::new();
    for round in 0..6usize {
        let started = Instant::now();
        let disk = ids
            .get(round % ids.len().max(1))
            .copied()
            .unwrap_or(0)
            .to_string();
        let weight = if round % 2 == 0 { "500" } else { "1000" };
        let r1 = azctl(&["disk", "weight", &disk, weight]).await;
        let r2 = match r1 {
            Ok(_) => apply().await,
            Err(e) => Err(e),
        };
        match r2 {
            Ok(_) => {
                let published = azctl(&["map", "progress"]).await;
                suite.add(
                    &format!("epoch {round}: disk {disk} weight {weight}"),
                    started,
                    published.map(|d| super::truncate(&d.to_string(), 120)),
                );
            }
            Err(e) if e.contains("unsettled") => {
                refused += 1;
                suite.add(
                    &format!("epoch {round}: refused while two are unsettled"),
                    started,
                    Ok(e),
                );
            }
            Err(e) => suite.add(&format!("epoch {round}"), started, Err(e)),
        }
        match r.status().await {
            Ok(st) if !st.pgs.is_empty() => {
                lowest = lowest.min(
                    6 - u64::from(st.pgs_at("5") > 0)
                        .max(u64::from(st.pgs_at("4") > 0) * 2)
                        .max(u64::from(st.pgs_at("lost") > 0) * 3),
                );
                surveyed.push(round);
            }
            Ok(_) => {}
            Err(e) => suite.add(&format!("epoch {round}: the store"), started, Err(e)),
        }
    }
    suite.add(
        "`azctl map sign` refused a third unsettled epoch at least once",
        Instant::now(),
        if refused > 0 {
            Ok(format!("{refused} refusals"))
        } else {
            Err("never refused".into())
        },
    );
    suite.add(
        "no PG fell below 5 of 6 because of a move",
        Instant::now(),
        if surveyed.is_empty() {
            Err("no round had a PG histogram to judge".into())
        } else if lowest >= 5 {
            Ok(format!(
                "at least 5 of 6 throughout ({} rounds surveyed)",
                surveyed.len()
            ))
        } else {
            Err(format!("worst {lowest} of 6"))
        },
    );
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// A new, empty disk directory on the node, with the health reading it should show written
/// before the node opens it.
async fn new_disk(r: &Run<'_>, label: &str, health: &DiskHealth) -> Result<Value, String> {
    let dir = Path::new(&r.node.dir).join(label);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    write_health(&dir, health)?;
    azctl(&["disk", "rescan", &r.node.name]).await
}

/// A healthy enterprise CMR disk, as admission wants to see one.
fn good_identity() -> Identity {
    Identity {
        model: "ST16000NM001G-2KK103".into(),
        firmware: "SN03".into(),
        trim: false,
        rpm: Some(7200),
        zoned: "none".into(),
    }
}

/// A drive-managed SMR disk: it spins, takes TRIM and admits no zones.
fn smr_identity() -> Identity {
    Identity {
        model: "WDC WD60EFAX-68JH4N1".into(),
        firmware: "82.00A82".into(),
        trim: true,
        rpm: Some(5400),
        zoned: "none".into(),
    }
}

/// Healthy SMART counters, but with the counter of `attr` (5, 187, 188, 197, 198 or 199) at
/// `value`.
fn smart_with(attr: u8, value: u64) -> SmartSummary {
    let mut s = SmartSummary {
        readable: true,
        passed: Some(true),
        reallocated: Some(0),
        pending: Some(0),
        uncorrectable: Some(0),
        offline_uncorrectable: Some(0),
        command_timeouts: Some(0),
        crc_errors: Some(0),
        temp_c: Some(38),
        power_on_hours: Some(20_000),
    };
    let counter = match attr {
        5 => &mut s.reallocated,
        187 => &mut s.uncorrectable,
        188 => &mut s.command_timeouts,
        197 => &mut s.pending,
        198 => &mut s.offline_uncorrectable,
        _ => &mut s.crc_errors,
    };
    *counter = Some(value);
    s
}

/// A reading as init would leave it for an ATA disk.
fn health(identity: Identity, smart: SmartSummary) -> DiskHealth {
    DiskHealth {
        dev: "fake".into(),
        at: azinit::util::now(),
        protocol: Protocol::Ata,
        smart,
        identity: Some(identity),
        ..Default::default()
    }
}

/// Puts a disk's fake health reading into its directory, where s3d reads it in process mode
/// instead of init's. It is written to a temporary name and renamed, so a reader never sees half
/// of it.
fn write_health(dir: &Path, h: &DiskHealth) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(h).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{FAKE_FILE}.tmp"));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let to = dir.join(FAKE_FILE);
    std::fs::rename(&tmp, &to).map_err(|e| format!("{}: {e}", to.display()))
}

/// Burns in the disk behind `label` the way `azctl disk burnin` asks the node to, confirming the
/// wipe with its serial (a process-mode disk's serial is its path), and waits for the run's end:
/// the run as the node reports it, or the node's refusal.
async fn burnin(r: &Run<'_>, label: &str) -> Result<BurnInView, String> {
    use azlin_proto::admin_doc::{BurnInAnswer, DiskLifeDoc};
    let serial = r.disk_dir(label).display().to_string();
    let started = r
        .admin(
            "/admin/disks/burnin",
            json!({"disk": label, "confirm": serial, "wipe": true}),
        )
        .await?;
    let run_id = match serde_json::from_str::<BurnInAnswer>(&started) {
        Ok(BurnInAnswer::Started { run_id, .. }) => run_id,
        Ok(other) => return Err(format!("no burn-in run started: {other:?}")),
        Err(e) => return Err(format!("the burn-in's answer {started:?}: {e}")),
    };
    let deadline = Instant::now() + Duration::from_secs(900);
    loop {
        let life: DiskLifeDoc = dh::admin_doc(&r.node, "/admin/disks/life").await?;
        let run = life.burnins.into_iter().find(|b| b.run_id == run_id);
        if let Some(run) = run.filter(|b| b.result.is_some()) {
            return Ok(run);
        }
        if Instant::now() > deadline {
            return Err(format!(
                "burn-in {run_id} on {label} did not end within 900 s"
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// The first array under `key` anywhere in a document (`server confirm`'s `added` and `refused`
/// sit wherever its document puts them).
fn find_array<'a>(v: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    match v {
        Value::Object(m) => m
            .get(key)
            .and_then(|x| x.as_array())
            .or_else(|| m.values().find_map(|x| find_array(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_array(x, key)),
        _ => None,
    }
}

/// A new disk with a health reading (its identity, its SMART), reported and put to `server
/// confirm`: the confirm document.
async fn confirm_new_disk(r: &Run<'_>, label: &str, h: &DiskHealth) -> Result<Value, String> {
    new_disk(r, label, h).await?;
    // the hardware report goes out with the node's next heartbeats
    tokio::time::sleep(Duration::from_secs(20)).await;
    azctl(&["server", "confirm", &r.node.id.to_string()]).await
}

/// The map id of the one disk a confirm document added.
fn added_disk(doc: &Value) -> Result<String, String> {
    let added = find_array(doc, "added").ok_or_else(|| format!("no `added` in {doc}"))?;
    match added.as_slice() {
        [one] => one
            .get(0)
            .and_then(|id| id.as_u64())
            .map(|id| id.to_string())
            .ok_or_else(|| format!("an added disk without an id: {one}")),
        other => Err(format!(
            "{} disks added, the test added one: {other:?}",
            other.len()
        )),
    }
}

async fn admission(r: &Run<'_>, suite: &mut Suite) {
    let label = "azlin-data12";
    match r.sc.name {
        "smr-disk-refused" => {
            let smr = health(smr_identity(), smart_with(5, 0));
            suite
                .run_text(
                    "a drive-managed SMR disk appears; `server confirm` refuses it with the reason",
                    || async {
                        let doc = confirm_new_disk(r, label, &smr).await?;
                        let refused = find_array(&doc, "refused")
                            .cloned()
                            .ok_or_else(|| format!("no refused list in {doc}"))?;
                        let ours = refused.iter().find(|d| d["dev"] == label);
                        match ours {
                            Some(d)
                                if d["why"]
                                    .as_str()
                                    .is_some_and(|w| w.contains("SMR") || w.contains("smr")) =>
                            {
                                Ok(d["why"].to_string())
                            }
                            Some(d) => Err(format!("refused, but not for SMR: {d}")),
                            None => Err(format!("not refused: {doc}")),
                        }
                    },
                )
                .await;
        }
        "burn-in-fails-on-smart-growth" => {
            let dir = r.disk_dir(label);
            suite
                .run_text(
                    "a good-looking disk with clean counters passes admission",
                    || async {
                        let doc =
                            confirm_new_disk(r, label, &health(good_identity(), smart_with(5, 0)))
                                .await?;
                        Ok(format!("disk {} in burn-in", added_disk(&doc)?))
                    },
                )
                .await;
            suite
                .run_text(
                    "its reallocated sectors climb while burn-in runs; burn-in fails on SMART",
                    || async {
                        // the counter climbs every half second until the run ends; the disk
                        // answers each I/O 25 ms late meanwhile, so the bounded process-mode pass
                        // (64 MiB, over a hundred I/Os) outlasts several climbs and the reading
                        // before the run differs from the one after it (on a fast disk the whole
                        // pass took less than one climb)
                        sv::disk_fault(&r.node, label, json!({"slow_io_ms": 25})).await?;
                        let climbing = dir.clone();
                        let climber = tokio::spawn(async move {
                            for n in 1u64..=7200 {
                                let h = health(good_identity(), smart_with(5, n * 8));
                                if let Err(e) = write_health(&climbing, &h) {
                                    say!("  the fake reading: {e}");
                                }
                                tokio::time::sleep(Duration::from_millis(500)).await;
                            }
                        });
                        let outcome = burnin(r, label).await;
                        climber.abort();
                        sv::disk_fault(&r.node, label, json!({})).await?;
                        match outcome {
                            Ok(d) if d.result == Some(BurnInResult::Failed) => {
                                let why = d.reason;
                                if why.contains("SMART 5") {
                                    Ok(why)
                                } else {
                                    Err(format!("failed, but not on SMART 5: {why}"))
                                }
                            }
                            Ok(d) => Err(format!("burn-in ended {:?}: {}", d.result, d.reason)),
                            Err(e) if e.contains("SMART 5") => Ok(e),
                            Err(e) => Err(format!("failed, but not on SMART 5: {e}")),
                        }
                    },
                )
                .await;
            suite
                .run_text(
                    "no passed marker lies on it, so it takes no shard",
                    || async {
                        let markers = find_files(&dir, MARKER_FILE);
                        if markers.is_empty() {
                            Ok("no marker".to_string())
                        } else {
                            Err(format!("a marker after a failed run: {markers:?}"))
                        }
                    },
                )
                .await;
        }
        "no-burn-in-record-never-in" => {
            let fresh = health(good_identity(), smart_with(5, 0));
            let mut disk = String::new();
            suite
                .run_text("a disk that never ran burn-in joins the draft", || async {
                    disk = added_disk(&confirm_new_disk(r, label, &fresh).await?)?;
                    Ok(format!("disk {disk}"))
                })
                .await;
            suite
                .run_text(
                    "set In by hand, `map plan` names it at the burn-in gate",
                    || async {
                        azctl(&["disk", "state", &disk, "in"]).await?;
                        let plan = azctl(&["map", "plan"]).await?;
                        let gate = find_array(&plan, "gate")
                            .cloned()
                            .ok_or_else(|| format!("the plan names no gate: {plan}"))?;
                        let held = gate.iter().any(|g| {
                            g["disk"].as_u64().map(|d| d.to_string()) == Some(disk.clone())
                        });
                        if held && plan["ok"] == false {
                            Ok(format!("{gate:?}"))
                        } else {
                            Err(format!("the gate let it through: {plan}"))
                        }
                    },
                )
                .await;
            suite
                .run_text("`map apply` refuses to sign it", || async {
                    match azctl(&["map", "apply"]).await {
                        Err(e) => Ok(e),
                        Ok(d) => Err(format!("signed: {d}")),
                    }
                })
                .await;
            // the hand-made map of the catalogue line: the dev environment signs past the gate
            // (`--dev-skip-burnin`), and the node must not honour In for a disk without its
            // burn-in marker. CHAOSSTORE28: the scenario stopped at azctl's refusal, so the
            // node's half ("not honoured by the node", its disk-attention) was never reached.
            suite
                .run_text(
                    "a map that says In anyway is published (signed past the gate)",
                    || async { apply().await.map(|_| "published".to_string()) },
                )
                .await;
            suite
                .run_text(
                    "the node does not honour it: the disk takes no shard, and says why",
                    || async {
                        let deadline = Instant::now() + Duration::from_secs(60);
                        loop {
                            let st = r.status().await?;
                            if let Some(d) = st.disk(label) {
                                if d.shards > 0 {
                                    return Err(format!("{} shards on it", d.shards));
                                }
                                if let Some(why) = &d.burnin {
                                    return Ok(why.clone());
                                }
                            }
                            if Instant::now() > deadline {
                                return Err(
                                    "after 60 s the node names no reason it refuses the disk"
                                        .to_string(),
                                );
                            }
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    },
                )
                .await;
            // a write lands while the map has it In: the writer takes the next candidate
            seed_step(r, suite, 12, 256 * 1024).await;
            suite
                .run_text("it holds no shard", || async {
                    let st = r.status().await?;
                    match st.disk(label) {
                        Some(d) if d.shards == 0 => Ok(format!("{} with 0 shards", d.state)),
                        Some(d) => Err(format!("{} with {} shards", d.state, d.shards)),
                        None => Ok("not in the store".to_string()),
                    }
                })
                .await;
            // the node pages the refusal while the map has the disk In, which is what it pages
            // about (its disk look follows each new map). TESTROUND29: the map took it Out 6 s
            // after In, so only a look in those 6 s could page it, and none came
            suite
                .run_text(
                    "the node pages it while the map has it In (disk_attention)",
                    || {
                        sv::expect_events(
                            r.dev(),
                            r.since,
                            &[k::DISK_REFUSED],
                            Duration::from_secs(90),
                        )
                    },
                )
                .await;
            // the map takes it out again, so its groups heal for the checks after this one
            suite
                .run_text("a published map takes it Out", || async {
                    azctl(&["disk", "state", &disk, "out"]).await?;
                    apply().await.map(|_| "published".to_string())
                })
                .await;
        }
        _ => {
            // burn-in on a disk that holds data: refused while the map has it In, and refused
            // still once the map takes it Out while its shards are on it
            let objs = seed_step(r, suite, 12, 1024 * 1024).await;
            let busy_disk = r.status().await.and_then(|st| {
                st.disks
                    .iter()
                    .filter(|d| d.shards > 0)
                    .filter_map(|d| d.id.map(|id| (d.label.clone(), id.to_string())))
                    .next_back()
                    .ok_or_else(|| "no disk holds a shard".to_string())
            });
            let (busy, id) = match busy_disk {
                Ok(b) => b,
                Err(e) => {
                    suite.add("a disk that holds data", Instant::now(), Err(e));
                    return;
                }
            };
            suite
                .run_text(
                    &format!("burn-in on {busy}, In and holding shards, is refused"),
                    || async { refused_for(burnin(r, &busy).await, &["drain", "map"]) },
                )
                .await;
            // repair is paused, so the shards stay on the disk after it goes Out
            suite
                .run_text("pause repair", || r.pause_repair(true))
                .await;
            suite
                .run_text(&format!("a published map takes {busy} Out"), || async {
                    azctl(&["disk", "state", &id, "out"]).await?;
                    apply().await?;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    match r.status().await?.disk(&busy) {
                        Some(d) if d.shards > 0 => {
                            Ok(format!("{} with {} shards", d.state, d.shards))
                        }
                        other => Err(format!("its shards are gone already: {other:?}")),
                    }
                })
                .await;
            suite
                .run_text(
                    &format!("burn-in on {busy}, Out but holding shards, is refused"),
                    || async { refused_for(burnin(r, &busy).await, &["live", "shards"]) },
                )
                .await;
            suite
                .run_text("its needles are untouched", || r.reads_back(&objs))
                .await;
            // Out is final: the disk does not come back In; repair moves its shards off it
            suite
                .run_text(&format!("repair resumes and empties {busy}"), || async {
                    r.pause_repair(false).await?;
                    let deadline = Instant::now() + Duration::from_secs(300);
                    loop {
                        match r.status().await?.disk(&busy) {
                            Some(d) if d.shards > 0 => {}
                            other => {
                                let state = other.map_or_else(
                                    || "not in the store".to_string(),
                                    |d| d.state.clone(),
                                );
                                return Ok(format!("emptied: {state}"));
                            }
                        }
                        if Instant::now() > deadline {
                            return Err(format!("{busy} still holds shards after 300 s"));
                        }
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                })
                .await;
        }
    }
    events(r, suite).await;
}

/// Ok with the reason when `outcome` is a refusal that names one of `words`.
fn refused_for(outcome: Result<BurnInView, String>, words: &[&str]) -> Result<String, String> {
    match outcome {
        Err(e) if words.iter().any(|w| e.contains(w)) => Ok(e),
        Err(e) => Err(format!("refused, but not for {words:?}: {e}")),
        Ok(d) => Err(format!("burn-in {} ran: {:?}", d.run_id, d.result)),
    }
}

async fn no_marker(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 12, 1024 * 1024).await;
    let Some([label, other]) = r.picked::<2>(suite) else {
        return;
    };
    let marker = r.disk_dir(&label).join(MARKER_FILE);
    let mut kept = Vec::new();
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text(&format!("{label} loses its burn-in marker"), || async {
            kept = std::fs::read(&marker).map_err(|e| format!("{}: {e}", marker.display()))?;
            std::fs::remove_file(&marker).map_err(|e| format!("{}: {e}", marker.display()))?;
            Ok(format!("{} removed", marker.display()))
        })
        .await;
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    let load = r.cx.load(r.sc.name);
    gate_holds(r, suite, &label, "no burn-in marker").await;
    // a marker is bound to its disk: another disk's, copied over, does not count
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text(
            &format!("{other}'s marker is copied onto {label}"),
            || async {
                let from = r.disk_dir(&other).join(MARKER_FILE);
                std::fs::copy(&from, &marker).map_err(|e| format!("{}: {e}", from.display()))?;
                Ok("copied".to_string())
            },
        )
        .await;
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    gate_holds(r, suite, &label, "does not count").await;
    suite
        .run_text("the shards already there still read", || {
            r.reads_back(&objs)
        })
        .await;
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text(&format!("{label} gets its own marker back"), || async {
            std::fs::write(&marker, &kept).map_err(|e| format!("{}: {e}", marker.display()))?;
            Ok("restored".to_string())
        })
        .await;
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text(&format!("{label} takes shards again"), || async {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let st = r.status().await?;
                match st.disk(&label) {
                    Some(d) if d.burnin.is_none() => return Ok(format!("{} shards", d.shards)),
                    Some(d) if Instant::now() > deadline => {
                        return Err(format!("still refused: {:?}", d.burnin))
                    }
                    None if Instant::now() > deadline => {
                        return Err(format!("{label} is not in the store"))
                    }
                    _ => tokio::time::sleep(Duration::from_secs(2)).await,
                }
            }
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// The node reports `label` as taking no shards for a reason naming `why`, and under load no
/// shard is written to it.
async fn gate_holds(r: &Run<'_>, suite: &mut Suite, label: &str, why: &str) {
    let started = azinit::util::now();
    let mut before = 0u64;
    suite
        .run_text(&format!("{label} takes no shards: {why}"), || async {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                // the node may still be starting: its admin port answers within the minute
                let st = match r.status().await {
                    Ok(st) => st,
                    Err(e) if Instant::now() > deadline => return Err(e),
                    Err(_) => {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        continue;
                    }
                };
                let disk = st.disk(label);
                if let Some(reason) = disk.and_then(|d| d.burnin.clone()) {
                    before = disk.map(|d| d.puts).unwrap_or(0);
                    return if reason.contains(why) {
                        Ok(reason)
                    } else {
                        Err(format!("refused, but not for {why:?}: {reason}"))
                    };
                }
                if Instant::now() > deadline {
                    return Err(format!("{label} still takes shards"));
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    suite
        .run_text(&format!("no new shard lands on {label}"), || async {
            let now = r.status().await?.disk(label).map(|d| d.puts).unwrap_or(0);
            if now <= before {
                Ok(format!("{before} -> {now}"))
            } else {
                Err(format!(
                    "{before} -> {now}: writes went to a disk without a valid marker"
                ))
            }
        })
        .await;
    // the disk monitor raises the attention (`disk_attention`) at its look; its first comes 15 s
    // after the start, later than the checks above, and the node must not stop before it
    suite
        .run_text(
            &format!("the disk monitor has looked at {label}"),
            || async {
                let deadline = Instant::now() + Duration::from_secs(90);
                loop {
                    let at = sv::disk_life(&r.node, label).await?.map(|d| d.updated_at);
                    if let Some(t) = at.filter(|t| *t >= started) {
                        return Ok(format!(
                            "looked {} s after the gate check began",
                            t - started
                        ));
                    }
                    if Instant::now() > deadline {
                        return Err(format!("no look at {label} since {started}: {at:?}"));
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            },
        )
        .await;
}

/// The fewest shards any PG has now: 6, 5, or 4 for 4 of 6 and below; None while the engine
/// has no histogram (no survey yet: no sample, never "6"); an error when the node does not
/// answer.
async fn worst_now(r: &Run<'_>) -> Result<Option<u64>, String> {
    let st = r.status().await?;
    Ok(if st.pgs.is_empty() {
        None
    } else if st.pgs_at("4") > 0 || st.pgs_at("lost") > 0 {
        Some(4)
    } else if st.pgs_at("5") > 0 {
        Some(5)
    } else {
        Some(6)
    })
}

#[derive(Debug, Clone, Copy)]
enum Drain {
    /// A SMART attribute climbs.
    Smart(u8),
    /// Reads fail with EIO.
    ReadErrors,
    /// A deep scrub finds bad needles.
    Scrub,
    /// Reads are persistently slow.
    Latency,
    /// Reads of one volume fail with EIO every time (bad sectors).
    BadSectors,
}

async fn drain(r: &Run<'_>, suite: &mut Suite, why: Drain) {
    let objs = seed_step(r, suite, 20, 2 * 1024 * 1024).await;
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    let load = r.cx.load(r.sc.name);
    let dir = r.disk_dir(&label);
    suite
        .run_text(&format!("{label}: {why:?}"), || async {
            match why {
                Drain::Smart(attr) => {
                    write_health(&dir, &health(good_identity(), smart_with(attr, 0)))?;
                    dh::set_fault(&r.node, json!({"smart_report_now": true})).await?;
                }
                Drain::ReadErrors => {
                    let f = json!({"read_eio": {"per_million": 50000}, "seed": 5});
                    sv::disk_fault(&r.node, &label, f).await?;
                }
                Drain::Scrub => {
                    rot_many(&dir, 20)?;
                    r.scrub(&label, true).await?;
                }
                Drain::Latency => {
                    let f = json!({"latency": {"base_ms": 300, "jitter_ms": 500}, "seed": 6});
                    sv::disk_fault(&r.node, &label, f).await?;
                }
                Drain::BadSectors => {
                    // the whole first volume; the disk's id file stays readable
                    let eio = json!({"ranges": [[0, 1u64 << 40]], "volume": "v00000001.dat"});
                    let f = json!({ "read_eio": eio });
                    sv::disk_fault(&r.node, &label, f).await?;
                }
            }
            Ok("set".to_string())
        })
        .await;
    let mut worst = 6u64;
    // samples of `worst`: a drain judged on none passed (ARCH27 K13)
    let mut sampled = 0usize;
    // the words the monitor's reason names the counter with
    let what = match why {
        Drain::Smart(attr) => format!("SMART {attr}"),
        Drain::ReadErrors | Drain::BadSectors => "I/O errors".to_string(),
        Drain::Scrub => "scrub".to_string(),
        Drain::Latency => "slower".to_string(),
    };
    suite
        .run_text(
            &format!("the node's disk monitor advises draining {label} for {what}"),
            || async {
                // the latency rule drains after its run of outlier samples in a row: each sample
                // is the reads between two looks, so each takes a round of reads and a look
                let budget = match why {
                    Drain::Latency => {
                        let run = azlin_proto::disklife::monitor::Limits::default()
                            .latency_drain_run as u64;
                        Duration::from_secs(run * 8 + 60)
                    }
                    _ => Duration::from_secs(600),
                };
                let deadline = Instant::now() + budget;
                let mut counter = 0u64;
                loop {
                    if let Drain::Smart(attr) = why {
                        // the counter climbs by 25 a reading, past every limit within two samples
                        counter += 25;
                        write_health(&dir, &health(good_identity(), smart_with(attr, counter)))?;
                        dh::set_fault(&r.node, json!({"smart_report_now": true})).await?;
                    }
                    if let Drain::Latency = why {
                        // reads of the scenario's objects (about half of their chunks have a
                        // shard on the slow disk, the rest on its siblings), then a look over them
                        let before = sv::disk_life(&r.node, &label).await?.map(|d| d.updated_at);
                        r.reads_back(&objs).await?;
                        dh::set_fault(&r.node, json!({"smart_report_now": true})).await?;
                        let waited = Instant::now();
                        while sv::disk_life(&r.node, &label).await?.map(|d| d.updated_at) == before
                            && waited.elapsed() < Duration::from_secs(10)
                        {
                            tokio::time::sleep(Duration::from_millis(200)).await;
                        }
                    }
                    if let Some(w) = worst_now(r).await? {
                        worst = worst.min(w);
                        sampled += 1;
                    }
                    let row = sv::disk_life(&r.node, &label).await?;
                    let verdict = row.as_ref().and_then(|d| d.assessment.clone());
                    if let Some(a) = verdict.as_ref().filter(|a| a.level >= Level::Drain) {
                        let reasons = a.reasons.join("; ");
                        return if reasons.contains(&what) {
                            Ok(reasons)
                        } else {
                            Err(format!("a drain, but not for {what}: {reasons}"))
                        };
                    }
                    if Instant::now() > deadline {
                        return Err(format!(
                            "no drain advice after {} s: {verdict:?}",
                            budget.as_secs()
                        ));
                    }
                    if !matches!(why, Drain::Latency) {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                }
            },
        )
        .await;
    // the node only advises; the liveness overlay is to act on the advice by itself, and where
    // it does not the scenario drains the disk as the operator would, to test the rest
    let mut draining = false;
    suite
        .run_text(&format!("{label}'s drain starts by itself"), || async {
            let deadline = Instant::now() + Duration::from_secs(120);
            loop {
                let state = r.status().await?.disk(&label).map(|d| d.state.clone());
                if state.as_deref() == Some("draining") {
                    draining = true;
                    return Ok("draining".to_string());
                }
                if Instant::now() > deadline {
                    return Err(format!(
                        "still {state:?} after 120 s: nothing acts on the advice"
                    ));
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        })
        .await;
    if !draining {
        suite
            .run_text(
                &format!("the operator drains {label} as advised"),
                || async {
                    let id = r
                        .status()
                        .await?
                        .disk(&label)
                        .and_then(|d| d.id)
                        .ok_or_else(|| format!("{label} has no map id"))?;
                    azctl(&["disk", "state", &id.to_string(), "draining"]).await?;
                    apply().await.map(|_| "applied".to_string())
                },
            )
            .await;
    }
    suite
        .run_text(
            &format!("{label} is drained while it serves: its live shards count down to 0"),
            || async {
                let deadline = Instant::now() + Duration::from_secs(900);
                loop {
                    if let Some(w) = worst_now(r).await? {
                        worst = worst.min(w);
                        sampled += 1;
                    }
                    let row = sv::disk_life(&r.node, &label).await?;
                    // the node reports the live bytes; a shard count where it has one
                    match row
                        .as_ref()
                        .and_then(|d| d.live.or(d.live_bytes.map(|b| b.get())))
                    {
                        Some(0) => {
                            let life = row.map(|d| d.lifecycle.as_str()).unwrap_or("?");
                            return Ok(format!("empty, {life}"));
                        }
                        left if Instant::now() > deadline => {
                            return Err(format!("{left:?} live shards left after 900 s"));
                        }
                        _ => tokio::time::sleep(Duration::from_secs(5)).await,
                    }
                }
            },
        )
        .await;
    let expected = if matches!(why, Drain::Scrub | Drain::ReadErrors | Drain::BadSectors) {
        5
    } else {
        6
    };
    suite.add(
        "the drain itself never lowered redundancy",
        Instant::now(),
        if sampled == 0 {
            Err("no PG histogram was sampled during the drain".into())
        } else if worst >= expected {
            Ok(format!("worst {worst} of 6 over {sampled} samples"))
        } else {
            Err(format!("worst {worst} of 6"))
        },
    );
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// A disk pulled and plugged back: the same disk rejoins on a rescan with its shards.
async fn disk_returns(r: &Run<'_>, suite: &mut Suite) {
    let before = seed_step(r, suite, 10, 512 * 1024).await;
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    let load = r.cx.load(r.sc.name);
    // the pull matters only for a disk that held shards, and the heal only if it did work: a
    // disk with nothing on it was pulled and "healed" with nothing changed (ARCH27 K13
    // disk-returns)
    let held = r.status().await.map(|st| {
        let d = st.disk(&label);
        (
            d.filter(|d| d.counted).map(|d| d.shards),
            st.repair.shards_repaired,
        )
    });
    suite.add(
        &format!("{label} holds shards before the pull"),
        Instant::now(),
        match &held {
            Ok((Some(n), _)) if *n > 0 => Ok(format!("{n} shards")),
            Ok((n, _)) => Err(format!("{label}: {n:?} shards: pulling it breaks nothing")),
            Err(e) => Err(e.clone()),
        },
    );
    suite
        .run_text(
            &format!("{label} is pulled: failed, its groups heal into the other disks"),
            || async {
                let repaired_before = held.clone()?.1;
                sv::disk_fault(&r.node, &label, json!({"removed": true})).await?;
                // the liveness probe reads every disk every 15 s
                let deadline = Instant::now() + Duration::from_secs(60);
                let mut degraded = 0;
                loop {
                    let st = r.status().await?;
                    degraded = degraded.max(st.degraded());
                    if st.disk(&label).is_some_and(|d| d.failed) {
                        break;
                    }
                    if Instant::now() > deadline {
                        return Err(format!("{label} not failed 60 s after the pull"));
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                let healed = sv::wait_pgs(r.dev(), 6, Duration::from_secs(600)).await?;
                let repaired = r
                    .status()
                    .await?
                    .repair
                    .shards_repaired
                    .saturating_sub(repaired_before);
                if repaired == 0 && degraded == 0 {
                    return Err(format!(
                        "no PG was degraded and no shard repaired: the pull changed nothing ({healed})"
                    ));
                }
                Ok(format!("{repaired} shards repaired, {degraded} PGs degraded at most; {healed}"))
            },
        )
        .await;
    let meanwhile = seed_step(r, suite, 10, 512 * 1024).await;
    suite
        .run_text(
            &format!("{label} is plugged back and `azctl disk rescan` takes it back"),
            || async {
                sv::disk_fault(&r.node, &label, json!({})).await?;
                let doc = azctl(&["disk", "rescan", &r.node.name]).await?;
                let back = doc["result"]["returned"]
                    .as_array()
                    .map(|a| a.len())
                    .unwrap_or(0);
                if back != 1 {
                    return Err(format!("the rescan took back {back} disks: {doc}"));
                }
                Ok(super::truncate(&doc["summary"].to_string(), 160))
            },
        )
        .await;
    suite
        .run_text(
            &format!("{label} serves again and every PG is at 6 of 6"),
            || async {
                let st = r.status().await?;
                if st.disk(&label).is_none_or(|d| d.failed) {
                    return Err(format!("{label} is not serving: {:?}", st.disk(&label)));
                }
                sv::wait_pgs(r.dev(), 6, Duration::from_secs(600)).await
            },
        )
        .await;
    suite
        .run_text("what was written before the pull reads back", || {
            r.reads_back(&before)
        })
        .await;
    suite
        .run_text("what was written while it was out reads back", || {
            r.reads_back(&meanwhile)
        })
        .await;
    // the drain advice its failed writes earned goes with them: the disk monitor looks again as
    // soon as the disk serves (TESTROUND29: the advice stood until the next look, 60 s here and
    // 10 minutes on a server, and the writes right after the rescan put nothing on it)
    suite
        .run_text(
            &format!("the disk monitor takes back its drain advice for {label}"),
            || async {
                let deadline = Instant::now() + Duration::from_secs(90);
                loop {
                    let state = r.status().await?.disk(&label).map(|d| d.state.clone());
                    if state.as_deref() == Some("in") {
                        return Ok("in".to_string());
                    }
                    if Instant::now() > deadline {
                        return Err(format!("{label} is {state:?} 90 s after the rescan"));
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            },
        )
        .await;
    // taken back is serving: the disk takes shards of new writes again
    let puts = || async {
        r.status()
            .await?
            .disk(&label)
            .map(|d| d.puts)
            .ok_or_else(|| format!("{label} is not in the store's disks"))
    };
    let puts_before = puts().await;
    let after = seed_step_in(r, suite, "after", 10, 512 * 1024).await;
    let puts_after = puts().await;
    suite.add(
        &format!("{label} takes shards of new writes again"),
        Instant::now(),
        match (puts_before, puts_after) {
            (Ok(a), Ok(b)) if b > a && !after.is_empty() => Ok(format!(
                "{} shards put on it by {} writes",
                b - a,
                after.len()
            )),
            (Ok(a), Ok(b)) => Err(format!(
                "{label}: puts {a} -> {b} over {} writes: taken back, it takes nothing",
                after.len()
            )),
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
    );
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// The shards on a disk that no later tombstone kills, by their headers. A needle marked void holds
/// no shard (`FLAG_VOID`): the node takes a stray copy out that way, with no tombstone
/// (`ShardStore::drop_moved`), and the bytes stay in the volume until a compaction.
fn live_shards(disk_dir: &Path) -> Result<Vec<ShardHeader>, String> {
    let mut live: Vec<ShardHeader> = Vec::new();
    for (_, _, h) in needles(disk_dir)? {
        if h.is_tombstone() {
            live.retain(|l| !(l.chunk == h.chunk && l.pos == h.pos && l.blake3 == h.blake3));
        } else if !h.is_void() {
            live.push(h);
        }
    }
    Ok(live)
}

async fn stale_return(r: &Run<'_>, suite: &mut Suite) {
    // the doomed objects' size is theirs alone: their chunks are found by their length
    const DOOMED: usize = 512 * 1024 + 1;
    let doomed_on = |dir: &Path| -> Result<usize, String> {
        Ok(live_shards(dir)?
            .iter()
            .filter(|h| h.chunk_len as usize == DOOMED)
            .count())
    };
    let doomed = seed_step(r, suite, 10, DOOMED).await;
    // its own keys: under `seed/` it overwrote the doomed ones, and their delete took both
    // (TESTROUND28)
    let kept = seed_step_in(r, suite, "kept", 10, 512 * 1024).await;
    let Some([label]) = r.picked::<1>(suite) else {
        return;
    };
    let dir = r.disk_dir(&label);
    let stale = Path::new(&r.node.dir).join(format!(".stale-{label}"));
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text(&format!("keep a copy of {label} as it is now"), || async {
            // a copy left by an earlier run, if any
            let _ = std::fs::remove_dir_all(&stale);
            copy_tree(&dir, &stale).map(|b| format!("{} copied", azinit::util::human_bytes(b)))
        })
        .await;
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text(
            &format!("{label} dies and its PGs heal elsewhere"),
            || async {
                if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                    return Err("not healthy after 120 s".into());
                }
                sv::disk_fault(&r.node, &label, json!({"removed": true})).await?;
                dh::set_fault(&r.node, json!({"mark_disk_failed": label})).await?;
                sv::wait_pgs(r.dev(), 6, Duration::from_secs(600)).await
            },
        )
        .await;
    suite
        .run_text("delete the first ten objects", || async {
            let t = &r.cx.target;
            for (key, _) in &doomed {
                let resp = send(&t.http, t.client.delete_object((t.now)(), key))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if resp.0 != 204 && resp.0 != 200 {
                    return Err(format!("DELETE {key}: {}", resp.0));
                }
            }
            Ok("deleted".to_string())
        })
        .await;
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text(
            &format!("{label} returns with its old contents"),
            || async {
                std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                std::fs::rename(&stale, &dir).map_err(|e| format!("{}: {e}", stale.display()))?;
                // it holds shards of the deleted objects: what its return must not bring back
                let n = doomed_on(&dir)?;
                if n == 0 {
                    return Err(format!("{label} held no shard of the deleted objects"));
                }
                Ok(format!(
                    "swapped in, {n} shards of the deleted objects on it"
                ))
            },
        )
        .await;
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text("nothing deleted comes back", || async {
            if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                return Err("not healthy after 120 s".into());
            }
            for (key, _) in &doomed {
                let (st, _) = r.get(key).await?;
                if st != 404 {
                    return Err(format!("{key}: {st} after its delete"));
                }
            }
            Ok("all 404".to_string())
        })
        .await;
    suite
        .run_text("the kept objects read back", || r.reads_back(&kept))
        .await;
    // the disk's failure reached Turso: judged before the clock moves 15 days on, where the
    // node's compaction folds every event of the run into its hourly and daily rows (TESTROUND29:
    // the check after it found no disk_failed row)
    events(r, suite).await;
    suite
        .run_text(
            "stale_disk_strays_dropped: the returning disk's shards of the deleted objects go",
            || async {
                sv::wait_pgs(r.dev(), 6, Duration::from_secs(600)).await?;
                // an empty repair queue passed at once; the shards themselves are counted
                // (TESTREVIEW27 stale_disk_strays_dropped). The deleted objects' chunks are garbage
                // once their retention passed: the clock moves past it, retention and GC run
                dh::set_fault(&r.node, json!({"clock_offset": 15 * 86_400})).await?;
                r.admin("/admin/retention", json!({})).await?;
                let deadline = Instant::now() + Duration::from_secs(600);
                loop {
                    let left = doomed_on(&dir)?;
                    if left == 0 {
                        dh::set_fault(&r.node, json!({"clock_offset": 0})).await?;
                        return Ok("none of the deleted objects' shards is left on it".to_string());
                    }
                    if Instant::now() > deadline {
                        dh::set_fault(&r.node, json!({"clock_offset": 0})).await?;
                        return Err(format!(
                            "{left} shards of the deleted objects still on {label}"
                        ));
                    }
                    let _ = r.repair_now().await;
                    let _ = r.admin("/admin/gc-now", json!({})).await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            },
        )
        .await;
    suite
        .run_text("the node's clock back to now", || async {
            dh::set_fault(&r.node, json!({"clock_offset": 0}))
                .await
                .map(|()| "offset 0".to_string())
        })
        .await;
}

async fn offsite_target(r: &Run<'_>, suite: &mut Suite) {
    let fault = match r.sc.name {
        "offsite-lag" => json!({"latency_ms": 3000}),
        "offsite-target-down" => json!({"status": 503}),
        _ => json!({"status": 507}),
    };
    let load = r.cx.load(r.sc.name);
    // the node pages at a lag of 30 s instead of an hour, so the alert shows within the run
    suite
        .run_text("the off-site lag alert at 30 s", || async {
            r.dev()
                .ctl()
                .node_config_set(azinit::s3d::offsite::LAG_ALERT_KEY, "30")
                .await
                .map(|_| "set".to_string())
                .map_err(|e| e.to_string())
        })
        .await;
    suite
        .run_text(&format!("the WebDAV target: {fault}"), || {
            dav_fault(fault.clone())
        })
        .await;
    suite
        .run_text("the copy falls behind", || {
            wait_lag(r, |lag| lag > 20, Duration::from_secs(300))
        })
        .await;
    if r.sc.name == "offsite-target-full" {
        // a full target is named so, not left to look like a network fault
        suite
            .run_text("the copier's error names the target full", || async {
                let err = r
                    .status()
                    .await?
                    .offsite
                    .ok_or("the node reports no off-site copier")?
                    .last_error
                    .ok_or("the copier reports no error")?;
                if err.contains("full") {
                    Ok(err)
                } else {
                    Err(format!("its last error: {err:?}"))
                }
            })
            .await;
    }
    worst_moment(r, suite).await;
    suite
        .run_text("the target is healthy again", || dav_fault(json!({})))
        .await;
    suite
        .run_text("the copier catches up", || {
            wait_lag(r, |lag| (0..10).contains(&lag), Duration::from_secs(600))
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
    // a lag near 0 says nothing of the versions set aside unread: the load stopped, every version
    // is in the copy, and an audit that reads each back finds no gap (TESTREVIEW27
    // offsite_catchup_every_version)
    suite
        .run_text(
            "offsite_catchup_every_version: every version copied, none set aside",
            || wait_copied(r, Duration::from_secs(600)),
        )
        .await;
    audit_finds_no_gap(r, suite).await;
}

/// An audit every 30 s reading every version back (`on`), or the audit's defaults again.
async fn audit_often(r: &Run<'_>, on: bool) -> Result<String, String> {
    use azinit::s3d::offsite::audit::{AUDIT_KEY, SAMPLE_KEY};
    // a value that is not a positive number keeps the node's default
    let (every, sample) = if on { ("30", "1") } else { ("0", "0") };
    let ctl = r.dev().ctl();
    ctl.node_config_set(AUDIT_KEY, every)
        .await
        .map_err(|e| e.to_string())?;
    ctl.node_config_set(SAMPLE_KEY, sample)
        .await
        .map_err(|e| e.to_string())?;
    Ok(if on {
        "every 30 s, every version".into()
    } else {
        "the defaults".into()
    })
}

/// A full audit pass that started after this call checks versions, reads them back and finds
/// no gap; the audit's defaults afterwards.
async fn audit_finds_no_gap(r: &Run<'_>, suite: &mut Suite) {
    suite
        .run_text("an audit every 30 s that reads every version back", || {
            audit_often(r, true)
        })
        .await;
    let after = azinit::util::now();
    suite
        .run_text("an audit pass reads the copy back and finds no gap", || {
            wait_audit(
                r,
                after,
                |l| l.started_at.get() >= after && l.checked > 0 && l.read_back > 0 && l.found == 0,
                Duration::from_secs(300),
            )
        })
        .await;
    suite
        .run_text("the audit back to its defaults", || audit_often(r, false))
        .await;
}

async fn offsite_restore(r: &Run<'_>, suite: &mut Suite) {
    let t = &r.cx.target;
    let objs = seed_step(r, suite, 30, 3 * 1024 * 1024 + 3).await;
    suite
        .run_text("the copy has them all", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    // five of them deleted before the loss: a restore that brings a deleted object back fails
    // (TESTREVIEW27 offsite_restore_keeps_deletes)
    let (gone, kept) = objs.split_at(objs.len().min(5));
    suite
        .run_text(
            "offsite_restore_keeps_deletes: 5 of them deleted, and the deletes copied",
            || async {
                if gone.len() < 5 {
                    return Err(format!("{} objects to delete", gone.len()));
                }
                for (key, _) in gone {
                    let del = send(&t.http, t.client.delete_object((t.now)(), key))
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                    if del.0 != 204 && del.0 != 200 {
                        return Err(format!("DELETE {key}: {}", del.0));
                    }
                }
                wait_copied(r, Duration::from_secs(300)).await?;
                snapshot_copied(r, Duration::from_secs(300)).await
            },
        )
        .await;
    lose_and_restore(r, suite).await;
    suite
        .run_text("every object committed before the lag reads back", || {
            r.reads_back(kept)
        })
        .await;
    suite
        .run_text("the 5 deleted objects stay deleted", || async {
            let mut back = Vec::new();
            for (key, _) in gone {
                let got = r.get(key).await?;
                if got.0 != 404 {
                    back.push(format!("{key}: {}", got.0));
                }
            }
            match (gone.len(), back.is_empty()) {
                (0, _) => Err("no object was deleted".to_string()),
                (n, true) => Ok(format!("{n} answer 404")),
                (_, false) => Err(format!("back after the restore: {}", back.join(", "))),
            }
        })
        .await;
    events(r, suite).await;
}

/// Unit 8's drill: a rebuild from the copy forms a new metadata group whose versions restart, so
/// the writes after it carry versions below the lost group's cursor. They must still reach the
/// copy (the group copies into its own directory), and a second rebuild must read every object
/// back with its newest bytes: the new group's versions win over the lost group's higher ones.
async fn offsite_replace(r: &Run<'_>, suite: &mut Suite) {
    let first = seed_step(r, suite, 20, 1024 * 1024 + 7).await;
    suite
        .run_text("the copy has the first writes", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    lose_and_restore(r, suite).await;
    // after the rebuild: the same keys again (new bytes, low versions) and new keys
    let again = seed_step(r, suite, 20, 1024 * 1024 + 11).await;
    let more = {
        let started = Instant::now();
        let prefix = format!("chaos-store/{}/after/", r.sc.name);
        match r.seed(&prefix, 10, 64 * 1024 + 5).await {
            Ok(objs) => {
                suite.add(
                    "write 10 new keys after the rebuild",
                    started,
                    Ok(format!("{} written", objs.len())),
                );
                objs
            }
            Err(e) => {
                suite.add("write 10 new keys after the rebuild", started, Err(e));
                Vec::new()
            }
        }
    };
    suite
        .run_text("the copy has the writes after the rebuild", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    lose_and_restore(r, suite).await;
    // the overwritten keys come back with the newer bytes, never the first ones
    let newest: Vec<(String, [u8; 32])> = again.iter().chain(more.iter()).cloned().collect();
    suite
        .run_text("every object reads back with its newest bytes", || {
            r.reads_back(&newest)
        })
        .await;
    let replaced: Vec<&String> = first
        .iter()
        .filter(|(k, _)| again.iter().any(|(a, _)| a == k))
        .map(|(k, _)| k)
        .collect();
    suite
        .run_text(
            "old_bytes_never_served: no overwritten key came back with its older bytes",
            || async {
                if replaced.len() != first.len() {
                    return Err(format!(
                        "{} of {} first keys were written again",
                        replaced.len(),
                        first.len()
                    ));
                }
                // each key read back: the first write's bytes never come back (the lists alone
                // were compared before; TESTREVIEW27 old_bytes_never_served)
                let mut older = Vec::new();
                for (key, first_hash) in first.iter().filter(|(k, _)| replaced.contains(&k)) {
                    let (st, body) = r.get(key).await?;
                    if st != 200 {
                        return Err(format!("{key}: {st}"));
                    }
                    if blake3::hash(&body).as_bytes() == first_hash {
                        older.push(key.clone());
                    }
                }
                if older.is_empty() {
                    Ok(format!("{} keys serve their newer bytes", replaced.len()))
                } else {
                    Err(format!("served with their older bytes: {older:?}"))
                }
            },
        )
        .await;
    events(r, suite).await;
}

/// The server is lost and rebuilt: stopped, its disks and metadata wiped (the burn-in markers
/// stay, as a replacement server's install leaves them), started empty, and restored from the
/// copy.
async fn lose_and_restore(r: &Run<'_>, suite: &mut Suite) {
    let Some(st) = r.status_or(suite, "the metadata directories to wipe").await else {
        return;
    };
    let meta = st.meta;
    if meta.primary.is_empty() {
        // a wipe that leaves the metadata restores nothing from the copy
        suite.add(
            "the metadata directories to wipe",
            Instant::now(),
            Err("the node names no metadata directory".into()),
        );
        return;
    }
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text("the server is lost: disks and metadata wiped", || async {
            // the replacement server's disks come burned in, as its install leaves them: their
            // burn-in markers and identities stay, everything the stores wrote goes
            let keep = [
                azlin_proto::disklife::burnin::MARKER_FILE,
                azinit::s3d::health::FAKE_FILE,
            ];
            for label in &r.disks {
                let d = r.disk_dir(label);
                let entries = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
                for e in entries.flatten() {
                    let p = e.path();
                    if keep.iter().any(|k| e.file_name() == *k) {
                        continue;
                    }
                    let gone = if p.is_dir() {
                        std::fs::remove_dir_all(&p)
                    } else {
                        std::fs::remove_file(&p)
                    };
                    gone.map_err(|e| format!("{}: {e}", p.display()))?;
                }
            }
            for m in std::iter::once(&meta.primary)
                .chain(meta.mirror.as_ref())
                .filter(|m| !m.is_empty())
            {
                let p = Path::new(m);
                if p.exists() {
                    std::fs::remove_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
                }
            }
            Ok(format!("{} disks wiped", r.disks.len()))
        })
        .await;
    suite
        .run_text(&format!("start {} empty", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text(
            "the off-site restore rebuilds the server from the copy",
            || async {
                if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(180)).await {
                    return Err("not healthy after 180 s".into());
                }
                r.admin("/admin/offsite/restore", json!({})).await?;
                let deadline = Instant::now() + Duration::from_secs(900);
                loop {
                    let restore = restore_state(r).await?;
                    if let RestoreState::Failed { error } = &restore {
                        return Err(format!("the restore failed: {error}"));
                    }
                    if let Some(report) = restore.report() {
                        // as `offsite restore --wait` does: the devices take the older index
                        // as this restore, not as a rollback (V3)
                        let buckets = crate::ctl::offsite::restored_buckets(report);
                        let announced = crate::ctl::offsite::announce(
                            &r.dev().ctl(),
                            &buckets,
                            azlin_proto::announce::KIND_OFFSITE,
                            azinit::util::now(),
                        )
                        .await
                        .map_err(|e| format!("the restore's announcement: {e:#}"))?;
                        return Ok(super::truncate(
                            &format!("{report:?}; announced {announced}"),
                            300,
                        ));
                    }
                    if Instant::now() > deadline {
                        return Err(format!("the restore is not done after 900 s: {restore:?}"));
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            },
        )
        .await;
}

/// Damages the WebDAV stand-in's files: `{"suffix": ".obj", "nth": 1, "mode": "delete"}`,
/// `{"path": ..., "mode": "flip"}`, `"mode": "find"` to name one only. Returns the paths it hit.
async fn dav_damage(v: Value) -> Result<Vec<String>, String> {
    let r = crate::ctl::http::shared()
        .post(format!("http://{}/_damage", dav_admin()))
        .timeout(Duration::from_secs(5))
        .json(&v)
        .send()
        .await
        .map_err(|e| format!("the WebDAV stand-in at {}: {e}", dav_admin()))?;
    if !r.status().is_success() {
        return Err(format!("the WebDAV stand-in: {}", r.status()));
    }
    let doc: Value = r.json().await.map_err(|e| e.to_string())?;
    let hit: Vec<String> = doc["damaged"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect();
    if hit.is_empty() {
        return Err(format!("{v} touched no file"));
    }
    Ok(hit)
}

/// The node's `/admin/offsite`; an error when it does not answer or its answer does not read.
async fn offsite_status(r: &Run<'_>) -> Result<OffsiteStatus, String> {
    dh::admin_doc(&r.node, "/admin/offsite").await
}

/// The restore's state as the node reports it.
async fn restore_state(r: &Run<'_>) -> Result<RestoreState, String> {
    offsite_status(r).await.map(|o| o.restore)
}

/// The last finished audit pass, as `/admin/offsite` has it; None before the first.
async fn last_audit(r: &Run<'_>) -> Result<Option<AuditPass>, String> {
    Ok(offsite_status(r).await?.audit.and_then(|a| a.last))
}

/// Waits for an audit pass that ended after `after` and satisfies `ok`.
async fn wait_audit(
    r: &Run<'_>,
    after: i64,
    ok: impl Fn(&AuditPass) -> bool,
    timeout: Duration,
) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    let mut seen = String::from("none");
    loop {
        match last_audit(r).await {
            Ok(Some(l)) if l.done_at.get() > after => {
                if ok(&l) {
                    return Ok(super::truncate(&format!("{l:?}"), 300));
                }
                seen = format!("{l:?}");
            }
            Ok(_) => {}
            Err(e) => seen = e,
        }
        if Instant::now() > deadline {
            return Err(format!(
                "no fitting audit within {} s; the last: {}",
                timeout.as_secs(),
                super::truncate(&seen, 300)
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// srv-offsite-copy-audit's server half: a provider that loses and rots copied files is found
/// out by the copier's audit, which writes the gaps again, so a restore afterwards misses
/// nothing. Before the audit the gap showed only in a restore's failed list.
async fn offsite_audit(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 12, 256 * 1024 + 3).await;
    suite
        .run_text("the copy has them all", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    suite
        .run_text("an audit every 30 s that reads every version back", || {
            audit_often(r, true)
        })
        .await;
    let before = azinit::util::now();
    // the damaged files' paths in the copy, to find them in the audit's gaps
    let damaged = std::sync::Mutex::new(Vec::<String>::new());
    suite
        .run_text(
            "the provider loses an object and a sidecar and rots an object",
            || async {
                let lost =
                    dav_damage(json!({"suffix": ".obj", "nth": 1, "mode": "delete"})).await?;
                let rotted =
                    dav_damage(json!({"suffix": ".obj", "nth": 3, "mode": "flip"})).await?;
                let beside =
                    dav_damage(json!({"suffix": ".obj", "nth": 6, "mode": "find"})).await?;
                let side = beside
                    .first()
                    .and_then(|p| p.strip_suffix(".obj"))
                    .map(|stem| format!("{stem}.json"))
                    .ok_or("no object file to take the sidecar of")?;
                dav_damage(json!({"path": side, "mode": "delete"})).await?;
                let mut all = damaged.lock().unwrap_or_else(|p| p.into_inner());
                all.extend(lost.iter().chain(&rotted).chain(&beside).cloned());
                Ok(format!(
                    "lost {lost:?}, rotted {rotted:?}, the sidecar of {beside:?} gone"
                ))
            },
        )
        .await;
    let hit = damaged.lock().unwrap_or_else(|p| p.into_inner()).clone();
    suite
        .run_text(
            "an audit finds each damaged file and writes it again",
            || {
                wait_audit(
                    r,
                    before,
                    |l| {
                        // the copy's request paths carry the group's directory, the gaps do not
                        !hit.is_empty()
                            && hit.iter().all(|p| {
                                l.gaps
                                    .iter()
                                    .any(|g| p.ends_with(g.path.as_str()) && g.rewritten)
                            })
                    },
                    Duration::from_secs(300),
                )
            },
        )
        .await;
    let again = azinit::util::now();
    suite
        .run_text("the next audit has nothing to write again", || {
            wait_audit(r, again, |l| l.rewritten == 0, Duration::from_secs(300))
        })
        .await;
    lose_and_restore(r, suite).await;
    suite
        .run_text("the restore's failed list is empty", || async {
            // a restore that did not end, or ended failed, has no list to be empty (K5-12)
            match restore_state(r).await? {
                RestoreState::Done(report) if report.failed.is_empty() => Ok(format!(
                    "{} objects put back, {} kept",
                    report.done, report.kept
                )),
                RestoreState::Done(report) => Err(format!(
                    "{} failed: {}",
                    report.failed.len(),
                    super::truncate(&report.failed.join("; "), 300)
                )),
                other => Err(format!("the restore did not run to its end: {other:?}")),
            }
        })
        .await;
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    suite
        .run_text("the audit back to its defaults", || audit_often(r, false))
        .await;
    events(r, suite).await;
}

async fn offsite_chunk(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 10, 4 * 1024 * 1024).await;
    suite
        .run_text("the copy has them all", || {
            wait_copied(r, Duration::from_secs(300))
        })
        .await;
    // repair waits (the pause outlives the restart), so the read below sees the chunk lost
    suite
        .run_text("pause repair", || r.pause_repair(true))
        .await;
    suite
        .run_text(&format!("stop {}", r.node.name), || r.stop())
        .await;
    suite
        .run_text("one chunk loses 3 of its 6 shards", || async {
            // the chunk with the most shards on this node's disks, three of them zeroed
            let mut by_chunk: std::collections::BTreeMap<[u8; 16], Vec<(PathBuf, u64, u64)>> =
                std::collections::BTreeMap::new();
            for label in &r.disks {
                for (path, at, h) in needles(&r.disk_dir(label))? {
                    if !h.is_tombstone() {
                        by_chunk.entry(h.chunk).or_default().push((
                            path,
                            at,
                            shard_needle_size(h.len),
                        ));
                    }
                }
            }
            let (chunk, shards) = by_chunk
                .into_iter()
                .find(|(_, s)| s.len() >= 3)
                .ok_or("no chunk with 3 shards here")?;
            for (path, at, size) in shards.iter().take(3) {
                let size = usize::try_from(*size).map_err(|e| e.to_string())?;
                rewrite(path, *at, size, |b| b.fill(0))?;
            }
            Ok(format!("chunk {} at 3 of 6", hex(&chunk)))
        })
        .await;
    suite
        .run_text(&format!("start {}", r.node.name), || async {
            r.start().await
        })
        .await;
    suite
        .run_text("its object fails closed, the others are served", || async {
            if !super::invariants::wait_healthy(r.dev(), Duration::from_secs(120)).await {
                return Err("not healthy after 120 s".into());
            }
            r.routed(Duration::from_secs(30)).await?;
            let mut failed = Vec::new();
            for (key, hash) in &objs {
                // a transport error is a read that failed, not the end of the check: the
                // node may drop the connection of a GET it cannot finish
                match r.get(key).await {
                    Ok((200, body)) if blake3::hash(&body).as_bytes() == hash => {}
                    Ok((200, _)) => return Err(format!("{key}: WRONG BYTES")),
                    Ok((st, _)) => failed.push(format!("{key}: {st}")),
                    Err(e) => failed.push(e),
                }
            }
            if failed.len() == 1 {
                Ok(format!("one object fails closed ({})", failed.join("")))
            } else {
                Err(format!("{} objects failed: {failed:?}", failed.len()))
            }
        })
        .await;
    worst_moment(r, suite).await;
    suite
        .run_text("resume repair", || r.pause_repair(false))
        .await;
    suite
        .run_text(
            "the PG engine restores the chunk from a 4 MiB range of the copy",
            || no_lost_groups(r, Duration::from_secs(300)),
        )
        .await;
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    events(r, suite).await;
}

/// A fresh bucket with a quota of `quota` stored bytes, and a client for it.
async fn quota_bucket(r: &Run<'_>, quota: i64) -> Result<azlin_proto::s3req::S3Client, String> {
    let dev = r.dev();
    let ctl = dev.ctl();
    let bucket = format!("d-q{}-{}", r.sc.name.len(), azinit::util::now() % 100_000);
    let b = ctl
        .block_by_name(&dev.block)
        .await
        .map_err(|e| e.to_string())?;
    let quota = azlin_proto::units::ByteSize::from_i64(quota).ok_or("a negative quota")?;
    ctl.bucket_create(&bucket, &b, quota, false, azlin_proto::units::Days::new(14))
        .await
        .map_err(|e| e.to_string())?;
    // the nodes learn of the bucket on their next poll
    tokio::time::sleep(Duration::from_secs(3)).await;
    let creds = dev::dev_creds_for(&dev.dev, &bucket, "d_quota").map_err(|e| e.to_string())?;
    Ok(azlin_proto::s3req::S3Client::new(
        &dev.dev.endpoint,
        &bucket,
        &creds,
    ))
}

async fn put_on(
    r: &Run<'_>,
    c: &azlin_proto::s3req::S3Client,
    key: &str,
    size: usize,
) -> Result<(u16, Option<String>), String> {
    let t = &r.cx.target;
    let resp = send(
        &t.http,
        c.put_object(
            (t.now)(),
            key,
            pattern(key, ByteSize::of_len(size)),
            "",
            vec![],
        ),
    )
    .await
    .map_err(|e| format!("PUT {key}: {e:#}"))?;
    Ok((
        resp.0,
        super::header(&resp.1, "x-azlin-error").map(String::from),
    ))
}

async fn quota_boundary(r: &Run<'_>, suite: &mut Suite) {
    const QUOTA: i64 = 1024 * 1024;
    let c = match quota_bucket(r, QUOTA).await {
        Ok(c) => c,
        Err(e) => {
            suite.add("a bucket with a 1 MiB quota", Instant::now(), Err(e));
            return;
        }
    };
    suite
        .run_text(
            "600 KiB, then exactly the rest of the quota: both fit",
            || async {
                let a = put_on(r, &c, "a.bin", 600 * 1024).await?;
                let rest = QUOTA as usize - 600 * 1024;
                let b = put_on(r, &c, "b.bin", rest).await?;
                if a.0 == 200 && b.0 == 200 {
                    Ok(format!("600 KiB + {rest} B = the quota"))
                } else {
                    Err(format!("{a:?} {b:?}"))
                }
            },
        )
        .await;
    suite
        .run_text("one byte more is quota_exceeded", || async {
            match put_on(r, &c, "c.bin", 1).await? {
                (st, Some(code)) if st >= 400 && code == "quota_exceeded" => {
                    Ok(format!("{st} {code}"))
                }
                other => Err(format!("{other:?}")),
            }
        })
        .await;
    suite
        .run_text(
            "after a delete, two writes that together pass the quota: one fits",
            || async {
                let t = &r.cx.target;
                let del = send(&t.http, c.delete_object((t.now)(), "b.bin"))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if del.0 != 204 && del.0 != 200 {
                    return Err(format!("DELETE {}", del.0));
                }
                // 434 KiB are free: two writes of 300 KiB at once, the reservation lets one in
                let (x, y) = tokio::join!(
                    put_on(r, &c, "x.bin", 300 * 1024),
                    put_on(r, &c, "y.bin", 300 * 1024)
                );
                let ok = [x?.0, y?.0].iter().filter(|s| **s == 200).count();
                if ok == 1 {
                    Ok("exactly one fits".to_string())
                } else {
                    Err(format!("{ok} of 2 fit 434 KiB"))
                }
            },
        )
        .await;
    // on a bucket of their own: this one's trash (b.bin) and what the steps below add would pass
    // 1x the quota, and the trash past it counts (OD28), which their sums leave out
    // (TESTROUND28: the part was refused for 124 KiB of trash over the quota)
    match quota_bucket(r, QUOTA).await {
        Ok(c) => quota_overwrite_and_multipart(r, suite, &c, QUOTA).await,
        Err(e) => suite.add("a second bucket with a 1 MiB quota", Instant::now(), Err(e)),
    }
    events(r, suite).await;
}

/// TESTREVIEW27 (chaos_v1.rs:5273): at a full bucket, a key written again at its own size still
/// fits (the session holds only what it adds over the version it replaces), and a multipart
/// upload's part holds its bytes against the quota until the upload ends: a PUT that would pass
/// the quota while the part is open is refused, and fits once the upload is aborted. The bucket
/// is a fresh one: its trash stays under 1x the quota throughout (OD28 counts what passes it).
async fn quota_overwrite_and_multipart(
    r: &Run<'_>,
    suite: &mut Suite,
    c: &azlin_proto::s3req::S3Client,
    quota: i64,
) {
    let t = &r.cx.target;
    let fill = quota as usize - 900 * 1024;
    suite
        .run_text(
            "quota_overwrite_and_multipart: at a full bucket a re-PUT of a key at its size is 200",
            || async {
                for (key, size) in [("a.bin", 600 * 1024), ("x.bin", 300 * 1024)] {
                    let put = put_on(r, c, key, size).await?;
                    if put.0 != 200 {
                        return Err(format!("{key} of {size} B: {put:?}"));
                    }
                }
                let full = put_on(r, c, "fill.bin", fill).await?;
                if full.0 != 200 {
                    return Err(format!("filling the last {fill} B: {full:?}"));
                }
                match put_on(r, c, "one-more.bin", 1).await? {
                    (st, Some(code)) if st >= 400 && code == "quota_exceeded" => {}
                    other => return Err(format!("the bucket is not full: {other:?}")),
                }
                match put_on(r, c, "a.bin", 600 * 1024).await? {
                    (200, _) => Ok("a.bin written again at 600 KiB in a full bucket".to_string()),
                    other => Err(format!(
                        "a same-size overwrite at the full quota: {other:?}"
                    )),
                }
            },
        )
        .await;
    suite
        .run_text(
            "quota_overwrite_and_multipart: an open upload's part keeps a PUT out until the upload is aborted",
            || async {
                let del = send(&t.http, c.delete_object((t.now)(), "fill.bin"))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if del.0 != 204 && del.0 != 200 {
                    return Err(format!("DELETE fill.bin: {}", del.0));
                }
                // `fill` bytes are free: the part takes most of them
                let part_size = fill - 24 * 1024;
                let created = send(&t.http, c.create_multipart((t.now)(), "mp.bin", ""))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                let id = azlin_proto::s3req::xml_text(&String::from_utf8_lossy(&created.2), "UploadId")
                    .ok_or("no UploadId")?
                    .to_string();
                let part = send(
                    &t.http,
                    c.upload_part((t.now)(), "mp.bin", &id, 1, pattern("mp.bin", ByteSize::of_len(part_size))),
                )
                .await
                .map_err(|e| format!("{e:#}"))?;
                if part.0 != 200 {
                    return Err(format!("part 1 of {part_size} B: {}", part.0));
                }
                match put_on(r, c, "z.bin", part_size).await? {
                    (st, Some(code)) if st >= 400 && code == "quota_exceeded" => {}
                    other => {
                        return Err(format!(
                            "a PUT that passes the quota while the part holds its bytes: {other:?}"
                        ))
                    }
                }
                let aborted = send(&t.http, c.abort_multipart((t.now)(), "mp.bin", &id))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if aborted.0 != 204 && aborted.0 != 200 {
                    return Err(format!("abort: {}", aborted.0));
                }
                match put_on(r, c, "z.bin", part_size).await? {
                    (200, _) => Ok(format!(
                        "the part's {part_size} B held the quota until the abort freed them"
                    )),
                    other => Err(format!("after the abort the part's bytes are still held: {other:?}")),
                }
            },
        )
        .await;
    // TESTREVIEW27 (report 5): a completion that would take the bucket past its quota (lowered
    // while the upload was open) is refused and makes no object; the upload's parts hold their
    // bytes until it is aborted, and then a write of just under them fits
    let held = quota as usize - 24 * 1024;
    suite
        .run_text(
            "quota_overwrite_and_multipart: a completion past the quota is refused and the abort frees its parts",
            || async {
                let part_size = 20 * 1024;
                let created = send(&t.http, c.create_multipart((t.now)(), "mp2.bin", ""))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                let id = azlin_proto::s3req::xml_text(&String::from_utf8_lossy(&created.2), "UploadId")
                    .ok_or("no UploadId")?
                    .to_string();
                let part = send(
                    &t.http,
                    c.upload_part((t.now)(), "mp2.bin", &id, 1, pattern("mp2.bin", ByteSize::of_len(part_size))),
                )
                .await
                .map_err(|e| format!("{e:#}"))?;
                if part.0 != 200 {
                    return Err(format!("part 1 of {part_size} B: {}", part.0));
                }
                let etag = super::header(&part.1, "etag").unwrap_or("").to_string();
                // the bucket holds `held` and the part: the quota drops to one byte under that
                let lowered = held + part_size - 1;
                r.dev()
                    .ctl()
                    .bucket_set(
                        &c.bucket,
                        None,
                        None,
                        Some(azlin_proto::units::ByteSize::of_len(lowered)),
                        None,
                    )
                    .await
                    .map_err(|e| format!("lowering the quota: {e:#}"))?;
                // the nodes learn of it on their next poll
                tokio::time::sleep(Duration::from_secs(3)).await;
                let done = send(
                    &t.http,
                    c.complete_multipart((t.now)(), "mp2.bin", &id, &[(1, etag)], vec![]),
                )
                .await
                .map_err(|e| format!("{e:#}"))?;
                let code = super::header(&done.1, "x-azlin-error").unwrap_or("");
                if done.0 < 400 || code != "quota_exceeded" {
                    return Err(format!("a completion past the quota: {} {code}", done.0));
                }
                let got = send(&t.http, c.get_object((t.now)(), "mp2.bin", None, vec![]))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if got.0 != 404 {
                    return Err(format!("the refused completion made an object: GET {}", got.0));
                }
                // the open upload's part still holds its bytes
                match put_on(r, c, "w.bin", part_size - 1).await? {
                    (st, Some(code)) if st >= 400 && code == "quota_exceeded" => {}
                    other => return Err(format!("the part's bytes were let go before the abort: {other:?}")),
                }
                let aborted = send(&t.http, c.abort_multipart((t.now)(), "mp2.bin", &id))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if aborted.0 != 204 && aborted.0 != 200 {
                    return Err(format!("abort: {}", aborted.0));
                }
                match put_on(r, c, "w.bin", part_size - 1).await? {
                    (200, _) => Ok(format!(
                        "refused at {lowered} B; the abort freed the part's {part_size} B"
                    )),
                    other => Err(format!("after the abort the part's bytes are still held: {other:?}")),
                }
            },
        )
        .await;
}

async fn expired_sessions(r: &Run<'_>, suite: &mut Suite) {
    const QUOTA: i64 = 2 * 1024 * 1024;
    let c = match quota_bucket(r, QUOTA).await {
        Ok(c) => c,
        Err(e) => {
            suite.add("a bucket with a 2 MiB quota", Instant::now(), Err(e));
            return;
        }
    };
    let t = &r.cx.target;
    suite
        .run_text("three uploads reserve 1.5 MiB and never commit", || async {
            for i in 0..3 {
                let key = format!("open-{i}");
                let resp = send(&t.http, c.create_multipart((t.now)(), &key, ""))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                let id =
                    azlin_proto::s3req::xml_text(&String::from_utf8_lossy(&resp.2), "UploadId")
                        .ok_or("no UploadId")?
                        .to_string();
                let part = send(
                    &t.http,
                    c.upload_part(
                        (t.now)(),
                        &key,
                        &id,
                        1,
                        pattern(&key, ByteSize::of_len(512 * 1024)),
                    ),
                )
                .await
                .map_err(|e| format!("{e:#}"))?;
                if part.0 != 200 {
                    return Err(format!("part: {}", part.0));
                }
            }
            Ok("1.5 MiB reserved".to_string())
        })
        .await;
    suite
        .run_text("a 1 MiB write does not fit next to them", || async {
            match put_on(r, &c, "big.bin", 1024 * 1024).await? {
                (st, Some(code)) if code == "quota_exceeded" => Ok(format!("{st}")),
                other => Err(format!("{other:?}")),
            }
        })
        .await;
    suite
        .run_text("the sessions expire (8 days later) and GC runs", || async {
            r.clock_ahead(8 * 86_400).await?;
            r.admin("/admin/gc-now", json!({})).await
        })
        .await;
    suite
        .run_text("their reserved bytes are free again", || async {
            let later = Ahead::new(r, &c.bucket, "d_quota", 8 * 86_400)?;
            match later
                .put(
                    r,
                    "big.bin",
                    pattern("big.bin", ByteSize::of_len(1024 * 1024)),
                )
                .await?
            {
                (200, _) => Ok("1 MiB fits".to_string()),
                other => Err(format!("{other:?}")),
            }
        })
        .await;
    // the scenarios after this one run at the node's own time (ARCH27 K13: an 8-day offset left
    // standing expired their sessions and certificates)
    suite
        .run_text("the clock back to now", || async {
            dh::set_fault(&r.node, json!({"clock_offset": 0}))
                .await
                .map(|_| "offset 0".to_string())
        })
        .await;
    events(r, suite).await;
}

/// The BLAKE3 of each chunk of the seeded object `key` of `size` bytes (the needles'
/// `chunk_blake3`).
fn chunk_hashes(key: &str, size: usize) -> Vec<[u8; 32]> {
    pattern(key, ByteSize::of_len(size))
        .chunks(azlin_proto::raft::CHUNK_SIZE.to_usize())
        .map(|c| *blake3::hash(c).as_bytes())
        .collect()
}

/// The live shards of the chunks in `chunks` (by BLAKE3) on every data disk of the node, read
/// from the needles themselves.
fn shards_of_chunks(r: &Run<'_>, chunks: &[[u8; 32]]) -> Result<usize, String> {
    let mut n = 0;
    for label in &r.disks {
        n += live_shards(&r.disk_dir(label))?
            .iter()
            .filter(|h| chunks.contains(&h.chunk_blake3))
            .count();
    }
    Ok(n)
}

/// The shards an object of `size` bytes leaves on the disks: six for each started chunk.
fn shards_of_object(size: usize) -> u64 {
    (size.div_ceil(azlin_proto::raft::CHUNK_SIZE.to_usize()) * azlin_proto::placement::SHARDS)
        as u64
}

async fn gc_grace(r: &Run<'_>, suite: &mut Suite) {
    const SIZE: usize = 6 * 1024 * 1024;
    let t = &r.cx.target;
    let objs = seed_step(r, suite, 2, SIZE).await;
    let (Some((x, x_hash)), Some((z, _))) = (objs.first().cloned(), objs.get(1).cloned()) else {
        suite.add(
            "x and z to copy and delete",
            Instant::now(),
            Err(format!("{} of 2 objects seeded", objs.len())),
        );
        return;
    };
    // x's and z's own shards, found on the disks by their chunks' BLAKE3: whatever else the node
    // writes or drops meanwhile does not count (TESTROUND29: the disks' total went 24 -> 18 after
    // the GC dropped z's 12 shards, so something else had written 6 meanwhile)
    let (x_chunks, z_chunks) = (chunk_hashes(&x, SIZE), chunk_hashes(&z, SIZE));
    let whole = shards_of_object(SIZE) as usize;
    let copy = format!("{x}.copy");
    suite
        .run_text(
            "copy x (its chunks are shared), then delete x and z",
            || async {
                let cp = send(&t.http, t.client.copy_object((t.now)(), &x, &copy))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if cp.0 != 200 {
                    return Err(format!("COPY {}", cp.0));
                }
                for key in [&x, &z] {
                    let del = send(&t.http, t.client.delete_object((t.now)(), key))
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                    if del.0 != 204 && del.0 != 200 {
                        return Err(format!("DELETE {key}: {}", del.0));
                    }
                }
                Ok("copied and deleted".to_string())
            },
        )
        .await;
    let held = |what: &str| -> Result<(usize, usize), String> {
        let n = (
            shards_of_chunks(r, &x_chunks)?,
            shards_of_chunks(r, &z_chunks)?,
        );
        if n.0 < whole {
            return Err(format!(
                "{what}: x's chunks have {} of their {whole} shards (a live shard was deleted)",
                n.0
            ));
        }
        Ok(n)
    };
    match held("after the deletes") {
        Ok((_, z_n)) if z_n >= whole => {}
        other => {
            suite.add(
                "x's and z's shards on the disks after the deletes",
                Instant::now(),
                Err(format!("{other:?}, {whole} each wanted")),
            );
            return;
        }
    }
    // inside the window (7 days, the window is 14): retention and GC free nothing, and the copy
    // reads whole (TESTREVIEW27 gc_grace_keeps_within_window)
    suite
        .run_text(
            "gc_grace_keeps_within_window: 7 days later retention and GC free nothing",
            || async {
                dh::set_fault(&r.node, json!({"clock_offset": 7 * 86_400})).await?;
                r.admin("/admin/retention", json!({})).await?;
                r.admin("/admin/gc-now", json!({})).await?;
                // a GC pass that frees shards does so within seconds: watch for that long
                let watch = Instant::now();
                while watch.elapsed() < Duration::from_secs(20) {
                    let (_, z_n) = held("inside the window")?;
                    if z_n < whole {
                        return Err(format!(
                            "z's chunks have {z_n} of {whole} shards inside the window"
                        ));
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                let copied = Ahead::new(r, &t.bucket, CHAOS_DRIVE, 7 * 86_400)?
                    .get(r, &copy)
                    .await?;
                if copied.0 != 200 || blake3::hash(&copied.1).as_bytes() != &x_hash {
                    return Err(format!("the copy: {}", copied.0));
                }
                Ok(format!(
                    "x's and z's {whole} shards each kept for 20 s, the copy whole"
                ))
            },
        )
        .await;
    suite
        .run_text("retention passes (15 days later) and GC runs", || async {
            dh::set_fault(&r.node, json!({"clock_offset": 15 * 86_400})).await?;
            r.admin("/admin/retention", json!({})).await?;
            r.admin("/admin/gc-now", json!({})).await
        })
        .await;
    suite
        .run_text("z's bytes come back; the copy keeps x's chunks", || async {
            let later = Ahead::new(r, &t.bucket, CHAOS_DRIVE, 15 * 86_400)?;
            let deadline = Instant::now() + Duration::from_secs(300);
            loop {
                let copied = later.get(r, &copy).await?;
                let read = copied.0 == 200 && blake3::hash(&copied.1).as_bytes() == &x_hash;
                if !read {
                    return Err(format!("the copy: {} (a live shard was deleted)", copied.0));
                }
                // z's shards all go, not one of them (TESTREVIEW27 gc-grace); x's all stay
                let (x_n, z_n) = held("past the window")?;
                if z_n == 0 {
                    return Ok(format!(
                        "z's {whole} shards gone, x's {x_n} kept, the copy whole"
                    ));
                }
                if Instant::now() > deadline {
                    return Err(format!(
                        "z's chunks still have {z_n} of their {whole} shards after 300 s"
                    ));
                }
                // a busy node takes the next round's request
                let _ = r.admin("/admin/gc-now", json!({})).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        })
        .await;
    suite
        .run_text("the clock back to now", || async {
            dh::set_fault(&r.node, json!({"clock_offset": 0}))
                .await
                .map(|_| "offset 0".to_string())
        })
        .await;
    events(r, suite).await;
}

async fn multipart_abort(r: &Run<'_>, suite: &mut Suite) {
    const QUOTA: i64 = 2 * 1024 * 1024;
    let c = match quota_bucket(r, QUOTA).await {
        Ok(c) => c,
        Err(e) => {
            suite.add("a bucket with a 2 MiB quota", Instant::now(), Err(e));
            return;
        }
    };
    let t = &r.cx.target;
    suite
        .run_text(
            "two parts of 600 KiB, then the upload is aborted",
            || async {
                let key = "aborted.bin";
                let resp = send(&t.http, c.create_multipart((t.now)(), key, ""))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                let id =
                    azlin_proto::s3req::xml_text(&String::from_utf8_lossy(&resp.2), "UploadId")
                        .ok_or("no UploadId")?
                        .to_string();
                for i in 1..=2u32 {
                    let part = send(
                        &t.http,
                        c.upload_part(
                            (t.now)(),
                            key,
                            &id,
                            i,
                            pattern(key, ByteSize::of_len(600 * 1024)),
                        ),
                    )
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                    if part.0 != 200 {
                        return Err(format!("part {i}: {}", part.0));
                    }
                }
                let abort = send(&t.http, c.abort_multipart((t.now)(), key, &id))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                if abort.0 == 204 || abort.0 == 200 {
                    Ok("aborted".to_string())
                } else {
                    Err(format!("ABORT {}", abort.0))
                }
            },
        )
        .await;
    suite
        .run_text(
            "the reserved bytes return at once: 1.5 MiB fits",
            || async {
                match put_on(r, &c, "after.bin", 1536 * 1024).await? {
                    (200, _) => Ok("fits".to_string()),
                    other => Err(format!("{other:?}")),
                }
            },
        )
        .await;
    suite
        .run_text("the aborted key does not exist", || async {
            let resp = send(&t.http, c.head_object((t.now)(), "aborted.bin"))
                .await
                .map_err(|e| format!("{e:#}"))?;
            if resp.0 == 404 {
                Ok("404".to_string())
            } else {
                Err(format!("HEAD {}", resp.0))
            }
        })
        .await;
}

async fn edge_sizes(r: &Run<'_>, suite: &mut Suite) {
    const MIB: usize = 1024 * 1024;
    let big = if r.cx.quick {
        64 * MIB + 1
    } else {
        256 * MIB + 1
    };
    let sizes = [0, 1, 4 * MIB - 1, 4 * MIB, 4 * MIB + 1, 12 * MIB + 1, big];
    let t = &r.cx.target;
    for size in sizes {
        let key = format!("chaos-store/{}/{size}", r.sc.name);
        suite
            .run_text(&format!("{size} B: bytes, size and ETag"), || async {
                let body = pattern(&key, ByteSize::of_len(size));
                let (st, etag) = r.put(&key, body.clone()).await?;
                if st != 200 {
                    return Err(format!("PUT {st}"));
                }
                let md5 = azinit::util::md5_hex(&body);
                if etag.trim_matches('"') != md5 {
                    return Err(format!("ETag {etag}, MD5 {md5}"));
                }
                match r.get(&key).await? {
                    (200, got) if got == body => {}
                    (200, got) => return Err(format!("WRONG BYTES: {} of {size}", got.len())),
                    (st, _) => return Err(format!("GET {st}")),
                }
                if size == 12 * MIB + 1 {
                    // ranges across the chunk borders and the last byte
                    for (a, b) in [
                        (4 * MIB - 10, 4 * MIB + 10),
                        (8 * MIB - 1, 8 * MIB),
                        (12 * MIB, 12 * MIB),
                    ] {
                        let resp = send(
                            &t.http,
                            t.client.get_object(
                                (t.now)(),
                                &key,
                                Some((a as u64, Some(b as u64))),
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                        if resp.0 != 206 || resp.2 != body[a..=b] {
                            return Err(format!("range {a}-{b}: {} {} B", resp.0, resp.2.len()));
                        }
                    }
                }
                Ok("exact".to_string())
            })
            .await;
    }
}

async fn small_files(r: &Run<'_>, suite: &mut Suite) {
    use futures::StreamExt;
    let n = if r.cx.quick { 5_000 } else { 100_000 };
    let prefix = format!("chaos-store/{}/", r.sc.name);
    let load = r.cx.load(r.sc.name);
    let keys: Vec<(String, usize)> = (0..n)
        .map(|i| {
            let key = format!("{prefix}{i:06}");
            let size = 1 + (blake3::hash(key.as_bytes()).as_bytes()[0] as usize * 64) % (16 * 1024);
            (key, size)
        })
        .collect();
    suite
        .run_text(
            &format!("{n} objects under 16 KiB, 16 at a time"),
            || async {
                let failed: Vec<String> = futures::stream::iter(keys.iter())
                    .map(|(key, size)| async move {
                        match r.put(key, pattern(key, ByteSize::of_len(*size))).await {
                            Ok((200, _)) => None,
                            Ok((st, _)) => Some(format!("{key}: {st}")),
                            Err(e) => Some(e),
                        }
                    })
                    .buffer_unordered(16)
                    .filter_map(|x| async move { x })
                    .collect()
                    .await;
                if failed.is_empty() {
                    Ok(format!("{n} written"))
                } else {
                    Err(format!(
                        "{} failed: {:?}",
                        failed.len(),
                        &failed[..failed.len().min(5)]
                    ))
                }
            },
        )
        .await;
    suite
        .run_text("every one reads back", || async {
            let bad: Vec<String> = futures::stream::iter(keys.iter())
                .map(|(key, size)| async move {
                    match r.get(key).await {
                        Ok((200, body)) if body == pattern(key, ByteSize::of_len(*size)) => None,
                        Ok((200, _)) => Some(format!("{key}: WRONG BYTES")),
                        Ok((st, _)) => Some(format!("{key}: {st}")),
                        Err(e) => Some(e),
                    }
                })
                .buffer_unordered(16)
                .filter_map(|x| async move { x })
                .collect()
                .await;
            if bad.is_empty() {
                Ok(format!("{n} read back"))
            } else {
                Err(format!("{} bad: {:?}", bad.len(), &bad[..bad.len().min(5)]))
            }
        })
        .await;
    suite
        .run_text("a full listing has each exactly once", || async {
            let t = &r.cx.target;
            let mut seen = std::collections::BTreeSet::new();
            let mut token: Option<String> = None;
            let mut dups = 0;
            loop {
                let resp = send(
                    &t.http,
                    t.client
                        .list_v2((t.now)(), &prefix, None, 1000, token.as_deref(), None),
                )
                .await
                .map_err(|e| format!("{e:#}"))?;
                if resp.0 != 200 {
                    return Err(format!("LIST {}", resp.0));
                }
                let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&resp.2));
                for o in &page.contents {
                    if !seen.insert(o.key.clone()) {
                        dups += 1;
                    }
                }
                if !page.is_truncated {
                    break;
                }
                token = page.next_token;
            }
            if seen.len() == n && dups == 0 {
                Ok(format!("{n} listed"))
            } else {
                Err(format!("{} listed of {n}, {dups} twice", seen.len()))
            }
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

async fn cas_storm(r: &Run<'_>, suite: &mut Suite) {
    use super::linearizability::{Event, Op, Outcome};
    let key = format!("chaos-store/{}/register", r.sc.name);
    let clients = 16usize;
    let rounds = if r.cx.quick { 10 } else { 40 };
    let t0 = Instant::now();
    let history = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Event>::new()));
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(clients));
    let mut wins_per_round = vec![0usize; rounds];
    let mut tasks = Vec::new();
    for c in 0..clients {
        let t = r.cx.target.clone();
        let key = key.clone();
        let history = history.clone();
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            let mut wins = Vec::new();
            for round in 0..rounds {
                barrier.wait().await;
                let start = t0.elapsed().as_nanos();
                let got = send(&t.http, t.client.get_object((t.now)(), &key, None, vec![])).await;
                let seen = match &got {
                    Ok(g) if g.0 == 200 => Some(Some(
                        super::header(&g.1, "etag")
                            .unwrap_or("")
                            .trim_matches('"')
                            .to_string(),
                    )),
                    Ok(g) if g.0 == 404 => Some(None),
                    // no answer: this client sits the round out, but still meets the others at
                    // the barrier, or they would wait for it forever
                    _ => None,
                };
                let Some(seen) = seen else {
                    barrier.wait().await;
                    continue;
                };
                let read_end = t0.elapsed().as_nanos();
                let value = format!("{{\"c\":{c},\"round\":{round}}}");
                let hdr = match &seen {
                    Some(e) => vec![("if-match".to_string(), format!("\"{e}\""))],
                    None => vec![("if-none-match".to_string(), "*".to_string())],
                };
                // every client read before any swaps, so they all race for the same version
                barrier.wait().await;
                let cas_start = t0.elapsed().as_nanos();
                let put = send(
                    &t.http,
                    t.client.put_object(
                        (t.now)(),
                        &key,
                        value.clone().into_bytes(),
                        "application/json",
                        hdr,
                    ),
                )
                .await;
                let end = t0.elapsed().as_nanos();
                let (outcome, etag) = match &put {
                    Ok(p) if p.0 == 200 => {
                        let e = super::header(&p.1, "etag")
                            .unwrap_or("")
                            .trim_matches('"')
                            .to_string();
                        wins.push(round);
                        (Outcome::Ok(Some(e.clone())), Some(e))
                    }
                    Ok(p) if p.0 == 412 => (Outcome::Failed, None),
                    _ => (
                        Outcome::Unknown,
                        Some(azinit::util::md5_hex(value.as_bytes())),
                    ),
                };
                let mut h = history.lock().unwrap_or_else(|p| p.into_inner());
                h.push(Event {
                    client: c,
                    op: Op::Read,
                    start,
                    end: read_end,
                    outcome: Outcome::Ok(seen.clone()),
                    etag: None,
                });
                h.push(Event {
                    client: c,
                    op: Op::Cas {
                        expect: seen,
                        value,
                    },
                    start: cas_start,
                    end,
                    outcome,
                    etag,
                });
            }
            wins
        }));
    }
    for task in tasks {
        if let Ok(wins) = task.await {
            for w in wins {
                if let Some(n) = wins_per_round.get_mut(w) {
                    *n += 1;
                }
            }
        }
    }
    suite.add(
        "exactly one swap per round wins",
        Instant::now(),
        if wins_per_round.iter().all(|w| *w == 1) {
            Ok(format!("{rounds} rounds, one winner each"))
        } else {
            Err(format!("winners per round: {wins_per_round:?}"))
        },
    );
    let events = history.lock().unwrap_or_else(|p| p.into_inner()).clone();
    suite.add(
        "the history is linearizable",
        Instant::now(),
        super::linearizability::check(&events, None)
            .map(|()| format!("{} operations", events.len())),
    );
}

async fn slowloris(r: &Run<'_>, suite: &mut Suite) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let load = r.cx.load(r.sc.name);
    let port = r.node.s3;
    let slow = 200usize;
    let mut tasks = Vec::new();
    // each connection: dropped after how long (None: still open after 120 s); a connection
    // that never opened is an error, not a drop (it proved nothing about the timeout)
    for i in 0..slow {
        tasks.push(tokio::spawn(async move {
            let mut s = match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                Ok(s) => s,
                Err(e) => return Err(format!("connect: {e}")),
            };
            let started = Instant::now();
            let header = format!("GET /slow-{i} HTTP/1.1\r\nHost: slow\r\nX-Slow: ");
            for b in header.bytes().chain(std::iter::repeat(b'a')) {
                if s.write_all(&[b]).await.is_err() {
                    return Ok(Some(started.elapsed()));
                }
                let mut buf = [0u8; 64];
                match tokio::time::timeout(Duration::from_secs(1), s.read(&mut buf)).await {
                    Ok(Ok(0)) | Ok(Err(_)) => return Ok(Some(started.elapsed())),
                    // an answer (408 or 400) also ends it
                    Ok(Ok(_)) => return Ok(Some(started.elapsed())),
                    Err(_) => {}
                }
                if started.elapsed() > Duration::from_secs(120) {
                    return Ok(None);
                }
            }
            Ok(None)
        }));
    }
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    // the node counts the slow connections while they are open (well before the 30 s header
    // timeout), and stays within its cap (ARCH27 K13 slowloris: this check passed on any answer)
    suite
        .run_text("the open connections stay under the cap", || async {
            use azinit::s3d::s3::limits::MAX_CONNECTIONS_PER_ADDR;
            let open = dh::node_status(&r.node).await?.s3_connections;
            let cap = MAX_CONNECTIONS_PER_ADDR as u64;
            if open == 0 {
                Err("the node counts no open connection while 200 trickle their heads".into())
            } else if open > cap {
                Err(format!("{open} open, over the cap of {cap} per address"))
            } else {
                Ok(format!("{open} open, the cap {cap} per address"))
            }
        })
        .await;
    let (mut dropped, mut open, mut failed) = (Vec::new(), 0usize, Vec::new());
    for task in tasks {
        match task.await {
            Ok(Ok(Some(d))) => dropped.push(d),
            Ok(Ok(None)) => open += 1,
            Ok(Err(e)) => failed.push(e),
            Err(e) => failed.push(e.to_string()),
        }
    }
    // dropped at the header timeout: not at once (a refusal), not never
    let header = Duration::from_secs(azinit::s3d::HEADER_READ_SECS.get());
    let early = dropped
        .iter()
        .filter(|d| **d + Duration::from_secs(2) < header)
        .count();
    let longest = dropped.iter().max().copied().unwrap_or(Duration::ZERO);
    suite.add(
        "every slow connection is dropped at the header timeout",
        Instant::now(),
        if !failed.is_empty() {
            Err(format!(
                "{} never connected: {:?}",
                failed.len(),
                &failed[..failed.len().min(3)]
            ))
        } else if open > 0 {
            Err(format!("{open} of {slow} still open after 120 s"))
        } else if early > 0 {
            Err(format!(
                "{early} of {slow} dropped before the {} s header timeout",
                header.as_secs()
            ))
        } else {
            Ok(format!(
                "all {slow} dropped, the last after {} s",
                longest.as_secs()
            ))
        },
    );
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// A free local TCP port (bound and released; the caller binds it right after).
fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

async fn conn_reset(r: &Run<'_>, suite: &mut Suite) {
    let (Ok(listen), Ok(admin)) = (free_port(), free_port()) else {
        suite.add("two free ports", Instant::now(), Err("none".into()));
        return;
    };
    let proxy = crate::ctx::self_command()
        .args([
            "proxy",
            "--admin",
            &format!("127.0.0.1:{admin}"),
            "--route",
            &format!("{listen}=127.0.0.1:{}", r.node.s3),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut proxy = match proxy {
        Ok(p) => p,
        Err(e) => {
            suite.add(
                "a fault proxy in front of the S3 port",
                Instant::now(),
                Err(e.to_string()),
            );
            return;
        }
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    let http = r.cx.target.http.clone();
    suite
        // the proxy draws per chunk forwarded (16 KiB at most): 5 % reset a 1 MiB PUT 96 times
        // in 100 and left 0 of 60 acknowledged; 1 % resets about half of the tries
        .run_text("the proxy resets 1 % of the chunks it forwards", || async {
            let resp = http
                .post(format!("http://127.0.0.1:{admin}/rule/{listen}"))
                .json(&json!({"loss_pct": 1}))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if resp.status().is_success() {
                Ok("set".to_string())
            } else {
                Err(format!("{}", resp.status()))
            }
        })
        .await;
    let through = r.cx.target.for_node(&format!("http://127.0.0.1:{listen}"));
    let t = &r.cx.target;
    let mut acked = Vec::new();
    let mut unknown = Vec::new();
    for i in 0..60 {
        let key = format!("chaos-store/{}/{i:03}", r.sc.name);
        let body = pattern(&key, ByteSize::of_len(1024 * 1024 + i));
        let mut done = false;
        for _ in 0..8 {
            match send(
                &http,
                through.put_object((t.now)(), &key, body.clone(), "", vec![]),
            )
            .await
            {
                Ok(resp) if resp.0 == 200 => {
                    done = true;
                    break;
                }
                _ => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
        if done {
            acked.push((key, *blake3::hash(&body).as_bytes()));
        } else {
            unknown.push((key, *blake3::hash(&body).as_bytes()));
        }
    }
    // the proxy reset transfers (a proxy that never routed reset nothing, and every key read
    // 404 as "absent"), and most PUTs got through (TESTREVIEW27 conn_reset_acked_and_reset_seen)
    let status = async {
        http.get(format!("http://127.0.0.1:{admin}/status"))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|e| format!("the proxy: {e}"))?
            .json::<crate::proxy_doc::ProxyStatus>()
            .await
            .map_err(|e| format!("the proxy's status: {e}"))
    }
    .await;
    suite.add(
        "conn_reset_acked_and_reset_seen: the proxy reset transfers and 50 PUTs got through",
        Instant::now(),
        status.and_then(|st| {
            let resets = st.hits.get(&listen).copied().unwrap_or(0);
            if resets == 0 {
                Err("the proxy reset no transfer".to_string())
            } else if acked.len() < 50 {
                Err(format!(
                    "{} of 60 PUTs acknowledged, {resets} resets",
                    acked.len()
                ))
            } else {
                Ok(format!(
                    "{resets} resets, {} of 60 acknowledged",
                    acked.len()
                ))
            }
        }),
    );
    if let Err(e) = proxy.kill() {
        say!("  the proxy: {e}");
    }
    // reaps the killed proxy; its exit status says nothing about the store
    let _ = proxy.wait();
    suite
        .run_text("every acknowledged PUT reads back whole", || {
            r.reads_back(&acked)
        })
        .await;
    suite
        .run_text(
            "a PUT that never got its answer is whole or absent, never partial",
            || async {
                for (key, hash) in &unknown {
                    match r.get(key).await? {
                        (404, _) => {}
                        (200, body) if blake3::hash(&body).as_bytes() == hash => {}
                        (st, body) => return Err(format!("{key}: {st} with {} B", body.len())),
                    }
                }
                Ok(format!(
                    "{} acknowledged, {} unknown and clean",
                    acked.len(),
                    unknown.len()
                ))
            },
        )
        .await;
}

/// Part `i` of the upload `id` of `key`: its number and ETag.
async fn part_of(
    t: &super::Target,
    key: &str,
    id: &str,
    i: u32,
    bytes: Vec<u8>,
) -> Result<(u32, String), String> {
    let resp = send(&t.http, t.client.upload_part((t.now)(), key, id, i, bytes))
        .await
        .map_err(|e| format!("part {i}: {e:#}"))?;
    if resp.0 != 200 {
        return Err(format!("part {i}: {}", resp.0));
    }
    Ok((i, super::header(&resp.1, "etag").unwrap_or("").to_string()))
}

async fn clock_jump(r: &Run<'_>, suite: &mut Suite) {
    let t = &r.cx.target;
    // an upload begun before the jump, a part while the clock is ahead, completed after it is
    // back: its session spans both jumps (TESTREVIEW27 session_spans_clock_jump)
    let key = format!("chaos-store/{}/across-the-jump", r.sc.name);
    let part = |i: u32| {
        pattern(
            &format!("{key}#{i}"),
            ByteSize::of_len(5 * 1024 * 1024 + i as usize),
        )
    };
    let mut upload: Option<(String, Vec<(u32, String)>)> = None;
    suite
        .run_text(
            "an upload begins before the jump (its first part)",
            || async {
                let resp = send(&t.http, t.client.create_multipart((t.now)(), &key, ""))
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                let id =
                    azlin_proto::s3req::xml_text(&String::from_utf8_lossy(&resp.2), "UploadId")
                        .ok_or("no UploadId")?
                        .to_string();
                let first = part_of(t, &key, &id, 1, part(1)).await?;
                upload = Some((id.clone(), vec![first]));
                Ok(id)
            },
        )
        .await;
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    // the node took each offset: its status says so (nothing proved it applied)
    let set_offset = |secs: i64| async move {
        dh::set_fault(&r.node, json!({"clock_offset": secs})).await?;
        let off = dh::node_status(&r.node).await?.clock_offset;
        if off == secs {
            Ok(format!("{secs:+} s, as the node reports"))
        } else {
            Err(format!("asked {secs}, the node reports {off}"))
        }
    };
    suite
        .run_text("the node's clock jumps 10 minutes ahead", || {
            set_offset(600)
        })
        .await;
    suite
        .run_text("a part of the upload while the clock is ahead", || async {
            let (id, mut tags) = upload.clone().ok_or("no upload began")?;
            tags.push(part_of(t, &key, &id, 2, part(2)).await?);
            upload = Some((id, tags));
            Ok("taken".to_string())
        })
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(15))).await;
    suite.run_text("and back", || set_offset(0)).await;
    suite
        .run_text("the upload completes after the jump, whole", || async {
            let (id, tags) = upload.clone().ok_or("no upload began")?;
            let done = send(
                &t.http,
                t.client
                    .complete_multipart((t.now)(), &key, &id, &tags, vec![]),
            )
            .await
            .map_err(|e| format!("complete: {e:#}"))?;
            if done.0 != 200 {
                return Err(format!(
                    "complete: {} {}",
                    done.0,
                    String::from_utf8_lossy(&done.2)
                ));
            }
            let want: Vec<u8> = (1..=2).flat_map(part).collect();
            match r.get(&key).await? {
                (200, body) if body == want => Ok(format!("{} B whole", body.len())),
                (st, body) => Err(format!("{st}, {} B", body.len())),
            }
        })
        .await;
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

async fn fd_cap(r: &Run<'_>, suite: &mut Suite) {
    if !cfg!(target_os = "linux") {
        suite.skip_for(
            "the node's file limit",
            Unrun::NeedsLinux,
            "skipped: prlimit needs Linux (the VM drill covers memory caps)",
        );
        return;
    }
    let Some(pid) = dh::node_pid(&r.node) else {
        suite.add("the node's pid", Instant::now(), Err("none".into()));
        return;
    };
    // the limit it had, to give back at the end (it stayed at 256 for every later scenario)
    let before = crate::ctx::async_command("prlimit")
        .args([
            format!("--pid={pid}"),
            "--nofile".to_string(),
            "--noheadings".to_string(),
            "--output=SOFT,HARD".to_string(),
        ])
        .output()
        .await
        .map_err(|e| e.to_string())
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout).to_string();
            let mut f = text.split_whitespace();
            match (f.next(), f.next()) {
                (Some(soft), Some(hard)) => Ok(format!("{soft}:{hard}")),
                _ => Err(format!("prlimit said {text:?}")),
            }
        });
    let before = match before {
        Ok(b) => b,
        Err(e) => {
            suite.add("the node's file limit before", Instant::now(), Err(e));
            return;
        }
    };
    suite
        .run_text("the node may open 256 files", || async {
            let st = crate::ctx::async_command("prlimit")
                .args([format!("--pid={pid}"), "--nofile=256:256".to_string()])
                .status()
                .await
                .map_err(|e| e.to_string())?;
            if st.success() {
                Ok("256".to_string())
            } else {
                Err(format!("prlimit: {st}"))
            }
        })
        .await;
    let load = r.cx.load(r.sc.name);
    let mut idle = Vec::new();
    for _ in 0..400 {
        if let Ok(s) = tokio::net::TcpStream::connect(("127.0.0.1", r.node.s3)).await {
            idle.push(s);
        }
    }
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    suite
        .run_text("the node is alive with 400 idle clients", || async {
            let alive = dh::node_pid(&r.node).map(dev::pid_alive).unwrap_or(false);
            if alive {
                Ok(format!("{} connections held", idle.len()))
            } else {
                Err("the node died".to_string())
            }
        })
        .await;
    drop(idle);
    // the clients gone, S3 serves again (`wait_healthy` asks the admin port only;
    // TESTREVIEW27 fd_cap_s3_serves_after)
    suite
        .run_text(
            "fd_cap_s3_serves_after: S3 serves again once the idle clients went",
            || async {
                let key = format!("chaos-store/{}/after-the-cap", r.sc.name);
                let body = pattern(&key, ByteSize::of_len(4096));
                let deadline = Instant::now() + Duration::from_secs(60);
                loop {
                    let put = r.put(&key, body.clone()).await;
                    let got = r.get(&key).await;
                    match (&put, &got) {
                        (Ok((200, _)), Ok((200, b))) if *b == body => {
                            return Ok("a PUT and its GET answered 200".to_string())
                        }
                        _ if Instant::now() > deadline => {
                            return Err(format!(
                                "after 60 s: PUT {put:?}, GET {:?}",
                                got.as_ref().map(|g| g.0)
                            ))
                        }
                        _ => tokio::time::sleep(Duration::from_secs(2)).await,
                    }
                }
            },
        )
        .await;
    suite
        .run_text(
            &format!("the node's file limit back to {before}"),
            || async {
                let st = crate::ctx::async_command("prlimit")
                    .args([format!("--pid={pid}"), format!("--nofile={before}")])
                    .status()
                    .await
                    .map_err(|e| e.to_string())?;
                if st.success() {
                    Ok(before.clone())
                } else {
                    Err(format!("prlimit: {st}"))
                }
            },
        )
        .await;
    let exp = Expect {
        expect_serving: false,
        allowed_errors: vec!["503*".into(), "put-503".into(), "get-503".into()],
        ..expect_of(0, 6)
    };
    finish(r, suite, load, exp).await;
}

/// The disk that joins in upgrade-during-backfill: the 13th, the first free bay.
const BACKFILL_DISK: &str = "azlin-data12";
/// What its writer waits per batch (the fault layer is asked once per batch of at most 8 MiB): the
/// 100 seeded objects give the new disk about 46 shards, at least 6 batches, 48 s at this pace.
/// The disk monitor's latency rule needs 144 samples, so it does not drain the disk. Faults are in
/// memory: the node's restart clears this one and the engine goes on at full speed by itself.
const BACKFILL_PACE: Millis = Millis::new(8000);

/// How much of all shards `label` holds, from a status read: its shards over the shards of every
/// disk. An error when the node does not report the disk or holds none.
fn disk_share(st: &sv::StoreStatus, label: &str) -> Result<f64, String> {
    let total: u64 = st.disks.iter().map(|d| d.shards).sum();
    let held = st
        .disk(label)
        .filter(|d| d.counted)
        .map(|d| d.shards)
        .ok_or_else(|| format!("{label} has no shard count"))?;
    if total == 0 {
        return Err("the node holds no shard".into());
    }
    Ok(held as f64 / total as f64)
}

/// The epoch a `map apply` answer names; an answer without one is an error, never epoch 0.
fn applied_epoch(doc: &Value) -> Result<u64, String> {
    doc["result"]["epoch"]
        .as_u64()
        .ok_or_else(|| format!("`map apply` named no epoch: {doc}"))
}

/// upgrade-during-backfill: a node upgrades while a backfill to a new disk is under way. REVIEW28
/// C4-4: nothing was seeded, so the "backfill" the check saw was the inner rolling-upgrade's own
/// load writing on the 13th disk (TR29: 0 shards as the upgrade began, 67 at the end for 92
/// acknowledged writes), and the upgrade gate's stage-0 exemption for a backfill
/// (`Priority::Backfill | Balance | Scrub => !alone`, azinit s3d/upgrade.rs) was never exercised.
/// Now the store is seeded before the disk joins, the new disk's writer is slowed so the backfill
/// is under way when the node upgrades (the window opens when the slowed writer is first asked), the
/// plan moves shards, the new disk holds under half its planned share at the upgrade with a
/// Backfill backlog waiting, and the verdict is that the backfill finished AFTER the upgrade.
async fn upgrade_during_backfill(r: &Run<'_>, suite: &mut Suite) {
    let _objs = seed_step(r, suite, 100, 4 * 1024 * 1024).await;
    suite
        .run(
            "a disk joins the draft: rescan, burn-in, `server confirm`",
            || async {
                disks_confirm(r, &[BACKFILL_DISK.to_string()]).await?;
                Evidence::looked(1, "disks", BACKFILL_DISK)
            },
        )
        .await;
    // slowed AFTER `disks_confirm` (burn-in runs on the disk there) and BEFORE `map apply`
    suite
        .run(
            &format!(
                "{BACKFILL_DISK}'s writer waits {} ms a batch",
                BACKFILL_PACE.get()
            ),
            || async {
                sv::disk_fault(
                    &r.node,
                    BACKFILL_DISK,
                    json!({"slow_io_ms": BACKFILL_PACE.get()}),
                )
                .await?;
                Evidence::looked(1, "faults", "set")
            },
        )
        .await;
    let (mut planned, mut epoch) = (0.0f64, 0u64);
    suite
        .run(
            "`map plan` moves shards to the new disk, `map apply` publishes the epoch",
            || async {
                planned = planned_share(&azctl(&["map", "plan"]).await?);
                if planned <= 0.0 {
                    return Err(
                        "`map plan` moves nothing to the new disk: there is no backfill to span the upgrade"
                            .into(),
                    );
                }
                epoch = applied_epoch(&apply().await?)?;
                Evidence::looked(
                    1,
                    "epochs",
                    format!(
                        "epoch {epoch} planned to move {:.1} % of the shards",
                        planned * 100.0
                    ),
                )
            },
        )
        .await;
    // the backfill took effect once the slowed writer was first asked: the window it is judged in
    let underway =
        Window::of_disk_fault(&r.node, BACKFILL_DISK, Acted::Io, Duration::from_secs(120)).await;
    // read as the upgrade begins: the backfill is far from done, and the engine still counts it
    let mut shares: Vec<Millis> = Vec::new();
    let (mut share_a, mut pid_a) = (f64::NAN, None);
    suite
        .run(
            "the backfill is under way: the new disk holds under half its planned share and a Backfill backlog waits",
            || async {
                let deadline = Instant::now() + Duration::from_secs(60);
                let st = loop {
                    let st = r.status().await?;
                    if st.disk(BACKFILL_DISK).is_some_and(|d| d.counted) || Instant::now() > deadline {
                        break st;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                };
                share_a = disk_share(&st, BACKFILL_DISK)?;
                shares.push(window::now());
                pid_a = dh::node_pid(&r.node);
                // collapse-ok: the engine lists the classes that have a group waiting; one it
                // leaves out has none
                let backlog = r.pg_report().await?.backlog.get(&Priority::Backfill).copied().unwrap_or(0);
                let shown = backfill_under_way(planned, share_a, backlog)?;
                Evidence::looked(
                    usize::try_from(backlog).unwrap_or(usize::MAX),
                    "groups waiting for backfill",
                    shown,
                )
            },
        )
        .await;
    let upgrade = chaos::run_scenario(r.cx, "rolling-upgrade").await;
    suite.checks.extend(upgrade.checks);
    suite
        .run_text("the backfill resumes and finishes", || async {
            sv::wait_settled(r.dev(), epoch, Duration::from_secs(900)).await?;
            sv::wait_pgs(r.dev(), 6, Duration::from_secs(60)).await
        })
        .await;
    let started = Instant::now();
    let after = r
        .status()
        .await
        .and_then(|st| disk_share(&st, BACKFILL_DISK).map(|share| (share, st.repair.bytes_moved)));
    shares.push(window::now());
    // the node's own counter of bytes moved restarts at 0 with the process: above 0 means the
    // engine moved shards AFTER the restart
    let (verdict, detail) = match (&underway, after) {
        (Ok(w), Ok((share_b, moved))) => {
            let judged = match (pid_a, dh::node_pid(&r.node)) {
                (Some(a), Some(b)) if a != b => backfill_verdict(planned, share_a, share_b, moved),
                (Some(_), Some(_)) => {
                    Err("the node did not restart during the upgrade: its pid is the same".to_string())
                }
                _ => Err("the node's pid could not be read before and after the upgrade".to_string()),
            };
            (
                w.judge(
                    &shares,
                    judged.is_ok(),
                    "the new disk's share was not read inside the window",
                ),
                judged.unwrap_or_else(|e| e),
            )
        }
        (Err(e), _) => (
            Verdict::NotRun(
                "the slowed writer of the new disk was never asked: no backfill was under way, so there is none to span the upgrade",
            ),
            e.clone(),
        ),
        (_, Err(e)) => (
            Verdict::NotRun("the new disk's share could not be read after the upgrade"),
            e,
        ),
    };
    suite.judge(
        "the backfill moved shards to the new disk after the upgrade began and finished",
        started,
        verdict,
        detail,
    );
}

/// Whether a backfill is under way and far from done as the upgrade begins (REVIEW28 C4-4): the
/// new disk holds under half of what the plan moves to it AND the engine still counts groups waiting
/// for backfill. No backlog, a disk already at half its plan, a plan that moves nothing or a share
/// nobody read is not a backfill to span an upgrade, whatever else the scenario saw.
fn backfill_under_way(planned: f64, share_a: f64, backlog: u64) -> Result<String, String> {
    if planned > 0.0 && share_a < planned / 2.0 && backlog > 0 {
        Ok(format!(
            "{:.1} % of the shards on the new disk, plan {:.1} %, {backlog} groups waiting for backfill",
            share_a * 100.0,
            planned * 100.0
        ))
    } else {
        Err(format!(
            "the new disk holds {:.1} % of the shards, plan {:.1} %, with {backlog} groups waiting for backfill: the backfill is not under way and far from done",
            share_a * 100.0,
            planned * 100.0
        ))
    }
}

/// The verdict on a backfill that should span an upgrade, from what `map plan` moves to the new
/// disk (`planned`, a share of all shards), the new disk's share as the upgrade began and once the
/// groups healed, and the bytes the engine moved after the node restarted: there was a backfill
/// (the plan moves shards), it was far from done when the upgrade began (under half the plan), the
/// engine moved shards after the restart, and the disk ended within 1.2x of the plan.
fn backfill_verdict(
    planned: f64,
    share_a: f64,
    share_b: f64,
    moved_after_restart: u64,
) -> Result<String, String> {
    if !(share_a.is_finite() && share_b.is_finite()) {
        return Err("a share of the new disk was not read".into());
    }
    if planned <= 0.0 {
        return Err(
            "`map plan` moves nothing to the new disk: nothing was seeded, so there is no backfill to span the upgrade"
                .into(),
        );
    }
    if share_a >= planned / 2.0 {
        return Err(format!(
            "the new disk held {:.1} % of the shards as the upgrade began, plan {:.1} %: the backfill was done, or never slowed, before the upgrade",
            share_a * 100.0,
            planned * 100.0
        ));
    }
    if moved_after_restart == 0 {
        return Err(
            "the engine moved no shard after the node restarted: the backfill did not resume"
                .into(),
        );
    }
    if share_b < planned / 1.2 || share_b > planned * 1.2 {
        return Err(format!(
            "the new disk holds {:.1} % at the end, plan {:.1} % (within 1.2x wanted): the backfill never finished",
            share_b * 100.0,
            planned * 100.0
        ));
    }
    Ok(format!(
        "{:.1} % of the shards on the new disk as the upgrade began, {:.1} % at the end, plan {:.1} %, {moved_after_restart} B moved after the restart",
        share_a * 100.0,
        share_b * 100.0,
        planned * 100.0
    ))
}

/// The published map, its row and the dev environment's map key: what the map scenarios sign
/// their epochs with.
async fn published_map(r: &Run<'_>) -> Result<(MapRow, ClusterMap, MapKey), String> {
    let held = sv::held_map(&r.node)
        .await?
        .ok_or("the node holds no map: nothing to sign the next epoch of")?;
    let cluster = if held.cluster.is_empty() {
        super::super::map::DEFAULT_CLUSTER.to_string()
    } else {
        held.cluster
    };
    let ctl = r.dev().ctl();
    let (row, map) = super::super::map::published(&ctl, dev::DEV_ENV, &cluster)
        .await
        .map_err(|e| format!("{e:#}"))?
        .ok_or("no map is published (`azctl map init`, `server adopt`, `map apply`)")?;
    let key = super::super::map::map_key(dev::DEV_ENV)
        .ok_or("no map key in the dev keychain (`azctl map key init`)")?;
    Ok((row, map, key))
}

/// `map` signed by a key that says it is of the cluster's root key, which never vouched for it.
fn signed_by_a_stranger(key: &MapKey, map: &ClusterMap) -> Result<MapRow, String> {
    let stranger = MapKey::generate(key.gen, key.issuer()).map_err(|e| e.to_string())?;
    stranger.sign(map).map_err(|e| e.to_string())
}

/// Waits until every node holds `epoch` with `hash`; with `hold`, checks that they still do
/// after that long instead.
async fn nodes_hold(
    dev: &DevView,
    epoch: u64,
    hash: &str,
    hold: Option<Duration>,
) -> Result<String, String> {
    if let Some(d) = hold {
        tokio::time::sleep(d).await;
    }
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let mut off = Vec::new();
        for n in &dev.nodes {
            match sv::held_map(n).await {
                Ok(Some(m)) if m.epoch == Some(epoch) && m.hash.as_deref() == Some(hash) => {}
                Ok(Some(m)) => off.push(format!("{}: epoch {:?}", n.name, m.epoch)),
                Ok(None) => off.push(format!("{}: no map", n.name)),
                Err(e) => off.push(e),
            }
        }
        if off.is_empty() {
            return Ok(format!("every node at epoch {epoch}"));
        }
        if hold.is_some() || Instant::now() > deadline {
            return Err(off.join(", "));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn delete_row(r: &Run<'_>, cluster: &str, epoch: u64) -> Result<(), String> {
    r.dev()
        .ctl()
        .client
        .execute(
            "delete from cluster_maps where cluster = ? and epoch = ?",
            azlin_proto::args![cluster, epoch],
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// How far a node's clock is from this machine's, and which way (X-DELTA-EDGE T23).
#[derive(Debug, Clone, Copy)]
enum Skew {
    /// This machine's own clock.
    Right,
    Ahead(azlin_proto::units::Secs),
    Behind(azlin_proto::units::Secs),
}

impl Skew {
    /// The `clock_offset` the node's fault takes for it.
    fn to_offset(self) -> i64 {
        match self {
            Skew::Right => 0,
            Skew::Ahead(by) => by.to_i64(),
            Skew::Behind(by) => by.to_i64().saturating_neg(),
        }
    }
}

/// A year: the wrong clocks of the `*-wrong-clock` scenarios.
const YEAR: azlin_proto::units::Secs = azlin_proto::units::Secs::new(365 * 86_400);

/// The clocks the `*-wrong-clock` scenarios set the nodes to, in turn: a year ahead, a year
/// behind.
const WRONG_CLOCKS: [(&str, Skew); 2] = [
    ("a year ahead", Skew::Ahead(YEAR)),
    ("a year behind", Skew::Behind(YEAR)),
];

/// Sets every node's clock `by` from this machine's, and checks that each reports it.
async fn set_node_clocks(r: &Run<'_>, by: Skew) -> Result<azlin_proto::outcome::Evidence, String> {
    let offset = by.to_offset();
    for n in &r.dev().nodes {
        dh::set_fault(n, json!({"clock_offset": offset})).await?;
        let off = dh::node_status(n).await?.clock_offset;
        if off != offset {
            return Err(format!(
                "{}: asked {offset}, the node reports {off}",
                n.name
            ));
        }
    }
    azlin_proto::outcome::Evidence::looked(
        r.dev().nodes.len(),
        "nodes",
        format!("{offset:+} s, as every node reports"),
    )
}

/// Waits until the last map poll of every node shows a refusal `seen` accepts, while the node
/// still holds `epoch`: a node that holds another epoch at any look fails the step at once. The
/// evidence is the node's own poll report (`/admin/status` `cluster_map.last_poll`), as a node
/// with a wrong clock stamps its events with it.
async fn poll_refused(
    r: &Run<'_>,
    epoch: u64,
    seen: impl Fn(&azlin_proto::placement::sign::MapRefusal) -> bool,
    what: &str,
) -> Result<azlin_proto::outcome::Evidence, String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let mut waiting = Vec::new();
        for n in &r.dev().nodes {
            match sv::held_map(n).await? {
                Some(m) if m.epoch != Some(epoch) => {
                    return Err(format!(
                        "{}: holds epoch {:?}, not {epoch}: its decision moved with its clock",
                        n.name, m.epoch
                    ));
                }
                Some(m) if m.last_poll.refused.iter().any(&seen) => {}
                Some(_) => waiting.push(n.name.clone()),
                None => return Err(format!("{}: no map", n.name)),
            }
        }
        if waiting.is_empty() {
            return azlin_proto::outcome::Evidence::looked(
                r.dev().nodes.len(),
                "nodes' last polls",
                format!("every node still at epoch {epoch}; its last poll refused {what}"),
            );
        }
        if Instant::now() > deadline {
            return Err(format!(
                "no refusal as {what} in the last poll of {} after 120 s",
                waiting.join(", ")
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn maps(r: &Run<'_>, suite: &mut Suite) {
    if r.sc.name == "stale-client-map" {
        let epoch = match sv::held_map(&r.node).await {
            Ok(Some(m)) => m.epoch.filter(|e| *e > 0),
            Ok(None) => None,
            Err(e) => {
                suite.add("the node's map", Instant::now(), Err(e));
                return;
            }
        };
        let Some(epoch) = epoch else {
            suite.add(
                "the node's map",
                Instant::now(),
                Err("it holds no epoch".into()),
            );
            return;
        };
        suite
            .run_text(
                "a request with an older epoch gets 409 and the newer epoch",
                || async {
                    let t = &r.cx.target;
                    let old = epoch.saturating_sub(1).to_string();
                    let req = t.client.get_object(
                        (t.now)(),
                        "chaos-store/missing",
                        None,
                        vec![("x-azlin-map".into(), old)],
                    );
                    let resp = send(&t.http, req).await.map_err(|e| format!("{e:#}"))?;
                    let newer = super::header(&resp.1, "x-azlin-map")
                        .unwrap_or("")
                        .to_string();
                    if resp.0 == 409 && newer.starts_with(&epoch.to_string()) {
                        Ok(format!("409, x-azlin-map {newer}"))
                    } else {
                        Err(format!("{} with x-azlin-map {newer:?}", resp.0))
                    }
                },
            )
            .await;
        suite
            .run_text("with the current epoch it is served", || async {
                let t = &r.cx.target;
                let req = t.client.get_object(
                    (t.now)(),
                    "chaos-store/missing",
                    None,
                    vec![("x-azlin-map".into(), epoch.to_string())],
                );
                let resp = send(&t.http, req).await.map_err(|e| format!("{e:#}"))?;
                if resp.0 == 404 {
                    Ok("404 (no such key), not 409".to_string())
                } else {
                    Err(format!("{}", resp.0))
                }
            })
            .await;
        return;
    }
    let started = Instant::now();
    let (row, map, key) = match published_map(r).await {
        Ok(x) => x,
        Err(e) => {
            suite.add("the published map and the map key", started, Err(e));
            return;
        }
    };
    let now = azinit::util::now();
    match r.sc.name {
        "two-maps-one-epoch" => {
            // the same next epoch twice; the times differ, so the two maps hash differently
            let a = map.successor(now);
            let b = map.successor(now + 1);
            let ctl = r.dev().ctl();
            let (ra, rb) = match (key.sign(&a), key.sign(&b)) {
                (Ok(ra), Ok(rb)) => (ra, rb),
                (Err(e), _) | (_, Err(e)) => {
                    suite.add("two maps for the next epoch", started, Err(e.to_string()));
                    return;
                }
            };
            let mut winner = String::new();
            suite
                .run_text("both are published at once: exactly one lands", || async {
                    let (x, y) = tokio::join!(
                        super::super::map::publish(&ctl, &ra),
                        super::super::map::publish(&ctl, &rb)
                    );
                    match (x.is_ok(), y.is_ok()) {
                        (true, false) => winner = ra.hash.clone(),
                        (false, true) => winner = rb.hash.clone(),
                        (true, true) => return Err("both maps of one epoch landed".into()),
                        (false, false) => return Err(format!("neither landed: {x:?} / {y:?}")),
                    }
                    Ok(format!(
                        "epoch {} is {}",
                        a.epoch,
                        winner.get(..12).unwrap_or("")
                    ))
                })
                .await;
            suite
                .run_text("every node takes the one that landed", || {
                    nodes_hold(r.dev(), a.epoch, &winner, None)
                })
                .await;
        }
        "replayed-old-map" => {
            let next = map.successor(now);
            let signed = match key.sign(&next) {
                Ok(s) => s,
                Err(e) => {
                    suite.add("the next epoch", started, Err(e.to_string()));
                    return;
                }
            };
            suite
                .run_text("a next epoch is published and taken", || async {
                    super::super::map::publish(&r.dev().ctl(), &signed)
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                    nodes_hold(r.dev(), next.epoch, &signed.hash, None).await
                })
                .await;
            suite
                .run_text(
                    "its row disappears: the older map is the newest Turso has",
                    || async {
                        delete_row(r, &row.cluster, next.epoch)
                            .await
                            .map(|()| "deleted".to_string())
                    },
                )
                .await;
            suite
                .run_text("every node keeps the epoch it holds", || {
                    nodes_hold(
                        r.dev(),
                        next.epoch,
                        &signed.hash,
                        Some(Duration::from_secs(70)),
                    )
                })
                .await;
            worst_moment(r, suite).await;
            // the chain in Turso matches the nodes again, for the scenarios after this one
            if let Err(e) = super::super::map::publish(&r.dev().ctl(), &signed).await {
                say!("  republishing epoch {}: {e:#}", next.epoch);
            }
        }
        "replayed-old-map-wrong-clock" => {
            let next = map.successor(now);
            let signed = match key.sign(&next) {
                Ok(s) => s,
                Err(e) => {
                    suite.add("the next epoch", started, Err(e.to_string()));
                    return;
                }
            };
            // the node takes the epoch at its own clock first: the replay is judged by a node
            // that holds it
            suite
                .run("a next epoch is published and taken", || async {
                    super::super::map::publish(&r.dev().ctl(), &signed)
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                    let held = nodes_hold(r.dev(), next.epoch, &signed.hash, None).await?;
                    azlin_proto::outcome::Evidence::looked(r.dev().nodes.len(), "nodes", held)
                })
                .await;
            for (what, by) in WRONG_CLOCKS {
                suite
                    .run(&format!("the nodes' clocks are {what}"), || {
                        set_node_clocks(r, by)
                    })
                    .await;
                suite
                    .run(
                        "its row disappears: every node keeps the epoch it holds and refused the older map as older",
                        || async {
                            delete_row(r, &row.cluster, next.epoch).await?;
                            poll_refused(
                                r,
                                next.epoch,
                                |m| {
                                    matches!(
                                        m.refusal,
                                        azlin_proto::placement::sign::Refusal::Older { held }
                                            if held == next.epoch
                                    )
                                },
                                "the older map as older",
                            )
                            .await
                        },
                    )
                    .await;
                suite
                    .run("the clocks are this machine's again", || {
                        set_node_clocks(r, Skew::Right)
                    })
                    .await;
                suite
                    .run(
                        "the row is back and every node still holds the epoch",
                        || async {
                            super::super::map::publish(&r.dev().ctl(), &signed)
                                .await
                                .map_err(|e| format!("{e:#}"))?;
                            let held = nodes_hold(r.dev(), next.epoch, &signed.hash, None).await?;
                            azlin_proto::outcome::Evidence::looked(
                                r.dev().nodes.len(),
                                "nodes",
                                held,
                            )
                        },
                    )
                    .await;
            }
        }
        "forged-map-wrong-clock" => {
            let forged = map.successor(now);
            let signed = match signed_by_a_stranger(&key, &forged) {
                Ok(s) => s,
                Err(e) => {
                    suite.add("a forged next epoch", started, Err(e));
                    return;
                }
            };
            for (what, by) in WRONG_CLOCKS {
                suite
                    .run(&format!("the nodes' clocks are {what}"), || {
                        set_node_clocks(r, by)
                    })
                    .await;
                suite
                    .run(
                        "a map signed by a key nobody vouched for lands in Turso: every node keeps its epoch and refused it as forged",
                        || async {
                            super::super::map::publish(&r.dev().ctl(), &signed)
                                .await
                                .map_err(|e| format!("{e:#}"))?;
                            poll_refused(
                                r,
                                row.epoch,
                                |m| m.epoch == forged.epoch && m.refusal.alerts(),
                                "the forged map",
                            )
                            .await
                        },
                    )
                    .await;
                suite
                    .run("the clocks are this machine's again", || {
                        set_node_clocks(r, Skew::Right)
                    })
                    .await;
                suite
                    .run(
                        "the forged row is removed and every node still holds its epoch",
                        || async {
                            delete_row(r, &row.cluster, forged.epoch).await?;
                            let held = nodes_hold(r.dev(), row.epoch, &row.hash, None).await?;
                            azlin_proto::outcome::Evidence::looked(
                                r.dev().nodes.len(),
                                "nodes",
                                held,
                            )
                        },
                    )
                    .await;
            }
        }
        _ => {
            let forged = map.successor(now);
            let signed = match signed_by_a_stranger(&key, &forged) {
                Ok(s) => s,
                Err(e) => {
                    suite.add("a forged next epoch", started, Err(e));
                    return;
                }
            };
            suite
                .run_text(
                    "a map signed by a key nobody vouched for lands in Turso",
                    || async {
                        super::super::map::publish(&r.dev().ctl(), &signed)
                            .await
                            .map(|()| "inserted".to_string())
                            .map_err(|e| format!("{e:#}"))
                    },
                )
                .await;
            suite
                .run_text("every node refuses it and keeps its epoch", || {
                    nodes_hold(r.dev(), row.epoch, &row.hash, Some(Duration::from_secs(70)))
                })
                .await;
            worst_moment(r, suite).await;
            if let Err(e) = delete_row(r, &row.cluster, forged.epoch).await {
                say!("  removing the forged row: {e}");
            }
        }
    }
    events(r, suite).await;
}

async fn kill_disks(r: &Run<'_>, suite: &mut Suite, n: usize) {
    // fewer disks than asked for broke less than the scenario judges (ARCH27 K13)
    let picked = match r.pick_exact(n) {
        Ok(p) => p,
        Err(e) => {
            suite.add(&format!("{n} disks die"), Instant::now(), Err(e));
            return;
        }
    };
    for label in picked {
        suite
            .run_text(&format!("{label} dies"), || async {
                sv::disk_fault(&r.node, &label, json!({"removed": true})).await?;
                dh::set_fault(&r.node, json!({"mark_disk_failed": label})).await?;
                disk_failed(r, &label).await
            })
            .await;
    }
}

/// The node reports `label` failed within 10 s: the injected death took (RF11).
async fn disk_failed(r: &Run<'_>, label: &str) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match r.status().await?.disk(label) {
            Some(d) if d.failed => return Ok("out: the node reports it failed".into()),
            None => return Err(format!("the node does not report {label}")),
            Some(_) if Instant::now() > deadline => {
                return Err(format!("{label} is not failed 10 s after the fault"));
            }
            Some(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
}

async fn repair_priority(r: &Run<'_>, suite: &mut Suite) {
    let _objs = seed_step(r, suite, 60, 4 * 1024 * 1024).await;
    // a writer may deliver a shard for its straggler bound after the write, so the engine counts
    // chunks that young as still in flight: the seed ages past it first, and the disks then take
    // shards that are certainly lost with them
    let young = u64::try_from(azinit::s3d::pg::heal::YOUNG_SECS.to_i64()).unwrap_or(120);
    tokio::time::sleep(Duration::from_secs(young + 5)).await;
    // no load across the failure and the check below (TESTROUND29 T12). A chunk a writer put
    // within YOUNG_SECS of a failure, with a shard on a dead disk, is "in flight": the engine
    // does not repair it before its writer's bound, leaves it out of every exact count and puts
    // it into the digest estimate of a pass that did not list its group, and its writer's
    // stragglers can complete it - so the count of PGs at 5 of 6 moves without a repair (it fell
    // from 41 to 3 with PGs counted at 4 of 6). The order is judged on the seed alone, aged past
    // the writers' bound; the load starts after.
    // both die while repair is paused, so the engine meets them together: the pass the first
    // death started on PGs at 5 of 6 (all there were then) ran on through the second, and the
    // count fell by 10 with PGs at 4 of 6 waiting (TESTROUND28)
    suite
        .run_text("pause repair", || r.pause_repair(true))
        .await;
    kill_disks(r, suite, 2).await;
    // the damage took effect once the node REPORTS groups at 4 of 6 (repair is paused, so they
    // wait): the window the repair's order is judged in opens there, on the node's own report
    // (ARCH31-2), and before repair resumes, or the order would be judged over a repair nobody
    // saw begin
    let damage = Window::of_reading("PGs at 4 of 6", Duration::from_secs(120), || async move {
        let report = r.pg_report().await?;
        let waiting = report
            .backlog
            .get(&Priority::Critical)
            .copied()
            // collapse-ok: the engine lists the classes that have a group waiting; one it leaves out has none
            .unwrap_or(0);
        Ok(waiting)
    })
    .await;
    suite
        .run_text("resume repair", || r.pause_repair(false))
        .await;
    // what the engine reported of the order its heals finished in, and when the harness read it
    let reported: std::sync::Mutex<Vec<(Millis, Vec<RepairRun>)>> = std::sync::Mutex::default();
    // Repairing a PG at 4 of 6 leaves the count at 5 of 6 the same or higher; only repairing a
    // PG at 5 of 6 lowers it. So while PGs at 4 of 6 wait, that count must not fall, but for the
    // few repairs already running when the last of them was picked up. This samples the counts
    // BETWEEN passes: it cannot see the order inside one pass (the histogram is the state the pass
    // found), which the check after it judges from the engine's own log.
    suite
        .run_text(
            "while PGs wait at 4 of 6, no PG at 5 of 6 is repaired; then all heal",
            || async {
                let started = Instant::now();
                let (mut base5, mut min5) = (None, u64::MAX);
                let (mut t4, mut t5) = (None, None);
                // each change of the counts, for the failure's message (TESTROUND29: a fall to 3
                // with no trace of how it came)
                let mut seen: Vec<String> = Vec::new();
                while started.elapsed() < Duration::from_secs(900) {
                    let st = r.status().await?;
                    let at4 = st.pgs_at("4") + st.pgs_at("lost");
                    let at5 = st.pgs_at("5");
                    // chunks in flight are in no exact count: a sample with some is the engine's
                    // estimate at best, and the message says so (read beside the counts, not
                    // with them)
                    let health = sv::pg_health(&r.node).await?;
                    let flying = health.as_ref().map_or(0, |h| h.in_flight);
                    if let Some(h) = health.filter(|h| !h.repair_order.is_empty()) {
                        reported
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push((window::now(), h.repair_order));
                    }
                    let line = format!("4:{at4} 5:{at5} fl:{flying}");
                    if seen.last().is_none_or(|l| !l.ends_with(&format!(" {line}"))) {
                        seen.push(format!("{} s {line}", started.elapsed().as_secs()));
                    }
                    if base5.is_none() && at4 > 0 {
                        base5 = Some(at5);
                    }
                    if base5.is_some() && at4 > 0 {
                        min5 = min5.min(at5);
                    }
                    if base5.is_some() && t4.is_none() && at4 == 0 {
                        t4 = Some(started.elapsed());
                    }
                    if t4.is_some() && st.degraded() == 0 {
                        t5 = Some(started.elapsed());
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                let Some(base5) = base5 else {
                    return Err("no PG was ever seen at 4 of 6".into());
                };
                let slack = (base5 / 50).max(8);
                if min5.saturating_add(slack) < base5 {
                    return Err(format!(
                        "PGs at 5 of 6 fell from {base5} to {min5} while PGs at 4 of 6 waited ({})",
                        seen.join(", ")
                    ));
                }
                match (t4, t5) {
                    (Some(a), Some(b)) => Ok(format!(
                        "at 5 of 6: {base5}, never below {min5} while 4 of 6 waited; 4 of 6 done at {} s, all at {} s",
                        a.as_secs(),
                        b.as_secs()
                    )),
                    other => Err(format!("not healed within 900 s: {other:?}")),
                }
            },
        )
        .await;
    // the order the heals finished in, from the engine's own log (REVIEW28 C4-3: the check above
    // reads the histogram, which is the state a pass FOUND, so an inverted order inside one pass
    // changed nothing it could see)
    let started = Instant::now();
    let seen = reported.into_inner().unwrap_or_else(|p| p.into_inner());
    let (verdict, detail) = repair_order_check(damage.as_ref(), &seen);
    suite.judge(
        "the pass healed every group at 4 of 6 before any group at 5 of 6",
        started,
        verdict,
        detail,
    );
    // the load runs once the order is judged: the invariants below hold the store, two disks dead
    // and healed around, to what a client sees
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(10))).await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// The verdict on the order a repair healed its groups in, from the runs the engine reports
/// (`PgHealth.repair_order`, the groups that had a shard rebuilt, in the order their heals
/// finished): every group at 4 of 6 before any group at 5 of 6. A log that has runs of one class
/// only proves nothing about the order between two, and an empty one is unknown - neither is a
/// pass.
fn repair_order_verdict(runs: &[RepairRun]) -> Result<String, String> {
    let last_critical = runs.iter().rposition(|r| r.priority == Priority::Critical);
    let first_degraded = runs.iter().position(|r| r.priority == Priority::Degraded);
    match (last_critical, first_degraded) {
        (Some(c), Some(d)) if c < d => Ok(format!("{runs:?}")),
        (Some(_), Some(_)) => Err(format!(
            "a group at 5 of 6 was healed before the last group at 4 of 6: {runs:?}"
        )),
        _ => Err(format!(
            "the repair rebuilt {runs:?}: groups at 4 of 6 and at 5 of 6 must both have been rebuilt, or the order proves nothing"
        )),
    }
}

/// [`repair_order_verdict`] over what the node reported INSIDE the window of the damage: the newest
/// log of the reports the harness read after the node showed groups at 4 of 6. Held or Violated on
/// that log; NotRun when the damage never showed or no report came after it (a node from before
/// the log, or a repair that rebuilt nothing), never a pass.
fn repair_order_check(
    damage: Result<&Window, &String>,
    reports: &[(Millis, Vec<RepairRun>)],
) -> (Verdict, String) {
    let w = match damage {
        Ok(w) => w,
        Err(e) => {
            return (
                Verdict::NotRun(
                    "the node never reported PGs at 4 of 6 while repair was paused: the damage did not show, so no order can be judged",
                ),
                e.clone(),
            )
        }
    };
    let Some((_, runs)) = reports.iter().rev().find(|(t, _)| w.contains(*t)) else {
        return (
            Verdict::NotRun(
                "the node reported no repair order after the damage showed (a node from before the log, or a repair that rebuilt nothing)",
            ),
            format!("{} reports", reports.len()),
        );
    };
    let stamps: Vec<Millis> = reports.iter().map(|(t, _)| *t).collect();
    let judged = repair_order_verdict(runs);
    let holds = judged.is_ok();
    (
        w.judge(&stamps, holds, "no report was read inside the window"),
        judged.unwrap_or_else(|e| e),
    )
}

/// The disk-latency-tail fault: one disk at 5-25 ms per I/O with spikes of [`SPIKE_MS`] on half
/// its I/Os. The rate is 50 %, not 2 %: with 2 % a store that waits on every spike drew about one
/// spike in the whole measurement (TR29: 48 slowed I/Os, about one spike), so its p99 stayed under
/// half a spike in 7 runs of 9 and the check passed it (REVIEW28 C4-2).
const LATENCY_TAIL: &str = r#"{"latency": {"base_ms": 5, "jitter_ms": 20, "spike_per_million": 500000, "spike_ms": 2000}, "seed": 2}"#;
/// The spike of [`LATENCY_TAIL`].
const SPIKE_MS: u64 = 2000;
/// The requests the tail is measured over: the p99 of 400 GETs is the 5th slowest (index 395), of
/// 100 PUTs the 2nd (index 98), so five spiked GETs or two spiked PUTs fail a store that waits.
const TAIL_GETS: usize = 400;
const TAIL_PUTS: usize = 100;
/// The fewest spikes the fault must have DRAWN while the latency was measured, or the tail was not
/// exercised and the check did not run.
const MIN_SPIKES: u64 = 20;

/// The p99 of `ms` (none of an empty list: a percentile of nothing passed any bound).
fn p99_of(mut ms: Vec<u64>) -> Option<u64> {
    ms.sort_unstable();
    ms.get(ms.len().checked_sub(1)? * 99 / 100).copied()
}

/// One measured request: when it ended (the harness clock) and how long it took.
#[derive(Debug, Clone, Copy)]
struct Timed {
    at: Millis,
    took: Millis,
}

/// The verdict on the p99 of one kind of request, measured while the fault was drawing spikes:
/// `window` is the fault's (opened when its layer reported a SPIKE, not the base delay every I/O of
/// a slowed disk carries), `spikes` how many it drew meanwhile. Fewer than [`MIN_SPIKES`], a window
/// that never opened or no request inside it is NotRun, never a pass; otherwise the p99 of the
/// requests inside the window must stay under half a spike. A store that waits on the slow disk
/// takes at least a whole spike on every request that asked it.
fn tail_verdict(
    window: Result<&Window, &String>,
    samples: &[Timed],
    spikes: Result<u64, String>,
) -> (Verdict, String) {
    let w = match window {
        Ok(w) => w,
        Err(e) => {
            return (
                Verdict::NotRun("the fault never drew a spike, so there is no window to judge in"),
                e.clone(),
            )
        }
    };
    let drawn = match spikes {
        Ok(n) if n >= MIN_SPIKES => n,
        Ok(n) => {
            return (
                Verdict::NotRun("the fault drew too few spikes while the latency was measured: the tail was not exercised"),
                format!("{n} spikes drawn, {MIN_SPIKES} wanted"),
            )
        }
        Err(e) => {
            return (
                Verdict::NotRun("the fault's spike counter could not be read"),
                e,
            )
        }
    };
    let inside: Vec<Timed> = samples
        .iter()
        .filter(|s| w.contains(s.at))
        .copied()
        .collect();
    let stamps: Vec<Millis> = inside.iter().map(|s| s.at).collect();
    let n = inside.len();
    match p99_of(inside.iter().map(|s| s.took.get()).collect()) {
        None => (
            Verdict::NotRun("no request was measured inside the spike window"),
            "no request".to_string(),
        ),
        Some(p) => {
            let holds = p < SPIKE_MS / 2;
            let detail = if holds {
                format!("p99 {p} ms over {n}, {drawn} spikes drawn")
            } else {
                format!(
                    "p99 {p} ms over {n}: a request waited on the slow disk ({drawn} spikes drawn)"
                )
            };
            (
                w.judge(
                    &stamps,
                    holds,
                    "no request was measured inside the spike window",
                ),
                detail,
            )
        }
    }
}

/// How many spikes the fault drew between two readings of its counters.
fn spikes_between(
    before: &Result<azlin_proto::admin_doc::DiskFaultState, String>,
    after: &Result<azlin_proto::admin_doc::DiskFaultState, String>,
) -> Result<u64, String> {
    match (before, after) {
        (Ok(a), Ok(b)) => Ok(b.spikes.saturating_sub(a.spikes)),
        (Err(e), _) | (_, Err(e)) => Err(e.clone()),
    }
}

/// disk-latency-tail: with one disk slow and spiking, no acknowledgement and no read waits on
/// it - the writer acks at 5 receipts, a read takes the first 4 of 5 shards - so the p99 of the
/// PUTs and GETs measured while the fault drew spikes on that disk stays under half a spike. As
/// a Disks body it proved only that the fault fired, and passed a store that waited on every
/// spike (ARCH27 K13 disk-latency-tail); counted on the base delay it still did (REVIEW28 C4-2):
/// the window of this check opens when the fault's layer reports a SPIKE.
async fn latency_tail(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 20, 1024 * 1024).await;
    let Some([victim]) = r.picked::<1>(suite) else {
        return;
    };
    let victims = vec![victim.clone()];
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(4))).await;
    suite
        .run_text(&format!("{victim}: {LATENCY_TAIL}"), || async {
            let f: Value = serde_json::from_str(LATENCY_TAIL).map_err(|e| e.to_string())?;
            sv::disk_fault(&r.node, &victim, f)
                .await
                .map(|()| "set".to_string())
        })
        .await;
    // the fault took effect once its layer says it drew a spike: the load beside the scenario
    // drives the I/O, and at this rate the first spike comes within seconds
    let tail =
        Window::of_disk_fault(&r.node, &victim, Acted::Spike, Duration::from_secs(120)).await;
    let hits = || async {
        fault_counts(r, &victims, |d| d.hits)
            .await?
            .first()
            .and_then(|(_, n)| *n)
            .ok_or_else(|| format!("{victim} reports no fault"))
    };
    let before = hits().await;
    let spikes_before = proof::disk_fault_state(&r.node, &victim).await;
    let (mut gets, mut puts, mut wrong) = (Vec::new(), Vec::new(), Vec::new());
    for (key, hash) in objs.iter().cycle().take(TAIL_GETS) {
        let started = Instant::now();
        let got = r.get(key).await;
        gets.push(Timed {
            at: window::now(),
            took: Millis::from_duration(started.elapsed()),
        });
        match got {
            Ok((200, body)) if blake3::hash(&body).as_bytes() == hash => {}
            Ok((st, _)) => wrong.push(format!("GET {key}: {st}")),
            Err(e) => wrong.push(e),
        }
    }
    for i in 0..TAIL_PUTS {
        let key = format!("chaos-store/{}/tail/{i}", r.sc.name);
        let body = pattern(&key, ByteSize::of_len(256 * 1024));
        let started = Instant::now();
        let put = r.put(&key, body).await;
        puts.push(Timed {
            at: window::now(),
            took: Millis::from_duration(started.elapsed()),
        });
        match put {
            Ok((200, _)) => {}
            Ok((st, _)) => wrong.push(format!("PUT {key}: {st}")),
            Err(e) => wrong.push(e),
        }
    }
    let after = hits().await;
    let spikes = spikes_between(
        &spikes_before,
        &proof::disk_fault_state(&r.node, &victim).await,
    );
    // the base delay acted on I/Os while the latency was measured (the spikes are judged below)
    suite.add(
        "the slow disk's fault changed I/Os while the latency was measured",
        Instant::now(),
        match (before, after) {
            (Ok(a), Ok(b)) if b > a => Ok(format!("{} I/Os of {victim} slowed", b - a)),
            (Ok(a), Ok(b)) => Err(format!(
                "{victim}: {a} -> {b} hits: the fault touched nothing"
            )),
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
    );
    suite.add(
        "every GET and PUT meanwhile succeeded with its bytes",
        Instant::now(),
        if wrong.is_empty() {
            Ok(format!("{} GETs, {} PUTs", gets.len(), puts.len()))
        } else {
            Err(format!("{} failed: {}", wrong.len(), wrong.join("; ")))
        },
    );
    for (what, samples) in [("GET", gets), ("PUT", puts)] {
        let started = Instant::now();
        let (verdict, detail) = tail_verdict(tail.as_ref(), &samples, spikes.clone());
        suite.judge(
            &format!("{what} p99 stays under half a {SPIKE_MS} ms spike"),
            started,
            verdict,
            detail,
        );
    }
    finish(r, suite, load, expect_of(0, 6)).await;
}

/// Waits until repair repaired a shard, at most `limit`: its count of repaired shards then. A
/// repair that does not move in time gives the count as it is, and the check after says so.
async fn repair_moving(r: &Run<'_>, limit: Duration) -> Result<u64, String> {
    let first = r.status().await?.repair.shards_repaired;
    let deadline = Instant::now() + limit;
    loop {
        let now = r.status().await?.repair.shards_repaired;
        if now > first || Instant::now() > deadline {
            return Ok(now);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn repair_budget(r: &Run<'_>, suite: &mut Suite) {
    let objs = seed_step(r, suite, 40, 2 * 1024 * 1024).await;
    let p99 = |objs: &[(String, [u8; 32])]| {
        let objs = objs.to_vec();
        async move {
            let mut ms = Vec::new();
            for (key, _) in objs.iter().cycle().take(120) {
                let started = Instant::now();
                // a failed read counts with its time as well
                let _ = r.get(key).await;
                ms.push(started.elapsed().as_millis() as u64);
            }
            ms.sort_unstable();
            ms.get(ms.len() * 99 / 100).copied().unwrap_or(0)
        }
    };
    // the drive's share of the node (M23) is off for the run: the 120 GETs of 2 MiB the latency
    // is measured with ask more than its 128 MiB a second, so the burst carried the measurement
    // before the failure and the share's refusals (Retry-After 1 s) made the one after it
    // (TESTROUND29: p99 32 ms -> 1054 ms). The share has checks of its own (isolation M23)
    let knobs = share_off(r, suite).await;
    // the same load before and during: measured without it first, the load alone took p99 from
    // 11 ms to 271 ms on a laptop and the check blamed the repair
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    let before = p99(&objs).await;
    kill_disks(r, suite, 1).await;
    // measured once repair moves: 5 s after the failure it had repaired nothing yet (running,
    // 86 queued) and the 120 GETs were done before its first shard (TESTROUND28)
    let repaired_before = repair_moving(r, Duration::from_secs(60)).await;
    let during = p99(&objs).await;
    let st = r.status().await;
    suite.add(
        "user GETs stay within 3x their latency before the failure",
        Instant::now(),
        if during <= before.max(5) * 3 {
            Ok(format!("p99 {before} ms -> {during} ms"))
        } else {
            Err(format!("p99 {before} ms -> {during} ms"))
        },
    );
    // the latency above is the budget's effect only if repair ran while it was measured: a
    // repair that never started passed it (ARCH27 K13 repair-budget)
    suite.add(
        "repair runs within its budget meanwhile",
        Instant::now(),
        match (repaired_before, st) {
            (Err(e), _) | (_, Err(e)) => Err(e),
            (Ok(a), Ok(st)) if st.repair.shards_repaired > a || st.repair.bytes_per_sec > 0 => {
                Ok(format!(
                    "{} B/s, {} shards repaired, {} queued",
                    st.repair.bytes_per_sec,
                    st.repair.shards_repaired.saturating_sub(a),
                    st.repair.queued
                ))
            }
            (Ok(_), Ok(st)) => Err(format!(
                "no repair while the latency was measured: 0 B/s, {} queued, running {}",
                st.repair.queued, st.repair.running
            )),
        },
    );
    // the operator's lever on the budget: a pause stops repair within seconds, a resume starts it
    suite
        .run_text("pause repair", || r.pause_repair(true))
        .await;
    suite
        .run_text("paused, no shard is repaired for 15 s", || async {
            // the passes running when the pause came finish first
            tokio::time::sleep(Duration::from_secs(5)).await;
            let a = r.status().await?.repair.shards_repaired;
            tokio::time::sleep(Duration::from_secs(15)).await;
            let b = r.status().await?.repair.shards_repaired;
            if a == b {
                Ok(format!("{a} shards repaired, before and after"))
            } else {
                Err(format!(
                    "{} shards repaired while paused",
                    b.saturating_sub(a)
                ))
            }
        })
        .await;
    suite
        .run_text("resume repair", || r.pause_repair(false))
        .await;
    suite
        .run_text("resumed, repair goes on and finishes", || {
            sv::wait_pgs(r.dev(), 6, Duration::from_secs(900))
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
    share_back(r, suite, knobs).await;
}

/// The `node_config` knobs of a drive's share of the node (M23).
const SHARE_KNOBS: [&str; 2] = ["bucket_requests_per_sec", "bucket_bytes_per_sec"];

/// Turns the drive's share of the node off (`0`) and waits until the node holds that: the knobs'
/// values before, for [`share_back`].
async fn share_off(r: &Run<'_>, suite: &mut Suite) -> Vec<(&'static str, Option<String>)> {
    let ctl = r.dev().ctl();
    let mut before = Vec::new();
    suite
        .run_text(
            "the drive's share of the node is off for this run",
            || async {
                for key in SHARE_KNOBS {
                    let was = ctl
                        .rows(
                            "select value from node_config where key = ?",
                            azlin_proto::args![key],
                        )
                        .await
                        .map_err(|e| e.to_string())?
                        .first()
                        .and_then(|row| row.get("value").cloned());
                    ctl.node_config_set(key, "0")
                        .await
                        .map_err(|e| e.to_string())?;
                    before.push((key, was));
                }
                // the node polls the control database every 2 s here: a few polls take it
                tokio::time::sleep(Duration::from_secs(6)).await;
                Ok("off".to_string())
            },
        )
        .await;
    before
}

/// Puts the knobs [`share_off`] changed back as they were (no row where there was none).
async fn share_back(r: &Run<'_>, suite: &mut Suite, before: Vec<(&'static str, Option<String>)>) {
    let ctl = r.dev().ctl();
    suite
        .run_text("the drive's share of the node as it was", || async {
            for (key, was) in before {
                match was {
                    Some(v) => ctl.node_config_set(key, &v).await,
                    None => ctl
                        .client
                        .execute(
                            "delete from node_config where key = ?",
                            azlin_proto::args![key],
                        )
                        .await
                        .map(drop)
                        .map_err(anyhow::Error::from),
                }
                .map_err(|e| e.to_string())?;
            }
            Ok("put back".to_string())
        })
        .await;
}

/// The map id of the disk behind `label`, from the PG engine's report.
async fn disk_id(r: &Run<'_>, label: &str) -> Result<u32, String> {
    let h = r.pg_report().await?;
    h.disks
        .iter()
        .find(|d| d.label == label)
        .map(|d| d.disk)
        .ok_or_else(|| format!("the PG engine does not report {label}"))
}

/// The state word of a compaction status: `failed: no room` is `failed`, `aborting` and
/// `aborted` are their own words (`CompactProgress::status`: `running`, `aborting`, `done`,
/// `aborted` or `failed: <why>`).
fn state_word(status: &str) -> &str {
    status.split(':').next().unwrap_or(status).trim()
}

/// Whether the compaction state `word` is an end: nothing more happens to the job.
fn is_end(word: &str) -> bool {
    matches!(word, "done" | "aborted" | "failed")
}

/// The compaction progress the PG engine reports for `label`: none while it reports no job.
async fn compaction_progress(
    r: &Run<'_>,
    label: &str,
) -> Result<Option<azlin_proto::pghealth::CompactProgress>, String> {
    Ok(sv::pg_health(&r.node)
        .await?
        .and_then(|h| h.disks.into_iter().find(|d| d.label == label))
        .and_then(|d| d.compaction))
}

/// Waits until the compaction of `label` reaches the end `want` (a state word), at most `secs`;
/// its status. An end the caller did not name (`aborted`, `failed: no room`, `done` when an abort
/// is wanted) is an error AT ONCE, not after the whole bound: the job is over and will not turn
/// into the one asked for.
async fn compaction_ends(
    r: &Run<'_>,
    label: &str,
    want: &str,
    secs: u64,
) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let status = compaction_progress(r, label).await?.map(|c| c.status);
        if let Some(s) = status.as_ref().filter(|s| is_end(state_word(s))) {
            return if state_word(s) == want {
                Ok(s.clone())
            } else {
                Err(format!("{label}'s compaction ended {s}, not {want}"))
            };
        }
        if Instant::now() > deadline {
            return Err(format!("{label}'s compaction is {status:?} after {secs} s"));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// What the engine said of a compaction at one poll.
#[derive(Debug, Clone)]
struct CompactRead {
    at: Millis,
    status: String,
}

/// How long after a disk of the server failed the compaction of another may still be running: the
/// watch looks every 5 s, one paced item may be in flight, and the disk is attached again.
const ABORT_WITHIN: Duration = Duration::from_secs(15);

/// The pace of a compaction the scenario holds open: the disk's latency fault is asked once per
/// shard read, so 100 shards run for minutes and the failure lands in the middle of it.
const COMPACT_PACE: Millis = Millis::new(1500);

/// The verdict on a compaction that must be ABORTED when another disk of its server fails
/// (REVIEW28 C4-1): `reads` are the polls of its status, `damage` the window that opened when the
/// node reported the other disk failed. The compaction must have been `running` when the disk
/// failed, then end `aborted` within [`ABORT_WITHIN`]; `done` - it ran to its end through the failure -
/// and `failed` are Violated, as is a job still running at the last poll. A job already over when
/// the disk failed (or never seen running) is NotRun: nothing was left to abort - the old check
/// passed exactly that on `done`.
fn compaction_abort_check(
    damage: Result<&Window, &String>,
    reads: &[CompactRead],
) -> (Verdict, String) {
    let w =
        match damage {
            Ok(w) => w,
            Err(e) => return (
                Verdict::NotRun(
                    "the node never reported the disk failed, so there is no failure to abort on",
                ),
                e.clone(),
            ),
        };
    if !reads
        .iter()
        .any(|c| c.at < w.from() && state_word(&c.status) == "running")
    {
        return (
            Verdict::NotRun(
                "the compaction was not running when the disk failed (over before it, or never started): nothing was left to abort",
            ),
            format!("{} polls", reads.len()),
        );
    }
    let inside: Vec<&CompactRead> = reads.iter().filter(|c| w.contains(c.at)).collect();
    let stamps: Vec<Millis> = inside.iter().map(|c| c.at).collect();
    let ended = inside.iter().find(|c| is_end(state_word(&c.status)));
    let (holds, detail) = match ended {
        Some(c) if state_word(&c.status) == "aborted" => {
            let after = c.at.saturating_sub(w.from()).to_duration();
            if after <= ABORT_WITHIN {
                (true, format!("aborted {} s after the failure", after.as_secs()))
            } else {
                (
                    false,
                    format!(
                        "aborted {} s after the failure: {} s wanted at most",
                        after.as_secs(),
                        ABORT_WITHIN.as_secs()
                    ),
                )
            }
        }
        Some(c) => (
            false,
            format!(
                "{} after the failure: the compaction ran to its end through it, nothing aborted it",
                c.status
            ),
        ),
        None => (
            false,
            "still running at the last poll: nothing aborted it".to_string(),
        ),
    };
    (
        w.judge(
            &stamps,
            holds,
            "no poll of the compaction came after the failure",
        ),
        detail,
    )
}

async fn compaction(r: &Run<'_>, suite: &mut Suite) {
    // enough shards that every disk has a sealed 64 MiB volume to compact (about 100 MiB a disk:
    // 1,200 shards over 12): with 30 objects the job had nothing to rewrite, ended before the
    // watch's first tick and the abort could never be seen (REVIEW28 C4-1)
    let objs = seed_step(r, suite, 200, 4 * 1024 * 1024).await;
    let Some([first, second, dying]) = r.picked::<3>(suite) else {
        return;
    };
    let load = r.cx.load(r.sc.name);
    suite
        .run_text(&format!("compact {first} under load"), || async {
            let id = disk_id(r, &first).await?;
            r.admin("/admin/pg/compact", json!({"disk": id, "action": "start"}))
                .await
        })
        .await;
    suite
        .run_text(&format!("{first}'s compaction is done"), || {
            compaction_ends(r, &first, "done", 900)
        })
        .await;
    suite
        .run(
            &format!("{first}'s compaction moved the live bytes of its volumes"),
            || async {
                let c = compaction_progress(r, &first)
                    .await?
                    .ok_or_else(|| format!("the node reports no compaction of {first}"))?;
                if c.permille == 1000 {
                    Evidence::looked(1, "compactions", format!("{} permille", c.permille))
                } else {
                    Err(format!(
                        "the job reports {} permille: it moved nothing, seed more (a process-mode volume is 64 MiB)",
                        c.permille
                    ))
                }
            },
        )
        .await;
    suite
        .run_text(
            &format!("{first} is back, judged by its burn-in marker again"),
            || async {
                match r.status().await?.disk(&first) {
                    Some(d) if d.burnin.is_none() => Ok(format!("{} shards", d.shards)),
                    Some(d) => Err(format!("takes no shards: {:?}", d.burnin)),
                    None => Err(format!("{first} is not in the store")),
                }
            },
        )
        .await;
    suite
        .run_text("the substitutes move home: every PG at 6 of 6", || {
            sv::wait_pgs(r.dev(), 6, Duration::from_secs(900))
        })
        .await;
    // the second compaction is held open by the disk's latency fault (the job asks the fault
    // layer once per shard) so it is still running when `dying` fails
    let started_second = suite
        .given(
            &format!(
                "compact {second}, paced at {} ms a shard, and it is still running 2 s later",
                COMPACT_PACE.get()
            ),
            || async {
                sv::disk_fault(&r.node, &second, json!({"slow_io_ms": COMPACT_PACE.get()})).await?;
                let id = disk_id(r, &second).await?;
                r.admin("/admin/pg/compact", json!({"disk": id, "action": "start"}))
                    .await?;
                tokio::time::sleep(Duration::from_secs(2)).await;
                let status = compaction_progress(r, &second)
                    .await?
                    .map(|c| c.status)
                    .ok_or_else(|| format!("the node reports no compaction of {second}"))?;
                if state_word(&status) == "running" {
                    Evidence::looked(1, "compactions", status)
                } else {
                    Err(format!(
                        "{second}'s compaction is `{status}` 2 s after it started: nothing was left to abort, seed more"
                    ))
                }
            },
        )
        .await;
    let mut polls: Vec<CompactRead> = Vec::new();
    // the last poll that failed: said in the verdict's words, never read as a job without a status
    let mut failed_poll: Option<String> = None;
    let mut damage: Result<Window, String> = Err("the compaction never ran".to_string());
    if started_second {
        // the polls before the failure show the job running; then the disk fails
        suite
            .run(&format!("{dying} dies while {second} compacts"), || async {
                for _ in 0..2 {
                    if let Some(c) = compaction_progress(r, &second).await? {
                        polls.push(CompactRead {
                            at: window::now(),
                            status: c.status,
                        });
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                sv::disk_fault(&r.node, &dying, json!({"removed": true})).await?;
                dh::set_fault(&r.node, json!({"mark_disk_failed": dying})).await?;
                disk_failed(r, &dying).await?;
                Evidence::looked(polls.len(), "polls before the failure", &dying)
            })
            .await;
        // the failure is the window's opening: the node reports the disk failed
        damage = Window::of_reading(
            &format!("{dying} failed"),
            Duration::from_secs(30),
            || async {
                Ok(u64::from(
                    r.status().await?.disk(&dying).is_some_and(|d| d.failed),
                ))
            },
        )
        .await;
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            match compaction_progress(r, &second).await {
                Ok(Some(c)) => {
                    let over = is_end(state_word(&c.status));
                    polls.push(CompactRead {
                        at: window::now(),
                        status: c.status,
                    });
                    if over {
                        break;
                    }
                }
                Ok(None) => {}
                Err(e) => failed_poll = Some(e),
            }
            if Instant::now() > end {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    let started = Instant::now();
    let (verdict, mut detail) = compaction_abort_check(damage.as_ref(), &polls);
    if let Some(e) = &failed_poll {
        detail = format!("{detail} (the last failed poll: {e})");
    }
    suite.judge(
        &format!("{second}'s compaction is aborted within {} s of {dying}'s failure and the disk comes back", ABORT_WITHIN.as_secs()),
        started,
        verdict,
        detail,
    );
    // the pace is lifted and the disk serves again
    suite
        .run_text(&format!("{second} is serving again"), || async {
            sv::disk_fault(&r.node, &second, json!({})).await?;
            match r.status().await?.disk(&second) {
                Some(d) if d.burnin.is_none() => Ok("serving".to_string()),
                other => Err(format!("not serving: {other:?}")),
            }
        })
        .await;
    suite
        .run_text(&format!("{dying}'s PGs heal"), || {
            sv::wait_pgs(r.dev(), 6, Duration::from_secs(900))
        })
        .await;
    suite
        .run_text("every object reads back", || r.reads_back(&objs))
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

async fn pg_at_4_pages(r: &Run<'_>, suite: &mut Suite) {
    let _objs = seed_step(r, suite, 40, 4 * 1024 * 1024).await;
    // the engine leaves a chunk younger than the writers' straggler bound to its writer (in
    // flight, not short): the seed ages past it first. Disks killed seconds after the seed gave a
    // pass that straddled the kill a moment at 4 of 6, the next pass counted the young chunks as
    // in flight (the groups' hour at risk started over), and after the clock move they were
    // short again with a fresh hour: no page
    let young = u64::try_from(azinit::s3d::pg::heal::YOUNG_SECS.to_i64()).unwrap_or(120);
    tokio::time::sleep(Duration::from_secs(young + 5)).await;
    suite
        .run_text("pause repair", || r.pause_repair(true))
        .await;
    kill_disks(r, suite, 2).await;
    suite
        .run_text("the node reports PGs at 4 of 6", || async {
            let deadline = Instant::now() + Duration::from_secs(120);
            loop {
                let st = r.status().await?;
                if st.pgs_at("4") > 0 {
                    return Ok(format!("{:?}", st.pgs));
                }
                if Instant::now() > deadline {
                    return Err(format!("{:?}", st.pgs));
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
        .await;
    // the node pages from its own clock: its PG engine raises pg_at_risk for groups that stayed
    // at 4 of 6 for more than an hour, so the node's clock is moved past the hour (the watcher
    // only reads the event; moving the watcher's clock instead made the node look down)
    const HOUR_ON: i64 = 3700;
    suite
        .run_text("the node's clock moves past one hour", || async {
            dh::set_fault(&r.node, json!({"clock_offset": HOUR_ON}))
                .await
                .map(|()| format!("+{HOUR_ON} s"))
        })
        .await;
    suite
        .run_text("the node raises pg_at_risk", || {
            sv::expect_events(r.dev(), r.since, &[k::PG_AT_RISK], Duration::from_secs(180))
        })
        .await;
    suite
        .run_text("there is exactly one pg-at-risk page", || async {
            // the alerts by key, not the classes deduplicated: two could not show as two
            // (TESTREVIEW27 pg_at_risk_one_open_row)
            let open = sv::open_alert_keys_at(azinit::util::now() + HOUR_ON).await?;
            let n = open.iter().filter(|a| a.starts_with("pg-at-risk")).count();
            if n == 1 {
                Ok(format!("{open:?}"))
            } else {
                Err(format!("{n} pg-at-risk in {open:?}"))
            }
        })
        .await;
    suite
        .run_text("repair runs and the page resolves", || async {
            r.pause_repair(false).await?;
            sv::wait_pgs(r.dev(), 5, Duration::from_secs(900)).await?;
            // the condition the page stands for is gone: no group is at risk any more (the
            // window below passes for any event page, resolved or not)
            let health = r.pg_report().await?;
            if let Some(since) = health.at_risk_since {
                return Err(format!(
                    "groups still at risk since {since} after the repair"
                ));
            }
            // an event page holds for a day after its last event: once no group is at risk, no
            // event renews it. A pass after the repair, the watcher is asked a day after the
            // repair ended: an event raised since would still hold the page open
            let repaired = azinit::util::now() + HOUR_ON;
            tokio::time::sleep(Duration::from_secs(45)).await;
            let after = repaired + azlin_proto::alerts::EVENT_WINDOW_SECS.to_i64() + 1;
            let open = sv::open_alerts_at(r.dev(), after).await?;
            if open.iter().any(|a| a == "pg-at-risk") {
                Err(format!("still open: {open:?}"))
            } else {
                Ok(format!("resolved; open {open:?}"))
            }
        })
        .await;
    suite
        .run_text("the node's clock is this machine's again", || async {
            dh::set_fault(&r.node, json!({"clock_offset": 0}))
                .await
                .map(|()| "reset".to_string())
        })
        .await;
    events(r, suite).await;
}

/// The nodes of the environment by datacenter: three datacenters, the nodes dealt round robin.
fn by_dc(dev: &DevView) -> Vec<Vec<DevNode>> {
    let mut dcs = vec![Vec::new(), Vec::new(), Vec::new()];
    for (i, n) in dev.nodes.iter().enumerate() {
        if let Some(dc) = dcs.get_mut(i % 3) {
            dc.push(n.clone());
        }
    }
    dcs
}

async fn dc_down(r: &Run<'_>, suite: &mut Suite) {
    let gone = by_dc(r.dev()).pop().filter(|g| !g.is_empty());
    let Some(gone) = gone else {
        suite.add(
            "the servers of datacenter 3",
            Instant::now(),
            Err("none".into()),
        );
        return;
    };
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    suite
        .run_text(
            &format!("datacenter 3 goes dark ({} servers)", gone.len()),
            || async {
                let mut killed = Vec::new();
                for n in &gone {
                    killed.push(dh::kill_node(n, true)?);
                }
                Ok(killed.join("; "))
            },
        )
        .await;
    // the overlay counts the datacenter down; its writes switch to substitutes 5 minutes after
    // that. The survivors' clocks move past those minutes (`--quick` clamped the wait to 8 s, and
    // the claim was never reached), then a write is acknowledged and its chunk's 6 shards lie in
    // the two datacenters left (TESTREVIEW27 dc_down_writes_acked_after_delay)
    let survivors: Vec<DevNode> = r
        .dev()
        .nodes
        .iter()
        .filter(|n| !gone.iter().any(|g| g.name == n.name))
        .cloned()
        .collect();
    let gone_ids: Vec<u64> = gone.iter().map(|n| n.id as u64).collect();
    suite
        .run_text("the survivors count datacenter 3 down", || async {
            let first = survivors.first().ok_or("no server survives")?;
            let deadline = Instant::now() + Duration::from_secs(120);
            loop {
                let seen = node_server_liveness(first).await?;
                let down = gone_ids.iter().all(|id| {
                    seen.iter()
                        .any(|(s, l)| s == id && matches!(l, Liveness::Down { .. }))
                });
                if down {
                    return Ok(format!("{} counts {gone_ids:?} down", first.name));
                }
                if Instant::now() > deadline {
                    return Err(format!("{} counts {seen:?} after 120 s", first.name));
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
        .await;
    let delay = azlin_proto::placement::liveness::DC_SUBSTITUTE_SECS.to_i64() + 30;
    // the control database's clock when the survivors' clocks move: the rows written after it are the
    // leader's first samples of the jump
    let jumped = control_db_now(r.dev()).await;
    suite
        .run_text(
            &format!("the survivors' clocks move {delay} s on"),
            || async {
                for n in &survivors {
                    dh::set_fault(n, json!({"clock_offset": delay})).await?;
                }
                Ok(format!("{} servers", survivors.len()))
            },
        )
        .await;
    // REVIEW28 P2-7: the jump makes the leader write a block_stats row at once (its 5 minutes are over
    // by its clock). Stamped by the node's clock it was a row 330 s from the future, whose errors held
    // `s3-errors` open past the heal; the database's clock stamps it now
    suite
        .run_text(
            "block_stats is stamped by the database's clock: the jump makes no row from the future",
            || async {
                let jumped = jumped.clone()?;
                let deadline = Instant::now() + Duration::from_secs(90);
                loop {
                    let now = control_db_now(r.dev()).await?;
                    match block_stats_stamp(newest_block_stats(r.dev()).await?, now, jumped) {
                        StampCheck::Fresh(at) => {
                            return Ok(format!("the newest row is {} s old", now - at))
                        }
                        StampCheck::Future(ahead) => {
                            return Err(format!(
                                "the newest block_stats row is stamped {ahead} s ahead of the control database's clock"
                            ))
                        }
                        StampCheck::Waiting if Instant::now() > deadline => {
                            return Err("no block_stats row since the clocks moved (90 s)".into())
                        }
                        StampCheck::Waiting => {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    }
                }
            },
        )
        .await;
    worst_moment(r, suite).await;
    // a size no load object has: its chunk is found by its length on the disks
    const SIZE: usize = 3 * 1024 * 1024 + 777;
    let key = format!("chaos-store/{}/after-the-delay", r.sc.name);
    let mut acked = false;
    suite
        .run_text(
            "dc_down_writes_acked_after_delay: a write is acknowledged",
            || async {
                let deadline = Instant::now() + Duration::from_secs(120);
                loop {
                    match r.put(&key, pattern(&key, ByteSize::of_len(SIZE))).await {
                        Ok((200, _)) => {
                            acked = true;
                            return Ok("200".to_string());
                        }
                        other if Instant::now() > deadline => {
                            return Err(format!("no acknowledgement in 120 s: {other:?}"))
                        }
                        _ => tokio::time::sleep(Duration::from_secs(2)).await,
                    }
                }
            },
        )
        .await;
    if r.cx.dev.dev.mode == "vms" {
        suite.skip_for(
            "its 6 shards lie in the two datacenters left",
            Unrun::VmMode,
            "skipped in VM mode (the files live inside the guest)",
        );
    } else if acked {
        suite
            .run_text("its 6 shards lie in the two datacenters left", || async {
                let mut positions = std::collections::BTreeSet::new();
                for n in &survivors {
                    for label in sv::disk_labels(n).await? {
                        let dir = Path::new(&n.dir).join(&label);
                        for (_, _, h) in needles(&dir)? {
                            if !h.is_tombstone() && h.chunk_len as usize == SIZE {
                                positions.insert(h.pos);
                            }
                        }
                    }
                }
                if positions.len() == azlin_proto::placement::SHARDS {
                    Ok(format!(
                        "positions {positions:?} on {} servers",
                        survivors.len()
                    ))
                } else {
                    Err(format!(
                        "positions {positions:?} on the survivors, not all 6"
                    ))
                }
            })
            .await;
    }
    suite
        .run_text("the survivors' clocks back to now", || async {
            for n in &survivors {
                dh::set_fault(n, json!({"clock_offset": 0})).await?;
            }
            Ok("offset 0".to_string())
        })
        .await;
    suite
        .run_text("datacenter 3 returns", || async {
            for n in &gone {
                dh::restart_node(r.dev(), n).map_err(|e| format!("{e:#}"))?;
            }
            Ok("started".to_string())
        })
        .await;
    suite
        .run_text("the substitutes move home", || {
            sv::wait_pgs(r.dev(), 6, Duration::from_secs(900))
        })
        .await;
    let exp = Expect {
        expect_serving: false,
        ..expect_of(gone.len(), 6)
    };
    finish(r, suite, load, exp).await;
}

/// The control database's clock now (`DB_NOW_SQL`).
async fn control_db_now(dev: &DevView) -> Result<i64, String> {
    let rows = dev
        .ctl()
        .rows(
            &format!("select {} as now", azlin_proto::control::DB_NOW_SQL),
            vec![],
        )
        .await
        .map_err(|e| e.to_string())?;
    rows.first()
        .and_then(|r| r.get("now"))
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| "the control database gave no clock".to_string())
}

/// The newest `block_stats` stamp; none while the table holds no row.
async fn newest_block_stats(dev: &DevView) -> Result<Option<i64>, String> {
    let rows = dev
        .ctl()
        .rows("select max(at) as newest from block_stats", vec![])
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .first()
        .and_then(|r| r.get("newest"))
        .and_then(|v| v.parse().ok()))
}

/// What the newest `block_stats` stamp says once the nodes' clocks moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StampCheck {
    /// A row written since the jump, and none from the future: stamped `at`.
    Fresh(i64),
    /// A row stamped this many seconds ahead of the control database's clock.
    Future(i64),
    /// No row since the jump yet.
    Waiting,
}

/// The newest `block_stats` stamp `newest`, against the control database's clock `now` and its clock
/// when the nodes' clocks moved (`jumped`). A stamp more than [`STAMP_AHEAD_OK`] ahead of the
/// database's clock is a node's own clock (the jump's 330 s); one before the jump is an older row.
fn block_stats_stamp(newest: Option<i64>, now: i64, jumped: i64) -> StampCheck {
    match newest {
        Some(at) if at.saturating_sub(now) > STAMP_AHEAD_OK => StampCheck::Future(at - now),
        Some(at) if at >= jumped => StampCheck::Fresh(at),
        _ => StampCheck::Waiting,
    }
}

/// How far ahead of the control database's clock a `block_stats` stamp may be: a round trip.
const STAMP_AHEAD_OK: i64 = 30;

/// What `n` counts each server as (`store_v1.liveness`); an error when it does not answer or
/// its table names no server (an empty table counted nobody in maintenance).
async fn node_server_liveness(n: &DevNode) -> Result<Vec<(u64, Liveness)>, String> {
    let st = dh::node_status(n).await?;
    let servers: Vec<(u64, Liveness)> = st
        .store_v1
        .liveness
        .iter()
        .filter_map(|e| match e.subject {
            Subject::Server(id) => Some((u64::from(id), e.state)),
            _ => None,
        })
        .collect();
    if servers.is_empty() {
        return Err(format!("{} counts no server", n.name));
    }
    Ok(servers)
}

/// What every node counts each server as; an error when one of them does not say.
async fn server_liveness(dev: &DevView) -> Result<Vec<(u64, Liveness)>, String> {
    let mut out = Vec::new();
    for n in &dev.nodes {
        out.extend(node_server_liveness(n).await?);
    }
    Ok(out)
}

async fn upgrade_in_maintenance(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(5))).await;
    let dev = r.dev();
    let ctl = dev.ctl();
    let version = format!("v-maint-{}", azinit::util::now() % 100_000);
    suite
        .run_text(
            "a test image signed with this run's key is published and active",
            || async {
                super::super::release::publish_test_image(&ctl, &version, false)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(version.clone())
            },
        )
        .await;
    // what the servers count each other as, sampled while the rollout runs
    // (a node restarting does not answer: its sample is missing, the others' count)
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(u64, Liveness)>::new()));
    let watching = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let watcher = {
        let (seen, watching, dev) = (seen.clone(), watching.clone(), dev.clone());
        tokio::spawn(async move {
            while watching.load(std::sync::atomic::Ordering::Relaxed) {
                for n in &dev.nodes {
                    if let Ok(now) = node_server_liveness(n).await {
                        seen.lock().unwrap_or_else(|p| p.into_inner()).extend(now);
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
    };
    suite
        .run_text(
            "the release rolls out over every server, one at a time",
            || async {
                super::super::release::rollout(&ctl, &version, None, false, true, Some((300, 10)))
                    .await
                    .map_err(|e| e.to_string())?;
                let st = ctl.statuses().await.map_err(|e| e.to_string())?;
                let on = st
                    .iter()
                    .filter(|s| s.release.as_deref() == Some(version.as_str()))
                    .count();
                if on == dev.nodes.len() {
                    Ok(format!("{on} servers on {version}"))
                } else {
                    Err(format!("{on} of {} servers on {version}", dev.nodes.len()))
                }
            },
        )
        .await;
    watching.store(false, std::sync::atomic::Ordering::Relaxed);
    let _ = watcher.await;
    let seen = seen.lock().unwrap_or_else(|p| p.into_inner()).clone();
    suite
        .run_text(
            "each server was counted in maintenance while it restarted, never down",
            || async {
                let down: Vec<u64> = seen
                    .iter()
                    .filter(|(_, s)| matches!(s, Liveness::Down { .. }))
                    .map(|(id, _)| *id)
                    .collect();
                let maint: std::collections::BTreeSet<u64> = seen
                    .iter()
                    .filter(|(_, s)| matches!(s, Liveness::Maintenance { .. }))
                    .map(|(id, _)| *id)
                    .collect();
                if !down.is_empty() {
                    return Err(format!(
                        "counted down: {down:?} (in maintenance: {maint:?})"
                    ));
                }
                let ids: Vec<u64> = dev.nodes.iter().map(|n| n.id as u64).collect();
                let missed: Vec<u64> = ids
                    .iter()
                    .filter(|id| !maint.contains(id))
                    .copied()
                    .collect();
                if missed.is_empty() {
                    Ok(format!("in maintenance: {maint:?}"))
                } else {
                    Err(format!(
                        "never seen in maintenance: {missed:?} (seen: {maint:?})"
                    ))
                }
            },
        )
        .await;
    suite
        .run_text("no server is left in maintenance", || async {
            let deadline = Instant::now() + Duration::from_secs(120);
            loop {
                let left: Vec<u64> = server_liveness(dev)
                    .await?
                    .into_iter()
                    .filter(|(_, s)| matches!(s, Liveness::Maintenance { .. }))
                    .map(|(id, _)| id)
                    .collect();
                if left.is_empty() {
                    return Ok("none".to_string());
                }
                if Instant::now() > deadline {
                    return Err(format!("still in maintenance: {left:?}"));
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        })
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

async fn server_drain(r: &Run<'_>, suite: &mut Suite) {
    let load = r.cx.load(r.sc.name);
    let Some(victim) = r.dev().nodes.last().cloned() else {
        return;
    };
    let mut epoch = 0;
    suite
        .run_text(&format!("`azctl server drain {}`", victim.name), || async {
            azctl(&["server", "drain", &victim.id.to_string()]).await?;
            let d = apply().await?;
            epoch = d["result"]["epoch"].as_u64().unwrap_or(0);
            Ok(super::truncate(&d.to_string(), 200))
        })
        .await;
    suite
        .run_text(
            "its shards move away while no PG drops below 6 of 6",
            || async {
                let deadline = Instant::now() + Duration::from_secs(1800);
                // a node that does not answer is no observation: neither "no PG degraded" nor
                // "no shard left" (both passed on a default status before)
                let mut unanswered: Option<String> = None;
                loop {
                    let mut looked = true;
                    for n in &r.dev().nodes {
                        match sv::status(n).await {
                            Ok(st) if st.degraded() > 0 => {
                                return Err(format!("{}: {:?} during the drain", n.name, st.pgs));
                            }
                            Ok(_) => {}
                            Err(e) => {
                                unanswered = Some(format!("{}: {e}", n.name));
                                looked = false;
                            }
                        }
                    }
                    let left: Option<u64> = match sv::status(&victim).await {
                        Ok(st) => Some(st.disks.iter().map(|d| d.shards).sum()),
                        Err(e) => {
                            unanswered = Some(format!("{}: {e}", victim.name));
                            None
                        }
                    };
                    if looked && left == Some(0) {
                        return Ok("drained".to_string());
                    }
                    if Instant::now() > deadline {
                        return Err(format!(
                            "{left:?} shards left after 30 min (last unanswered: {unanswered:?})"
                        ));
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            },
        )
        .await;
    // its disks leave the map once the drain's epoch settled: with no shard left on them the
    // epoch still waited for the drain to be recorded, and the remove was refused as unsettled
    // (TESTROUND28)
    suite
        .run_text(&format!("the drain's epoch {epoch} settles"), || {
            sv::wait_settled(r.dev(), epoch, Duration::from_secs(900))
        })
        .await;
    suite
        .run_text(
            &format!("`azctl server remove {}`", victim.name),
            || async {
                azctl(&["server", "remove", &victim.id.to_string()]).await?;
                apply().await.map(|d| super::truncate(&d.to_string(), 200))
            },
        )
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

async fn conn_reset_shards(r: &Run<'_>, suite: &mut Suite) {
    let Some(proxy) = &r.cx.proxy else {
        suite.add(
            "the fault proxy (`--fault-proxy`)",
            Instant::now(),
            Err("the environment runs without it".into()),
        );
        return;
    };
    // every server's inbound links pass the proxy: a server added without a proxied port was
    // left out of the fault (TESTREVIEW27 shard_resets_on_every_link)
    let ports: Vec<(String, Option<u16>)> = r
        .dev()
        .nodes
        .iter()
        .map(|n| (n.name.clone(), n.proxy_port))
        .collect();
    let unproxied: Vec<&str> = ports
        .iter()
        .filter(|(_, p)| p.is_none())
        .map(|(n, _)| n.as_str())
        .collect();
    if !unproxied.is_empty() {
        suite.add(
            "every server's links pass the fault proxy",
            Instant::now(),
            Err(format!("no proxied port: {unproxied:?}")),
        );
        return;
    }
    let load = r.cx.load(r.sc.name);
    for (name, port) in &ports {
        let Some(port) = *port else { continue };
        suite
            .run_text(&format!("5 % of the transfers to {name} reset"), || async {
                proxy
                    .rule(port, json!({"loss_pct": SHARD_RESET_LOSS_PCT}))
                    .await
                    .map(|()| "set".to_string())
            })
            .await;
    }
    tokio::time::sleep(r.cx.hold(azlin_proto::units::Secs::new(30))).await;
    // at 5 % of the transfers a link can go 30 s without a reset by chance: the proof waits for it
    let linked: Vec<u16> = ports.iter().filter_map(|(_, p)| *p).collect();
    suite
        .run_text(
            "shard_resets_on_every_link: the proxy reset transfers to every server",
            || super::proof::proxy_rules_fired(proxy, &linked, Duration::from_secs(120)),
        )
        .await;
    finish(r, suite, load, expect_of(0, 6)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TESTROUND29: a full node's `unavailable` (Retry-After 0) was waited out as a share
    /// refusal for a minute; only a Retry-After of a second or more is a pause.
    #[test]
    fn testround29_only_a_retry_after_of_a_second_or_more_is_a_pause() {
        let reply = |status: u16, after: Option<&str>| -> super::super::Reply {
            let h = after
                .map(|a| vec![("retry-after".to_string(), a.to_string())])
                .unwrap_or_default();
            (status, h, Vec::new())
        };
        assert_eq!(
            pause_asked(&reply(503, Some("0"))),
            None,
            "unavailable: no pause"
        );
        assert_eq!(pause_asked(&reply(503, None)), None);
        assert_eq!(
            pause_asked(&reply(503, Some("1"))),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            pause_asked(&reply(503, Some("30"))),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            pause_asked(&reply(429, Some("5"))),
            None,
            "only a 503 is a share refusal"
        );
        assert_eq!(pause_asked(&reply(200, Some("5"))), None);
    }

    /// CHAOSSTORE28: conn-reset-mid-shard ran in an environment without the fault proxy (the
    /// catalogue passes `--fault-proxy` to block scenarios only), so its fault never fired. The
    /// scenarios that need it name it, and each is in the catalogue.
    #[test]
    fn chaosstore28_the_proxied_scenarios_bring_their_proxy() {
        assert!(needs_proxy("conn-reset-mid-shard"));
        assert!(
            !needs_proxy("conn-reset-mid-upload"),
            "it runs its own proxy"
        );
        for n in PROXIED {
            assert!(find(n).is_some(), "{n} is not a store scenario");
        }
    }

    /// The fake health file the scenarios write is what s3d reads in process mode: the counters,
    /// the identity, and the directory as the disk's label.
    #[test]
    fn a_fake_health_reading_reads_back_through_the_nodes_reader() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("azlin-data12");
        std::fs::create_dir_all(&dir).unwrap();
        write_health(&dir, &health(smr_identity(), smart_with(197, 40))).unwrap();
        let read = azinit::s3d::health::HealthFiles::process()
            .read(&dir)
            .required("a reading")
            .unwrap();
        assert_eq!(read.label, "azlin-data12");
        assert_eq!(read.smart.pending, Some(40));
        assert_eq!(read.smart.reallocated, Some(0));
        let id = read.identity.expect("an identity");
        assert!(id.trim && id.rpm == Some(5400) && id.zoned == "none");
        assert!(
            !dir.join(format!("{FAKE_FILE}.tmp")).exists(),
            "the temporary file was renamed"
        );
    }

    /// Each of the five counters the drain scenarios drive crosses its weekly limit with the
    /// amount the scenario makes it grow, so a scenario that sees no drain found a bug in the
    /// node, not in its own numbers.
    #[test]
    fn every_drain_counter_crosses_its_limit_with_what_the_scenarios_inject() {
        use azlin_proto::disklife::monitor::{assess, Faults, Level, Limits, Sample};
        let sample = |at: i64, s: &SmartSummary| Sample {
            at,
            reallocated: s.reallocated,
            pending: s.pending,
            offline_uncorrectable: s.offline_uncorrectable,
            ..Default::default()
        };
        // a SMART counter climbs by 25 a reading
        for attr in [5u8, 197, 198] {
            let history = [
                sample(1_000, &smart_with(attr, 0)),
                sample(1_600, &smart_with(attr, 25)),
            ];
            let a = assess(
                &history,
                &Faults::default(),
                &Limits::default(),
                azlin_proto::units::UnixSecs::new(1_600),
            );
            assert_eq!(a.level, Level::Drain, "SMART {attr}: {:?}", a.reasons);
        }
        // reads at 5 % EIO under load fail far more than the limit; the scrub rots 20 needles
        let limits = Limits::default();
        for (name, grown) in [
            (
                "I/O errors",
                Sample {
                    io_errors: limits.io_errors_week + 1,
                    ..Default::default()
                },
            ),
            (
                "scrub",
                Sample {
                    scrub_bad: 20,
                    ..Default::default()
                },
            ),
        ] {
            let history = [
                Sample {
                    at: 1_000,
                    ..Default::default()
                },
                Sample { at: 1_600, ..grown },
            ];
            let a = assess(
                &history,
                &Faults::default(),
                &limits,
                azlin_proto::units::UnixSecs::new(1_600),
            );
            assert_eq!(a.level, Level::Drain, "{name}: {:?}", a.reasons);
        }
    }

    /// A disk whose first samples of the week had no SMART (a read that failed, a fake file
    /// written after the node started) still drains when its counters then climb: growth counts
    /// from the oldest sample that reported the counter.
    #[test]
    fn a_counter_that_starts_reporting_mid_week_still_drains() {
        use azlin_proto::disklife::monitor::{assess, Faults, Level, Limits, Sample};
        let history = [
            Sample {
                at: 1_000,
                ..Default::default()
            },
            Sample {
                at: 1_600,
                reallocated: Some(0),
                ..Default::default()
            },
            Sample {
                at: 2_200,
                reallocated: Some(25),
                ..Default::default()
            },
        ];
        let a = assess(
            &history,
            &Faults::default(),
            &Limits::default(),
            azlin_proto::units::UnixSecs::new(2_200),
        );
        assert_eq!(a.level, Level::Drain, "{:?}", a.reasons);
    }

    /// A process-mode disk with a fake reading must fail burn-in when its counters grow, or the
    /// burn-in gate cannot be shown to work before real hardware.
    #[test]
    fn a_burn_in_whose_fake_counters_grow_fails_in_process_mode() {
        use azlin_proto::disklife::burnin::{judge, Facts};
        let facts = Facts {
            smart_before: smart_with(5, 0),
            smart_after: smart_with(5, 40),
            tests_skipped: true,
            disk_bytes: 1 << 30,
            target: 1 << 26,
            written: 1 << 26,
            verified: 1 << 26,
            process_mode: true,
            ..Default::default()
        };
        let why = judge(&facts).expect_err("the counters grew");
        assert!(why.contains("SMART 5"), "{why}");
    }

    /// The catalogue doc lists every scenario, so a new one cannot be added without saying what
    /// it injects, what must hold and how to run it.
    #[test]
    fn every_scenario_of_the_catalogue_is_in_the_storage_tests_doc() {
        let doc = include_str!("../../../../../docs/STORAGE-TESTS.md");
        let missing: Vec<&str> = CATALOGUE
            .iter()
            .map(|s| s.name)
            .filter(|n| !doc.contains(&format!("`{n}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "not in docs/STORAGE-TESTS.md: {missing:?}"
        );
    }

    #[test]
    fn scenario_names_are_unique_and_none_clashes_with_the_block_catalogue() {
        let mut names: Vec<&str> = CATALOGUE.iter().map(|s| s.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(names.len(), before, "a scenario name twice");
        for s in chaos::CATALOGUE {
            assert!(find(s.name).is_none(), "{} is in both catalogues", s.name);
        }
    }

    /// `azctl check`'s chunk checks (STOREP4's ChunkCheck) map onto the classes the scenarios
    /// look for.
    #[test]
    fn a_chunk_check_names_its_findings_by_class() {
        let checks: Vec<ChunkCheck> = serde_json::from_value(json!([
            {"chunk": "aa", "pg": 1, "parity_ok": false, "chunk_hash_ok": true,
             "catalog_ok": null, "receipts_ok": null,
             "shards": [{"pos": 0, "disk": 1, "state": "ok"}, {"pos": 4, "disk": 5, "state": "ok"}]},
            {"chunk": "bb", "pg": 2, "parity_ok": null, "chunk_hash_ok": null,
             "catalog_ok": null, "receipts_ok": null,
             "shards": [{"pos": 1, "disk": 2, "state": "corrupt"}, {"pos": 2, "disk": null, "state": "missing"}]},
        ]))
        .expect("chunk checks");
        assert_eq!(chunk_classes(&checks[0]), vec!["wrong_parity"]);
        assert_eq!(chunk_classes(&checks[1]), vec!["bad_hash", "missing_shard"]);
    }

    /// REVIEW28 C4-4 (ARCH27 K13 upgrade-during-backfill): the verdict needs a backfill that WAS
    /// there - the plan moves shards to the new disk - and was far from done when the upgrade
    /// began (under half the plan), shards moved by the engine after the node restarted, and the
    /// new disk within 1.2x of the plan at the end. The old check accepted any growth of the new
    /// disk's count, which the inner rolling-upgrade's own load satisfies (TR29: 0 shards as the
    /// upgrade began, 67 at the end, nothing moved by a backfill).
    /// REVIEW28 C4-4: no Backfill backlog at the upgrade - the shape of the old scenario, whose
    /// "backfill" was the inner upgrade's own load - is not a backfill under way; nor is a disk that
    /// already holds half its plan, a plan that moves nothing or a share nobody read.
    #[test]
    fn c4_4_no_backlog_at_the_upgrade_is_not_a_backfill_under_way() {
        assert!(backfill_under_way(0.077, 0.0, 40).is_ok());
        assert!(backfill_under_way(0.077, 0.03, 12).is_ok());
        assert!(
            backfill_under_way(0.077, 0.0, 0).is_err(),
            "no group waits: nothing is being moved"
        );
        assert!(
            backfill_under_way(0.077, 0.04, 40).is_err(),
            "half the plan is already there"
        );
        assert!(
            backfill_under_way(0.0, 0.0, 40).is_err(),
            "the plan moves nothing"
        );
        assert!(
            backfill_under_way(0.077, f64::NAN, 40).is_err(),
            "an unread share"
        );
    }

    #[test]
    fn c4_4_a_backfill_that_spans_an_upgrade_needs_a_plan_a_start_far_from_done_and_a_move_after_the_restart(
    ) {
        const MOVED: u64 = 4 << 20;
        assert!(backfill_verdict(0.077, 0.0, 0.077, MOVED).is_ok());
        assert!(
            backfill_verdict(0.0, 0.0, 0.05, MOVED).is_err(),
            "nothing planned: nothing was seeded, there is no backfill"
        );
        assert!(
            backfill_verdict(0.077, 0.07, 0.077, MOVED).is_err(),
            "done before the upgrade began"
        );
        assert!(
            backfill_verdict(0.077, 0.03, 0.077, MOVED).is_ok(),
            "under half the plan is far from done"
        );
        assert!(
            backfill_verdict(0.077, 0.0, 0.077, 0).is_err(),
            "the engine moved nothing after the restart"
        );
        assert!(
            backfill_verdict(0.077, 0.0, 0.03, MOVED).is_err(),
            "it never finished"
        );
        assert!(
            backfill_verdict(0.077, f64::NAN, 0.077, MOVED).is_err(),
            "an unread share"
        );
        // the share rule needs a disk the node reports
        let st = sv::StoreStatus::default();
        assert!(disk_share(&st, BACKFILL_DISK).is_err());
        // an answer of `map apply` without an epoch is an error, never epoch 0
        assert!(applied_epoch(&json!({"result": {}})).is_err());
        assert_eq!(applied_epoch(&json!({"result": {"epoch": 7}})), Ok(7));
    }

    /// ARCH27 K13 disk-latency-tail: its fault is a disk fault, its spike is the one the p99
    /// is judged against, and a p99 of nothing is none (not 0, which passed any bound).
    #[test]
    fn k13_disk_latency_tail_judges_its_own_spike() {
        let f: azinit::s3d::store::DiskFault = serde_json::from_str(LATENCY_TAIL).unwrap();
        let v: Value = serde_json::from_str(LATENCY_TAIL).unwrap();
        assert_eq!(v["latency"]["spike_ms"].as_u64(), Some(SPIKE_MS), "{f:?}");
        assert_eq!(p99_of(Vec::new()), None);
        let mut ms = vec![10; 99];
        ms.push(SPIKE_MS);
        assert_eq!(
            p99_of(ms.clone()),
            Some(10),
            "one spike in 100 is the 100th"
        );
        ms.push(SPIKE_MS);
        assert_eq!(p99_of(ms), Some(SPIKE_MS), "two in 101 reach the p99");
        assert!(CATALOGUE
            .iter()
            .any(|s| s.name == "disk-latency-tail" && matches!(s.body, Body::Own)));
    }

    fn poll(at: u64, status: &str) -> CompactRead {
        CompactRead {
            at: Millis::new(at),
            status: status.to_string(),
        }
    }

    /// REVIEW28 C4-1: the verdict on a compaction that must be aborted when another disk of its
    /// server fails. Aborted within the bound, seen running before the failure: Held. A compaction
    /// that ran to its end through the failure (`done`) or `failed`, one still running at the last
    /// poll and one aborted too late are Violated. One that was already over when the disk failed (the
    /// shape the old check passed on `done`), or never seen running, or with no poll after the
    /// failure, did not run. The planted faults are the shapes of the old oracle.
    #[test]
    fn c4_1_a_compaction_that_finished_before_the_kill_fails_the_check_and_one_aborted_in_time_passes(
    ) {
        let w = Window::in_tests(2_000, 200_000);
        let running = [poll(500, "running"), poll(1_500, "running")];
        let with = |after: Vec<CompactRead>| -> Vec<CompactRead> {
            running.iter().cloned().chain(after).collect()
        };
        let (v, why) = compaction_abort_check(
            Ok(&w),
            &with(vec![poll(2_500, "running"), poll(6_000, "aborted")]),
        );
        assert!(matches!(v, Verdict::Held(o) if o.n() == 2), "{v:?} {why}");
        assert!(why.contains("aborted 4 s after"), "{why}");
        // the old oracle passed `done`: here it ran through the failure and nothing aborted it
        let (v, why) = compaction_abort_check(Ok(&w), &with(vec![poll(3_000, "done")]));
        assert!(matches!(v, Verdict::Violated(_)), "{v:?} {why}");
        assert!(why.contains("ran to its end"), "{why}");
        let (v, _) = compaction_abort_check(Ok(&w), &with(vec![poll(3_000, "failed: no room")]));
        assert!(matches!(v, Verdict::Violated(_)));
        let (v, why) = compaction_abort_check(
            Ok(&w),
            &with(vec![poll(2_500, "running"), poll(61_000, "running")]),
        );
        assert!(matches!(v, Verdict::Violated(_)), "{v:?}");
        assert!(why.contains("still running"), "{why}");
        // aborted, but after the bound
        let (v, why) = compaction_abort_check(Ok(&w), &with(vec![poll(40_000, "aborted")]));
        assert!(matches!(v, Verdict::Violated(_)), "{v:?} {why}");
        // a job over before the disk failed: nothing was left to abort
        let over = [poll(500, "done")];
        assert!(matches!(
            compaction_abort_check(Ok(&w), &over).0,
            Verdict::NotRun(_)
        ));
        // a job never seen running before the failure
        assert!(matches!(
            compaction_abort_check(Ok(&w), &[poll(2_500, "aborted")]).0,
            Verdict::NotRun(_)
        ));
        // no poll after the failure, or no failure the node reported
        assert!(matches!(
            compaction_abort_check(Ok(&w), &running).0,
            Verdict::NotRun(_)
        ));
        let never = "the node never reported the disk failed".to_string();
        assert!(matches!(
            compaction_abort_check(Err(&never), &with(vec![poll(6_000, "aborted")])).0,
            Verdict::NotRun(_)
        ));
    }

    /// The word a compaction status ends in is its state word: `failed: no room` is `failed`;
    /// `aborting` is not an end and `aborted: aborted` (the old status text) is still `aborted`.
    #[test]
    fn c4_1_the_state_word_of_a_compaction_status_is_the_word_before_its_reason() {
        assert_eq!(state_word("failed: no room"), "failed");
        assert_eq!(state_word("aborted"), "aborted");
        assert_eq!(state_word("aborted: aborted"), "aborted");
        assert_eq!(state_word("running"), "running");
        assert!(is_end("done") && is_end("aborted") && is_end("failed"));
        assert!(!is_end("running") && !is_end("aborting"));
    }

    fn timed(at: u64, ms: u64) -> Timed {
        Timed {
            at: Millis::new(at),
            took: Millis::new(ms),
        }
    }

    /// REVIEW28 C4-2: the tail of a store that WAITS on the slow disk is seen: with a tenth of its
    /// GETs and PUTs taking a whole spike the p99 is the spike and both verdicts are Violated. A
    /// store that hedges (nothing waits) is Held; one measured while the fault drew too few spikes,
    /// or none inside the window, did not run - the old check passed it on the base delay.
    #[test]
    fn c4_2_a_store_that_waits_on_every_spike_fails_the_tail_and_one_that_hedges_passes() {
        let w = Window::in_tests(0, 1_000_000);
        let times = |n: usize, every: usize, slow: u64| -> Vec<Timed> {
            (0..n)
                .map(|i| timed(i as u64 + 1, if i % every == 0 { slow } else { 12 }))
                .collect()
        };
        let waiting_gets = times(TAIL_GETS, 10, SPIKE_MS + 15);
        let waiting_puts = times(TAIL_PUTS, 10, SPIKE_MS + 15);
        for samples in [&waiting_gets, &waiting_puts] {
            let (v, why) = tail_verdict(Ok(&w), samples, Ok(60));
            assert!(
                matches!(v, Verdict::Violated(o) if o.n() == samples.len() as u64),
                "{v:?} {why}"
            );
            assert!(why.contains("waited on the slow disk"), "{why}");
        }
        // a hedging store: every request answers in a few hundred ms (a PUT waits its 250 ms grace)
        let hedging_gets = times(TAIL_GETS, 1, 9);
        let hedging_puts = times(TAIL_PUTS, 1, 296);
        assert!(matches!(
            tail_verdict(Ok(&w), &hedging_gets, Ok(60)).0,
            Verdict::Held(_)
        ));
        assert!(matches!(
            tail_verdict(Ok(&w), &hedging_puts, Ok(60)).0,
            Verdict::Held(_)
        ));
        // the same slow times with only 3 spikes drawn: the tail was not exercised, no verdict
        let (v, why) = tail_verdict(Ok(&w), &waiting_gets, Ok(3));
        assert!(matches!(v, Verdict::NotRun(_)), "{v:?}");
        assert!(why.contains("3 spikes"), "{why}");
        // a spike counter that could not be read, or a window that never opened
        assert!(matches!(
            tail_verdict(Ok(&w), &waiting_gets, Err("no answer".into())).0,
            Verdict::NotRun(_)
        ));
        let never = "the fault never took effect".to_string();
        assert!(matches!(
            tail_verdict(Err(&never), &waiting_gets, Ok(60)).0,
            Verdict::NotRun(_)
        ));
        // requests made before the window opened are not the fault's: none inside is no verdict
        let late = Window::in_tests(5_000_000, 6_000_000);
        assert!(matches!(
            tail_verdict(Ok(&late), &waiting_gets, Ok(60)).0,
            Verdict::NotRun(_)
        ));
        assert!(matches!(
            tail_verdict(Ok(&w), &[], Ok(60)).0,
            Verdict::NotRun(_)
        ));
    }

    /// P(X >= k) for X ~ Binomial(n, p), by the recurrence pmf(i + 1) = pmf(i) (n - i)/(i + 1) p/(1 - p).
    fn binom_ge(n: u32, p: f64, k: u32) -> f64 {
        let mut pmf = (1.0 - p).powi(n as i32);
        let mut below = 0.0;
        for i in 0..k {
            below += pmf;
            pmf *= f64::from(n - i) / f64::from(i + 1) * p / (1.0 - p);
        }
        1.0 - below
    }

    /// The sample is the bound's calibration (the oracle's second door: a threshold that fits
    /// today's run): a store that waits needs a few spiked requests among those the p99 index
    /// reaches (the 5th slowest GET of 400, the 2nd slowest PUT of 100), and at the PESSIMISTIC
    /// exposure TR29 inferred - 36 of the 400 GETs asked the slow disk, 25 of the 100 PUTs wrote a
    /// batch to it - a spike on half of its I/Os delivers that many in at least 999 runs of 1000.
    /// At the old 2 % it delivered five spiked GETs in about 1 run in 1000.
    #[test]
    fn c4_2_the_sample_is_large_enough_for_the_p99_to_see_a_store_that_waits() {
        let spiked = |n: usize| (n - (n - 1) * 99 / 100) as u32;
        assert_eq!((spiked(TAIL_GETS), spiked(TAIL_PUTS)), (5, 2));
        let rate = 0.5;
        assert!(binom_ge(36, rate, spiked(TAIL_GETS)) >= 0.999);
        assert!(binom_ge(25, rate, spiked(TAIL_PUTS)) >= 0.999);
        assert!(
            binom_ge(36, 0.02, spiked(TAIL_GETS)) < 0.01,
            "at 2 % the same store passed"
        );
        let f: Value = serde_json::from_str(LATENCY_TAIL).unwrap();
        assert_eq!(f["latency"]["spike_per_million"].as_u64(), Some(500_000));
    }

    fn run(priority: Priority, groups: u32, shards: u64) -> RepairRun {
        RepairRun {
            priority,
            groups,
            shards,
        }
    }

    /// REVIEW28 C4-3 (work order W3): the verdict on the order a repair healed its groups in fails an
    /// order in which a group at 5 of 6 was healed before the last group at 4 of 6 - inverted or
    /// interleaved - and a log with runs of one class only; an empty log is unknown, never a pass.
    #[test]
    fn c4_3_repair_priority_fails_an_inverted_or_interleaved_order_and_a_log_that_proves_nothing() {
        use Priority::{Critical as C, Degraded as D};
        assert!(repair_order_verdict(&[run(C, 15, 30), run(D, 33, 33)]).is_ok());
        assert!(repair_order_verdict(&[
            run(C, 15, 30),
            run(D, 33, 33),
            run(Priority::Backfill, 2, 2)
        ])
        .is_ok());
        let inverted = repair_order_verdict(&[run(D, 33, 33), run(C, 15, 30)]).unwrap_err();
        assert!(
            inverted.contains("before the last group at 4 of 6"),
            "{inverted}"
        );
        assert!(
            repair_order_verdict(&[run(C, 3, 6), run(D, 1, 1), run(C, 2, 4)]).is_err(),
            "interleaved: a group at 4 of 6 came after one at 5 of 6"
        );
        assert!(
            repair_order_verdict(&[run(C, 15, 30)]).is_err(),
            "one class proves nothing"
        );
        assert!(repair_order_verdict(&[run(D, 33, 33)]).is_err());
        assert!(repair_order_verdict(&[]).is_err(), "unknown is not a pass");
    }

    /// The whole check through the window of the damage: the order the node reported INSIDE it is
    /// Held when right and Violated when wrong; no report after the damage showed, a report older
    /// than the window, or a damage the node never reported is NotRun, which fails the run and is
    /// never a pass.
    #[test]
    fn c4_3_the_order_check_judges_what_the_node_reported_inside_the_damage_window() {
        use Priority::{Critical as C, Degraded as D};
        let w = Window::in_tests(1_000, 60_000);
        let ms = Millis::new;
        let good = vec![run(C, 2, 4), run(D, 1, 1)];
        let bad = vec![run(D, 1, 1), run(C, 2, 4)];
        let held = repair_order_check(Ok(&w), &[(ms(5_000), good.clone())]).0;
        assert!(matches!(held, Verdict::Held(o) if o.n() == 1), "{held:?}");
        let violated = repair_order_check(Ok(&w), &[(ms(5_000), bad.clone())]).0;
        assert!(matches!(violated, Verdict::Violated(_)), "{violated:?}");
        // the newest report inside the window is the one judged
        let newest = repair_order_check(Ok(&w), &[(ms(2_000), bad), (ms(9_000), good.clone())]).0;
        assert!(
            matches!(newest, Verdict::Held(o) if o.n() == 2),
            "{newest:?}"
        );
        // a report from before the window opened says nothing about the repair after the damage
        assert!(matches!(
            repair_order_check(Ok(&w), &[(ms(500), good.clone())]).0,
            Verdict::NotRun(_)
        ));
        assert!(matches!(
            repair_order_check(Ok(&w), &[]).0,
            Verdict::NotRun(_)
        ));
        let never = "no PGs at 4 of 6".to_string();
        assert!(matches!(
            repair_order_check(Err(&never), &[(ms(5_000), good)]).0,
            Verdict::NotRun(_)
        ));
    }

    #[test]
    fn every_disk_fault_of_the_catalogue_parses_as_a_disk_fault() {
        for s in CATALOGUE {
            if let Body::Disks { fault, .. } = s.body {
                let parsed: Result<azinit::s3d::store::DiskFault, _> = serde_json::from_str(fault);
                assert!(parsed.is_ok(), "{}: {fault}: {parsed:?}", s.name);
            }
        }
    }

    /// TESTROUND29 T12 repair-priority: the load wrote chunks across the kill; a chunk a writer
    /// put within YOUNG_SECS of the failure with a shard on a dead disk is in flight - not
    /// repaired before its writer's bound, in the pass-start histogram only from the digests - so
    /// the count of PGs at 5 of 6 fell (41 to 3) with PGs counted at 4 of 6. The order is judged
    /// on the seed alone; the load starts after.
    #[test]
    fn testround29_repair_priority_judges_the_order_before_any_load_writes() {
        let src = include_str!("chaos_v1.rs");
        let body = src
            .split("\nasync fn repair_priority(")
            .nth(1)
            .and_then(|s| s.split("\nasync fn ").next())
            .expect("repair_priority's source");
        let at = |needle: &str| {
            body.find(needle)
                .unwrap_or_else(|| panic!("`{needle}` is not in repair_priority"))
        };
        assert_eq!(body.matches("r.cx.load(").count(), 1);
        assert!(at("kill_disks(r, suite, 2)") < at("while PGs wait at 4 of 6"));
        assert!(
            at("while PGs wait at 4 of 6") < at("r.cx.load("),
            "the load starts once the order is judged"
        );
    }

    /// TR29-stale-disk-returns-strays (TESTROUND29 stale-disk-returns, "4 shards of the deleted objects
    /// still on azlin-data9"): the node takes a stray copy off a disk without a tombstone, by marking
    /// its needle void; the bytes stay in the volume, the shard is gone. `live_shards` counted such a
    /// needle as live, for the disk the node had emptied of them within seconds. A tombstone kills its
    /// shard; a void needle never held one; a needle with neither mark is still counted.
    #[test]
    fn testround29_a_needle_marked_void_is_no_live_shard() {
        use azlin_proto::needle::{block_hashes, FLAG_TOMBSTONE};
        let disk = tempfile::tempdir().unwrap();
        let dir = shard_volume::shard_dir(disk.path());
        let mut vol = shard_volume::Volume::create(&dir, 1, 1 << 20, false).unwrap();
        let payload = vec![9u8; 100];
        let header = |n: u8| ShardHeader {
            flags: 0,
            pos: n,
            k: 4,
            m: 2,
            len: payload.len() as u32,
            bucket: 1,
            chunk: [n; 16],
            chunk_len: 400,
            epoch: 1,
            pg: u32::from(n),
            written_at: 0,
            blake3: *blake3::hash(&payload).as_bytes(),
            chunk_blake3: [n; 32],
        };
        let mut at = Vec::new();
        for n in 0..3u8 {
            let h = header(n);
            at.push((
                vol.append(&h, &block_hashes(&payload), &payload).unwrap(),
                h,
            ));
        }
        // shard 2 is deleted by a tombstone, as the garbage collection deletes
        let dead = ShardHeader {
            flags: FLAG_TOMBSTONE,
            len: 0,
            chunk_len: 0,
            chunk_blake3: [0; 32],
            ..at[2].1.clone()
        };
        vol.append(&dead, &[], &[]).unwrap();
        vol.sync().unwrap();
        // shard 1 is taken out as a stray: its needle is voided in place
        let volume = shard_volume::volume_path(&dir, 1);
        shard_volume::void_needle(
            &azinit::s3d::store::Faults::default(),
            "harness",
            &volume,
            at[1].0,
            &at[1].1,
        )
        .unwrap();
        let live: Vec<u8> = live_shards(disk.path())
            .unwrap()
            .iter()
            .map(|h| h.pos)
            .collect();
        assert_eq!(live, vec![0], "only shard 0 is live");
        // all three needles are still in the volume: the oracle reads headers, not the index
        assert_eq!(needles(disk.path()).unwrap().len(), 4);
    }

    /// TESTROUND29 upgrade-in-maintenance ("never seen in maintenance: [3] (seen: {1, 2})"): the other
    /// servers learn a server's maintenance flag on their next liveness look, and the chaos stack
    /// restarts a flagged server `DEV_DRAIN_SECS` and the 2 s the drain adds after it raised the
    /// flag. With a look every 10 s a peer's look fell into that window by chance; a dev build looks
    /// more often than the window is long, and a release keeps its drain many looks long.
    #[test]
    fn testround29_a_peers_liveness_look_falls_inside_a_dev_servers_maintenance_window() {
        use azinit::s3d::{BuildKind, Intervals};
        let window = dev::DEV_DRAIN_SECS.get() + 2;
        let look = Intervals::of(BuildKind::Dev).liveness;
        assert!(
            look < window,
            "a peer looks every {look} s, the flag stands {window} s before the restart"
        );
        let release = Intervals::of(BuildKind::Release);
        assert!(
            release.liveness * 3 <= release.drain,
            "production: the drain holds several looks"
        );
    }

    /// REVIEW28 P2-7 (dc-down-substitutes): the oracle's reading of the newest `block_stats` stamp after
    /// the nodes' clocks moved 330 s on. A stamp of the node's clock is a row from the future (the jump
    /// made one); a row of the database's clock since the jump is fresh; an older row, or none, is a
    /// row still to come.
    #[test]
    fn p2_7_the_block_stats_oracle_tells_a_row_from_the_future_from_a_fresh_one() {
        let now = 1_790_000_000;
        let jumped = now - 20;
        assert_eq!(
            block_stats_stamp(Some(now + 330), now, jumped),
            StampCheck::Future(330)
        );
        assert_eq!(
            block_stats_stamp(Some(now - 5), now, jumped),
            StampCheck::Fresh(now - 5)
        );
        assert_eq!(
            block_stats_stamp(Some(now + STAMP_AHEAD_OK), now, jumped),
            StampCheck::Fresh(now + STAMP_AHEAD_OK),
            "a round trip ahead is no jump"
        );
        assert_eq!(
            block_stats_stamp(Some(jumped - 1), now, jumped),
            StampCheck::Waiting
        );
        assert_eq!(block_stats_stamp(None, now, jumped), StampCheck::Waiting);
    }
}
