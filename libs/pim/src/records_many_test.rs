//! Records (events, contacts) on two and three devices at random, with a sync tool that works through a server or on
//! one folder: what was typed is in a record at the end, and no record goes that nobody deleted.

use std::collections::{BTreeMap, BTreeSet};

use azul_storage::{testing::TempDir, Drive};

use super::records_test::{Card, Device};
use crate::task_sync::sim::{all_end_well, Rng};

type Files = BTreeMap<String, Vec<u8>>;

fn files(d: &Device) -> Files {
    let all = azul_storage::ops::list_all(&d.drive, "c/").unwrap_or_default();
    all.into_iter().map(|o| (o.key.clone(), d.drive.get(&o.key).unwrap())).collect()
}

fn set(d: &Device, key: &str, bytes: Option<&Vec<u8>>) {
    match bytes {
        Some(bytes) => d.drive.put(key, bytes).unwrap(),
        None => {
            let _gone = d.drive.delete(key);
        }
    }
}

struct Many {
    dirs: Vec<TempDir>,
    d: Vec<Device>,
    last: Vec<Files>,
    /// The files on the tool's server; `None`: all on one folder.
    hub: Option<Files>,
    rng: Rng,
    copies: u32,
    window: u64,
    log: Vec<String>,
}

impl Many {
    fn new(seed: u64, n: usize, shared: bool) -> Many {
        let dirs: Vec<TempDir> = (0..n).map(|_| TempDir::create()).collect();
        let mut x = Device::in_window(&dirs[0], seed << 20);
        for id in ["a", "b", "c"] {
            x.put(Card::new(id, &format!("first {id}"), &["home"]));
        }
        x.save();
        let mut w = Many {
            last: vec![Files::new(); n],
            hub: (!shared).then(Files::new),
            d: vec![x],
            rng: Rng(seed),
            copies: 0,
            window: seed << 20,
            log: Vec::new(),
            dirs,
        };
        for i in 1..n {
            let d = w.start(i);
            w.d.push(d);
        }
        for i in (0..n).chain(0..n) {
            w.sync(i);
            w.d[i].settle();
        }
        w
    }

    fn start(&mut self, i: usize) -> Device {
        self.window += 1;
        Device::in_window(if self.hub.is_none() { &self.dirs[0] } else { &self.dirs[i] }, self.window)
    }

    fn note(&mut self, i: usize, what: &str) {
        let shown: Vec<String> =
            self.d[i].cards.iter().map(|c| format!("{:.8} {} {}", c.id, c.name, c.tags.join(","))).collect();
        let of = |(key, bytes): (String, Vec<u8>)| format!("\n    {key}: {}", String::from_utf8_lossy(&bytes).replace('\n', " "));
        let on_disk: String = files(&self.d[i]).into_iter().map(of).collect();
        self.log.push(format!("device {i} {what}: shows {shown:?}{on_disk}"));
    }

    fn sync(&mut self, i: usize) {
        let Some(mut hub) = self.hub.take() else {
            return;
        };
        let mut keys: BTreeSet<String> = files(&self.d[i]).into_keys().collect();
        keys.extend(hub.keys().cloned());
        keys.extend(self.last[i].keys().cloned());
        for key in keys {
            let (mine, server) = (files(&self.d[i]).get(&key).cloned(), hub.get(&key).cloned());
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
                set(&self.d[i], &copy, lose.as_ref());
                hub.insert(copy.clone(), lose.clone().unwrap());
                self.last[i].insert(copy, lose.unwrap());
                if self.rng.roll(2) == 0 {
                    self.d[i].look();
                }
                if files(&self.d[i]).get(&key) != mine.as_ref() {
                    continue;
                }
                win
            };
            set(&self.d[i], &key, one.as_ref());
            match one {
                Some(one) => {
                    hub.insert(key.clone(), one.clone());
                    self.last[i].insert(key, one);
                }
                None => {
                    hub.remove(&key);
                    self.last[i].remove(&key);
                }
            }
        }
        self.hub = Some(hub);
    }

    fn rest(&mut self, rounds: usize) {
        let mut before = Vec::new();
        for _ in 0..rounds {
            for i in 0..self.d.len() {
                for _ in 0..3 {
                    self.d[i].look();
                    self.d[i].save();
                }
                self.sync(i);
                self.note(i, "rest");
            }
            let now: Vec<Files> = self.d.iter().map(files).collect();
            if now == before && now.iter().all(|files| *files == now[0]) {
                return;
            }
            before = now;
        }
    }

    /// Every tag that was added is in a record at the end; so is every name, unless somebody who saw it wrote another
    /// one. Only the record `c` is ever deleted: `a` and `b` are there.
    fn run(&mut self, steps: u64, restart: bool) -> Result<(), String> {
        let n = self.d.len();
        let (mut tags, mut names, mut over) = (Vec::new(), Vec::new(), BTreeSet::new());
        for step in 0..steps {
            let i = self.rng.roll(n as u64) as usize;
            let what = self.rng.roll(9);
            let word = match what {
                7 => {
                    self.sync(i);
                    "syncs"
                }
                0..=2 => {
                    // Not `c`: what is typed there may go with it.
                    let own: Vec<Card> = self.d[i].cards.iter().filter(|c| c.id == "a" || c.id == "b").cloned().collect();
                    let at = self.rng.roll(own.len().max(1) as u64) as usize;
                    let Some(mut card) = own.get(at).cloned() else {
                        return Err(format!("step {step}: device {i} has no record"));
                    };
                    if what == 0 {
                        over.insert(card.name.clone());
                        card.name = format!("name{step}");
                        names.push(card.name.clone());
                    } else {
                        card.tags.push(format!("tag{step}"));
                        tags.push(format!("tag{step}"));
                    }
                    self.d[i].put(card);
                    "types"
                }
                3 if restart && self.d[i].queue.is_idle() => {
                    self.d[i] = self.start(i);
                    "starts"
                }
                4 => {
                    self.d[i].look();
                    "looks"
                }
                5 if step > 8 => {
                    let d = &mut self.d[i];
                    if d.cards.iter().any(|c| c.id == "c") {
                        d.cards.retain(|c| c.id != "c");
                        d.known.held_copies("c/c.card").into_iter().for_each(|copy| d.queue.delete(copy));
                        d.queue.delete("c/c.card".into());
                    }
                    "deletes c"
                }
                _ => {
                    self.d[i].save();
                    "saves"
                }
            };
            self.note(i, &format!("{step} {word}"));
        }
        self.rest(60);
        for (i, x) in self.d.iter().enumerate() {
            if let Some(id) = ["a", "b"].iter().find(|id| !x.cards.iter().any(|c| c.id == **id)) {
                return Err(format!("device {i} has no record {id}"));
            }
            let lost: Vec<&String> = tags.iter().filter(|t| !x.cards.iter().any(|c| c.tags.contains(t))).collect();
            let gone: Vec<&String> =
                names.iter().filter(|n| !over.contains(*n) && !x.cards.iter().any(|c| c.name == **n)).collect();
            if !lost.is_empty() || !gone.is_empty() {
                return Err(format!("device {i} lost tags {lost:?}, names {gone:?}"));
            }
        }
        let all: Vec<Files> = self.d.iter().map(files).collect();
        let main = |key: &str| key.split(" (conflicted").next().map(|stem| format!("{}.card", stem.trim_end_matches(".card")));
        let stray = all[0].iter().find(|(key, bytes)| main(key).and_then(|key| all[0].get(&key)) != Some(*bytes));
        if all.iter().any(|files| *files != all[0]) || stray.is_some() {
            return Err(format!("no rest: {:?}, {stray:?}", all.iter().map(|f| f.keys().cloned().collect::<Vec<_>>()).collect::<Vec<_>>()));
        }
        Ok(())
    }
}

fn at_random(n: usize, shared: bool, restart: bool) {
    all_end_well(|seed| {
        let steps = 5 + seed * 11 % 50;
        let mut w = Many::new(seed * 104_729, n, shared);
        w.run(steps, restart).map_err(|why| (steps as u32, why, w.log.join("\n")))
    });
}

#[test]
fn two_devices_and_a_server() {
    at_random(2, false, false);
}

#[test]
fn three_devices_and_a_server() {
    at_random(3, false, false);
}

#[test]
fn three_devices_on_one_folder() {
    at_random(3, true, false);
}

#[test]
fn devices_that_start_again() {
    at_random(3, false, true);
    at_random(3, true, true);
}
