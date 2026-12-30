//! How much one entry of a cleaning does, so that it fits into the room that is left.
//!
//! Example: 200 packs are empty in a full account, and their lines stand in 32 objects of the index. There is room for
//! 20 of these objects. So the first entry takes out the packs that stand in 20 of them. They are deleted, and now the
//! rest fits easily.
//!
//! Each entry gives more room than it takes, and after each of them the space is whole. When a cleaning is interrupted
//! between two of them, the next one goes on.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    plan::{Job, Rest, Rules, Why, MOST_PACKS},
    room::{Takes, Write},
};
use crate::{
    ids::{ChunkId, PackId, PackName},
    index::{Bill, ChunkIndex, PackIs, ShardName},
    pack::pack_id,
};

/// The packs that are not needed at all. The next entries take them out.
pub(super) struct Out {
    /// Those with the most room first.
    groups: VecDeque<Group>,
}

/// Packs whose lines stand in the same object of the index. The entry costs the same for one of them as for all.
#[derive(Default)]
struct Group {
    emptied: BTreeSet<PackId>,
    left: Vec<PackName>,
    bytes: u64,
}

/// What one entry takes out.
pub(super) struct OutNow {
    /// Packs that entries have brought.
    pub(super) emptied: BTreeSet<PackId>,
    /// Packs that broken uploads have left.
    pub(super) left: Vec<PackName>,
}

impl Group {
    fn packs(&self) -> usize {
        self.emptied.len().saturating_add(self.left.len())
    }
}

impl Out {
    /// `left` are the packs that broken uploads have left, each with its length.
    pub(super) fn new(
        index: &ChunkIndex,
        emptied: &BTreeSet<PackId>,
        left: &BTreeMap<PackName, u64>,
    ) -> Out {
        let mut open: BTreeMap<ShardName, Group> = BTreeMap::new();
        let mut groups = Vec::new();
        let mut group_of = |id: &PackId, len: u64, put: &dyn Fn(&mut Group)| {
            let group = open.entry(index.object_of(id)).or_default();
            if group.packs() >= MOST_PACKS {
                groups.push(core::mem::take(group));
            }
            group.bytes = group.bytes.saturating_add(len);
            put(group);
        };
        for id in emptied {
            if let PackIs::Live(info) = index.pack(id) {
                let len = u64::from(info.len.get());
                group_of(id, len, &|group| {
                    group.emptied.insert(*id);
                });
            }
        }
        for (name, len) in left {
            group_of(&pack_id(name), *len, &|group| group.left.push(*name));
        }
        groups.extend(open.into_values());
        groups.sort_by_key(|group| core::cmp::Reverse(group.bytes));
        Out {
            groups: groups.into(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// What the next entry takes out. `None`: there is no pack left, or no room for the entry.
    pub(super) fn next(&mut self, index: &ChunkIndex, takes: &Takes) -> Option<OutNow> {
        let room = takes.free(Write::CleaningEntry);
        let mut now = Group::default();
        let mut bill = Bill::default();
        let mut taken: Vec<Group> = Vec::new();
        let mut stays = bill.stays();
        while let Some(group) = self.groups.pop_front() {
            for id in &group.emptied {
                bill.pack(index, id);
            }
            for name in &group.left {
                bill.pack(index, &pack_id(name));
            }
            let left = now.left.len().saturating_add(group.left.len());
            let fits = bill.written() <= room
                && now.packs().saturating_add(group.packs()) <= MOST_PACKS
                && left <= index.may_note();
            if !fits {
                self.groups.push_front(group);
                break;
            }
            stays = bill.stays();
            now.bytes = now.bytes.saturating_add(group.bytes);
            now.emptied.extend(&group.emptied);
            now.left.extend(&group.left);
            taken.push(group);
        }
        if now.packs() == 0 {
            return None;
        }
        // In a full account an entry has to give more than it takes.
        let is_full = takes.free(Write::CleaningPack) < stays;
        if is_full && now.bytes <= stays {
            self.groups.extend(taken);
            return None;
        }
        Some(OutNow {
            emptied: now.emptied,
            left: now.left,
        })
    }
}

/// How much of a job is done now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fit {
    /// The first so many of its packs.
    First(usize),
    /// There is no room, not even for its first pack.
    NoRoom,
    /// The entry would take more room than the job gives.
    NotWorthIt,
}

/// How much of a job fits: its new pack, and after that the entry with all that `batch` has already.
pub(super) fn how_much(
    index: &ChunkIndex,
    takes: &Takes,
    batch: &Bill,
    job: &Job,
    rules: &Rules,
) -> Fit {
    let (for_packs, for_entry) = (
        takes.free(Write::CleaningPack),
        takes.free(Write::CleaningEntry),
    );
    // What the entry takes in any case, without the jobs that it has already.
    let others = batch.stays().saturating_sub(Bill::default().stays());
    let mut bill = batch.clone();
    bill.new_pack(index);
    let (mut body, mut lines, mut old_len) = (0u64, 0usize, 0u64);
    let mut most = None;
    for (before, rest) in job.from.iter().enumerate() {
        bill_of_rest(index, rest, &mut bill);
        body = body.saturating_add(rest.needed());
        lines = lines.saturating_add(rest.lines.len());
        old_len = old_len.saturating_add(u64::from(rest.pack.len.get()));
        let new_len = job.padded(body, lines, rules);
        if new_len > for_packs || new_len.saturating_add(bill.written()) > for_entry {
            return most.map_or(Fit::NoRoom, Fit::First);
        }
        let is_worth_it = match job.why {
            // A file needs it.
            Why::Needed => true,
            Why::Room => old_len.saturating_sub(new_len) > bill.stays().saturating_sub(others),
        };
        if is_worth_it {
            most = Some(before.saturating_add(1));
        }
    }
    most.map_or(Fit::NotWorthIt, Fit::First)
}

/// Adds what it costs to copy the needed chunks of a pack, and to take the pack out.
pub(super) fn bill_of_rest(index: &ChunkIndex, rest: &Rest, bill: &mut Bill) {
    bill.pack(index, &rest.pack.id());
    for line in &rest.lines {
        bill.chunk(index, &line.id);
    }
}

/// Which of the packs that the storage has no more the last entry notes. The index then forgets their chunks.
///
/// Until then the index is only longer than it has to be. So this may use half of the room that is left, and the next
/// cleaning notes the others: it asks the storage to delete them again, and hears that they are not there.
pub(super) fn to_note(
    index: &ChunkIndex,
    takes: &Takes,
    gone: &BTreeSet<PackId>,
) -> BTreeSet<PackId> {
    /// The least that the line of a chunk has.
    const SHORT_LINE: u64 = 32;
    let room = takes.free(Write::CleaningEntry) / 2;
    let chunks: BTreeMap<PackId, Vec<ChunkId>> = index.chunks_in(gone);
    let mut now = BTreeSet::new();
    let mut bill = Bill::default();
    let (mut written, mut gives) = (0u64, 0u64);
    for (pack, chunks) in &chunks {
        bill.pack(index, pack);
        for chunk in chunks {
            bill.chunk(index, chunk);
        }
        if bill.written() > room || now.len() >= index.may_note() {
            break;
        }
        written = bill.written();
        let lines = u64::try_from(chunks.len()).unwrap_or(u64::MAX);
        gives = gives.saturating_add(lines.saturating_mul(SHORT_LINE));
        now.insert(*pack);
    }
    let is_full = takes.free(Write::CleaningPack) < written;
    if is_full && gives <= Bill::default().stays() {
        now.clear();
    }
    now
}
