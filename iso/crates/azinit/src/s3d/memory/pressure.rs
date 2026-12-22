//! The pressure guard: the object cache gives memory back before the machine runs short.
//!
//! Every [`EVERY`] the guard looks at `MemAvailable` and, where the kernel has PSI, at
//! `/proc/pressure/memory` (the share of the last 10 s in which some task waited for memory).
//! Tight memory stops the cache from admitting and from growing; critical memory halves it at
//! each look until the pressure is gone. The cache returns to its budget only with room to
//! spare, so it does not flap at the threshold. The page cache needs none of this: the kernel
//! reclaims it on its own, but it cannot reclaim the object cache, which is s3d's heap.

use std::sync::Mutex;
use std::time::Duration;

use super::cache::ObjectCache;

/// How often the guard looks.
pub const EVERY: Duration = Duration::from_secs(2);
/// PSI `some avg10` (percent) from which memory counts as tight: tasks already wait for
/// reclaim now and then.
const PSI_TIGHT: f64 = 2.0;
/// From which it is critical: a tenth of the time some task waits.
const PSI_CRITICAL: f64 = 10.0;

/// One look at the machine's memory.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct Sample {
    /// `MemAvailable` in bytes; none where `/proc/meminfo` cannot be read (macOS dev nodes).
    pub available: Option<u64>,
    /// PSI's memory `some avg10` in percent; none without PSI in the kernel.
    pub some_avg10: Option<f64>,
}

/// Where samples come from: the kernel, or a test's script.
pub trait Source: Send + Sync {
    fn sample(&self) -> Sample;
}

/// The kernel's `/proc/meminfo` and `/proc/pressure/memory`.
pub struct Proc;

impl Source for Proc {
    fn sample(&self) -> Sample {
        Sample {
            available: std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|s| crate::s3d::s3::limits::parse_meminfo(&s, "MemAvailable")),
            some_avg10: std::fs::read_to_string("/proc/pressure/memory")
                .ok()
                .and_then(|s| parse_psi_some_avg10(&s)),
        }
    }
}

/// `some avg10=1.23 avg60=0.50 avg300=0.10 total=12345` (the first line of a PSI file): 1.23.
pub fn parse_psi_some_avg10(psi: &str) -> Option<f64> {
    psi.lines()
        .find(|l| l.starts_with("some "))?
        .split_whitespace()
        .find_map(|f| f.strip_prefix("avg10="))?
        .parse()
        .ok()
}

/// How short the machine is of memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Room enough: the cache admits and may fill its budget.
    Normal,
    /// Getting short: the cache admits nothing and does not grow.
    Tight,
    /// Short: the cache sheds half its bytes at each look.
    Critical,
}

/// The level a sample shows, given the level before it and the `MemAvailable` floor. Critical
/// below the floor or at [`PSI_CRITICAL`]; tight below twice the floor or at [`PSI_TIGHT`]; from
/// tight or critical back to normal only from three times the floor and half of [`PSI_TIGHT`]. A
/// sample without either number shows normal: nothing to go by.
pub fn level(s: Sample, floor: u64, was: Level) -> Level {
    let below = |times: u64| s.available.is_some_and(|a| a < floor.saturating_mul(times));
    let psi_at = |p: f64| s.some_avg10.is_some_and(|v| v >= p);
    if below(1) || psi_at(PSI_CRITICAL) {
        return Level::Critical;
    }
    if below(2) || psi_at(PSI_TIGHT) {
        return Level::Tight;
    }
    if was != Level::Normal && (below(3) || psi_at(PSI_TIGHT / 2.0)) {
        return Level::Tight;
    }
    Level::Normal
}

/// The guard's state, for the status.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
struct Seen {
    level: Level,
    sample: Sample,
    /// Looks that found the memory tight or critical since start.
    pressured: u64,
}

/// The pressure guard of one cache.
pub struct Guard {
    /// The `MemAvailable` floor from the budget.
    floor: u64,
    seen: Mutex<Seen>,
}

impl Guard {
    pub fn new(floor: u64) -> Guard {
        Guard {
            floor,
            seen: Mutex::new(Seen {
                level: Level::Normal,
                sample: Sample::default(),
                pressured: 0,
            }),
        }
    }

    /// One look: samples `source`, then sets the cache's admission and limit for the level.
    pub fn tick(&self, source: &dyn Source, cache: &ObjectCache) -> Level {
        let sample = source.sample();
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        let was = seen.level;
        let now = level(sample, self.floor, was);
        seen.level = now;
        seen.sample = sample;
        if now != Level::Normal {
            seen.pressured += 1;
        }
        drop(seen);
        match now {
            Level::Normal => {
                cache.set_limit(cache.budget());
                cache.set_admit(true);
            }
            Level::Tight => {
                cache.set_admit(false);
                cache.set_limit(cache.limit().min(cache.bytes().get()));
            }
            Level::Critical => {
                cache.set_admit(false);
                cache.set_limit(cache.bytes().get() / 2);
            }
        }
        if now != was {
            log::warn!(target: "azlin::memory", "memory {now:?} (MemAvailable {:?} MiB, PSI some avg10 {:?}): the object cache holds {} MiB, limit {} MiB, admitting {}", sample.available.map(|a| a >> 20), sample.some_avg10, cache.bytes().get() >> 20, cache.limit() >> 20, cache.admitting());
        }
        now
    }

    /// The level, the last sample and the count of pressured looks, for `/admin/status`.
    pub fn json(&self) -> serde_json::Value {
        let seen = *self.seen.lock().unwrap_or_else(|p| p.into_inner());
        serde_json::json!({
            "level": seen.level,
            "mem_available": seen.sample.available,
            "psi_some_avg10": seen.sample.some_avg10,
            "pressured_looks": seen.pressured,
            "available_floor": self.floor,
        })
    }
}

/// The node's guard loop: one look every [`EVERY`] for as long as s3d runs. A cache without a
/// budget has nothing to give back.
pub async fn run(node: std::sync::Arc<crate::s3d::Node>) {
    if node.cache.budget() == 0 {
        return;
    }
    loop {
        node.pressure.tick(&Proc, &node.cache);
        tokio::time::sleep(EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use azlin_proto::raft::ChunkRef;
    use bytes::Bytes;

    use super::*;
    use crate::s3d::memory::cache::{Reader, BLOCK, ENTRY_OVERHEAD};

    const MIB: u64 = 1 << 20;

    /// Samples from a script, the last one repeated.
    struct Script(Mutex<VecDeque<Sample>>);

    impl Script {
        fn new(s: &[Sample]) -> Script {
            Script(Mutex::new(s.iter().copied().collect()))
        }
    }

    impl Source for Script {
        fn sample(&self) -> Sample {
            let mut q = self.0.lock().unwrap();
            if q.len() > 1 {
                q.pop_front().unwrap()
            } else {
                *q.front().unwrap()
            }
        }
    }

    fn avail(mib: u64) -> Sample {
        Sample {
            available: Some(mib * MIB),
            some_avg10: None,
        }
    }

    async fn fill(cache: &ObjectCache, id: u8) {
        let v = Bytes::from(vec![id; 4 << 20]);
        let c = ChunkRef::placed([id; 16], v.len() as u32, *blake3::hash(&v).as_bytes(), 1);
        let reader = Reader::Client {
            bucket: "b".into(),
            key: format!("k{id}"),
        };
        cache
            .read_through(&c, 0, v.len(), &reader, false, |f, l| {
                std::future::ready(Ok(v.slice(f..f + l)))
            })
            .await
            .unwrap();
    }

    #[test]
    fn psi_and_meminfo_are_read_as_the_kernel_writes_them() {
        let psi = "some avg10=12.34 avg60=3.00 avg300=1.00 total=123456\nfull avg10=5.00 avg60=1.00 avg300=0.50 total=6543\n";
        assert_eq!(parse_psi_some_avg10(psi), Some(12.34));
        assert_eq!(parse_psi_some_avg10("full avg10=5.00\n"), None);
        let meminfo =
            "MemTotal:       65536000 kB\nMemFree:         1000 kB\nMemAvailable:   2048000 kB\n";
        assert_eq!(
            crate::s3d::s3::limits::parse_meminfo(meminfo, "MemAvailable"),
            Some(2048000 * 1024)
        );
        assert_eq!(
            crate::s3d::s3::limits::parse_meminfo(meminfo, "MemTotal"),
            Some(65536000 * 1024)
        );
        assert_eq!(crate::s3d::s3::limits::parse_meminfo(meminfo, "Mem"), None);
    }

    #[test]
    fn the_level_follows_mem_available_and_psi_and_comes_back_only_with_room_to_spare() {
        let floor = 256 * MIB;
        assert_eq!(level(avail(4096), floor, Level::Normal), Level::Normal);
        assert_eq!(level(avail(500), floor, Level::Normal), Level::Tight);
        assert_eq!(level(avail(200), floor, Level::Normal), Level::Critical);
        assert_eq!(
            level(avail(700), floor, Level::Tight),
            Level::Tight,
            "under three floors"
        );
        assert_eq!(level(avail(800), floor, Level::Tight), Level::Normal);
        let psi = |p: f64| Sample {
            available: Some(64 << 30),
            some_avg10: Some(p),
        };
        assert_eq!(level(psi(0.5), floor, Level::Normal), Level::Normal);
        assert_eq!(level(psi(3.0), floor, Level::Normal), Level::Tight);
        assert_eq!(level(psi(25.0), floor, Level::Normal), Level::Critical);
        assert_eq!(level(psi(1.5), floor, Level::Critical), Level::Tight);
        assert_eq!(level(psi(0.2), floor, Level::Critical), Level::Normal);
        assert_eq!(
            level(Sample::default(), floor, Level::Critical),
            Level::Normal,
            "nothing to go by"
        );
    }

    #[tokio::test]
    async fn under_simulated_pressure_the_cache_stops_admitting_sheds_half_per_look_and_recovers() {
        // room for one 4 MiB chunk's 64 blocks
        let budget = 64 * (BLOCK as u64 + ENTRY_OVERHEAD);
        let cache = ObjectCache::new(budget);
        fill(&cache, 1).await;
        assert_eq!(cache.bytes().get(), budget);
        let floor = 256 * MIB;
        let guard = Guard::new(floor);
        let script = Script::new(&[
            avail(100),  // critical
            avail(100),  // critical again
            avail(400),  // tight
            avail(700),  // still tight: under three floors
            avail(4096), // normal
        ]);
        assert_eq!(guard.tick(&script, &cache), Level::Critical);
        assert!(cache.bytes().get() <= budget / 2, "{}", cache.bytes().get());
        assert!(!cache.admitting());
        fill(&cache, 3).await;
        assert!(
            cache.bytes().get() <= budget / 2,
            "nothing admitted under pressure"
        );
        assert_eq!(guard.tick(&script, &cache), Level::Critical);
        assert!(cache.bytes().get() <= budget / 4, "{}", cache.bytes().get());
        let held = cache.bytes().get();
        assert_eq!(guard.tick(&script, &cache), Level::Tight);
        assert_eq!(cache.bytes().get(), held, "tight keeps what is there");
        assert!(cache.limit() <= held, "and does not grow");
        assert_eq!(guard.tick(&script, &cache), Level::Tight);
        assert_eq!(guard.tick(&script, &cache), Level::Normal);
        assert!(cache.admitting());
        assert_eq!(cache.limit(), budget);
        fill(&cache, 4).await;
        assert!(cache.bytes().get() > held, "admitting again");
        let j = guard.json();
        assert_eq!(j["level"], "normal");
        assert_eq!(j["pressured_looks"], 4);
    }

    #[test]
    fn a_machine_without_proc_reads_nothing_and_the_cache_stays_as_it_is() {
        let cache = ObjectCache::new(64 * MIB);
        let guard = Guard::new(256 * MIB);
        let script = Script::new(&[Sample::default()]);
        assert_eq!(guard.tick(&script, &cache), Level::Normal);
        assert!(cache.admitting());
        assert_eq!(cache.limit(), 64 * MIB);
    }
}
