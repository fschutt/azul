//! Healing one placement group: every home position gets every shard of every chunk.
//!
//! The holders' listings are merged in chunk order, a page at a time per holder, so the memory
//! of a pass does not grow with the group. A chunk whose home lacks a position is handled by
//! what exists:
//!
//! - another disk holds that very shard (a substitute, an old holder after a map change): its
//!   own server pushes it home ([`super::stray`]), one read instead of four;
//! - else, when at least 4 positions exist, any 4 are read, decoded, checked against the chunk's
//!   BLAKE3, and the missing shards are encoded again and written to their homes;
//! - fewer than 4: the chunk is lost here (an event; the off-site copy has it), unless a home
//!   holds its tombstone (it is being deleted), it was written moments ago (its writer is still
//!   sending shards), or no object or part references it (the shards a failed write left: an
//!   orphan for the garbage collection, never a loss).
//!
//! Before anything is rebuilt the homes are asked what they hold: a shard that was deleted
//! there must not come back, and a chunk written moments ago is still on its way from its writer.
//! Everything runs on ciphertext; no server ever needs a key.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

use azlin_proto::outcome;
use azlin_proto::placement::{DiskId, DATA_SHARDS, SHARDS};
use azlin_proto::shard::{Held, ListEntry, PutShard, ShardInfo, ShardKey, MAX_LIST, MAX_PEEK};
use azlin_proto::units::UnixSecs;
use bytes::Bytes;

use super::budget::Budgets;
use super::check::{Catalog, Known};
use super::members::{Members, ReadFail};
use super::plan::{Behind, Owes, View};
use super::stray::Refusing;
use super::unsaved::{Counts, Unsaved};
use crate::s3d::cluster::wrote::Others;
use crate::s3d::cluster::Wrote;
use crate::s3d::ec::{self, Layout};

/// A chunk whose newest shard is younger than this is left to its writer: a writer stays at each
/// position for its straggler bound ([`crate::s3d::ingest::STRAGGLER`]) and tries the next
/// candidate when the seat fails, so a missing shard may still arrive until then. Past it the
/// writer is done, and what is missing is lost. The margin covers the clocks of the servers that
/// stamped the shards.
pub const YOUNG_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(crate::s3d::ingest::STRAGGLER.as_secs() + 10);
/// A shard stamped further than this ahead of this server's clock was stamped by a clock that runs
/// ahead (the bound of [`azlin_proto::alerts::CLOCK_AHEAD_SECS`]): its stamp says nothing about a
/// writer still sending, so its chunk counts for what it has. Without the bound a holder whose
/// clock ran an hour ahead kept a chunk of 3 of 6 "in flight" for that hour: not rebuilt, not
/// counted lost, invisible to the upgrade gate.
pub const FUTURE_SECS: azlin_proto::units::Secs = azlin_proto::alerts::CLOCK_AHEAD_SECS;

/// Whether a shard stamped `written_at` is young at `now`: written less than [`YOUNG_SECS`] ago,
/// and not further ahead than [`FUTURE_SECS`].
pub fn young(written_at: i64, now: i64) -> bool {
    written_at > now.saturating_sub(YOUNG_SECS.to_i64())
        && written_at <= now.saturating_add(FUTURE_SECS.to_i64())
}
/// Chunks whose homes are asked about at once.
const BATCH: usize = 64;
/// Lost chunks one group names for the off-site repair; the next pass names the rest.
const LOST_NAMED: usize = 16;

/// What healing (or counting) one group did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Healed {
    /// Shards of the group's worst settled chunk, wherever they are (homes, substitutes, disks of
    /// earlier layouts, a draining disk): 6 for an empty group. A chunk still being written or
    /// being deleted does not count; the group's health and the order of repair follow this.
    pub worst: u8,
    /// Chunks still being written: some shards are missing and the newest is younger than
    /// [`YOUNG_SECS`], so their writer is still sending. Counted apart from the group's health.
    pub in_flight: u64,
    /// Every holder of the group was listed to the end: `worst` covers the whole group. False
    /// when a holder could not be listed or the pass stopped; then the survey's estimate stands.
    pub listed: bool,
    /// Chunks looked at.
    pub chunks: u64,
    /// Shards rebuilt and written to their homes.
    pub rebuilt: u64,
    /// Bytes of those shards.
    pub bytes: u64,
    /// Chunks with fewer than 4 shards.
    pub lost: u64,
    /// Of `lost`, the ones that have 4 shards again when disks that are quiet for a short time answer
    /// ([`Behind::Quiet`]).
    pub away: u64,
    /// Of `lost`, the ones that need a disk for it that is quiet for long ([`Behind::LongQuiet`]).
    pub long_away: u64,
    /// Of `lost`, the ones of which nobody can say it, because a disk that is there did not answer a question.
    pub not_asked: u64,
    /// Of `lost`, the ones of which nobody can say it, because a disk is quiet for a short time that may have the rest,
    /// although it is no home of them.
    pub maybe: u64,
    /// The same with a disk that is quiet for long.
    pub long_maybe: u64,
    /// Of `lost`, the ones of which nobody can say whether a saved file has them, because this server's copy of the metadata
    /// is behind ([`Known::NotYet`]). They hold an update and ring for nobody, however long it takes: the server is not
    /// ready for that time, and says why. Not in `lost_chunks`.
    pub behind: u64,
    /// The first [`LOST_NAMED`] of `lost`, for the off-site repair.
    pub lost_chunks: Vec<[u8; 16]>,
    /// Shards left for later: their copy is on another disk (it goes home from there), their
    /// chunk is still being written, or their home cannot be written now.
    pub waiting: u64,
    /// Shards found wrong (their bytes do not fit the chunk) and replaced.
    pub wrong: u64,
    /// Chunks left alone because a home holds a deleted shard of them.
    pub deleted: u64,
    /// Chunks short of 4 shards that no committed object or part references: what a write that
    /// failed (or a crash mid-chunk) left behind. Not lost, not in `worst`, never asked of the
    /// off-site copy; the garbage collection takes them.
    pub orphans: u64,
    /// Chunks that are not whole at home and that no saved file has ([`super::unsaved`]). They are left out of `worst`
    /// and `waiting`, and a chunk with 4 or 5 shards is treated as before in everything else.
    pub unsaved: u64,
    /// Of `waiting`, the shards whose writer is still sending them.
    pub young: u64,
    /// Of `waiting`, the shards whose home refused a shard earlier in this pass (full, not a
    /// candidate, not open): not read and not rebuilt until the home takes shards again or the
    /// map moves it (X-DELTA-EDGE T32).
    pub refused: u64,
    /// The first [`super::ERRORS_SHOWN`] problems met; the rest are counted in `errors_more`, so
    /// a group of millions of chunks against a home that refuses keeps no string per chunk.
    pub errors: Vec<String>,
    pub errors_more: u64,
}

impl Healed {
    /// Notes a problem: kept while fewer than [`super::ERRORS_SHOWN`] are, else counted.
    fn error(&mut self, e: String) {
        if self.errors.len() < super::ERRORS_SHOWN {
            self.errors.push(e);
        } else {
            self.errors_more = self.errors_more.saturating_add(1);
        }
    }

    /// Takes a chunk with `have` positions into `worst`, if it counts.
    fn count_worst(&mut self, counts: Counts, have: u8) {
        match counts {
            Counts::Yes => self.worst = self.worst.min(have),
            Counts::Unsaved => {}
        }
    }

    /// Nothing of the group waits for the engine: every chunk whole at its homes, being written
    /// by its writer, or being deleted. A group the survey found uneven for a write in flight
    /// (its digests are asked disk by disk) is in place.
    pub fn in_place(&self) -> bool {
        self.listed
            && self.errors.is_empty()
            && self.rebuilt == 0
            && self.lost == 0
            && self.wrong == 0
            && self.waiting == self.young
    }

    /// The group is only here because of chunks that no saved file has.
    pub(super) fn only_unsaved(&self) -> bool {
        self.unsaved > 0 && usize::from(self.worst) == SHARDS && self.in_place()
    }
}

/// Where the other shards of a chunk are that has fewer than 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rest {
    /// Nowhere. Only the off-site copy has them, if there is one.
    Lost,
    /// Enough of them are on disks that are quiet for a short time.
    Away,
    /// Enough of them are on quiet disks, and some of these are quiet for long.
    LongAway,
    /// A disk did not answer a question, so nobody can say it in this pass.
    NotAsked,
    /// Every disk that serves has said that it has none, and one that is quiet for a short time may have some.
    Maybe,
    /// The same with one that is quiet for long.
    LongMaybe,
}

/// See [`Rest`]. The chunk has `have` shards, `behind` says whether the home of each of the others is quiet, `anybody`
/// whether any disk is, and `all_answered` whether every disk that serves said what it has. Lost is only what no server
/// has: each one that is up was asked, and none is away that may have it.
pub(super) fn rest(have: usize, behind: &[Behind], anybody: Behind, all_answered: bool) -> Rest {
    let count = |which: Behind| behind.iter().filter(|b| **b == which).count();
    let soon = have.saturating_add(count(Behind::Quiet));
    let later = soon.saturating_add(count(Behind::LongQuiet));
    if soon >= DATA_SHARDS {
        Rest::Away
    } else if later >= DATA_SHARDS {
        Rest::LongAway
    } else if !all_answered {
        Rest::NotAsked
    } else {
        match anybody {
            Behind::Quiet => Rest::Maybe,
            Behind::LongQuiet => Rest::LongMaybe,
            Behind::Nobody => Rest::Lost,
        }
    }
}

/// What one pass heals with.
pub struct Ctx<'a> {
    pub members: &'a Members,
    pub view: &'a View,
    pub budgets: &'a Budgets,
    /// Unix seconds, for the young-chunk rule.
    pub now: i64,
    /// Set when the view went stale (a disk failed, a new map): the pass stops after the chunk
    /// it is on, and the next one plans again.
    pub stop: &'a AtomicBool,
    /// Rebuild what is missing. False only counts: the pass counts the groups the survey found
    /// short before it orders the work, and counts while repair is paused.
    pub repair: bool,
    /// Copies the last pass's stray push could not read (I/O errors): they count as absent, so
    /// their positions are rebuilt at home from the other shards instead of waiting for a push
    /// that cannot happen.
    pub unreadable: &'a HashSet<(DiskId, ShardKey)>,
    /// Lost chunks the off-site repair found it cannot bring back
    /// ([`super::PgEngine::set_unrecoverable`]): still counted lost, but not named for it again,
    /// so the ones it can bring back are asked.
    pub unrecoverable: &'a HashSet<[u8; 16]>,
    /// The metadata's chunk lists: a chunk short of 4 shards that none of them holds is an
    /// orphan, not a loss. None (tests of the engine alone): every such chunk counts lost.
    pub catalog: Option<&'a dyn Catalog>,
    /// Which chunks do not count, because no saved file has them.
    pub unsaved: &'a Unsaved,
    /// The homes that refused a shard of this pass (full, not a candidate, not open). A rebuild
    /// whose every missing position is homed there waits without reading a shard: four reads and
    /// a decode for a put that fails again burn the disks' background time for nothing, chunk
    /// after chunk, for as long as the home stays full (NODE2 1.4, X-DELTA-EDGE T32).
    pub refusing: &'a Refusing,
}

/// One holder's listing, a page at a time.
struct Cursor {
    disk: DiskId,
    buf: VecDeque<ListEntry>,
    after: Option<([u8; 16], u8)>,
    done: bool,
}

impl Cursor {
    async fn fill(&mut self, members: &Members, pg: u32) -> Result<(), String> {
        if !self.buf.is_empty() || self.done {
            return Ok(());
        }
        let page = members.list(self.disk, pg, self.after, MAX_LIST).await?;
        if let Some(last) = page.entries.last() {
            self.after = Some((last.chunk, last.pos));
        }
        self.done = !page.more || page.entries.is_empty();
        self.buf.extend(page.entries);
        Ok(())
    }
}

/// A chunk with positions to rebuild.
struct Need {
    chunk: [u8; 16],
    /// Where its shards are: (disk, position).
    present: Vec<(DiskId, u8)>,
    /// Home positions that lack their shard and have no copy elsewhere.
    missing: Vec<u8>,
    /// Fewer than 4 positions exist: nothing can be rebuilt. It is lost unless it is being
    /// deleted or still being written.
    short: bool,
    /// The distinct positions that exist, for the group's worst chunk once the chunk is known
    /// not to be in flight or being deleted.
    have: u8,
    counts: Counts,
}

impl Need {
    /// Another disk has position `pos`, which was found nowhere before. It is still missing at its home.
    fn found_elsewhere(&mut self, disk: DiskId, pos: u8) {
        if self.present.iter().all(|(_, p)| *p != pos) {
            self.have = self.have.saturating_add(1);
        }
        self.present.push((disk, pos));
        self.short = usize::from(self.have) < DATA_SHARDS;
    }

    /// The homes have these positions, which no list had.
    fn found_at_home(&mut self, positions: &[u8], homes: &[Option<DiskId>]) {
        for pos in positions {
            let Some(Some(home)) = homes.get(usize::from(*pos)) else {
                continue;
            };
            self.present.push((*home, *pos));
            self.missing.retain(|p| p != pos);
            self.have = self.have.saturating_add(1);
        }
        self.short = usize::from(self.have) < DATA_SHARDS;
    }
}

/// Heals group `pg`: the merge of its holders' listings, then the rebuilds (with `cx.repair`;
/// without, the same walk only counts).
pub async fn heal_pg(cx: &Ctx<'_>, pg: u32) -> Healed {
    let mut out = Healed {
        worst: SHARDS as u8,
        ..Healed::default()
    };
    let mut stopped = false;
    // whether every holder said what it has, as far as the walk has come
    let mut all_answered = true;
    // whether every home was listed to its end
    let mut all_listed = true;
    let holders = cx.view.holders(pg);
    let homes: Vec<Option<DiskId>> = (0..SHARDS).map(|p| cx.view.home(pg, p)).collect();
    let mut cursors: Vec<Cursor> = holders
        .iter()
        .map(|d| Cursor {
            disk: *d,
            buf: VecDeque::new(),
            after: None,
            done: false,
        })
        .collect();
    let mut batch: Vec<Need> = Vec::new();
    loop {
        if cx.stop.load(Ordering::Relaxed) {
            out.error("stopped: the view changed".into());
            stopped = true;
            break;
        }
        let mut failed_home = None;
        for c in cursors.iter_mut() {
            if let Err(e) = c.fill(cx.members, pg).await {
                if homes.contains(&Some(c.disk)) {
                    // a home that cannot be listed would look empty: nothing of this group is
                    // rebuilt until it answers again. Who only counts goes on with the others: a
                    // chunk that they do not have is one about which this home owes an answer
                    if cx.repair {
                        failed_home = Some(e);
                        break;
                    }
                    all_listed = false;
                }
                out.error(e);
                all_answered = false;
                c.done = true;
                c.buf.clear();
            }
        }
        if let Some(e) = failed_home {
            out.error(e);
            return out;
        }
        let Some(next) = cursors
            .iter()
            .filter_map(|c| c.buf.front().map(|e| e.chunk))
            .min()
        else {
            break;
        };
        let mut present: Vec<(DiskId, u8)> = Vec::new();
        for c in cursors.iter_mut() {
            loop {
                while c.buf.front().is_some_and(|e| e.chunk == next) {
                    if let Some(e) = c.buf.pop_front() {
                        present.push((c.disk, e.pos));
                    }
                }
                // a chunk's entries may run on into the holder's next page
                if c.buf.is_empty() && !c.done {
                    if let Err(e) = c.fill(cx.members, pg).await {
                        out.error(e);
                        all_answered = false;
                        c.done = true;
                    }
                    continue;
                }
                break;
            }
        }
        present.retain(|(d, p)| !cx.unreadable.contains(&(*d, key(pg, next, *p))));
        out.chunks = out.chunks.saturating_add(1);
        let mut positions: Vec<u8> = present.iter().map(|(_, p)| *p).collect();
        positions.sort_unstable();
        positions.dedup();
        // at most 6 distinct positions, so the cast keeps every bit
        let have = positions.len() as u8;
        let mut missing = Vec::new();
        let mut waiting = 0u64;
        for (pos, home) in homes.iter().enumerate() {
            let pos8 = pos as u8;
            let Some(home) = home else {
                continue;
            };
            if present.contains(&(*home, pos8)) {
                continue;
            }
            if cx.view.away.contains(home) || positions.contains(&pos8) {
                waiting = waiting.saturating_add(1);
                continue;
            }
            missing.push(pos8);
        }
        let counts = if waiting == 0 && missing.is_empty() {
            Counts::Yes
        } else {
            cx.unsaved.counts(cx.catalog, &next).await
        };
        match counts {
            Counts::Yes => out.waiting = out.waiting.saturating_add(waiting),
            Counts::Unsaved => out.unsaved = out.unsaved.saturating_add(1),
        }
        if missing.is_empty() {
            out.count_worst(counts, have);
            continue;
        }
        batch.push(Need {
            chunk: next,
            present,
            missing,
            short: positions.len() < DATA_SHARDS,
            have,
            counts,
        });
        if batch.len() >= BATCH {
            let batch = std::mem::take(&mut batch);
            run_batch(cx, pg, &homes, batch, all_answered, &mut out).await;
        }
    }
    if !batch.is_empty() {
        run_batch(cx, pg, &homes, batch, all_answered, &mut out).await;
    }
    if out.refused > 0 {
        let refusing = cx
            .refusing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let disks: Vec<String> = homes
            .iter()
            .flatten()
            .filter(|d| refusing.contains(d))
            .map(|d| d.to_string())
            .collect();
        out.error(format!(
            "group {pg}: {} shards wait for room: disk {} refuses new shards",
            out.refused,
            disks.join(", ")
        ));
    }
    out.listed = all_listed && !stopped && !cx.stop.load(Ordering::Relaxed);
    out
}

fn key(pg: u32, chunk: [u8; 16], pos: u8) -> ShardKey {
    ShardKey { pg, chunk, pos }
}

/// Asks the disks about many keys, a request per disk; a disk that cannot answer leaves its
/// keys unanswered.
async fn peek_all(
    members: &Members,
    asks: Vec<(DiskId, ShardKey)>,
    errors: &mut Vec<String>,
) -> HashMap<(DiskId, ShardKey), Held> {
    let mut by_disk: HashMap<DiskId, Vec<ShardKey>> = HashMap::new();
    for (d, k) in asks {
        let keys = by_disk.entry(d).or_default();
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let mut out = HashMap::new();
    for (d, keys) in by_disk {
        for part in keys.chunks(MAX_PEEK) {
            match members.peek(d, part.to_vec()).await {
                Ok(held) => {
                    for (k, h) in part.iter().zip(held) {
                        out.insert((d, *k), h);
                    }
                }
                Err(e) => {
                    errors.push(e);
                    break;
                }
            }
        }
    }
    out
}

/// The homes' answers first, then the rebuilds of what is still missing.
async fn run_batch(
    cx: &Ctx<'_>,
    pg: u32,
    homes: &[Option<DiskId>],
    batch: Vec<Need>,
    all_answered: bool,
    out: &mut Healed,
) {
    let mut asks = Vec::new();
    for n in &batch {
        for p in &n.missing {
            if let Some(Some(h)) = homes.get(usize::from(*p)) {
                asks.push((*h, key(pg, n.chunk, *p)));
            }
        }
        // one of them says how old the chunk is; of a short one the oldest has to say it, because a shard that was
        // rebuilt or moved is younger than its chunk
        let asked = if n.short { n.present.len() } else { 1 };
        for (d, p) in n.present.iter().take(asked) {
            asks.push((*d, key(pg, n.chunk, *p)));
        }
    }
    let mut peek_errors = Vec::new();
    let held = peek_all(cx.members, asks, &mut peek_errors).await;
    for e in peek_errors {
        out.error(e);
    }
    let mut short: Vec<Need> = Vec::new();
    for mut n in batch {
        if cx.stop.load(Ordering::Relaxed) {
            return;
        }
        let chunk = n.chunk;
        let at_home = |p: u8| -> Option<Held> {
            let h = homes.get(usize::from(p)).copied().flatten()?;
            held.get(&(h, key(pg, chunk, p))).copied()
        };
        if n.missing
            .iter()
            .any(|p| matches!(at_home(*p), Some(Held::Dead { .. })))
        {
            out.deleted = out.deleted.saturating_add(1);
            continue;
        }
        // A shard may have gone home while the lists were read: it was on neither of them, and its home has it now.
        let came_home: Vec<u8> = n
            .missing
            .iter()
            .copied()
            .filter(|p| matches!(at_home(*p), Some(Held::Live { .. })))
            .collect();
        n.found_at_home(&came_home, homes);
        let young = n.present.first().is_some_and(|(d, p)| {
            matches!(
                held.get(&(*d, key(pg, n.chunk, *p))),
                Some(Held::Live { written_at, .. }) if young(*written_at, cx.now)
            )
        });
        if young {
            out.waiting = out.waiting.saturating_add(n.missing.len() as u64);
            out.young = out.young.saturating_add(n.missing.len() as u64);
            out.in_flight = out.in_flight.saturating_add(1);
            continue;
        }
        if let (true, Some(cat)) = (n.short, cx.catalog) {
            match cat.known(&n.chunk).await {
                // no commit references it: the leftovers of a write that failed
                Known::Is(outcome::Read::Absent) => {
                    out.orphans = out.orphans.saturating_add(1);
                    continue;
                }
                // the same, or a saved file that this server has not heard of yet: a later pass knows
                Known::NotYet => {
                    out.count_worst(Counts::Yes, n.have);
                    out.lost = out.lost.saturating_add(1);
                    out.behind = out.behind.saturating_add(1);
                    continue;
                }
                Known::Is(outcome::Read::Found(_)) => {}
                // K5-3: metadata that does not read is no proof of "no commit": the chunk counts
                // as lost below (named for the off-site repair, paged), never as an orphan
                Known::Is(outcome::Read::Failed(e)) => out.error(format!(
                    "chunk {}: the metadata does not read, so it counts as lost: {e}",
                    azlin_proto::hex(&n.chunk)
                )),
            }
        }
        if n.short {
            // it is of a saved file, or nobody can say
            n.counts = Counts::Yes;
            short.push(n);
            continue;
        }
        rebuild_missing(cx, pg, homes, n, &held, out).await;
    }
    let everybody = ask_the_others(cx, pg, &mut short, out).await;
    for n in short {
        if cx.stop.load(Ordering::Relaxed) {
            return;
        }
        if !n.short {
            rebuild_missing(cx, pg, homes, n, &held, out).await;
            continue;
        }
        out.count_worst(Counts::Yes, n.have);
        out.lost = out.lost.saturating_add(1);
        let others = match rest_of(cx, pg, &n, &held, all_answered && everybody == Heard::All) {
            Rest::Lost => None,
            Rest::Away => Some(&mut out.away),
            Rest::LongAway => Some(&mut out.long_away),
            Rest::NotAsked => Some(&mut out.not_asked),
            Rest::Maybe => Some(&mut out.maybe),
            Rest::LongMaybe => Some(&mut out.long_maybe),
        };
        if let Some(others) = others {
            *others = others.saturating_add(1);
        }
        if out.lost_chunks.len() < LOST_NAMED && !cx.unrecoverable.contains(&n.chunk) {
            out.lost_chunks.push(n.chunk);
        }
    }
}

/// Whether all disks that serve have said what they have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    All,
    NotAll,
}

/// Before a chunk counts as lost, every other disk of the map is asked for it. The lists of its group name the homes and
/// two disks for each of them, and a shard can lie elsewhere. Example: the third server and two disks of the second were
/// away when the chunk was written, so three of its shards lie on the last disk that took them, which nobody expects.
async fn ask_the_others(cx: &Ctx<'_>, pg: u32, short: &mut [Need], out: &mut Healed) -> Heard {
    let mut heard = Heard::All;
    if short.is_empty() {
        return heard;
    }
    for (disk, owes) in cx.view.others(&cx.view.holders(pg)) {
        let ask = |n: &Need| -> Vec<ShardKey> {
            let has = |pos: &u8| n.present.iter().any(|(_, p)| p == pos);
            let missing = (0..SHARDS as u8).filter(|pos| !has(pos));
            missing.map(|pos| key(pg, n.chunk, pos)).collect()
        };
        let keys: Vec<ShardKey> = short.iter().filter(|n| n.short).flat_map(ask).collect();
        if keys.is_empty() {
            break;
        }
        // at most 6 of each of the 64 chunks of a batch, so all of them go into one question
        let held = match cx.members.peek(disk, keys.clone()).await {
            Ok(held) => held,
            Err(e) => {
                match owes {
                    Owes::AnAnswer => {
                        out.error(e);
                        heard = Heard::NotAll;
                    }
                    Owes::Nothing => {}
                }
                continue;
            }
        };
        for (key, held) in keys.iter().zip(held) {
            let readable = !cx.unreadable.contains(&(disk, *key));
            if let (Held::Live { .. }, true) = (held, readable) {
                if let Some(n) = short.iter_mut().find(|n| n.chunk == key.chunk) {
                    n.found_elsewhere(disk, key.pos);
                }
            }
        }
    }
    heard
}

/// Rebuilds what a chunk with at least 4 shards lacks at its homes.
async fn rebuild_missing(
    cx: &Ctx<'_>,
    pg: u32,
    homes: &[Option<DiskId>],
    mut n: Need,
    held: &HashMap<(DiskId, ShardKey), Held>,
    out: &mut Healed,
) {
    out.count_worst(n.counts, n.have);
    if !cx.repair {
        return;
    }
    let chunk = n.chunk;
    let lives_at_home = |p: u8| {
        let home = homes.get(usize::from(p)).copied().flatten();
        let held = home.and_then(|h| held.get(&(h, key(pg, chunk, p))));
        matches!(held, Some(Held::Live { .. }))
    };
    n.missing.retain(|p| !lives_at_home(*p));
    if n.missing.is_empty() {
        return;
    }
    // a home that refused a shard earlier in this pass refuses this one too: the chunk waits
    // for room, counted and said, and its other positions go on
    let refusing = cx
        .refusing
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    if !refusing.is_empty() {
        let before = n.missing.len();
        n.missing.retain(|p| {
            !homes
                .get(usize::from(*p))
                .copied()
                .flatten()
                .is_some_and(|h| refusing.contains(&h))
        });
        let held_back = before.saturating_sub(n.missing.len()) as u64;
        match n.counts {
            Counts::Yes => {
                out.waiting = out.waiting.saturating_add(held_back);
                out.refused = out.refused.saturating_add(held_back);
            }
            Counts::Unsaved => {}
        }
        if n.missing.is_empty() {
            return;
        }
    }
    // about to WRITE: the metadata is asked now, for every chunk this pass rebuilds and not
    // only for a short one. A delete of a shard the disk does not hold leaves no mark, so a
    // chunk whose last reference was purged since the survey would get its missing shard
    // back, live, on the one home the purge found empty - and stay there (REVIEW28 B6-4).
    // Metadata that does not read is no leave to write either (K5).
    if let Some(cat) = cx.catalog {
        match cat.chunk(&n.chunk).await {
            outcome::Read::Absent => {
                out.orphans = out.orphans.saturating_add(1);
                return;
            }
            outcome::Read::Found(_) => {}
            outcome::Read::Failed(e) => {
                out.error(format!(
                    "chunk {}: the metadata does not read, so nothing is rebuilt: {e}",
                    azlin_proto::hex(&n.chunk)
                ));
                return;
            }
        }
    }
    match rebuild(cx, pg, homes, &n).await {
        Ok(r) => {
            out.rebuilt = out.rebuilt.saturating_add(r.written);
            out.bytes = out.bytes.saturating_add(r.bytes);
            out.wrong = out.wrong.saturating_add(r.wrong);
            for e in r.errors {
                out.error(e);
            }
        }
        Err(e) => out.error(format!("chunk {}: {e}", azlin_proto::hex(&n.chunk))),
    }
}

/// Where the other shards of the short chunk `n` are. `held` has what the disks said of the ones that are there.
fn rest_of(
    cx: &Ctx<'_>,
    pg: u32,
    n: &Need,
    held: &HashMap<(DiskId, ShardKey), Held>,
    all_answered: bool,
) -> Rest {
    let written =
        n.present
            .iter()
            .filter_map(|(d, p)| match held.get(&(*d, key(pg, n.chunk, *p)))? {
                Held::Live { written_at, .. } => Some(*written_at),
                Held::Absent | Held::Dead { .. } => None,
            });
    let Some(written_at) = written.min() else {
        return Rest::NotAsked;
    };
    // the home of a missing shard was asked for it, and perhaps it did not answer
    let answered = n.missing.iter().all(|pos| {
        let home = cx.view.home(pg, usize::from(*pos));
        home.is_none_or(|home| held.contains_key(&(home, key(pg, n.chunk, *pos))))
    });
    let has = |pos: usize| n.present.iter().any(|(_, p)| usize::from(*p) == pos);
    let missing = (0..SHARDS).filter(|pos| !has(*pos));
    let (written_at, now) = (UnixSecs::new(written_at), UnixSecs::new(cx.now));
    let behind = missing.map(|pos| cx.view.behind(pg, pos, written_at, now));
    let behind: Vec<Behind> = behind.collect();
    let anybody = cx.view.behind_anybody(written_at, now);
    rest(
        usize::from(n.have),
        &behind,
        anybody,
        all_answered && answered,
    )
}

/// What one chunk's rebuild did.
#[derive(Debug, Default)]
struct Rebuilt {
    written: u64,
    bytes: u64,
    wrong: u64,
    errors: Vec<String>,
}

/// The chunk decoded from a set of shards that agrees with its hash, and every shard encoded
/// again from it.
pub struct Solved {
    /// All 6 shards, by position.
    pub shards: Vec<Vec<u8>>,
    /// Positions among the ones given whose bytes differ from what the chunk encodes to: a
    /// buggy writer's shard (its own hash matched, so only the codeword shows it).
    pub wrong: Vec<u8>,
}

/// Finds 4 of `have` (position, bytes) that decode to a chunk of `chunk_len` bytes with BLAKE3
/// `chunk_blake3`, trying the given order first, then every other choice of 4 (at most 15).
pub fn solve(
    layout: Layout,
    chunk_len: usize,
    chunk_blake3: &[u8; 32],
    have: &[(u8, Bytes)],
) -> Result<Solved, String> {
    let n = have.len().min(SHARDS);
    if n < layout.k {
        return Err(format!("{n} shards, {} needed", layout.k));
    }
    for mask in 0u32..(1u32 << n) {
        if mask.count_ones() as usize != layout.k {
            continue;
        }
        let subset: Vec<(usize, Vec<u8>)> = have
            .iter()
            .take(n)
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, (p, b))| (usize::from(*p), b.to_vec()))
            .collect();
        let Ok(chunk) = ec::decode(layout, chunk_len, &subset) else {
            continue;
        };
        if blake3::hash(&chunk).as_bytes() != chunk_blake3 {
            continue;
        }
        let shards = ec::encode(layout, &chunk).map_err(|e| e.to_string())?;
        let wrong = have
            .iter()
            .filter(|(p, b)| shards.get(usize::from(*p)).map(|s| s.as_slice()) != Some(b.as_ref()))
            .map(|(p, _)| *p)
            .collect();
        return Ok(Solved { shards, wrong });
    }
    Err("no 4 of the shards decode to a chunk with the right hash".into())
}

/// The header fields every shard of a chunk shares; shards that disagree on them do not belong
/// to the same codeword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Code {
    pub k: u8,
    pub m: u8,
    pub bucket: u64,
    pub chunk_len: u32,
    pub chunk_blake3: [u8; 32],
}

/// The code of a shard read whole (only a whole read carries the chunk's length and hash).
pub(super) fn code_of(info: &ShardInfo) -> Option<Code> {
    Some(Code {
        k: info.k,
        m: info.m,
        bucket: info.bucket,
        chunk_len: info.chunk_len?,
        chunk_blake3: info.chunk_blake3?,
    })
}

/// Reads one shard within the budgets: this server's disks pay disk time, others link time.
async fn read(cx: &Ctx<'_>, disk: DiskId, k: &ShardKey) -> Result<(ShardInfo, Bytes), ReadFail> {
    let r = cx.members.get(disk, k).await;
    if let Ok((_, b)) = &r {
        let len = azlin_proto::units::ByteSize::of_len(b.len());
        if cx.members.is_mine(disk) {
            cx.budgets.disk(disk, len, 1).await;
        } else {
            cx.budgets.link(len).await;
        }
    }
    r
}

async fn rebuild(
    cx: &Ctx<'_>,
    pg: u32,
    homes: &[Option<DiskId>],
    n: &Need,
) -> Result<Rebuilt, String> {
    let mut out = Rebuilt::default();
    // one disk per position, this server's own first; then this server's disks first and data
    // shards before parity
    let mut order = n.present.clone();
    order.sort_by_key(|(d, p)| (*p, !cx.members.is_mine(*d)));
    order.dedup_by_key(|(_, p)| *p);
    order.sort_by_key(|(d, p)| (!cx.members.is_mine(*d), *p));
    // the shards read, grouped by the header fields they agree on
    let mut groups: Vec<(Code, Vec<(u8, Bytes)>)> = Vec::new();
    let mut read_from: Vec<(u8, DiskId)> = Vec::new();
    let mut bad: Vec<(DiskId, u8)> = Vec::new();
    let mut next = 0usize;
    let (c, s) = loop {
        let best = groups
            .iter()
            .max_by_key(|(_, v)| v.len())
            .filter(|(_, v)| v.len() >= DATA_SHARDS);
        let mut failed = None;
        if let Some((c, have)) = best {
            let layout = Layout::new(u32::from(c.k), u32::from(c.m));
            match solve(layout, c.chunk_len as usize, &c.chunk_blake3, have) {
                Ok(s) => break (*c, s),
                Err(e) => failed = Some(e),
            }
        }
        // short of 4 that agree, or a wrong shard among them: read one more
        let Some(&(d, p)) = order.get(next) else {
            return Err(failed.unwrap_or_else(|| {
                format!("fewer than {DATA_SHARDS} readable shards that agree")
            }));
        };
        next += 1;
        match read(cx, d, &key(pg, n.chunk, p)).await {
            Ok((info, bytes)) => match code_of(&info) {
                Some(code) => {
                    read_from.push((p, d));
                    match groups.iter_mut().find(|(x, _)| *x == code) {
                        Some((_, v)) => v.push((p, bytes)),
                        None => groups.push((code, vec![(p, bytes)])),
                    }
                }
                None => out
                    .errors
                    .push(format!("disk {d}: shard {p} came without its header")),
            },
            // A shard that reads corrupt is `get()`'s to take out, and it did (two reads, then the
            // writer's own look from the device) or the writer declined: the needle read whole from
            // the device, a flaky cable, and nothing is voided (X-DELTA-NODE3-3). Only the shards
            // that do not fit their chunk - decided below, from the codeword - are replaced here.
            Err(ReadFail::Corrupt) => {}
            Err(ReadFail::Missing) => {}
            Err(ReadFail::Unavailable(e)) | Err(ReadFail::Unreadable(e)) => out.errors.push(e),
        }
    };
    // the chunk's hash proved the solved group right: a shard of another group, or one whose
    // bytes differ from the chunk's encoding, is wrong
    for (code, v) in &groups {
        for (p, _) in v {
            let wrong = *code != c || s.wrong.contains(p);
            if !wrong {
                continue;
            }
            if let Some((_, d)) = read_from.iter().find(|(q, _)| q == p) {
                bad.push((*d, *p));
            }
        }
    }
    let mut targets: Vec<u8> = n.missing.clone();
    // wrong shards - their own bytes fit their hash, the chunk's codeword says they do not - are
    // replaced where they are this server's: deleted, and rebuilt when the disk is their home
    for (d, p) in bad {
        out.wrong = out.wrong.saturating_add(1);
        if !cx.members.is_mine(d) {
            out.errors.push(format!(
                "disk {d} holds a wrong shard {p} of chunk {}; its server replaces it when it checks the group",
                azlin_proto::hex(&n.chunk)
            ));
            continue;
        }
        crate::event!(
            log::Level::Warn,
            "shard_wrong",
            "disk {d}: shard {p} of chunk {} in group {pg} does not fit its chunk; replaced",
            azlin_proto::hex(&n.chunk)
        );
        if let Err(e) = cx.members.forget_local(d, &key(pg, n.chunk, p), None).await {
            out.errors.push(e);
            continue;
        }
        if homes.get(usize::from(p)).copied().flatten() == Some(d) && !targets.contains(&p) {
            targets.push(p);
        }
    }
    for p in targets {
        let Some(home) = homes.get(usize::from(p)).copied().flatten() else {
            continue;
        };
        let Some(bytes) = s.shards.get(usize::from(p)) else {
            continue;
        };
        let len = azlin_proto::units::ByteSize::of_len(bytes.len());
        let req = PutShard {
            from: u64::from(cx.members.me),
            disk: home,
            key: key(pg, n.chunk, p),
            bucket: c.bucket,
            epoch: cx.view.epoch(),
            k: c.k,
            m: c.m,
            blake3: *blake3::hash(bytes).as_bytes(),
            chunk_len: c.chunk_len,
            chunk_blake3: c.chunk_blake3,
        };
        if cx.members.is_mine(home) {
            cx.budgets.disk(home, len, 1).await;
        } else {
            cx.budgets.link(len).await;
        }
        match cx.members.put(req, Bytes::copy_from_slice(bytes)).await {
            Wrote::Stored(_) => {
                out.written = out.written.saturating_add(1);
                out.bytes = out.bytes.saturating_add(len.get());
            }
            Wrote::NotStored(why) => {
                match why.others() {
                    Others::MayGo => {}
                    // the chunks after this one leave the home alone, unread
                    Others::RefusedToo => {
                        cx.refusing
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(home);
                    }
                }
                out.errors.push(format!("disk {home}: {why}"));
            }
            // the next pass looks whether it is there
            Wrote::NotKnown(how) => out.errors.push(format!("disk {home}: {how}")),
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "heal_test.rs"]
mod tests;
