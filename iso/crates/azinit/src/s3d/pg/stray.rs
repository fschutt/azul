//! Shards on this server's disks that their position's home does not have: a substitute's
//! shards once the home is back (Dynamo's hinted handoff), an old holder's after a map change
//! moved the position, a draining disk's. This server pushes each one home (one read, one
//! write, no decoding) and drops its own copy only after the home holds the same bytes, so a
//! shard always has a copy somewhere. While the home cannot be written, the copy stays and keeps
//! serving reads. Dropping a copy leaves no tombstone: a tombstone means the chunk was deleted.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use azlin_proto::outcome::Read;
use azlin_proto::placement::{DiskId, DiskState, PG_COUNT};
use azlin_proto::shard::{Held, ListEntry, PutShard, ShardKey, MAX_DIGESTS, MAX_LIST, MAX_PEEK};
use azlin_proto::units::{NodeClock, UnixSecs};

use futures::StreamExt;

use super::budget::Budgets;
use super::check::Catalog;
use super::members::{Members, ReadFail};
use super::plan::View;
use super::unsaved::Freshness;
use crate::s3d::cluster::wrote::Others;
use crate::s3d::cluster::Wrote;
use crate::s3d::map::MayDelete;

/// Strays settled at once (a disk has four reader threads).
const PUSH_PARALLEL: usize = 4;
/// Strays gathered over consecutive groups before they are settled together. A draining disk
/// holds one position per group, so a page of one group has about one stray: settled page by
/// page they went one after another, each with a slow read and a slow write of its own.
const PUSH_WINDOW: usize = 64;

/// The most unreadable strays one disk's pass remembers by key (24 bytes each): the next pass
/// rebuilds these at home, and finds the rest unreadable again.
pub const UNREADABLE_MAX: usize = 4096;

/// What one disk's stray pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pushed {
    /// Shards copied home.
    pub copied: u64,
    /// Their bytes.
    pub bytes: azlin_proto::units::ByteSize,
    /// Local copies dropped after their home held them.
    pub deleted: u64,
    /// Strays left: their home cannot be written now, or holds other bytes.
    pub left: u64,
    /// Strays that stay because the metadata does not name their chunk: its write runs, or it ended without a commit.
    /// One example: a server is slow, a shard goes to this disk instead, and then the app is closed. The shard stays
    /// until the upload runs out after days. It is part of no saved file, so nobody waits for it.
    pub unsaved: u64,
    /// Strays this disk could not read (I/O errors): the next pass rebuilds them at home. The
    /// first [`UNREADABLE_MAX`] of a pass; the rest are counted in `unreadable_more` and found
    /// again by the next pass, so a disk with millions of unreadable shards before the probe fails
    /// it keeps no key for each (REVIEW28 B6-11).
    pub unreadable: Vec<ShardKey>,
    /// Unreadable strays past [`UNREADABLE_MAX`]: counted, not kept.
    pub unreadable_more: u64,
    /// The first [`super::ERRORS_SHOWN`] problems met; the rest are counted in `errors_more`, so
    /// a pass of days against a home that refuses keeps no string per stray.
    pub errors: Vec<String>,
    pub errors_more: u64,
}

impl Pushed {
    /// Every shard of a saved file that lay on the disk and belongs elsewhere is at home now. Those that went home in
    /// this pass count: while somebody writes and one server is slow, every pass brings a few home, and an update that
    /// waits for a pass without any would wait for good. Those that no saved file has do not hold it, if `metadata`
    /// had every commit when the pass began.
    pub(super) fn all_home(&self, metadata: Freshness) -> bool {
        let unsaved_hold = match metadata {
            Freshness::UpToDate => false,
            Freshness::MayBeBehind => self.unsaved > 0,
        };
        self.left == 0 && !unsaved_hold && self.errors.is_empty()
    }

    pub(super) fn add(&mut self, o: Pushed) {
        self.copied = self.copied.saturating_add(o.copied);
        self.bytes = self.bytes.saturating_add(o.bytes);
        self.deleted = self.deleted.saturating_add(o.deleted);
        self.left = self.left.saturating_add(o.left);
        self.unsaved = self.unsaved.saturating_add(o.unsaved);
        for k in o.unreadable {
            self.note_unreadable(k);
        }
        self.unreadable_more = self.unreadable_more.saturating_add(o.unreadable_more);
        for e in o.errors {
            self.error(e);
        }
        self.errors_more = self.errors_more.saturating_add(o.errors_more);
    }

    /// Notes a stray this disk could not read: kept while fewer than [`UNREADABLE_MAX`] are, else
    /// counted.
    pub(super) fn note_unreadable(&mut self, k: ShardKey) {
        if self.unreadable.len() < UNREADABLE_MAX {
            self.unreadable.push(k);
        } else {
            self.unreadable_more = self.unreadable_more.saturating_add(1);
        }
    }

    /// Notes a problem: kept while fewer than [`super::ERRORS_SHOWN`] are, else counted.
    fn error(&mut self, e: String) {
        if self.errors.len() < super::ERRORS_SHOWN {
            self.errors.push(e);
        } else {
            self.errors_more = self.errors_more.saturating_add(1);
        }
    }
}

/// The homes that refused a shard of this pass for good (full, not a candidate): the strays
/// for them stay where they are, unread, until the next pass. The rebuild of [`super::heal`]
/// keeps the same set for its own writes.
pub(super) type Refusing = Mutex<BTreeSet<DiskId>>;

/// The groups `disk` holds shards of where it is not a home of the group at all: every shard
/// it holds of them is a stray. A disk that is a home of a group can also hold another
/// position's shard: after a map change (`full` lists every group then), or written later by a
/// writer still on the earlier map, which leaves its group unsettled (`unsettled`).
async fn stray_groups(
    members: &Members,
    view: &View,
    disk: DiskId,
    full: bool,
    unsettled: &BTreeSet<u32>,
) -> Result<Vec<u32>, String> {
    let all: Vec<u32> = (0..PG_COUNT).collect();
    let mut out = Vec::new();
    for part in all.chunks(MAX_DIGESTS) {
        let ds = members.digests(disk, part.to_vec()).await?;
        for (pg, d) in part.iter().zip(ds) {
            if d.shards == 0 {
                continue;
            }
            let member =
                (0..azlin_proto::placement::SHARDS).any(|p| view.home(*pg, p) == Some(disk));
            if full || !member || unsettled.contains(pg) {
                out.push(*pg);
            }
        }
    }
    Ok(out)
}

/// Pushes the strays of this server's `disk` home. `full` also looks inside every group the disk
/// is a home of (after a map change), `unsettled` inside those the survey found not settled.
#[allow(clippy::too_many_arguments)]
pub async fn push_strays(
    members: &Members,
    view: &View,
    budgets: &Budgets,
    catalog: Option<&dyn Catalog>,
    disk: DiskId,
    full: bool,
    unsettled: &BTreeSet<u32>,
    stop: &AtomicBool,
) -> Pushed {
    let mut out = Pushed::default();
    let refusing = Refusing::default();
    let groups = match stray_groups(members, view, disk, full, unsettled).await {
        Ok(g) => g,
        Err(e) => {
            out.error(e);
            return out;
        }
    };
    let mut window: Vec<(u32, ListEntry)> = Vec::new();
    for pg in groups {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let mut after = None;
        loop {
            let page = match members.list(disk, pg, after, MAX_LIST).await {
                Ok(p) => p,
                Err(e) => {
                    out.error(e);
                    break;
                }
            };
            if let Some(last) = page.entries.last() {
                after = Some((last.chunk, last.pos));
            }
            for e in page.entries.iter() {
                if view.home(pg, usize::from(e.pos)) != Some(disk) {
                    window.push((pg, e.clone()));
                }
                if window.len() >= PUSH_WINDOW {
                    let w = std::mem::take(&mut window);
                    push_window(
                        members, view, budgets, catalog, disk, w, &refusing, &mut out,
                    )
                    .await;
                }
            }
            if !page.more || page.entries.is_empty() || stop.load(Ordering::Relaxed) {
                break;
            }
        }
    }
    if !window.is_empty() && !stop.load(Ordering::Relaxed) {
        push_window(
            members, view, budgets, catalog, disk, window, &refusing, &mut out,
        )
        .await;
    }
    out
}

/// The most shards of this server that go home in one pass because a disk is back, over all its disks. The next pass
/// takes the next ones.
pub const NEWEST_MOST: usize = 4096;

/// Which shards [`push_newest`] takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Newer {
    /// Those that were written up to this time, by the clock of this server.
    pub until: UnixSecs<NodeClock>,
    /// Of these the newest, so many over all disks.
    pub most: usize,
}

/// What [`push_newest`] did, and whether more of the same waits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Homecoming {
    pub pushed: Pushed,
    /// It was stopped, or there were more than [`NEWEST_MOST`].
    pub more: bool,
}

/// A shard on a substitute.
#[derive(Debug, Clone)]
struct Newest {
    written_at: UnixSecs<NodeClock>,
    disk: DiskId,
    pg: u32,
    entry: ListEntry,
}

/// Keeps the `most` newest of `found`, the newest first. Whether some were left out.
fn keep_newest(found: &mut Vec<Newest>, most: usize) -> bool {
    found.sort_by_key(|shard| Reverse(shard.written_at));
    let more = found.len() > most;
    found.truncate(most);
    more
}

/// Pushes home what the writers put on this server's `disks` in place of a disk that was away and serves again, the
/// newest first. These chunks may lie on two servers only, so they do not wait for the older repairs.
///
/// Such a shard was written under the map of today and does not lie where that map wants it. What a change of the
/// map left behind has an older epoch and waits for [`push_strays`]: there can be a whole disk of it. For the same
/// reason a disk that drains has nothing to do here.
#[allow(clippy::too_many_arguments)]
pub(super) async fn push_newest(
    members: &Members,
    view: &View,
    budgets: &Budgets,
    catalog: Option<&dyn Catalog>,
    disks: Vec<DiskId>,
    unsettled: &BTreeSet<u32>,
    newer: Newer,
    stop: &AtomicBool,
) -> Homecoming {
    let mut out = Homecoming::default();
    let mut found: Vec<Newest> = Vec::new();
    for disk in disks {
        let drains = view.map.disk(disk).is_none_or(|d| d.state != DiskState::In);
        if !drains {
            find_newest(
                members, view, disk, unsettled, newer, stop, &mut found, &mut out,
            )
            .await;
        }
    }
    out.more |= keep_newest(&mut found, newer.most);
    let refusing = Refusing::default();
    for window in found.chunks(PUSH_WINDOW) {
        if stop.load(Ordering::Relaxed) {
            out.more = true;
            break;
        }
        let mut by_disk: BTreeMap<DiskId, Vec<(u32, ListEntry)>> = BTreeMap::new();
        for shard in window {
            let of_disk = by_disk.entry(shard.disk).or_default();
            of_disk.push((shard.pg, shard.entry.clone()));
        }
        for (disk, shards) in by_disk {
            push_window(
                members,
                view,
                budgets,
                catalog,
                disk,
                shards,
                &refusing,
                &mut out.pushed,
            )
            .await;
        }
    }
    out
}

/// Adds to `found` what [`push_newest`] is about on one disk.
#[allow(clippy::too_many_arguments)]
async fn find_newest(
    members: &Members,
    view: &View,
    disk: DiskId,
    unsettled: &BTreeSet<u32>,
    newer: Newer,
    stop: &AtomicBool,
    found: &mut Vec<Newest>,
    out: &mut Homecoming,
) {
    let groups = match stray_groups(members, view, disk, false, unsettled).await {
        Ok(groups) => groups,
        Err(why) => {
            out.pushed.error(why);
            return;
        }
    };
    for pg in groups {
        let mut after = None;
        loop {
            if stop.load(Ordering::Relaxed) {
                out.more = true;
                return;
            }
            let page = match members.list(disk, pg, after, MAX_LIST).await {
                Ok(page) => page,
                Err(why) => {
                    out.pushed.error(why);
                    break;
                }
            };
            after = page.entries.last().map(|last| (last.chunk, last.pos));
            let go: Vec<ListEntry> = page
                .entries
                .iter()
                .filter(|e| {
                    let home = view.home(pg, usize::from(e.pos));
                    e.epoch == view.epoch()
                        && home.is_some_and(|home| home != disk && !view.away.contains(&home))
                })
                .cloned()
                .collect();
            for part in go.chunks(MAX_PEEK) {
                let keys = part.iter().map(|e| ShardKey {
                    pg,
                    chunk: e.chunk,
                    pos: e.pos,
                });
                match members.peek(disk, keys.collect()).await {
                    Ok(held) => {
                        for (entry, held) in part.iter().zip(held) {
                            match held {
                                Held::Live { written_at, .. }
                                    if UnixSecs::new(written_at) <= newer.until =>
                                {
                                    found.push(Newest {
                                        written_at: UnixSecs::new(written_at),
                                        disk,
                                        pg,
                                        entry: entry.clone(),
                                    });
                                }
                                // written after the return, or deleted meanwhile
                                Held::Live { .. } | Held::Absent | Held::Dead { .. } => {}
                            }
                        }
                    }
                    Err(why) => out.pushed.error(why),
                }
            }
            if found.len() >= newer.most.saturating_mul(2) {
                out.more |= keep_newest(found, newer.most);
            }
            if !page.more || page.entries.is_empty() {
                break;
            }
        }
    }
}

/// A window of strays (of any groups): ask their homes, copy what is absent, a few at once,
/// then drop the copies that are safe together, so the disk's writer takes them in one batch.
#[allow(clippy::too_many_arguments)]
async fn push_window(
    members: &Members,
    view: &View,
    budgets: &Budgets,
    catalog: Option<&dyn Catalog>,
    disk: DiskId,
    strays: Vec<(u32, ListEntry)>,
    refusing: &Refusing,
    out: &mut Pushed,
) {
    // the homes, grouped, so each is asked once per window
    let mut by_home: Vec<(DiskId, Vec<(u32, ListEntry)>)> = Vec::new();
    for (pg, e) in strays {
        let home = view
            .home(pg, usize::from(e.pos))
            .filter(|h| !view.away.contains(h));
        let Some(home) = home else {
            out.left = out.left.saturating_add(1);
            continue;
        };
        match by_home.iter_mut().find(|(h, _)| *h == home) {
            Some((_, v)) => v.push((pg, e)),
            None => by_home.push((home, vec![(pg, e)])),
        }
    }
    let mut items: Vec<(DiskId, ListEntry, ShardKey, Held)> = Vec::new();
    for (home, entries) in by_home {
        for part in entries.chunks(MAX_PEEK) {
            let keys: Vec<ShardKey> = part
                .iter()
                .map(|(pg, e)| ShardKey {
                    pg: *pg,
                    chunk: e.chunk,
                    pos: e.pos,
                })
                .collect();
            match members.peek(home, keys.clone()).await {
                Ok(held) => items.extend(
                    part.iter()
                        .zip(keys)
                        .zip(held)
                        .map(|(((_, e), k), h)| (home, e.clone(), k, h)),
                ),
                Err(e) => {
                    out.left = out.left.saturating_add(part.len() as u64);
                    out.error(e);
                }
            }
        }
    }
    // a few at once: a slow disk's reads overlap
    let mut safe: Vec<(ShardKey, [u8; 32])> = Vec::new();
    let mut runs = futures::stream::iter(items)
        .map(|(home, e, k, h)| async move {
            let mut o = Pushed::default();
            let blake3 = e.blake3;
            let ok = settle(
                members, view, budgets, catalog, disk, home, e, k, h, refusing, &mut o,
            )
            .await;
            (ok.then_some((k, blake3)), o)
        })
        .buffer_unordered(PUSH_PARALLEL);
    while let Some((freed, p)) = runs.next().await {
        out.add(p);
        safe.extend(freed);
    }
    // while two maps are in dispute, a copy went home by the map this server holds, and by the other one
    // the home may be here: both copies stay, and the group does not count as settled
    match members.store.may_delete() {
        MayDelete::Yes => {}
        MayDelete::No(dispute) => {
            if !safe.is_empty() {
                out.left = out.left.saturating_add(safe.len() as u64);
                out.error(format!("disk {disk}: the old copies stay: {dispute}"));
            }
            return;
        }
    }
    // the copies are dropped, not deleted: a tombstone here would say the chunk itself was
    // deleted, and when this disk is the position's home again (its disk fails once more) the
    // engine would never rebuild the shard on it. All at once: the writer commits them together.
    let forgets = safe
        .iter()
        .map(|(k, b)| members.drop_moved_local(disk, k, *b));
    for r in futures::future::join_all(forgets).await {
        match r {
            Ok(_) => out.deleted = out.deleted.saturating_add(1),
            Err(e) => out.error(e),
        }
    }
}

/// One stray whose home answered `h`: copied home when the home lacks it. True once the copy
/// here is not needed: the home holds the same bytes (or deleted them).
#[allow(clippy::too_many_arguments)]
async fn settle(
    members: &Members,
    view: &View,
    budgets: &Budgets,
    catalog: Option<&dyn Catalog>,
    disk: DiskId,
    home: DiskId,
    e: ListEntry,
    k: ShardKey,
    h: Held,
    refusing: &Refusing,
    out: &mut Pushed,
) -> bool {
    match h {
        // the home holds these very bytes, or deleted them: the copy is not needed
        Held::Live { blake3, .. } if blake3 == e.blake3 => true,
        Held::Dead { .. } => true,
        Held::Live { .. } => {
            out.left = out.left.saturating_add(1);
            out.error(format!(
                "disk {home} holds other bytes for shard {} of chunk {}; the copy on disk {disk} stays",
                e.pos,
                azlin_proto::hex(&e.chunk)
            ));
            false
        }
        Held::Absent => {
            copy_home(
                members, view, budgets, catalog, disk, home, &k, refusing, out,
            )
            .await
        }
    }
}

/// Copies one shard from this server's `disk` to its `home`; true once the home holds it. A
/// home that refused a shard of this pass for good is not asked again, and the stray not read.
#[allow(clippy::too_many_arguments)]
async fn copy_home(
    members: &Members,
    view: &View,
    budgets: &Budgets,
    catalog: Option<&dyn Catalog>,
    disk: DiskId,
    home: DiskId,
    k: &ShardKey,
    refusing: &Refusing,
    out: &mut Pushed,
) -> bool {
    if refusing
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(&home)
    {
        out.left = out.left.saturating_add(1);
        return false;
    }
    // about to WRITE a copy to its home: the metadata must still hold the chunk. A purge whose GC
    // pass found this home empty left no mark, so a copy pushed after it would stay live for good
    // (REVIEW28 B6-4, as the rebuild's check in heal). Metadata that does not read is no leave.
    if let Some(cat) = catalog {
        match cat.chunk(&k.chunk).await {
            Read::Absent => {
                out.unsaved = out.unsaved.saturating_add(1);
                return false;
            }
            Read::Found(_) => {}
            Read::Failed(e) => {
                out.left = out.left.saturating_add(1);
                out.error(format!(
                    "chunk {}: the metadata does not read, so its stray is not pushed: {e}",
                    azlin_proto::hex(&k.chunk)
                ));
                return false;
            }
        }
    }
    let (info, bytes) = match members.get(disk, k).await {
        Ok(r) => r,
        Err(ReadFail::Missing) => return false,
        Err(ReadFail::Corrupt) => {
            // a broken copy is `get()`'s to take out: it did (two reads, then the writer's own look
            // from the device: voided, the engine woken, the group's repair rebuilds the shard at home
            // from the others), or the writer declined because the needle reads whole from the device
            // - a flaky cable - and the copy stays for the next pass to push. A forget here, with no
            // place and so no look, voided what the writer had just overruled (X-DELTA-NODE3-3)
            out.left = out.left.saturating_add(1);
            return false;
        }
        Err(ReadFail::Unavailable(e)) => {
            out.left = out.left.saturating_add(1);
            out.error(e);
            return false;
        }
        Err(ReadFail::Unreadable(_)) => {
            // the copy stays (it may read again); its home gets the shard rebuilt from the
            // others, and then the copy goes without being read
            out.left = out.left.saturating_add(1);
            out.note_unreadable(*k);
            return false;
        }
    };
    let (Some(chunk_len), Some(chunk_blake3)) = (info.chunk_len, info.chunk_blake3) else {
        out.left = out.left.saturating_add(1);
        out.error(format!("disk {disk}: a shard came without its header"));
        return false;
    };
    let len = azlin_proto::units::ByteSize::of_len(bytes.len());
    budgets.disk(disk, len, 1).await;
    if members.is_mine(home) {
        budgets.disk(home, len, 1).await;
    } else {
        budgets.link(len).await;
    }
    let req = PutShard {
        from: u64::from(members.me),
        disk: home,
        key: *k,
        bucket: info.bucket,
        epoch: view.epoch(),
        k: info.k,
        m: info.m,
        blake3: info.blake3,
        chunk_len,
        chunk_blake3,
    };
    match members.put(req, bytes).await {
        Wrote::Stored(_) => {
            out.copied = out.copied.saturating_add(1);
            out.bytes = out.bytes.saturating_add(len);
            true
        }
        Wrote::NotStored(why) => {
            match why.others() {
                Others::MayGo => {}
                Others::RefusedToo => {
                    refusing
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(home);
                }
            }
            out.left = out.left.saturating_add(1);
            out.error(format!("disk {home}: {why}"));
            false
        }
        // the stray stays: only a receipt says that its home has it
        Wrote::NotKnown(how) => {
            out.left = out.left.saturating_add(1);
            out.error(format!("disk {home}: {how}"));
            false
        }
    }
}

#[cfg(test)]
#[path = "stray_test.rs"]
mod tests;
