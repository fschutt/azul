//! The memory budget: one split of `MemTotal`, computed once at start.
//!
//! First comes the reserve: what the kernel and s3d itself may need at their peak (the kernel's
//! free-page floor, connections, the erasure-coding work, each disk's reader buffers and write
//! queue, the bodies of the requests in flight). What is left is the free budget. A small share of
//! it goes to the SQLite page caches of the data disks' indexes, half of the rest (by default) to
//! the object cache, and the remainder stays for the kernel's page cache. Only the object cache is
//! memory s3d holds on to; the reserve and the headroom serve as page cache while they are not
//! needed, and [`super::pressure`] shrinks the object cache when they are.

use azlin_proto::node_toml::MemoryToml;
use azlin_proto::placement::{DATA_SHARDS, SHARDS};
use azlin_proto::raft::CHUNK_SIZE;
use azlin_proto::units::ByteSize;

use crate::s3d::datapath::CHUNKS_IN_FLIGHT;
use crate::s3d::s3::limits;
use crate::s3d::store::shard::reader::{ReadConfig, MAX_RUN};
use crate::s3d::store::shard::ShardConfig;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// The kernel, init and s3d before any request: slab, sockets, Raft, the metadata database's
/// caches.
const OS_BASE: u64 = 512 * MIB;
/// Plus 1/32 of the RAM for what grows with it: page tables, the inode and dentry caches.
const OS_SHARE: u64 = 32;
/// What one open connection holds: hyper's and rustls's buffers.
const CONNECTION_BYTES: u64 = 64 * 1024;
/// The placement groups' heals (four at a time), the scrub and the compaction: each holds a few
/// chunks with their shards.
const EC_WORK_BYTES: u64 = 256 * MIB;
/// A chunk's shards, parity included.
const CHUNK_SHARDS_BYTES: u64 = (CHUNK_SIZE.to_usize() * SHARDS / DATA_SHARDS) as u64;
/// One PUT at its peak: the body's 4 MiB buffer and each chunk in flight with its shards.
const WRITE_PEAK: u64 = CHUNK_SIZE.to_usize() as u64
    + CHUNKS_IN_FLIGHT as u64 * (CHUNK_SIZE.to_usize() as u64 + CHUNK_SHARDS_BYTES);
/// One GET at its peak: each chunk in flight with the shards a degraded decode reads, and the
/// chunks waiting in the stream's channel.
const READ_PEAK: u64 =
    CHUNKS_IN_FLIGHT as u64 * (2 * CHUNK_SIZE.to_usize() as u64 + CHUNK_SHARDS_BYTES);
/// SQLite connections one data disk's index may have open at once: the store's, a scrub's and a
/// compaction's. Each gets the per-connection page cache.
const INDEX_CONNECTIONS_PER_DISK: u64 = 3;
/// The index caches' share of the free budget, in percent. It holds every interior page of a
/// 20 TB disk's index and its hot leaves; the kernel's page cache keeps the rest of the file.
const INDEX_SHARE_PERCENT: u64 = 5;
/// The smallest per-connection index cache: what every disk had before the budget.
const INDEX_MIN_KIB: u64 = 16 * 1024;
/// The largest: beyond it a lookup gains nothing the page cache does not give.
const INDEX_MAX_KIB: u64 = 256 * 1024;
/// The object cache's default share of the free budget (after the index caches), in percent.
const OBJECT_PERCENT: u8 = 50;
/// The highest share node.toml may give it: the page cache always keeps some headroom.
const OBJECT_PERCENT_MAX: u8 = 90;
/// A small machine (a 4 GB VM) whose reserve takes everything still keeps 1/32 of its RAM as
/// object cache, borrowed from the reserve; the pressure guard gives it back under load.
const SMALL_MACHINE_SHARE: u64 = 32;
/// Below this an object cache is not worth its bookkeeping: off.
const OBJECT_MIN: u64 = 64 * MIB;
/// In process mode several nodes share one machine, so none of them may size itself from the
/// whole RAM: each keeps at most this much.
const SHARED_OBJECT_MAX: u64 = 128 * MIB;

/// The kernel's free-page floor (`vm.min_freekbytes`, set by init) for `mem_total` bytes of RAM:
/// 1/256 of it, between 8 MiB and 1 GiB. Network receive buffers are allocated in interrupt
/// context, where nothing can be reclaimed; at 10 Gbit a burst needs this much ready.
pub fn min_free_bytes(mem_total: u64) -> azlin_proto::units::ByteSize {
    azlin_proto::units::ByteSize::new((mem_total / 256).clamp(8 * MIB, GIB))
}

/// The machine the budget is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    /// `MemTotal` in bytes.
    pub mem_total: u64,
    /// The data disks s3d opened: each brings reader buffers, a write queue and an index.
    pub disks: usize,
    /// Several nodes share this machine (process mode): each keeps a small object cache.
    pub shared: bool,
}

/// What the reserve holds, each part in bytes, for the status and the log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Reserve {
    /// The kernel, init and s3d's base: [`OS_BASE`] plus 1/32 of the RAM.
    pub os: u64,
    /// The kernel's free-page floor ([`min_free_bytes`]).
    pub min_free: u64,
    /// Every S3 and cluster connection's buffers.
    pub connections: u64,
    /// The heals', the scrub's and the compaction's chunks and shards.
    pub ec_work: u64,
    /// One read buffer of [`MAX_RUN`] per reader thread per disk.
    pub disk_readers: u64,
    /// The bytes each disk's write queue may hold.
    pub disk_write_queues: u64,
    /// The PUT bodies the node admits at once ([`limits::write_slots`]), each at its peak.
    pub writes: u64,
    /// As many GET streams, each at its peak.
    pub reads: u64,
}

impl Reserve {
    fn of(m: Machine) -> Reserve {
        let disks = m.disks.max(1) as u64;
        let slots = limits::write_slots(m.mem_total) as u64;
        let read = ReadConfig::default();
        Reserve {
            os: OS_BASE + m.mem_total / OS_SHARE,
            min_free: min_free_bytes(m.mem_total).get(),
            connections: (limits::MAX_CONNECTIONS + crate::s3d::cluster::MAX_CONNECTIONS) as u64
                * CONNECTION_BYTES,
            ec_work: EC_WORK_BYTES,
            disk_readers: disks * read.threads.max(1) as u64 * MAX_RUN,
            disk_write_queues: disks * ShardConfig::default().queue_bytes,
            writes: slots * WRITE_PEAK,
            reads: slots * READ_PEAK,
        }
    }

    /// All parts together.
    pub fn total(&self) -> u64 {
        [
            self.os,
            self.min_free,
            self.connections,
            self.ec_work,
            self.disk_readers,
            self.disk_write_queues,
            self.writes,
            self.reads,
        ]
        .iter()
        .fold(0u64, |a, b| a.saturating_add(*b))
    }
}

/// The node's memory budget, in bytes unless named otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Budget {
    /// `MemTotal`.
    pub mem_total: u64,
    /// The data disks it was computed for.
    pub disks: usize,
    /// The computed reserve, part by part.
    pub reserve: Reserve,
    /// The reserve in use: the computed one, or node.toml's `reserve_bytes`; at most `mem_total`.
    pub reserve_total: u64,
    /// `mem_total` less the reserve: what the caches share.
    pub free: u64,
    /// SQLite's page cache per index connection, in KiB (`IndexConfig::cache_kib`).
    pub index_cache_kib: u32,
    /// What the index caches may take together: every disk's connections at `index_cache_kib`.
    pub index_total: u64,
    /// The object cache's limit; 0 is off.
    pub object_cache: u64,
    /// What the page cache keeps beyond the reserve: the free budget less the two caches.
    pub page_cache: u64,
    /// The `MemAvailable` floor of the pressure guard.
    pub available_floor: u64,
}

impl Budget {
    /// The budget for `m` with node.toml's overrides.
    pub fn compute(m: Machine, cfg: &MemoryToml) -> Budget {
        let mem = m.mem_total;
        let reserve = Reserve::of(m);
        let reserve_total = cfg
            .reserve_bytes
            .map(ByteSize::get)
            .unwrap_or_else(|| reserve.total())
            .min(mem);
        let free = mem - reserve_total;
        let connections = m.disks.max(1) as u64 * INDEX_CONNECTIONS_PER_DISK;
        let index_kib = match cfg.index_cache_mib {
            Some(mib) => u64::from(mib) * 1024,
            None => (free / 100 * INDEX_SHARE_PERCENT / connections / 1024)
                .clamp(INDEX_MIN_KIB, INDEX_MAX_KIB),
        };
        let index_cache_kib = u32::try_from(index_kib).unwrap_or(u32::MAX);
        let index_total = u64::from(index_cache_kib) * 1024 * connections;
        let percent = u64::from(
            cfg.object_cache_percent
                .unwrap_or(OBJECT_PERCENT)
                .min(OBJECT_PERCENT_MAX),
        );
        let object_cache = match cfg.object_cache_bytes.map(ByteSize::get) {
            Some(b) => b,
            None => {
                let share = free.saturating_sub(index_total) / 100 * percent;
                let b = share.max(mem / SMALL_MACHINE_SHARE);
                let b = if m.shared {
                    b.min(SHARED_OBJECT_MAX)
                } else {
                    b
                };
                if b < OBJECT_MIN {
                    0
                } else {
                    b
                }
            }
        };
        Budget {
            mem_total: mem,
            disks: m.disks,
            reserve,
            reserve_total,
            free,
            index_cache_kib,
            index_total,
            object_cache,
            page_cache: free
                .saturating_sub(index_total)
                .saturating_sub(object_cache),
            available_floor: cfg
                .available_floor_bytes
                .map(ByteSize::get)
                .unwrap_or_else(|| (mem / 32).max(256 * MIB)),
        }
    }

    /// The budget for this machine: its `MemTotal`, `disks` data disks, and process mode (s3d
    /// not under the image's init) as a shared machine.
    pub fn for_this_machine(disks: usize, cfg: &MemoryToml) -> Budget {
        Budget::compute(
            Machine {
                mem_total: limits::mem_total(),
                disks,
                shared: crate::s3d::platform::Platform::current().is_process(),
            },
            cfg,
        )
    }

    /// One line for the start log, in MiB.
    pub fn log_line(&self) -> String {
        format!(
            "memory budget: {} MiB total, {} MiB reserved, object cache {} MiB, index cache {} MiB per connection ({} MiB for {} disks), page cache headroom {} MiB, MemAvailable floor {} MiB",
            self.mem_total / MIB,
            self.reserve_total / MIB,
            self.object_cache / MIB,
            self.index_cache_kib / 1024,
            self.index_total / MIB,
            self.disks,
            self.page_cache / MIB,
            self.available_floor / MIB,
        )
    }

    /// The budget for `/admin/status`.
    pub fn json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget(gib: u64, disks: usize) -> Budget {
        Budget::compute(
            Machine {
                mem_total: gib * GIB,
                disks,
                shared: false,
            },
            &MemoryToml::default(),
        )
    }

    fn adds_up(b: &Budget) {
        assert_eq!(b.reserve_total + b.free, b.mem_total, "{b:?}");
        assert_eq!(
            b.reserve_total,
            b.reserve.total(),
            "no override: the computed reserve"
        );
    }

    #[test]
    fn a_64_gib_server_with_twelve_disks_keeps_about_a_third_of_its_ram_as_object_cache() {
        let b = budget(64, 12);
        adds_up(&b);
        // the reserve: the kernel's 2.5 GiB, 256 MiB free-page floor, 12 disks' queues and
        // buffers, and 256 PUTs and 256 GETs at their peak
        assert_eq!(b.reserve.os, 512 * MIB + 2 * GIB);
        assert_eq!(b.reserve.min_free, 256 * MIB);
        assert_eq!(b.reserve.disk_write_queues, 12 * 64 * MIB);
        assert_eq!(b.reserve.disk_readers, 12 * 4 * MAX_RUN);
        assert_eq!(b.reserve.writes, 256 * 24 * MIB);
        assert_eq!(b.reserve.reads, 256 * 28 * MIB);
        assert!(b.reserve_total < 18 * GIB, "{}", b.reserve_total / MIB);
        // the free budget: 5 % to 36 index connections, half of the rest to the object cache
        assert_eq!(b.index_cache_kib as u64, b.free / 100 * 5 / 36 / 1024);
        assert!(
            (60 * 1024..80 * 1024).contains(&b.index_cache_kib),
            "{}",
            b.index_cache_kib
        );
        assert!(
            (21 * GIB..24 * GIB).contains(&b.object_cache),
            "{} MiB",
            b.object_cache / MIB
        );
        assert!(
            b.page_cache >= b.object_cache - GIB,
            "the page cache keeps as much"
        );
        assert_eq!(b.index_total + b.object_cache + b.page_cache, b.free);
        assert_eq!(b.available_floor, 2 * GIB);
    }

    #[test]
    fn a_128_gib_server_gives_the_extra_64_gib_to_the_caches_not_the_reserve() {
        let small = budget(64, 12);
        let b = budget(128, 12);
        adds_up(&b);
        // the write slots stop at 256, so only the kernel's share and the floor grow
        assert_eq!(b.reserve.writes, small.reserve.writes);
        assert_eq!(b.reserve.min_free, 512 * MIB);
        assert!(b.reserve_total < 20 * GIB, "{}", b.reserve_total / MIB);
        assert!(
            (50 * GIB..54 * GIB).contains(&b.object_cache),
            "{} MiB",
            b.object_cache / MIB
        );
        assert!(
            (150 * 1024..200 * 1024).contains(&b.index_cache_kib),
            "{}",
            b.index_cache_kib
        );
        assert_eq!(b.index_total + b.object_cache + b.page_cache, b.free);
    }

    #[test]
    fn a_4_gib_vm_keeps_a_small_object_cache_and_the_index_cache_it_always_had() {
        let b = budget(4, 3);
        // the reserve's peaks take all of a small machine
        assert_eq!(b.free, 0, "{:?}", b.reserve);
        assert_eq!(b.reserve_total, 4 * GIB);
        assert_eq!(b.index_cache_kib, 16 * 1024, "never below the old default");
        assert_eq!(
            b.object_cache,
            128 * MIB,
            "1/32 of the RAM, borrowed from the reserve"
        );
        assert_eq!(b.page_cache, 0);
        assert_eq!(b.available_floor, 256 * MIB);
    }

    #[test]
    fn nodes_sharing_a_machine_in_process_mode_keep_a_small_cache_each() {
        let b = Budget::compute(
            Machine {
                mem_total: 64 * GIB,
                disks: 3,
                shared: true,
            },
            &MemoryToml::default(),
        );
        assert_eq!(b.object_cache, 128 * MIB);
    }

    #[test]
    fn node_toml_overrides_the_object_cache_the_index_cache_the_reserve_and_the_floor() {
        let m = Machine {
            mem_total: 64 * GIB,
            disks: 12,
            shared: false,
        };
        let off = Budget::compute(
            m,
            &MemoryToml {
                object_cache_bytes: Some(ByteSize::ZERO),
                ..Default::default()
            },
        );
        assert_eq!(off.object_cache, 0, "0 turns the cache off");
        let set = Budget::compute(
            m,
            &MemoryToml {
                object_cache_bytes: Some(ByteSize::new(10 * GIB)),
                index_cache_mib: Some(100),
                reserve_bytes: Some(ByteSize::new(8 * GIB)),
                available_floor_bytes: Some(ByteSize::new(GIB)),
                ..Default::default()
            },
        );
        assert_eq!(set.object_cache, 10 * GIB);
        assert_eq!(set.index_cache_kib, 100 * 1024);
        assert_eq!(set.reserve_total, 8 * GIB);
        assert_eq!(set.free, 56 * GIB);
        assert_eq!(set.available_floor, GIB);
        let greedy = Budget::compute(
            m,
            &MemoryToml {
                object_cache_percent: Some(100),
                ..Default::default()
            },
        );
        let at90 = Budget::compute(
            m,
            &MemoryToml {
                object_cache_percent: Some(90),
                ..Default::default()
            },
        );
        assert_eq!(greedy.object_cache, at90.object_cache, "capped at 90 %");
        assert!(greedy.page_cache > 0, "the page cache keeps headroom");
        let huge = Budget::compute(
            m,
            &MemoryToml {
                reserve_bytes: Some(ByteSize::new(u64::MAX)),
                ..Default::default()
            },
        );
        assert_eq!(
            huge.reserve_total, m.mem_total,
            "a reserve beyond the RAM is the RAM"
        );
    }

    #[test]
    fn the_free_page_floor_grows_with_the_ram_between_8_mib_and_1_gib() {
        assert_eq!(min_free_bytes(GIB).get(), 8 * MIB);
        assert_eq!(min_free_bytes(4 * GIB).get(), 16 * MIB);
        assert_eq!(min_free_bytes(64 * GIB).get(), 256 * MIB);
        assert_eq!(min_free_bytes(128 * GIB).get(), 512 * MIB);
        assert_eq!(min_free_bytes(1024 * GIB).get(), GIB);
    }
}
