//! Scrubbing this server's disks, each on its own, locally: no data leaves the server.
//!
//! - The light scrub walks the sealed volumes round and round reading only the needle headers,
//!   and checks them against the disk's index: every live row must point at an intact header of
//!   its own shard with its length and hash. It costs a seek per shard and no payload reads. It walks
//!   too a volume the rebuild left unsealed at a page the disk would not hand over, unless that is the
//!   newest volume, the one taking writes (X-DELTA-NODE8-4).
//! - The deep scrub reads every byte of every sealed volume, and of the volume still taking writes
//!   up to its index's end, and checks each shard against its BLAKE3 and its 64 KiB block
//!   hashes, once every 4 weeks per disk.
//!
//! A shard found bad is forgotten (its needle marked void, its row dropped), which takes it out
//! of its group's digest: the acting server's next survey sees the group short of a shard and
//! rebuilds it. A shard the disk will not hand over at all (an I/O error through all the looks of
//! [`settle_unread`], half a minute apart) is UNLISTED: its row is dropped the same way, so the
//! group rebuilds the position, and its needle is left exactly as it is (X-DELTA-NODE3-1). Every
//! finding is an event. Both scrubs pay the disk's background budget and step one volume at a
//! time, keeping their place in `scrub.json` in the disk's shard directory, so a restart goes on
//! where it stopped.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use azlin_proto::needle::{shard_needle_size, SHARD_HEADER_LEN};
use azlin_proto::pghealth::DEEP_SCRUB_SECS;
use azlin_proto::placement::DiskId;
use azlin_proto::shard::ShardKey;
use azlin_proto::units::{NodeClock, UnixSecs};
use serde::{Deserialize, Serialize};

use super::budget::Budgets;
use crate::s3d::store::shard::index::{Entry, Index, IndexConfig};
use crate::s3d::store::shard::volume::{
    header_at, scan, settle_row, settle_unread, volume_path, Doubt, Patience, Repeated, Settled,
    UNREAD_LOOKS,
};
use crate::s3d::store::shard::ShardStore;

/// Where a disk keeps its scrub's place, in its shard directory.
pub const SCRUB_FILE: &str = "scrub.json";
/// Findings one volume step acts on; past it the rest wait for the next pass over the volume.
const MAX_FINDINGS: usize = 10_000;
/// What a finding says of a shard the deep scrub read after the walk of its volume had stopped.
const WALK_STOPPED: &str =
    "the walk of its volume stopped before it and its needle does not check out";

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
            || self.deep_done_at.is_none_or(|t| {
                crate::util::stamp::due(
                    azlin_proto::units::UnixSecs::<azlin_proto::units::NodeClock>::new(t),
                    azlin_proto::units::UnixSecs::new(now),
                    DEEP_SCRUB_SECS,
                )
            })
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
    /// Shards the disk would not hand over in any of the looks (an I/O error every time, half a
    /// minute apart): unlisted - their rows dropped, so their groups rebuild them; the needles stay
    /// as they are (X-DELTA-NODE3-1).
    pub unlisted: u64,
    /// Shards the disk would not hand over that are kept for now: their unlisting was refused (the
    /// disk's cap on shards taken out is used up) or failed; a later round looks at them again.
    pub unread: u64,
    /// Shards the step could not look at because this server was short of file descriptors or memory:
    /// kept, asked again by a later round, and counted nowhere - they say nothing about the disk
    /// (X-DELTA-NODE5-9), so they are not in [`Step::bad_needles`].
    pub short: u64,
}

impl Step {
    /// What `more` did joins what this step did.
    fn merge(&mut self, more: Step) {
        self.findings.extend(more.findings);
        self.forgotten = self.forgotten.saturating_add(more.forgotten);
        self.transient = self.transient.saturating_add(more.transient);
        self.unlisted = self.unlisted.saturating_add(more.unlisted);
        self.unread = self.unread.saturating_add(more.unread);
        self.short = self.short.saturating_add(more.short);
    }

    /// What the step adds to the disk's weekly count of bad needles, the counter the monitor's drain
    /// rule reads (`azlin_proto::disklife::monitor::Limits::scrub_bad_week`): the shards found bad,
    /// and the shards the disk would not hand over (unlisted, or kept for now). Each counts once, when
    /// it is found: an unlisted shard is rebuilt and is not found again; one that stays unread is
    /// found again by every later round, as before (X-DELTA-NODE3-1).
    pub fn bad_needles(&self) -> u64 {
        u64::try_from(self.findings.len())
            .unwrap_or(u64::MAX)
            .saturating_add(self.unlisted)
            .saturating_add(self.unread)
    }
}

/// What the check of one volume found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Looked {
    /// Needles looked at.
    pub needles: u64,
    /// Shards bad on the device: to be forgotten.
    pub findings: Vec<Finding>,
    /// Needles whose first read failed its check and whose later look, from the device, was whole.
    pub transient: u64,
    /// Shards the disk would not hand over in all the looks of [`settle_unread`]: to be unlisted.
    pub unreadable: Vec<Finding>,
    /// Shards a look could not be made at because the server was short of file descriptors or memory:
    /// kept, nothing is decided on them (X-DELTA-NODE5-9).
    pub short: u64,
}

impl Looked {
    /// Settles the needles the disk would not hand over on their first look from the device
    /// (`doubts`, each with what the finding would say) by the one policy, all together (one pause for
    /// the volume's whole batch): whole after all is a transient, bad on the device is a finding
    /// (while there is room for one), and unreadable in every look is a shard to unlist.
    fn settle(&mut self, shard_dir: &Path, doubts: Vec<(Doubt, &'static str)>) {
        let (doubted, what): (Vec<Doubt>, Vec<&'static str>) = doubts.into_iter().unzip();
        let verdicts = settle_unread(shard_dir, &doubted, Patience::Waits);
        for ((d, what), verdict) in doubted.into_iter().zip(what).zip(verdicts) {
            let finding = |what: &'static str| Finding {
                key: d.key,
                blake3: d.blake3,
                volume: d.volume,
                offset: d.offset,
                what,
            };
            match verdict {
                Repeated::Whole => self.transient = self.transient.saturating_add(1),
                Repeated::Bad if self.findings.len() < MAX_FINDINGS => {
                    self.findings.push(finding(what));
                }
                Repeated::Bad => {}
                Repeated::Unreadable(_) if self.unreadable.len() < MAX_FINDINGS => {
                    self.unreadable.push(finding(
                        "the disk would not hand its needle over in any look",
                    ));
                }
                Repeated::Unreadable(_) => {}
                // the server ran short: no look of the disk's, nothing decided, nothing counted
                Repeated::Shortage(_) => self.short = self.short.saturating_add(1),
            }
        }
    }
}

/// The scrubs' state of this server's disks, cached from their files.
#[derive(Default)]
pub struct ScrubState {
    disks: Mutex<HashMap<DiskId, DiskScrub>>,
    /// Deep runs the operator asked for (`azctl scrub start --disk D --deep`), and light rounds
    /// to start over.
    requested: Mutex<Vec<(DiskId, bool)>>,
    /// The bad or unreadable needles a compaction took out of a disk's index, until the scrub's loop
    /// has told the disk's repair signal ([`ScrubState::note_bad`], [`ScrubState::take_bad`]).
    bad: Mutex<HashMap<DiskId, u64>>,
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

    /// A compaction took `n` shards out of `disk`'s index - bytes that failed their checks, or that the
    /// disk would not hand over in any look (X-NODE3-L-2): they count toward the disk's weekly count of
    /// bad needles, the drain rule's, like the ones a scrub finds. The engine holds no disk record, so
    /// the count waits here until the scrub's loop takes it ([`ScrubState::take_bad`]).
    pub fn note_bad(&self, disk: DiskId, n: u64) {
        if n == 0 {
            return;
        }
        let mut m = self.bad.lock().unwrap_or_else(|p| p.into_inner());
        let e = m.entry(disk).or_insert(0);
        *e = e.saturating_add(n);
    }

    /// What [`ScrubState::note_bad`] kept for `disk` since the last call, and forgets it.
    pub fn take_bad(&self, disk: DiskId) -> u64 {
        self.bad
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&disk)
            .unwrap_or(0)
    }

    fn take_request(&self, disk: DiskId) -> Option<bool> {
        let mut r = self.requested.lock().unwrap_or_else(|p| p.into_inner());
        let i = r.iter().position(|(d, _)| *d == disk)?;
        Some(r.remove(i).1)
    }
}

/// A needle the device would not hand over on a look from it: what [`Looked::settle`] judges.
fn doubt(key: ShardKey, volume: u32, offset: u64, e: &Entry, why: String) -> Doubt {
    Doubt {
        key,
        volume,
        offset,
        len: e.len,
        blake3: e.blake3,
        why,
    }
}

/// The light check of one sealed volume: each header against the index, then every live row of the
/// volume against an intact header, when the bytes do not add up.
pub fn light_volume(
    shard_dir: &Path,
    index_path: &Path,
    icfg: IndexConfig,
    disk: DiskId,
    volume: u32,
    budgets: &Budgets,
) -> io::Result<Looked> {
    let ix = Index::open_reader(index_path, icfg)?;
    let path = volume_path(shard_dir, volume);
    let mut matched = 0u64;
    let mut looked = Looked::default();
    // the needles the device would not hand over on the look from it, with what a finding would say:
    // judged together once the volume is walked
    let mut doubts: Vec<(Doubt, &'static str)> = Vec::new();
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
                } else if looked.findings.len() < MAX_FINDINGS && doubts.len() < MAX_FINDINGS {
                    // one read of the header: the needle is read again from the device before it
                    // is a finding (X-DELTA-NODE2-1)
                    match settle_row(&path, found.offset, &key, e.len, &e.blake3) {
                        Settled::Bad => looked.findings.push(Finding {
                            key,
                            blake3: e.blake3,
                            volume,
                            offset: found.offset,
                            what: "its header names another length or hash than its index row",
                        }),
                        Settled::Whole => {
                            looked.transient = looked.transient.saturating_add(1);
                            matched = matched.saturating_add(shard_needle_size(e.len));
                        }
                        Settled::Unread(why) => {
                            doubts.push((
                                doubt(key, volume, found.offset, &e, why),
                                "its header names another length or hash than its index row",
                            ));
                            matched = matched.saturating_add(shard_needle_size(e.len));
                        }
                        // the server ran short: no look was made and nothing is decided - the shard is
                        // kept and a later round asks again (X-DELTA-NODE5-9)
                        Settled::Short(_) => {
                            looked.short = looked.short.saturating_add(1);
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
            if !ok
                && !looked.findings.iter().any(|f: &Finding| f.key == e.key)
                && !doubts.iter().any(|(d, _)| d.key == e.key)
            {
                // the cheap look at the header failed once: the needle is read again from the
                // device before it is a finding (X-DELTA-NODE2-1)
                match settle_row(&path, e.offset, &e.key, e.len, &e.blake3) {
                    Settled::Bad => looked.findings.push(Finding {
                        key: e.key,
                        blake3: e.blake3,
                        volume,
                        offset: e.offset,
                        what: "its index row points at a place without its header",
                    }),
                    Settled::Whole => looked.transient = looked.transient.saturating_add(1),
                    Settled::Unread(why) => doubts.push((
                        doubt(e.key, volume, e.offset, e, why),
                        "its index row points at a place without its header",
                    )),
                    Settled::Short(_) => looked.short = looked.short.saturating_add(1),
                }
            }
            looked.findings.len() < MAX_FINDINGS && doubts.len() < MAX_FINDINGS
        })?;
    }
    looked.needles = end.needles;
    looked.settle(shard_dir, doubts);
    Ok(looked)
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
) -> io::Result<Looked> {
    let ix = Index::open_reader(index_path, icfg)?;
    let path = volume_path(shard_dir, volume);
    let mut looked = Looked::default();
    let mut doubts: Vec<(Doubt, &'static str)> = Vec::new();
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
            if e.volume == volume
                && e.offset == found.offset
                && looked.findings.len() < MAX_FINDINGS
                && doubts.len() < MAX_FINDINGS
            {
                // the scan's read is one read, and a finding is acted on at once (the shard is
                // voided, for good): the needle is read again from the device first
                // (X-DELTA-NODE2-1)
                match settle_row(&path, found.offset, &key, e.len, &e.blake3) {
                    Settled::Bad => looked.findings.push(Finding {
                        key,
                        blake3: e.blake3,
                        volume,
                        offset: found.offset,
                        what: "its bytes do not match their hash",
                    }),
                    Settled::Whole => looked.transient = looked.transient.saturating_add(1),
                    // not kept for ever: looked at again, half a minute later, by the one policy
                    // (X-DELTA-NODE3-1)
                    Settled::Unread(why) => doubts.push((
                        doubt(key, volume, found.offset, &e, why),
                        "its bytes do not match their hash",
                    )),
                    Settled::Short(_) => looked.short = looked.short.saturating_add(1),
                }
            }
        }
        Ok(())
    })?;
    looked.needles = end.needles;
    // The walk stopped before the end of what the index holds of this volume: at a header the disk
    // would not hand over, or one that does not decode. The needles from there on were never read,
    // so every live row of the volume that lies at or after the stop is read whole here - a payload
    // that fails its check is a finding, one the disk will not hand over a doubt for the policy - and
    // the deep scrub keeps its word that every byte of the volume is read (X-DELTA-NODE5-2). The
    // walk's own end is what a clean volume reaches, so a volume without a break costs nothing.
    if end.end < limit {
        ix.for_live_in_volume(volume, |e| {
            if e.offset >= end.end && e.offset < limit {
                budgets.disk_blocking(
                    disk,
                    azlin_proto::units::ByteSize::new(shard_needle_size(e.len)),
                    0,
                );
                looked.needles = looked.needles.saturating_add(1);
                match settle_row(&path, e.offset, &e.key, e.len, &e.blake3) {
                    Settled::Whole => {}
                    Settled::Bad => looked.findings.push(Finding {
                        key: e.key,
                        blake3: e.blake3,
                        volume,
                        offset: e.offset,
                        what: WALK_STOPPED,
                    }),
                    Settled::Unread(why) => {
                        doubts.push((doubt(e.key, volume, e.offset, e, why), WALK_STOPPED));
                    }
                    Settled::Short(_) => looked.short = looked.short.saturating_add(1),
                }
            }
            looked.findings.len() < MAX_FINDINGS && doubts.len() < MAX_FINDINGS
        })?;
    }
    looked.settle(shard_dir, doubts);
    Ok(looked)
}

/// One scrub step on this server's `disk`: first the shards reads met I/O errors on since the last step
/// ([`settle_hints`], X-NODE3-L-1), then the next volume of the deep run when one is due (or asked
/// for), else the next volume of the light round (a sealed one, or an unsealed one that is not the
/// newest). Findings are forgotten right away.
pub async fn step(
    store: &ShardStore,
    state: &ScrubState,
    budgets: Arc<Budgets>,
    disk: DiskId,
    now: i64,
) -> io::Result<Step> {
    let hinted = settle_hints(store, state, disk).await?;
    match step_volume(store, state, budgets, disk, UnixSecs::<NodeClock>::new(now)).await {
        Ok(mut out) => {
            out.merge(hinted);
            Ok(out)
        }
        Err(e) => {
            // the disk was taken out meanwhile (a compaction): what the hints did still counts toward its
            // weekly count of bad needles, which the loop tells with its next pass
            state.note_bad(disk, hinted.bad_needles());
            Err(e)
        }
    }
}

/// The shards reads met I/O errors on since the last step, judged now by the policy ([`settle_unread`]:
/// three looks from the device, half a minute apart) instead of at the next deep run: whole after all is
/// nothing, bytes that come back wrong are a finding the writer looks at again, and a shard no look could
/// read is unlisted - taken out as a volume's own check takes them ([`take_out`]). A read answers
/// `Unreadable` and keeps the copy (one failed read is nobody's verdict); this is what then decides
/// (X-NODE3-L-1: it waited for the next deep run, up to four weeks off).
async fn settle_hints(store: &ShardStore, state: &ScrubState, disk: DiskId) -> io::Result<Step> {
    let hints = store.take_unread(disk);
    if hints.is_empty() {
        return Ok(Step::default());
    }
    let (shard_dir, _) = store
        .paths(disk)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such disk"))?;
    let doubts: Vec<(Doubt, &'static str)> = hints
        .into_iter()
        .map(|u| {
            (
                Doubt {
                    key: u.key,
                    volume: u.volume,
                    offset: u.offset,
                    len: u.len,
                    blake3: u.blake3,
                    why: u.why,
                },
                "a read of its bytes met an error that stayed",
            )
        })
        .collect();
    let dir = shard_dir.clone();
    // the looks wait half a minute between them: on a blocking thread, never on the runtime's
    let looked = tokio::task::spawn_blocking(move || {
        let mut looked = Looked::default();
        looked.settle(&dir, doubts);
        looked
    })
    .await
    .map_err(io::Error::other)?;
    let mut out = Step {
        transient: looked.transient,
        short: looked.short,
        ..Step::default()
    };
    take_out(store, disk, &looked.findings, &looked.unreadable, &mut out).await;
    out.findings = looked.findings;
    let mut s = state.get(disk, &shard_dir);
    s.findings = s
        .findings
        .saturating_add(out.findings.len() as u64)
        .saturating_add(out.unlisted);
    state.put(disk, &shard_dir, s);
    Ok(out)
}

/// [`step`]'s check of one volume (the deep run's or the light round's).
async fn step_volume(
    store: &ShardStore,
    state: &ScrubState,
    budgets: Arc<Budgets>,
    disk: DiskId,
    now: UnixSecs<NodeClock>,
) -> io::Result<Step> {
    let now = now.get();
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
    // the light round reads the sealed volumes and every other volume but the newest, the one taking
    // writes: the rebuild leaves a volume unsealed at a page the disk would not hand over
    // (X-DELTA-NODE6-2), and the disk with a failing page is the one whose other rows most need
    // the cheap round (X-DELTA-NODE8-4); the deep run also the one still taking writes, up to its
    // index's end (a fresh shard there, a parity shard above all, is read by nothing else until
    // the volume seals)
    let newest = volumes.last().map(|v| v.id);
    let sealed: Vec<(u32, u64)> = volumes
        .iter()
        .filter(|v| v.sealed || (v.bytes > 0 && (deep || Some(v.id) != newest)))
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
    // the looks of the policy wait half a minute between them: on a blocking thread, never on the
    // runtime's
    let looked = tokio::task::spawn_blocking(move || {
        if deep {
            deep_volume(&dir, &ix, icfg, disk, volume, bytes, &b)
        } else {
            light_volume(&dir, &ix, icfg, disk, volume, &b)
        }
    })
    .await
    .map_err(io::Error::other)??;
    let Looked {
        needles,
        findings,
        transient,
        unreadable,
        short,
    } = looked;
    out.needles = needles;
    out.transient = transient;
    out.short = short;
    take_out(store, disk, &findings, &unreadable, &mut out).await;
    if transient > 0 || !unreadable.is_empty() {
        crate::event!(
            log::Level::Warn,
            "scrub",
            "disk {disk} v{volume:08x}: {transient} needles failed a first read and passed a later one from the device (nothing taken out); {} could not be read in {UNREAD_LOOKS} looks and are unlisted (their needles stay as they are, and their groups rebuild them from the others), {} more are kept for now: look at the disk's cable and controller",
            out.unlisted,
            out.unread
        );
    }
    if short > 0 {
        // not the disk's: the server could not make the looks, and the shards are kept as they are
        crate::event!(
            log::Level::Warn,
            "scrub",
            "disk {disk} v{volume:08x}: {short} needles could not be looked at because this server is short of file descriptors or memory: they are kept as they are, nothing is counted against the disk, and a later round looks at them again"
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
    s.findings = s
        .findings
        .saturating_add(out.findings.len() as u64)
        .saturating_add(out.unlisted);
    if deep {
        s.deep_volume = volume;
        s.deep_bytes_done = s.deep_bytes_done.saturating_add(bytes);
    } else {
        s.light_volume = volume;
    }
    state.put(disk, &shard_dir, s);
    Ok(out)
}

/// What a check found, acted on: the bad shards `findings` are forgotten (the writer reads each needle again
/// before it voids it) and the shards the disk would not hand over in any look, `unreadable`, are unlisted,
/// into `out`'s counts. Used by a volume's check ([`step_volume`]) and by the shards reads met errors on
/// ([`settle_hints`]).
async fn take_out(
    store: &ShardStore,
    disk: DiskId,
    findings: &[Finding],
    unreadable: &[Finding],
    out: &mut Step,
) {
    for f in findings {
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
    // the shards the disk would not hand over in any look: unlisted, so the group rebuilds them
    // (the needle is left as it is: nothing here is irreversible). Same cap as a void; what it
    // refuses stays listed and is found again by a later round (X-DELTA-NODE3-1)
    for (i, f) in unreadable.iter().enumerate() {
        match store
            .unlist_at(disk, &f.key, f.blake3, (f.volume, f.offset))
            .await
        {
            Ok(true) => out.unlisted = out.unlisted.saturating_add(1),
            Ok(false) => {}
            Err(e) if e.kind() == io::ErrorKind::QuotaExceeded => {
                out.unread = out
                    .unread
                    .saturating_add(u64::try_from(unreadable.len() - i).unwrap_or(u64::MAX));
                break;
            }
            Err(e) => {
                out.unread = out.unread.saturating_add(1);
                crate::event!(
                    log::Level::Error,
                    "scrub",
                    "disk {disk}: a shard of group {} the disk would not hand over could not be unlisted: {e}",
                    f.key.pg
                );
            }
        }
    }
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
