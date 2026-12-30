//! What the guard sees, what the object cache gives back, and what the node still begins.

use std::collections::VecDeque;
use std::io::{Error, ErrorKind};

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
        available: Ok(ByteSize::mib(mib)),
        stall: Stall::NotCounted,
    }
}

/// A look at a machine that keeps its free memory to itself.
fn unread(stall: Stall) -> Sample {
    Sample {
        available: Err(NotRead::File(ErrorKind::PermissionDenied)),
        stall,
    }
}

fn at(secs: i64) -> UnixSecs<NodeClock> {
    UnixSecs::new(secs)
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
    let text =
        "MemTotal:       65536000 kB\nMemFree:         1000 kB\nMemAvailable:   2048000 kB\n";
    assert_eq!(
        meminfo(text, "MemAvailable"),
        Some(ByteSize::kib(2_048_000))
    );
    assert_eq!(meminfo(text, "MemTotal"), Some(ByteSize::kib(65_536_000)));
    assert_eq!(meminfo(text, "Mem"), None);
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
        available: Ok(ByteSize::gib(64)),
        stall: Stall::Percent(p),
    };
    assert_eq!(level(psi(0.5), floor, Level::Normal), Level::Normal);
    assert_eq!(level(psi(3.0), floor, Level::Normal), Level::Tight);
    assert_eq!(level(psi(25.0), floor, Level::Normal), Level::Critical);
    assert_eq!(level(psi(1.5), floor, Level::Critical), Level::Tight);
    assert_eq!(level(psi(0.2), floor, Level::Critical), Level::Normal);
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
    assert_eq!(guard.tick(&script, &cache, at(1)), Level::Critical);
    assert!(cache.bytes().get() <= budget / 2, "{}", cache.bytes().get());
    assert!(!cache.admitting());
    fill(&cache, 3).await;
    assert!(
        cache.bytes().get() <= budget / 2,
        "nothing admitted under pressure"
    );
    assert_eq!(guard.tick(&script, &cache, at(1)), Level::Critical);
    assert!(cache.bytes().get() <= budget / 4, "{}", cache.bytes().get());
    let held = cache.bytes().get();
    assert_eq!(guard.tick(&script, &cache, at(1)), Level::Tight);
    assert_eq!(cache.bytes().get(), held, "tight keeps what is there");
    assert!(cache.limit() <= held, "and does not grow");
    assert_eq!(guard.tick(&script, &cache, at(1)), Level::Tight);
    assert_eq!(guard.tick(&script, &cache, at(1)), Level::Normal);
    assert!(cache.admitting());
    assert_eq!(cache.limit(), budget);
    fill(&cache, 4).await;
    assert!(cache.bytes().get() > held, "admitting again");
    let j = guard.json();
    assert_eq!(j["level"], "normal");
    assert_eq!(j["pressured_looks"], 4);
}

/// Everything that a node does while nobody can say how much memory is free. RED when such a look is taken for a good
/// one, when a restart begins at ease, or when the operator hears another time than that of the first bad look.
#[tokio::test]
async fn a_guard_that_cannot_read_the_memory_is_not_at_ease() {
    // room for two chunks of 4 MiB, and one is in
    let budget = 128 * (BLOCK as u64 + ENTRY_OVERHEAD);
    let cache = ObjectCache::new(budget);
    fill(&cache, 1).await;
    let held = cache.bytes().get();
    let floor = 256 * MIB;
    let small = Body::Of(SMALL);
    let large = Body::Of(SMALL.saturating_add(ByteSize::new(1)));

    let guard = Guard::new(floor);
    let fine = Script::new(&[avail(4096)]);
    assert_eq!(guard.tick(&fine, &cache, at(100)), Level::Normal);
    assert_eq!(guard.begin(Body::NotSaid), Begin::Yes);

    // the second process has never seen a good look: that is the node after a restart
    let restarted = Guard::new(floor);
    let blind = Script::new(&[unread(Stall::Percent(0.0))]);
    for guard in [&guard, &restarted] {
        for now in [200, 202, 204] {
            assert_eq!(guard.tick(&blind, &cache, at(now)), Level::Unread);
        }
        assert_eq!(guard.begin(large), Begin::NotNow);
        assert_eq!(guard.begin(Body::NotSaid), Begin::NotNow);
        assert_eq!(guard.begin(small), Begin::Yes);
        assert_eq!(guard.unread_since(), Some(at(200)));
        let shown = guard.json();
        assert_eq!(shown["level"], "unread");
        assert_eq!(shown["unread_since"], 200);
        assert!(shown["mem_available"].is_null());
        assert!(shown["mem_not_read"]
            .as_str()
            .is_some_and(|why| why.contains("/proc/meminfo")));
    }
    assert_eq!(
        cache.bytes().get(),
        held,
        "what is in the cache is served on"
    );
    assert!(!cache.admitting());
    fill(&cache, 2).await;
    assert_eq!(cache.bytes().get(), held, "and no more comes in");
    assert!(cache.limit() <= held);

    assert_eq!(guard.tick(&fine, &cache, at(300)), Level::Normal);
    assert_eq!(guard.begin(large), Begin::Yes);
    assert_eq!(guard.unread_since(), None);
    assert!(cache.admitting());
    assert_eq!(cache.limit(), budget);
}

/// Between its start and its first look a node does not know its memory either.
#[test]
fn a_guard_that_has_not_looked_yet_begins_only_small_transfers() {
    let guard = Guard::new(256 * MIB);
    assert_eq!(guard.begin(Body::Of(ByteSize::gib(2))), Begin::NotNow);
    assert_eq!(guard.begin(Body::Of(ByteSize::kib(100))), Begin::Yes);
    assert_eq!(guard.json()["level"], "unread");
    assert_eq!(guard.unread_since(), None, "no look has failed");
    // a node without an object cache has large transfers too
    let off = ObjectCache::new(0);
    guard.tick(&Script::new(&[avail(4096)]), &off, at(1));
    assert_eq!(guard.begin(Body::Of(ByteSize::gib(2))), Begin::Yes);
    assert!(!off.admitting());
}

/// PSI can say that tasks wait for memory when `MemAvailable` cannot be read. The cache then gives memory back, and
/// the level still says that nobody knows it.
#[tokio::test]
async fn a_cache_sheds_when_tasks_wait_for_a_memory_that_cannot_be_read() {
    let cache = ObjectCache::new(64 * (BLOCK as u64 + ENTRY_OVERHEAD));
    fill(&cache, 1).await;
    let held = cache.bytes().get();
    let guard = Guard::new(256 * MIB);
    let script = Script::new(&[unread(Stall::Percent(25.0))]);
    assert_eq!(guard.tick(&script, &cache, at(1)), Level::Unread);
    assert!(cache.bytes().get() <= held / 2);
}

#[test]
fn a_file_of_the_kernel_that_cannot_be_read_is_an_answer_of_its_own() {
    let text = |text: &str| Ok(text.to_string());
    let fails = |kind: ErrorKind| Err(Error::from(kind));

    assert_eq!(
        available_in(text("MemAvailable:   2048000 kB\n")),
        Ok(ByteSize::kib(2_048_000))
    );
    for broken in ["", "MemFree: 1000 kB\n", "MemAvailable: many kB\n"] {
        assert_eq!(available_in(text(broken)), Err(NotRead::Line), "{broken:?}");
    }
    for kind in [ErrorKind::NotFound, ErrorKind::PermissionDenied] {
        assert_eq!(available_in(fails(kind)), Err(NotRead::File(kind)));
    }

    assert_eq!(
        stall_in(text("some avg10=1.50 avg60=0.50\n")),
        Stall::Percent(1.5)
    );
    for broken in [
        "",
        "full avg10=1.00\n",
        "some avg10=many\n",
        "some avg10=nan\n",
        "some avg10=-1\n",
    ] {
        assert_eq!(stall_in(text(broken)), Stall::NotRead, "{broken:?}");
    }
    // a kernel without PSI is in order, a file that is there and refuses is not
    assert_eq!(stall_in(fails(ErrorKind::NotFound)), Stall::NotCounted);
    assert_eq!(stall_in(fails(ErrorKind::PermissionDenied)), Stall::NotRead);
}

#[test]
fn a_number_that_is_missing_never_makes_a_level_better() {
    let floor = 256 * MIB;
    for was in [Level::Unread, Level::Normal, Level::Tight, Level::Critical] {
        for stall in [Stall::Percent(0.0), Stall::NotCounted, Stall::NotRead] {
            assert_eq!(level(unread(stall), floor, was), Level::Unread);
        }
        let no_psi = Sample {
            stall: Stall::NotRead,
            ..avail(4096)
        };
        assert_eq!(level(no_psi, floor, was), Level::Tight);
        let short = Sample {
            stall: Stall::NotRead,
            ..avail(200)
        };
        assert_eq!(level(short, floor, was), Level::Critical);
    }
}

/// The two doors take a place for a body in three functions, and each of them asks the guard. RED when one of them
/// stops asking: no test can start a whole node whose kernel hides its memory.
#[test]
fn both_doors_ask_the_guard_before_a_body_moves() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/s3d");
    for (file, from) in [
        ("native/store.rs", "async fn turn("),
        ("s3/mod.rs", "async fn write_slot("),
        ("s3/mod.rs", "async fn read_slot("),
    ] {
        let source = std::fs::read_to_string(folder.join(file)).unwrap();
        let source = azlin_proto::pins::gate::code(&source);
        let (_, rest) = source.split_once(from).unwrap();
        let end = rest.find("\n    }").unwrap();
        let body = &rest[..end];
        assert!(
            body.contains(".pressure") || body.contains(".may_begin("),
            "{file}, {from}"
        );
    }
}
