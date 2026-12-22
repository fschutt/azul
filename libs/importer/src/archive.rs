//! The picked files as one list of entries.
//!
//! A `.zip` is read in place, a folder is walked, a single file is an entry of its own. The parts of one Takeout
//! (`takeout-20261219T031600Z-1-001.zip`, `-002.zip`, ...) that lie beside the picked one are read with it, because a photo and its
//! information may be in different parts. A Notion export is a zip of zips: those, and only those, are unpacked one level.
//!
//! Nothing is unpacked to disk but the inner zips of such an export (into this user's private scratch folder), so no name of an archive
//! is ever used as a path. An entry whose name leaves the archive, a link, an encrypted entry and one packed in a way that cannot be
//! read are named in [`Bundle::left`]. An archive that says it unpacks to far more than it weighs, or whose entries share their bytes,
//! is refused as a whole. When an entry is read, more bytes than the archive said is an error.

use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use azul_appkit::job::{Stop, Token};
use azul_storage::{
    cap::Cap,
    names::escaped,
    scratch::{Scratch, ScratchFile},
};
use zip::{result::ZipError, ZipArchive};

use crate::{
    clean::{base, entry_path, extension, folder},
    limits::{BOMB_FLOOR, BOMB_RATIO, KEEP_FREE, MAX_ENTRIES, MAX_NESTED, MAX_NESTED_BYTES, MAX_PATH_DEPTH},
    model::{Left, Why},
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Zip { archive: usize, index: usize },
    File(PathBuf),
}

/// One file of the export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `/`-joined names inside its archive or folder; never absolute, never with `..`.
    pub path: String,
    /// As the archive says it; reading checks it.
    pub size: u64,
    pub crc: Option<u32>,
    pub modified: Option<u64>,
    /// Which of the picked files ([`Bundle::inputs`]) it is in.
    pub input: usize,
    place: Place,
}

/// The picked files, open.
#[derive(Debug, Default)]
pub struct Bundle {
    entries: Vec<Entry>,
    archives: Vec<ZipArchive<BufReader<File>>>,
    /// The inner zips on disk; removed when the bundle drops.
    spools: Vec<ScratchFile>,
    /// The names of the picked files, parts found beside them included.
    pub inputs: Vec<String>,
    pub left: Vec<Left>,
}

/// The number at the end of a part's name: `takeout-20261219T031600Z-1-003.zip` is (`takeout-20261219T031600Z-1-`, 3).
fn part_of(name: &str) -> Option<(&str, u32)> {
    let stem = name.strip_suffix(".zip").or_else(|| name.strip_suffix(".ZIP"))?;
    let digits = stem.len().checked_sub(3)?;
    let (head, number) = (stem.get(..digits)?, stem.get(digits..)?);
    let takeout = head.to_ascii_lowercase().starts_with("takeout-") && head.ends_with('-');
    (takeout && number.bytes().all(|b| b.is_ascii_digit())).then(|| number.parse().ok().map(|n| (head, n)))?
}

/// The picked files with the parts beside them, each once, and the parts that are missing between the first and the last one.
fn with_parts(picked: &[PathBuf]) -> (Vec<PathBuf>, Vec<Left>) {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut left = Vec::new();
    let mut seen_heads: Vec<(PathBuf, String)> = Vec::new();
    for path in picked {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some((head, own)) = part_of(&name) else {
            if !files.contains(path) {
                files.push(path.clone());
            }
            continue;
        };
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let set = (dir.clone(), head.to_string());
        if seen_heads.contains(&set) {
            continue;
        }
        seen_heads.push(set);
        let mut parts: Vec<(u32, PathBuf)> = vec![(own, path.clone())];
        // a folder the system does not let the app list: only the picked parts are there
        if let Ok(listing) = fs::read_dir(if dir.as_os_str().is_empty() { Path::new(".") } else { &dir }) {
            for item in listing.flatten().take(MAX_ENTRIES) {
                let other = item.file_name().to_string_lossy().into_owned();
                if let Some((other_head, n)) = part_of(&other) {
                    if other_head == head && n != own {
                        parts.push((n, dir.join(&other)));
                    }
                }
            }
        }
        for more in picked {
            let other = more.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some((other_head, n)) = part_of(&other) {
                if other_head == head && !parts.iter().any(|(have, _)| *have == n) {
                    parts.push((n, more.clone()));
                }
            }
        }
        parts.sort();
        let last = parts.last().map_or(0, |(n, _)| *n);
        for n in 1..=last {
            if !parts.iter().any(|(have, _)| *have == n) {
                left.push(Left::one(format!("{head}{n:03}.zip"), Why::PartMissing));
            }
        }
        files.extend(parts.into_iter().map(|(_, p)| p));
    }
    (files, left)
}

/// What the zip reader says, as a reason.
fn why_of(e: &ZipError) -> Why {
    match e {
        ZipError::InvalidPassword => Why::Encrypted,
        ZipError::UnsupportedArchive(said) if said.to_ascii_lowercase().contains("password") => Why::Encrypted,
        e => Why::Unreadable(e.to_string()),
    }
}

impl Bundle {
    /// Opens the picked files. What cannot be opened is named in [`Bundle::left`]; the others are read.
    ///
    /// # Errors
    ///
    /// The token said to stop.
    pub fn open(picked: &[PathBuf], token: &Token) -> Result<Bundle, Stop> {
        Self::open_in(picked, &Scratch::new("import"), token)
    }

    /// [`Bundle::open`] with its own scratch folder for the inner zips.
    ///
    /// # Errors
    ///
    /// The token said to stop.
    pub fn open_in(picked: &[PathBuf], scratch: &Scratch, token: &Token) -> Result<Bundle, Stop> {
        let mut bundle = Bundle::default();
        let (files, left) = with_parts(picked);
        bundle.left = left;
        for path in &files {
            token.check()?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let input = bundle.inputs.len();
            bundle.inputs.push(name.clone());
            let meta = match fs::metadata(path) {
                Ok(meta) => meta,
                Err(e) => {
                    bundle.left.push(Left::one(escaped(&name), Why::Unreadable(e.to_string())));
                    continue;
                }
            };
            if meta.is_dir() {
                bundle.add_folder(path, input, scratch, token)?;
                continue;
            }
            match extension(&name).as_str() {
                "zip" => bundle.add_zip(path, &name, input, scratch, token)?,
                "tgz" | "tar" | "gz" | "7z" | "rar" | "bz2" | "xz" => {
                    bundle.left.push(Left::one(escaped(&name), Why::OtherFormat { wanted: ".zip" }));
                }
                _ => bundle.add_file(path.clone(), name, &meta, input),
            }
        }
        Ok(bundle)
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn add_file(&mut self, path: PathBuf, name: String, meta: &fs::Metadata, input: usize) {
        let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs());
        match entry_path(&name) {
            Some(clean) => self.entries.push(Entry { path: clean, size: meta.len(), crc: None, modified, input, place: Place::File(path) }),
            None => self.left.push(Left::one(escaped(&name), Why::UnsafeName)),
        }
    }

    /// Walks a folder: every file under it, no link followed. A zip in it that is an export of its own is opened; any other zip is a
    /// file like the rest.
    fn add_folder(&mut self, root: &Path, input: usize, scratch: &Scratch, token: &Token) -> Result<(), Stop> {
        let mut open: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
        let mut zips: Vec<(PathBuf, String)> = Vec::new();
        let mut ticker = token.ticker(256);
        while let Some((dir, prefix, depth)) = open.pop() {
            let listing = match fs::read_dir(&dir) {
                Ok(listing) => listing,
                Err(e) => {
                    self.left.push(Left::one(escaped(&prefix), Why::Unreadable(e.to_string())));
                    continue;
                }
            };
            let mut items: Vec<fs::DirEntry> = listing.flatten().collect();
            items.sort_by_key(fs::DirEntry::file_name);
            for item in items {
                ticker.tick()?;
                let name = item.file_name().to_string_lossy().into_owned();
                let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
                if self.entries.len() >= MAX_ENTRIES {
                    self.left.push(Left::one(escaped(&rel), Why::TooMany { limit: MAX_ENTRIES }));
                    return Ok(());
                }
                // the item's own kind: a link is a link, whatever it points to
                let Ok(meta) = item.path().symlink_metadata() else {
                    self.left.push(Left::one(escaped(&rel), Why::Unreadable(String::new())));
                    continue;
                };
                if meta.file_type().is_symlink() {
                    self.left.push(Left::one(escaped(&rel), Why::Link));
                } else if meta.is_dir() {
                    if depth + 1 >= MAX_PATH_DEPTH {
                        self.left.push(Left::one(escaped(&rel), Why::UnsafeName));
                    } else {
                        open.push((item.path(), rel, depth + 1));
                    }
                } else if meta.is_file() {
                    if extension(&name) == "zip" && export_zip(&item.path()) {
                        zips.push((item.path(), rel));
                    } else {
                        self.add_file(item.path(), rel, &meta, input);
                    }
                }
            }
        }
        for (path, name) in zips {
            self.add_zip(&path, &name, input, scratch, token)?;
        }
        Ok(())
    }

    /// Adds the entries of a zip on disk; an archive of nothing but zips is opened one level deeper.
    fn add_zip(&mut self, path: &Path, name: &str, input: usize, scratch: &Scratch, token: &Token) -> Result<(), Stop> {
        let first = self.entries.len();
        if !self.add_archive(path, name, input) {
            return Ok(());
        }
        let own = self.entries.get(first..).unwrap_or_default();
        let inner = own.iter().filter(|e| extension(&e.path) == "zip").count();
        let notion = inner > 0 && own.iter().all(|e| extension(&e.path) == "zip" || base(&e.path) == "index.html");
        if !notion {
            return Ok(());
        }
        let nested: Vec<usize> = (first..self.entries.len()).filter(|i| extension(&self.entries[*i].path) == "zip").collect();
        for (n, at) in nested.iter().enumerate() {
            token.check()?;
            let entry = self.entries[*at].clone();
            let shown = escaped(&format!("{name}/{}", entry.path));
            if n >= MAX_NESTED {
                self.left.push(Left::one(shown, Why::TooMany { limit: MAX_NESTED }));
                continue;
            }
            if entry.size > MAX_NESTED_BYTES {
                self.left.push(Left::one(shown, Why::TooLarge { limit_mib: MAX_NESTED_BYTES >> 20 }));
                continue;
            }
            match self.spool(*at, scratch, token)? {
                Ok(file) => {
                    let path = file.path();
                    self.spools.push(file);
                    self.add_archive(&path, &shown, input);
                }
                Err(why) => self.left.push(Left::one(shown, why)),
            }
        }
        // the inner zips were read: they are no files of the export
        let mut at = 0;
        self.entries.retain(|_| {
            at += 1;
            !nested.contains(&(at - 1))
        });
        Ok(())
    }

    /// One inner zip as a file of the private scratch folder.
    fn spool(&mut self, index: usize, scratch: &Scratch, token: &Token) -> Result<Result<ScratchFile, Why>, Stop> {
        let mut file = match scratch.file() {
            Ok(file) => file,
            Err(e) => return Ok(Err(Why::NotWritten(e.to_string()))),
        };
        // the copies stay until the window lets go of the export: together they must leave the disk its room
        let size = self.entries.get(index).map_or(0, |e| e.size);
        if let Cap::Known(free) = azul_storage::beneath::free_space(scratch.dir()) {
            if size > free.saturating_sub(KEEP_FREE) {
                return Ok(Err(Why::NoRoom));
            }
        }
        // a read that fails is the archive's fault, a write that fails the disk's
        let copied = self.with_reader(index, |reader| -> Result<Result<(), Stop>, Why> {
            let mut buffer = vec![0u8; 256 * 1024];
            loop {
                if let Err(stop) = token.check() {
                    return Ok(Err(stop));
                }
                let n = reader.read(&mut buffer).map_err(|e| Why::Unreadable(e.to_string()))?;
                if n == 0 {
                    break;
                }
                file.write_all(&buffer[..n]).map_err(|e| Why::NotWritten(e.to_string()))?;
            }
            file.flush().map_err(|e| Why::NotWritten(e.to_string()))?;
            Ok(Ok(()))
        });
        match copied {
            Ok(Ok(Ok(()))) => Ok(Ok(file)),
            Ok(Ok(Err(stop))) => Err(stop),
            Ok(Err(why)) | Err(why) => Ok(Err(why)),
        }
    }

    /// The entries of one zip, checked; `false` when the archive is refused as a whole.
    fn add_archive(&mut self, path: &Path, name: &str, input: usize) -> bool {
        let shown = escaped(name);
        let opened = File::open(path).map_err(|e| Why::Unreadable(e.to_string())).and_then(|file| {
            let weight = file.metadata().map_or(0, |m| m.len());
            ZipArchive::new(BufReader::new(file)).map(|zip| (zip, weight)).map_err(|e| why_of(&e))
        });
        let (mut zip, weight) = match opened {
            Ok(opened) => opened,
            Err(why) => {
                self.left.push(Left::one(shown, why));
                return false;
            }
        };
        // entries that share their bytes: a small file that unpacks without end
        match zip.has_overlapping_files() {
            Ok(false) => {}
            Ok(true) => {
                self.left.push(Left::one(shown, Why::Suspicious));
                return false;
            }
            Err(e) => {
                self.left.push(Left::one(shown, why_of(&e)));
                return false;
            }
        }
        let meta = zip.metadata();
        let mut total: u64 = 0;
        for index in 0..meta.len() {
            total = total.saturating_add(meta.entry(index).map_or(0, |e| e.size()));
        }
        if total > BOMB_FLOOR && total > weight.saturating_mul(BOMB_RATIO) {
            self.left.push(Left::one(shown, Why::Suspicious));
            return false;
        }
        if zip.has_duplicate_names() {
            self.left.push(Left::one(shown.clone(), Why::SameNameTwice));
        }
        let archive = self.archives.len();
        for index in 0..meta.len() {
            let entry = match meta.entry(index) {
                Ok(entry) => entry,
                Err(e) => {
                    self.left.push(Left::one(shown.clone(), why_of(&e)));
                    continue;
                }
            };
            if entry.is_dir() {
                continue;
            }
            let raw = match entry.name() {
                Ok(raw) => raw.into_owned(),
                Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
            };
            if self.entries.len() >= MAX_ENTRIES {
                self.left.push(Left::many(shown.clone(), Why::TooMany { limit: MAX_ENTRIES }, meta.len() - index));
                break;
            }
            let Some(path) = entry_path(&raw) else {
                self.left.push(Left::one(escaped(&raw), Why::UnsafeName));
                continue;
            };
            if entry.is_symlink() {
                self.left.push(Left::one(escaped(&path), Why::Link));
                continue;
            }
            if entry.encrypted() {
                self.left.push(Left::one(escaped(&path), Why::Encrypted));
                continue;
            }
            let modified = entry.last_modified().and_then(|t| {
                let day = chrono::NaiveDate::from_ymd_opt(i32::from(t.year()), u32::from(t.month()), u32::from(t.day()))?;
                let at = day.and_hms_opt(u32::from(t.hour()), u32::from(t.minute()), u32::from(t.second().min(59)))?;
                // a zip keeps the wall clock of the computer that packed it, without a zone
                u64::try_from(at.and_utc().timestamp()).ok()
            });
            self.entries.push(Entry { path, size: entry.size(), crc: Some(entry.crc32()), modified, input, place: Place::Zip { archive, index } });
        }
        self.archives.push(zip);
        true
    }

    /// Hands the bytes of entry `index` to `f`, which reads as much as it wants. The reader fails when the entry holds more bytes than
    /// the archive said, or fewer, and when its checksum is wrong.
    ///
    /// # Errors
    ///
    /// Why the entry cannot be opened.
    pub fn with_reader<R>(&mut self, index: usize, f: impl FnOnce(&mut dyn Read) -> R) -> Result<R, Why> {
        let entry = self.entries.get(index).ok_or_else(|| Why::Unreadable(String::from("no such entry")))?;
        let size = entry.size;
        match entry.place.clone() {
            Place::File(path) => {
                let file = File::open(&path).map_err(|e| Why::Unreadable(e.to_string()))?;
                Ok(f(&mut Exact { inner: file, left: size }))
            }
            Place::Zip { archive, index } => {
                let zip = self.archives.get_mut(archive).ok_or_else(|| Why::Unreadable(String::from("no such archive")))?;
                let file = zip.by_index(index).map_err(|e| why_of(&e))?;
                Ok(f(&mut Exact { inner: file, left: size }))
            }
        }
    }

    /// The whole entry, at most `limit` bytes of it.
    ///
    /// # Errors
    ///
    /// Why it was not read: larger than `limit`, or the reader's reason.
    pub fn read(&mut self, index: usize, limit: u64) -> Result<Vec<u8>, Why> {
        let size = self.entries.get(index).map_or(0, |e| e.size);
        if size > limit {
            return Err(Why::TooLarge { limit_mib: limit >> 20 });
        }
        let mut bytes = Vec::new();
        self.with_reader(index, |reader| reader.read_to_end(&mut bytes))?.map_err(|e| Why::Unreadable(e.to_string()))?;
        Ok(bytes)
    }

    /// The entry as text, line ends as `\n`: UTF-8, UTF-16 with a byte order mark, and for anything else each byte as its Windows-1252
    /// character, so that an old text file loses no letter.
    ///
    /// # Errors
    ///
    /// As [`Bundle::read`]; [`Why::Unreadable`] when it holds zero bytes, which no text does.
    pub fn text(&mut self, index: usize, limit: u64) -> Result<String, Why> {
        let bytes = self.read(index, limit)?;
        decode(bytes).ok_or_else(|| Why::Unreadable(String::from("no text")))
    }

    /// What the JSON of entry `index` weighs in memory, in the units of `limits::MAX_JSON_WEIGHT`: its commas and opening brackets outside of
    /// texts, counted while it streams by.
    ///
    /// # Errors
    ///
    /// Why the entry cannot be read; the stop of the token as the inner error.
    pub fn json_weight(&mut self, index: usize, token: &Token) -> Result<Result<u64, Stop>, Why> {
        self.with_reader(index, |reader| {
            let mut buffer = vec![0u8; 256 * 1024];
            let (mut count, mut text, mut escape) = (0u64, false, false);
            loop {
                if let Err(stop) = token.check() {
                    return Ok(Err(stop));
                }
                let n = reader.read(&mut buffer).map_err(|e| Why::Unreadable(e.to_string()))?;
                if n == 0 {
                    return Ok(Ok(count));
                }
                for byte in &buffer[..n] {
                    match (text, escape, byte) {
                        (true, true, _) => escape = false,
                        (true, false, b'\\') => escape = true,
                        (_, _, b'"') => text = !text,
                        (false, _, b',') => count += 1,
                        (false, _, b'[') => count += 5,
                        (false, _, b'{') => count += 20,
                        _ => {}
                    }
                }
            }
        })?
    }

    /// The start of an entry, at most `max` bytes: enough to see what it is.
    #[must_use]
    pub fn peek(&mut self, index: usize, max: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        let limit = u64::try_from(max).unwrap_or(u64::MAX);
        let read = self.with_reader(index, |reader| reader.take(limit).read_to_end(&mut bytes));
        match read {
            Ok(Ok(_)) => bytes,
            _ => Vec::new(),
        }
    }

    /// Whether entry `index` comes out of a zip (else it is a file of the disk).
    #[must_use]
    pub fn is_zipped(&self, index: usize) -> bool {
        self.entries.get(index).is_some_and(|e| matches!(e.place, Place::Zip { .. }))
    }

    /// The bytes all picked files say they hold.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.entries.iter().fold(0u64, |sum, e| sum.saturating_add(e.size))
    }
}

/// The bytes of a text file as text ([`Bundle::text`]); `None` for bytes that are none.
#[must_use]
pub fn decode(bytes: Vec<u8>) -> Option<String> {
    let wide = |rest: &[u8], big: bool| {
        let units: Vec<u16> =
            rest.chunks_exact(2).map(|p| if big { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) }).collect();
        String::from_utf16(&units).ok()
    };
    let text = match bytes.as_slice() {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).ok()?,
        [0xFF, 0xFE, rest @ ..] => wide(rest, false)?,
        [0xFE, 0xFF, rest @ ..] => wide(rest, true)?,
        _ => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => e.into_bytes().into_iter().map(cp1252).collect(),
        },
    };
    if text.contains('\0') {
        return None;
    }
    Some(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The character of a byte in Windows-1252, a superset of Latin-1's printable half.
fn cp1252(byte: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018,
        0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    match byte {
        0x80..=0x9F => HIGH.get(usize::from(byte - 0x80)).and_then(|c| char::from_u32(u32::from(*c))).unwrap_or(char::REPLACEMENT_CHARACTER),
        byte => char::from(byte),
    }
}

/// Whether the zip at `path` is an export this crate reads (its names tell): a folder of downloads holds other zips too, and those are
/// files.
fn export_zip(path: &Path) -> bool {
    let Ok(file) = File::open(path) else { return false };
    let Ok(zip) = ZipArchive::new(BufReader::new(file)) else { return false };
    let meta = zip.metadata();
    let names: Vec<String> = (0..meta.len().min(2_000))
        .filter_map(|i| meta.entry(i).ok().and_then(|e| e.name().ok().map(|n| n.into_owned())))
        .filter_map(|raw| entry_path(&raw))
        .collect();
    let only_zips = !names.is_empty() && names.iter().all(|n| extension(n) == "zip" || base(n) == "index.html") && names.iter().any(|n| extension(n) == "zip");
    only_zips && names.iter().any(|n| base(n).starts_with("ExportBlock-"))
        || names.iter().any(|n| {
            n.starts_with("Takeout/")
                || folder(n).split('/').any(|f| f.starts_with("iCloud Notes"))
                || base(n) == "_chat.txt"
                || crate::sources::chat_name(base(n)).is_some()
                || crate::sources::notion_id(base(n)).is_some()
                || crate::sources::todoist_project(base(n)).is_some()
        })
}

/// A reader that gives exactly the bytes the archive promised: one byte more, or an end before, is an error.
struct Exact<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Exact<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            // the end must be here: the inner reader checks its checksum when it is asked past the last byte
            let mut one = [0u8; 1];
            return match self.inner.read(&mut one)? {
                0 => Ok(0),
                _ => Err(io::Error::new(io::ErrorKind::InvalidData, "it holds more bytes than the archive says")),
            };
        }
        let room = usize::try_from(self.left).unwrap_or(usize::MAX).min(buf.len());
        let n = self.inner.read(&mut buf[..room])?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "it holds fewer bytes than the archive says"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

#[cfg(test)]
#[path = "archive_test.rs"]
mod archive_test;
