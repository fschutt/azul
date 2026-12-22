//! What one device took away stays away, whatever the files' past: long gaps, copies, moves, programs that
//! know nothing of the line. At the end two devices and a sync tool do things at random.

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};

use super::{
    task_sync_test::{dump, noon, two, Device},
    *,
};
use crate::{
    lineage,
    shared_files::{save, Base},
    task::Subtask,
    task_merge::merge_file,
    testing::TempDir,
};

const FILE: &str = "tasks/home/a.json";
const COPY: &str = "tasks/home/a (y's conflicted copy 2026-12-21).json";

/// The task `a` with a day, a tag, a step and notes.
fn fill(d: &mut Device) {
    d.edit("a", |t| {
        t.due = NaiveDate::from_ymd_opt(2026, 12, 24);
        t.notes = "old notes".into();
        t.add_tag("urgent");
        t.subtasks.push(Subtask { id: "s1".into(), title: "a step".into(), done: false });
    });
    d.save();
    d.look();
}

fn clear(t: &mut Task) {
    t.due = None;
    t.tags.clear();
    t.subtasks.clear();
}

fn is_cleared(t: &Task) -> bool {
    t.due.is_none() && t.tags.is_empty() && t.subtasks.is_empty()
}

/// x's computer sleeps with AzTasks open. On y the user clears the task and types a page, saved every five
/// seconds. x wakes up, where nobody changed anything.
#[test]
fn a_device_that_slept_through_a_page_of_notes_undoes_nothing() {
    let (_dir, mut x, mut y) = two();
    fill(&mut x);
    y.settle();
    y.edit("a", clear);
    y.save();
    for n in 1..60 {
        y.edit("a", |t| t.notes = format!("typed on y, sentence {n}"));
        y.save();
    }
    let wanted = y.task("a").clone();
    x.settle();
    y.settle();
    assert_eq!((x.task("a"), y.task("a")), (&wanted, &wanted));
}

/// Both offline: x types a page, y clears the task. The sync tool makes a copy.
#[test]
fn a_copy_beside_a_page_of_notes_is_merged_against_the_right_version() {
    let (dir, mut x, _y) = two();
    fill(&mut x);
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    let mut from_y = x.task("a").clone();
    clear(&mut from_y);
    from_y.touch(noon() + Duration::hours(3));
    for n in 0..60 {
        x.edit("a", |t| t.notes = format!("typed on x, sentence {n}"));
        x.save();
    }
    x.drive.put(COPY, &lineage::made_from(task_to_json(&from_y).as_bytes(), &was.line)).unwrap();
    x.settle();
    assert!(is_cleared(x.task("a")));
    assert_eq!(x.task("a").notes, "typed on x, sentence 59");
    assert!(!dump(&dir.0).contains("conflicted"), "the copy is in the file");
}

/// AzTasks starts after the tool made the copy: nobody has the version both were made from. What was typed is
/// there, and the window says that there were two versions.
#[test]
fn a_copy_met_at_the_start_is_told() {
    let (dir, mut x, _y) = two();
    fill(&mut x);
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    let mut from_y = x.task("a").clone();
    clear(&mut from_y);
    from_y.touch(noon() + Duration::hours(3));
    x.edit("a", |t| t.notes = "typed on x".into());
    x.save();
    x.drive.put(COPY, &lineage::made_from(task_to_json(&from_y).as_bytes(), &was.line)).unwrap();
    let mut z = Device::on(&dir, noon());
    let mut news = z.take_all();
    news.conflicts.extend(z.settle().conflicts);
    assert!(dump(&dir.0).contains("typed on x"));
    assert!(news.conflicts.contains(&"a".to_string()));
}

/// The tool gives the file's name to a version of a program that writes no line, the user edits, and only
/// then the copy with the other version arrives.
#[test]
fn a_copy_that_arrives_after_an_edit_is_not_deleted_unmerged() {
    let (dir, mut x, mut z) = two();
    let old = task_to_json(x.task("a"));
    x.edit("a", |t| t.notes = "a page of notes typed on x".into());
    x.save();
    z.settle();
    let from_x = z.drive.get(FILE).unwrap();
    z.drive.put(FILE, old.replace("task a", "renamed by another program").as_bytes()).unwrap();
    z.look();
    z.edit("a", |t| t.flagged = true);
    z.save();
    z.drive.put("tasks/home/a (x's conflicted copy 2026-12-21).json", &from_x).unwrap();
    z.settle();
    assert!(dump(&dir.0).contains("a page of notes typed on x"));
    assert!(z.task("a").flagged);
}

/// Notes typed on y, AzTasks is closed there, AzMail is open and has read the task. The tool brings x's version and
/// puts y's beside it. The task is ticked off in AzMail, then AzTasks starts.
#[test]
fn a_task_ticked_off_beside_a_copy_keeps_what_only_the_copy_holds() {
    let (dir, mut y, _x) = two();
    let was = lineage::version_of(&y.drive.get(FILE).unwrap());
    let mut from_x = y.task("a").clone();
    from_x.flagged = true;
    from_x.touch(noon() + Duration::hours(1));
    y.edit("a", |t| t.notes = "a page of notes typed on y".into());
    y.save();
    let before = y.task("a").clone();
    y.drive.put(COPY, &y.drive.get(FILE).unwrap()).unwrap();
    y.drive.put(FILE, &lineage::made_from(task_to_json(&from_x).as_bytes(), &was.line)).unwrap();
    let mut mail = before.clone();
    mail.complete(mail.next_id(), noon() + Duration::hours(5));
    let write = Write::Put { key: mail.key(), bytes: task_to_json(&mail).into_bytes() };
    let base = Base::Bytes(task_to_json(&before).into_bytes());
    assert!(save(&y.drive, vec![Checked::alone(write, base)], merge_file).failed.is_empty());
    let mut z = Device::on(&dir, noon());
    z.settle();
    assert!(dump(&dir.0).contains("a page of notes typed on y"));
    assert!(z.task("a").flagged && z.task("a").is_done());
}

/// The version that is known has no line (another program wrote it). The tool puts one with a line in its place, the
/// user edits, and then the copy of the first arrives.
#[test]
fn a_late_copy_of_a_version_without_a_line_is_not_deleted_unmerged() {
    let (dir, x, mut z) = two();
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    let mut theirs = x.task("a").clone();
    theirs.notes = "a page of notes typed in another program".into();
    theirs.touch(noon() + Duration::hours(1));
    let mut from_x = x.task("a").clone();
    from_x.add_tag("x");
    from_x.touch(noon() + Duration::hours(2));
    let unlined = task_to_json(&theirs).into_bytes();
    z.drive.put(FILE, &unlined).unwrap();
    z.look();
    z.drive.put(FILE, &lineage::made_from(task_to_json(&from_x).as_bytes(), &was.line)).unwrap();
    z.look();
    z.edit("a", |t| t.flagged = true);
    z.save();
    z.drive.put(COPY, &unlined).unwrap();
    z.settle();
    assert!(dump(&dir.0).contains("a page of notes typed in another program"));
}

/// The task has two files for a moment, and the one that is shown is taken away: the other one is the task.
#[test]
fn a_task_whose_other_file_is_there_stays_in_the_window() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.save();
    let file = x.drive.get(FILE).unwrap();
    // An older version in the other list: the one that is shown wins, and the other file is to go.
    x.edit("a", |t| {
        t.add_tag("later");
    });
    x.save();
    x.drive.put("tasks/work/a.json", &file).unwrap();
    x.look();
    assert_eq!(x.task("a").list, "home");
    // Before that is done, the tool takes the file away that another device moved.
    x.drive.delete(FILE).unwrap();
    x.look();
    let news = x.look();
    assert!(news.gone.is_empty());
    assert_eq!(x.task("a").list, "work");
    x.settle();
    assert_eq!(x.task("a").tags, ["later"]);
    assert!(x.drive.get("tasks/work/a.json").is_ok() && x.drive.get(FILE).is_err());
}

/// A copy of the file a task had before it was moved: it is merged into the file it has now, and goes.
#[test]
fn a_copy_in_the_old_list_is_merged_and_goes() {
    let (dir, mut x, _y) = two();
    x.list("work");
    fill(&mut x);
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    let mut from_y = x.task("a").clone();
    from_y.add_tag("from y");
    from_y.touch(noon() + Duration::hours(1));
    x.edit("a", clear);
    x.move_to("a", "work");
    x.settle();
    x.drive.put(COPY, &lineage::made_from(task_to_json(&from_y).as_bytes(), &was.line)).unwrap();
    x.settle();
    let t = x.task("a").clone();
    assert_eq!((t.list.as_str(), t.tags.clone(), t.due), ("work", vec!["from y".to_string()], None));
    assert!(!dump(&dir.0).contains("conflicted"));
    let mut z = Device::on(&dir, noon());
    z.settle();
    assert_eq!(*z.task("a"), t);
}

/// AzMail read the task at its start and has it without a line. AzTasks clears it, `saves` times something is
/// typed, and perhaps it is moved. Then it is ticked off in AzMail.
fn ticked_off_in_mail(saves: usize, moved: bool) -> Task {
    let (_dir, mut x, _y) = two();
    x.list("work");
    fill(&mut x);
    let before = x.task("a").clone();
    x.edit("a", clear);
    if moved {
        x.move_to("a", "work");
    }
    x.save();
    for n in 0..saves {
        x.edit("a", |t| t.notes = format!("sentence {n}"));
        x.save();
    }
    let mut mail = before.clone();
    mail.complete(mail.next_id(), noon() + Duration::hours(5));
    let write = Write::Put { key: key_now(&x.drive, &mail.key()), bytes: task_to_json(&mail).into_bytes() };
    let base = Base::Bytes(task_to_json(&before).into_bytes());
    let saved = save(&x.drive, vec![Checked::alone(write, base)], merge_file);
    assert!(saved.failed.is_empty());
    x.settle();
    x.task("a").clone()
}

#[test]
fn a_task_ticked_off_in_a_to_do_bar_that_read_it_long_ago_keeps_what_was_cleared() {
    for (saves, moved) in [(0, false), (0, true), (40, false)] {
        let t = ticked_off_in_mail(saves, moved);
        assert!(t.is_done() && is_cleared(&t), "{saves} saves, moved {moved}: {t:?}");
        assert_eq!(t.list, if moved { "work" } else { "home" });
    }
}

/// One shared folder. y moved the task a moment ago, and before that is written it sees that x cleared and
/// moved it too.
#[test]
fn a_move_that_waits_does_not_write_the_task_as_it_was() {
    let (_dir, mut x, mut y) = two();
    x.list("work");
    x.list("third");
    fill(&mut x);
    y.settle();
    x.settle();
    y.move_to("a", "third");
    x.clock = y.clock + Duration::minutes(10);
    x.edit("a", clear);
    x.move_to("a", "work");
    x.save();
    y.look();
    y.save();
    for _ in 0..3 {
        x.settle();
        y.settle();
    }
    assert!(is_cleared(x.task("a")) && is_cleared(y.task("a")));
    assert_eq!((x.task("a").list.as_str(), y.task("a").list.as_str()), ("work", "work"));
}

/// Two devices merge the same two versions, each for itself: a copy the tool makes of that goes again, and
/// does not come back as an old version at the next start.
#[test]
fn no_copy_stays_when_both_devices_merged_the_same() {
    for seed in 1..=12 {
        let mut w = World::new(seed * 7919, false);
        fill(&mut w.x);
        w.rest();
        w.y.move_to("a", "work");
        w.x.edit("a", |t| {
            t.add_tag("new");
        });
        w.rest();
        assert!(!files(&w.x).keys().any(|k| k.contains("copy")), "seed {seed}: {:?}", files(&w.x).keys());
        w.y.edit("a", clear);
        w.y.settle();
        let mut z = Device::on(&w.dirs.1, noon());
        z.settle();
        assert!(is_cleared(z.task("a")), "seed {seed}");
    }
}

/// Eight devices' copies, each with a tag of its own.
#[test]
fn many_copies_are_all_merged_and_go() {
    let (dir, mut x, _y) = two();
    for n in 0..30 {
        x.edit("a", |t| t.notes = format!("sentence {n}"));
        x.save();
    }
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    for n in 0..8 {
        let mut t = x.task("a").clone();
        t.add_tag(&format!("tag{n}"));
        let copy = lineage::made_from(task_to_json(&t).as_bytes(), &was.line);
        x.drive.put(&format!("tasks/home/a (copy {n}).json"), &copy).unwrap();
    }
    x.settle();
    assert_eq!(x.task("a").tags.len(), 8);
    assert_eq!(dump(&dir.0).matches("(copy").count(), 0);
}

// ==== At random ====

pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

pub(super) fn files(d: &Device) -> BTreeMap<String, Vec<u8>> {
    azul_storage::ops::list_all(&d.drive, "tasks/")
        .unwrap()
        .into_iter()
        .map(|o| (o.key.clone(), d.drive.get(&o.key).unwrap()))
        .collect()
}

pub(super) fn set(d: &Device, key: &str, bytes: Option<&Vec<u8>>) {
    match bytes {
        Some(bytes) => d.drive.put(key, bytes).unwrap(),
        None => {
            let _gone = d.drive.delete(key);
        }
    }
}

/// Two devices, each with a folder of its own and a sync tool between them, or both on one folder.
struct World {
    dirs: (TempDir, TempDir),
    shared: bool,
    x: Device,
    y: Device,
    /// The files as both folders had them at the last sync.
    last: BTreeMap<String, Vec<u8>>,
    rng: Rng,
    copies: u32,
    log: Vec<String>,
}

impl World {
    /// The task `a` with twelve tags in the first of three lists, known to both.
    fn new(seed: u64, shared: bool) -> World {
        let dirs = (TempDir::create(), TempDir::create());
        let mut x = Device::on(&dirs.0, noon());
        for l in ["home", "work", "third"] {
            x.list(l);
        }
        x.add("a", "home");
        x.save();
        let y = Device::on(if shared { &dirs.0 } else { &dirs.1 }, noon());
        let mut w = World { dirs, shared, x, y, last: BTreeMap::new(), rng: Rng(seed), copies: 0, log: Vec::new() };
        w.sync();
        w.x.settle();
        w.y.settle();
        w
    }

    /// One look of either app may fall between two steps of the tool.
    fn looks(&mut self) {
        if self.rng.roll(2) == 0 {
            self.x.look();
        }
        if self.rng.roll(2) == 0 {
            self.y.look();
        }
    }

    fn set(&mut self, key: &str, bytes: Option<&Vec<u8>>) {
        set(&self.x, key, bytes);
        set(&self.y, key, bytes);
        match bytes {
            Some(bytes) => self.last.insert(key.to_string(), bytes.clone()),
            None => self.last.remove(key),
        };
    }

    /// A file both changed: one version keeps the name, the other one becomes a copy on both sides; an edit
    /// beats a delete.
    fn sync(&mut self) {
        if self.shared {
            return;
        }
        let mut keys: BTreeSet<String> = files(&self.x).into_keys().collect();
        keys.extend(files(&self.y).into_keys());
        keys.extend(self.last.keys().cloned());
        for key in keys {
            let (x, y) = (files(&self.x).get(&key).cloned(), files(&self.y).get(&key).cloned());
            let was = self.last.get(&key).cloned();
            let one = if x == y || y == was {
                x
            } else if x == was {
                y
            } else if x.is_none() || y.is_none() {
                x.or(y)
            } else {
                self.conflict(&key, (x, y));
                continue;
            };
            self.set(&key, one.as_ref());
        }
    }

    fn conflict(&mut self, key: &str, (x, y): (Option<Vec<u8>>, Option<Vec<u8>>)) {
        let (win, lose) = if self.rng.roll(2) == 0 { (&x, &y) } else { (&y, &x) };
        self.copies += 1;
        let copy = key.replace(".json", &format!(" (conflicted copy {}).json", self.copies));
        let copy_first = self.rng.roll(2) == 0;
        if copy_first {
            self.set(&copy, lose.as_ref());
            self.looks();
        }
        // The tool writes only over what it compared.
        if files(&self.x).get(key) != x.as_ref() || files(&self.y).get(key) != y.as_ref() {
            return;
        }
        self.set(key, win.as_ref());
        if !copy_first {
            self.looks();
            self.set(&copy, lose.as_ref());
        }
    }

    /// Everybody looks, saves and syncs until nothing moves.
    fn rest(&mut self) {
        for round in 0..12 {
            for _ in 0..3 {
                self.x.look();
                self.x.save();
            }
            self.note(&format!("rest {round}: x"));
            for _ in 0..3 {
                self.y.look();
                self.y.save();
            }
            self.note(&format!("rest {round}: y"));
            self.sync();
            self.note(&format!("rest {round}: sync"));
        }
    }

    fn note(&mut self, what: &str) {
        let short = |d: &Device| {
            let tags = |b: &[u8]| String::from_utf8_lossy(b).matches("\"old").count();
            let line = |b: &[u8]| {
                let text = String::from_utf8_lossy(b).into_owned();
                text.lines().find(|l| l.contains("\"made\"")).unwrap_or("-").trim().to_string()
            };
            let of = |(k, b): (String, Vec<u8>)| format!("\n      {k}: {} old, {}", tags(&b), line(&b));
            files(d).into_iter().filter(|(k, _)| !k.ends_with("list.json")).map(of).collect::<String>()
        };
        let now = format!("\n    x{}\n    y{}", short(&self.x), short(&self.y));
        let same = self.log.iter().rev().find(|l| l.contains('\n')).is_some_and(|l| l.ends_with(&now));
        self.log.push(if same { what.to_string() } else { format!("{what}{now}") });
    }

    /// `steps` things at random, then rest: every tag one device added is there, every tag one took away is
    /// gone, and no copy is left. `restart`: an app may be closed and started again.
    fn run(&mut self, steps: u32, moves: bool, restart: bool) -> Result<(), String> {
        self.x.edit("a", |t| {
            for n in 0..12 {
                t.add_tag(&format!("old{n}"));
            }
        });
        self.rest();
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        for step in 0..steps {
            let first = self.rng.roll(2) == 0;
            let what = self.rng.roll(8);
            let place = self.rng.roll(3) as usize;
            if what == 7 {
                self.sync();
                self.note(&format!("{step}: sync"));
                continue;
            }
            let dir = if first || self.shared { &self.dirs.0 } else { &self.dirs.1 };
            let d = if first { &mut self.x } else { &mut self.y };
            let word = match what {
                0 | 1 => {
                    let tag = format!("new{step}");
                    d.edit("a", |t| {
                        t.add_tag(&tag);
                    });
                    added.push(tag);
                    "adds"
                }
                2 if removed.len() < 12 => {
                    let tag = format!("old{}", removed.len());
                    d.edit("a", |t| t.tags.retain(|x| *x != tag));
                    removed.push(tag);
                    "removes"
                }
                3 if moves => {
                    d.move_to("a", ["home", "work", "third"][place]);
                    ["moves home", "moves to work", "moves to third"][place]
                }
                4 if restart && d.queue.is_idle() => {
                    let clock = d.clock;
                    *d = Device::on(dir, clock);
                    "starts"
                }
                5 => {
                    d.look();
                    "looks"
                }
                _ => {
                    d.save();
                    "saves"
                }
            };
            self.note(&format!("{step}: {} {word}", if first { "x" } else { "y" }));
        }
        self.rest();
        self.note("at rest");
        for (name, d) in [("x", &self.x), ("y", &self.y)] {
            let Some(t) = d.tasks.iter().find(|t| t.id == "a") else {
                return Err(format!("{name} has no task"));
            };
            let lost: Vec<&String> = added.iter().filter(|a| !t.tags.contains(a)).collect();
            // After a start nobody may have the version two others were made from: what was typed counts then.
            let back: Vec<&String> = removed.iter().filter(|r| !restart && t.tags.contains(r)).collect();
            if !lost.is_empty() || !back.is_empty() {
                return Err(format!("{name} lost {lost:?}, back again {back:?}"));
            }
        }
        if files(&self.x) != files(&self.y) || files(&self.x).keys().any(|k| k.contains("copy")) {
            return Err(format!("no rest: {:?} / {:?}", files(&self.x).keys(), files(&self.y).keys()));
        }
        Ok(())
    }
}

/// The seeds of the runs at random. `AZ_PIM_RUNS`: how many (a change of the merge wants a thousand once),
/// `AZ_PIM_SEED`: that one alone, so many times.
pub(super) fn runs() -> Vec<u64> {
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let only = number("AZ_PIM_SEED");
    (1..=number("AZ_PIM_RUNS").unwrap_or(24)).map(|n| only.unwrap_or(n)).collect()
}

/// Runs of 5 to 60 steps; the shortest that ends wrong is told with every step of it.
fn many(moves: bool, shared: bool, restart: bool) {
    let mut bad = 0;
    let mut shortest: Option<(u32, String)> = None;
    let seeds = runs();
    for seed in &seeds {
        let steps = 5 + (seed * 11 % 56) as u32;
        let mut w = World::new(seed * 7919, shared);
        if let Err(why) = w.run(steps, moves, restart) {
            bad += 1;
            if shortest.as_ref().is_none_or(|(n, _)| steps < *n) {
                shortest = Some((steps, format!("seed {seed}, {steps} steps: {why}\n{}", w.log.join("\n"))));
            }
        }
    }
    assert!(shortest.is_none(), "{bad} of {} end wrong; {}", seeds.len(), shortest.map_or(String::new(), |(_, why)| why));
}

#[test]
fn two_apps_and_a_sync_tool_at_random() {
    many(false, false, false);
}

#[test]
fn two_apps_and_a_sync_tool_at_random_with_moves() {
    many(true, false, false);
}

#[test]
fn two_apps_on_one_folder_at_random_with_moves() {
    many(true, true, false);
}

#[test]
fn apps_that_are_closed_and_started_again_lose_nothing_that_was_typed() {
    many(true, false, true);
    many(true, true, true);
}
