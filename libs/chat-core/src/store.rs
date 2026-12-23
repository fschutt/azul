//! A conversation kept on this device: sealed segments, each written once.
//!
//! ```text
//! <root>/chat/spaces.sealed                      the index of the spaces, sealed
//! <root>/chat/unsent.sealed                      the ids of the records that have not left this device yet, sealed
//! <root>/chat/<room>/<writer>/<seq>.seg          up to 200 records, sealed; <seq> is when it was written (ms), 13 digits
//! ```
//!
//! A segment is never changed, so a copy of the folder at any moment is a complete store, and the backup (`backup`) can
//! write the same file names into a team drive. A segment that does not read (another key, a cut file, a newer format) is
//! counted and passed over; the rest loads.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use azul_room_core::crypto::is_id;

use crate::limits::MAX_SEGMENT_RECORDS;
use crate::record::Record;
use crate::seal::{self, SealError, SealKey};
use crate::space::Index;

/// Why the store did not read or write.
#[derive(Debug)]
pub enum StoreError {
    /// A name that is no room id or no device id (it would leave the folder).
    BadName(String),
    Io(String),
    Seal(SealError),
    Json(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::BadName(n) => write!(f, "not a name of the store: {n:?}"),
            StoreError::Io(e) => write!(f, "{e}"),
            StoreError::Seal(e) => write!(f, "{e}"),
            StoreError::Json(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<SealError> for StoreError {
    fn from(e: SealError) -> StoreError {
        StoreError::Seal(e)
    }
}

/// What a conversation's segments held.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    /// Every record once, oldest first.
    pub records: Vec<Record>,
    /// Segments that did not read.
    pub skipped: usize,
}

/// Whether `name` can be a folder of the store: a room id, or a device id (letters, digits, `-` and `_`).
pub fn is_room_name(name: &str) -> bool {
    is_id(name)
}

/// A device id as a folder name.
pub fn is_writer_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 96 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The file name of segment `seq`.
pub fn segment_name(seq: u64) -> String {
    format!("{seq:013}.seg")
}

/// The number a segment file name carries.
pub fn segment_seq(name: &str) -> Option<u64> {
    let stem = name.strip_suffix(".seg")?;
    (stem.len() == 13 && stem.bytes().all(|b| b.is_ascii_digit())).then(|| stem.parse().ok()).flatten()
}

/// Where the segment belongs: the context its seal is bound to.
pub fn segment_context(room: &str, writer: &str, seq: u64) -> String {
    format!("chat/{room}/{writer}/{}", segment_name(seq))
}

/// The number of the segment after `last` (0: there is none). It is the time, so that a folder which starts again (the conversation was left
/// and joined again, the data folder was lost) never uses a number twice: the backup knows a segment by its number, and one counted from 1
/// would pass for the one that is in the drive from before.
fn next_number(last: u64) -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    now.max(last.saturating_add(1))
}

/// `records` as one sealed segment for `context`.
pub fn encode_segment(key: &SealKey, context: &str, records: &[Record]) -> Result<Vec<u8>, StoreError> {
    let json = serde_json::to_vec(records).map_err(|e| StoreError::Json(e.to_string()))?;
    Ok(seal::seal(key, context, &json)?)
}

/// The records of a segment made by [`encode_segment`].
pub fn decode_segment(key: &SealKey, context: &str, bytes: &[u8]) -> Result<Vec<Record>, StoreError> {
    let json = seal::open(key, context, bytes)?;
    serde_json::from_slice(&json).map_err(|e| StoreError::Json(e.to_string()))
}

/// The records of several loads as one list: every id once, oldest first.
pub fn merged(parts: impl IntoIterator<Item = Vec<Record>>) -> Vec<Record> {
    let mut by_id: BTreeMap<String, Record> = BTreeMap::new();
    for part in parts {
        for r in part {
            by_id.entry(r.id.clone()).or_insert(r);
        }
    }
    let mut out: Vec<Record> = by_id.into_values().collect();
    out.sort_by(|a, b| a.order().cmp(&b.order()));
    out
}

/// The store of one device.
pub struct Store {
    root: PathBuf,
    key: SealKey,
    writer: String,
    /// The newest segment of this device in each room, once it is known.
    last: HashMap<String, u64>,
}

/// The most indexes that are kept beside the store ([`Store::set_index_aside`]).
const MAX_ASIDE: usize = 100;

fn io(e: std::io::Error) -> StoreError {
    StoreError::Io(e.to_string())
}

/// Writes `bytes` to `path` through a temporary file next to it, so a cut write leaves no half segment. It is on the disk when this
/// returns: the author of a message and the service hear so next, and the service then deletes it.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = fs::File::create(&tmp).map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    file.sync_all().map_err(io)?;
    drop(file);
    fs::rename(&tmp, path).map_err(io)?;
    // the new name as well; a folder cannot be opened like this everywhere
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        fs::File::open(dir).and_then(|dir| dir.sync_all()).map_err(io)?;
    }
    Ok(())
}

impl Store {
    /// The store at `root` for the device `writer`, sealed under `key`.
    pub fn open(root: impl Into<PathBuf>, key: SealKey, writer: &str) -> Result<Store, StoreError> {
        if !is_writer_name(writer) {
            return Err(StoreError::BadName(writer.to_string()));
        }
        Ok(Store { root: root.into(), key, writer: writer.to_string(), last: HashMap::new() })
    }

    pub fn writer(&self) -> &str {
        &self.writer
    }

    fn chat_dir(&self) -> PathBuf {
        self.root.join("chat")
    }

    fn room_dir(&self, room: &str) -> Result<PathBuf, StoreError> {
        if !is_room_name(room) {
            return Err(StoreError::BadName(room.to_string()));
        }
        Ok(self.chat_dir().join(room))
    }

    /// The segments in a writer's folder, by number; none when there is no folder.
    fn segments_in(dir: &Path) -> Result<Vec<(u64, PathBuf)>, StoreError> {
        let rd = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io(e)),
        };
        let mut out: Vec<(u64, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                segment_seq(&name).map(|n| (n, e.path()))
            })
            .collect();
        out.sort();
        Ok(out)
    }

    /// Writes `records` as new segments of this device's folder of `room` (up to 200 records each); how many segments. When one of them
    /// cannot be written, the ones before it are there and stay.
    pub fn append(&mut self, room: &str, records: &[Record]) -> Result<usize, StoreError> {
        let dir = self.room_dir(room)?.join(&self.writer);
        let mut last = match self.last.get(room) {
            Some(n) => *n,
            None => Self::segments_in(&dir)?.last().map_or(0, |(n, _)| *n),
        };
        let mut written = 0;
        for chunk in records.chunks(MAX_SEGMENT_RECORDS) {
            let seq = next_number(last);
            let context = segment_context(room, &self.writer, seq);
            let bytes = encode_segment(&self.key, &context, chunk)?;
            write_whole(&dir.join(segment_name(seq)), &bytes)?;
            last = seq;
            self.last.insert(room.to_string(), last);
            written += 1;
        }
        Ok(written)
    }

    /// Every record of `room` this device holds: all writer folders, every id once, oldest first.
    pub fn load(&self, room: &str) -> Result<Loaded, StoreError> {
        let dir = self.room_dir(room)?;
        let mut parts = Vec::new();
        let mut skipped = 0;
        let writers = match fs::read_dir(&dir) {
            Ok(writers) => writers,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::default()),
            Err(e) => return Err(io(e)),
        };
        let mut writers: Vec<(String, PathBuf)> = writers
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .filter(|(name, _)| is_writer_name(name))
            .collect();
        writers.sort();
        for (writer, path) in writers {
            for (seq, file) in Self::segments_in(&path)? {
                let context = segment_context(room, &writer, seq);
                match fs::read(&file).map_err(io).and_then(|b| decode_segment(&self.key, &context, &b)) {
                    Ok(records) => parts.push(records),
                    Err(_) => skipped += 1,
                }
            }
        }
        Ok(Loaded { records: merged(parts), skipped })
    }

    /// The rooms this device holds segments of.
    pub fn rooms(&self) -> Vec<String> {
        let Ok(rd) = fs::read_dir(self.chat_dir()) else { return Vec::new() };
        let mut out: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| is_room_name(n))
            .collect();
        out.sort();
        out
    }

    /// The segment numbers of this device's own folder of `room`.
    pub fn own_segments(&self, room: &str) -> Result<Vec<u64>, StoreError> {
        let dir = self.room_dir(room)?.join(&self.writer);
        Ok(Self::segments_in(&dir)?.into_iter().map(|(n, _)| n).collect())
    }

    /// The records of one of this device's own segments (the backup copies them).
    pub fn read_own_segment(&self, room: &str, seq: u64) -> Result<Vec<Record>, StoreError> {
        let path = self.room_dir(room)?.join(&self.writer).join(segment_name(seq));
        let bytes = fs::read(&path).map_err(io)?;
        decode_segment(&self.key, &segment_context(room, &self.writer, seq), &bytes)
    }

    /// Forgets a conversation: its folder goes. The number of its last segment stays known: who joins again goes on after it, whatever
    /// the clock says.
    pub fn forget(&mut self, room: &str) -> Result<(), StoreError> {
        let dir = self.room_dir(room)?;
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io(e)),
        }
    }

    // ---- the index ----

    fn index_path(&self) -> PathBuf {
        self.chat_dir().join("spaces.sealed")
    }

    /// The index of the spaces; an empty one when there is none yet. An index that does not read is an error the window says.
    pub fn read_index(&self) -> Result<Index, StoreError> {
        let bytes = match fs::read(self.index_path()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Index::default()),
            Err(e) => return Err(io(e)),
        };
        let json = seal::open(&self.key, "chat/spaces", &bytes)?;
        serde_json::from_slice(&json).map_err(|e| StoreError::Json(e.to_string()))
    }

    /// An index that does not read under this key (another key, a damaged file) is put beside the store under another name, so that
    /// the next write does not take its place: it is the only list of the conversations it names.
    pub fn set_index_aside(&self) -> Result<PathBuf, StoreError> {
        let from = self.index_path();
        let free = (1..=MAX_ASIDE).map(|n| self.chat_dir().join(format!("spaces-{n}.unread"))).find(|to| !to.exists());
        let to = free.ok_or_else(|| StoreError::Io(String::from("too many lists of conversations that do not read")))?;
        fs::rename(&from, &to).map_err(io)?;
        Ok(to)
    }

    pub fn write_index(&self, index: &Index) -> Result<(), StoreError> {
        let json = serde_json::to_vec(index).map_err(|e| StoreError::Json(e.to_string()))?;
        let bytes = seal::seal(&self.key, "chat/spaces", &json)?;
        write_whole(&self.index_path(), &bytes)
    }

    // ---- what has not been sent ----

    fn unsent_path(&self) -> PathBuf {
        self.chat_dir().join("unsent.sealed")
    }

    /// The ids of the records that had not left this device, by room; none when the file is not there or does not read.
    pub fn read_unsent(&self) -> BTreeMap<String, Vec<String>> {
        fs::read(self.unsent_path())
            .ok()
            .and_then(|bytes| seal::open(&self.key, "chat/unsent", &bytes).ok())
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default()
    }

    /// Keeps the ids of the records that have not left this device (their text is in the segments).
    pub fn write_unsent(&self, unsent: &BTreeMap<String, Vec<String>>) -> Result<(), StoreError> {
        let json = serde_json::to_vec(unsent).map_err(|e| StoreError::Json(e.to_string()))?;
        let bytes = seal::seal(&self.key, "chat/unsent", &json)?;
        write_whole(&self.unsent_path(), &bytes)
    }
}

#[cfg(test)]
#[path = "store_test.rs"]
mod store_test;
