//! The files that an app keeps (the uploads of WordPress), the same on every server that runs it.
//!
//! Each server keeps an index of the persistent folders of its apps: for each file its size, its date, when it changed as the servers
//! count it (`stamp`), and which server saw the change. A look at the folder ([`Index::see`]) finds what the app changed since the last
//! one. Servers compare the digests of their indexes, and the one that has older files takes the index and the files of the other.
//!
//! - **Who wins:** the later change, by `stamp` and then by the id of the server. A file that is taken away counts as a change too, and is
//!   remembered for [`GONE_DAYS`]. The first look at a folder dates each file by its own date, so two servers that were filled apart
//!   end with the files of both, and of two files of one name with the newer one. The other one is gone.
//! - **While files are on their way** the server that waits for them is `behind`: requests go to one that has them
//!   ([`super::choose::Fit::Behind`]).
//! - **Not covered:** a folder that is `exclusive` (a database file: the app runs on one server then), one whose files a preview starts
//!   without (`preview = "empty"`: a cache, backups), one per version, links, empty folders, and a file whose server went away before
//!   another one had it.

use std::{
    collections::BTreeMap,
    io::{self, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use azlin_sdt::{text::hex, Suite};
use azrun::{client, files::encode, http as raw};

use super::{
    channel::{Channel, Kind, PIECE},
    hub::Hub,
    peer::{lock, Peer},
};

/// The first line of an index.
static HEADER: &str = "azproxy-files 1";
/// The most bytes of an index: about 200,000 files.
pub const MOST_INDEX: usize = 48 * 1024 * 1024;
/// The days a file that was taken away is remembered.
const GONE_DAYS: u64 = 30;
/// The files that are fetched at the same moment.
const FETCHES: usize = 8;
const CALL_TIME: Duration = Duration::from_secs(60);

/// One file as the index knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Milliseconds since 1970 of the change, never lower than the change before it.
    pub stamp: u64,
    /// The id of the server that saw the change.
    pub by: String,
    /// The size and the date (nanoseconds since 1970); `None` for a file that was taken away.
    pub file: Option<(u64, u64)>,
}

/// The files of one folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    /// By path, written with percent escapes.
    pub entries: BTreeMap<String, Entry>,
    /// Whether the folder was looked at before: the first look dates each file by itself.
    pub seen: bool,
}

/// `PATH` as the runner names it: percent escapes, no part that leaves the folder.
fn path_ok(path: &str) -> bool {
    path.len() <= 3 * azrun::files::MOST_PATH && !path.is_empty() && path.bytes().all(|b| b.is_ascii_graphic()) && raw::percent_decode(path).is_some_and(|plain| encode(&plain) == path && plain.split('/').all(|part| !part.is_empty() && part != "." && part != ".."))
}

impl Index {
    /// Takes the files the runner named (`BYTES MODIFIED PATH` in each line) at `now` (milliseconds). Returns whether something changed.
    pub fn see(&mut self, listing: &str, own: &str, now: u64) -> bool {
        let mut changed = false;
        let mut there: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        for line in listing.lines() {
            let mut words = line.splitn(3, ' ');
            let (Some(Ok(size)), Some(Ok(modified)), Some(path)) = (words.next().map(str::parse), words.next().map(str::parse), words.next()) else { continue };
            if path_ok(path) {
                there.insert(path, (size, modified));
            }
        }
        for (path, file) in &there {
            let before = self.entries.get(*path);
            if before.is_some_and(|entry| entry.file == Some(*file)) {
                continue;
            }
            let stamp = if self.seen { now.max(before.map_or(0, |entry| entry.stamp.saturating_add(1))) } else { (file.1 / 1_000_000).min(now) };
            self.entries.insert((*path).to_string(), Entry { stamp, by: own.to_string(), file: Some(*file) });
            changed = true;
        }
        for (path, entry) in &mut self.entries {
            if entry.file.is_some() && !there.contains_key(path.as_str()) {
                *entry = Entry { stamp: now.max(entry.stamp.saturating_add(1)), by: own.to_string(), file: None };
                changed = true;
            }
        }
        let old = now.saturating_sub(GONE_DAYS * 86_400_000);
        self.entries.retain(|_, entry| entry.file.is_some() || entry.stamp > old);
        self.seen = true;
        changed
    }

    /// What `theirs` has that is a later change than the one here.
    #[must_use]
    pub fn later_in(&self, theirs: &Index) -> Vec<(String, Entry)> {
        let later = |path: &String, entry: &Entry| match self.entries.get(path) {
            Some(own) => (entry.stamp, &entry.by) > (own.stamp, &own.by),
            // A file that was taken away there and never was here is no work.
            None => entry.file.is_some(),
        };
        theirs.entries.iter().filter(|(path, entry)| later(path, entry)).map(|(path, entry)| (path.clone(), entry.clone())).collect()
    }

    /// The digest of the files that are there. What was taken away is left out: it is forgotten after a while, not everywhere at once.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut text = String::new();
        for (path, entry) in self.entries.iter().filter(|(_, entry)| entry.file.is_some()) {
            text.push_str(&format!("{path} {} {}\n", entry.stamp, entry.by));
        }
        Suite::DEFAULT.digest(&[text.as_bytes()])
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        for (path, entry) in &self.entries {
            let file = entry.file.map_or_else(|| "- -".to_string(), |(size, modified)| format!("{size} {modified}"));
            text.push_str(&format!("{} {} {file} {path}\n", entry.stamp, entry.by));
        }
        text
    }

    /// Reads what [`Index::to_text`] wrote, at `now` (milliseconds). A change that lies more than a day ahead is none that a clock makes: it
    /// would win over every later one, so the index is refused.
    #[must_use]
    pub fn parse(text: &str, now: u64) -> Option<Index> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return None;
        }
        let mut index = Index { seen: true, ..Index::default() };
        for line in lines {
            let words: Vec<&str> = line.split(' ').collect();
            let [stamp, by, size, modified, path] = words.as_slice() else { return None };
            if !path_ok(path) || by.len() != crate::records::FINGERPRINT_DIGITS || index.entries.len() >= 2 * azrun::files::MOST_FILES {
                return None;
            }
            let file = if *size == "-" { None } else { Some((size.parse().ok()?, modified.parse().ok()?)) };
            let stamp = stamp.parse::<u64>().ok().filter(|stamp| *stamp <= now.saturating_add(86_400_000))?;
            index.entries.insert((*path).to_string(), Entry { stamp, by: (*by).to_string(), file });
        }
        Some(index)
    }
}

/// The digest of all folders of an app, as a report carries it.
#[must_use]
pub fn joined(folders: &BTreeMap<String, Index>) -> [u8; 16] {
    let mut text = String::new();
    for (name, index) in folders {
        text.push_str(&format!("{name} {}\n", hex(&index.digest())));
    }
    let digest = Suite::DEFAULT.digest(&[b"azproxy-files", text.as_bytes()]);
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// The folders of one app on this server.
#[derive(Debug, Default)]
pub struct Folders {
    /// The indexes. Held while the runner names the files of a folder, so that a file that is fetched meanwhile is not taken for a change
    /// of the app.
    folders: Mutex<BTreeMap<String, Index>>,
    /// What a request asks about: held for a moment only.
    known: Mutex<Known>,
    /// One fetch from the others at a time.
    pulling: Mutex<()>,
}

#[derive(Debug, Default)]
struct Known {
    digest: Option<[u8; 16]>,
    /// The digest of each other server whose files are all here or were overtaken by later changes.
    merged: BTreeMap<String, [u8; 16]>,
    looked: Option<(Instant, Duration)>,
    problem: String,
}

fn index_file(root: &Path, app: &str, folder: &str) -> PathBuf {
    root.join("sites").join(app).join("state").join(format!("files-{folder}.txt"))
}

impl Folders {
    /// The digest of the files here, once they were looked at.
    #[must_use]
    pub fn digest(&self) -> Option<[u8; 16]> {
        lock(&self.known).digest
    }

    #[must_use]
    pub fn problem(&self) -> String {
        lock(&self.known).problem.clone()
    }

    /// Whether the files of the server `id`, whose digest is `theirs`, are later than the ones here.
    #[must_use]
    pub fn is_behind(&self, id: &str, theirs: Option<[u8; 16]>) -> bool {
        let state = lock(&self.known);
        theirs.is_some_and(|theirs| state.digest != Some(theirs) && state.merged.get(id) != Some(&theirs))
    }

    /// Whether a look now would be one too many: the last one is not ten times as long ago as it took.
    #[must_use]
    pub fn looked_just_now(&self) -> bool {
        lock(&self.known).looked.is_some_and(|(at, took)| at.elapsed() < (took * 10).max(Duration::from_millis(250)))
    }

    #[must_use]
    pub fn index(&self, folder: &str) -> Option<Index> {
        lock(&self.folders).get(folder).cloned()
    }

    /// Looks at the folders `names` of `app`. Returns whether a file changed since the last look.
    ///
    /// # Errors
    ///
    /// The sentence of the runner.
    pub fn look(&self, hub: &Hub, app: &str, names: &[String]) -> Result<bool, String> {
        if names.is_empty() {
            return Ok(false);
        }
        let started = Instant::now();
        let mut folders = lock(&self.folders);
        let mut changed = false;
        for name in names {
            // Asked under the lock: two looks at the same moment would take each other's changes for their own.
            let reply = client::call(hub.runner(), "GET", &format!("/v1/files?site={app}&folder={name}"), &[], &[], CALL_TIME)?;
            if reply.status != 200 {
                return Err(reply.text().trim().to_string());
            }
            let file = index_file(hub.store_root(), app, name);
            let index = folders.entry(name.clone()).or_insert_with(|| perm::read_capped(&file, MOST_INDEX as u64).ok().and_then(|bytes| Index::parse(&String::from_utf8_lossy(&bytes), hub.now().saturating_mul(1000))).unwrap_or_default());
            if index.see(&reply.text(), hub.own(), hub.now().saturating_mul(1000)) {
                changed = true;
                let _ = perm::write_file(&file, index.to_text().as_bytes(), 0o600, true);
            }
        }
        folders.retain(|name, _| names.contains(name));
        let digest = joined(&folders);
        let mut state = lock(&self.known);
        // The first look after a start finds nothing new and still has something to say.
        let first = state.digest.replace(digest).is_none();
        state.looked = Some((Instant::now(), started.elapsed()));
        Ok(changed && !first)
    }

    /// Takes the later files of `peer`, whose digest is `theirs`. Returns how many files changed here.
    ///
    /// # Errors
    ///
    /// The first thing that failed; what came before it is here, and the next try goes on from there.
    pub fn pull(&self, hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, names: &[String], theirs: [u8; 16]) -> Result<usize, String> {
        let _one = lock(&self.pulling);
        if !self.is_behind(&peer.id, Some(theirs)) {
            return Ok(0);
        }
        // What the app wrote here since the last look is in the index before anything is replaced.
        self.look(hub, app, names)?;
        let mut count = 0usize;
        for name in names {
            let (word, body) = peer.ask(hub.key(), &format!("index {app} {name}"), MOST_INDEX, CALL_TIME).map_err(|error| format!("{}: {error}", peer.name))?;
            if word != "ok" {
                return Err(format!("{} has no folder {name} for {app}", peer.name));
            }
            let index = Index::parse(&String::from_utf8_lossy(&body), hub.now().saturating_mul(1000)).ok_or_else(|| format!("the index of {} cannot be read", peer.name))?;
            let work = self.index(name).unwrap_or_default().later_in(&index);
            count += work.len();
            self.take(hub, peer, app, name, &work)?;
        }
        let digest = joined(&lock(&self.folders));
        let mut state = lock(&self.known);
        state.digest = Some(digest);
        state.merged.insert(peer.id.clone(), theirs);
        state.problem.clear();
        Ok(count)
    }

    pub fn trouble(&self, why: &str) {
        lock(&self.known).problem = why.to_string();
    }

    /// Fetches or takes away the files `work` of a folder, a few at a time.
    fn take(&self, hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, folder: &str, work: &[(String, Entry)]) -> Result<(), String> {
        let next = AtomicUsize::new(0);
        let failed: Mutex<Option<String>> = Mutex::new(None);
        let fetch_some = || {
            while let Some((path, entry)) = work.get(next.fetch_add(1, Ordering::Relaxed)) {
                if lock(&failed).is_some() {
                    return;
                }
                let done = match entry.file {
                    // A server that was taken off the list says nothing any more, not even that a file is gone.
                    _ if peer.is_gone() => Err(format!("{} is no server of the network any more", peer.name)),
                    Some(file) => fetch(hub, peer, app, folder, path, file),
                    None => remove(hub, app, folder, path),
                };
                match done {
                    Ok(()) => {
                        if let Some(index) = lock(&self.folders).get_mut(folder) {
                            index.entries.insert(path.clone(), entry.clone());
                        }
                    }
                    Err(why) => {
                        lock(&failed).get_or_insert(format!("{path}: {why}"));
                        return;
                    }
                }
            }
        };
        thread::scope(|scope| {
            for _ in 1..FETCHES.min(work.len()) {
                // A system that gives no thread makes it slower, not impossible: this one works in any case.
                let _ = thread::Builder::new().name("azproxy-files".to_string()).spawn_scoped(scope, fetch_some);
            }
            fetch_some();
        });
        if let Some(index) = lock(&self.folders).get(folder).filter(|_| !work.is_empty()) {
            let _ = perm::write_file(&index_file(hub.store_root(), app, folder), index.to_text().as_bytes(), 0o600, true);
        }
        let failed = lock(&failed).take();
        failed.map_or(Ok(()), Err)
    }
}

fn remove(hub: &Hub, app: &str, folder: &str, path: &str) -> Result<(), String> {
    let reply = client::call(hub.runner(), "DELETE", &format!("/v1/file?site={app}&folder={folder}&path={path}"), &[], &[], CALL_TIME)?;
    if reply.status == 200 { Ok(()) } else { Err(reply.text().trim().to_string()) }
}

/// Fetches one file from `peer` and hands it to the runner of this server as it comes.
fn fetch(hub: &Hub, peer: &Arc<Peer>, app: &str, folder: &str, path: &str, (size, modified): (u64, u64)) -> Result<(), String> {
    let text = |error: io::Error| error.to_string();
    let mut lease = peer.lease(hub.key(), false).map_err(|why| why.words().to_string())?;
    let channel = lease.channel().map_err(text)?;
    channel.set_write_time(CALL_TIME).map_err(text)?;
    channel.send(Kind::Ask, format!("file {app} {folder} {path}").as_bytes()).map_err(text)?;
    let (_, first) = channel.receive(Instant::now() + CALL_TIME).map_err(text)?;
    if first != format!("file {size} {modified}").as_bytes() {
        return Err("it changed again on the other server".to_string());
    }
    let mut runner = UnixStream::connect(hub.runner()).map_err(text)?;
    runner.set_read_timeout(Some(CALL_TIME)).map_err(text)?;
    runner.set_write_timeout(Some(CALL_TIME)).map_err(text)?;
    runner.write_all(format!("PUT /v1/file?site={app}&folder={folder}&path={path}&modified={modified} HTTP/1.1\r\nHost: azrun\r\nConnection: close\r\nContent-Length: {size}\r\n\r\n").as_bytes()).map_err(text)?;
    let mut left = size;
    loop {
        match channel.receive(Instant::now() + CALL_TIME).map_err(text)? {
            (Kind::Data, piece) if piece.len() as u64 <= left => {
                left -= piece.len() as u64;
                runner.write_all(&piece).map_err(text)?;
            }
            (Kind::End, _) if left == 0 => break,
            _ => return Err("it did not come whole".to_string()),
        }
    }
    lease.done();
    let mut reader = BufReader::new(runner);
    let answer = raw::read_answer(&mut reader, 16 * 1024).map_err(|error| format!("the runner gave no answer: {error:?}"))?;
    if answer.status == 200 {
        return Ok(());
    }
    let mut why = String::new();
    let _ = reader.take(4096).read_to_string(&mut why);
    Err(why.trim().to_string())
}

/// Sends a file of this server over a link: `file SIZE MODIFIED` and its bytes.
///
/// # Errors
///
/// The error of the link. A file that is not there is an answer that says so.
pub fn send(hub: &Hub, channel: &mut Channel, app: &str, folder: &str, path: &str) -> io::Result<()> {
    let opened = path_ok(path).then(|| open(hub, app, folder, path)).flatten();
    let Some((size, modified, mut reader)) = opened else {
        channel.send(Kind::Reply, b"none")?;
        return channel.send(Kind::End, b"");
    };
    channel.send(Kind::Reply, format!("file {size} {modified}").as_bytes())?;
    let mut buffer = vec![0u8; PIECE];
    let mut left = size;
    while left > 0 {
        let want = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        // A file that ends early breaks the link, so the other side does not take a part for the whole.
        match reader.read(&mut buffer[..want])? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            count => {
                channel.send(Kind::Data, &buffer[..count])?;
                left -= count as u64;
            }
        }
    }
    channel.send(Kind::End, b"")
}

fn open(hub: &Hub, app: &str, folder: &str, path: &str) -> Option<(u64, u64, BufReader<UnixStream>)> {
    let mut stream = UnixStream::connect(hub.runner()).ok()?;
    stream.set_read_timeout(Some(CALL_TIME)).ok()?;
    stream.write_all(format!("GET /v1/file?site={app}&folder={folder}&path={path} HTTP/1.1\r\nHost: azrun\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut reader = BufReader::new(stream);
    let answer = raw::read_answer(&mut reader, 16 * 1024).ok().filter(|answer| answer.status == 200)?;
    Some((answer.header("Content-Length")?.parse().ok()?, answer.header("X-Modified")?.parse().ok()?, reader))
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
