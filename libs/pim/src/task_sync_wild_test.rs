//! Tasks at random, with what `task_sync_many_test` does not have: saves that take time (the user goes on
//! meanwhile), writes that fail, a tool that works between two steps of a save, in any order and only half the way, two
//! windows on one folder, four and five devices, a task that is deleted and brought back, power cuts, tags that are
//! added and taken away again, notes that are written over.

use std::collections::BTreeMap;

use azul_storage::{testing::TempDir, Drive, LocalDrive};

use super::{
    sim::{all_end_well, Rng},
    task_sync_guard_test::end,
    task_sync_past_test::set,
    task_sync_test::{noon, Device},
    *,
};
use crate::{
    shared_files::{rough::{Rough, Step}, save, Checked, Saved},
    task::Task,
    task_merge::merge_file,
};

type Folder = BTreeMap<String, Vec<u8>>;

#[derive(Clone, Copy, Default)]
struct Rules {
    devices: usize,
    /// So many of them share a folder, two and two.
    pairs: bool,
    slow: bool,
    fails: u64,
    /// The tool works between two calls of a save.
    between: bool,
    /// The tool takes the files in any order and stops half the way now and then.
    half: bool,
    starts: bool,
    cuts: bool,
    undo: bool,
    deletes: bool,
    /// As the apps do it: every edit and every look is saved at once.
    prompt: bool,
    /// The task was written in so many runs before that its line is cut.
    aged: bool,
    /// A look takes time: the folder is read, and the user and the tool go on before the window has the answer.
    looks: bool,
}

enum Flight {
    Taken(Vec<Checked>),
    Ran(Saved),
    Looked(TaskScan),
}

struct Dev {
    d: Device,
    /// The tags it has shown.
    had: BTreeSet<String>,
    folder: usize,
    flight: Option<Flight>,
    deleted: Option<Task>,
    /// Taken back: until it is saved again the task is in this window alone.
    back: Option<Task>,
}

struct Wild {
    rules: Rules,
    /// Before the first step and after the last one: a look is one step then.
    resting: bool,
    dirs: Vec<TempDir>,
    v: Vec<Dev>,
    last: Vec<Folder>,
    hub: Folder,
    rng: Rng,
    copies: u32,
    log: Vec<String>,
    added: Vec<String>,
    removed: Vec<String>,
    told: Vec<String>,
    /// What may be lost: shown when a person deleted the task, or never on a disk when the power went.
    may_go: BTreeSet<String>,
    ever: BTreeSet<String>,
    /// Each note with the one it was written over.
    notes: BTreeMap<String, String>,
    wrong: Option<String>,
}

fn all_of(drive: &LocalDrive) -> Folder {
    azul_storage::ops::list_all(drive, "tasks/")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|o| Some((o.key.clone(), drive.get(&o.key).ok()?)))
        .collect()
}

impl Wild {
    fn new(seed: u64, rules: Rules) -> Wild {
        let n = rules.devices;
        let folder = |i: usize| if rules.pairs { i / 2 } else { i };
        let m = folder(n - 1) + 1;
        let dirs: Vec<TempDir> = (0..m).map(|_| TempDir::create()).collect();
        let mut x = Device::in_window(&dirs[0], noon(), seed << 20);
        for l in ["home", "work", "third"] {
            x.list(l);
        }
        x.add("a", "home");
        x.edit("a", |t| {
            for n in 0..6 {
                t.add_tag(&format!("old{n}"));
            }
            t.notes = "note-start".into();
        });
        x.save();
        for n in 1..if rules.aged { 18_u64 } else { 1 } {
            let clock = x.clock;
            x = Device::in_window(&dirs[0], clock, seed << 20 | n << 4);
            for part in 0..2 {
                x.edit("a", |t| t.flagged = part == 0);
                x.save();
            }
        }
        let mut w = Wild {
            rules,
            resting: true,
            v: vec![Dev { d: x, had: BTreeSet::new(), folder: 0, flight: None, deleted: None, back: None }],
            last: vec![Folder::new(); m],
            hub: Folder::new(),
            rng: Rng(seed),
            copies: 0,
            log: Vec::new(),
            added: Vec::new(),
            removed: Vec::new(),
            told: Vec::new(),
            may_go: BTreeSet::new(),
            ever: BTreeSet::new(),
            notes: BTreeMap::new(),
            wrong: None,
            dirs,
        };
        for i in 1..n {
            let d = Device::in_window(&w.dirs[folder(i)], noon(), seed << 20 | (i as u64) << 10);
            w.v.push(Dev { d, had: BTreeSet::new(), folder: folder(i), flight: None, deleted: None, back: None });
        }
        for _ in 0..3 {
            for f in 0..m {
                w.sync(f, false);
            }
            for i in 0..n {
                w.v[i].d.settle();
            }
        }
        w
    }

    fn drive(&self, f: usize) -> LocalDrive {
        LocalDrive::new(&self.dirs[f].0)
    }

    fn task(&self, i: usize) -> Option<&Task> {
        self.v[i].d.tasks.iter().find(|t| t.id == "a")
    }

    fn note(&mut self, i: usize, what: &str) {
        let shown = self.task(i).map(|t| format!("{} [{}] {}", t.list, t.tags.join(" "), t.notes));
        let of = |(key, bytes): (String, Vec<u8>)| {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let line = text.lines().find(|l| l.contains("\"made\"")).unwrap_or("-").trim().to_string();
            let tags: Vec<&str> = text.split('"').filter(|w| w.starts_with("old") || w.starts_with("new")).collect();
            let note = text.lines().find(|l| l.contains("\"notes\"")).unwrap_or("").trim().to_string();
            format!("\n    {key}: [{}] {note} {line}", tags.join(" "))
        };
        let files: String =
            all_of(&self.v[i].d.drive).into_iter().filter(|(k, _)| !k.ends_with("list.json")).map(of).collect();
        self.log.push(format!("device {i} {what}: shows {shown:?}{files}"));
        // What was on a disk once.
        for bytes in all_of(&self.v[i].d.drive).values() {
            let text = String::from_utf8_lossy(bytes).into_owned();
            self.ever.extend(text.split('"').filter(|w| w.starts_with("new") || w.starts_with("note-")).map(str::to_string));
        }
    }

    fn tags(&self, i: usize) -> Vec<String> {
        self.task(i).map(|t| t.tags.clone()).unwrap_or_default()
    }

    /// Takes something in: a tag that was taken away, and that the device showed once and does not show any more, does
    /// not come back without a word.
    fn take_in(&mut self, i: usize, f: impl FnOnce(&mut Dev) -> News) {
        let was_there = self.task(i).is_some();
        let before = self.tags(i);
        self.v[i].had.extend(before.iter().cloned());
        let news = f(&mut self.v[i]);
        let now = self.tags(i);
        if !news.conflicts.is_empty() {
            // What it shows now, and what it wrote: one save may merge two files, and show less than the first said.
            let written: String =
                all_of(&self.v[i].d.drive).values().map(|bytes| String::from_utf8_lossy(bytes).into_owned()).collect();
            let is_there = |t: &&String| now.contains(t) || written.contains(&format!("\"{t}\""));
            self.told.extend(self.removed.iter().filter(is_there).cloned());
        }
        let undone = |t: &&String| self.removed.contains(t) && !before.contains(t) && !self.told.contains(t);
        let back: Vec<&String> = now.iter().filter(undone).filter(|t| self.v[i].had.contains(*t)).collect();
        if was_there && !back.is_empty() && self.wrong.is_none() && !self.is_quiet() {
            self.wrong = Some(format!("device {i}: {back:?} came back without a word"));
        }
    }

    /// A person deletes the task or takes that back, or the power goes: what comes back then is not looked at.
    fn is_quiet(&self) -> bool {
        self.rules.undo || self.rules.deletes || self.rules.cuts
    }

    fn look(&mut self, i: usize) {
        if self.rules.looks && !self.resting {
            let d = &self.v[i].d;
            if self.v[i].flight.is_none() {
                self.v[i].flight = read(&d.drive, &d.files.stamps(), d.clock).ok().map(Flight::Looked);
            }
            return;
        }
        if self.v[i].flight.is_none() {
            self.take_in(i, |v| v.d.look());
            if self.rules.prompt && !self.rules.slow {
                self.save(i, false);
            }
        }
    }

    /// The next part of a save: the batch is taken, it runs, its answer is taken in.
    fn save_part(&mut self, i: usize, rough: bool) {
        match self.v[i].flight.take() {
            None => {
                let retry = !rough || self.rng.roll(2) == 0;
                let v = &mut self.v[i];
                if retry {
                    v.d.queue.retry();
                }
                let Some(batch) = v.d.queue.take() else {
                    return;
                };
                v.flight = Some(Flight::Taken(v.d.files.checked(batch, &v.d.queue)));
            }
            Some(Flight::Taken(batch)) => {
                let f = self.v[i].folder;
                let seed = self.rng.roll(1 << 30);
                let drive = Rough::new(self.drive(f), seed);
                if rough {
                    let mut state = drive.state.lock().unwrap();
                    state.fails = self.rules.fails;
                    if self.rules.between {
                        state.steps = self.downloads(f);
                    }
                }
                let saved = save(&drive, batch, merge_file);
                for (key, _, new) in drive.state.into_inner().unwrap().done {
                    match new {
                        Some(new) => self.last[f].insert(key, new),
                        None => self.last[f].remove(&key),
                    };
                }
                self.v[i].flight = Some(Flight::Ran(saved));
            }
            Some(Flight::Ran(saved)) => self.take_in(i, |v| end(&mut v.d, &saved)),
            Some(Flight::Looked(scan)) => {
                self.take_in(i, |v| v.d.take(|files, book, now| files.take_scan(book, scan, now)));
                if !self.rules.slow {
                    // The app starts the next batch in the same moment.
                    self.save(i, rough);
                }
            }
        }
    }

    fn save(&mut self, i: usize, rough: bool) {
        for _ in 0..3 {
            self.save_part(i, rough);
            if self.v[i].flight.is_none() {
                return;
            }
        }
    }

    /// What the server has newer, for files nobody changed here.
    fn downloads(&self, f: usize) -> Vec<Step> {
        let mine = all_of(&self.drive(f));
        let mut keys: BTreeSet<&String> = self.hub.keys().collect();
        keys.extend(self.last[f].keys());
        keys.into_iter()
            .filter(|k| mine.get(*k) == self.last[f].get(*k) && self.hub.get(*k) != self.last[f].get(*k))
            .map(|k| (k.clone(), self.last[f].get(k).cloned(), self.hub.get(k).cloned()))
            .collect()
    }

    fn sync(&mut self, f: usize, rough: bool) {
        let drive = self.drive(f);
        let some = self.v.iter().position(|v| v.folder == f).unwrap();
        let mut keys: BTreeSet<String> = all_of(&drive).into_keys().collect();
        keys.extend(self.hub.keys().cloned());
        keys.extend(self.last[f].keys().cloned());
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
            let was = self.last[f].get(&key).cloned();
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
                let late = rough && self.rules.half && self.rng.roll(3) == 0;
                if !late {
                    set(&self.v[some].d, &copy, lose.as_ref());
                    self.last[f].insert(copy.clone(), lose.clone().unwrap());
                }
                self.hub.insert(copy, lose.unwrap());
                if self.rng.roll(2) == 0 {
                    self.look(some);
                }
                if drive.get(&key).ok() != mine {
                    continue;
                }
                win
            };
            set(&self.v[some].d, &key, one.as_ref());
            match one {
                Some(one) => {
                    self.hub.insert(key.clone(), one.clone());
                    self.last[f].insert(key, one);
                }
                None => {
                    self.hub.remove(&key);
                    self.last[f].remove(&key);
                }
            }
            if rough && self.rules.half && self.rng.roll(6) == 0 {
                self.look(some);
            }
        }
    }

    fn all(&self) -> Vec<Folder> {
        (0..self.dirs.len()).map(|f| all_of(&self.drive(f))).collect()
    }

    fn rest(&mut self, rounds: usize) {
        self.resting = true;
        for i in 0..self.v.len() {
            while self.v[i].flight.is_some() {
                self.save_part(i, false);
            }
        }
        let mut before = Vec::new();
        for _ in 0..rounds {
            for i in 0..self.v.len() {
                for _ in 0..3 {
                    self.look(i);
                    self.save(i, false);
                }
                self.sync(self.v[i].folder, false);
                self.note(i, "rest");
            }
            let now = self.all();
            if now == before && now.iter().all(|files| *files == now[0]) {
                return;
            }
            before = now;
        }
    }

    /// What goes with a task that a person deletes: all it shows, and the notes these were written over.
    fn goes(&mut self, t: &Task) {
        self.may_go.extend(t.tags.iter().cloned());
        for notes in t.kept.iter().map(|k| k.value.clone()).chain([t.notes.clone()]) {
            let mut at = Some(notes);
            while let Some(n) = at {
                at = self.notes.get(&n).cloned();
                self.may_go.insert(n);
            }
        }
    }

    fn step(&mut self, step: u32) {
        let i = self.rng.roll(self.v.len() as u64) as usize;
        let what = self.rng.roll(13);
        let any = self.rng.roll(1 << 20) as usize;
        let there = self.task(i).is_some();
        let word = match what {
            0 | 1 if there => {
                let tag = format!("new{step:03}");
                self.v[i].d.edit("a", |t| {
                    t.add_tag(&tag);
                });
                self.added.push(tag);
                "adds"
            }
            2 if there && !self.tags(i).is_empty() => {
                let tags = self.tags(i);
                let tag = tags[any % tags.len()].clone();
                self.v[i].d.edit("a", |t| t.tags.retain(|x| *x != tag));
                self.removed.push(tag);
                "removes"
            }
            3 | 4 if there => {
                self.v[i].d.move_to("a", ["home", "work", "third"][any % 3]);
                "moves"
            }
            5 if there => {
                let note = format!("note-{step:03}");
                let was = self.task(i).unwrap().notes.clone();
                self.v[i].d.edit("a", |t| t.notes.clone_from(&note));
                self.notes.insert(note, was);
                "writes"
            }
            6 if self.rules.starts && self.v[i].d.queue.is_idle() && self.v[i].d.queue.failures().is_empty() && self.v[i].flight.is_none() => {
                self.take_in(i, |v| v.d.take_all());
                self.v[i].deleted = None;
                "starts"
            }
            6 if self.rules.cuts => {
                // What never came to a disk is lost with the window.
                if let Some(Flight::Taken(batch)) = self.v[i].flight.take() {
                    let n = self.rng.roll(batch.len() as u64 + 1) as usize;
                    let _some = save(&self.drive(self.v[i].folder), batch.into_iter().take(n).collect(), merge_file);
                }
                self.note(i, "power cut");
                let gone: Vec<String> = self.added.iter().filter(|t| !self.ever.contains(*t)).cloned().collect();
                self.may_go.extend(gone);
                let notes: Vec<String> = self.notes.keys().filter(|n| !self.ever.contains(*n)).cloned().collect();
                for n in notes {
                    self.may_go.insert(n);
                }
                self.v[i].d.take_all();
                // A delete that the person can take back no more.
                for t in [self.v[i].deleted.take(), self.v[i].back.take()].into_iter().flatten() {
                    self.goes(&t);
                }
                "starts after a power cut"
            }
            7 if self.rules.undo => match self.v[i].deleted.take() {
                Some(t) if !there => {
                    self.v[i].back = Some(t.clone());
                    self.v[i].d.tasks.push(t);
                    self.v[i].d.edit("a", |_| {});
                    "undoes its delete"
                }
                Some(t) => {
                    // The app takes its "Undo" back then, and says so.
                    self.goes(&t);
                    "undo: it is back already"
                }
                None if there => {
                    self.v[i].deleted = self.task(i).cloned();
                    self.v[i].d.delete("a");
                    "deletes"
                }
                None => "-",
            },
            7 if self.rules.deletes && there && step > 6 => {
                let t = self.task(i).unwrap().clone();
                self.goes(&t);
                self.v[i].d.delete("a");
                "deletes for good"
            }
            8 | 9 => {
                self.sync(self.v[i].folder, true);
                "syncs"
            }
            10 => {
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
        if self.rules.prompt && what != 8 && what != 9 && !self.rules.slow {
            self.save(i, true);
        }
        self.note(i, &format!("{step} {word}"));
    }

    fn run(&mut self, steps: u32) -> Result<(), String> {
        self.resting = false;
        for step in 0..steps {
            self.step(step);
        }
        // An undo that is still open is done.
        for i in 0..self.v.len() {
            if let Some(t) = self.v[i].deleted.take() {
                if self.task(i).is_none() {
                    self.v[i].d.tasks.push(t);
                    self.v[i].d.edit("a", |_| {});
                    self.note(i, "undoes its delete at the end");
                } else {
                    self.goes(&t);
                }
            }
        }
        self.rest(60);
        let must: Vec<&String> =
            self.added.iter().filter(|t| !self.removed.contains(t) && !self.may_go.contains(*t)).collect();
        for i in 0..self.v.len() {
            let Some(t) = self.task(i) else {
                let for_good = self.rules.deletes || self.rules.undo && self.rules.cuts;
                if for_good && must.is_empty() {
                    continue;
                }
                return Err(format!("LOST: device {i} has no task; must have {must:?}"));
            };
            let lost: Vec<&&String> = must.iter().filter(|a| !t.tags.contains(a)).collect();
            if !lost.is_empty() {
                return Err(format!("LOST: device {i} lost {lost:?}"));
            }
            // Notes that nobody wrote over are there, or kept; the ones that were written over do not show again.
            let mut over: BTreeSet<&String> = BTreeSet::new();
            // What another device's power cut may take was saved after all, when it is there.
            for n in self.notes.keys().filter(|n| !self.may_go.contains(*n) || self.ever.contains(*n)) {
                let mut at = n;
                while let Some(was) = self.notes.get(at) {
                    over.insert(was);
                    at = was;
                }
            }
            let has = |n: &String| t.notes == *n || t.kept.iter().any(|k| k.value == *n);
            let gone: Vec<&String> =
                self.notes.keys().filter(|n| !over.contains(n) && !self.may_go.contains(*n) && !has(n)).collect();
            if !gone.is_empty() {
                return Err(format!("LOST: device {i} lost the notes {gone:?}, shows {}", t.notes));
            }
        }
        if let Some(wrong) = self.wrong.take() {
            return Err(format!("UNDONE: {wrong}"));
        }
        let back: Vec<String> =
            self.tags(0).into_iter().filter(|t| self.removed.contains(t) && !self.told.contains(t)).collect();
        if !back.is_empty() && !self.is_quiet() {
            return Err(format!("UNDONE: {back:?} at the end, without a word"));
        }
        let end = self.all();
        self.rest(4);
        if self.all() != end {
            return Err("still writing".into());
        }
        let odd = end[0].iter().any(|(k, b)| k.contains("copy") && !end[0].iter().any(|(m, x)| !m.contains("copy") && x == b));
        let own = end[0].keys().filter(|k| k.ends_with("/a.json")).count();
        if end.iter().any(|f| *f != end[0]) || odd || own != 1 && self.task(0).is_some() {
            return Err(format!("no rest: {:?}", end.iter().map(|f| f.keys().cloned().collect::<Vec<_>>()).collect::<Vec<_>>()));
        }
        Ok(())
    }
}

fn wild(rules: Rules) {
    all_end_well(|seed| {
        let steps = 5 + (seed * 11 % 50) as u32;
        let mut w = Wild::new(seed * 15_485_867, rules);
        w.run(steps).map_err(|why| (steps, why, w.log.join("\n")))
    });
}

#[test]
fn three_devices_that_take_back_what_they_added() {
    wild(Rules { devices: 3, ..Rules::default() });
}
#[test]
fn three_devices_with_slow_saves() {
    wild(Rules { devices: 3, slow: true, ..Rules::default() });
}
#[test]
fn three_devices_and_a_tool_that_stops_half_way() {
    wild(Rules { devices: 3, half: true, between: true, ..Rules::default() });
}
#[test]
fn four_devices_with_slow_saves_and_a_tool_that_stops_half_way() {
    wild(Rules { devices: 4, slow: true, half: true, between: true, ..Rules::default() });
}
#[test]
fn three_devices_where_writes_fail() {
    wild(Rules { devices: 3, fails: 4, ..Rules::default() });
}
#[test]
fn four_windows_on_two_folders() {
    wild(Rules { devices: 4, pairs: true, slow: true, between: true, ..Rules::default() });
}
#[test]
fn three_devices_that_undo_a_delete() {
    wild(Rules { devices: 3, undo: true, ..Rules::default() });
}
#[test]
fn three_devices_that_delete() {
    wild(Rules { devices: 3, deletes: true, ..Rules::default() });
}
#[test]
fn three_devices_with_power_cuts() {
    wild(Rules { devices: 3, cuts: true, ..Rules::default() });
}
#[test]
fn three_devices_with_slow_saves_failing_writes_and_power_cuts() {
    wild(Rules { devices: 3, slow: true, fails: 4, cuts: true, ..Rules::default() });
}
#[test]
fn four_devices_with_all_of_it() {
    wild(Rules { devices: 4, slow: true, fails: 5, between: true, half: true, cuts: true, undo: true, ..Rules::default() });
}
#[test]
fn five_devices_that_start_again() {
    wild(Rules { devices: 5, starts: true, half: true, ..Rules::default() });
}

#[test]
fn three_devices_that_save_at_once() {
    wild(Rules { devices: 3, prompt: true, ..Rules::default() });
}
#[test]
fn four_devices_that_save_at_once_while_the_tool_works() {
    wild(Rules { devices: 4, prompt: true, half: true, between: true, ..Rules::default() });
}
#[test]
fn two_devices_that_save_at_once_while_the_tool_works() {
    wild(Rules { devices: 2, prompt: true, half: true, between: true, ..Rules::default() });
}
#[test]
fn three_devices_that_save_at_once_and_delete() {
    wild(Rules { devices: 3, prompt: true, deletes: true, ..Rules::default() });
}
#[test]
fn three_devices_that_save_at_once_undo_and_fail() {
    wild(Rules { devices: 3, prompt: true, undo: true, fails: 5, ..Rules::default() });
}
#[test]
fn three_devices_that_save_at_once_with_power_cuts() {
    wild(Rules { devices: 3, prompt: true, cuts: true, ..Rules::default() });
}

/// With a line that is full.
fn aged(devices: usize) -> Rules {
    Rules { devices, aged: true, ..Rules::default() }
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
fn a_long_past_four_devices_undo() {
    wild(Rules { undo: true, ..aged(4) });
}
#[test]
fn a_long_past_save_at_once_undo_and_fail() {
    wild(Rules { undo: true, prompt: true, fails: 5, ..aged(3) });
}
#[test]
fn a_long_past_five_devices_that_start_again() {
    wild(Rules { starts: true, half: true, ..aged(5) });
}
#[test]
fn a_long_past_two_devices_that_save_at_once() {
    wild(Rules { prompt: true, half: true, between: true, ..aged(2) });
}

/// Looks that take time.
fn looking(devices: usize) -> Rules {
    Rules { devices, looks: true, prompt: true, ..Rules::default() }
}
#[test]
fn long_looks_three_devices() {
    wild(Rules { prompt: false, ..looking(3) });
    wild(looking(3));
}
#[test]
fn long_looks_four_devices_slow_and_half_way() {
    wild(Rules { prompt: false, slow: true, half: true, between: true, ..looking(4) });
}
#[test]
fn long_looks_two_devices_while_the_tool_works() {
    wild(Rules { half: true, between: true, ..looking(2) });
}
#[test]
fn long_looks_four_windows_on_two_folders() {
    wild(Rules { pairs: true, between: true, ..looking(4) });
}
#[test]
fn long_looks_undo_and_fail() {
    wild(Rules { undo: true, fails: 5, ..looking(3) });
}
#[test]
fn long_looks_and_deletes() {
    wild(Rules { deletes: true, half: true, ..looking(3) });
}
#[test]
fn long_looks_with_a_long_past() {
    wild(Rules { half: true, aged: true, ..looking(3) });
}
