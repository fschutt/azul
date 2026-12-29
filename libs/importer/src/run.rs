//! Writes a plan, and takes a whole import back.
//!
//! Writing: every file is created under a name that is free at that moment ([`Precondition::Absent`]); nothing is ever written over. An
//! item is there whole or not at all: when one of its files fails, the ones before it go again and the item is named in the report.
//!
//! The journal of an import is on the app's own drive, `imports/<app>/<run>/`: `run.json` (what, when, how it ended, how many parts) and
//! numbered parts of a few hundred files each. A part is written BEFORE its files, with their names, and once more after them, "settled":
//! only the files that were written, each with its hash. So a program that dies in the middle leaves a journal that names every file it may
//! have made. The next import, and the window when it opens, settle such a part ([`settle`]) before anything else is written: then it is still
//! clear which files are that import's. One import or undo of an app runs at a time, across the programs of one computer. In a folder that is
//! synced another computer may import at the same time: an open import this computer did not begin is left alone for an hour.
//!
//! [`undo`] takes back whole ITEMS. An item goes when every one of its files is still, byte for byte, what was imported; when one of them
//! was changed, moved or cannot be looked at, all of it stays (a note keeps its pictures) and is named. A file that a later import wrote
//! again is that import's; when the journal of a later one cannot be read, nothing is removed. A list, calendar or folder goes when nothing of the person's is left in it. An undo that was stopped, or that
//! could not reach a file, can be started again.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    time::Duration,
};

use azul_appkit::job::Token;
use azul_storage::{
    erase::{Chose, Target, Why as Reason},
    lock::{HeldLock, LockDir},
    names, ops,
    scratch::Scratch,
    time::{amz_date, now_unix},
    transfer::{put_new, NotPut},
    BatchDelete, Drive, DriveError, Limit, Precondition,
};
use serde::{Deserialize, Serialize};

use crate::{
    archive::Bundle,
    clean::{self, base},
    hash,
    limits::{JOURNAL_PART, MAX_JOURNAL_BYTES, MAX_RUNS},
    model::{Body, Kind, Left, Service, Why},
    plan::{crc_of, crc_of_body, Failed, Item, Places, Plan, Root, Write},
};

const FORMAT: &str = "azlin.import";
const VERSION: u32 = 1;
/// Seconds without a change after which an open import of another computer counts as cut off.
const OTHER_COMPUTER: u64 = 3_600;

/// How an import ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ended {
    /// It runs, or the program ended in the middle of it.
    Running,
    Done,
    /// The person stopped it, the disk did, or the program ended in the middle of it.
    Stopped,
    Undone,
}

/// `run.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    format: String,
    version: u32,
    pub id: String,
    /// Seconds since 1970.
    pub started: u64,
    /// The services' names, for the list of past imports.
    pub services: Vec<String>,
    /// How many items were written.
    pub items: usize,
    /// How many parts the journal has at least.
    parts: usize,
    pub ended: Ended,
}

/// One file of a journal part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    root: String,
    key: String,
    /// The item of its part it belongs to; the last file of an item is the one that makes it show up. `None`: a list or a calendar, which
    /// goes only when nothing is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    item: Option<u32>,
    size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    /// The archive's checksum: all there is before a file from it was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    crc32: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Part {
    format: String,
    version: u32,
    /// Whether `files` are the files that were written (else the ones that were going to be).
    settled: bool,
    /// The titles of the items, by their number.
    titles: BTreeMap<u32, String>,
    files: Vec<Entry>,
}

impl Part {
    fn new(settled: bool, titles: BTreeMap<u32, String>, files: Vec<Entry>) -> Part {
        Part { format: FORMAT.to_string(), version: VERSION, settled, titles, files }
    }

    /// The items with all their files: their number and the files, the main one last.
    fn items(&self) -> BTreeMap<u32, Vec<&Entry>> {
        let mut items: BTreeMap<u32, Vec<&Entry>> = BTreeMap::new();
        for entry in &self.files {
            if let Some(item) = entry.item {
                items.entry(item).or_default().push(entry);
            }
        }
        items
    }
}

/// What an import did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub run: Run,
    /// The items written, by kind.
    pub written: Vec<(Kind, usize)>,
    /// What did not get written.
    pub left: Vec<Left>,
    /// Whether the changed and the likely ones came along as copies.
    pub copies: bool,
    /// The files of the app that were made and taken away again.
    pub removed: Vec<String>,
}

impl Outcome {
    #[must_use]
    pub fn total(&self) -> usize {
        self.written.iter().map(|(_, n)| n).sum()
    }
}

/// What an undo did, in items.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Undone {
    pub removed: usize,
    /// Items that were gone already.
    pub gone: usize,
    /// Items, lists and calendars that stay, each with why.
    pub kept: Vec<Left>,
    /// Whether another undo can still take something back: a file could not be reached.
    pub again: bool,
    /// The files of the app that were deleted: it shows them no more, also when its folder is empty now.
    pub files: Vec<String>,
}

fn dir_of(app: &str, run: &str) -> String {
    format!("imports/{app}/{run}/")
}

fn part_key(dir: &str, n: usize) -> String {
    format!("{dir}{n:05}.json")
}

fn put_json<T: Serialize>(drive: &dyn Drive, key: &str, value: &T) -> Result<(), DriveError> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| DriveError::Protocol(e.to_string()))?;
    bytes.push(b'\n');
    drive.put(key, &bytes)
}

fn get_json<T: serde::de::DeserializeOwned>(drive: &dyn Drive, key: &str) -> Result<T, DriveError> {
    let bytes = drive.get_limited(key, Limit::new("an import's journal", MAX_JOURNAL_BYTES))?;
    serde_json::from_slice(&bytes).map_err(|e| DriveError::Protocol(format!("{key}: {e}")))
}

/// The lock of the imports of `app` on this data drive: one import or undo at a time, in this program and in any other of this user. `None`
/// when another one runs. A drive with no folder here has no lock.
fn lock(places: &Places, app: &str) -> Result<Option<HeldLock>, Failed> {
    let Some(path) = places.data.local_path("imports/lock") else { return Ok(None) };
    let dir = Scratch::new("import-locks").checked_dir().map_err(|e| Failed::Data(e.to_string()))?;
    match LockDir::new(dir).lock_best_effort(&format!("import/{app}/{}", path.display()), Duration::ZERO) {
        Ok(held) => Ok(Some(held)),
        Err(e) if e.is_busy() => Err(Failed::Busy),
        Err(e) => Err(Failed::Data(e.to_string())),
    }
}

/// Why a file did not land.
enum Missed {
    /// Something took the name since the plan was made.
    Taken,
    /// The archive could not give it.
    Unread(Why),
    /// git would read it as a setting of a repository.
    Git,
    /// The disk could not take it.
    Failed(Why),
}

/// Writes one file under its free name; its size and hash.
fn write(places: &Places, bundle: &mut Bundle, w: &Write) -> Result<(u64, String), Missed> {
    let Some(drive) = places.drive(w.root) else { return Err(Missed::Failed(Why::NotWritten(String::from("no folder")))) };
    let missed = |e: DriveError| match e {
        DriveError::Conflict { .. } => Missed::Taken,
        e => Missed::Failed(Why::NotWritten(e.to_string())),
    };
    let landed = match &w.body {
        Body::Bytes(bytes) => {
            drive.put_if(&w.key, bytes, &Precondition::Absent).map_err(missed)?;
            (bytes.len() as u64, hash::of(bytes))
        }
        Body::Entry { index, .. } => {
            let sent = bundle.with_reader(*index, |reader| {
                let mut hashing = hash::Hashing::new(reader);
                let sent = put_new(&**drive, &w.key, &mut hashing);
                match (sent, hashing.failed()) {
                    (Ok(()), _) => Ok(hashing.done()),
                    (Err(NotPut::Git), _) => Err(Missed::Git),
                    // a damaged entry: the disk is fine, the next item may be too
                    (Err(NotPut::Drive(_)), Some(said)) => Err(Missed::Unread(Why::Unreadable(said.to_string()))),
                    (Err(NotPut::Drive(e)), None) => Err(missed(e)),
                }
            });
            sent.map_err(Missed::Unread)??
        }
    };
    if let (Some(at), Some(path)) = (w.modified, drive.local_path(&w.key)) {
        // the date of the picture; a disk that keeps none does not matter
        let time = std::time::UNIX_EPOCH + Duration::from_secs(at);
        let _ = std::fs::File::options().write(true).open(path).and_then(|f| f.set_modified(time));
    }
    Ok(landed)
}

/// Removes files this call has just written: the item they belong to could not be finished.
fn take_back(places: &Places, landed: &[&Write]) {
    for file in landed.iter().rev() {
        if let Some(drive) = places.drive(file.root) {
            let chose = Chose::job("take back the files of an item that could not be imported whole", Target::Key(file.key.clone()));
            let _ = drive.delete_for(&file.key, Reason::UserChose(&chose));
        }
    }
}

fn entry_of(w: &Write, item: Option<u32>) -> Entry {
    let hash = if let Body::Bytes(bytes) = &w.body { Some(hash::of(bytes)) } else { None };
    Entry { root: w.root.word().to_string(), key: w.key.clone(), item, size: w.body.size(), hash, crc32: w.crc }
}

/// The same with a checksum in any case: a file of a folder has none before it is read, and without one nobody could say after a crash
/// whether what is there is what was imported.
fn planned(w: &Write, item: Option<u32>, bundle: &mut Bundle) -> Entry {
    let entry = entry_of(w, item);
    let crc32 = if entry.hash.is_some() { entry.crc32 } else { crc_of_body(bundle, &w.body, entry.crc32) };
    Entry { crc32, ..entry }
}

/// Where this computer notes which import of the app it has open.
fn open_note(places: &Places, app: &str) -> Option<std::path::PathBuf> {
    let path = places.data.local_path("imports/lock")?;
    let dir = Scratch::new("import-locks").checked_dir().ok()?;
    let name: String = hash::of(format!("{app}\n{}", path.display()).as_bytes()).chars().filter(char::is_ascii_alphanumeric).skip("blake3".len()).take(32).collect();
    Some(dir.join(format!("open-{name}")))
}

/// Imports the chosen items of `plan` (`copies`: the changed and the likely ones too) for the app `app` (its folder's name).
///
/// # Errors
///
/// Another import of the app runs, or the journal could not be written: nothing was imported then, because it could not be undone.
pub fn apply(plan: &Plan, bundle: &mut Bundle, places: &Places, app: &str, copies: bool, token: &Token) -> Result<Outcome, Failed> {
    let _held = lock(places, app)?;
    let data = &*places.data;
    // an import that was cut off is brought to an end first: afterwards nobody could tell its files from the ones written now
    let open = settle_all(places, app)?;
    let (past, damaged) = heads(places, app)?;
    let last = past.iter().map(|run| run.started).chain(damaged.iter().filter_map(|(key, _)| begun(key))).max().unwrap_or(0);
    // later runs have later names, whatever the clock does
    let started = now_unix().max(last + 1);
    let id = format!("{}-{:04x}", amz_date(started), azul_storage::ids::random_seed() & 0xffff);
    let dir = dir_of(app, &id);
    let note = open_note(places, app);
    if let Some(note) = &note {
        let _ = std::fs::write(note, &id);
    }
    let mut run = Run {
        format: FORMAT.to_string(),
        version: VERSION,
        id,
        started,
        services: plan.services.iter().map(ToString::to_string).collect(),
        items: 0,
        parts: 0,
        ended: Ended::Running,
    };
    let head = format!("{dir}run.json");
    put_json(data, &head, &run)?;
    let chosen: Vec<&Item> = plan.chosen(copies).collect();
    let mut holders_done: Vec<Option<bool>> = vec![None; plan.holders.len()];
    let mut written: Vec<(Kind, usize)> = Vec::new();
    // a past import whose journal is damaged does not hold up this one
    let mut left: Vec<Left> = damaged.into_iter().chain(open).map(|(key, said)| Left::one(key, Why::Unreadable(said))).collect();
    let mut failures = 0;
    let mut at = 0;
    let mut stopped = false;
    // a part that could not be settled: the run stays open, so that the next look settles it
    let mut open = false;
    // the lists and calendars this import made and that hold nothing of it yet
    let mut unused: BTreeSet<usize> = BTreeSet::new();
    while at < chosen.len() && !stopped {
        // the items of one part of the journal
        let mut end = at;
        let mut files = 0;
        while end < chosen.len() && (files == 0 || files + chosen[end].writes.len() < JOURNAL_PART) {
            files += chosen[end].writes.len();
            end += 1;
        }
        let batch = &chosen[at..end];
        let mut holders: Vec<usize> = batch.iter().filter_map(|i| i.holder).filter(|h| holders_done[*h].is_none()).collect();
        holders.sort_unstable();
        holders.dedup();
        let titles: BTreeMap<u32, String> = (0u32..).zip(batch).map(|(n, item)| (n, names::escaped(&item.title))).collect();
        let mut entries: Vec<Entry> = holders.iter().map(|h| entry_of(&plan.holders[*h], None)).collect();
        for (n, item) in (0u32..).zip(batch) {
            // reading a folder's files takes its time: a Stop is heard here, before anything of this part is written
            if token.check().is_err() {
                break;
            }
            entries.extend(item.writes.iter().map(|w| planned(w, Some(n), bundle)));
        }
        let key = part_key(&dir, run.parts);
        if let Err(e) = put_json(data, &key, &Part::new(false, titles.clone(), entries)) {
            if run.parts == 0 {
                return Err(e.into());
            }
            // without a journal nothing more is written
            left.push(Left::one("imports", Why::NotWritten(e.to_string())));
            stopped = true;
            break;
        }
        run.parts += 1;

        let mut done: Vec<Entry> = Vec::new();
        // a Stop before the first item: no list and no calendar for nothing
        if token.check().is_err() {
            stopped = true;
        }
        for h in holders.into_iter().filter(|_| !stopped) {
            let w = &plan.holders[h];
            holders_done[h] = Some(match write(places, bundle, w) {
                Ok((size, hash)) => {
                    done.push(Entry { size, hash: Some(hash), ..entry_of(w, None) });
                    unused.insert(h);
                    true
                }
                // the list came to be since the plan was made (another device): it is used, and it is not this import's
                Err(Missed::Taken) => true,
                Err(Missed::Unread(_) | Missed::Git | Missed::Failed(_)) => false,
            });
        }
        for (n, item) in (0u32..).zip(batch) {
            if stopped || token.check().is_err() {
                stopped = true;
                break;
            }
            token.progress(at as f32 / chosen.len().max(1) as f32, "azimport-step-writing");
            at += 1;
            if item.holder.is_some_and(|h| holders_done[h] != Some(true)) {
                left.push(Left::one(names::escaped(&item.title), Why::NotWritten(String::from("list.json"))));
                failures += 1;
                continue;
            }
            let mut own: Vec<Entry> = Vec::new();
            let mut missed = None;
            for w in &item.writes {
                match write(places, bundle, w) {
                    Ok((size, hash)) => own.push(Entry { size, hash: Some(hash), ..entry_of(w, Some(n)) }),
                    Err(why) => {
                        missed = Some(why);
                        break;
                    }
                }
            }
            match missed {
                None => {
                    failures = 0;
                    done.extend(own);
                    if let Some(h) = item.holder {
                        unused.remove(&h);
                    }
                    run.items += 1;
                    match written.iter_mut().find(|(k, _)| *k == item.kind) {
                        Some((_, n)) => *n += 1,
                        None => written.push((item.kind, 1)),
                    }
                }
                Some(why) => {
                    take_back(places, &item.writes.iter().take(own.len()).collect::<Vec<_>>());
                    let why = match why {
                        Missed::Taken => Why::NotWritten(String::from("the name is taken")),
                        // one damaged file says nothing about the next: only the disk's failures count
                        Missed::Unread(why) => why,
                        Missed::Git => Why::GitSettings,
                        Missed::Failed(why) => {
                            failures += 1;
                            why
                        }
                    };
                    left.push(Left::one(names::escaped(&item.title), why));
                }
            }
            if failures >= 5 {
                // the disk is full or gone: the rest would fail one by one
                stopped = true;
                break;
            }
        }
        // when this fails the part written before stands: it names the same files, and the next look at it settles it
        let settled = put_json(data, &key, &Part::new(true, titles, done)).and_then(|()| put_json(data, &head, &run));
        if let Err(e) = settled {
            left.push(Left::one("imports", Why::NotWritten(e.to_string())));
            stopped = true;
            open = true;
        }
    }
    // one that stayed empty goes again (the journal may name what is not there)
    let mut removed = Vec::new();
    for h in unused {
        let made = &plan.holders[h];
        if places.drive(made.root).is_some_and(|drive| matches!(holds_something(&**drive, &made.key), Ok(false))) {
            take_back(places, &[made]);
            if made.root == Root::Data {
                removed.push(made.key.clone());
            }
            let mut folders = BTreeSet::new();
            note_folders(&mut folders, made.root, &made.key);
            remove_folders(places, folders);
        }
    }
    if at < chosen.len() {
        left.push(Left::many(app, Why::NotReached, chosen.len() - at));
    }
    run.ended = if stopped { Ended::Stopped } else { Ended::Done };
    if !open {
        if let Err(e) = put_json(data, &head, &run) {
            left.push(Left::one("imports", Why::NotWritten(e.to_string())));
        } else if let Some(note) = &note {
            let _ = std::fs::write(note, "");
        }
    }
    Ok(Outcome { run, written, left, copies, removed })
}

/// The heads of every import of `app`, the oldest first, and apart from them the ones that are damaged or of another version (their key, and what
/// is wrong): what depends on all runs asks for both. A head that cannot be fetched is an error.
fn heads(places: &Places, app: &str) -> Result<(Vec<Run>, Vec<(String, String)>), DriveError> {
    let mut keys: Vec<String> = ops::list_all(&*places.data, &format!("imports/{app}/"))?.into_iter().map(|o| o.key).filter(|k| k.ends_with("/run.json")).collect();
    keys.sort();
    let (mut good, mut damaged) = (Vec::new(), Vec::new());
    for key in keys {
        match get_json::<Run>(&*places.data, &key) {
            Ok(run) if run.format == FORMAT && run.version == VERSION && is_run_id(&run.id) && key == format!("{}run.json", dir_of(app, &run.id)) => good.push(run),
            Ok(run) => damaged.push((key, format!("version {}", run.version))),
            Err(DriveError::Protocol(said)) => damaged.push((key, said)),
            Err(e) => return Err(e),
        }
    }
    Ok((good, damaged))
}

/// The parts of a run's journal, all of them: a gap in their numbers, or fewer than the head counts, is an error.
fn parts(places: &Places, app: &str, run: &Run) -> Result<Vec<Part>, DriveError> {
    let dir = dir_of(app, &run.id);
    let mut keys: Vec<String> = ops::list_all(&*places.data, &dir)?.into_iter().map(|o| o.key).filter(|k| k.ends_with(".json") && !k.ends_with("/run.json")).collect();
    keys.sort();
    let whole = keys.iter().enumerate().all(|(n, key)| *key == part_key(&dir, n));
    if !whole || keys.len() < run.parts {
        return Err(DriveError::Protocol(format!("{dir}: a part of the journal is missing")));
    }
    keys.iter()
        .map(|key| {
            let part: Part = get_json(&*places.data, key)?;
            if part.format == FORMAT && part.version == VERSION {
                Ok(part)
            } else {
                Err(DriveError::Protocol(format!("{key}: version {}", part.version)))
            }
        })
        .collect()
}

/// The past imports of `app`, newest first; what a program that died left open is settled before. An import that runs now is shown as it is.
#[must_use]
pub fn runs(places: &Places, app: &str) -> Vec<Run> {
    if let Ok(_held) = lock(places, app) {
        // a journal that cannot be settled stays as it is, and is shown as interrupted
        let _ = settle_all(places, app);
    }
    let mut runs = heads(places, app).unwrap_or_default().0;
    runs.sort_by(|a, b| b.id.cmp(&a.id));
    runs.truncate(MAX_RUNS);
    runs
}

/// Brings every import that was cut off to an end: its open part becomes the list of the files that are there, and its head says how many
/// items those are. Called with the lock held, before anything else is written. An open import that this computer did not begin may still run on
/// another one: it is left alone until its journal has not changed for an hour.
fn settle_all(places: &Places, app: &str) -> Result<Vec<(String, String)>, DriveError> {
    let open: Vec<Run> = heads(places, app)?.0.into_iter().filter(|run| run.ended == Ended::Running).collect();
    let mut damaged = Vec::new();
    if open.is_empty() {
        return Ok(damaged);
    }
    let own = open_note(places, app).and_then(|note| std::fs::read_to_string(note).ok()).unwrap_or_default();
    for run in open {
        if run.id != own.trim() {
            let changed = ops::list_all(&*places.data, &dir_of(app, &run.id))?.into_iter().filter_map(|o| o.modified).max();
            if changed.is_some_and(|at| now_unix().saturating_sub(at) < OTHER_COMPUTER) {
                continue;
            }
        }
        // one whose journal has a hole or is damaged stays open and is named: it must not hold up every import after it
        let dir = dir_of(app, &run.id);
        match settle(places, app, run) {
            Err(DriveError::Protocol(said)) => damaged.push((dir, said)),
            other => other?,
        }
    }
    Ok(damaged)
}

fn settle(places: &Places, app: &str, mut run: Run) -> Result<(), DriveError> {
    let dir = dir_of(app, &run.id);
    let all = parts(places, app, &run)?;
    let mut elsewhere = None;
    run.items = 0;
    run.parts = all.len();
    for (n, part) in all.into_iter().enumerate() {
        let part = if part.settled {
            part
        } else {
            // the plan named only free names, and no import wrote since the program died: what is there now is this run's
            let mut there: Vec<(Entry, FileState)> = Vec::new();
            for entry in &part.files {
                match state_of(places, entry) {
                    FileState::Gone | FileState::Foreign => {}
                    FileState::Failed(e) => return Err(DriveError::Io(e)),
                    state => there.push((entry.clone(), state)),
                }
            }
            // an item is there whole or not at all: the files of the one that was being written go, or the next import finds their names
            // taken. Not when its note only stands somewhere else now, and not when one of them was changed.
            let mut half = Vec::new();
            for (item, files) in part.items() {
                let Some(main) = files.last() else { continue };
                let of_item = || there.iter().filter(|(e, _)| e.item == Some(item));
                if of_item().count() > 0
                    && !of_item().any(|(e, _)| e == *main)
                    && of_item().all(|(_, s)| matches!(s, FileState::Same(_)))
                    && !is_elsewhere(places, &mut elsewhere, &main.key)?
                {
                    half.push(item);
                }
            }
            for (entry, state) in there.iter().filter(|(e, _)| e.item.is_some_and(|i| half.contains(&i))) {
                if let (Some(drive), FileState::Same(tag)) = (Root::from_word(&entry.root).and_then(|r| places.drive(r)), state) {
                    delete(&**drive, &entry.key, tag.as_deref())?;
                }
            }
            let there = there.into_iter().map(|(e, _)| e).filter(|e| !e.item.is_some_and(|i| half.contains(&i))).collect();
            let part = Part::new(true, part.titles, there);
            put_json(&*places.data, &part_key(&dir, n), &part)?;
            part
        };
        run.items += part.items().len();
    }
    run.ended = Ended::Stopped;
    put_json(&*places.data, &format!("{dir}run.json"), &run)
}

/// When the import with this key began, by its name: the head of a damaged one cannot say it.
fn begun(key: &str) -> Option<u64> {
    let id = key.strip_suffix("/run.json")?.rsplit('/').next()?;
    let at = chrono::NaiveDateTime::parse_from_str(id.split_once('-')?.0, "%Y%m%dT%H%M%SZ").ok()?;
    u64::try_from(at.and_utc().timestamp()).ok()
}

/// A run's id names a folder: nothing else may.
fn is_run_id(id: &str) -> bool {
    id.len() == 21 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// What a file of the journal is now.
#[derive(Debug, PartialEq, Eq)]
enum FileState {
    /// Byte for byte what was imported, and its tag.
    Same(Option<String>),
    Changed,
    Gone,
    /// It is there, and the journal has nothing to compare it with.
    Unsure,
    /// No import makes a file of this name.
    Foreign,
    /// It could not be looked at.
    Failed(String),
}

fn state_of(places: &Places, entry: &Entry) -> FileState {
    let Some(root) = Root::from_word(&entry.root) else { return FileState::Foreign };
    if !mine(root, &entry.key) {
        return FileState::Foreign;
    }
    let Some(drive) = places.drive(root) else { return FileState::Failed(String::from("no folder")) };
    match compare(&**drive, entry) {
        Ok(state) => state,
        Err(DriveError::NotFound { .. }) => FileState::Gone,
        Err(e) => FileState::Failed(e.to_string()),
    }
}

fn compare(drive: &dyn Drive, entry: &Entry) -> Result<FileState, DriveError> {
    let info = drive.head(&entry.key)?;
    if info.size != entry.size {
        return Ok(FileState::Changed);
    }
    let path = drive.local_path(&entry.key);
    let same = match (&entry.hash, entry.crc32) {
        (Some(hash), _) => {
            let have = match path {
                Some(path) => hash::of_reader(&mut std::fs::File::open(path)?)?,
                None => hash::of(&drive.get(&entry.key)?),
            };
            have == *hash
        }
        // written in a run that died before it could note the hash: the archive's own checksum tells
        (None, Some(crc)) => match path {
            Some(path) => crc_of(&mut std::fs::File::open(path)?)? == crc,
            None => crc32fast::hash(&drive.get(&entry.key)?) == crc,
        },
        (None, None) => return Ok(FileState::Unsure),
    };
    Ok(if same { FileState::Same(info.etag) } else { FileState::Changed })
}

/// Whether a list or calendar of the import still holds something: then it stays.
fn holds_something(drive: &dyn Drive, key: &str) -> Result<bool, DriveError> {
    if let Some(list) = key.strip_suffix("/list.json") {
        return Ok(ops::list_all(drive, &format!("{list}/"))?.iter().any(|o| o.key != key));
    }
    if let Some(id) = key.strip_prefix("calendars/").and_then(|k| k.strip_suffix(".json")) {
        let listed = ops::list_all(drive, "events/")?.len();
        let (events, skipped) = azcal_core::event::load(drive);
        // an event that cannot be read may be in it
        return Ok(events.iter().any(|e| e.calendar == id) || !skipped.is_empty() || (listed > 0 && events.is_empty()));
    }
    Ok(true)
}

/// Deletes the very version of a file that was compared: an edit in this moment is not lost.
fn delete(drive: &dyn Drive, key: &str, tag: Option<&str>) -> Result<(), DriveError> {
    let chose = Chose::job("undo an import", Target::Key(key.to_string()));
    let item = BatchDelete::new(key);
    let item = match tag {
        Some(tag) => item.of_version(tag),
        None => item,
    };
    drive.delete_many_for(&[item], Reason::UserChose(&chose)).pop().unwrap_or(Ok(()))
}

/// Takes the import `id` of `app` back.
///
/// # Errors
///
/// Another import runs, a journal cannot be read or has a hole (nothing was removed then), or the token said to stop (what was removed stays
/// removed; a second call goes on).
pub fn undo(places: &Places, app: &str, id: &str, token: &Token) -> Result<Undone, Failed> {
    if !is_run_id(id) {
        return Err(Failed::Data(String::from("no such import")));
    }
    let _held = lock(places, app)?;
    let open = settle_all(places, app)?;
    let (mut all, damaged) = heads(places, app)?;
    // what a later import wrote is that one's: with a journal nobody can read nobody knows what that is
    if let Some((key, said)) = damaged.iter().find(|(key, _)| key.as_str() > format!("{}run.json", dir_of(app, id)).as_str()) {
        return Err(Failed::Data(format!("{key}: {said}")));
    }
    let at = all.iter().position(|run| run.id == id).ok_or_else(|| Failed::Data(String::from("no such import")))?;
    let mut run = all.remove(at);
    // it was left open just now: another computer runs it, or its journal is damaged
    if run.ended == Ended::Running {
        return Err(open.into_iter().find(|(dir, _)| *dir == dir_of(app, id)).map_or(Failed::Busy, |(dir, said)| Failed::Data(format!("{dir}: {said}"))));
    }
    // every part is read before the first file goes: a journal with a hole must not leave half an import without a word
    let own = parts(places, app, &run)?;
    // what later imports wrote is theirs: the same item has the same name and the same bytes in every import
    let mut later: HashSet<(String, String)> = HashSet::new();
    for other in all.iter().filter(|other| other.id > run.id && other.ended != Ended::Undone) {
        token.check()?;
        for part in parts(places, app, other)? {
            later.extend(part.files.into_iter().map(|e| (e.root, e.key)));
        }
    }
    // AzDrive and AzPhoto both put pictures into the person's own folders
    if own.iter().flat_map(|p| &p.files).any(|e| e.root != Root::Data.word()) {
        let apps: BTreeSet<String> = ops::list_all(&*places.data, "imports/")?.iter().filter_map(|o| o.key.split('/').nth(1).map(str::to_string)).filter(|other| other != app).collect();
        for other in apps {
            let (runs, damaged) = heads(places, &other)?;
            if let Some((key, said)) = damaged.iter().find(|(key, _)| begun(key).is_none_or(|at| at >= run.started)) {
                return Err(Failed::Data(format!("{key}: {said}")));
            }
            for one in runs.iter().filter(|one| one.started >= run.started && one.ended != Ended::Undone) {
                token.check()?;
                for part in parts(places, &other, one)? {
                    later.extend(part.files.into_iter().filter(|e| e.root != Root::Data.word()).map(|e| (e.root, e.key)));
                }
            }
        }
    }
    let is_later = |entry: &Entry| later.contains(&(entry.root.clone(), entry.key.clone()));
    let mut undone = Undone::default();
    let mut folders: BTreeSet<(Root, String)> = BTreeSet::new();
    let mut elsewhere: Option<HashSet<String>> = None;
    let total = own.iter().map(|p| p.titles.len()).sum::<usize>().max(1);
    let mut done = 0;
    for part in own.iter().rev() {
        for (n, files) in part.items().into_iter().rev() {
            token.check()?;
            done += 1;
            token.progress(done as f32 / total as f32, "azimport-step-undoing");
            let Some(main) = files.last() else { continue };
            let title = part.titles.get(&n).filter(|t| !t.is_empty()).cloned().unwrap_or_else(|| main.key.clone());
            let states: Vec<FileState> = files.iter().map(|e| state_of(places, e)).collect();
            let kept = if files.iter().any(|e| is_later(e)) {
                Some(Why::LaterImport)
            } else if states.contains(&FileState::Foreign) {
                Some(Why::UnsafeName)
            } else if let Some(said) = states.iter().find_map(|s| if let FileState::Failed(e) = s { Some(e) } else { None }) {
                undone.again = true;
                Some(Why::NotWritten(said.clone()))
            } else if states.contains(&FileState::Changed) {
                Some(Why::ChangedSince)
            } else if states.contains(&FileState::Unsure) {
                Some(Why::Unsure)
            } else if states.last() == Some(&FileState::Gone) && is_elsewhere(places, &mut elsewhere, &main.key)? {
                // the note was moved to another notebook or to the trash, the task to another list: it is there, with its pictures or without
                Some(Why::ChangedSince)
            } else {
                None
            };
            if let Some(why) = kept {
                undone.kept.push(Left::one(title, why));
                continue;
            }
            let mut removed = 0;
            let mut failed = None;
            // the main file first: at no moment does a note stand there without its pictures
            for (entry, state) in files.iter().zip(&states).rev() {
                let Some((root, drive)) = Root::from_word(&entry.root).and_then(|r| places.drive(r).map(|d| (r, d))) else { continue };
                if let FileState::Same(tag) = state {
                    if let Err(e) = delete(&**drive, &entry.key, tag.as_deref()) {
                        failed = Some(e);
                        break;
                    }
                    removed += 1;
                    if root == Root::Data {
                        undone.files.push(entry.key.clone());
                    }
                }
                note_folders(&mut folders, root, &entry.key);
            }
            match failed {
                None if removed == 0 => undone.gone += 1,
                None => undone.removed += 1,
                Some(DriveError::Conflict { .. }) => undone.kept.push(Left::one(title, Why::ChangedSince)),
                Some(e) => {
                    undone.again = true;
                    undone.kept.push(Left::one(title, Why::NotWritten(e.to_string())));
                }
            }
        }
    }
    // the lists and calendars the items were in
    for entry in own.iter().flat_map(|p| &p.files).filter(|e| e.item.is_none()) {
        token.check()?;
        let Some((root, drive)) = Root::from_word(&entry.root).and_then(|r| places.drive(r).map(|d| (r, d))) else { continue };
        let name = || String::from_utf8(drive.get(&entry.key).unwrap_or_default()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| v.get("name")?.as_str().map(names::escaped)).unwrap_or_else(|| entry.key.clone());
        let why = match state_of(places, entry) {
            FileState::Gone => {
                note_folders(&mut folders, root, &entry.key);
                continue;
            }
            _ if is_later(entry) => Why::LaterImport,
            FileState::Foreign => Why::UnsafeName,
            FileState::Unsure => Why::Unsure,
            FileState::Changed => Why::ChangedSince,
            FileState::Failed(e) => {
                undone.again = true;
                Why::NotWritten(e)
            }
            FileState::Same(tag) => match holds_something(&**drive, &entry.key) {
                Ok(false) => match delete(&**drive, &entry.key, tag.as_deref()) {
                    Ok(()) => {
                        if root == Root::Data {
                            undone.files.push(entry.key.clone());
                        }
                        note_folders(&mut folders, root, &entry.key);
                        continue;
                    }
                    Err(DriveError::Conflict { .. }) => Why::ChangedSince,
                    Err(e) => {
                        undone.again = true;
                        Why::NotWritten(e.to_string())
                    }
                },
                Ok(true) => Why::InUse,
                Err(e) => {
                    undone.again = true;
                    Why::NotWritten(e.to_string())
                }
            },
        };
        undone.kept.push(Left::one(name(), why));
    }
    // the folders the import made, the deepest first; one with anything in it stays
    remove_folders(places, folders);
    if !undone.again {
        run.ended = Ended::Undone;
        put_json(&*places.data, &format!("{}run.json", dir_of(app, id)), &run)?;
    }
    Ok(undone)
}

/// Whether the note of `key` is in another notebook or in the trash now: its file keeps its name there. `seen` is the look at the notes, made
/// once.
fn is_elsewhere(places: &Places, seen: &mut Option<HashSet<String>>, key: &str) -> Result<bool, DriveError> {
    if !key.starts_with("notes/") && !key.starts_with("tasks/") {
        return Ok(false);
    }
    let there = match seen {
        Some(there) => there,
        None => {
            let mut keys = ops::list_all(&*places.data, "notes/")?;
            keys.extend(ops::list_all(&*places.data, "tasks/")?);
            // a list is no task: its file has the same name in every folder
            let own = |k: &str| (k.ends_with(".md") && !k.starts_with("notes/.history/")) || (k.starts_with("tasks/") && k.ends_with(".json") && base(k) != "list.json");
            seen.insert(keys.into_iter().map(|o| o.key).filter(|k| own(k)).map(|k| base(&k).to_string()).collect())
        }
    };
    Ok(there.contains(base(key)))
}

/// Removes the folders that are empty now, the deepest first.
fn remove_folders(places: &Places, folders: BTreeSet<(Root, String)>) {
    let mut folders: Vec<(Root, String)> = folders.into_iter().collect();
    folders.sort_by_key(|(_, f)| std::cmp::Reverse(f.matches('/').count()));
    for (root, folder) in folders {
        if let Some(drive) = places.drive(root) {
            let _ = drive.remove_empty_folder(&folder);
        }
    }
}

/// Whether an import can have made the file `key`: under a folder an import writes to, and a clean path. In the person's own folders that is
/// the folder of a service.
fn mine(root: Root, key: &str) -> bool {
    let clean = clean::entry_path(key).is_some_and(|k| k == key);
    let first = key.split('/').next().unwrap_or_default();
    clean
        && key.contains('/')
        && match root {
            Root::Data => ["notes", "tasks", "contacts", "events", "calendars"].contains(&first) && !key.starts_with("notes/.history/"),
            Root::Documents | Root::Pictures => Service::ALL.iter().any(|s| s.label() == first),
        }
}

/// The folders above `key` that may be empty now; never an app's own folder.
fn note_folders(folders: &mut BTreeSet<(Root, String)>, root: Root, key: &str) {
    let keep = usize::from(root == Root::Data);
    let names: Vec<&str> = key.split('/').collect();
    for depth in (keep + 1..names.len()).rev() {
        // the ones above it are in already then
        if !folders.insert((root, format!("{}/", names[..depth].join("/")))) {
            break;
        }
    }
}

#[cfg(test)]
#[path = "run_test.rs"]
mod run_test;
