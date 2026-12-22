//! What one server counted in one hour or one day.

use std::collections::BTreeMap;

use super::{
    count::{is_greatest, Id, MOST},
    hist::Hist,
    sketch::Sketch,
    top::TopList,
};

/// The most counts, histograms, lists and sketches of one cell.
pub const COUNTS: usize = 256;
pub const HISTS: usize = 16;
pub const TOPS: usize = 8;
pub const SKETCHES: usize = 8;

/// Which server (or machine) counted: the first eight bytes of the hash of its key. It stays the same when the server gets a new name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ServerId(pub [u8; 8]);

impl ServerId {
    /// The id as 16 hexadecimal digits.
    #[must_use]
    pub fn text(self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The id of the text of [`ServerId::text`], or of a longer hash that starts with it.
    #[must_use]
    pub fn parse(text: &str) -> Option<ServerId> {
        let mut out = [0u8; 8];
        for (at, slot) in out.iter_mut().enumerate() {
            *slot = u8::from_str_radix(text.get(2 * at..2 * at + 2).filter(|two| two.bytes().all(|byte| byte.is_ascii_hexdigit()))?, 16).ok()?;
        }
        Some(ServerId(out))
    }
}

/// How long a cell is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Span {
    Hour,
    Day,
}

impl Span {
    #[must_use]
    pub const fn hours(self) -> u32 {
        match self {
            Span::Hour => 1,
            Span::Day => 24,
        }
    }
}

/// Which count a cell is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    /// The hours from the start of 1970 to the start of the cell, in UTC; a day starts at a multiple of 24.
    pub start: u32,
    pub span: Span,
    pub server: ServerId,
    /// What was counted: empty in the folder of a site, `REPOSITORY WORKFLOW/JOB` for a job.
    pub subject: String,
}

/// The hour of a time in seconds since 1970, and the first hour of its day.
#[must_use]
pub fn hour_of(seconds: u64) -> u32 {
    u32::try_from(seconds / 3600).unwrap_or(u32::MAX)
}

#[must_use]
pub const fn day_of(hour: u32) -> u32 {
    hour - hour % 24
}

/// Whether `id` may stay in `map`: the smallest ids do, so that copies that are joined in any order keep the same ones, and an id that would
/// be dropped again does not count as news.
fn has_room<K: Ord, V>(map: &BTreeMap<K, V>, id: &K, most: usize) -> bool {
    map.len() < most || map.contains_key(id) || map.last_key_value().is_some_and(|(last, _)| id < last)
}

/// The numbers of a cell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub counts: BTreeMap<Id, u64>,
    pub hists: BTreeMap<u8, Hist>,
    pub tops: BTreeMap<u8, TopList>,
    /// The sketches, each with the mark of the key its hashes were made with: sketches of different keys have nothing in common and are
    /// never put together register by register.
    pub sketches: BTreeMap<(u8, [u8; 8]), Sketch>,
}

impl Cell {
    #[must_use]
    pub fn get(&self, id: Id) -> u64 {
        self.counts.get(&id).copied().unwrap_or(0)
    }

    /// Counts `more` of `id`; a level is raised to `more`.
    pub fn count(&mut self, id: Id, more: u64) {
        if more == 0 {
            return;
        }
        let slot = self.counts.entry(id).or_insert(0);
        *slot = if is_greatest(id) { (*slot).max(more) } else { slot.saturating_add(more) }.min(MOST);
    }

    /// Another copy of the same cell: the same server, subject and time. Every number only grows while a server counts, so the greater one
    /// is the later one. The result is the same in any order and however often a copy comes. Returns whether anything grew.
    pub fn join(&mut self, other: &Cell) -> bool {
        let mut grew = false;
        for (id, theirs) in other.counts.iter().filter(|(id, theirs)| **theirs > 0 && has_room(&self.counts, id, COUNTS)).collect::<Vec<_>>() {
            let slot = self.counts.entry(*id).or_insert(0);
            grew |= theirs > slot;
            *slot = (*slot).max(*theirs);
        }
        for (id, theirs) in other.hists.iter().filter(|(id, theirs)| !theirs.is_empty() && has_room(&self.hists, id, HISTS)).collect::<Vec<_>>() {
            grew |= self.hists.entry(*id).or_default().join(theirs);
        }
        for (id, theirs) in other.tops.iter().filter(|(id, theirs)| theirs.seen > 0 && has_room(&self.tops, id, TOPS)).collect::<Vec<_>>() {
            grew |= self.tops.entry(*id).or_default().join(theirs);
        }
        for (id, theirs) in other.sketches.iter().filter(|(id, theirs)| !theirs.is_empty() && has_room(&self.sketches, id, SKETCHES)).collect::<Vec<_>>() {
            grew |= self.sketches.entry(*id).or_default().join(theirs);
        }
        self.cap();
        grew
    }

    /// About the bytes the cell takes in memory, with its place in a book and never too few. A sketch of one visitor is a few bytes in a file
    /// and 4096 here.
    #[must_use]
    pub fn memory(&self) -> usize {
        // What a map takes for its entries: it makes room for eleven at once, and a full node becomes two that are half full.
        fn map<K, V>(map: &BTreeMap<K, V>) -> usize {
            let node = 32 + 11 * (std::mem::size_of::<K>() + std::mem::size_of::<V>());
            if map.is_empty() { 0 } else { (1 + map.len() / 5) * node }
        }
        let names: usize = self.tops.values().flat_map(|list| &list.items).map(|item| 2 * std::mem::size_of::<super::top::Item>() + item.name.len() + 32).sum();
        let boxes = self.hists.len() * (std::mem::size_of::<[u64; super::hist::BANDS]>() + 32) + self.sketches.len() * (super::sketch::REGISTERS + 32);
        // The place in the book: at worst five entries in a node for eleven.
        let place = 3 * (std::mem::size_of::<Key>() + std::mem::size_of::<super::book::Entry>());
        place + map(&self.counts) + map(&self.hists) + map(&self.tops) + map(&self.sketches) + names + boxes
    }

    /// Drops what is over the caps, always the entries with the greatest ids, so that every order of joins drops the same ones.
    fn cap(&mut self) {
        while self.counts.len() > COUNTS {
            self.counts.pop_last();
        }
        while self.hists.len() > HISTS {
            self.hists.pop_last();
        }
        while self.tops.len() > TOPS {
            self.tops.pop_last();
        }
        while self.sketches.len() > SKETCHES {
            self.sketches.pop_last();
        }
    }
}
