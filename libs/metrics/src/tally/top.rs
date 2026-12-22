//! The names that came most often (the pages of a site, where visitors came from), without a list of all names.
//!
//! The counting is Space-Saving (Metwally, Agrawal, El Abbadi, 2005): at most [`HELD`] names are held. A new name that finds no room takes
//! the place of the rarest one and starts from its count, which is the most it can have missed. So a count is never too small, it says
//! itself how much too great it may be ([`Item::over`]), and a name that is not in the list came at most [`TopList::floor`] times. With 512
//! places a name that makes up more than a 512th of all visits is always held.
//!
//! **A name that few people asked for stays in memory.** [`Counter::list`] gives only names that at least `faces` different visitors asked
//! for: a page that one person opened is what that person did, and no number. The count of a name that is listed goes on when so many visitors
//! asked for it again, and not before: who has two states of the same day does not learn from them what one visitor did in between.

use std::collections::{BTreeMap, HashMap};

/// The names that are held while counting.
pub const HELD: usize = 512;
/// The names of a list that is kept.
pub const KEPT: usize = 50;
/// The most bytes of a name.
pub const NAME_BYTES: usize = 200;
/// The most different names of a sum over many lists.
pub const SUMMED: usize = 20_000;
/// The most visitors of one name that are told apart.
pub const FACES: usize = 5;

/// A name of a list.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Item {
    pub name: String,
    /// How often it came, never too small for the moment it was listed; what too few visitors did since is not in it ([`Counter::list`]).
    pub count: u64,
    /// By how much the count may be too great.
    pub over: u64,
}

/// The most frequent names of an hour or a day, the greatest count first.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct TopList {
    /// How often any name came. It only grows, so it says which of two copies is the later one.
    pub seen: u64,
    /// A name that is not in the list came at most this often: it made room for another one, too few people asked for it, or the list was full.
    pub floor: u64,
    pub items: Vec<Item>,
}

impl Item {
    /// How often it came at least.
    #[must_use]
    pub fn surely(&self) -> u64 {
        self.count.saturating_sub(self.over)
    }
}

impl TopList {
    /// Another copy of the same count: the later one stands. Returns whether that is the other one.
    pub fn join(&mut self, other: &TopList) -> bool {
        let later = *other > *self;
        if later {
            self.clone_from(other);
        }
        later
    }
}

#[derive(Clone, Debug, Default)]
struct Held {
    count: u64,
    over: u64,
    /// How often it came since the counter began, about: the rarest of these makes room. It is the count in a counter that began empty. After
    /// a start the floor may be high, because a name that is hidden came often; new names then have to earn their place against the old ones.
    rank: u64,
    /// The visitors that asked for it since it was listed last, as far as they are told apart; `known` says how many.
    faces: [u32; FACES],
    known: u8,
    /// The count and what it may be too great by, as they were listed last.
    listed: Option<(u64, u64)>,
}

/// Counts names.
#[derive(Clone, Debug, Default)]
pub struct Counter {
    seen: u64,
    floor: u64,
    held: HashMap<String, Held>,
}

impl Counter {
    /// A counter that goes on from a list: every name in it had enough visitors.
    #[must_use]
    pub fn of(list: &TopList) -> Counter {
        let held = list.items.iter().take(HELD).map(|item| (item.name.clone(), Held { count: item.count, over: item.over, rank: item.surely(), faces: [0; FACES], known: 0, listed: Some((item.count, item.over)) })).collect();
        Counter { seen: list.seen, floor: list.floor, held }
    }

    /// Counts a name that came `count` times from the visitors `faces` (any numbers that tell visitors apart for a while; they stay in
    /// memory).
    pub fn note(&mut self, name: &str, count: u64, faces: &[u32]) {
        if name.is_empty() || name.len() > NAME_BYTES || name.chars().any(char::is_control) || count == 0 {
            return;
        }
        self.seen = self.seen.saturating_add(count);
        if !self.held.contains_key(name) {
            let mut fresh = Held::default();
            if self.held.len() >= HELD {
                let Some(rarest) = self.held.iter().map(|(name, held)| (held.rank, name)).min().map(|(_, name)| name.clone()) else { return };
                let Some(least) = self.held.remove(&rarest) else { return };
                self.floor = self.floor.max(least.count);
                fresh.rank = least.rank;
            }
            // It may have been here before and made room for another one, or have been cut off the list this counter started from.
            (fresh.count, fresh.over) = (self.floor, self.floor);
            self.held.insert(name.to_string(), fresh);
        }
        let Some(held) = self.held.get_mut(name) else { return };
        held.count = held.count.saturating_add(count);
        held.rank = held.rank.saturating_add(count);
        for face in faces {
            let known = usize::from(held.known);
            if known < FACES && !held.faces[..known].contains(face) {
                held.faces[known] = *face;
                held.known += 1;
            }
        }
    }

    #[must_use]
    pub fn seen(&self) -> u64 {
        self.seen
    }

    /// The [`KEPT`] most frequent names that at least `faces` different visitors asked for, each as it was when so many had come (again). How
    /// often a hidden one came is in the floor, as a number without its name: without it a sum with the list of another server would be too
    /// small and would not say so.
    #[must_use]
    pub fn list(&mut self, faces: u8) -> TopList {
        for held in self.held.values_mut().filter(|held| held.known >= faces) {
            held.listed = Some((held.count, held.over));
            (held.faces, held.known) = ([0; FACES], 0);
        }
        let mut items: Vec<Item> = self.held.iter().filter_map(|(name, held)| held.listed.map(|(count, over)| Item { name: name.clone(), count, over })).collect();
        items.sort_by(|a, b| b.surely().cmp(&a.surely()).then_with(|| b.count.cmp(&a.count)).then_with(|| a.name.cmp(&b.name)));
        let cut = items.iter().skip(KEPT).map(|item| item.count).max().unwrap_or(0);
        items.truncate(KEPT);
        let hidden = self.held.values().filter(|held| held.listed.is_none()).map(|held| held.count).max().unwrap_or(0);
        TopList { seen: self.seen, floor: self.floor.max(cut).max(hidden), items }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sum {
    count: u64,
    over: u64,
    /// The floors of the lists that have the name: the others may have missed it.
    floors: u64,
}

/// The lists of several servers or days together. The order they come in does not matter as long as there are at most [`SUMMED`] names. Over
/// that the rarer half goes, so that a name that comes later and often still gets in; how often one that went came is in what every name may
/// have missed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopSum {
    seen: u64,
    floors: u64,
    /// How often a name that went may have come.
    gone: u64,
    names: BTreeMap<String, Sum>,
}

/// A name of a sum: it came at least `count - over` and at most `count + missed` times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Best {
    pub name: String,
    pub count: u64,
    pub over: u64,
    pub missed: u64,
}

impl Best {
    /// How often it came at least: what a page shows.
    #[must_use]
    pub fn surely(&self) -> u64 {
        self.count.saturating_sub(self.over)
    }

    /// How often it came at most.
    #[must_use]
    pub fn at_most(&self) -> u64 {
        self.count.saturating_add(self.missed)
    }
}

impl TopSum {
    /// The sum of a name. With no room left the rarer half goes first.
    fn slot(&mut self, name: &str) -> &mut Sum {
        if self.names.len() >= SUMMED && !self.names.contains_key(name) {
            let mut counts: Vec<u64> = self.names.values().map(|sum| sum.count).collect();
            counts.sort_unstable();
            let middle = counts.get(counts.len() / 2).copied().unwrap_or(0);
            let mut dropped = 0;
            self.names.retain(|_, sum| {
                let stays = sum.count > middle;
                if !stays {
                    dropped = dropped.max(sum.count);
                }
                stays
            });
            self.gone = self.gone.saturating_add(dropped);
        }
        self.names.entry(name.to_string()).or_default()
    }

    pub fn add(&mut self, list: &TopList) {
        self.seen = self.seen.saturating_add(list.seen);
        self.floors = self.floors.saturating_add(list.floor);
        for item in &list.items {
            let sum = self.slot(&item.name);
            sum.count = sum.count.saturating_add(item.count);
            sum.over = sum.over.saturating_add(item.over);
            sum.floors = sum.floors.saturating_add(list.floor);
        }
    }

    /// Adds another sum: the same as adding all of its lists.
    pub fn add_sum(&mut self, other: &TopSum) {
        self.seen = self.seen.saturating_add(other.seen);
        self.floors = self.floors.saturating_add(other.floors);
        self.gone = self.gone.saturating_add(other.gone);
        for (name, theirs) in &other.names {
            let sum = self.slot(name);
            sum.count = sum.count.saturating_add(theirs.count);
            sum.over = sum.over.saturating_add(theirs.over);
            sum.floors = sum.floors.saturating_add(theirs.floors);
        }
    }

    /// How often any name came.
    #[must_use]
    pub fn seen(&self) -> u64 {
        self.seen
    }

    /// How often a name that [`TopSum::best`] does not give may have come.
    #[must_use]
    pub fn floor(&self, most: usize) -> u64 {
        let cut = self.best(usize::MAX).iter().skip(most).map(Best::at_most).max().unwrap_or(0);
        self.floors.saturating_add(self.gone).max(cut)
    }

    /// The `most` most frequent names.
    #[must_use]
    pub fn best(&self, most: usize) -> Vec<Best> {
        let mut all: Vec<Best> = self.names.iter().map(|(name, sum)| Best { name: name.clone(), count: sum.count, over: sum.over, missed: self.floors.saturating_sub(sum.floors).saturating_add(self.gone) }).collect();
        all.sort_by(|a, b| b.surely().cmp(&a.surely()).then_with(|| b.count.cmp(&a.count)).then_with(|| a.name.cmp(&b.name)));
        all.truncate(most);
        all
    }
}
