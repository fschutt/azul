//! Bringing a disk's index in line with its volumes when the disk opens: after a clean stop it
//! is in line already, after a crash the volumes may hold needles the index has not seen, and a
//! lost or broken index is rebuilt from the volumes.
//!
//! Only volumes that still take appends are scanned, from where their row says the index ends;
//! sealed volumes are complete in the index. A rebuild scans them all. Payloads are checked where
//! a crash can have torn them: everything past the index's end, and in a rebuild the two newest
//! volumes (a batch can end one volume and start the next). A needle found torn is marked void on
//! the disk, so every later scan, a rebuild too, reads the same decision there.
//!
//! The newest volume takes the next appends unless an intact needle lies past its end (then a
//! needle in its middle is broken, and appending would overwrite synced shards) or the disk would
//! not hand over a page at its end (a header that is there but does not read: X-DELTA-NODE5-2).
//! Every other volume is sealed - except one whose walk ended at a page the disk would not hand over:
//! the walk asks again after a pause first (the opening waits, the writer's catch-up never does), and a
//! volume that still ends there stays UNSEALED, so the next open scans it from the break again and the
//! compaction (sealed volumes only) leaves it alone (X-DELTA-NODE6-2). What a crash left after the newest
//! volume's end is cleared.
//!
//! A volume is synced before it is scanned: a crash between a batch's append and its sync leaves
//! needles that are only in the page cache, and once they are indexed a repeat of the put is
//! answered from the index (with a receipt) without another sync. A volume the index names but
//! the disk does not hold (an index taken back from its copy after a compaction removed volumes)
//! has its rows forgotten first, so its shards read as missing and get rebuilt, and the copies a
//! compaction wrote elsewhere are indexed as the live ones.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use azlin_proto::shard::ShardKey;
use azlin_proto::units::ByteSize;

use super::index::{Applied, Change, Index};
use super::volume::{
    pause, scan, second_look, settle_unread, void_needle, volume_numbers, volume_path, Doubt, Flaw,
    Found, Patience, Repeated, Volume, UNREAD_GAP, UNREAD_LOOKS,
};
use crate::s3d::store::faults::Faults;
use crate::s3d::store::volume::open_with;
use crate::util::ioclass::IoClass;

/// Needles applied to the index per transaction during a scan, so a rebuild of millions of
/// needles holds only this many in memory.
const APPLY_BATCH: usize = 4096;

/// The most volumes one open waits for ([`UNREAD_LOOKS`] - 1 pauses of [`UNREAD_GAP`] each) after the walk ended at a
/// header page the disk would not hand over and still did: a disk that fails the page of many volumes is a dead disk, and
/// an open that waited a minute for each of thousands of volumes would never end. The volumes after that end at the
/// break at once, stay unsealed all the same, and are read again at the next open (X-DELTA-NODE6-2).
const HEADER_WAIT_VOLUMES_MAX: u32 = 8;

/// What opening a disk found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Recovered {
    /// The newest volume and its end, if it takes more appends.
    pub append: Option<(u32, u64)>,
    /// The number the next new volume gets.
    pub next: u32,
    /// Needles the scans went over.
    pub needles: u64,
    /// Torn needles the scans marked void.
    pub voided: u64,
    /// Needles the disk would not hand over in all the looks of [`settle_unread`], and headers it
    /// would not hand over in two looks (the walk ends there): not indexed, and nothing marked on
    /// the disk - their header and bytes stay (X-DELTA-NODE3-1, X-DELTA-NODE5-2).
    pub unreadable: u64,
    /// Needles whose first read failed its check and that this server could not look at again for want of file
    /// descriptors or memory (a shortage says nothing about the needle): not indexed and nothing marked on the disk,
    /// so the retry of a put that named one writes a fresh needle, and their groups rebuild them (X-DELTA-NODE6-5).
    pub short: u64,
    /// At most how many bytes of the volumes lie past a header page the disk would not hand over in all the looks:
    /// not indexed (the file's length less the break's offset: a preallocated volume counts its unwritten space too).
    /// Such a volume stays unsealed, so the next open scans it from the break again (X-DELTA-NODE6-2).
    pub left_out: ByteSize,
    /// Volumes that take no more appends because a needle in their middle is broken, or because a
    /// page at their end would not be read.
    pub dirty: Vec<u32>,
    /// Bytes past the newest volume's last whole needle were cleared: a crash tore its tail.
    pub torn_tail: bool,
    /// Shards the index named that their volume no longer held (a sync the disk lied about, then
    /// a power cut): forgotten, so the PG engine finds them missing here and rebuilds them.
    pub forgotten: u64,
}

/// Brings `index` in line with the volumes in `dir` (a disk's shard directory). `rebuild` empties
/// the index first and scans every volume. `clear_tail` clears what lies after the newest
/// volume's end (when the disk opens; not while its writer runs). `capacity` is the configured
/// volume size; `label` names the disk in the log and its faults, through which each scanned
/// volume is synced. `patience` says whether a needle the disk will not hand over may be judged by
/// looking at it again later ([`Patience::Waits`]: when the disk opens) or must be judged on the
/// spot ([`Patience::Never`]: the writer's own thread catching the index up).
#[allow(clippy::too_many_arguments)]
pub fn recover(
    index: &mut Index,
    dir: &Path,
    rebuild: bool,
    clear_tail: bool,
    capacity: u64,
    label: &str,
    faults: &Faults,
    patience: Patience,
) -> io::Result<Recovered> {
    if rebuild {
        index.clear()?;
    }
    let numbers = volume_numbers(dir)?;
    let mut forgotten = 0u64;
    for v in index.volumes()? {
        if numbers.binary_search(&v.id).is_ok() {
            continue;
        }
        // its rows would read as present but unreadable, so nothing rebuilds them, and a needle
        // a compaction moved elsewhere would count as a dead repeat of them
        let id = v.id;
        let gone = index.forget_volumes(id, id)?;
        forgotten = forgotten.saturating_add(gone);
        crate::event!(
            log::Level::Error,
            "shard_missing",
            "{label}: the index names volume v{id:08x}, which is not on the disk: its rows are \
             forgotten ({gone} live shards were there; they read as missing and are rebuilt)"
        );
    }
    let known: BTreeMap<u32, _> = index.volumes()?.into_iter().map(|v| (v.id, v)).collect();
    let newest = numbers.last().copied();
    let second = numbers.iter().rev().nth(1).copied();
    let next = match newest {
        Some(n) => n
            .checked_add(1)
            .ok_or_else(|| io::Error::other("no volume numbers left"))?,
        None => 1,
    };
    let mut out = Recovered {
        next,
        forgotten,
        ..Default::default()
    };
    // the volumes this open waited for that still end at a header the disk will not hand over
    let mut waited_volumes = 0u32;
    for &n in &numbers {
        let row = known.get(&n);
        if !rebuild && row.is_some_and(|r| r.sealed) {
            continue;
        }
        let path = volume_path(dir, n);
        let mut from = if rebuild {
            0
        } else {
            row.map_or(0, |r| r.bytes)
        };
        let mut verify_from = match (rebuild, Some(n) == newest || Some(n) == second) {
            (false, _) => from,
            (true, true) => 0,
            (true, false) => u64::MAX,
        };
        if !rebuild && row.is_some() && !holds_indexed(&path, from)? {
            // the index would hand out offsets with nothing behind them and appends would
            // start past the real end: this volume is indexed again from its start
            let forgotten = index.forget_volumes(n, n)?;
            out.forgotten = out.forgotten.saturating_add(forgotten);
            // shards a placement group's member should hold are not there: the event of a
            // missing shard, which the light scrub raises too when a member lacks one
            crate::event!(
                log::Level::Error,
                "shard_missing",
                "{label}: v{n:08x}: the index names needles the volume does not hold (a sync \
                 the disk lied about, then a power cut); indexed again from its start \
                 ({forgotten} shards were indexed there)"
            );
            from = 0;
            verify_from = 0;
        }
        // what a crash left unsynced is made durable before anything of it is indexed
        let file = open_with(&path, std::fs::OpenOptions::new().read(true).write(true))?;
        faults.sync(label, &path, &file)?;
        drop(file);
        let mut changes = vec![Change::Volume(n)];
        let mut voided = 0u64;
        // needles whose first read failed its check and that the server could not look at again: not indexed
        let mut short = 0u64;
        // the needles the device would not hand over on the second look: their changes wait for the
        // verdict of `settle_unread`, which comes once for the volume, not once for each
        let mut doubts: Vec<Doubt> = Vec::new();
        let mut waiting: Vec<Found> = Vec::new();
        let mut visit = |found: Found| -> io::Result<()> {
            let mut found = found;
            if !found.intact && !found.header.is_void() {
                // the scan's read is one read: a needle is voided - for good - only when the same
                // needle read again from the device fails the check too. One that is whole is
                // indexed as it is. One the device cannot hand over is no verdict yet: a flaky
                // cable fails it now and not in half a minute, a bad sector fails it always
                // (X-DELTA-NODE3-1, below)
                match second_look(&path, &found) {
                    Ok(()) => {
                        found.intact = true;
                        log::warn!(
                            target: "azlin::disk",
                            "{label}: v{n:08x}@{}: the scan's read failed its check and the same needle read again from the device is whole: indexed",
                            found.offset
                        );
                    }
                    // the server ran short of file descriptors or memory: that says nothing about the
                    // needle, and nothing is decided on it (X-DELTA-NODE5-9) - but the scan's read of it FAILED
                    // its check, and a torn tail needle that was never receipted is not one to index on no
                    // verdict: the retry of its put would find the row and be answered with a receipt for torn
                    // bytes. It is left out of the index like one the disk would not hand over, nothing marked
                    // on the disk: a retry writes a fresh needle and its group rebuilds a lost copy
                    // (X-DELTA-NODE6-5)
                    Err(Flaw::Io(e)) if IoClass::of(&e).is_shortage() => {
                        short += 1;
                        log::warn!(
                            target: "azlin::disk",
                            "{label}: v{n:08x}@{}: the scan's read failed its check and the second look could not be made - this server is short of file descriptors or memory ({e}): not indexed, nothing marked",
                            found.offset
                        );
                    }
                    Err(Flaw::Io(e)) => {
                        let h = &found.header;
                        doubts.push(Doubt {
                            key: ShardKey {
                                pg: h.pg,
                                chunk: h.chunk,
                                pos: h.pos,
                            },
                            volume: n,
                            offset: found.offset,
                            len: h.len,
                            blake3: h.blake3,
                            why: e.to_string(),
                        });
                        waiting.push(found);
                        return Ok(());
                    }
                    Err(Flaw::Bytes(_)) => {
                        void_needle(faults, label, &path, found.offset, &found.header)?;
                        voided += 1;
                        crate::event!(
                            log::Level::Warn,
                            "shard_void",
                            "{label}: v{n:08x}@{}: a torn or broken shard ({} bytes); marked void",
                            found.offset,
                            found.header.len
                        );
                    }
                }
            }
            changes.push(Change::Needle { volume: n, found });
            if changes.len() >= APPLY_BATCH {
                apply_settled(index, &changes, &path, n, label)?;
                changes.clear();
            }
            Ok(())
        };
        let mut end = scan(&path, from, verify_from, &mut visit)?;
        let mut needles = end.needles;
        // A header page the disk would not hand over in two looks ended the walk. The scrubs, the window and the
        // writer judge a needle that will not read by the policy (looks from the device, a pause apart); the
        // opening does the same for the page that decides where the volume goes on: it waits and walks again, up
        // to the policy's looks, before it closes the volume, and a page that reads again indexes the tail
        // (X-DELTA-NODE6-2). The writer's catch-up never waits: its disk's puts wait behind it.
        let mut waits = 0u32;
        while patience == Patience::Waits
            && end.unread == Some(end.end)
            && waits < UNREAD_LOOKS - 1
            && waited_volumes < HEADER_WAIT_VOLUMES_MAX
        {
            waits += 1;
            let at = end.end;
            pause(dir, UNREAD_GAP);
            let again = scan(&path, at, verify_from, &mut visit)?;
            needles = needles.saturating_add(again.needles);
            if again.end > at || again.unread != Some(at) {
                log::warn!(
                    target: "azlin::disk",
                    "{label}: v{n:08x}: the header at {at} read again after {waits} pause(s): the walk went on from it"
                );
            }
            end = again;
        }
        if waits > 0 && end.unread == Some(end.end) {
            waited_volumes += 1;
        }
        // the verdicts on the needles the device would not hand over: whole after all (indexed), or
        // not: left out of the index, so a tail needle that was never receipted is no copy of
        // anything and the retry of its put writes a fresh one, and its header and bytes stay
        // (nothing is voided: a disk that answers again loses nothing by it)
        let verdicts = settle_unread(dir, &doubts, patience);
        let mut unreadable = 0u64;
        for (mut found, verdict) in waiting.into_iter().zip(verdicts) {
            match verdict {
                Repeated::Whole => {
                    found.intact = true;
                    log::warn!(
                        target: "azlin::disk",
                        "{label}: v{n:08x}@{}: the scan's read failed, the second look could not be made and a later one, from the device, is whole: indexed",
                        found.offset
                    );
                }
                // the server ran short at the looks: no verdict - the needle is not indexed either, as above
                // (its first read failed its check: X-DELTA-NODE6-5)
                Repeated::Shortage(why) => {
                    short += 1;
                    log::warn!(
                        target: "azlin::disk",
                        "{label}: v{n:08x}@{}: the looks at the needle could not be made - this server is short of file descriptors or memory ({why}): not indexed, nothing marked",
                        found.offset
                    );
                }
                // bytes that came back wrong after the disk would not hand the needle over: one
                // read of a disk that is not itself, and a void is for good. No verdict of its own,
                // so the needle is left out of the index like an unreadable one, nothing marked
                Repeated::Bad => {
                    unreadable += 1;
                    crate::event!(
                        log::Level::Error,
                        "shard_disk",
                        "{label}: v{n:08x}@{}: the shard could not be read twice and then came back with wrong bytes; it is not indexed and its header and bytes stay: its group rebuilds it from the others",
                        found.offset
                    );
                }
                Repeated::Unreadable(why) => {
                    unreadable += 1;
                    crate::event!(
                        log::Level::Error,
                        "shard_disk",
                        "{label}: v{n:08x}@{}: the shard could not be read in {} looks ({why}); it is not indexed and its header and bytes stay: its group rebuilds it from the others",
                        found.offset,
                        super::volume::UNREAD_LOOKS
                    );
                }
            }
            changes.push(Change::Needle { volume: n, found });
        }
        out.needles = out.needles.saturating_add(needles);
        out.voided = out.voided.saturating_add(voided);
        out.unreadable = out.unreadable.saturating_add(unreadable);
        out.short = out.short.saturating_add(short);
        if end.dirty {
            out.dirty.push(n);
            crate::event!(
                log::Level::Error,
                "shard_volume",
                "{label}: v{n:08x}: an intact needle lies past {}, so a needle before it is \
                 broken; the volume takes no more shards and the needles after the break are not \
                 indexed",
                end.end
            );
        }
        // a header page the disk would not hand over in two looks - and, for the opening, in the looks of the policy
        // after its pauses - ends the walk without an error: the needle there is not indexed (its header and
        // bytes stay, nothing is voided), the volume is closed - what lies at the end is not known, so nothing is
        // appended to it and its tail is not cleared - and the disk opens instead of being left out for one needle
        // (X-DELTA-NODE5-2). The needles after the break are not counted one by one (their headers cannot be
        // read): the bytes past it are, as an upper bound, and the volume is not sealed, so the next open goes
        // on from the break (X-DELTA-NODE6-2)
        if let Some(at) = end.unread {
            if !end.dirty {
                out.dirty.push(n);
            }
            if at == end.end {
                out.unreadable = out.unreadable.saturating_add(1);
                // the length past the break, when the file's length can be read: a length that cannot is said so, and
                // is no zero of `left_out`
                let left = match std::fs::metadata(&path) {
                    Ok(m) => Some(m.len().saturating_sub(at)),
                    Err(e) => {
                        log::warn!(
                            target: "azlin::disk",
                            "{label}: v{n:08x}: the length of the volume past the break at {at} is not known ({e})"
                        );
                        None
                    }
                };
                if let Some(bytes) = left {
                    out.left_out = ByteSize::new(out.left_out.get().saturating_add(bytes));
                }
                let past = match left {
                    Some(bytes) => format!("up to {bytes} bytes"),
                    None => "of a length that could not be read".to_string(),
                };
                crate::event!(
                    log::Level::Error,
                    "shard_volume",
                    "{label}: v{n:08x}: the disk would not hand over the header at {at} (an I/O error{}): \
                     the volume takes no more shards and is not sealed, so the next open reads it from \
                     there again; that needle and the needles after it ({past}) are not \
                     indexed (their bytes stay; their groups rebuild them), and the needles before it are",
                    if waits > 0 {
                        format!(" in {} looks, {waits} pause(s) apart", 2 * (waits + 1))
                    } else {
                        " in two looks".to_string()
                    }
                );
            } else {
                crate::event!(
                    log::Level::Error,
                    "shard_volume",
                    "{label}: v{n:08x}: the disk would not hand over the block at {at}, past the last \
                     needle the walk reached ({}): what lies there is not known, so the volume takes no \
                     more shards",
                    end.end
                );
            }
        }
        // a volume whose walk ended at a place the disk would not hand over is NOT sealed: its row says where the
        // index ends, so the next open scans it from there, and the compaction (sealed volumes only) leaves it alone
        // until it is whole in the index (X-DELTA-NODE6-2)
        if end.unread.is_none() && (end.dirty || Some(n) != newest) {
            changes.push(Change::Seal(n));
        }
        apply_settled(index, &changes, &path, n, label)?;
        if Some(n) == newest && !end.closed() {
            out.append = Some((n, end.end));
        }
    }
    if clear_tail {
        if let Some((n, end)) = out.append {
            out.torn_tail = Volume::open(dir, n, end, capacity)?.clear_tail()?;
        }
    }
    Ok(out)
}

/// Applies `changes` - needles of volume `n` at `path` - and settles the needles the index took as a
/// duplicate of a live row (the same shard with the same bytes at another place): the first needle of a
/// shard is its row, and in a rebuild that is the OLD needle of a shard that was unlisted and written
/// again, which a rebuild does not read unless its volume is one of the two newest - so the row would
/// point at a needle the disk may not hand over while the fresh one, the readable copy, counts dead and
/// goes with its volume at the next compaction. A duplicate that reads whole from the device now takes
/// the row ([`Change::Newer`]: the later needle wins on equal hash); one that does not read leaves the row
/// where it is, and nothing is lost either way. Reads a needle only when one met a row, which a clean
/// index never has (X-DELTA-NODE5-4).
fn apply_settled(
    index: &mut Index,
    changes: &[Change],
    path: &Path,
    n: u32,
    label: &str,
) -> io::Result<()> {
    let applied = index.apply(changes)?;
    let mut later: Vec<Change> = Vec::new();
    let needles = changes.iter().filter_map(|c| match c {
        Change::Needle { found, .. } => Some(found),
        _ => None,
    });
    for (found, what) in needles.zip(applied) {
        if what != Applied::Duplicate {
            continue;
        }
        match second_look(path, found) {
            Ok(()) => {
                log::info!(
                    target: "azlin::disk",
                    "{label}: v{n:08x}@{}: the shard of this needle has a row at another place: the row moves to this needle, which reads whole",
                    found.offset
                );
                later.push(Change::Newer {
                    volume: n,
                    found: found.clone(),
                });
            }
            Err(why) => log::info!(
                target: "azlin::disk",
                "{label}: v{n:08x}@{}: the shard of this needle has a row at another place, and this needle does not read whole ({why:?}): the row stays",
                found.offset
            ),
        }
    }
    if later.is_empty() {
        return Ok(());
    }
    index.apply(&later).map(|_| ())
}

/// Whether the volume at `path` still reaches `bytes`, where the index says its needles end. A
/// disk whose fdatasync lied loses what it held back at a power cut: the file ends earlier, while
/// the index, synced on another disk or before the cut, still names the needles that were there.
/// (A preallocated volume keeps its length; there the lost needles read as broken and the repair
/// rebuilds them.)
fn holds_indexed(path: &Path, bytes: u64) -> io::Result<bool> {
    Ok(std::fs::metadata(path)?.len() >= bytes)
}
