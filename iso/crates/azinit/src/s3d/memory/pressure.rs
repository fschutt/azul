//! The pressure guard: the object cache gives memory back before the machine runs short.
//!
//! Every [`EVERY`] the guard looks at `MemAvailable` and, where the kernel has PSI, at
//! `/proc/pressure/memory` (the share of the last 10 s in which some task waited for memory).
//! Tight memory stops the cache from admitting and from growing; critical memory halves it at
//! each look until the pressure is gone. The cache returns to its budget only with room to
//! spare, so it does not flap at the threshold. The page cache needs none of this: the kernel
//! reclaims it on its own, but it cannot reclaim the object cache, which is s3d's heap.
//!
//! A guard that cannot read `MemAvailable` does not know whether the machine is short, and it
//! says so ([`Level::Unread`]). The node then begins no new large transfer ([`Guard::begin`]): a
//! download of 2 GiB is sent to another server, one of 100 KiB is still answered, and what
//! already runs goes on to its end. The operator gets the alert `memory-unread`. It is the same
//! before the first look, so a restart does not hide it.

use std::sync::Mutex;
use std::time::Duration;

use azlin_proto::raft::CHUNK_SIZE;
use azlin_proto::units::{ByteSize, NodeClock, UnixSecs};

#[cfg(any(test, target_os = "linux"))]
use super::budget::meminfo;
use super::cache::ObjectCache;

/// How often the guard looks.
pub const EVERY: Duration = Duration::from_secs(2);
/// PSI `some avg10` (percent) from which memory counts as tight: tasks already wait for
/// reclaim now and then.
const PSI_TIGHT: f64 = 2.0;
/// From which it is critical: a tenth of the time some task waits.
const PSI_CRITICAL: f64 = 10.0;
/// The largest body that a node still takes while it cannot read its memory: one chunk, for
/// which it needs one buffer and not a row of them.
pub const SMALL: ByteSize = CHUNK_SIZE;

/// One look at the machine's memory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// `MemAvailable`.
    pub available: Result<ByteSize, NotRead>,
    pub stall: Stall,
}

/// Why nobody knows how much memory is free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotRead {
    #[error("the guard has not looked yet")]
    NotYet,
    #[error("/proc/meminfo cannot be read: {0}")]
    File(std::io::ErrorKind),
    #[error("/proc/meminfo has no number for `MemAvailable`")]
    Line,
}

/// How much of the last 10 s some task waited for memory (PSI's `some avg10`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stall {
    Percent(f64),
    /// This kernel does not count it. `MemAvailable` alone decides.
    NotCounted,
    /// The kernel counts it and the number cannot be read: the memory counts as tight at least.
    NotRead,
}

/// Where samples come from: the kernel, or a test's script.
pub trait Source: Send + Sync {
    fn sample(&self) -> Sample;
}

/// The kernel's `/proc/meminfo` and `/proc/pressure/memory`.
pub struct Proc;

#[cfg(target_os = "linux")]
impl Source for Proc {
    fn sample(&self) -> Sample {
        Sample {
            available: available_in(std::fs::read_to_string("/proc/meminfo")),
            stall: stall_in(std::fs::read_to_string("/proc/pressure/memory")),
        }
    }
}

/// The nodes on a developer's computer, where the kernel has no such files, never run short: they
/// have the memory that [`super::budget::mem_total`] gives them, and all of it is free.
#[cfg(not(target_os = "linux"))]
impl Source for Proc {
    fn sample(&self) -> Sample {
        Sample {
            available: super::budget::mem_total().map_err(|_| NotRead::Line),
            stall: Stall::NotCounted,
        }
    }
}

#[cfg(any(test, target_os = "linux"))]
fn available_in(meminfo_file: std::io::Result<String>) -> Result<ByteSize, NotRead> {
    match meminfo_file {
        Ok(text) => meminfo(&text, "MemAvailable").ok_or(NotRead::Line),
        Err(why) => Err(NotRead::File(why.kind())),
    }
}

#[cfg(any(test, target_os = "linux"))]
fn stall_in(psi_file: std::io::Result<String>) -> Stall {
    use std::io::ErrorKind;
    match psi_file {
        Ok(text) => match parse_psi_some_avg10(&text) {
            Some(percent) => Stall::Percent(percent),
            None => Stall::NotRead,
        },
        // a kernel without PSI has no such file, and one that was started with it off does not support the question
        Err(why) if matches!(why.kind(), ErrorKind::NotFound | ErrorKind::Unsupported) => {
            Stall::NotCounted
        }
        Err(_) => Stall::NotRead,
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
        // `nan` is a number for the parser, and it is below every limit
        .filter(|percent: &f64| (0.0..=100.0).contains(percent))
}

/// How short the machine is of memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Nobody knows it: the cache admits nothing and does not grow, and the node begins no new
    /// large transfer.
    Unread,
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
/// sample without `MemAvailable` shows no level at all, whatever PSI says.
pub fn level(s: Sample, floor: u64, was: Level) -> Level {
    let Ok(available) = s.available else {
        return Level::Unread;
    };
    let below = |times: u64| available.get() < floor.saturating_mul(times);
    let was_short = match was {
        Level::Tight | Level::Critical => true,
        Level::Normal | Level::Unread => false,
    };
    if below(1) || waits(s.stall, PSI_CRITICAL) {
        return Level::Critical;
    }
    if below(2) || waits(s.stall, PSI_TIGHT) || s.stall == Stall::NotRead {
        return Level::Tight;
    }
    if was_short && (below(3) || waits(s.stall, PSI_TIGHT / 2.0)) {
        return Level::Tight;
    }
    Level::Normal
}

/// Whether tasks waited for memory at least this much of the time.
fn waits(stall: Stall, percent: f64) -> bool {
    match stall {
        Stall::Percent(now) => now >= percent,
        Stall::NotCounted | Stall::NotRead => false,
    }
}

/// The bytes that a transfer brings or takes, as far as that is known before it begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    Of(ByteSize),
    /// The client did not say how long it is.
    NotSaid,
}

/// Whether a transfer may begin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Begin {
    Yes,
    /// The node cannot read its memory, and the body is large. Another server may take it.
    NotNow,
}

/// The guard's state, for the status.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    level: Level,
    sample: Sample,
    /// Looks that found the memory tight or critical since start.
    pressured: u64,
    /// When the memory could not be read for the first time since it last could.
    unread_since: Option<UnixSecs<NodeClock>>,
}

/// The pressure guard of one cache.
pub struct Guard {
    /// The `MemAvailable` floor from the budget.
    floor: u64,
    seen: Mutex<Seen>,
}

impl Guard {
    /// A guard that has not looked yet: it does not know how the memory is.
    pub fn new(floor: u64) -> Guard {
        Guard {
            floor,
            seen: Mutex::new(Seen {
                level: Level::Unread,
                sample: Sample {
                    available: Err(NotRead::NotYet),
                    stall: Stall::NotRead,
                },
                pressured: 0,
                unread_since: None,
            }),
        }
    }

    /// One look: samples `source`, then sets the cache's admission and limit for the level.
    pub fn tick(
        &self,
        source: &dyn Source,
        cache: &ObjectCache,
        now: UnixSecs<NodeClock>,
    ) -> Level {
        let sample = source.sample();
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        let before = *seen;
        let level = level(sample, self.floor, before.level);
        *seen = Seen {
            level,
            sample,
            pressured: match level {
                Level::Tight | Level::Critical => before.pressured.saturating_add(1),
                Level::Normal | Level::Unread => before.pressured,
            },
            unread_since: match level {
                Level::Unread => before.unread_since.or(Some(now)),
                Level::Normal | Level::Tight | Level::Critical => None,
            },
        };
        drop(seen);
        match level {
            Level::Normal => {
                cache.set_limit(cache.budget());
                cache.set_admit(true);
            }
            Level::Critical => shed(cache),
            // tasks that wait for memory are a sign that can still be read
            Level::Unread if waits(sample.stall, PSI_CRITICAL) => shed(cache),
            Level::Tight | Level::Unread => {
                cache.set_admit(false);
                cache.set_limit(cache.limit().min(cache.bytes().get()));
            }
        }
        tell(before.level, before.sample.available, level, sample, cache);
        level
    }

    /// Whether a transfer of this size may begin now. What runs already is never asked again.
    pub fn begin(&self, body: Body) -> Begin {
        match (self.seen().level, body) {
            (Level::Normal | Level::Tight | Level::Critical, _) => Begin::Yes,
            (Level::Unread, Body::Of(size)) if size <= SMALL => Begin::Yes,
            (Level::Unread, Body::Of(_) | Body::NotSaid) => Begin::NotNow,
        }
    }

    /// Since when the memory cannot be read, for the watcher's alert `memory-unread`. `None`: it can, or nobody has
    /// looked yet.
    pub fn unread_since(&self) -> Option<UnixSecs<NodeClock>> {
        self.seen().unread_since
    }

    fn seen(&self) -> Seen {
        *self.seen.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The level, the last sample and the count of pressured looks, for `/admin/status`.
    pub fn json(&self) -> serde_json::Value {
        let seen = self.seen();
        let (available, not_read) = match seen.sample.available {
            Ok(bytes) => (Some(bytes.get()), None),
            Err(why) => (None, Some(why.to_string())),
        };
        let (percent, psi) = match seen.sample.stall {
            Stall::Percent(percent) => (Some(percent), "read"),
            Stall::NotCounted => (None, "not_counted"),
            Stall::NotRead => (None, "not_read"),
        };
        serde_json::json!({
            "level": seen.level,
            "mem_available": available,
            "mem_not_read": not_read,
            "unread_since": seen.unread_since.map(UnixSecs::get),
            "psi": psi,
            "psi_some_avg10": percent,
            "pressured_looks": seen.pressured,
            "available_floor": self.floor,
        })
    }
}

/// The cache gives half of its bytes back and admits no more.
fn shed(cache: &ObjectCache) {
    cache.set_admit(false);
    cache.set_limit(cache.bytes().get() / 2);
}

/// Says in the log what has changed since the look before. A first look that finds room enough is no news.
fn tell(
    was: Level,
    had: Result<ByteSize, NotRead>,
    level: Level,
    sample: Sample,
    cache: &ObjectCache,
) {
    match sample.available {
        // the reason may change while the level stays, and at the first look it always does
        Err(why) if had != Err(why) => {
            log::error!(target: "azlin::memory", "the free memory of this machine is not known ({why}): this node begins no new transfer of more than {} MiB, and the object cache takes no more; what runs goes on", SMALL.get() >> 20);
        }
        Err(_) => {}
        Ok(_) if level == was || (had == Err(NotRead::NotYet) && level == Level::Normal) => {}
        Ok(free) => {
            log::warn!(target: "azlin::memory", "memory {level:?} (MemAvailable {} MiB, PSI some avg10 {:?}): the object cache holds {} MiB, limit {} MiB, admitting {}", free.get() >> 20, sample.stall, cache.bytes().get() >> 20, cache.limit() >> 20, cache.admitting());
        }
    }
}

/// Takes the first look and then one every [`EVERY`] for as long as s3d runs, also on a node
/// without an object cache, which has large transfers too. The first look is over when this
/// returns: called before the doors open, no client is sent away for want of it.
pub fn start(node: &std::sync::Arc<crate::s3d::Node>) {
    look(node);
    let node = std::sync::Arc::clone(node);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            look(&node);
        }
    });
}

fn look(node: &crate::s3d::Node) {
    let now = UnixSecs::new(crate::util::now());
    node.pressure.tick(&Proc, &node.cache, now);
}

#[cfg(test)]
#[path = "pressure_test.rs"]
mod tests;
