//! The folder the numbers of a site, or of the jobs of a machine, are kept in.
//!
//! ```text
//! shelf.txt        the id of the folder, and a turn that is not smaller than the ones of files that went
//! 2026-12-21.azn   the hours and the day of one day, of all servers
//! 2026-09.azn      the days of one month, of all servers; the hours are gone
//! ```
//!
//! Hours are kept for 90 days, days for five years ([`Keep`]). [`Shelf::tidy`] moves a day that is older than its hours may be into the
//! file of its month.
//!
//! **Turns.** Each change of a cell gets the next number of the folder, its turn. Another server that asks "what changed after turn T"
//! ([`Shelf::since`]) gets all of it, in pages, however long it was away, and keeps the turn of the last page for the next time. A folder
//! that was lost or damaged has a new id, so a turn of the old one is not mistaken for one of the new one. Turns go on with the clock too, so
//! a folder that was put back from a copy soon has greater ones than the others have seen, and one who asks from a turn that is not here yet
//! gets everything.
//!
//! One program writes to a folder at a time; any number read it, because a file is written beside the old one and renamed.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use super::{
    book::{size_of, Book, FILE_BYTES, HEAD_BYTES},
    cell::{day_of, Cell, Key, Span},
};
use crate::Refusal;

static ID_FILE: &str = "shelf.txt";
static ID_HEADER: &str = "azlin-shelf 1";
/// The hours that the clock of another server may be ahead.
const AHEAD: u32 = 2;
/// The hours ahead for which a cell is waited for.
const SOON: u32 = 3 * 24;

/// The bits of a turn that count the changes of one hour.
const TURNS_OF_AN_HOUR: u32 = 32;
/// The greatest turn: the numbers of a file end there. The hour gets there in the year 2209.
const MOST_TURN: u64 = super::count::MOST;

/// How long cells are kept, in days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keep {
    pub hours: u32,
    pub days: u32,
}

impl Default for Keep {
    fn default() -> Keep {
        Keep { hours: 90, days: 5 * 365 + 1 }
    }
}

impl Keep {
    /// The first hour whose day still has its hours, and the first one that is kept at all.
    fn cuts(self, now: u32) -> (u32, u32) {
        let today = day_of(now);
        (today.saturating_sub(self.hours.saturating_mul(24)), today.saturating_sub(self.days.saturating_mul(24)))
    }

    /// Whether a cell is kept at the hour `now`. One from the future is of a clock that is wrong, and would never go away. A day that does
    /// not start at midnight is none.
    #[must_use]
    pub fn wants(self, key: &Key, now: u32) -> bool {
        if key.start % key.span.hours() != 0 {
            return false;
        }
        let (hours, days) = self.cuts(now);
        key.start >= if key.span == Span::Hour { hours } else { days } && !self.is_ahead(key, now)
    }

    /// Whether the time of a cell has not come yet at the hour `now`.
    #[must_use]
    pub fn is_ahead(self, key: &Key, now: u32) -> bool {
        let ahead = now.saturating_add(AHEAD);
        key.start > if key.span == Span::Hour { ahead } else { day_of(ahead) }
    }
}

/// The year, month and day of an hour.
#[must_use]
pub fn date_of(hour: u32) -> (u32, u32, u32) {
    // Howard Hinnant's days-to-civil, for days from 1970 on.
    let z = hour / 24 + 719_468;
    let era = z / 146_097;
    let of_era = z % 146_097;
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let part = (5 * of_year + 2) / 153;
    let day = of_year - (153 * part + 2) / 5 + 1;
    let month = if part < 10 { part + 3 } else { part - 9 };
    (year_of_era + era * 400 + u32::from(month <= 2), month, day)
}

/// The first hour of a date; `None` for one that is none, or is before 1970.
#[must_use]
pub fn hour_of_date(year: u32, month: u32, day: u32) -> Option<u32> {
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let of_era = (y % 400) * 365 + (y % 400) / 4 - (y % 400) / 100 + of_year;
    let hour = (y / 400 * 146_097 + of_era - 719_468) * 24;
    (date_of(hour) == (year, month, day)).then_some(hour)
}

/// A file of the folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum File {
    /// The first hour of the day.
    Day(u32),
    Month(u32, u32),
}

impl File {
    fn name(self) -> String {
        match self {
            File::Day(hour) => {
                let (year, month, day) = date_of(hour);
                format!("{year:04}-{month:02}-{day:02}.azn")
            }
            File::Month(year, month) => format!("{year:04}-{month:02}.azn"),
        }
    }

    fn of_name(name: &str) -> Option<File> {
        let numbers: Vec<u32> = name.strip_suffix(".azn")?.split('-').map(|part| part.parse().ok()).collect::<Option<_>>()?;
        let file = match numbers[..] {
            [year, month, day] => File::Day(hour_of_date(year, month, day)?),
            [year, month] => {
                hour_of_date(year, month, 1)?;
                File::Month(year, month)
            }
            _ => return None,
        };
        (file.name() == name).then_some(file)
    }

    /// The hours the file can hold: from, and up to but not with.
    fn hours(self) -> (u32, u32) {
        match self {
            File::Day(hour) => (hour, hour.saturating_add(24)),
            File::Month(year, month) => {
                let next = if month == 12 { hour_of_date(year + 1, 1, 1) } else { hour_of_date(year, month + 1, 1) };
                (hour_of_date(year, month, 1).unwrap_or(0), next.unwrap_or(u32::MAX))
            }
        }
    }
}

fn io(error: &std::io::Error) -> Refusal {
    Refusal::Io(error.kind().to_string())
}

/// The files of a folder that hold numbers. A folder that is not there has none.
pub(super) fn files_of(dir: &Path) -> Result<Vec<File>, Refusal> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io(&error)),
    };
    let mut files: Vec<File> = entries.filter_map(|entry| File::of_name(entry.ok()?.file_name().to_str()?)).collect();
    files.sort_unstable();
    Ok(files)
}

/// The book of a file; `None` when the file is not there.
fn load(path: &Path) -> Result<Option<Book>, Refusal> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io(&error)),
    };
    let mut bytes = Vec::new();
    file.take(FILE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| io(&error))?;
    Book::of_bytes(&bytes).map(Some)
}

pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<(), Refusal> {
    let written = (|| {
        let fresh = path.with_extension("new");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&fresh)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&fresh, path)?;
        // The name is on the disk too, before anybody hears of the turn in the file. Not every system can do that with a folder.
        #[cfg(unix)]
        if let Some(dir) = path.parent() {
            fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    })();
    written.map_err(|error: std::io::Error| io(&error))
}

/// The cells of a folder from the hour `from` up to but not with `to`, without a right to write there. The second part names what could not
/// be read: a damaged file leaves a gap.
///
/// # Errors
///
/// The folder cannot be read.
pub fn read(dir: &Path, from: u32, to: u32) -> Result<(Book, Vec<Refusal>), Refusal> {
    read_by(dir, from, to, &mut || files_of(dir))
}

/// [`read`] with the list of the files from `list`.
pub(super) fn read_by(dir: &Path, from: u32, to: u32, list: &mut dyn FnMut() -> Result<Vec<File>, Refusal>) -> Result<(Book, Vec<Refusal>), Refusal> {
    // A day that is moved into the file of its month while this reads is in neither of the two files: the list is made anew then.
    let mut found = read_listed(dir, list()?, from, to);
    for _ in 0..5 {
        if found.2 {
            break;
        }
        found = read_listed(dir, list()?, from, to);
    }
    Ok((found.0, found.1))
}

/// The third part says whether every file that was listed was still there.
fn read_listed(dir: &Path, files: Vec<File>, from: u32, to: u32) -> (Book, Vec<Refusal>, bool) {
    let (mut book, mut notes, mut is_whole) = (Book::default(), Vec::new(), true);
    for file in files {
        let (start, end) = file.hours();
        if end <= from || start >= to {
            continue;
        }
        match load(&dir.join(file.name())) {
            Ok(None) => is_whole = false,
            Ok(Some(held)) => {
                for (id, name) in &held.servers {
                    book.name(*id, name.since, &name.name);
                }
                for (key, entry) in held.cells.iter().filter(|(key, _)| key.start < to && key.start.saturating_add(key.span.hours()) > from) {
                    // A day that was just moved can be in the file of the month too.
                    book.join(key, &entry.cell, entry.turn);
                }
            }
            Err(refusal) => notes.push(refusal),
        }
    }
    (book, notes, is_whole)
}

/// What changed after a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub book: Book,
    /// Everything up to this turn is in this page or the ones before.
    pub turn: u64,
    pub more: bool,
}

/// What [`Shelf::put`] did with the cells it was given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// The cells that changed.
    pub changed: usize,
    /// The cells that were left out because their time has not come here yet and that have to be asked for again: those of the next days, and
    /// all when none of them is of a time before (the clock of this computer is behind). A cell of another year between others of today is of
    /// a clock that was wrong elsewhere, and nobody waits for it.
    pub ahead: usize,
}

/// The folder, for the one program that writes to it.
#[derive(Debug)]
pub struct Shelf {
    dir: PathBuf,
    pub keep: Keep,
    id: [u8; 8],
    spare: [u8; 8],
    turn: u64,
    /// The greatest turn in each file.
    files: BTreeMap<File, u64>,
    notes: Vec<Refusal>,
}

impl Shelf {
    /// Opens the folder, or makes it. `spare` are eight random bytes: the id of a folder that has none yet, or that lost something.
    ///
    /// # Errors
    ///
    /// The folder cannot be made or read, or a file in it was written by a later version: nothing is changed then.
    pub fn open(dir: &Path, spare: [u8; 8]) -> Result<Shelf, Refusal> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir).map_err(|error| io(&error))?;
        let mut shelf = Shelf { dir: dir.to_path_buf(), keep: Keep::default(), id: spare, spare, turn: 0, files: BTreeMap::new(), notes: Vec::new() };
        let mut damaged = Vec::new();
        for file in files_of(dir)? {
            let mut head = Vec::with_capacity(HEAD_BYTES);
            let path = dir.join(file.name());
            fs::File::open(&path).and_then(|opened| opened.take(HEAD_BYTES as u64).read_to_end(&mut head)).map_err(|error| io(&error))?;
            match Book::turn_of(&head) {
                Ok(turn) if turn <= MOST_TURN => {
                    shelf.turn = shelf.turn.max(turn);
                    shelf.files.insert(file, turn);
                }
                Err(newer @ Refusal::FileNewer(_)) => return Err(newer),
                _ => damaged.push(file),
            }
        }
        let held = fs::read_to_string(dir.join(ID_FILE)).ok().and_then(|text| {
            let mut lines = text.strip_prefix(ID_HEADER)?.trim().lines();
            let id = super::cell::ServerId::parse(lines.next()?.strip_prefix("id ")?)?;
            Some((id.0, lines.next()?.strip_prefix("turn ")?.parse::<u64>().ok().filter(|turn| *turn <= MOST_TURN)?))
        });
        match held.filter(|_| damaged.is_empty()) {
            Some((id, turn)) => (shelf.id, shelf.turn) = (id, shelf.turn.max(turn)),
            None => shelf.renew()?,
        }
        // Only now, with the new id on the disk: a damaged file that is put aside is not seen the next time, and nobody would ask the others.
        for file in damaged {
            shelf.aside(file, Refusal::FileBroken("start"))?;
        }
        Ok(shelf)
    }

    /// Where the folder is.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The id of the folder.
    #[must_use]
    pub fn id(&self) -> [u8; 8] {
        self.id
    }

    /// The turn of the last change.
    #[must_use]
    pub fn turn(&self) -> u64 {
        self.turn
    }

    /// What was damaged and put aside since the last time this was asked. What the others counted in it comes back when they
    /// are asked for everything again; what this server counted in it is gone, because nobody is believed about another one.
    pub fn take_notes(&mut self) -> Vec<Refusal> {
        std::mem::take(&mut self.notes)
    }

    fn renew(&mut self) -> Result<(), Refusal> {
        self.id = self.spare;
        for byte in &mut self.spare {
            *byte = byte.wrapping_add(1);
        }
        self.note_turn()
    }

    /// Writes the id and the turn. The turn is read from the files too; it is written here before a file goes that may have the greatest one.
    fn note_turn(&self) -> Result<(), Refusal> {
        write(&self.dir.join(ID_FILE), format!("{ID_HEADER}\nid {}\nturn {}\n", super::cell::ServerId(self.id).text(), self.turn).as_bytes())
    }

    /// Puts a file aside that cannot be read, never over another one that was put aside before.
    fn aside(&mut self, file: File, why: Refusal) -> Result<(), Refusal> {
        let path = self.dir.join(file.name());
        let place = (0..100).map(|at| path.with_extension(format!("broken-{at}"))).find(|place| !place.exists()).unwrap_or_else(|| path.with_extension("broken"));
        fs::rename(&path, place).map_err(|error| io(&error))?;
        self.files.remove(&file);
        self.notes.push(why);
        Ok(())
    }

    /// The book of a file. A damaged one is put aside, and the folder gets a new id, so that the others ask for all of it again. One of a later version is an error and stays.
    fn load(&mut self, file: File) -> Result<Book, Refusal> {
        match load(&self.dir.join(file.name())) {
            Err(why @ (Refusal::FileBroken(_) | Refusal::FileTooBig { .. })) => {
                self.renew()?;
                self.aside(file, why)?;
                Ok(Book::default())
            }
            other => other.map(Option::unwrap_or_default),
        }
    }

    fn save(&mut self, file: File, book: &Book) -> Result<(), Refusal> {
        let bytes = book.to_bytes();
        if bytes.len() > FILE_BYTES {
            return Err(Refusal::FileTooBig { max: FILE_BYTES });
        }
        // First the turn, then the file: the file can be there although an error comes back (the folder could not be synced), and what is in it
        // has to be handed out. A turn that is too great here costs a look into the file.
        self.files.insert(file, book.cells.values().map(|entry| entry.turn).max().unwrap_or(0));
        write(&self.dir.join(file.name()), &bytes)
    }

    /// Joins cells into the folder: the own ones, or the ones another server sent. Cells that are too old, or in the future, are left out.
    /// `now` is the hour.
    ///
    /// # Errors
    ///
    /// The disk said no. What was written before stays, and joining the same again does no harm.
    pub fn put(&mut self, book: &Book, now: u32) -> Result<Taken, Refusal> {
        let (hours, _) = self.keep.cuts(now);
        let mut parts: BTreeMap<File, Vec<(&Key, &Cell)>> = BTreeMap::new();
        let (ahead, on_time): (Vec<&Key>, Vec<&Key>) = book.cells.keys().partition(|key| self.keep.is_ahead(key, now));
        let mut taken = Taken { changed: 0, ahead: ahead.iter().filter(|key| on_time.is_empty() || key.start <= now.saturating_add(SOON)).count() };
        for (key, entry) in book.cells.iter().filter(|(key, _)| self.keep.wants(key, now)) {
            let day = day_of(key.start);
            let (year, month, _) = date_of(day);
            let file = if day >= hours { File::Day(day) } else { File::Month(year, month) };
            parts.entry(file).or_default().push((key, &entry.cell));
        }
        // The hour is in the upper part of a turn, so that a folder that went back to an earlier state gets past its old turns by itself.
        let from = self.turn.max(u64::from(now) << TURNS_OF_AN_HOUR).min(MOST_TURN - 1);
        let mut last = from;
        for (file, cells) in parts {
            let mut held = self.load(file)?;
            let before = last;
            for (key, cell) in cells {
                if held.join(key, cell, last + 1) {
                    last = (last + 1).min(MOST_TURN - 1);
                    taken.changed += 1;
                }
            }
            if last > before {
                self.turn = last;
                for (id, name) in &book.servers {
                    held.name(*id, name.since, &name.name);
                }
                self.save(file, &held)?;
            }
        }
        Ok(taken)
    }

    /// The cells that changed after `turn`, the earliest change first, about `most` bytes of them. A turn that is not here yet was given out
    /// before this folder went back to an earlier state: then all cells are given.
    ///
    /// # Errors
    ///
    /// The disk said no.
    pub fn since(&mut self, turn: u64, most: usize) -> Result<Page, Refusal> {
        let turn = if turn > self.turn { 0 } else { turn };
        let files: Vec<File> = self.files.iter().filter(|(_, last)| **last > turn).map(|(file, _)| *file).collect();
        let mut found: BTreeMap<u64, (Key, Cell, usize)> = BTreeMap::new();
        let mut names = Book::default();
        let mut bytes = 0usize;
        // The first turn that found no room. Nothing after it may be in the page either: the one who asks goes on after the last turn of
        // the page, and would never get what was left out in the middle.
        let mut full: Option<u64> = None;
        for file in files {
            let held = self.load(file)?;
            for (id, name) in &held.servers {
                names.name(*id, name.since, &name.name);
            }
            for (key, entry) in held.cells {
                if entry.turn <= turn || full.is_some_and(|full| entry.turn >= full) {
                    continue;
                }
                // A cell of few bytes may be large in the memory of the one who reads it.
                let size = size_of(&entry.cell) + entry.cell.memory() / 32 + key.subject.len() + 24;
                bytes += size;
                found.insert(entry.turn, (key, entry.cell, size));
                // One cell always fits, or a page would never get further.
                while bytes > most && found.len() > 1 {
                    let Some((turn, (_, _, size))) = found.pop_last() else { break };
                    bytes -= size;
                    full = Some(turn);
                }
            }
        }
        let more = full.is_some();
        let last = if more { found.last_key_value().map_or(turn, |(turn, _)| *turn) } else { self.turn.max(turn) };
        let mut book = Book::default();
        for (turn, (key, cell, _)) in found {
            if let Some(name) = names.servers.get(&key.server) {
                book.name(key.server, name.since, &name.name);
            }
            book.join(&key, &cell, turn);
        }
        Ok(Page { book, turn: last, more })
    }

    /// The cells from the hour `from` up to but not with `to`.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    pub fn read(&self, from: u32, to: u32) -> Result<Book, Refusal> {
        read(&self.dir, from, to).map(|(book, _)| book)
    }

    /// Moves days whose hours are too old into the file of their month, and deletes months that are too old. `now` is the hour.
    ///
    /// # Errors
    ///
    /// The disk said no. A day that was moved half is in both files, which does no harm.
    pub fn tidy(&mut self, now: u32) -> Result<(), Refusal> {
        let (hours, days) = self.keep.cuts(now);
        let old: Vec<File> = self.files.keys().copied().filter(|file| matches!(file, File::Day(day) if *day < hours)).collect();
        if !old.is_empty() || self.files.keys().any(|file| file.hours().1 <= days) {
            self.note_turn()?;
        }
        for file in old {
            let held = self.load(file)?;
            let (year, month, _) = date_of(file.hours().0);
            let place = File::Month(year, month);
            let mut book = self.load(place)?;
            for (id, name) in &held.servers {
                book.name(*id, name.since, &name.name);
            }
            for (key, entry) in held.cells.iter().filter(|(key, _)| key.span == Span::Day && self.keep.wants(key, now)) {
                book.join(key, &entry.cell, entry.turn);
            }
            if !book.cells.is_empty() {
                self.save(place, &book)?;
            }
            self.delete(file)?;
        }
        let gone: Vec<File> = self.files.keys().copied().filter(|file| file.hours().1 <= days).collect();
        for file in gone {
            self.delete(file)?;
        }
        Ok(())
    }

    fn delete(&mut self, file: File) -> Result<(), Refusal> {
        match fs::remove_file(self.dir.join(file.name())) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(io(&error)),
            _ => {}
        }
        self.files.remove(&file);
        Ok(())
    }
}
