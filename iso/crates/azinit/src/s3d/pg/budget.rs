//! What background work may take: each disk's time and the server's link, as token buckets
//! ([`azlin_proto::pghealth::TimeBucket`]) at half the time while users are active and 90 % when
//! they are idle. A read or write of the engine first asks its bucket how long to wait, so a
//! rebuild never takes a disk away from the users who read from it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use azlin_proto::pghealth::{DiskSpeed, TimeBucket, ACTIVE_SHARE_PERMILLE, IDLE_SHARE_PERMILLE};
use azlin_proto::placement::DiskId;
use azlin_proto::units::ByteSize;

/// A bucket holds at most this much time, so a short job after a quiet spell starts at once
/// but a long one cannot take more than its share for long.
const BURST_US: u64 = 1_000_000;
/// Background traffic may use half of the server's link.
pub const LINK_SHARE_PERMILLE: u32 = 500;
/// The link a server is assumed to have until told otherwise: 10 Gbit/s.
pub const LINK_BYTES_PER_SEC: u64 = 1_250_000_000;

pub struct Budgets {
    /// One bucket per disk the engine touched; a disk the map no longer lists keeps its small
    /// entry until the node restarts (at most the map's disk count).
    disks: Mutex<HashMap<DiskId, TimeBucket>>,
    /// The server's link, for shards read from or written to other servers.
    link: Mutex<TimeBucket>,
    /// What a disk can do: the HDD defaults until burn-in numbers reach the engine.
    disk_speed: DiskSpeed,
    link_speed: DiskSpeed,
    /// Background work's share of a disk's time now, per mille (set by the run loop from the
    /// users' requests).
    share: AtomicU32,
    /// The clock the buckets count in.
    start: Instant,
    /// Nothing waits (tests, and work on a disk out of service, which owns the disk).
    unlimited: bool,
}

impl Budgets {
    pub fn new(disk_speed: DiskSpeed, link_bytes_per_sec: u64) -> Budgets {
        Budgets {
            disks: Mutex::new(HashMap::new()),
            link: Mutex::new(TimeBucket::new(BURST_US)),
            disk_speed,
            link_speed: DiskSpeed::link(link_bytes_per_sec),
            share: AtomicU32::new(ACTIVE_SHARE_PERMILLE),
            start: Instant::now(),
            unlimited: false,
        }
    }

    /// Budgets that never make anyone wait.
    pub fn unlimited() -> Budgets {
        Budgets {
            unlimited: true,
            ..Budgets::new(DiskSpeed::HDD, LINK_BYTES_PER_SEC)
        }
    }

    /// Users are active (half the disks' time for background work) or idle (90 %).
    pub fn set_active(&self, active: bool) {
        let share = if active {
            ACTIVE_SHARE_PERMILLE
        } else {
            IDLE_SHARE_PERMILLE
        };
        self.share.store(share, Ordering::Relaxed);
    }

    /// Users are active: background work gets half the disks' time.
    pub fn active(&self) -> bool {
        self.share.load(Ordering::Relaxed) == ACTIVE_SHARE_PERMILLE
    }

    fn now_us(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    /// How long work of `bytes` and `seeks` on `disk` must wait first; it is charged now.
    pub fn disk_wait(&self, disk: DiskId, bytes: ByteSize, seeks: u32) -> Duration {
        if self.unlimited {
            return Duration::ZERO;
        }
        let cost = self.disk_speed.cost_us(bytes, seeks);
        let now = self.now_us();
        let share = self.share.load(Ordering::Relaxed);
        let mut disks = self.disks.lock().unwrap_or_else(|p| p.into_inner());
        let bucket = disks
            .entry(disk)
            .or_insert_with(|| TimeBucket::new(BURST_US));
        Duration::from_micros(bucket.take(now, cost, share))
    }

    /// How long a transfer of `bytes` over the link must wait first; it is charged now.
    pub fn link_wait(&self, bytes: ByteSize) -> Duration {
        if self.unlimited {
            return Duration::ZERO;
        }
        let cost = self.link_speed.cost_us(bytes, 0);
        let now = self.now_us();
        let mut link = self.link.lock().unwrap_or_else(|p| p.into_inner());
        Duration::from_micros(link.take(now, cost, LINK_SHARE_PERMILLE))
    }

    /// Waits for `disk`'s budget (async tasks).
    pub async fn disk(&self, disk: DiskId, bytes: ByteSize, seeks: u32) {
        let wait = self.disk_wait(disk, bytes, seeks);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// Waits for the link's budget (async tasks).
    pub async fn link(&self, bytes: ByteSize) {
        let wait = self.link_wait(bytes);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// Waits for `disk`'s budget on a blocking thread (the scrubs' scans).
    pub fn disk_blocking(&self, disk: DiskId, bytes: ByteSize, seeks: u32) {
        let wait = self.disk_wait(disk, bytes, seeks);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
}
