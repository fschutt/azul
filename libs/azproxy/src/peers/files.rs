//! The files of the folders that every server of a network has (`on_every_server`, the uploads of WordPress): what an app writes on one server
//! goes to the others.
//!
//! Each server keeps an index of such a folder: for each file its size, its date, when it changed as the servers count it (`stamp`), and
//! which server saw the change. A look at the folder ([`Index::see`]) finds what the app changed since the last one.
//!
//! - **At once:** after a request that wrote, the server looks and tells the others what is new ([`Files::after_write`]); they fetch it before
//!   the visitor has the answer, for [`WRITE_TIME`] at most. A picture that is asked for on a server that has it not yet is answered by the
//!   next one (azrun refuses it with its mark, [`super::pass`]).
//! - **Always:** every few seconds a server looks for what a job wrote, and compares the digests of the folders with the others. Who has
//!   older files fetches the newer ones ([`Files::pull`]).
//! - **Who wins:** the later change, by `stamp` and then by the id of the server. The other file is not lost: azrun puts it away for thirty
//!   days ([`azrun::files`]), and it does so only when the file is still the one the index names.
//! - **What is gone:** a file that the app took away is taken away everywhere. When many are gone at once ([`too_many`]) nobody follows: the
//!   others give them back. A folder with another mark (a disk that is not mounted, a home that was made anew) is a new folder: it takes the
//!   files of the others and wins with none of its own.
//! - **Never:** a file that runs as code goes to no other server, and none is taken from one: who takes over one server must not run his
//!   program on the next.

use std::{
    collections::BTreeMap,
    io::{self, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azdrive_cli::tools::perm;
use azlin_mesh::{
    fault::Fault,
    record::{Kind, PIECE},
};
use azlin_sdt::{text::hex, Suite};
use azrun::{client, files::encode, http as raw, words::runs_as_code};

use super::{
    answer::Asker,
    hub::Hub,
    peer::{lock, patient, Peer},
};
use crate::store::Store;

/// The first line of an index.
static HEADER: &str = "azproxy-files 2";
/// The most bytes of an index: about 200,000 files.
pub const MOST_INDEX: usize = 48 * 1024 * 1024;
/// The days for which a file that was taken away is remembered.
const GONE_DAYS: u64 = 30;
/// The files that are fetched at the same moment.
const FETCHES: usize = 8;
const CALL_TIME: Duration = Duration::from_secs(60);
/// How long the answer to a visitor who wrote waits for the other servers.
pub const WRITE_TIME: Duration = patient(3000);
/// The changes that go along with the word to the others; when there are more they ask for the index.
const MOST_TOLD: usize = 200;
/// The times between two looks and between two comparisons.
const LOOK_EVERY: Duration = Duration::from_secs(5);
const COMPARE_EVERY: Duration = Duration::from_secs(15);
/// A look takes at most this share of the time: one in so many.
const REST: u32 = 50;
/// The most files that are named with their fault.
const MOST_FAULTS: usize = 5;

/// The time now in milliseconds. The files need a finer clock than the seconds of the rest.
fn now_ms() -> u64 {
    u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()).unwrap_or(0)
}

/// A folder of an app that every server has, and its quota in MiB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub quota_mb: u64,
}

/// The stamp of a file in a folder that is new here, until the others were heard: whatever they have of that name is worth more. An app
/// writes its settings of a new installation into an empty folder, and they must not win over the ones of the owner by their date.
const NOT_HEARD: u64 = 1;

/// One file as the index knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Milliseconds since 1970 of the change, never lower than the change before it; [`NOT_HEARD`] at first.
    pub stamp: u64,
    /// The id of the server that saw the change.
    pub by: String,
    /// The size and the date (nanoseconds since 1970); `None` for a file that was taken away.
    pub file: Option<(u64, u64)>,
}

/// The files of one folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    /// The number of the folder ([`azrun::notes::Notes::mark`]); empty before the first look.
    pub mark: String,
    /// By path, written with percent escapes.
    pub entries: BTreeMap<String, Entry>,
}

/// What a look found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The paths that changed.
    pub changed: Vec<String>,
    /// So many files were gone at once, and are to come back from the others.
    pub lost: usize,
}

/// `PATH` as the runner names it: percent escapes, no part that leaves the folder, nothing that runs as code.
fn path_ok(path: &str) -> bool {
    let plain = |path: &str| raw::percent_decode(path).is_some_and(|plain| encode(&plain) == path && !runs_as_code(&plain) && plain.split('/').all(|part| !part.is_empty() && part != "." && part != ".."));
    path.len() <= 3 * azrun::files::MOST_PATH && !path.is_empty() && path.bytes().all(|b| b.is_ascii_graphic()) && plain(path)
}

/// Whether so many files that are gone at once are no work of an app: more than fifty, and more than a quarter.
fn too_many(gone: usize, before: usize) -> bool {
    gone > 50 && gone > before / 4
}

/// A line of an index: `STAMP BY BYTES MODIFIED PATH`, with `- -` for a file that was taken away.
fn line_of(path: &str, entry: &Entry) -> String {
    let file = entry.file.map_or_else(|| "- -".to_string(), |(size, modified)| format!("{size} {modified}"));
    format!("{} {} {file} {path}\n", entry.stamp, entry.by)
}

/// Reads a line of [`line_of`] at `now`. A change that lies more than a day ahead is none that a clock makes: it would win over every later one.
fn read_line(line: &str, now: u64) -> Option<(String, Entry)> {
    let words: Vec<&str> = line.split(' ').collect();
    let [stamp, by, size, modified, path] = words.as_slice() else { return None };
    if !path_ok(path) || by.len() != crate::records::FINGERPRINT_DIGITS || !by.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let file = if *size == "-" { None } else { Some((size.parse().ok()?, modified.parse().ok()?)) };
    let stamp = stamp.parse::<u64>().ok().filter(|stamp| *stamp <= now.saturating_add(86_400_000))?;
    Some(((*path).to_string(), Entry { stamp, by: (*by).to_string(), file }))
}

/// Reads what the runner named: the mark, and each file with its size and date.
fn read_listing(listing: &str) -> Option<(&str, BTreeMap<&str, (u64, u64)>)> {
    let (first, rest) = listing.split_once('\n')?;
    let mark = first.strip_prefix("mark ").filter(|mark| !mark.is_empty())?;
    let mut there = BTreeMap::new();
    for line in rest.lines() {
        let mut words = line.splitn(3, ' ');
        let (size, modified, path) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?, words.next()?);
        if path_ok(path) {
            there.insert(path, (size, modified));
        }
    }
    Some((mark, there))
}

impl Index {
    /// Takes what the runner named at `now` (milliseconds). `first` says that this is the first look since the start of the program: when a file
    /// changed before that is known by its own date alone.
    pub fn see(&mut self, mark: &str, there: &BTreeMap<&str, (u64, u64)>, own: &str, now: u64, first: bool) -> Seen {
        let mut seen = Seen::default();
        let new_folder = self.mark != mark;
        if new_folder {
            *self = Index { mark: mark.to_string(), entries: BTreeMap::new() };
        }
        let known = self.entries.values().filter(|entry| entry.file.is_some()).count();
        let gone: Vec<String> = self.entries.iter().filter(|(path, entry)| entry.file.is_some() && !there.contains_key(path.as_str())).map(|(path, _)| path.clone()).collect();
        if too_many(gone.len(), known) {
            seen.lost = gone.len();
            // Not known any more, so the others have something newer and give it back.
            gone.iter().for_each(|path| drop(self.entries.remove(path)));
        } else {
            for path in gone {
                if let Some(entry) = self.entries.get_mut(&path) {
                    *entry = Entry { stamp: now.max(entry.stamp.saturating_add(1)), by: own.to_string(), file: None };
                }
                seen.changed.push(path);
            }
        }
        for (path, file) in there {
            let before = self.entries.get(*path);
            if before.is_some_and(|entry| entry.file == Some(*file)) {
                continue;
            }
            let dated = if new_folder { NOT_HEARD } else if first { (file.1 / 1_000_000).min(now) } else { now };
            let stamp = dated.max(before.map_or(0, |entry| entry.stamp.saturating_add(1)));
            self.entries.insert((*path).to_string(), Entry { stamp, by: own.to_string(), file: Some(*file) });
            seen.changed.push((*path).to_string());
        }
        let old = now.saturating_sub(GONE_DAYS * 86_400_000);
        self.entries.retain(|_, entry| entry.file.is_some() || entry.stamp > old);
        seen
    }

    /// The others were heard, or there are none: what is only here counts from now on, by its date. Returns whether there was such a file.
    pub fn count_own(&mut self, own: &str, now: u64) -> bool {
        let mut any = false;
        for entry in self.entries.values_mut().filter(|entry| entry.stamp == NOT_HEARD && entry.by == own) {
            entry.stamp = entry.file.map_or(0, |(_, modified)| modified / 1_000_000).clamp(NOT_HEARD + 1, now.max(NOT_HEARD + 1));
            any = true;
        }
        any
    }

    /// Whether `entry` is a later change of `path` than the one here.
    #[must_use]
    pub fn is_later(&self, path: &str, entry: &Entry) -> bool {
        match self.entries.get(path) {
            Some(own) => (entry.stamp, &entry.by) > (own.stamp, &own.by),
            // A file that was taken away there and never was here is no work.
            None => entry.file.is_some(),
        }
    }

    /// What `theirs` has that is a later change than the one here.
    #[must_use]
    pub fn later_in(&self, theirs: &Index) -> Vec<(String, Entry)> {
        theirs.entries.iter().filter(|(path, entry)| self.is_later(path, entry)).map(|(path, entry)| (path.clone(), entry.clone())).collect()
    }

    /// The digest of the files that are there. What was taken away is left out: it is forgotten after a while, not everywhere at once.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut text = String::new();
        for (path, entry) in self.entries.iter().filter(|(_, entry)| entry.file.is_some()) {
            text.push_str(&format!("{path} {} {}\n", entry.stamp, entry.by));
        }
        hex(&Suite::DEFAULT.digest(&[b"azproxy-files", text.as_bytes()])[..16])
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\nmark {}\n", if self.mark.is_empty() { "-" } else { &self.mark });
        self.entries.iter().for_each(|(path, entry)| text.push_str(&line_of(path, entry)));
        text
    }

    /// Reads what [`Index::to_text`] wrote, at `now` (milliseconds).
    #[must_use]
    pub fn parse(text: &str, now: u64) -> Option<Index> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return None;
        }
        let mark = lines.next()?.strip_prefix("mark ")?;
        let mut index = Index { mark: if mark == "-" { String::new() } else { mark.to_string() }, entries: BTreeMap::new() };
        for line in lines {
            let (path, entry) = read_line(line, now)?;
            if index.entries.len() >= 2 * azrun::files::MOST_FILES {
                return None;
            }
            index.entries.insert(path, entry);
        }
        Some(index)
    }
}

/// The folders of one app on this server.
#[derive(Debug, Default)]
pub struct Files {
    /// The indexes by the name of the folder. Held while the runner names the files of a folder.
    folders: Mutex<BTreeMap<String, Index>>,
    state: Mutex<State>,
    /// One fetch from the others at a time, so that a file that is fetched is not taken for a change of the app by a look between.
    working: Mutex<()>,
}

#[derive(Debug, Default)]
struct State {
    /// When the last look ended, and how long it took.
    looked: Option<(Instant, Duration)>,
    compared: Option<Instant>,
    /// Whether the files of another server came once, or this server had some when it started.
    ready: bool,
    /// The files that could not be taken, with the reason.
    faults: BTreeMap<String, String>,
    trouble: String,
    /// When the server with this id is asked again after a fetch that failed, and how often it failed.
    later: BTreeMap<String, (Instant, u32)>,
}

fn index_file(store: &Store, app: &str, folder: &str) -> PathBuf {
    store.room_root().join("files").join(format!("{app}.{folder}.txt"))
}

/// What is on its way: written down before a file is replaced, so that a program that ends between the two does not take it for a change
/// of the app.
fn coming_file(store: &Store, app: &str, folder: &str) -> PathBuf {
    store.room_root().join("files").join(format!("{app}.{folder}.coming"))
}

impl Files {
    /// Whether the app may start here: this server had its files when it started, or has taken the ones of another server.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        lock(&self.state).ready
    }

    /// The others were heard, or nobody else is there to have files.
    pub fn set_ready(&self, hub: &Hub, app: &str) {
        let mut held = lock(&self.folders);
        for (folder, index) in held.iter_mut() {
            if index.count_own(hub.own(), now_ms()) {
                if let Err(why) = Files::save(hub, app, folder, index) {
                    lock(&self.state).trouble = why;
                }
            }
        }
        drop(held);
        lock(&self.state).ready = true;
    }

    /// What a person has to know.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let state = lock(&self.state);
        let faults = state.faults.iter().take(MOST_FAULTS).map(|(path, why)| format!("the file {path} does not get here: {why}"));
        let more = state.faults.len().saturating_sub(MOST_FAULTS);
        let more = (more > 0).then(|| format!("{more} more files do not get here"));
        (!state.trouble.is_empty()).then(|| state.trouble.clone()).into_iter().chain(faults).chain(more).collect()
    }

    /// The files that are here, for the status.
    #[must_use]
    pub fn count(&self) -> usize {
        lock(&self.folders).values().map(|index| index.entries.values().filter(|entry| entry.file.is_some()).count()).sum()
    }

    /// Reads the index of a folder, with what was on its way when the program ended.
    fn load(hub: &Hub, app: &str, folder: &str, there: &BTreeMap<&str, (u64, u64)>) -> Index {
        let read = |file: PathBuf| perm::read_capped(&file, MOST_INDEX as u64).ok().and_then(|bytes| String::from_utf8(bytes).ok());
        let now = now_ms();
        let mut index = read(index_file(hub.store(), app, folder)).and_then(|text| Index::parse(&text, now)).unwrap_or_default();
        for line in read(coming_file(hub.store(), app, folder)).unwrap_or_default().lines() {
            let Some((path, entry)) = read_line(line, now) else { continue };
            if there.get(path.as_str()).copied() == entry.file && index.is_later(&path, &entry) {
                index.entries.insert(path, entry);
            }
        }
        index
    }

    fn save(hub: &Hub, app: &str, folder: &str, index: &Index) -> Result<(), String> {
        let file = index_file(hub.store(), app, folder);
        let made = file.parent().map_or(Ok(()), perm::make_private_dir).and_then(|()| perm::write_file(&file, index.to_text().as_bytes(), 0o600, true));
        made.map_err(|failure| failure.message)?;
        let _ = std::fs::remove_file(coming_file(hub.store(), app, folder));
        Ok(())
    }

    /// Looks at the folders of `app`. Returns what changed, for each folder.
    ///
    /// # Errors
    ///
    /// The sentence of the runner or of the disk. Nothing counts as changed then.
    fn look(&self, hub: &Hub, app: &str, folders: &[Folder]) -> Result<BTreeMap<String, Vec<String>>, String> {
        let started = Instant::now();
        let mut found = BTreeMap::new();
        let mut held = lock(&self.folders);
        for folder in folders {
            // Asked under the lock: two looks at the same moment would take each other's changes for their own.
            let reply = client::call(hub.runner().socket(), "GET", &format!("/v1/files?site={app}&folder={}", folder.name), &[hub.runner().header()], &[], CALL_TIME)?;
            if reply.status != 200 {
                return Err(format!("the files of {} cannot be read: {}", folder.name, reply.text().trim()));
            }
            let text = reply.text();
            let (mark, there) = read_listing(&text).ok_or_else(|| format!("the runner names the files of {} in a way that is not known", folder.name))?;
            let first = !held.contains_key(&folder.name);
            let index = held.entry(folder.name.clone()).or_insert_with(|| Files::load(hub, app, &folder.name, &there));
            let had = index.mark == mark && !index.entries.is_empty();
            let seen = index.see(mark, &there, hub.own(), now_ms(), first);
            if first || !seen.changed.is_empty() || seen.lost > 0 {
                Files::save(hub, app, &folder.name, index)?;
            }
            let mut state = lock(&self.state);
            state.ready |= first && had;
            if seen.lost > 0 {
                state.trouble = format!("{} files of the folder {} were gone at once: they come back from the other servers, and nothing is taken away there", seen.lost, folder.name);
            }
            drop(state);
            if !seen.changed.is_empty() {
                found.insert(folder.name.clone(), seen.changed);
            }
        }
        held.retain(|name, _| folders.iter().any(|folder| folder.name == *name));
        lock(&self.state).looked = Some((Instant::now(), started.elapsed()));
        Ok(found)
    }

    /// The app ran a request that wrote, or a job did: what is new here goes to the others before this returns, for [`WRITE_TIME`] at most.
    pub fn after_write(&self, hub: &Arc<Hub>, app: &str, folders: &[Folder]) {
        let changed = match self.look(hub, app, folders) {
            Ok(changed) => changed,
            Err(why) => return self.trouble(&why),
        };
        if changed.is_empty() {
            return;
        }
        let word = {
            let held = lock(&self.folders);
            let lines: Vec<String> = changed.iter().flat_map(|(folder, paths)| paths.iter().filter_map(|path| Some(format!("{folder} {}", line_of(path, held.get(folder)?.entries.get(path)?)))).collect::<Vec<_>>()).collect();
            if lines.len() > MOST_TOLD { format!("files {app}\nall\n") } else { format!("files {app}\n{}", lines.concat()) }
        };
        let told: Vec<Arc<Peer>> = hub.partners(app).into_iter().filter(|_| hub.is_shared(app)).filter(|peer| peer.is_up() && !peer.is_doubtful() && peer.report().is_some_and(|report| report.runner.is_some() && report.site(app).is_some())).collect();
        let tell = |peer: &Arc<Peer>| {
            // drop: one that does not take them now finds them at its next comparison
            crate::fault::hold(&azlin_contain::Wall::new(), "the word of one change", || drop(peer.ask(&word, 1024, WRITE_TIME)));
        };
        thread::scope(|scope| {
            for (at, peer) in told.iter().enumerate().skip(1) {
                if thread::Builder::new().name("azproxy-files".to_string()).spawn_scoped(scope, move || tell(peer)).is_err() {
                    told[at..].iter().for_each(tell);
                    break;
                }
            }
            told.first().into_iter().for_each(tell);
        });
    }

    /// Another server says what is new there: it is fetched before this returns.
    pub fn heard(&self, hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, folders: &[Folder], text: &str) -> Result<usize, String> {
        if text.lines().next() == Some("all") {
            return self.pull(hub, peer, app, folders);
        }
        let now = now_ms();
        let mut work: BTreeMap<&str, Vec<(String, Entry)>> = BTreeMap::new();
        for line in text.lines() {
            let Some((folder, line)) = line.split_once(' ') else { continue };
            let (Some(folder), Some(change)) = (folders.iter().find(|have| have.name == folder), read_line(line, now)) else { continue };
            work.entry(&folder.name).or_default().push(change);
        }
        let _one = lock(&self.working);
        // What the app wrote here since the last look is in the index before anything is replaced.
        let own = self.look(hub, app, folders)?;
        let mut count = 0;
        for folder in folders {
            count += self.take(hub, peer, app, folder, work.remove(folder.name.as_str()).unwrap_or_default());
        }
        drop(own);
        Ok(count)
    }

    /// Takes the later files of `peer`. Returns how many files changed here.
    ///
    /// # Errors
    ///
    /// A sentence when its index cannot be read. A file that cannot be taken is named in [`Files::problems`], and the others come.
    pub fn pull(&self, hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, folders: &[Folder]) -> Result<usize, String> {
        let _one = lock(&self.working);
        self.look(hub, app, folders)?;
        let mut count = 0;
        for folder in folders {
            let (word, body) = peer.ask(&format!("files-index {app} {}", folder.name), MOST_INDEX, CALL_TIME).map_err(|error| format!("{}: {error}", peer.name))?;
            if word != "ok" {
                return Err(format!("{} does not name its files", peer.name));
            }
            let index = Index::parse(&String::from_utf8_lossy(&body), now_ms()).ok_or_else(|| format!("the list of the files of {} cannot be read", peer.name))?;
            let work = lock(&self.folders).get(&folder.name).map(|own| own.later_in(&index)).unwrap_or_default();
            count += self.take(hub, peer, app, folder, work);
        }
        self.set_ready(hub, app);
        lock(&self.state).trouble.clear();
        Ok(count)
    }

    fn trouble(&self, why: &str) {
        lock(&self.state).trouble = why.to_string();
    }

    /// Fetches or puts away the files `work` of a folder, a few at a time, and returns how many are done. The caller holds `working`.
    fn take(&self, hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, folder: &Folder, work: Vec<(String, Entry)>) -> usize {
        let work: Vec<(String, Entry, Option<(u64, u64)>)> = {
            let held = lock(&self.folders);
            let Some(index) = held.get(&folder.name) else { return 0 };
            work.into_iter().filter(|(path, entry)| index.is_later(path, entry)).map(|(path, entry)| { let was = index.entries.get(&path).and_then(|own| own.file); (path, entry, was) }).collect()
        };
        if work.is_empty() {
            return 0;
        }
        let coming: String = work.iter().map(|(path, entry, _)| line_of(path, entry)).collect();
        let file = coming_file(hub.store(), app, &folder.name);
        if let Err(failure) = file.parent().map_or(Ok(()), perm::make_private_dir).and_then(|()| perm::write_file(&file, coming.as_bytes(), 0o600, true)) {
            self.trouble(&format!("nothing is taken from {}: {}", peer.name, failure.message));
            return 0;
        }
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let fetch_some = || {
            while let Some((path, entry, was)) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                // The same bytes under another stamp: only the index is behind.
                let same = entry.file == *was;
                let result = match entry.file {
                    _ if peer.is_gone() => Err(format!("{} is no server of the network any more", peer.name)),
                    _ if same => Ok(()),
                    Some(file) => fetch(hub, peer, app, folder, path, file, *was),
                    None => remove(hub, app, folder, path, *was),
                };
                match result {
                    Ok(()) => {
                        if let Some(index) = lock(&self.folders).get_mut(&folder.name) {
                            index.entries.insert(path.clone(), entry.clone());
                        }
                        lock(&self.state).faults.remove(path);
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(why) => drop(lock(&self.state).faults.insert(path.clone(), why)),
                }
            }
        };
        // What one of them has a fault with is found missing at the next comparison.
        let held = || crate::fault::hold(&azlin_contain::Wall::new(), "a part of the copies of files", fetch_some);
        thread::scope(|scope| {
            for _ in 1..FETCHES.min(work.len()) {
                // drop: a system that gives no thread makes it slower, not impossible: this one works in any case.
                let _ = thread::Builder::new().name("azproxy-files".to_string()).spawn_scoped(scope, held);
            }
            held();
        });
        if let Some(index) = lock(&self.folders).get(&folder.name) {
            if let Err(why) = Files::save(hub, app, &folder.name, index) {
                self.trouble(&why);
            }
        }
        done.into_inner()
    }

    #[cfg(test)]
    pub fn seen(&self, hub: &Hub, app: &str, folders: &[Folder]) {
        self.look(hub, app, folders).unwrap();
    }

    /// The next tick looks and compares whatever the time is.
    #[cfg(test)]
    pub fn hurry(&self) {
        let mut state = lock(&self.state);
        (state.looked, state.compared) = (None, None);
        state.later.clear();
    }

    /// Whether it is time for a look. One that takes long is made less often.
    fn look_is_due(&self) -> bool {
        lock(&self.state).looked.is_none_or(|(at, took)| at.elapsed() >= LOOK_EVERY.max(took * REST))
    }

    /// Looks, tells and compares when it is time for it: the work of the thread of the files, once a second.
    pub fn tick(&self, hub: &Arc<Hub>, app: &str, folders: &[Folder]) {
        if self.look_is_due() {
            self.after_write(hub, app, folders);
        }
        let due = {
            let mut state = lock(&self.state);
            let due = !state.ready || state.compared.is_none_or(|at| at.elapsed() >= COMPARE_EVERY);
            if due {
                state.compared = Some(Instant::now());
            }
            due
        };
        if !due {
            return;
        }
        let partners = hub.partners(app);
        // A server without a runner, or without the site, has no files of it.
        let with_files: Vec<&Arc<Peer>> = partners.iter().filter(|peer| peer.is_up() && peer.report().is_some_and(|report| report.runner.is_some() && report.site(app).is_some())).collect();
        if with_files.is_empty() && !self.is_ready() && partners.iter().all(|peer| peer.is_known()) {
            self.set_ready(hub, app);
        }
        for peer in with_files {
            if lock(&self.state).later.get(&peer.id).is_some_and(|(at, _)| *at > Instant::now()) {
                continue;
            }
            let ours = self.digests(folders);
            let theirs = peer.ask(&format!("files-digest {app}"), 64 * 1024, CALL_TIME);
            let result = match theirs {
                Ok((word, body)) if word == "ok" => {
                    if ours.as_deref() == Some(String::from_utf8_lossy(&body).as_ref()) {
                        self.set_ready(hub, app);
                        Ok(0)
                    } else {
                        self.pull(hub, peer, app, folders)
                    }
                }
                // One that has not looked yet.
                Ok(_) => Ok(0),
                Err(error) => Err(format!("{}: {error}", peer.name)),
            };
            let mut state = lock(&self.state);
            let failed = result.is_err() || !state.faults.is_empty();
            if failed {
                // After 15 seconds, then twice as long each time, ten minutes at most.
                let tries = state.later.get(&peer.id).map_or(0, |(_, tries)| *tries);
                let wait = (COMPARE_EVERY * 2u32.saturating_pow(tries.min(6))).min(Duration::from_secs(600));
                state.later.insert(peer.id.clone(), (Instant::now() + wait, tries + 1));
            } else {
                state.later.remove(&peer.id);
            }
            if let Err(why) = result {
                state.trouble = why;
            }
        }
    }

    /// The digest of each folder in a line, once all of them were looked at.
    #[must_use]
    pub fn digests(&self, folders: &[Folder]) -> Option<String> {
        let held = lock(&self.folders);
        folders.iter().map(|folder| Some(format!("{} {}\n", folder.name, held.get(&folder.name)?.digest()))).collect()
    }

    /// The index of a folder for another server.
    #[must_use]
    pub fn index_text(&self, folder: &str) -> Option<String> {
        lock(&self.folders).get(folder).map(Index::to_text)
    }
}

fn was_word(was: Option<(u64, u64)>) -> String {
    was.map_or_else(|| "none".to_string(), |(size, modified)| format!("{size}-{modified}"))
}

/// What the runner says about a call that it did not do.
fn refusal(reply: &str) -> String {
    serde_json::from_str::<serde_json::Value>(reply).ok().and_then(|value| value["error"].as_str().map(str::to_string)).unwrap_or_else(|| reply.trim().to_string())
}

fn remove(hub: &Hub, app: &str, folder: &Folder, path: &str, was: Option<(u64, u64)>) -> Result<(), String> {
    let reply = client::call(hub.runner().socket(), "DELETE", &format!("/v1/file?site={app}&folder={}&path={path}&quota={}&was={}", folder.name, folder.quota_mb, was_word(was)), &[hub.runner().header()], &[], CALL_TIME)?;
    if reply.status == 200 { Ok(()) } else { Err(refusal(&reply.text())) }
}

/// Fetches one file from `peer` and hands it to the runner of this server as it comes.
fn fetch(hub: &Hub, peer: &Arc<Peer>, app: &str, folder: &Folder, path: &str, (size, modified): (u64, u64), was: Option<(u64, u64)>) -> Result<(), String> {
    let text = |error: io::Error| error.to_string();
    let lost = |fault: Fault| fault.to_string();
    let mut lease = peer.lease(false).map_err(|why| why.to_string())?;
    let link = lease.link().map_err(lost)?;
    link.send(Kind::Ask, format!("file {app} {} {path}", folder.name).as_bytes(), Instant::now() + CALL_TIME).map_err(lost)?;
    let (_, first) = link.receive(Instant::now() + CALL_TIME).map_err(lost)?;
    if first != format!("file {size} {modified}").as_bytes() {
        return Err("it changed again on the other server".to_string());
    }
    let mut runner = UnixStream::connect(hub.runner().socket()).map_err(text)?;
    runner.set_read_timeout(Some(CALL_TIME)).map_err(text)?;
    runner.set_write_timeout(Some(CALL_TIME)).map_err(text)?;
    let (name, network) = hub.runner().header();
    let call = format!("/v1/file?site={app}&folder={}&path={path}&modified={modified}&quota={}&was={}", folder.name, folder.quota_mb, was_word(was));
    runner.write_all(format!("PUT {call} HTTP/1.1\r\nHost: azrun\r\n{name}: {network}\r\nConnection: close\r\nContent-Length: {size}\r\n\r\n").as_bytes()).map_err(text)?;
    let mut left = size;
    // A runner that refuses the file says why and closes: its words are worth more than the broken pipe.
    let mut sent = Ok(());
    loop {
        match link.receive(Instant::now() + CALL_TIME).map_err(lost)? {
            (Kind::Data, piece) if piece.len() as u64 <= left => {
                left -= piece.len() as u64;
                if sent.is_ok() {
                    sent = runner.write_all(&piece);
                }
            }
            (Kind::End, _) if left == 0 => break,
            _ => return Err("it did not come whole".to_string()),
        }
    }
    lease.done();
    let mut reader = BufReader::new(runner);
    let answer = raw::read_answer(&mut reader, 16 * 1024).map_err(|error| sent.err().map_or_else(|| format!("the runner gave no answer: {error:?}"), |error| error.to_string()))?;
    if answer.status == 200 {
        return Ok(());
    }
    let mut why = String::new();
    let _ = reader.take(4096).read_to_string(&mut why);
    Err(refusal(&why))
}

/// Sends a file of this server over a link: `file SIZE MODIFIED` and its bytes.
///
/// # Errors
///
/// The error of the link. A file that is not there is an answer that says so.
pub(super) fn send(hub: &Hub, asker: &mut Asker, app: &str, folder: &str, path: &str) -> Result<(), Fault> {
    let opened = path_ok(path).then(|| open(hub, app, folder, path)).flatten();
    let Some((size, modified, mut reader)) = opened else {
        return asker.say("none", b"", "");
    };
    asker.send(Kind::Reply, format!("file {size} {modified}").as_bytes())?;
    let mut buffer = vec![0u8; PIECE];
    let mut left = size;
    while left > 0 {
        let want = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        // A file that ends early breaks the link, so the other side does not take a part for the whole.
        match reader.read(&mut buffer[..want])? {
            0 => return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
            count => {
                asker.send(Kind::Data, &buffer[..count])?;
                left -= count as u64;
            }
        }
    }
    asker.send(Kind::End, b"")
}

fn open(hub: &Hub, app: &str, folder: &str, path: &str) -> Option<(u64, u64, BufReader<UnixStream>)> {
    let mut stream = UnixStream::connect(hub.runner().socket()).ok()?;
    stream.set_read_timeout(Some(CALL_TIME)).ok()?;
    let (name, network) = hub.runner().header();
    stream.write_all(format!("GET /v1/file?site={app}&folder={folder}&path={path} HTTP/1.1\r\nHost: azrun\r\n{name}: {network}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut reader = BufReader::new(stream);
    let answer = raw::read_answer(&mut reader, 16 * 1024).ok().filter(|answer| answer.status == 200)?;
    Some((answer.header("Content-Length")?.parse().ok()?, answer.header("X-Modified")?.parse().ok()?, reader))
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
