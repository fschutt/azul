//! Test-only: faults planted on the reads that decide whether a shard is bad (X-DELTA-NODE2-1).
//!
//! The chaos faults ([`crate::s3d::store::faults::Faults`]) act on a disk's read path. A scan, the
//! compaction and a second look read the volume files themselves ([`super::volume::read_checked`]),
//! and the tests need what a flaky cable, controller or RAM does while the bytes on the disk are
//! whole: a read that fails once (or for as long as the plan stands) or comes back with one bit
//! flipped. A plan is keyed by the volume file's path - every test works in a directory of its own,
//! so tests running side by side never meet each other's faults - and stands as long as its guard.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a planted fault does to a read it meets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// The read fails with EIO.
    Eio,
    /// The read fails with EMFILE: the server has no file descriptor left, which says nothing about
    /// the disk (the policy of [`super::volume::settle_unread`] tells it from an EIO by its class).
    Emfile,
    /// The read comes back with one bit flipped, in its first byte.
    Flip,
}

struct Plan {
    path: PathBuf,
    /// The bytes of the file the plan covers: a read that starts in `from..to` meets it.
    from: u64,
    to: u64,
    /// The length of the reads it meets; none: any.
    size: Option<usize>,
    hit: Hit,
    /// Reads it meets and lets through before it starts to hit (a needle that reads whole at one
    /// look and fails again at the next).
    skip: u32,
    /// Reads it may still hit; none: every one.
    left: Option<u32>,
    fired: Arc<AtomicU32>,
}

static PLANS: Mutex<Vec<Plan>> = Mutex::new(Vec::new());

fn plans() -> std::sync::MutexGuard<'static, Vec<Plan>> {
    PLANS.lock().unwrap_or_else(|p| p.into_inner())
}

/// A planted fault: dropped, it is gone. [`Planted::fired`] says how many reads it hit, so a test
/// proves its fault fired.
pub struct Planted {
    path: PathBuf,
    fired: Arc<AtomicU32>,
}

impl Planted {
    /// The reads the fault hit so far.
    pub fn fired(&self) -> u32 {
        self.fired.load(Ordering::SeqCst)
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        let mine = &self.fired;
        plans().retain(|p| !(p.path == self.path && Arc::ptr_eq(&p.fired, mine)));
    }
}

/// Plants `hit` on the reads of the volume file at `path` that start in bytes `from..to`, for the
/// first `times` of them (none: for as long as the guard lives).
pub fn plant(path: &Path, from: u64, to: u64, hit: Hit, times: Option<u32>) -> Planted {
    plant_of(path, from, to, None, hit, 0, times)
}

/// [`plant`], but the first `skip` reads it meets go through untouched (and are offered to no later
/// plan): the walk's own header read of a needle passes, the reads after it fail; and with a plan
/// before it that hits the first reads, it makes "fails, fails, reads whole, fails again"
/// (X-DELTA-NODE3-2).
pub fn plant_after(
    path: &Path,
    from: u64,
    to: u64,
    hit: Hit,
    skip: u32,
    times: Option<u32>,
) -> Planted {
    plant_of(path, from, to, None, hit, skip, times)
}

/// [`plant`] for the reads of exactly `size` bytes: the compaction reads a needle whole, from its
/// first byte, where a scan reads its header from the same byte.
pub fn plant_sized(
    path: &Path,
    from: u64,
    to: u64,
    size: usize,
    hit: Hit,
    times: Option<u32>,
) -> Planted {
    plant_of(path, from, to, Some(size), hit, 0, times)
}

fn plant_of(
    path: &Path,
    from: u64,
    to: u64,
    size: Option<usize>,
    hit: Hit,
    skip: u32,
    times: Option<u32>,
) -> Planted {
    let fired = Arc::new(AtomicU32::new(0));
    plans().push(Plan {
        path: path.to_path_buf(),
        from,
        to,
        size,
        hit,
        skip,
        left: times,
        fired: fired.clone(),
    });
    Planted {
        path: path.to_path_buf(),
        fired,
    }
}

/// Takes one use of the first plan of kind `hit` that a read of `len` bytes at `offset` of `path`
/// meets: a plan is met by the reads that START inside its bytes (a needle's payload is read from
/// its first byte, its header from the needle's; a read of the header that runs on into the payload
/// is not a read of the payload), of its size when it names one.
fn take(path: &Path, offset: u64, len: usize, hit: Hit) -> bool {
    let mut all = plans();
    for p in all.iter_mut() {
        if p.path != path
            || p.hit != hit
            || offset < p.from
            || offset >= p.to
            || p.size.is_some_and(|n| n != len)
        {
            continue;
        }
        if p.skip > 0 {
            // a read the plan lets through: it is met by this plan and by no later one
            p.skip -= 1;
            return false;
        }
        match p.left {
            Some(0) => continue,
            Some(n) => p.left = Some(n - 1),
            None => {}
        }
        p.fired.fetch_add(1, Ordering::SeqCst);
        return true;
    }
    false
}

/// The pauses [`super::volume::settle_unread`] asked for, by the shard directory it judged needles
/// in (X-DELTA-NODE3-1). Under test the policy does not sleep between its looks: it notes the gap
/// here, and a test reads the gaps the production policy kept ([`pauses`]).
static PAUSES: Mutex<Vec<(PathBuf, Duration)>> = Mutex::new(Vec::new());

/// A pause of `gap` between two looks at needles of the volumes in `dir`: noted, not made.
pub fn slept(dir: &Path, gap: Duration) {
    PAUSES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((dir.to_path_buf(), gap));
}

/// The gaps the policy kept between its looks at needles of the volumes in `dir`, in order.
pub fn pauses(dir: &Path) -> Vec<Duration> {
    PAUSES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter(|(d, _)| d == dir)
        .map(|(_, gap)| *gap)
        .collect()
}

/// The error a planted EIO gives a read of `len` bytes at `offset`, before it is made.
pub fn before(path: &Path, offset: u64, len: usize) -> Option<io::Error> {
    if take(path, offset, len, Hit::Eio) {
        return Some(io::Error::from_raw_os_error(5));
    }
    take(path, offset, len, Hit::Emfile).then(|| io::Error::from_raw_os_error(24))
}

/// A planted flip applied to the bytes a read at `offset` just brought: its first byte.
pub fn after(path: &Path, offset: u64, buf: &mut [u8]) {
    if take(path, offset, buf.len(), Hit::Flip) {
        if let Some(b) = buf.first_mut() {
            *b ^= 0x01;
        }
    }
}
