//! What a difference means, and whether it was told already.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    alert::{Cause, Weight, What},
    item::{Item, Items, Mark},
};

/// The same thing is told once in this time, with how often it happened.
pub const QUIET_MS: u64 = 60_000;
/// The most things that are remembered as told.
const MOST: usize = 10_000;

/// How an item stood when it was told last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "is", rename_all = "kebab-case")]
enum Stood {
    AsWanted,
    Gone,
    Is(Mark),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    stood: Stood,
    /// How it stands now, when that is not told yet.
    waits: Option<Stood>,
    weight: Weight,
    at_ms: u64,
    times: u32,
}

/// What was told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(Item, Entry)>", into = "Vec<(Item, Entry)>")]
pub struct Told(BTreeMap<Item, Entry>);

impl From<Vec<(Item, Entry)>> for Told {
    fn from(list: Vec<(Item, Entry)>) -> Told {
        Told(list.into_iter().collect())
    }
}

impl From<Told> for Vec<(Item, Entry)> {
    fn from(told: Told) -> Vec<(Item, Entry)> {
        told.0.into_iter().collect()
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
        self.0.values().any(|entry| entry.waits.is_some())
    }

    /// What is new in `items` against `wanted`. `explain` says where a change comes from; it is asked once for each.
    pub fn judge(&mut self, items: &Items, wanted: &Items, now_ms: u64, explain: &mut dyn FnMut(&Item, Option<&Mark>) -> Cause) -> Vec<News> {
        let mut out = Vec::new();
        let differences: BTreeMap<&Item, (Option<&Mark>, Option<&Mark>)> = items.against(wanted).into_iter().map(|(item, was, is)| (item, (was, is))).collect();
        for (item, (was, is)) in &differences {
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
            out.extend(self.tell(item, stands, what, now_ms));
        }
        let back: Vec<Item> = self.0.iter().filter(|(item, entry)| !differences.contains_key(item) && entry.stood != Stood::AsWanted).map(|(item, _)| item.clone()).collect();
        for item in back {
            let what = What::Back { item: item.clone() };
            out.extend(self.tell(&item, Stood::AsWanted, what, now_ms));
        }
        self.0.retain(|item, entry| entry.stood != Stood::AsWanted || differences.contains_key(item) || now_ms.saturating_sub(entry.at_ms) < QUIET_MS);
        out
    }

    /// The current state of the item is accepted, so pending reports about it are dropped.
    pub fn settle(&mut self, item: &Item) {
        self.0.remove(item);
    }

    fn is_news(&mut self, item: &Item, stands: &Stood, now_ms: u64) -> bool {
        match self.0.get_mut(item) {
            Some(entry) if entry.stood == *stands => {
                entry.waits = None;
                false
            }
            // it waits already, and where it comes from was asked
            Some(entry) => entry.waits.as_ref() != Some(stands) || now_ms.saturating_sub(entry.at_ms) >= QUIET_MS,
            None => true,
        }
    }

    /// Tells it, or keeps it until the quiet time is over. What weighs more than the last one never waits.
    fn tell(&mut self, item: &Item, stands: Stood, what: What, now_ms: u64) -> Option<News> {
        let weight = what.weight();
        if self.0.len() >= MOST && !self.0.contains_key(item) {
            return Some(News { what, times: 1 });
        }
        let mut times = 1;
        if let Some(entry) = self.0.get_mut(item) {
            if entry.waits.as_ref() != Some(&stands) {
                entry.times = entry.times.saturating_add(1);
            }
            if weight <= entry.weight && now_ms.saturating_sub(entry.at_ms) < QUIET_MS {
                entry.waits = Some(stands);
                return None;
            }
            times = entry.times;
        }
        self.0.insert(item.clone(), Entry { stood: stands, waits: None, weight, at_ms: now_ms, times: 0 });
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
