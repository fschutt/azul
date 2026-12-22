//! Two and three devices, each with a folder of its own and a sync tool that works through a server: one
//! device after the other is synced, with looks, saves, moves and starts between. Or all on one folder.

use std::collections::BTreeMap;

use azul_storage::testing::TempDir;

use super::{
    sim::{all_end_well, runs, Rng},
    task_sync_past_test::{files, set},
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
    /// The tags a device took away.
    removed: Vec<String>,
    /// The ones that came back on a device whose window says so: the others see them come from there.
    told: Vec<String>,
    /// What went wrong on the way.
    wrong: Option<String>,
}

impl Many {
    fn new(seed: u64, n: usize, shared: bool) -> Many {
        let dirs: Vec<TempDir> = (0..n).map(|_| TempDir::create()).collect();
        let mut x = Device::in_window(&dirs[0], noon(), seed << 20);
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
            removed: Vec::new(),
            told: Vec::new(),
            wrong: None,
            dirs,
        };
        for i in 1..n {
            let dir = if shared { &w.dirs[0] } else { &w.dirs[i] };
            w.d.push(Device::in_window(dir, noon(), seed << 20 | (i as u64) << 10));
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
        // `9 old new3 new7`: how many of the first tags, and which of the later ones.
        let tags = |text: &str| {
            let words = text.split(|c: char| !c.is_ascii_alphanumeric());
            let new: Vec<&str> = words.filter(|w| w.starts_with("new")).collect();
            format!("{} old {}", text.matches("old").count(), new.join(" "))
        };
        let shown = d.tasks.iter().find(|t| t.id == "a").map(|t| format!("{} {}", t.list, tags(&t.tags.join(" "))));
        let of = |(key, bytes): (String, Vec<u8>)| {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let line = text.lines().find(|l| l.contains("\"made\"")).unwrap_or("-").trim().to_string();
            format!("\n    {key}: {}, {line}", tags(&text))
        };
        let files: String = files(d).into_iter().filter(|(k, _)| !k.ends_with("list.json")).map(of).collect();
        let now = format!("shows {shown:?}{files}");
        let who = format!("device {i} ");
        if !self.log.iter().rev().find(|l| l.starts_with(&who)).is_some_and(|l| l.ends_with(&now)) {
            self.log.push(format!("{who}{what}: {now}"));
        }
    }

    /// The tags device `i` shows.
    fn tags(&self, i: usize) -> Vec<String> {
        self.d[i].tasks.iter().find(|t| t.id == "a").map(|t| t.tags.clone()).unwrap_or_default()
    }

    /// Device `i` looks, saves or starts again. A tag that is taken away and that the device did not show any more
    /// does not come back without a word: after a start nobody may have the version two others were made from,
    /// and the window says then that there were two.
    fn act(&mut self, i: usize, f: impl FnOnce(&mut Device) -> News) {
        let before = self.tags(i);
        let news = f(&mut self.d[i]);
        let back: Vec<String> =
            self.tags(i).into_iter().filter(|t| self.removed.contains(t) && !before.contains(t)).collect();
        if !news.conflicts.is_empty() {
            self.log.push(format!("device {i} says that there were two versions"));
            // What it shows now, and what it wrote: one save may merge two files, and show less than the first said.
            let written: String =
                files(&self.d[i]).values().map(|bytes| String::from_utf8_lossy(bytes).into_owned()).collect();
            let shown = self.tags(i);
            let is_there = |t: &&String| shown.contains(t) || written.contains(&format!("\"{t}\""));
            self.told.extend(self.removed.iter().filter(is_there).cloned());
        }
        if back.iter().any(|t| !self.told.contains(t)) && self.wrong.is_none() {
            self.wrong = Some(format!("device {i}: {back:?} came back without a word"));
        }
    }

    /// After a few looks and saves device `i` has one file of the task, and no copy that holds anything else.
    fn check_files(&mut self, i: usize) {
        let all = files(&self.d[i]);
        let (copies, own): (Vec<_>, Vec<_>) =
            all.iter().filter(|(k, _)| !k.ends_with("list.json")).partition(|(k, _)| k.contains("copy"));
        let is_one = own.len() == 1 && copies.iter().all(|(_, bytes)| *bytes == own[0].1);
        if !is_one && self.wrong.is_none() {
            self.wrong = Some(format!("device {i} is left with {:?}", all.keys()));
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
                    self.act(i, Device::look);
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

    /// Everybody looks, saves and syncs until all have the same and nothing moves any more, at most `rounds` times.
    fn rest(&mut self, rounds: usize) {
        let mut before = Vec::new();
        for _ in 0..rounds {
            for i in 0..self.d.len() {
                for _ in 0..3 {
                    self.act(i, Device::look);
                    self.note(i, "rest look");
                    self.act(i, Device::save);
                    self.note(i, "rest save");
                }
                self.check_files(i);
                self.sync(i);
                self.note(i, "rest sync");
            }
            let now = self.all();
            if now == before && now.iter().all(|files| *files == now[0]) {
                return;
            }
            before = now;
        }
    }

    fn all(&self) -> Vec<BTreeMap<String, Vec<u8>>> {
        self.d.iter().map(files).collect()
    }

    fn run(&mut self, steps: u32, restart: bool) -> Result<(), String> {
        let mut added = Vec::new();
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
                2 if self.removed.len() < 12 => {
                    let tag = format!("old{}", self.removed.len());
                    d.edit("a", |t| t.tags.retain(|x| *x != tag));
                    self.removed.push(tag);
                }
                3 => d.move_to("a", ["home", "work", "third"][place]),
                4 if restart && d.queue.is_idle() => self.act(i, Device::take_all),
                5 => self.act(i, Device::look),
                _ => self.act(i, Device::save),
            }
            let word = match what { 0 | 1 => "adds", 2 => "removes", 3 => "moves", 4 => "restart?", 5 => "look", _ => "save" };
            self.note(i, word);
        }
        self.rest(60);
        for (i, d) in self.d.iter().enumerate() {
            let Some(t) = d.tasks.iter().find(|t| t.id == "a") else {
                return Err(format!("at rest: device {i} has no task; files {:?}", files(d).keys()));
            };
            let lost: Vec<&String> = added.iter().filter(|a| !t.tags.contains(a)).collect();
            let back: Vec<&String> = self.removed.iter().filter(|r| !restart && t.tags.contains(r)).collect();
            if !lost.is_empty() || !back.is_empty() {
                return Err(format!("device {i} lost {lost:?}, back again {back:?}, {} copies", self.copies));
            }
        }
        if let Some(wrong) = self.wrong.take() {
            return Err(wrong);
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

/// Runs of 5 to 54 steps.
fn at_random(n: usize, shared: bool, restart: bool) {
    all_end_well(|seed| one_run(seed, n, shared, restart));
}

fn one_run(seed: u64, n: usize, shared: bool, restart: bool) -> Result<(), (u32, String, String)> {
    let steps = 5 + (seed * 11 % 50) as u32;
    let mut w = Many::new(seed * 15_485_863, n, shared);
    w.run(steps, restart).map_err(|why| (steps, why, w.log.join("\n")))
}

/// The runs that went wrong once, on master 4f6669e197 or on the way to its repair: how many devices, one folder, starts.
/// 281 is left out: its run had other random numbers (the case is written out in `task_sync_past_test`).
const ONCE_WRONG: [(usize, bool, bool, &[u64]); 5] = [
    (2, false, false, &[1, 2, 3]),
    (3, false, false, &[12, 47, 281, 306, 419, 732, 933, 1201, 10102]),
    (3, true, false, &[849]),
    (3, true, true, &[30530]),
    (3, false, true, &[4, 28, 44, 45, 303, 549, 819, 834, 898, 1130, 1149, 11490]),
];

#[test]
fn the_runs_that_went_wrong_once() {
    for (n, shared, restart, seeds) in ONCE_WRONG {
        for seed in seeds {
            let end = one_run(*seed, n, shared, restart);
            assert!(end.is_ok(), "{n} devices, one folder {shared}, starts {restart}, seed {seed}: {end:?}");
        }
    }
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
        w.rest(60);
        if w.d.iter().any(|d| d.tasks.iter().any(|t| t.id == "a")) {
            bad.push(format!("{n} devices, seed {seed}, {copies} copies were there"));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
