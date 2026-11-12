//! Scrubbing this server's disks, each on its own, locally: no data leaves the server.
//!
//! - The light scrub walks the sealed volumes round and round reading only the needle headers,
//!   and checks them against the disk's index: every live row must point at an intact header of
//!   its own shard with its length and hash. It costs a seek per shard and no payload reads.
//! - The deep scrub reads every byte of every sealed volume, and of the volume still taking writes
//!   up to its index's end, and checks each shard against its BLAKE3 and its 64 KiB block
//!   hashes, once every 4 weeks per disk.
//!
//! A shard found bad is forgotten (its needle marked void, its row dropped), which takes it out
//! of its group's digest: the acting server's next survey sees the group short of a shard and
//! rebuilds it. Every finding is an event. Both scrubs pay the disk's background budget and step
//! one volume at a time, keeping their place in `scrub.json` in the disk's shard directory, so a
//! restart goes on where it stopped.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use azlin_proto::needle::{shard_needle_size, SHARD_HEADER_LEN};
use azlin_proto::pghealth::DEEP_SCRUB_SECS;
use azlin_proto::placement::DiskId;
use azlin_proto::shard::ShardKey;
use serde::{Deserialize, Serialize};

use super::budget::Budgets;
use crate::s3d::store::shard::index::{Index, IndexConfig};
use crate::s3d::store::shard::volume::{header_at, scan, settle_row, volume_path, Settled};
use crate::s3d::store::shard::ShardStore;

/// Where a disk keeps its scrub's place, in its shard directory.
pub const SCRUB_FILE: &str = "scrub.json";
/// Findings one volume step acts on; past it the rest wait for the next pass over the volume.
const MAX_FINDINGS: usize = 10_000;

/// One disk's scrub state, as kept in [`SCRUB_FILE`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskScrub {
    /// The file's format.
    pub v: u32,
    /// The light scrub's place: the last volume it checked.
    pub light_volume: u32,
    /// When the light scrub's current round started, and when its last round ended.
    pub light_started_at: Option<i64>,
    pub light_done_at: Option<i64>,
    /// The deep scrub's run, while one runs: when it started and the last volume it checked.
    pub deep_started_at: Option<i64>,
    pub deep_volume: u32,
    /// Bytes of the sealed volumes when the run started, and checked so far.
    pub deep_bytes_total: u64,
    pub deep_bytes_done: u64,
    /// When the last deep run ended.
    pub deep_done_at: Option<i64>,
    /// Bad shards found on the disk, ever.
    pub findings: u64,
    /// A deep run is owed (a disk that failed before a restart and opens again): kept here, so a
    /// second restart before the run does not lose it (K4-9). Taken when the run starts.
    #[serde(default)]
    pub deep_requested: bool,
}

impl DiskScrub {
    /// How far the running deep scrub is, per mille.
    pub fn deep_permille(&self) -> u32 {
        if self.deep_started_at.is_none() || self.deep_bytes_total == 0 {
            return 0;
        }
        let p = u128::from(self.deep_bytes_done) * 1000 / u128::from(self.deep_bytes_total);
        u32::try_from(p.min(1000)).unwrap_or(1000)
    }

    /// A deep run is due: none ran yet, the last ended 4 weeks ago, or the operator asked.
    pub fn deep_due(&self, now: i64) -> bool {
        self.deep_requested
            || self.deep_started_at.is_some()
            || self
                .deep_done_at
                .is_none_or(|t| now.saturating_sub(t) >= DEEP_SCRUB_SECS.to_i64())
    }
}

/// A shard a scrub found bad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub key: ShardKey,
    /// The hash its index row names.
    pub blake3: [u8; 32],
    pub volume: u32,
    pub offset: u64,
    /// What was wrong, in words.
    pub what: &'static str,
}

/// What one step did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    /// The volume checked; none when the disk has no sealed volume.
    pub volume: Option<u32>,
    pub deep: bool,
    /// Shards looked at.
    pub needles: u64,
    pub findings: Vec<Finding>,
    /// Bad shards forgotten (out of their group's digest, so they get rebuilt).
    pub forgotten: u64,
    /// Needles whose first read failed its check and whose second, from the device, was whole: no
    /// finding, nothing taken out (a flaky cable, controller or RAM; X-DELTA-NODE2-1).
    pub transient: u64,
    /// Needles the device did not hand over on the second look (an I/O error): no finding either,
    /// the shard is kept; they count toward the disk's health like a bad needle.
    pub unread: u64,
}

/// The needles of one volume whose first read failed and that the second look did not call bad.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Doubts {
    /// The second look, from the device, was whole.
    pub transient: u64,
    /// The second look could not read the needle.
    pub unread: u64,
}

/// The scrubs' state of this server's disks, cached from their files.
#[derive(Default)]
pub struct ScrubState {
    disks: Mutex<HashMap<DiskId, DiskScrub>>,
    /// Deep runs the operator asked for (`azctl scrub start --disk D --deep`), and light rounds
    /// to start over.
    requested: Mutex<Vec<(DiskId, bool)>>,
}

fn file_of(shard_dir: &Path) -> PathBuf {
    shard_dir.join(SCRUB_FILE)
}

fn load(shard_dir: &Path) -> DiskScrub {
    crate::util::safe_fs::read_regular(&file_of(shard_dir), 64 * 1024)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(shard_dir: &Path, s: &DiskScrub) {
    let res = serde_json::to_vec(s)
        .map_err(io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(file_of(shard_dir)).replace(&b));
    if let Err(e) = res {
        crate::event!(
            log::Level::Error,
            "scrub",
            "{}: the scrub's place was not saved: {e}",
            shard_dir.display()
        );
    }
}

impl ScrubState {
    /// Disk `disk`'s state (read from its file the first time).
    pub fn get(&self, disk: DiskId, shard_dir: &Path) -> DiskScrub {
        let mut m = self.disks.lock().unwrap_or_else(|p| p.into_inner());
        m.entry(disk).or_insert_with(|| load(shard_dir)).clone()
    }

    /// The cached state of every disk, for the health lines.
    pub fn all(&self) -> HashMap<DiskId, DiskScrub> {
        self.disks.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn put(&self, disk: DiskId, shard_dir: &Path, s: DiskScrub) {
        save(shard_dir, &s);
        self.disks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(disk, s);
    }

    /// A job read and checked every shard of `disk` (a compaction): that counts as a deep run.
    pub fn deep_done(&self, disk: DiskId, shard_dir: &Path, now: i64) {
        let mut s = self.get(disk, shard_dir);
        s.deep_started_at = None;
        s.deep_volume = 0;
        s.deep_done_at = Some(now);
        self.put(disk, shard_dir, s);
    }

    /// The operator asks for a deep run (or a new light round) on `disk`.
    pub fn request(&self, disk: DiskId, deep: bool) {
        let mut r = self.requested.lock().unwrap_or_else(|p| p.into_inner());
        if r.len() < 256 && !r.contains(&(disk, deep)) {
            r.push((disk, deep));
        }
    }

    /// A deep run of `disk` owed and kept in its file: it survives a restart until it starts.
    pub fn request_deep_kept(&self, disk: DiskId, shard_dir: &Path) {
        let mut s = self.get(disk, shard_dir);
        if !s.deep_requested {
            s.deep_requested = true;
            self.put(disk, shard_dir, s);
        }
    }

    fn take_request(&self, disk: DiskId) -> Option<bool> {
        let mut r = self.requested.lock().unwrap_or_else(|p| p.into_inner());
        let i = r.iter().position(|(d, _)| *d == disk)?;
        Some(r.remove(i).1)
    }
}

/// The light check of one sealed volume: each header against the index, then every live row of
/// the volume against an intact header, when the bytes do not add up.
pub fn light_volume(
    shard_dir: &Path,
    index_path: &Path,
    icfg: IndexConfig,
    disk: DiskId,
    volume: u32,
    budgets: &Budgets,
) -> io::Result<(u64, Vec<Finding>, Doubts)> {
    let ix = Index::open_reader(index_path, icfg)?;
    let path = volume_path(shard_dir, volume);
    let mut matched = 0u64;
    let mut findings = Vec::new();
    let mut doubts = Doubts::default();
    let end = scan(&path, 0, u64::MAX, |found| {
        let h = &found.header;
        budgets.disk_blocking(
            disk,
            azlin_proto::units::ByteSize::of_len(SHARD_HEADER_LEN),
            1,
        );
        if h.is_tombstone() || h.is_void() {
            return Ok(());
        }
        let key = ShardKey {
            pg: h.pg,
            chunk: h.chunk,
            pos: h.pos,
        };
        if let Some(e) = ix.live(&key)? {
            if e.volume == volume && e.offset == found.offset {
                if e.len == h.len && e.blake3 == h.blake3 {
                    matched = matched.saturating_add(shard_needle_size(e.len));
                } else if findings.len() < MAX_FINDINGS {
                    // one read of the header: the needle is read again from the device before it
                    // is a finding (X-DELTA-NODE2-1)
                    match settle_row(&path, found.offset, &key, e.len, &e.blake3) {
                        Settled::Bad => findings.push(Finding {
                            key,
                            blake3: e.blake3,
                            volume,
                            offset: found.offset,
                            what: "its header names another length or hash than its index row",
                        }),
                        Settled::Whole => {
                            doubts.transient = doubts.transient.saturating_add(1);
                            matched = matched.saturating_add(shard_needle_size(e.len));
                        }
                        Settled::Unread(_) => {
                            doubts.unread = doubts.unread.saturating_add(1);
                            matched = matched.saturating_add(shard_needle_size(e.len));
                        }
                    }
                }
            }
        }
        Ok(())
    })?;
    let live = ix
        .volumes()?
        .into_iter()
        .find(|v| v.id == volume)
        .map(|v| v.live)
        .unwrap_or(0);
    if live != matched {
        // a row points at a place without its shard's header: find which
        ix.for_live_in_volume(volume, |e| {
            let ok = header_at(&path, e.offset).ok().flatten().is_some_and(|h| {
                h.pg == e.key.pg
                    && h.chunk == e.key.chunk
                    && h.pos == e.key.pos
                    && h.len == e.len
                    && h.blake3 == e.blake3
                    && !h.is_void()
            });
            if !ok && !findings.iter().any(|f: &Finding| f.key == e.key) {
                // the cheap look at the header failed once: the needle is read again from the
                // device before it is a finding (X-DELTA-NODE2-1)
                match settle_row(&path, e.offset, &e.key, e.len, &e.blake3) {
                    Settled::Bad => findings.push(Finding {
                        key: e.key,
                        blake3: e.blake3,
                        volume,
                        offset: e.offset,
                        what: "its index row points at a place without its header",
                    }),
                    Settled::Whole => doubts.transient = doubts.transient.saturating_add(1),
                    Settled::Unread(_) => doubts.unread = doubts.unread.saturating_add(1),
                }
            }
            findings.len() < MAX_FINDINGS
        })?;
    }
    Ok((end.needles, findings, doubts))
}

/// The deep check of one volume: every needle's bytes against its hashes, up to `limit` (the
/// index's end of a volume that still takes writes: what lies past it may be half written).
pub fn deep_volume(
    shard_dir: &Path,
    index_path: &Path,
    icfg: IndexConfig,
    disk: DiskId,
    volume: u32,
    limit: u64,
    budgets: &Budgets,
) -> io::Result<(u64, Vec<Finding>, Doubts)> {
    let ix = Index::open_reader(index_path, icfg)?;
    let path = volume_path(shard_dir, volume);
    let mut findings = Vec::new();
    let mut doubts = Doubts::default();
    let end = scan(&path, 0, 0, |found| {
        let h = &found.header;
        if found.offset >= limit {
            return Ok(());
        }
        budgets.disk_blocking(
            disk,
            azlin_proto::units::ByteSize::new(shard_needle_size(h.len)),
            0,
        );
        if found.intact || h.is_tombstone() || h.is_void() {
            return Ok(());
        }
        let key = ShardKey {
            pg: h.pg,
            chunk: h.chunk,
            pos: h.pos,
        };
        if let Some(e) = ix.live(&key)? {
            if e.volume == volume && e.offset == found.offset && findings.len() < MAX_FINDINGS {
                // the scan's read is one read, and a finding is acted on at once (the shard is
                // voided, for good): the needle is read again from the device first
                // (X-DELTA-NODE2-1)
                match settle_row(&path, found.offset, &key, e.len, &e.blake3) {
                    Settled::Bad => findings.push(Finding {
                        key,
                        blake3: e.blake3,
                        volume,
                        offset: found.offset,
                        what: "its bytes do not match their hash",
                    }),
                    Settled::Whole => doubts.transient = doubts.transient.saturating_add(1),
                    Settled::Unread(_) => doubts.unread = doubts.unread.saturating_add(1),
                }
            }
        }
        Ok(())
    })?;
    Ok((end.needles, findings, doubts))
}

/// One scrub step on this server's `disk`: the next volume of the deep run when one is due (or
/// asked for), else the next sealed volume of the light round. Findings are forgotten right away.
pub async fn step(
    store: &ShardStore,
    state: &ScrubState,
    budgets: Arc<Budgets>,
    disk: DiskId,
    now: i64,
) -> io::Result<Step> {
    let (shard_dir, index_path) = store
        .paths(disk)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
    let mut s = state.get(disk, &shard_dir);
    match state.take_request(disk) {
        Some(true) => {
            s.deep_started_at = None;
            s.deep_done_at = None;
        }
        Some(false) => {
            s.light_volume = 0;
            s.light_started_at = None;
        }
        None => {}
    }
    if s.deep_requested && s.deep_started_at.is_none() {
        // the owed run starts now (kept as started below, so a restart goes on with it)
        s.deep_requested = false;
        s.deep_done_at = None;
    }
    let volumes = store.volumes(disk).await?;
    let deep = s.deep_due(now);
    // the light round reads the sealed volumes; the deep run also the one still taking writes,
    // up to its index's end (a fresh shard there, a parity shard above all, is read by nothing
    // else until the volume seals)
    let sealed: Vec<(u32, u64)> = volumes
        .iter()
        .filter(|v| v.sealed || (deep && v.bytes > 0))
        .map(|v| (v.id, v.bytes))
        .collect();
    if deep && s.deep_started_at.is_none() {
        s.deep_started_at = Some(now);
        s.deep_volume = 0;
        s.deep_bytes_done = 0;
        s.deep_bytes_total = sealed.iter().map(|(_, b)| *b).sum();
    }
    if !deep && s.light_started_at.is_none() {
        s.light_started_at = Some(now);
    }
    let after = if deep { s.deep_volume } else { s.light_volume };
    let next = sealed.iter().find(|(v, _)| *v > after).copied();
    let mut out = Step {
        deep,
        ..Step::default()
    };
    let Some((volume, bytes)) = next else {
        // the round is over: none of the sealed volumes is after the last one checked
        if deep {
            s.deep_started_at = None;
            s.deep_done_at = Some(now);
            log::info!(target: "azlin::scrub", "disk {disk}: the deep scrub ended");
        } else {
            s.light_volume = 0;
            s.light_started_at = None;
            s.light_done_at = Some(now);
        }
        state.put(disk, &shard_dir, s);
        return Ok(out);
    };
    out.volume = Some(volume);
    if volume_gone(&volume_path(&shard_dir, volume))? {
        // the index names a volume the disk does not hold: its rows go (their shards read as
        // missing and get rebuilt) and the round goes on, instead of failing here every step
        out.forgotten = store.forget_volume(disk, volume).await?;
        if deep {
            s.deep_volume = volume;
        } else {
            s.light_volume = volume;
        }
        state.put(disk, &shard_dir, s);
        return Ok(out);
    }
    let icfg = IndexConfig {
        ..store.config().index
    };
    let (dir, ix, b) = (shard_dir.clone(), index_path.clone(), budgets.clone());
    let (needles, findings, doubts) = tokio::task::spawn_blocking(move || {
        if deep {
            deep_volume(&dir, &ix, icfg, disk, volume, bytes, &b)
        } else {
            light_volume(&dir, &ix, icfg, disk, volume, &b)
        }
    })
    .await
    .map_err(io::Error::other)??;
    out.needles = needles;
    out.transient = doubts.transient;
    out.unread = doubts.unread;
    for f in &findings {
        // at the place the scan found it bad: a shard rebuilt at a new place meanwhile is the good
        // copy and stays (REVIEW28 B6-5)
        match store
            .forget_at(disk, &f.key, Some(f.blake3), (f.volume, f.offset))
            .await
        {
            Ok(true) => out.forgotten = out.forgotten.saturating_add(1),
            Ok(false) => {}
            // the writer's cap on bad-shard take-outs is used up (its own event said so): the rest
            // of these findings are found again by a later round, and count toward the disk's
            // drain advice either way (REVIEW28 B6-6)
            Err(e) if e.kind() == io::ErrorKind::QuotaExceeded => break,
            Err(e) => crate::event!(
                log::Level::Error,
                "scrub",
                "disk {disk}: a bad shard of group {} could not be taken out: {e}",
                f.key.pg
            ),
        }
    }
    if doubts != Doubts::default() {
        crate::event!(
            log::Level::Warn,
            "scrub",
            "disk {disk} v{volume:08x}: {} needles failed a first read and passed a second from the device (nothing taken out), {} could not be read twice (kept; they count toward the disk's health): look at the disk's cable and controller",
            doubts.transient,
            doubts.unread
        );
    }
    if let Some(f) = findings.first() {
        crate::event!(
            log::Level::Warn,
            "scrub_finding",
            "disk {disk} v{volume:08x}: the {} scrub found {} bad shards ({} taken out to be \
             rebuilt), the first in group {} at {}: {}",
            if deep { "deep" } else { "light" },
            findings.len(),
            out.forgotten,
            f.key.pg,
            f.offset,
            f.what
        );
    }
    out.findings = findings;
    s.findings = s.findings.saturating_add(out.findings.len() as u64);
    if deep {
        s.deep_volume = volume;
        s.deep_bytes_done = s.deep_bytes_done.saturating_add(bytes);
    } else {
        s.light_volume = volume;
    }
    state.put(disk, &shard_dir, s);
    Ok(out)
}

/// Whether the volume file at `path` is not there.
fn volume_gone(path: &Path) -> io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
#[path = "scrub_tests.rs"]
mod tests;
