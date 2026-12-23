//! The backup of the conversations into a team drive, and the restore from it.
//!
//! ```text
//! chat/<room>/<writer>/<seq>.seg      the segments of the store, sealed under the history key, one folder per device
//! chat/spaces/<writer>.sealed         the device's index of spaces, sealed under the history key
//! ```
//!
//! Each device writes its own folder only, so two devices never write the same file and a sync tool has no conflict to
//! solve. A segment is written once, unless the folder is not known to be under this key ([`Backup::already`]). The index is written over,
//! with what the one before listed and this device neither has nor let go ([`Index::take_back`]): a device that lost its data does not take
//! the last list of its conversations away. The history key is one secret per person (kept in the drive's vault and in the
//! devices' keyrings), so a new device that has it reads every device's folders: `restore` lists all writer folders
//! and takes every id once. Without a drive nothing here runs and the chat works as before.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use azul_crypto::header::HeaderError;
use azul_crypto::rng::{OsRng, Rng};
use azul_crypto::{CryptoError, Secret};
use azul_storage::{Drive, DriveError, ListRequest};

use crate::record::Record;
use crate::seal::{self, SealError, SealKey};
use crate::space::Index;
use crate::store::{
    decode_segment, encode_segment, is_room_name, is_writer_name, merged, segment_context, segment_name, segment_seq, Store,
    StoreError,
};

/// The folder of the chat in a team drive.
pub const ROOT: &str = "chat";

/// What the backup refused or could not do.
#[derive(Debug)]
pub enum BackupError {
    Drive(String),
    Store(StoreError),
    Seal(SealError),
    /// No random bytes for a new history key.
    NoRandom,
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackupError::Drive(e) => write!(f, "{e}"),
            BackupError::Store(e) => write!(f, "{e}"),
            BackupError::Seal(e) => write!(f, "{e}"),
            BackupError::NoRandom => write!(f, "no random bytes"),
        }
    }
}

impl std::error::Error for BackupError {}

impl From<StoreError> for BackupError {
    fn from(e: StoreError) -> BackupError {
        BackupError::Store(e)
    }
}

impl From<SealError> for BackupError {
    fn from(e: SealError) -> BackupError {
        BackupError::Seal(e)
    }
}

fn drive(e: DriveError) -> BackupError {
    BackupError::Drive(e.to_string())
}

/// A new history key: 32 random bytes, to be kept in the drive's vault and the keyring.
pub fn new_history_secret() -> Result<[u8; 32], BackupError> {
    let mut bytes = [0u8; 32];
    OsRng.fill(&mut bytes).map_err(|_| BackupError::NoRandom)?;
    Ok(bytes)
}

/// A history key as a person copies it: eight groups of eight hex digits, `3f9a12bc-...`.
#[must_use]
pub fn history_key_text(secret: &[u8; 32]) -> String {
    let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    hex.as_bytes().chunks(8).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// The history key a person typed or pasted: spaces, dashes and the case do not matter. None for anything that is not 64 hex digits.
#[must_use]
pub fn parse_history_key(text: &str) -> Option<[u8; 32]> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'-').collect();
    if digits.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in digits.chunks(2).enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out[i] = (hi * 16 + lo) as u8;
    }
    Some(out)
}

/// The history key in memory: wiped when it is dropped. It is what the backup of a person's devices is sealed under, kept in each
/// device's keyring and written down by the person (the key text), so a new device that is given it reads the whole history.
pub struct HistoryKey {
    secret: Secret<32>,
}

impl HistoryKey {
    pub fn from_bytes(bytes: [u8; 32]) -> HistoryKey {
        HistoryKey { secret: Secret::new(bytes) }
    }

    /// A new random key.
    pub fn generate() -> Result<HistoryKey, BackupError> {
        Ok(HistoryKey::from_bytes(new_history_secret()?))
    }

    /// The key a person typed or pasted (`parse_history_key`).
    #[must_use]
    pub fn parse(text: &str) -> Option<HistoryKey> {
        parse_history_key(text).map(HistoryKey::from_bytes)
    }

    /// The key as the person copies it.
    #[must_use]
    pub fn text(&self) -> String {
        history_key_text(self.secret.expose())
    }

    /// The key's bytes, for the backup that seals under it.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.secret.expose()
    }

    /// A second copy of the key (a thread that runs the backup holds its own).
    #[must_use]
    pub fn duplicate(&self) -> HistoryKey {
        HistoryKey::from_bytes(*self.secret.expose())
    }
}

/// What one push did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Pushed {
    /// Segments written to the drive.
    pub segments: usize,
    /// Segments of the store that were on the drive already.
    pub there: usize,
    /// Segments of the store that do not read here: they are in no copy.
    pub unread: usize,
}

/// What this device's folder in the drive holds from earlier copies.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Already {
    /// Segments under this history key: they stay as they are.
    Ours,
    /// Nothing, or segments of which nobody knows whether this key opens them: a copy that stopped in the middle, or a key that was lost
    /// and replaced. Every segment is written again.
    Unproven,
}

/// What the drive gave back.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The indexes of the devices under this key, joined.
    pub index: Index,
    /// The conversations, each with every record once, oldest first.
    pub rooms: Vec<(String, Vec<Record>)>,
    /// What the devices under this key let go: a conversation of these is missing in the index on purpose.
    pub gone: BTreeSet<String>,
    /// Devices this key opens something of.
    pub opened: usize,
    /// Pieces that did not read or are damaged (a cut upload).
    pub skipped: usize,
    /// Pieces that a newer version wrote.
    pub newer: usize,
    /// Devices of which this key opens nothing: another person's, or under a key of before.
    pub others: usize,
}

/// What the pieces of a device were.
#[derive(Debug, Default, Clone, Copy)]
struct Tally {
    opened: usize,
    damaged: usize,
    newer: usize,
    /// Under another key.
    foreign: usize,
}

/// Why a piece gave nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shut {
    OtherKey,
    Newer,
    Damaged,
}

impl From<&SealError> for Shut {
    fn from(e: &SealError) -> Shut {
        match e {
            SealError::OtherKey => Shut::OtherKey,
            SealError::Header(HeaderError::TooNew { .. } | HeaderError::UnknownSuite(_)) | SealError::Crypto(CryptoError::UnknownSuite(_)) => Shut::Newer,
            SealError::Header(_) | SealError::Crypto(_) | SealError::NoSuite => Shut::Damaged,
        }
    }
}

impl From<&StoreError> for Shut {
    fn from(e: &StoreError) -> Shut {
        match e {
            StoreError::Seal(e) => Shut::from(e),
            StoreError::BadName(_) | StoreError::Io(_) | StoreError::Json(_) => Shut::Damaged,
        }
    }
}

impl Tally {
    fn shut(&mut self, why: Shut) {
        match why {
            Shut::OtherKey => self.foreign += 1,
            Shut::Newer => self.newer += 1,
            Shut::Damaged => self.damaged += 1,
        }
    }
}

/// This device's own index in the drive.
enum OwnIndex {
    None,
    /// It does not open: another key, a newer version, or damage. These are its bytes.
    Shut(Vec<u8>),
    Here(Index),
}

/// Between the device and the number of an index that did not open when the device wrote its next one ([`Backup::push_index`]).
const BEFORE: &str = ".before-";

/// The most of them.
const MAX_BEFORE: usize = 20;

/// The device whose index `file` is, also one of before.
fn index_writer(file: &str) -> Option<&str> {
    let name = file.strip_suffix(".sealed")?;
    let writer = name.split_once(BEFORE).map_or(name, |(writer, _)| writer);
    is_writer_name(writer).then_some(writer)
}

/// The backup of one device into one drive.
pub struct Backup<'a> {
    drive: &'a dyn Drive,
    key: SealKey,
    writer: String,
}

impl<'a> Backup<'a> {
    /// The backup of the device `writer` into `drive`, sealed under the history key `secret`.
    pub fn new(drive: &'a dyn Drive, secret: &[u8], writer: &str) -> Result<Backup<'a>, BackupError> {
        if !is_writer_name(writer) {
            return Err(BackupError::Store(StoreError::BadName(writer.to_string())));
        }
        Ok(Backup { drive, key: SealKey::derive(secret, "azchat/backup/v1")?, writer: writer.to_string() })
    }

    fn key_of(&self, room: &str, writer: &str, seq: u64) -> String {
        format!("{ROOT}/{room}/{writer}/{}", segment_name(seq))
    }

    /// The names under a folder of the drive: its sub-folders and its objects' file names.
    fn names_in(&self, prefix: &str) -> Result<(Vec<String>, Vec<String>), BackupError> {
        let mut folders = Vec::new();
        let mut files = Vec::new();
        let mut request = ListRequest { prefix: prefix.to_string(), delimiter: Some(String::from("/")), ..ListRequest::default() };
        loop {
            let page = self.drive.list(&request).map_err(drive)?;
            for f in &page.folders {
                if let Some(name) = f.strip_prefix(prefix).map(|n| n.trim_end_matches('/')) {
                    if !name.is_empty() {
                        folders.push(name.to_string());
                    }
                }
            }
            for o in &page.objects {
                if let Some(name) = o.key.strip_prefix(prefix) {
                    if !name.contains('/') {
                        files.push(name.to_string());
                    }
                }
            }
            match page.next {
                Some(next) => request.continuation = Some(next),
                None => break,
            }
        }
        Ok((folders, files))
    }

    fn index_key(&self) -> String {
        format!("{ROOT}/spaces/{}.sealed", self.writer)
    }

    fn own_index(&self) -> Result<OwnIndex, BackupError> {
        match self.drive.get(&self.index_key()) {
            Ok(bytes) => Ok(match self.open_index(&self.writer, &bytes) {
                Ok(index) => OwnIndex::Here(index),
                Err(_) => OwnIndex::Shut(bytes), // drop: the bytes are kept beside the next index
            }),
            Err(DriveError::NotFound { .. }) => Ok(OwnIndex::None),
            Err(e) => Err(drive(e)),
        }
    }

    fn open_index(&self, writer: &str, bytes: &[u8]) -> Result<Index, StoreError> {
        let json = seal::open(&self.key, &format!("{ROOT}/spaces/{writer}"), bytes)?;
        serde_json::from_slice(&json).map_err(|e| StoreError::Json(e.to_string()))
    }

    /// Under which key this device's folder is: its index is written last, so one that opens speaks for the segments.
    pub fn already(&self) -> Result<Already, BackupError> {
        Ok(match self.own_index()? {
            OwnIndex::Here(_) => Already::Ours,
            OwnIndex::None | OwnIndex::Shut(_) => Already::Unproven,
        })
    }

    /// Copies the segments of `room` this device wrote that the drive does not have yet. Each is read from the store, and
    /// sealed again under the history key. One that does not read is counted and passed over.
    pub fn push_room(&self, store: &Store, room: &str, already: Already) -> Result<Pushed, BackupError> {
        if !is_room_name(room) {
            return Err(BackupError::Store(StoreError::BadName(room.to_string())));
        }
        let there: Vec<u64> = match already {
            Already::Ours => self.names_in(&format!("{ROOT}/{room}/{}/", self.writer))?.1.iter().filter_map(|n| segment_seq(n)).collect(),
            Already::Unproven => Vec::new(),
        };
        let mut out = Pushed::default();
        for seq in store.own_segments(room)? {
            if there.contains(&seq) {
                out.there += 1;
                continue;
            }
            let Ok(records) = store.read_own_segment(room, seq) else {
                out.unread += 1;
                continue;
            };
            let context = segment_context(room, &self.writer, seq);
            let bytes = encode_segment(&self.key, &context, &records)?;
            self.drive.put(&self.key_of(room, &self.writer, seq), &bytes).map_err(drive)?;
            out.segments += 1;
        }
        Ok(out)
    }

    /// The device's index of spaces, sealed, into the drive, with what the one there lists and `index` has lost. One that does not open
    /// is kept beside it: the key of before may turn up.
    pub fn push_index(&self, index: &Index) -> Result<(), BackupError> {
        let mut whole = index.clone();
        match self.own_index()? {
            OwnIndex::Here(before) => whole.take_back(&before),
            OwnIndex::None => {}
            OwnIndex::Shut(bytes) => self.keep_beside(&bytes)?,
        }
        let json = serde_json::to_vec(&whole).map_err(|e| BackupError::Store(StoreError::Json(e.to_string())))?;
        let bytes = seal::seal(&self.key, &format!("{ROOT}/spaces/{}", self.writer), &json)?;
        self.drive.put(&self.index_key(), &bytes).map_err(drive)
    }

    fn keep_beside(&self, bytes: &[u8]) -> Result<(), BackupError> {
        let (_, files) = self.names_in(&format!("{ROOT}/spaces/"))?;
        let name = |n: usize| format!("{}{BEFORE}{n}.sealed", self.writer);
        let free = (1..=MAX_BEFORE).map(name).find(|name| !files.contains(name));
        // twenty lost keys: the newest takes the last place
        let name = free.unwrap_or_else(|| name(MAX_BEFORE));
        self.drive.put(&format!("{ROOT}/spaces/{name}"), bytes).map_err(drive)
    }

    /// Everything in the drive that this key opens, from every device's folder.
    pub fn restore(&self) -> Result<Found, BackupError> {
        let mut devices: BTreeMap<String, Tally> = BTreeMap::new();
        let mut found = Found::default();
        self.read_indexes(&mut devices, &mut found)?;
        let (folders, _) = self.names_in(&format!("{ROOT}/"))?;
        let mut rooms: Vec<String> = folders.into_iter().filter(|f| is_room_name(f)).collect();
        rooms.sort();
        for room in rooms {
            let records = self.read_room(&room, &mut devices)?;
            found.rooms.push((room, records));
        }
        for device in devices.values() {
            found.skipped += device.damaged;
            found.newer += device.newer;
            if device.opened > 0 {
                found.opened += 1;
                found.skipped += device.foreign;
            } else if device.foreign > 0 {
                found.others += 1;
            }
        }
        Ok(found)
    }

    fn read_room(&self, room: &str, devices: &mut BTreeMap<String, Tally>) -> Result<Vec<Record>, BackupError> {
        let (writers, _) = self.names_in(&format!("{ROOT}/{room}/"))?;
        let mut parts = Vec::new();
        for writer in writers.iter().filter(|w| is_writer_name(w)) {
            let (_, files) = self.names_in(&format!("{ROOT}/{room}/{writer}/"))?;
            let mut seqs: Vec<u64> = files.iter().filter_map(|n| segment_seq(n)).collect();
            seqs.sort_unstable();
            for seq in seqs {
                let device = devices.entry(writer.clone()).or_default();
                // one piece that does not read is no reason to give the rest up
                let Ok(bytes) = self.drive.get(&self.key_of(room, writer, seq)) else {
                    device.shut(Shut::Damaged);
                    continue;
                };
                match decode_segment(&self.key, &segment_context(room, writer, seq), &bytes) {
                    Ok(records) => {
                        device.opened += 1;
                        parts.push(records);
                    }
                    Err(e) => device.shut(Shut::from(&e)),
                }
            }
        }
        Ok(merged(parts))
    }

    fn read_indexes(&self, devices: &mut BTreeMap<String, Tally>, found: &mut Found) -> Result<(), BackupError> {
        let (_, files) = self.names_in(&format!("{ROOT}/spaces/"))?;
        let mut before = Vec::new();
        for file in files {
            let Some(writer) = index_writer(&file) else { continue };
            if file.contains(BEFORE) {
                // one of before: it counts for nothing when it does not open
                let index = self.drive.get(&format!("{ROOT}/spaces/{file}")).ok().and_then(|bytes| self.open_index(writer, &bytes).ok()); // drop: it is under a key of before
                before.extend(index);
                continue;
            }
            let device = devices.entry(writer.to_string()).or_default();
            let Ok(bytes) = self.drive.get(&format!("{ROOT}/spaces/{file}")) else {
                device.shut(Shut::Damaged);
                continue;
            };
            match self.open_index(writer, &bytes) {
                Ok(theirs) => {
                    device.opened += 1;
                    found.index.merge(&theirs);
                    found.gone.extend(theirs.gone);
                }
                Err(e) => device.shut(Shut::from(&e)),
            }
        }
        // They open again when their key is back: what was let go since then does not come back with them.
        for mut theirs in before {
            theirs.spaces.retain(|space| !found.gone.contains(&space.id));
            theirs.blocked.retain(|device| !found.gone.contains(device));
            found.index.merge(&theirs);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "backup_test.rs"]
mod backup_test;
