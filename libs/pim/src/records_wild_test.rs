//! Events and contacts at random, as `task_sync_wild_test` for tasks.

use std::collections::{BTreeMap, BTreeSet};

use azul_storage::{testing::TempDir, Drive, LocalDrive};

use super::records_test::{Card, Device};
use super::*;
use crate::{
    shared_files::{rough::{Rough, Step}, save, Checked, Saved},
    task_sync::sim::{all_end_well, Rng},
};

type Folder = BTreeMap<String, Vec<u8>>;

#[derive(Clone, Copy, Default)]
struct Rules {
    devices: usize,
    slow: bool,
    fails: u64,
    between: bool,
    half: bool,
    cuts: bool,
    deletes: bool,
    /// A contact's name is written over too (two versions of one field make a second record).
    names: bool,
    /// As the apps do it: every edit and every look is saved at once.
    prompt: bool,
    /// The records were written in so many runs before that their lines are cut.
    aged: bool,
}

enum Flight {
    Taken(Vec<Checked>),
    Ran(Saved),
}

struct Wild {
    rules: Rules,
    dirs: Vec<TempDir>,
    d: Vec<Device>,
    flight: Vec<Option<Flight>>,
    last: Vec<Folder>,
    hub: Folder,
    rng: Rng,
    copies: u32,
    window: u64,
    log: Vec<String>,
    /// Each tag with its record.
    added: Vec<(String, String)>,
    removed: Vec<(String, String)>,
    names: BTreeMap<String, String>,
    may_go: BTreeSet<String>,
    ever: BTreeSet<String>,
    /// The tags that are back on a device whose window says that there were two versions.
    told: BTreeSet<String>,
}

fn all_of(drive: &LocalDrive) -> Folder {
    azul_storage::ops::list_all(drive, "c/")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|o| Some((o.key.clone(), drive.get(&o.key).ok()?)))
        .collect()
}

impl Wild {
    fn new(seed: u64, rules: Rules) -> Wild {
        let n = rules.devices;
        let dirs: Vec<TempDir> = (0..n).map(|_| TempDir::create()).collect();
        let mut x = Device::in_window(&dirs[0], seed << 20);
        for id in ["a", "b"] {
            x.put(Card::new(id, &format!("name-{id}"), &["old0", "old1", "old2"]));
        }
        // One that nobody touches: a folder without a file counts as a disk that is not there, and no save goes into it.
        x.put(Card::new("c", "name-c", &[]));
        x.save();
        for n in 1..if rules.aged { 18_u64 } else { 1 } {
            x = Device::in_window(&dirs[0], seed << 20 | n << 10);
            for tags in [&["old0", "old1", "old2", "old3"][..], &["old0", "old1", "old2"]] {
                for id in ["a", "b"] {
                    x.put(Card::new(id, &format!("name-{id}"), tags));
                }
                x.save();
            }
        }
        let mut w = Wild {
            rules,
            d: vec![x],
            flight: (0..n).map(|_| None).collect(),
            last: vec![Folder::new(); n],
            hub: Folder::new(),
            rng: Rng(seed),
            copies: 0,
            window: seed << 20,
            log: Vec::new(),
            added: Vec::new(),
            removed: Vec::new(),
            names: BTreeMap::new(),
            may_go: BTreeSet::new(),
            ever: BTreeSet::new(),
            told: BTreeSet::new(),
            dirs,
        };
        for i in 1..n {
            let d = w.start(i);
            w.d.push(d);
        }
        for i in (0..n).chain(0..n).chain(0..n) {
            w.sync(i, false);
            w.d[i].settle();
        }
        w
    }

    fn start(&mut self, i: usize) -> Device {
        self.window += 1;
        Device::in_window(&self.dirs[i], self.window)
    }

    fn drive(&self, i: usize) -> LocalDrive {
        LocalDrive::new(&self.dirs[i].0)
    }

    fn note(&mut self, i: usize, what: &str) {
        let shown: Vec<String> =
            self.d[i].cards.iter().map(|c| format!("{:.8} {} {}", c.id, c.name, c.tags.join(","))).collect();
        let files = all_of(&self.d[i].drive);
        for bytes in files.values() {
            let text = String::from_utf8_lossy(bytes).into_owned();
            self.ever.extend(text.split('"').filter(|w| w.starts_with("new") || w.starts_with("name-")).map(str::to_string));
        }
        let on_disk: String = files
            .into_iter()
            .map(|(key, bytes)| format!("\n    {key}: {}", String::from_utf8_lossy(&bytes).split_whitespace().collect::<Vec<_>>().join(" ")))
            .collect();
        self.log.push(format!("device {i} {what}: shows {shown:?}{on_disk}"));
    }

    fn look(&mut self, i: usize) {
        if self.flight[i].is_none() {
            let news = self.d[i].look();
            self.hear(i, &news);
            if self.rules.prompt && !self.rules.slow {
                self.save(i, false);
            }
        }
    }

    /// What the window says: of a record it names, what somebody took away is there again.
    fn hear(&mut self, i: usize, news: &News) {
        let files = all_of(&self.d[i].drive);
        for key in news.both.iter().chain(&news.unsure) {
            let shown = self.d[i].cards.iter().filter(|c| c.key() == *key).flat_map(|c| &c.tags);
            let written = files.get(key).map(|bytes| String::from_utf8_lossy(bytes).into_owned()).unwrap_or_default();
            let written = written.split('"').map(str::to_string);
            self.told.extend(shown.cloned().chain(written));
        }
    }

    fn save_part(&mut self, i: usize, rough: bool) {
        match self.flight[i].take() {
            None => {
                if !rough || self.rng.roll(2) == 0 {
                    self.d[i].queue.retry();
                }
                let d = &mut self.d[i];
                let Some(batch) = d.queue.take() else {
                    return;
                };
                self.flight[i] = Some(Flight::Taken(d.known.checked(batch, &d.queue, |_| true)));
            }
            Some(Flight::Taken(batch)) => {
                let seed = self.rng.roll(1 << 30);
                let drive = Rough::new(self.drive(i), seed);
                if rough {
                    let mut state = drive.state.lock().unwrap();
                    state.fails = self.rules.fails;
                    if self.rules.between {
                        state.steps = self.downloads(i);
                    }
                }
                let saved = save(&drive, batch, merge_file::<Card>);
                for (key, _, new) in drive.state.into_inner().unwrap().done {
                    match new {
                        Some(new) => self.last[i].insert(key, new),
                        None => self.last[i].remove(&key),
                    };
                }
                self.flight[i] = Some(Flight::Ran(saved));
            }
            Some(Flight::Ran(saved)) => {
                let d = &mut self.d[i];
                d.queue.finish(saved.failed.clone());
                let changes = d.known.landed(&saved, kind::<Card>);
                let news = apply(&mut d.cards, &mut d.queue, &mut d.known, &changes);
                self.hear(i, &news);
            }
        }
    }

    fn save(&mut self, i: usize, rough: bool) {
        for _ in 0..3 {
            self.save_part(i, rough);
            if self.flight[i].is_none() {
                return;
            }
        }
    }

    fn downloads(&self, f: usize) -> Vec<Step> {
        let mine = all_of(&self.drive(f));
        let mut keys: BTreeSet<&String> = self.hub.keys().collect();
        keys.extend(self.last[f].keys());
        keys.into_iter()
            .filter(|k| mine.get(*k) == self.last[f].get(*k) && self.hub.get(*k) != self.last[f].get(*k))
            .map(|k| (k.clone(), self.last[f].get(k).cloned(), self.hub.get(k).cloned()))
            .collect()
    }

    fn set(&self, i: usize, key: &str, bytes: Option<&Vec<u8>>) {
        match bytes {
            Some(bytes) => self.d[i].drive.put(key, bytes).unwrap(),
            None => {
                let _gone = self.d[i].drive.delete(key);
            }
        }
    }

    fn sync(&mut self, i: usize, rough: bool) {
        let drive = self.drive(i);
        let mut keys: BTreeSet<String> = all_of(&drive).into_keys().collect();
        keys.extend(self.hub.keys().cloned());
        keys.extend(self.last[i].keys().cloned());
        let mut keys: Vec<String> = keys.into_iter().collect();
        if rough && self.rules.half {
            for at in (1..keys.len()).rev() {
                let other = self.rng.roll(at as u64 + 1) as usize;
                keys.swap(at, other);
            }
            if self.rng.roll(3) == 0 {
                let many = keys.len() as u64;
                keys.truncate(self.rng.roll(many + 1) as usize);
            }
        }
        for key in keys {
            let (mine, server) = (drive.get(&key).ok(), self.hub.get(&key).cloned());
            let was = self.last[i].get(&key).cloned();
            let one = if mine == server || server == was {
                mine
            } else if mine == was {
                server
            } else if mine.is_none() || server.is_none() {
                mine.or(server)
            } else {
                self.copies += 1;
                let copy = key.replace(".card", &format!(" (conflicted copy {}).card", self.copies));
                let (win, lose) = if self.rng.roll(3) > 0 { (server, mine.clone()) } else { (mine.clone(), server) };
                self.set(i, &copy, lose.as_ref());
                self.hub.insert(copy.clone(), lose.clone().unwrap());
                self.last[i].insert(copy, lose.unwrap());
                if self.rng.roll(2) == 0 {
                    self.look(i);
                }
                if drive.get(&key).ok() != mine {
                    continue;
                }
                win
            };
            self.set(i, &key, one.as_ref());
            match one {
                Some(one) => {
                    self.hub.insert(key.clone(), one.clone());
                    self.last[i].insert(key, one);
                }
                None => {
                    self.hub.remove(&key);
                    self.last[i].remove(&key);
                }
            }
        }
    }

    fn all(&self) -> Vec<Folder> {
        (0..self.dirs.len()).map(|f| all_of(&self.drive(f))).collect()
    }

    fn rest(&mut self, rounds: usize) {
        for i in 0..self.d.len() {
            while self.flight[i].is_some() {
                self.save_part(i, false);
            }
        }
        let mut before = Vec::new();
        for _ in 0..rounds {
            for i in 0..self.d.len() {
                for _ in 0..3 {
                    self.look(i);
                    self.save(i, false);
                }
                self.sync(i, false);
                self.note(i, "rest");
            }
            let now = self.all();
            if now == before && now.iter().all(|files| *files == now[0]) {
                return;
            }
            before = now;
        }
    }

    fn step(&mut self, step: u32) {
        let i = self.rng.roll(self.d.len() as u64) as usize;
        let what = self.rng.roll(12);
        let any = self.rng.roll(1 << 20) as usize;
        let id = ["a", "b"][any % 2];
        let own = self.d[i].cards.iter().find(|c| c.id == id).cloned();
        let word = match (what, own) {
            (0 | 1, Some(mut card)) => {
                let tag = format!("new{step:03}");
                card.tags.push(tag.clone());
                self.added.push((tag, id.to_string()));
                self.d[i].put(card);
                "adds"
            }
            (2, Some(mut card)) if !card.tags.is_empty() => {
                let tag = card.tags.remove((any / 2) % card.tags.len());
                self.removed.push((tag, id.to_string()));
                self.d[i].put(card);
                "removes"
            }
            (3, Some(mut card)) if self.rules.names => {
                let name = format!("name-{step:03}");
                self.names.insert(name.clone(), std::mem::replace(&mut card.name, name));
                self.d[i].put(card);
                "names"
            }
            (4, Some(card)) if self.rules.deletes && step > 6 => {
                self.may_go.extend(card.tags.iter().cloned());
                let mut at = Some(card.name.clone());
                while let Some(n) = at {
                    at = self.names.get(&n).cloned();
                    self.may_go.insert(n);
                }
                let key = card.key();
                let d = &mut self.d[i];
                d.cards.retain(|c| c.id != id);
                for copy in d.known.held_copies(&key) {
                    d.queue.delete(copy);
                }
                d.queue.delete(key);
                "deletes"
            }
            (5, _) if self.rules.cuts => {
                if let Some(Flight::Taken(batch)) = self.flight[i].take() {
                    let n = self.rng.roll(batch.len() as u64 + 1) as usize;
                    let _some = save(&self.drive(i), batch.into_iter().take(n).collect(), merge_file::<Card>);
                }
                self.note(i, "power cut");
                let gone: Vec<String> = self.added.iter().map(|(t, _)| t).chain(self.names.keys()).filter(|t| !self.ever.contains(*t)).cloned().collect();
                self.may_go.extend(gone);
                self.d[i] = self.start(i);
                "starts after a power cut"
            }
            (6 | 7, _) => {
                self.sync(i, true);
                "syncs"
            }
            (8, _) => {
                self.look(i);
                "looks"
            }
            _ if self.rules.slow => {
                self.save_part(i, true);
                "saves a part"
            }
            _ => {
                self.save(i, true);
                "saves"
            }
        };
        if self.rules.prompt && !self.rules.slow && what != 6 && what != 7 {
            self.save(i, true);
        }
        self.note(i, &format!("{step} {id} {word}"));
    }

    fn run(&mut self, steps: u32) -> Result<(), String> {
        for step in 0..steps {
            self.step(step);
        }
        self.rest(60);
        let removed: BTreeSet<&String> = self.removed.iter().map(|(t, _)| t).collect();
        let mut over: BTreeSet<&String> = BTreeSet::new();
        // What another device's power cut may take was saved after all, when it is there.
        for n in self.names.keys().filter(|n| !self.may_go.contains(*n) || self.ever.contains(*n)) {
            let mut at = n;
            while let Some(was) = self.names.get(at) {
                over.insert(was);
                at = was;
            }
        }
        for (i, x) in self.d.iter().enumerate() {
            let lost: Vec<&String> = self
                .added
                .iter()
                .map(|(t, _)| t)
                .filter(|t| !removed.contains(t) && !self.may_go.contains(*t) && !x.cards.iter().any(|c| c.tags.contains(t)))
                .collect();
            let gone: Vec<&String> = self
                .names
                .keys()
                .filter(|n| !over.contains(n) && !self.may_go.contains(*n) && !x.cards.iter().any(|c| c.name == **n))
                .collect();
            let no: Vec<&&str> = ["a", "b"].iter().filter(|id| !self.rules.deletes && !x.cards.iter().any(|c| c.id == **id)).collect();
            if !lost.is_empty() || !gone.is_empty() || !no.is_empty() {
                return Err(format!("LOST: device {i} lost tags {lost:?}, names {gone:?}, records {no:?}"));
            }
            let back: Vec<&(String, String)> = self
                .removed
                .iter()
                .filter(|(t, _)| !self.told.contains(t))
                .filter(|(t, id)| !self.rules.cuts && !self.rules.deletes && x.cards.iter().any(|c| c.id == *id && c.tags.contains(t)))
                .collect();
            if !back.is_empty() {
                return Err(format!("UNDONE: device {i} shows {back:?} again"));
            }
        }
        let end = self.all();
        self.rest(4);
        if self.all() != end {
            return Err("still writing".into());
        }
        if end.iter().any(|f| *f != end[0]) {
            return Err(format!("no rest: {:?}", end.iter().map(|f| f.keys().cloned().collect::<Vec<_>>()).collect::<Vec<_>>()));
        }
        Ok(())
    }
}

fn wild(rules: Rules) {
    all_end_well(|seed| {
        let steps = 5 + (seed * 11 % 50) as u32;
        let mut w = Wild::new(seed * 104_743, rules);
        w.run(steps).map_err(|why| (steps, why, w.log.join("\n")))
    });
}

#[test]
fn three_devices_with_records() {
    wild(Rules { devices: 3, names: true, ..Rules::default() });
}
#[test]
fn three_devices_with_slow_saves_and_a_tool_that_stops_half_way() {
    wild(Rules { devices: 3, names: true, slow: true, half: true, between: true, ..Rules::default() });
}
#[test]
fn three_devices_where_writes_fail() {
    wild(Rules { devices: 3, names: true, fails: 4, ..Rules::default() });
}
#[test]
fn four_devices_that_delete() {
    wild(Rules { devices: 4, names: true, deletes: true, ..Rules::default() });
}
#[test]
fn three_devices_with_slow_saves_failing_writes_and_power_cuts() {
    wild(Rules { devices: 3, names: true, fails: 4, slow: true, cuts: true, ..Rules::default() });
}
#[test]
fn three_devices_with_power_cuts() {
    wild(Rules { devices: 3, names: true, cuts: true, ..Rules::default() });
}
#[test]
fn four_devices_with_slow_saves() {
    wild(Rules { devices: 4, slow: true, half: true, between: true, ..Rules::default() });
}

#[test]
fn three_devices_that_save_at_once() {
    wild(Rules { devices: 3, names: true, prompt: true, ..Rules::default() });
}
#[test]
fn two_devices_that_save_at_once_while_the_tool_works() {
    wild(Rules { devices: 2, names: true, prompt: true, half: true, between: true, ..Rules::default() });
}
#[test]
fn three_devices_that_save_at_once_and_delete() {
    wild(Rules { devices: 3, names: true, prompt: true, deletes: true, ..Rules::default() });
}
#[test]
fn three_devices_that_save_at_once_with_power_cuts() {
    wild(Rules { devices: 3, names: true, prompt: true, cuts: true, ..Rules::default() });
}
#[test]
fn three_devices_that_save_at_once_and_fail() {
    wild(Rules { devices: 3, names: true, prompt: true, fails: 4, ..Rules::default() });
}

/// With lines that are full.
fn aged(devices: usize) -> Rules {
    Rules { devices, names: true, aged: true, ..Rules::default() }
}
#[test]
fn a_long_past_three_devices() {
    wild(aged(3));
}
#[test]
fn a_long_past_four_devices_slow_and_half_way() {
    wild(Rules { slow: true, half: true, between: true, ..aged(4) });
}
#[test]
fn a_long_past_writes_fail() {
    wild(Rules { fails: 4, ..aged(3) });
}
#[test]
fn a_long_past_four_devices_that_delete() {
    wild(Rules { deletes: true, ..aged(4) });
}
#[test]
fn a_long_past_two_devices_that_save_at_once() {
    wild(Rules { prompt: true, half: true, between: true, ..aged(2) });
}
