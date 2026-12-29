//! What a difference means, and whether it was told already.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    alert::{Cause, LeftOut, List, Weight, What},
    item::{Item, Items, Mark},
    share::{Shares, Whose},
};

/// The same thing is told once in this time, with how often it happened.
pub const QUIET_MS: u64 = 60_000;
/// The most names of things that are no items.
const MOST: usize = 10_000;
/// How many items can stand as told at the same time. What an account changes beyond that is told as one sum.
static ONE_BY_ONE: Shares = Shares { root: 4_096, account: 64, accounts: 1_024 };

/// How an item stood when it was told last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "is", rename_all = "kebab-case")]
enum Stood {
    AsWanted,
    Gone,
    Is(Mark),
}

/// How an item is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Way {
    /// With an alert of its own.
    Alone,
    /// Its account had no place left: it is only counted in the sum.
    InSum,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    stood: Stood,
    /// How it stands now, when that is not told yet.
    waits: Option<Stood>,
    weight: Weight,
    at_ms: u64,
    times: u32,
    whose: Whose,
    way: Way,
}

/// The changes of one account that found no place.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sum {
    count: u64,
    /// The one of the heaviest.
    weight: Weight,
    told_ms: Option<u64>,
}

impl Sum {
    const NONE: Sum = Sum { count: 0, weight: Weight::Note, told_ms: None };

    fn is_quiet(&self, now_ms: u64) -> bool {
        self.told_ms.is_some_and(|told| now_ms.saturating_sub(told) < QUIET_MS)
    }
}

/// What was told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(Item, Entry)>", into = "Vec<(Item, Entry)>")]
pub struct Told {
    entries: BTreeMap<Item, Entry>,
    sums: BTreeMap<Whose, Sum>,
}

impl From<Vec<(Item, Entry)>> for Told {
    fn from(list: Vec<(Item, Entry)>) -> Told {
        Told { entries: list.into_iter().collect(), sums: BTreeMap::new() }
    }
}

impl From<Told> for Vec<(Item, Entry)> {
    /// What was only counted is left out: after a new start it is counted and told again.
    fn from(told: Told) -> Vec<(Item, Entry)> {
        told.entries.into_iter().filter(|(_, entry)| entry.way == Way::Alone).collect()
    }
}

/// Something to tell, and how often it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub what: What,
    pub times: u32,
}

impl Told {
    /// Whether something waits to be told later.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.entries.values().any(|entry| entry.waits.is_some()) || self.sums.values().any(|sum| sum.count > 0)
    }

    /// What is new in `items` against `wanted`. `explain` says where a change comes from; it is asked once for each. `may_be_there` says whether an item
    /// that is not in `items` found no place there: of such a one it is not told that it is gone, or that it is as signed again.
    pub fn judge(&mut self, items: &Items, wanted: &Items, now_ms: u64, may_be_there: &dyn Fn(&Item, &Mark) -> bool, explain: &mut dyn FnMut(&Item, Option<&Mark>) -> Cause) -> Vec<News> {
        let mut out = Vec::new();
        let differences: BTreeMap<&Item, (Option<&Mark>, Option<&Mark>)> = items.against(wanted).into_iter().map(|(item, was, is)| (item, (was, is))).collect();
        let mut alone: BTreeMap<Whose, usize> = BTreeMap::new();
        for entry in self.entries.values().filter(|entry| entry.way == Way::Alone) {
            *alone.entry(entry.whose).or_default() += 1;
        }
        for (item, (was, is)) in &differences {
            if is.is_none() && was.is_some_and(|was| may_be_there(item, was)) {
                continue;
            }
            let stands = is.map_or(Stood::Gone, |is| Stood::Is(is.clone()));
            if !self.is_news(item, &stands, now_ms) {
                continue;
            }
            let cause = explain(item, *is);
            let what = match (was, is) {
                (Some(was), Some(is)) => What::Changed { item: (*item).clone(), was: (*was).clone(), is: (*is).clone(), cause },
                (None, Some(is)) => What::Added { item: (*item).clone(), is: (*is).clone(), cause },
                (Some(was), None) => What::Removed { item: (*item).clone(), was: (*was).clone(), cause },
                (None, None) => continue,
            };
            // root comes first in the order, so what was or is a thing of root is one of root
            let whose = [was, is].into_iter().flatten().map(|mark| item.whose(mark)).min().unwrap_or(Whose::Root);
            out.extend(self.tell(item, stands, what, whose, &mut alone, now_ms));
        }
        let is_back = |item: &Item, entry: &Entry| {
            entry.way == Way::Alone
                && !differences.contains_key(item)
                && match &entry.stood {
                    Stood::AsWanted => false,
                    Stood::Gone => true,
                    Stood::Is(mark) => !may_be_there(item, mark),
                }
        };
        let back: Vec<(Item, Whose)> = self.entries.iter().filter(|(item, entry)| is_back(item, entry)).map(|(item, entry)| (item.clone(), entry.whose)).collect();
        for (item, whose) in back {
            let what = What::Back { item: item.clone() };
            out.extend(self.tell(&item, Stood::AsWanted, what, whose, &mut alone, now_ms));
        }
        self.entries.retain(|item, entry| match entry.way {
            Way::Alone => entry.stood != Stood::AsWanted || differences.contains_key(item) || now_ms.saturating_sub(entry.at_ms) < QUIET_MS,
            Way::InSum => differences.contains_key(item),
        });
        out.extend(self.sums(now_ms));
        out
    }

    /// The sums that are due: the first one at once, and then at most one for each account in the quiet time.
    fn sums(&mut self, now_ms: u64) -> Vec<News> {
        let mut out = Vec::new();
        for (whose, sum) in &mut self.sums {
            if sum.count > 0 && !sum.is_quiet(now_ms) {
                let Sum { count, weight, .. } = std::mem::replace(sum, Sum { told_ms: Some(now_ms), ..Sum::NONE });
                out.push(News { what: What::NotAll { left: LeftOut { list: List::Changes { weight }, whose: *whose, count } }, times: 1 });
            }
        }
        self.sums.retain(|_, sum| sum.count > 0 || sum.is_quiet(now_ms));
        out
    }

    /// The current state of the item is accepted, so pending reports about it are dropped.
    pub fn settle(&mut self, item: &Item) {
        self.entries.remove(item);
    }

    fn is_news(&mut self, item: &Item, stands: &Stood, now_ms: u64) -> bool {
        match self.entries.get_mut(item) {
            Some(entry) if entry.stood == *stands => {
                entry.waits = None;
                false
            }
            // it waits already, and where it comes from was asked
            Some(entry) => entry.waits.as_ref() != Some(stands) || now_ms.saturating_sub(entry.at_ms) >= QUIET_MS,
            None => true,
        }
    }

    /// Tells it, or keeps it until the quiet time is over. What weighs more than the last one never waits. Without a place for its account it is counted.
    /// `alone` has the places that are taken.
    fn tell(&mut self, item: &Item, stands: Stood, what: What, whose: Whose, alone: &mut BTreeMap<Whose, usize>, now_ms: u64) -> Option<News> {
        let weight = what.weight();
        let is_in_sum = match self.entries.get(item).map(|entry| entry.way) {
            Some(Way::Alone) => false,
            Some(Way::InSum) => true,
            None => {
                let taken = alone.get(&whose).copied().unwrap_or(0);
                let of_accounts: usize = alone.iter().filter(|(whose, _)| **whose != Whose::Root).map(|(_, taken)| taken).sum();
                taken >= ONE_BY_ONE.of(whose) || whose != Whose::Root && of_accounts >= ONE_BY_ONE.accounts
            }
        };
        if is_in_sum {
            let sum = self.sums.entry(whose).or_insert(Sum::NONE);
            (sum.count, sum.weight) = (sum.count.saturating_add(1), sum.weight.max(weight));
            self.entries.insert(item.clone(), Entry { stood: stands, waits: None, weight, at_ms: now_ms, times: 0, whose, way: Way::InSum });
            return None;
        }
        let mut times = 1;
        if let Some(entry) = self.entries.get_mut(item) {
            if entry.waits.as_ref() != Some(&stands) {
                entry.times = entry.times.saturating_add(1);
            }
            if weight <= entry.weight && now_ms.saturating_sub(entry.at_ms) < QUIET_MS {
                entry.waits = Some(stands);
                return None;
            }
            times = entry.times;
        } else {
            *alone.entry(whose).or_default() += 1;
        }
        self.entries.insert(item.clone(), Entry { stood: stands, waits: None, weight, at_ms: now_ms, times: 0, whose, way: Way::Alone });
        Some(News { what, times: times.max(1) })
    }
}

/// The same for things that are no items: a sign-in, a program that a service started. One line for each name in the quiet time.
#[derive(Clone, Debug, Default)]
pub struct Quiet(BTreeMap<String, (u64, u32, Option<What>)>);

impl Quiet {
    /// Tells `what`, or counts it.
    pub fn tell(&mut self, name: String, what: What, now_ms: u64) -> Option<News> {
        match self.0.get_mut(&name) {
            Some((at, times, waits)) if now_ms.saturating_sub(*at) < QUIET_MS => {
                *times = times.saturating_add(1);
                *waits = Some(what);
                None
            }
            Some(_) | None => {
                if self.0.len() < MOST {
                    self.0.insert(name, (now_ms, 0, None));
                }
                Some(News { what, times: 1 })
            }
        }
    }

    /// What was counted and whose quiet time is over.
    pub fn over(&mut self, now_ms: u64) -> Vec<News> {
        let mut out = Vec::new();
        self.0.retain(|_, (at, times, waits)| {
            if now_ms.saturating_sub(*at) < QUIET_MS {
                return true;
            }
            match waits.take() {
                Some(what) => {
                    out.push(News { what, times: *times });
                    (*at, *times) = (now_ms, 0);
                    true
                }
                None => false,
            }
        });
        out
    }
}

#[cfg(test)]
#[path = "judge_test.rs"]
mod tests;
