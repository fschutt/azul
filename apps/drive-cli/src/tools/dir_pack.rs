//! The content of a folder backup. [`PackSource`] gives the content of file after file as one stream,
//! cut into packs of [`PACK_BYTES`], and writes into each entry where its content went. [`replay`]
//! goes the other way: it reads the packs of a list, gives every file its content and compares the
//! SHA-256.
//!
//! A file is read once. One that cannot be read becomes an [`Kind::Unread`] entry, one that changes
//! while it is read is kept as it was read and marked: a backup of a busy folder does not stop.

use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use azlin_drop::{handover::to_hex, suite::Sha256Stream, DropSecret};
use azul_storage::{
    verbs::{stream::get_stream, Control, OpsErrorKind},
    Drive,
};

use super::{
    dir_list::{Entry, Kind, Listing, Name},
    dir_scan::{describe, identity, path_of},
    exit::{self, from_ops, Failure},
};

/// The plain bytes of one pack. A run that stops goes on after the last whole pack.
pub const PACK_BYTES: u64 = 256 * 1024 * 1024;
/// What is read of a file at once.
const READ_BYTES: usize = 256 * 1024;
/// The most names of damaged files that are kept for the message.
const BAD_MAX: usize = 100;

/// Where the packs of a set are, below its folder. The names in it are no backup names, so a list or
/// a prune of the backups does not see them.
#[must_use]
pub fn pack_key(base: &str, name: &str) -> String {
    format!("{base}/data/{name}.azb")
}

/// Opens a file of a folder to read it: a link in the place of the file is refused, and a pipe does
/// not block.
#[cfg(unix)]
fn open_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

#[cfg(not(unix))]
fn open_file(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Whether the opened file is the one the scan found, or one that took its place in the same folder.
/// A folder on the way that became a link leads somewhere else, and that file is not read.
fn check_opened(entry: &Entry, path: &Path, opened: &Metadata) -> io::Result<()> {
    if !opened.is_file() {
        return Err(io::Error::other("it is no longer a file"));
    }
    if entry.inode == 0 || entry.identity() == identity(opened) {
        return Ok(());
    }
    let parent = path.parent().unwrap_or(path);
    if fs::canonicalize(parent)? == parent && identity(&fs::symlink_metadata(path)?) == identity(opened) {
        Ok(())
    } else {
        Err(io::Error::other("its folder was replaced while the backup ran"))
    }
}

/// Whether the times of a file are so old that a change from now on gives it new ones. A file that
/// changed a moment ago can change again in the same tick of the clock of the file system. It is asked
/// before the file is read.
#[must_use]
pub fn settled(entry: &Entry) -> bool {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|now| i128::try_from(now.as_nanos()).ok());
    let Some(now) = now else {
        return false;
    };
    let at = |s: i64, n: u32| i128::from(s) * 1_000_000_000 + i128::from(n);
    let newest = at(entry.mtime, entry.mtime_nanos).max(at(entry.ctime, entry.ctime_nanos));
    // Some file systems count in whole seconds, or in two.
    let tick: i128 = if entry.mtime_nanos == 0 && entry.ctime_nanos == 0 { 2_000_000_000 } else { 100_000_000 };
    // Without a time of the inode (Windows) the content is compared in every run, so the time decides nothing.
    (entry.ctime != 0 || cfg!(not(unix))) && now - newest > tick
}

fn same_file_state(a: &Entry, b: &Entry) -> bool {
    a.size == b.size
        && a.identity() == b.identity()
        && (a.mtime, a.mtime_nanos, a.ctime, a.ctime_nanos) == (b.mtime, b.mtime_nanos, b.ctime, b.ctime_nanos)
}

/// Whether the index knows this file as it is now.
#[must_use]
pub fn unchanged(now: &Entry, known: &Entry) -> bool {
    known.kind == Kind::File && now.inode != 0 && !known.sha256.is_empty() && same_file_state(now, known)
}

struct Open {
    at: usize,
    file: File,
    before: Entry,
    left: u64,
    sha: Sha256Stream,
    size: u64,
    pieces: Vec<(u32, u64, u64)>,
}

/// The content of the files of a queue as one stream.
pub struct PackSource<'a> {
    root: &'a Path,
    entries: Vec<Entry>,
    queue: VecDeque<usize>,
    open: Option<Open>,
    buf: Vec<u8>,
    pos: usize,
    pack: u32,
    offset: u64,
    pack_bytes: u64,
    /// Files whose content was read to the end.
    pub read_files: u64,
    /// A name led to another file than the one the scan saw (a log that was rotated, a deploy): the
    /// old one can have a new name.
    pub replaced: bool,
}

impl<'a> PackSource<'a> {
    #[must_use]
    pub fn new(root: &'a Path, entries: Vec<Entry>, queue: VecDeque<usize>, pack_bytes: u64) -> PackSource<'a> {
        PackSource {
            root,
            entries,
            queue,
            open: None,
            buf: Vec::new(),
            pos: 0,
            pack: 0,
            offset: 0,
            pack_bytes: pack_bytes.max(1),
            read_files: 0,
            replaced: false,
        }
    }

    /// Starts the pack with this number. `false` when no content is left: then there is no pack.
    pub fn start_pack(&mut self, pack: u32) -> bool {
        self.pack = pack;
        self.offset = 0;
        self.fill();
        self.pos < self.buf.len()
    }

    /// Lends the entries out between two packs, or takes them back: the ones that were in it.
    pub fn swap_entries(&mut self, entries: Vec<Entry>) -> Vec<Entry> {
        std::mem::replace(&mut self.entries, entries)
    }

    fn unread(&mut self, at: usize, error: &io::Error) {
        if let Some(entry) = self.entries.get_mut(at) {
            *entry = Entry::unread(entry.path.clone(), error);
        }
    }

    /// The first name of a file with several is another file now, or cannot be read. The next name
    /// is the one the scan saw, so it is read as a file of its own and the others are its names.
    fn next_name(&mut self, at: usize) {
        let Some(first) = self.entries.get_mut(at) else { return };
        if !std::mem::take(&mut first.shared) {
            return;
        }
        let old = first.path.clone();
        let mut new: Option<(usize, Name)> = None;
        for (at, entry) in self.entries.iter_mut().enumerate() {
            if entry.kind != Kind::Same || entry.link.as_ref() != Some(&old) {
                continue;
            }
            if let Some((_, name)) = &new {
                entry.link = Some(name.clone());
            } else {
                entry.kind = Kind::File;
                entry.link = None;
                entry.shared = true;
                new = Some((at, entry.path.clone()));
            }
        }
        if let Some((at, _)) = new {
            self.queue.push_front(at);
        }
    }

    fn open_next(&mut self, at: usize) {
        let Some(entry) = self.entries.get(at) else { return };
        let path = path_of(self.root, &entry.path);
        let opened = open_file(&path).and_then(|file| {
            let meta = file.metadata()?;
            check_opened(entry, &path, &meta)?;
            Ok((file, meta))
        });
        match opened {
            Ok((file, meta)) => {
                let mut before = Entry::new(entry.path.clone(), Kind::File);
                describe(&mut before, &meta);
                before.settled = settled(&before);
                if entry.identity() != before.identity() {
                    self.replaced = true;
                    self.next_name(at);
                }
                self.open = Some(Open {
                    at,
                    file,
                    left: before.size,
                    before,
                    sha: Sha256Stream::new(),
                    size: 0,
                    pieces: Vec::new(),
                });
            }
            Err(e) => {
                self.next_name(at);
                self.unread(at, &e);
            }
        }
    }

    fn close(&mut self, open: Open) {
        let mut after = Entry::new(open.before.path.clone(), Kind::File);
        let known = open.file.metadata().map(|meta| describe(&mut after, &meta)).is_ok();
        let mut entry = open.before;
        entry.changed = !known || open.size != entry.size || !same_file_state(&entry, &after);
        entry.settled &= !entry.changed;
        entry.size = open.size;
        entry.sha256 = to_hex(&open.sha.finish());
        entry.pieces = open.pieces;
        if let Some(slot) = self.entries.get_mut(open.at) {
            *slot = entry;
        }
        self.read_files += 1;
    }

    /// Reads the next bytes into the empty buffer. It stays empty at the end of the pack and of the queue.
    fn fill(&mut self) {
        self.buf.clear();
        self.pos = 0;
        loop {
            let room = self.pack_bytes - self.offset;
            if room == 0 {
                return;
            }
            let Some(mut open) = self.open.take() else {
                let Some(at) = self.queue.pop_front() else { return };
                self.open_next(at);
                continue;
            };
            // Up to the size the file had when it was opened: a log that grows all the time ends here.
            let want = usize::try_from(open.left.min(room)).unwrap_or(READ_BYTES).min(READ_BYTES);
            if want == 0 {
                self.close(open);
                continue;
            }
            self.buf.resize(want, 0);
            match open.file.read(&mut self.buf) {
                Ok(0) => {
                    self.buf.clear();
                    self.close(open);
                }
                Ok(n) => {
                    self.buf.truncate(n);
                    open.sha.update(&self.buf);
                    let n = n as u64;
                    match open.pieces.last_mut() {
                        Some((pack, _, length)) if *pack == self.pack => *length += n,
                        _ => open.pieces.push((self.pack, self.offset, n)),
                    }
                    open.left -= n;
                    open.size += n;
                    self.offset += n;
                    self.open = Some(open);
                    return;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    self.buf.clear();
                    self.open = Some(open);
                }
                Err(e) => {
                    self.buf.clear();
                    self.unread(open.at, &e);
                }
            }
        }
    }
}

impl Read for PackSource<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.pos >= self.buf.len() {
            self.fill();
        }
        let rest = self.buf.get(self.pos..).unwrap_or(&[]);
        let n = rest.len().min(out.len());
        if let (Some(to), Some(from)) = (out.get_mut(..n), rest.get(..n)) {
            to.copy_from_slice(from);
        }
        self.pos += n;
        Ok(n)
    }
}

/// The SHA-256 of a file on this computer, when it is still the one the scan found and can be read to
/// the end.
#[must_use]
pub fn hash_file(path: &Path, found: &Entry) -> Option<String> {
    let mut file = open_file(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || identity(&meta) != found.identity() {
        return None;
    }
    let mut sha = Sha256Stream::new();
    let mut buf = vec![0u8; READ_BYTES];
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Some(to_hex(&sha.finish())),
            Ok(n) => sha.update(buf.get(..n)?),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// Takes the content of the files of a list.
pub trait Take {
    /// The next bytes of an entry.
    ///
    /// # Errors
    ///
    /// A write error of this computer: it ends the replay.
    fn data(&mut self, at: usize, bytes: &[u8]) -> io::Result<()>;
}

/// Takes the content and keeps nothing: a check.
pub struct Nothing;

impl Take for Nothing {
    fn data(&mut self, _at: usize, _bytes: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// What a replay did.
#[derive(Debug, Default)]
pub struct Replayed {
    pub files: u64,
    pub bytes: u64,
    /// What did not check out, one sentence each; at most [`BAD_MAX`], and how many there were.
    pub bad: Vec<String>,
    pub bad_count: u64,
}

impl Replayed {
    fn bad(&mut self, text: String) {
        self.bad_count += 1;
        if self.bad.len() < BAD_MAX {
            self.bad.push(text);
        }
    }
}

struct Piece {
    offset: u64,
    length: u64,
    at: usize,
}

/// Cuts the stream of a pack into the pieces of the files.
struct Cutter<'a> {
    pieces: std::iter::Peekable<std::vec::IntoIter<Piece>>,
    pos: u64,
    open: &'a mut HashMap<usize, (Sha256Stream, u64)>,
    take: &'a mut dyn Take,
    written: u64,
    error: Option<io::Error>,
}

impl Write for Cutter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let end = self.pos + buf.len() as u64;
        while let Some(piece) = self.pieces.peek() {
            if piece.offset >= end {
                break;
            }
            let from = piece.offset.max(self.pos);
            let to = (piece.offset + piece.length).min(end);
            let at = piece.at;
            let done = piece.offset + piece.length <= end;
            let part = usize::try_from(from - self.pos)
                .ok()
                .zip(usize::try_from(to - self.pos).ok())
                .and_then(|(a, b)| buf.get(a..b))
                .unwrap_or(&[]);
            if let Err(e) = self.take.data(at, part) {
                self.error = Some(e);
                return Err(io::Error::other("the content could not be written"));
            }
            let slot = self.open.entry(at).or_insert_with(|| (Sha256Stream::new(), 0));
            slot.0.update(part);
            slot.1 += part.len() as u64;
            self.written += part.len() as u64;
            if !done {
                break;
            }
            self.pieces.next();
        }
        self.pos = end;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The pieces of each pack in the order of the pack.
fn pieces_of(list: &Listing) -> Result<Vec<Vec<Piece>>, Failure> {
    let mut packs: Vec<Vec<Piece>> = Vec::new();
    packs.resize_with(list.packs.len(), Vec::new);
    for (at, entry) in list.entries.iter().enumerate().filter(|(_, e)| e.kind == Kind::File) {
        for (pack, offset, length) in &entry.pieces {
            if let Some(slot) = packs.get_mut(*pack as usize) {
                slot.push(Piece {
                    offset: *offset,
                    length: *length,
                    at,
                });
            }
        }
    }
    for pieces in &mut packs {
        pieces.sort_by_key(|p| p.offset);
        // Two files never share a piece. A list where they do could make a small pack fill a disk.
        let overlap = pieces.windows(2).any(|pair| matches!(pair, [a, b] if a.offset.saturating_add(a.length) > b.offset));
        if overlap {
            return Err(Failure::new(exit::INTEGRITY, "integrity", "the list of the backup is not usable: two files share a piece of a pack"));
        }
    }
    Ok(packs)
}

/// Reads the packs of a checked list, gives each file its content, and compares its SHA-256. With
/// `strict` the first thing that does not check out ends it; without, all of them are in the report.
///
/// # Errors
///
/// 65 (strict) for a pack that is gone or damaged and for content with another SHA-256, 74 for a
/// disk that does not take the content, and what the drive answers.
pub fn replay(
    drive: &dyn Drive,
    base: &str,
    secret: &DropSecret,
    list: &Listing,
    take: &mut dyn Take,
    strict: bool,
    what: &str,
) -> Result<Replayed, Failure> {
    let mut report = Replayed::default();
    let mut open: HashMap<usize, (Sha256Stream, u64)> = HashMap::new();
    let damaged = |text: &str| Failure::new(exit::INTEGRITY, "integrity", format!("{what}: {text}"));
    for (number, (pack, pieces)) in list.packs.iter().zip(pieces_of(list)?).enumerate() {
        if pieces.is_empty() {
            continue;
        }
        let files: Vec<usize> = pieces.iter().map(|p| p.at).collect();
        let mut cutter = Cutter {
            pieces: pieces.into_iter().peekable(),
            pos: 0,
            open: &mut open,
            take: &mut *take,
            written: 0,
            error: None,
        };
        let got = get_stream(drive, &pack_key(base, &pack.name), &mut cutter, Some(secret), false, &[], &Control::none());
        report.bytes += cutter.written;
        if let Some(e) = cutter.error.take() {
            let code = if e.kind() == io::ErrorKind::StorageFull { "disk-full" } else { "io" };
            return Err(Failure::new(exit::IO, code, format!("{what}: {e}")));
        }
        if let Err(error) = got {
            let text = match error.kind {
                OpsErrorKind::NotFound => format!("the pack {} is gone from the drive", pack.name),
                OpsErrorKind::Integrity => format!("the pack {} is damaged: {}", pack.name, error.message),
                _ => return Err(from_ops(&error, what)),
            };
            if strict {
                return Err(damaged(&text));
            }
            report.bad(text);
        }
        // A file whose last piece was in this pack is complete now.
        for at in files {
            let Some(entry) = list.entries.get(at) else { continue };
            if entry.pieces.last().is_none_or(|(last, _, _)| *last as usize != number) {
                continue;
            }
            let good = open.remove(&at).is_some_and(|(sha, size)| size == entry.size && to_hex(&sha.finish()) == entry.sha256);
            if good {
                report.files += 1;
                continue;
            }
            let text = format!("{} differs from what was backed up", entry.path.shown());
            if strict {
                return Err(damaged(&text));
            }
            report.bad(text);
        }
    }
    let empty = to_hex(&Sha256Stream::new().finish());
    for entry in list.entries.iter().filter(|e| e.kind == Kind::File && e.pieces.is_empty()) {
        if entry.sha256 == empty {
            report.files += 1;
        } else if strict {
            return Err(damaged(&format!("{} differs from what was backed up", entry.path.shown())));
        } else {
            report.bad(format!("{} differs from what was backed up", entry.path.shown()));
        }
    }
    Ok(report)
}

#[cfg(all(test, unix))]
#[path = "dir_pack_test.rs"]
mod dir_pack_test;
