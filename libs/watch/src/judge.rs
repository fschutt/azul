//! What a difference means, and whether it was told already.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    alert::{is_loopback, Cause, Group, LeftOut, List, Weight, What},
    item::{Item, Items, Mark},
    share::{Shares, Whose},
};

/// The same thing is told once in this time, with how often it happened.
pub const QUIET_MS: u64 = 60_000;
/// How many names of one group are told one by one in the quiet time. A program can give itself another name with each look.
const NAMES: usize = 20;
/// How many ports of a job its alert names.
const PORTS_OF_JOB: usize = 20;
/// How many items can stand as told at the same time: so many that weigh more than a note, and so many notes. What an account changes beyond that is told as
/// one sum. Example: an account opens 64 ports that only this server reaches, which are notes, and then one that everybody reaches. That one has a place.
static ONE_BY_ONE: Shares = Shares { root: 4_096, account: 64, accounts: 1_024 };

/// Whose items have a place, and whether these are notes.
#[derive(Default)]
struct Places(BTreeMap<(Whose, bool), usize>);

impl Places {
    /// Takes a place, when there is one.
    fn take(&mut self, whose: Whose, weight: Weight) -> bool {
        let is_note = weight == Weight::Note;
        let of_accounts: usize = self.0.iter().filter(|((of, note), _)| *of != Whose::Root && *note == is_note).map(|(_, taken)| taken).sum();
        let taken = self.0.entry((whose, is_note)).or_default();
        let is_free = *taken < ONE_BY_ONE.of(whose) && (whose == Whose::Root || of_accounts < ONE_BY_ONE.accounts);
        *taken += usize::from(is_free);
        is_free
    }
}

/// How an item stood when it was told last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "is", rename_all = "kebab-case")]
enum Stood {
    AsWanted,
    Gone,
    Is(Mark),
}

/// How an item is told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Way {
    /// With an alert of its own.
    Alone,
    /// Its account had no place left: it is only counted in the sum.
    InSum,
    /// With the other ports of the job with this name. It takes no place.
    OfJob { name: String },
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

/// Changes that found no place.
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

/// The sums, by whose the changes are or by what they are about.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sums<K>(BTreeMap<K, Sum>);

impl<K> Default for Sums<K> {
    fn default() -> Sums<K> {
        Sums(BTreeMap::new())
    }
}

impl<K: Ord + Clone> Sums<K> {
    fn count(&mut self, of: K, weight: Weight) {
        let sum = self.0.entry(of).or_insert(Sum::NONE);
        (sum.count, sum.weight) = (sum.count.saturating_add(1), sum.weight.max(weight));
    }

    fn wait(&self) -> bool {
        self.0.values().any(|sum| sum.count > 0)
    }

    /// The sums that are due: the first one at once, and then at most one of each in the quiet time.
    fn due(&mut self, now_ms: u64) -> Vec<(K, u64, Weight)> {
        let mut out = Vec::new();
        for (of, sum) in &mut self.0 {
            if sum.count > 0 && !sum.is_quiet(now_ms) {
                let Sum { count, weight, .. } = std::mem::replace(sum, Sum { told_ms: Some(now_ms), ..Sum::NONE });
                out.push((of.clone(), count, weight));
            }
        }
        self.0.retain(|_, sum| sum.count > 0 || sum.is_quiet(now_ms));
        out
    }
}

fn not_all(list: List, whose: Whose, count: u64) -> News {
    News { what: What::NotAll { left: LeftOut { list, whose, count } }, times: 1 }
}

/// What was told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(Item, Entry)>", into = "Vec<(Item, Entry)>")]
pub struct Told {
    entries: BTreeMap<Item, Entry>,
    /// Each weight has a sum of its own: a critical one never waits behind a sum of notes.
    sums: Sums<(Whose, Weight)>,
    /// The ports of each job.
    jobs: Sums<String>,
}

impl From<Vec<(Item, Entry)>> for Told {
    fn from(list: Vec<(Item, Entry)>) -> Told {
        Told { entries: list.into_iter().collect(), sums: Sums::default(), jobs: Sums::default() }
    }
}

impl From<Told> for Vec<(Item, Entry)> {
    /// What was only counted is left out, also the ports of a job whose next line has not come yet: after a new start they are counted and told again.
    fn from(told: Told) -> Vec<(Item, Entry)> {
        let is_told = |way: &Way| match way {
            Way::Alone => true,
            Way::OfJob { name } => told.jobs.0.get(name).is_none_or(|sum| sum.count == 0),
            Way::InSum => false,
        };
        told.entries.into_iter().filter(|(_, entry)| is_told(&entry.way)).collect()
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
        self.entries.values().any(|entry| entry.waits.is_some()) || self.sums.wait() || self.jobs.wait()
    }

    /// The open ports of this job, for the evidence: first those that other servers reach.
    #[must_use]
    pub fn ports_of_job(&self, job: &str) -> Vec<&Item> {
        let mut ports: Vec<&Item> = self.entries.iter().filter(|(_, entry)| matches!(&entry.way, Way::OfJob { name } if name == job)).map(|(item, _)| item).collect();
        ports.sort_by_key(|item| is_loopback(item));
        ports.truncate(PORTS_OF_JOB);
        ports
    }

    /// What is new in `items` against `wanted`. `explain` says where a change comes from; it is asked once for each. `may_be_there` says whether an item
    /// that is not in `items` found no place there: of such a one it is not told that it is gone, or that it is as signed again.
    pub fn judge(&mut self, items: &Items, wanted: &Items, now_ms: u64, may_be_there: &dyn Fn(&Item, &Mark) -> bool, explain: &mut dyn FnMut(&Item, Option<&Mark>) -> Cause) -> Vec<News> {
        let mut out = Vec::new();
        let differences: BTreeMap<&Item, (Option<&Mark>, Option<&Mark>)> = items.against(wanted).into_iter().map(|(item, was, is)| (item, (was, is))).collect();
        let mut places = Places::default();
        for entry in self.entries.values().filter(|entry| entry.way == Way::Alone) {
            *places.0.entry((entry.whose, entry.weight == Weight::Note)).or_default() += 1;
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
            // root comes first in the order, so what was or is a thing of root is one of root
            let whose = [was, is].into_iter().flatten().map(|mark| item.whose(mark)).min().unwrap_or(Whose::Root);
            if let Cause::Job { name } = cause {
                // any program of this account can say that it is a job, with another name for each port
                let has_line = self.jobs.0.len() < NAMES || self.jobs.0.contains_key(&name);
                let name = if has_line { name } else { String::new() };
                self.jobs.count(name.clone(), Weight::Note);
                self.entries.insert((*item).clone(), Entry { stood: stands, waits: None, weight: Weight::Note, at_ms: now_ms, times: 0, whose, way: Way::OfJob { name } });
                continue;
            }
            let what = match (was, is) {
                (Some(was), Some(is)) => What::Changed { item: (*item).clone(), was: (*was).clone(), is: (*is).clone(), cause },
                (None, Some(is)) => What::Added { item: (*item).clone(), is: (*is).clone(), cause },
                (Some(was), None) => What::Removed { item: (*item).clone(), was: (*was).clone(), cause },
                (None, None) => continue,
            };
            out.extend(self.tell(item, stands, what, whose, &mut places, now_ms));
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
            out.extend(self.tell(&item, Stood::AsWanted, what, whose, &mut places, now_ms));
        }
        self.entries.retain(|item, entry| match entry.way {
            Way::Alone => entry.stood != Stood::AsWanted || differences.contains_key(item) || now_ms.saturating_sub(entry.at_ms) < QUIET_MS,
            Way::InSum | Way::OfJob { .. } => differences.contains_key(item),
        });
        out.extend(self.sums.due(now_ms).into_iter().map(|((whose, _), count, weight)| not_all(List::Changes { weight }, whose, count)));
        out.extend(self.jobs.due(now_ms).into_iter().map(|(name, count, _)| News { what: What::PortsOfJob { name }, times: u32::try_from(count).unwrap_or(u32::MAX) }));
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
    /// `places` has the ones that are taken.
    fn tell(&mut self, item: &Item, stands: Stood, what: What, whose: Whose, places: &mut Places, now_ms: u64) -> Option<News> {
        let weight = what.weight();
        let has_place = match self.entries.get(item).map(|entry| (&entry.way, entry.weight)) {
            Some((Way::Alone, _)) => true,
            Some((Way::InSum, held)) if weight <= held => false,
            // it weighs more now, or its job does not explain it any more
            Some((Way::InSum | Way::OfJob { .. }, _)) | None => places.take(whose, weight),
        };
        if !has_place {
            self.sums.count((whose, weight), weight);
            self.entries.insert(item.clone(), Entry { stood: stands, waits: None, weight, at_ms: now_ms, times: 0, whose, way: Way::InSum });
            return None;
        }
        let mut times = 1;
        if let Some(entry) = self.entries.get_mut(item).filter(|entry| entry.way == Way::Alone) {
            if entry.waits.as_ref() != Some(&stands) {
                entry.times = entry.times.saturating_add(1);
            }
            if weight <= entry.weight && now_ms.saturating_sub(entry.at_ms) < QUIET_MS {
                entry.waits = Some(stands);
                return None;
            }
            times = entry.times;
        }
        self.entries.insert(item.clone(), Entry { stood: stands, waits: None, weight, at_ms: now_ms, times: 0, whose, way: Way::Alone });
        Some(News { what, times: times.max(1) })
    }
}

/// A name that was told, and what came with it since then.
#[derive(Clone, Debug)]
struct Named {
    at_ms: u64,
    times: u32,
    waits: Option<What>,
}

/// The same for things that are no items: a sign-in, a program that a service started. One line for each name in the quiet time, and for at most
/// [`NAMES`] names of a group. What is beyond that is told as one sum.
#[derive(Clone, Debug, Default)]
pub struct Quiet {
    names: BTreeMap<Group, BTreeMap<String, Named>>,
    sums: Sums<Group>,
}

impl Quiet {
    /// Tells `what`, or counts it.
    pub fn tell(&mut self, group: Group, name: String, what: What, now_ms: u64) -> Option<News> {
        let names = self.names.entry(group.clone()).or_default();
        if names.len() >= NAMES && !names.contains_key(&name) {
            self.sums.count(group, what.weight());
            return None;
        }
        match names.get_mut(&name) {
            Some(named) if now_ms.saturating_sub(named.at_ms) < QUIET_MS => {
                named.times = named.times.saturating_add(1);
                named.waits = Some(what);
                None
            }
            Some(_) | None => {
                names.insert(name, Named { at_ms: now_ms, times: 0, waits: None });
                Some(News { what, times: 1 })
            }
        }
    }

    /// What was counted and whose quiet time is over.
    pub fn over(&mut self, now_ms: u64) -> Vec<News> {
        let mut out = Vec::new();
        self.names.retain(|_, names| {
            names.retain(|_, named| {
                if now_ms.saturating_sub(named.at_ms) < QUIET_MS {
                    return true;
                }
                match named.waits.take() {
                    Some(what) => {
                        out.push(News { what, times: named.times });
                        (named.at_ms, named.times) = (now_ms, 0);
                        true
                    }
                    None => false,
                }
            });
            !names.is_empty()
        });
        out.extend(self.sums.due(now_ms).into_iter().map(|(of, count, weight)| not_all(List::Names { of, weight }, Whose::NotKnown, count)));
        out
    }
}

#[cfg(test)]
#[path = "judge_test.rs"]
mod tests;
