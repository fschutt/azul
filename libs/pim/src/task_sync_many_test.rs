//! Two and three devices, each with a folder of its own and a sync tool that works through a server: one
//! device after the other is synced, with looks, saves, moves and starts between. Or all on one folder.

use std::collections::BTreeMap;

use azul_storage::testing::TempDir;

use super::{
    task_sync_past_test::{files, runs, set, Rng},
    task_sync_test::{noon, Device},
    *,
};

struct Many {
    dirs: Vec<TempDir>,
    d: Vec<Device>,
    last: Vec<BTreeMap<String, Vec<u8>>>,
    /// The files on the tool's server; `None`: all on one folder.
    hub: Option<BTreeMap<String, Vec<u8>>>,
    rng: Rng,
    copies: u32,
    log: Vec<String>,
}

impl Many {
    fn new(seed: u64, n: usize, shared: bool) -> Many {
        let dirs: Vec<TempDir> = (0..n).map(|_| TempDir::create()).collect();
        let mut x = Device::on(&dirs[0], noon());
        for l in ["home", "work", "third"] {
            x.list(l);
        }
        x.add("a", "home");
        x.edit("a", |t| {
            for n in 0..12 {
                t.add_tag(&format!("old{n}"));
            }
        });
        x.save();
        let mut w = Many {
            last: vec![BTreeMap::new(); n],
            hub: (!shared).then(BTreeMap::new),
            d: vec![x],
            rng: Rng(seed),
            copies: 0,
            log: Vec::new(),
            dirs,
        };
        for i in 1..n {
            let dir = if shared { &w.dirs[0] } else { &w.dirs[i] };
            w.d.push(Device::on(dir, noon()));
        }
        for _ in 0..2 {
            for i in 0..n {
                w.sync(i);
                w.d[i].settle();
            }
        }
        w
    }

    fn note(&mut self, i: usize, what: &str) {
        let d = &self.d[i];
        let old = |tags: &str| tags.matches("old").count();
        let shown = d.tasks.iter().find(|t| t.id == "a").map(|t| format!("{} {} old", t.list, old(&t.tags.join(" "))));
        let of = |(key, bytes): (String, Vec<u8>)| {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let line = text.lines().find(|l| l.contains("\"made\"")).unwrap_or("-").trim().to_string();
            format!("\n    {key}: {} old, {line}", text.matches("\"old").count())
        };
        let files: String = files(d).into_iter().filter(|(k, _)| !k.ends_with("list.json")).map(of).collect();
        let now = format!("shows {shown:?}{files}");
        let who = format!("device {i} ");
        if !self.log.iter().rev().find(|l| l.starts_with(&who)).is_some_and(|l| l.ends_with(&now)) {
            self.log.push(format!("{who}{what}: {now}"));
        }
    }

    /// Device `i` and the server. What both changed: the server's version keeps the name, or the device's.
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
                let copy = key.replace(".json", &format!(" (conflicted copy {}).json", self.copies));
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
        for _ in 0..rounds {
            for i in 0..self.d.len() {
                for _ in 0..3 {
                    self.d[i].look();
                    self.note(i, "rest look");
                    self.d[i].save();
                    self.note(i, "rest save");
                }
                self.sync(i);
                self.note(i, "rest sync");
            }
        }
    }

    fn all(&self) -> Vec<BTreeMap<String, Vec<u8>>> {
        self.d.iter().map(files).collect()
    }

    fn run(&mut self, steps: u32, restart: bool) -> Result<(), String> {
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        let n = self.d.len();
        for step in 0..steps {
            let i = self.rng.roll(n as u64) as usize;
            let what = self.rng.roll(8);
            let place = self.rng.roll(3) as usize;
            if what == 7 {
                self.sync(i);
                self.note(i, "sync");
                continue;
            }
            let dir = if self.hub.is_none() { &self.dirs[0] } else { &self.dirs[i] };
            let d = &mut self.d[i];
            if !d.tasks.iter().any(|t| t.id == "a") {
                return Err(format!("step {step}: device {i} has no task"));
            }
            match what {
                0 | 1 => {
                    let tag = format!("new{step}");
                    d.edit("a", |t| {
                        t.add_tag(&tag);
                    });
                    added.push(tag);
                }
                2 if removed.len() < 12 => {
                    let tag = format!("old{}", removed.len());
                    d.edit("a", |t| t.tags.retain(|x| *x != tag));
                    removed.push(tag);
                }
                3 => d.move_to("a", ["home", "work", "third"][place]),
                4 if restart && d.queue.is_idle() => {
                    let clock = d.clock;
                    *d = Device::on(dir, clock);
                }
                5 => {
                    d.look();
                }
                _ => {
                    d.save();
                }
            }
            let word = match what { 0 | 1 => "adds", 2 => "removes", 3 => "moves", 4 => "restart?", 5 => "look", _ => "save" };
            self.note(i, word);
        }
        self.rest(16);
        for (i, d) in self.d.iter().enumerate() {
            let Some(t) = d.tasks.iter().find(|t| t.id == "a") else {
                return Err(format!("at rest: device {i} has no task; files {:?}", files(d).keys()));
            };
            let lost: Vec<&String> = added.iter().filter(|a| !t.tags.contains(a)).collect();
            let back: Vec<&String> = removed.iter().filter(|r| !restart && t.tags.contains(r)).collect();
            if !lost.is_empty() || !back.is_empty() {
                return Err(format!("device {i} lost {lost:?}, back again {back:?}, {} copies", self.copies));
            }
        }
        let at_rest = self.all();
        if at_rest.iter().any(|f| *f != at_rest[0]) || at_rest[0].iter().any(|(k, b)| k.contains("copy") && !at_rest[0].iter().any(|(m, x)| !m.contains("copy") && x == b)) {
            return Err(format!("no rest: {:?}", at_rest.iter().map(|f| f.keys().cloned().collect::<Vec<_>>()).collect::<Vec<_>>()));
        }
        self.rest(3);
        if self.all() != at_rest {
            return Err("still writing".into());
        }
        Ok(())
    }
}

/// Runs of 5 to 54 steps; the shortest that ends wrong is told with every step of it.
fn at_random(n: usize, shared: bool, restart: bool) {
    let mut bad = 0;
    let mut shortest: Option<(u32, String)> = None;
    let seeds = runs();
    for seed in &seeds {
        let steps = 5 + (seed * 11 % 50) as u32;
        let mut w = Many::new(seed * 15_485_863, n, shared);
        if let Err(why) = w.run(steps, restart) {
            bad += 1;
            if shortest.as_ref().is_none_or(|(n, _)| steps < *n) {
                shortest = Some((steps, format!("seed {seed}, {steps} steps: {why}\n{}", w.log.join("\n"))));
            }
        }
    }
    assert!(shortest.is_none(), "{bad} of {} end wrong; {}", seeds.len(), shortest.map_or(String::new(), |(_, why)| why));
}

#[test]
fn two_devices_and_a_server_at_random() {
    at_random(2, false, false);
}

#[test]
fn three_devices_and_a_server_at_random() {
    at_random(3, false, false);
}

#[test]
fn three_devices_that_start_again_and_a_server_at_random() {
    at_random(3, false, true);
}

#[test]
fn three_devices_on_one_folder_at_random() {
    at_random(3, true, false);
    at_random(3, true, true);
}

/// Everything is at rest, and one device deletes the task.
#[test]
fn a_task_deleted_at_random_stays_deleted() {
    let mut bad = Vec::new();
    for seed in runs() {
        let n = 2 + (seed % 2) as usize;
        let mut w = Many::new(seed * 104_729, n, false);
        if w.run(5 + (seed * 11 % 50) as u32, false).is_err() {
            continue;
        }
        let copies = files(&w.d[0]).keys().filter(|k| k.contains("copy")).count();
        w.d[0].delete("a");
        w.rest(10);
        if w.d.iter().any(|d| d.tasks.iter().any(|t| t.id == "a")) {
            bad.push(format!("{n} devices, seed {seed}, {copies} copies were there"));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
