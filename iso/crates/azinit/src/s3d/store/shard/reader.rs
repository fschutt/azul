//! The read side of one disk: a queue of shard reads, served by a few threads in disk order.
//!
//! An HDD spends its time seeking. Reads that wait in the queue are served by their place on the
//! disk (volume, then offset): up from where the last read ended, then over again from the
//! bottom, like an elevator (C-SCAN). A read that starts within [`MERGE_GAP`] of the one before it
//! in the same volume joins it in one `pread`. The kernel's mq-deadline sorts what reaches it as
//! well, but only the few requests in flight; this queue sees every read that waits.
//!
//! Every read asks for exactly the bytes it needs: a needle up to its payload's end, or the 64 KiB
//! blocks a range inside a shard lies in ([`range_plan`]), never more. The volume files stay open
//! (at most [`FILES_PER_DISK`]) with `FADV_RANDOM`, so the kernel reads nothing ahead. With
//! `direct` the reads bypass the page cache (`O_DIRECT`, Linux) through 4 KiB-aligned buffers:
//! cold shard reads then cannot push the hot index pages out, but nothing read stays cached for
//! the next reader either. Which one serves better is measured on the real disks.
//!
//! The checks run on the reader threads too, so hashing never holds up the async runtime.
//! Memory per disk is bounded: `queue` waiting reads (no buffers), and one buffer of at most
//! [`MAX_RUN`] bytes per reader thread.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use azlin_proto::needle::{
    shard_payload_at, ShardHeader, ALIGN, BLOCK, BLOCK_HASH_LEN, MAX_SHARD_LEN, SHARD_HEADER_LEN,
};
use bytes::Bytes;
use tokio::sync::oneshot;

use super::volume::{advise, open_read, read_at, volume_path, Hint};
use crate::s3d::store::faults::Faults;
use azlin_proto::units::{ByteSize, Millis};

/// A read that starts at most this far after the end of the one before it, in the same volume,
/// joins it in one `pread`. Reading 32 KiB more costs an HDD a fraction of a millisecond; a seek
/// costs several.
pub const MERGE_GAP: u64 = 32 * 1024;
/// The most bytes one `pread` takes: a needle of the largest shard, so a merged run is never
/// bigger than the biggest single read.
pub const MAX_RUN: u64 = MAX_SHARD_LEN as u64 + 2 * ALIGN;
/// Volume files a disk keeps open for reading.
pub const FILES_PER_DISK: usize = 64;

/// How a disk reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadConfig {
    /// Reader threads: reads in flight to the disk at once (at least 1).
    pub threads: usize,
    /// Reads that may wait; past it a read is answered [`ReadError::Busy`].
    pub queue: usize,
    /// Read with `O_DIRECT` (Linux), past the page cache.
    pub direct: bool,
    /// A `pread` that takes longer counts as timed out ([`READ_TIMEOUT`]).
    pub timeout: Duration,
}

/// A read that takes longer than this has timed out, whatever it brought back: the kernel gives
/// up on a SCSI command after 30 seconds, and a disk that answers that late is as good as gone
/// for the read waiting on it.
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);

impl Default for ReadConfig {
    fn default() -> ReadConfig {
        ReadConfig {
            threads: 4,
            queue: 64,
            direct: false,
            timeout: READ_TIMEOUT,
        }
    }
}

/// What a read checks before it hands its bytes over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// A whole shard: the read is its needle up to the payload's end. The header must name this
    /// shard, and the payload must match its BLAKE3; the payload is returned.
    Whole {
        chunk: [u8; 16],
        pos: u8,
        len: u32,
        blake3: [u8; 32],
    },
    /// Blocks of a payload: each 64 KiB block read must match its 4-byte hash (`hashes`, in
    /// order; the last block may be short). `keep` is (start, length) of the bytes to return,
    /// relative to the read.
    Blocks { hashes: Vec<u8>, keep: (u64, u64) },
}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The file could not be opened or read.
    #[error("io: {0}")]
    Io(#[from] io::Error),
    /// The bytes do not match their check: the shard counts as missing.
    #[error("corrupt: {0}")]
    Corrupt(&'static str),
    /// The disk's read queue is full: read another position, or retry.
    #[error("the disk's read queue is full")]
    Busy,
    /// The reader stopped (the disk was closed).
    #[error("the disk's reader stopped")]
    Stopped,
}

/// What a read returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    /// The bytes asked for: a whole shard's payload, or the kept part of a range.
    pub bytes: Bytes,
    /// The needle's header, for a whole-shard read (a range read does not read it).
    pub header: Option<ShardHeader>,
}

/// What a disk's reader did since it started: the admin document's type.
pub use azlin_proto::admin_doc::ReadStats;

/// The counters behind [`ReadStats`].
#[derive(Default)]
struct Counters {
    reads: AtomicU64,
    preads: AtomicU64,
    bytes: AtomicU64,
    merged: AtomicU64,
    advised: AtomicU64,
    corrupt: AtomicU64,
    io_errors: AtomicU64,
    /// `pread`s past the timeout.
    timeouts: AtomicU64,
    /// Microseconds the successful `pread`s took, counted finer than the milliseconds reported
    /// so that many short reads add up.
    read_us: AtomicU64,
    /// `pread`s that dropped their range from the page cache first ([`Reader::read_full_fresh`]).
    fresh: AtomicU64,
}

/// One read waiting in the queue.
struct Pending {
    /// Where the read starts in the volume.
    offset: u64,
    /// How many bytes.
    len: u64,
    /// What to check.
    check: Check,
    /// Read from the device, not the page cache ([`Reader::read_full_fresh`]).
    fresh: bool,
    /// Gets the bytes or the error.
    reply: oneshot::Sender<Result<Read, ReadError>>,
}

/// The waiting reads, keyed by (volume, offset, arrival) so they come out in disk order.
#[derive(Default)]
struct Queue {
    /// The reads that wait.
    waiting: BTreeMap<(u32, u64, u64), Pending>,
    /// Where the last read ended: the elevator goes on from here.
    head: (u32, u64),
    /// Arrival numbers, so two reads of the same place keep their order.
    seq: u64,
    /// The reader is closing: no new reads, the threads end.
    stopped: bool,
    /// Tests hold the threads back to fill the queue first.
    paused: bool,
}

/// What the reader threads and the handle share.
struct Shared {
    /// The disk's shard directory, where the volumes are.
    dir: PathBuf,
    /// The disk's label, for its faults and its log lines.
    label: String,
    /// The waiting reads.
    queue: Mutex<Queue>,
    /// Wakes a reader thread when a read arrives or the reader stops.
    wake: Condvar,
    /// The open volume files and whether each was opened with `O_DIRECT`; at most
    /// [`FILES_PER_DISK`].
    files: Mutex<HashMap<u32, (Arc<File>, bool)>>,
    /// Open new files with `O_DIRECT`. Cleared when the file system refuses it. Read on Linux
    /// only: other systems have no `O_DIRECT`.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    direct: AtomicBool,
    /// The most reads that may wait.
    queue_max: usize,
    /// A `pread` that takes longer has timed out.
    timeout: Duration,
    /// The chaos test hooks of the store.
    faults: Arc<Faults>,
    /// What the reader did.
    counters: Counters,
    /// The (volume, offset) of every read in the order it was served, for the tests.
    #[cfg(test)]
    served: Mutex<Vec<(u32, u64)>>,
}

/// The handle to one disk's reader threads. Dropping it stops them; waiting reads then fail with
/// [`ReadError::Stopped`].
pub struct Reader {
    shared: Arc<Shared>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Reader {
    /// Starts `cfg.threads` reader threads for the volumes in `dir` (a disk's shard directory).
    pub fn spawn(
        dir: PathBuf,
        label: String,
        cfg: ReadConfig,
        faults: Arc<Faults>,
    ) -> io::Result<Reader> {
        let shared = Arc::new(Shared {
            dir,
            label,
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            files: Mutex::new(HashMap::new()),
            direct: AtomicBool::new(cfg.direct),
            queue_max: cfg.queue.max(1),
            timeout: cfg.timeout,
            faults,
            counters: Counters::default(),
            #[cfg(test)]
            served: Mutex::new(Vec::new()),
        });
        let reader = Reader {
            shared: shared.clone(),
        };
        for i in 0..cfg.threads.max(1) {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name(format!("read-{}-{i}", shared.label))
                .spawn(move || serve_loop(&shared))?;
        }
        Ok(reader)
    }

    /// Reads `len` bytes at `offset` of volume `volume`, checks them and returns what `check`
    /// keeps. Waits in the disk's queue; answers [`ReadError::Busy`] at once when it is full.
    pub async fn read(
        &self,
        volume: u32,
        offset: u64,
        len: u64,
        check: Check,
    ) -> Result<Bytes, ReadError> {
        Ok(self.read_full(volume, offset, len, check).await?.bytes)
    }

    /// [`Reader::read`], with the needle's header of a whole-shard read.
    pub async fn read_full(
        &self,
        volume: u32,
        offset: u64,
        len: u64,
        check: Check,
    ) -> Result<Read, ReadError> {
        self.read_queued(volume, offset, len, check, false).await
    }

    /// [`Reader::read_full`] from the device: the range is dropped from the page cache first, so
    /// the bytes come off the disk and not from the cached pages. A shard that fails its check
    /// once is read again this way: a second buffered read of the same cached pages cannot tell a
    /// bad disk from bad bytes in the cache (a RAM error, a corrupted transfer), and a shard
    /// voided on that belief is lost on the disk for good (REVIEW28 B6-6). With `O_DIRECT` every
    /// read is from the device already.
    pub async fn read_full_fresh(
        &self,
        volume: u32,
        offset: u64,
        len: u64,
        check: Check,
    ) -> Result<Read, ReadError> {
        self.read_queued(volume, offset, len, check, true).await
    }

    async fn read_queued(
        &self,
        volume: u32,
        offset: u64,
        len: u64,
        check: Check,
        fresh: bool,
    ) -> Result<Read, ReadError> {
        if len > MAX_RUN {
            return Err(ReadError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a read longer than the largest needle",
            )));
        }
        let (reply, rx) = oneshot::channel();
        {
            let mut q = locked(&self.shared.queue);
            if q.stopped {
                return Err(ReadError::Stopped);
            }
            if q.waiting.len() >= self.shared.queue_max {
                return Err(ReadError::Busy);
            }
            let seq = q.seq;
            q.seq = q.seq.wrapping_add(1);
            q.waiting.insert(
                (volume, offset, seq),
                Pending {
                    offset,
                    len,
                    check,
                    fresh,
                    reply,
                },
            );
        }
        self.shared.wake.notify_one();
        rx.await.unwrap_or(Err(ReadError::Stopped))
    }

    /// Asks the kernel to read `len` bytes at `offset` of `volume` into the page cache now, so a
    /// read that follows soon finds them there. Nothing to do with `O_DIRECT`, which skips the
    /// cache.
    pub fn prefetch(&self, volume: u32, offset: u64, len: u64) {
        match self.shared.file(volume) {
            Ok((f, false)) => {
                advise(&f, offset, len, Hint::WillNeed);
            }
            Ok((_, true)) => {}
            Err(e) => {
                log::debug!(target: "azlin::disk", "{}: prefetch v{volume}: {e}", self.shared.label)
            }
        }
    }

    /// Closes the reader's file of `volume` (its file was replaced or deleted).
    pub fn forget(&self, volume: u32) {
        locked(&self.shared.files).remove(&volume);
    }

    /// `pread`s that dropped their range from the page cache first, since the reader started.
    #[cfg(test)]
    pub fn fresh_reads(&self) -> u64 {
        self.shared.counters.fresh.load(Ordering::Relaxed)
    }

    /// Reads waiting right now.
    pub fn queued(&self) -> usize {
        locked(&self.shared.queue).waiting.len()
    }

    pub fn stats(&self) -> ReadStats {
        let c = &self.shared.counters;
        ReadStats {
            reads: c.reads.load(Ordering::Relaxed),
            preads: c.preads.load(Ordering::Relaxed),
            bytes: ByteSize::new(c.bytes.load(Ordering::Relaxed)),
            merged: c.merged.load(Ordering::Relaxed),
            advised: c.advised.load(Ordering::Relaxed),
            corrupt: c.corrupt.load(Ordering::Relaxed),
            io_errors: c.io_errors.load(Ordering::Relaxed),
            read_ms: Millis::new(c.read_us.load(Ordering::Relaxed) / 1000),
            timeouts: c.timeouts.load(Ordering::Relaxed),
            queued: self.queued() as u64,
        }
    }

    /// Holds the reader threads back (tests fill the queue, then let them go).
    #[cfg(test)]
    pub fn pause(&self, on: bool) {
        locked(&self.shared.queue).paused = on;
        self.shared.wake.notify_all();
    }

    /// The (volume, offset) of every read in the order it was served.
    #[cfg(test)]
    pub fn served(&self) -> Vec<(u32, u64)> {
        locked(&self.shared.served).clone()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let waiting = {
            let mut q = locked(&self.shared.queue);
            q.stopped = true;
            std::mem::take(&mut q.waiting)
        };
        for (_, p) in waiting {
            // the caller may have given up already; then nobody waits for the answer
            let _ = p.reply.send(Err(ReadError::Stopped));
        }
        self.shared.wake.notify_all();
    }
}

/// The disk range, check and kept bytes for `len` bytes at `offset` of a shard whose needle
/// starts at `needle`, with `payload_len` payload bytes and block table `table`: the 64 KiB blocks
/// the range lies in. None for an empty range, one past the payload, or a table too short for it.
pub fn range_plan(
    needle: u64,
    payload_len: u32,
    table: &[u8],
    offset: u32,
    len: u32,
) -> Option<(u64, u64, Check)> {
    let end = offset.checked_add(len)?;
    if len == 0 || end > payload_len {
        return None;
    }
    let first = offset / BLOCK;
    let last = (end - 1) / BLOCK;
    let start = u64::from(first) * u64::from(BLOCK);
    let stop = ((u64::from(last) + 1) * u64::from(BLOCK)).min(u64::from(payload_len));
    let hashes = table
        .get(first as usize * BLOCK_HASH_LEN..(last as usize + 1) * BLOCK_HASH_LEN)?
        .to_vec();
    let at = needle
        .checked_add(shard_payload_at(payload_len))?
        .checked_add(start)?;
    let keep = (u64::from(offset) - start, u64::from(len));
    Some((at, stop - start, Check::Blocks { hashes, keep }))
}

impl Shared {
    /// The open file of `volume` and whether it reads with `O_DIRECT`, opened on first use.
    fn file(&self, volume: u32) -> io::Result<(Arc<File>, bool)> {
        if let Some(f) = locked(&self.files).get(&volume) {
            return Ok(f.clone());
        }
        let path = volume_path(&self.dir, volume);
        let (file, direct) = self.open(&path)?;
        if !direct && advise(&file, 0, 0, Hint::Random) {
            self.counters.advised.fetch_add(1, Ordering::Relaxed);
        }
        let entry = (Arc::new(file), direct);
        let mut files = locked(&self.files);
        if files.len() >= FILES_PER_DISK {
            // any one: a reader that still uses it holds its own Arc
            if let Some(k) = files.keys().next().copied() {
                files.remove(&k);
            }
        }
        files.insert(volume, entry.clone());
        Ok(entry)
    }

    #[cfg(target_os = "linux")]
    fn open(&self, path: &Path) -> io::Result<(File, bool)> {
        if self.direct.load(Ordering::Relaxed) {
            use rustix::fs::OFlags;
            use std::os::unix::fs::OpenOptionsExt;
            let flags = OFlags::NOFOLLOW | OFlags::DIRECT;
            let mut o = std::fs::OpenOptions::new();
            o.read(true)
                .custom_flags(crate::util::safe_fs::open_flags(flags));
            match o.open(path) {
                Ok(f) => return Ok((f, true)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
                Err(e) => {
                    log::warn!(target: "azlin::disk", "{}: O_DIRECT refused ({e}); reading through the page cache", self.label);
                    self.direct.store(false, Ordering::Relaxed);
                }
            }
        }
        Ok((open_read(path)?, false))
    }

    #[cfg(not(target_os = "linux"))]
    fn open(&self, path: &Path) -> io::Result<(File, bool)> {
        Ok((open_read(path)?, false))
    }
}

/// One reader thread: takes the next run of reads in disk order, reads it, answers it.
fn serve_loop(shared: &Shared) {
    loop {
        let (volume, run) = {
            let mut q = locked(&shared.queue);
            loop {
                if q.stopped {
                    return;
                }
                if !q.paused {
                    if let Some(run) = next_run(&mut q) {
                        break run;
                    }
                }
                q = shared.wake.wait(q).unwrap_or_else(|p| p.into_inner());
            }
        };
        serve(shared, volume, run);
    }
}

/// Takes the next read in elevator order and the reads close behind it in the same volume.
/// Reads whose caller stopped waiting leave the queue unread: a slow disk's time goes to the
/// reads someone still needs.
fn next_run(q: &mut Queue) -> Option<(u32, Vec<Pending>)> {
    q.waiting.retain(|_, p| !p.reply.is_closed());
    let (h_vol, h_off) = q.head;
    let key = q
        .waiting
        .range((h_vol, h_off, 0)..)
        .next()
        .map(|(k, _)| *k)
        .or_else(|| q.waiting.keys().next().copied())?;
    let first = q.waiting.remove(&key)?;
    let (volume, start) = (key.0, first.offset);
    let mut end = first.offset.saturating_add(first.len);
    let mut run = vec![first];
    while let Some((k, p)) = q.waiting.range((volume, start, 0)..).next() {
        let p_end = p.offset.saturating_add(p.len);
        let joins = k.0 == volume
            && p.offset <= end.saturating_add(MERGE_GAP)
            && p_end.max(end).saturating_sub(start) <= MAX_RUN;
        if !joins {
            break;
        }
        let k = *k;
        let Some(p) = q.waiting.remove(&k) else {
            break;
        };
        end = end.max(p_end);
        run.push(p);
    }
    q.head = (volume, end);
    Some((volume, run))
}

/// Reads one run with one `pread` and answers each read in it.
fn serve(shared: &Shared, volume: u32, run: Vec<Pending>) {
    let start = run.iter().map(|p| p.offset).min().unwrap_or(0);
    let end = run
        .iter()
        .map(|p| p.offset.saturating_add(p.len))
        .max()
        .unwrap_or(start);
    #[cfg(test)]
    locked(&shared.served).extend(run.iter().map(|p| (volume, p.offset)));
    let c = &shared.counters;
    c.reads.fetch_add(run.len() as u64, Ordering::Relaxed);
    c.merged
        .fetch_add(run.len().saturating_sub(1) as u64, Ordering::Relaxed);
    // the time the disk took, its answer or its error: past the timeout the read timed out
    let asked = std::time::Instant::now();
    // a run with one second look in it drops its range from the cache; the others in it are read
    // again from the device too, which is cheap next to a wrong verdict on the one
    let fresh = run.iter().any(|p| p.fresh);
    let read = read_span(shared, volume, start, end, fresh);
    if asked.elapsed() >= shared.timeout {
        c.timeouts.fetch_add(1, Ordering::Relaxed);
    }
    match read {
        Ok((bytes, base)) => {
            for p in run {
                let answer = cut(&bytes, base, p.offset, p.len).and_then(|b| check(b, &p.check));
                if matches!(answer, Err(ReadError::Corrupt(_))) {
                    c.corrupt.fetch_add(1, Ordering::Relaxed);
                    log::warn!(target: "azlin::shard_corrupt", "{}: v{volume}@{}: {}", shared.label, p.offset, answer.as_ref().err().map(|e| e.to_string()).unwrap_or_default());
                }
                // the caller may have given up already; then nobody waits for the answer
                let _ = p.reply.send(answer);
            }
        }
        // the server short of file descriptors or memory: not the disk's error, and not
        // counted toward its health (the disk monitor's drain advice); the read is busy
        Err(e) if crate::util::ioclass::IoClass::of(&e).is_shortage() => {
            log::warn!(target: "azlin::disk", "{}: reads wait for the server: {e}", shared.label);
            for p in run {
                // as below
                let _ = p.reply.send(Err(ReadError::Busy));
            }
        }
        Err(e) => {
            shared.counters.io_errors.fetch_add(1, Ordering::Relaxed);
            // the warning names the disk and the error, so the reads of a dead disk fold into
            // one node event with a count; where each read was goes to the debug log (one row
            // per read held the node's other events back for minutes)
            log::warn!(target: "azlin::disk", "{}: reads fail: {e}", shared.label);
            log::debug!(target: "azlin::disk", "{}: read v{volume}@{start}: {e}", shared.label);
            for p in run {
                let copy = io::Error::new(e.kind(), e.to_string());
                // the caller may have given up already; then nobody waits for the answer
                let _ = p.reply.send(Err(ReadError::Io(copy)));
            }
        }
    }
}

/// Reads `start..end` of `volume` with one `pread` and returns the bytes and the offset they
/// start at: exactly the range, or with `O_DIRECT` the range widened to 4 KiB boundaries (which
/// stays inside the needle, since needles are whole 4 KiB pages).
fn read_span(
    shared: &Shared,
    volume: u32,
    start: u64,
    end: u64,
    fresh: bool,
) -> io::Result<(Bytes, u64)> {
    if let Some(e) = shared.faults.read_error(&shared.label) {
        return Err(e);
    }
    // the time the disk takes, as the kernel counts it: from the request to its bytes (a fault's
    // latency stands for the disk's own)
    let started = std::time::Instant::now();
    if let Some(wait) = shared.faults.io_delay(&shared.label) {
        std::thread::sleep(wait);
    }
    let path = volume_path(&shared.dir, volume);
    if let Some(e) =
        shared
            .faults
            .read_fault(&shared.label, &path, start, end.saturating_sub(start))
    {
        return Err(e);
    }
    let (file, direct) = shared.file(volume)?;
    let (base, stop) = if direct {
        (start / ALIGN * ALIGN, end.div_ceil(ALIGN) * ALIGN)
    } else {
        (start, end)
    };
    let n = usize::try_from(stop.saturating_sub(base))
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a read too large"))?;
    let align = if direct { ALIGN as usize } else { 1 };
    // O_DIRECT needs the buffer on a 4 KiB boundary too: take a little more and start inside it
    if fresh {
        // O_DIRECT has no cached pages to drop; a refusal of the hint changes nothing but this
        // read's strength
        if !direct {
            advise(&file, base, stop.saturating_sub(base), Hint::DontNeed);
        }
        shared.counters.fresh.fetch_add(1, Ordering::Relaxed);
    }
    let mut buf = vec![0u8; n + align - 1];
    let skew = (align - (buf.as_ptr() as usize % align)) % align;
    let dst = buf
        .get_mut(skew..skew + n)
        .ok_or_else(|| io::Error::other("read buffer"))?;
    read_at(&file, dst, base)?;
    if shared.faults.take_bitflip(&shared.label) {
        if let Some(b) = dst.last_mut() {
            *b ^= 0x01;
        }
    }
    let c = &shared.counters;
    c.preads.fetch_add(1, Ordering::Relaxed);
    c.bytes.fetch_add(n as u64, Ordering::Relaxed);
    let us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    c.read_us.fetch_add(us, Ordering::Relaxed);
    Ok((Bytes::from(buf).slice(skew..skew + n), base))
}

/// The `len` bytes at `offset` out of `bytes`, which start at `base`.
fn cut(bytes: &Bytes, base: u64, offset: u64, len: u64) -> Result<Bytes, ReadError> {
    let from = usize::try_from(offset.saturating_sub(base)).unwrap_or(usize::MAX);
    let to = from.saturating_add(usize::try_from(len).unwrap_or(usize::MAX));
    if offset < base || to > bytes.len() {
        return Err(ReadError::Io(io::Error::other("a read outside its run")));
    }
    Ok(bytes.slice(from..to))
}

/// Checks the bytes of one read and returns what the reader asked for.
fn check(bytes: Bytes, check: &Check) -> Result<Read, ReadError> {
    match check {
        Check::Whole {
            chunk,
            pos,
            len,
            blake3,
        } => {
            let header = bytes
                .get(..SHARD_HEADER_LEN)
                .and_then(ShardHeader::decode)
                .ok_or(ReadError::Corrupt("the needle's header does not decode"))?;
            let same = header.chunk == *chunk
                && header.pos == *pos
                && header.len == *len
                && header.blake3 == *blake3
                && !header.is_tombstone();
            if !same {
                return Err(ReadError::Corrupt(
                    "the needle is not the shard the index names",
                ));
            }
            let at = usize::try_from(shard_payload_at(*len)).unwrap_or(usize::MAX);
            let end = at.saturating_add(*len as usize);
            if end > bytes.len() {
                return Err(ReadError::Corrupt(
                    "the needle is shorter than its header says",
                ));
            }
            let payload = bytes.slice(at..end);
            if blake3::hash(&payload).as_bytes() != blake3 {
                return Err(ReadError::Corrupt("the shard does not match its BLAKE3"));
            }
            Ok(Read {
                bytes: payload,
                header: Some(header),
            })
        }
        Check::Blocks { hashes, keep } => {
            let blocks = bytes.len().div_ceil(BLOCK as usize);
            if hashes.len() != blocks * BLOCK_HASH_LEN {
                return Err(ReadError::Corrupt("the read does not cover whole blocks"));
            }
            for (block, want) in bytes
                .chunks(BLOCK as usize)
                .zip(hashes.chunks(BLOCK_HASH_LEN))
            {
                if blake3::hash(block).as_bytes().get(..BLOCK_HASH_LEN) != Some(want) {
                    return Err(ReadError::Corrupt("a block does not match its hash"));
                }
            }
            Ok(Read {
                bytes: cut(&bytes, 0, keep.0, keep.1)?,
                header: None,
            })
        }
    }
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
