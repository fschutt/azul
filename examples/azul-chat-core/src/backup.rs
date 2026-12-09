//! The backup of the conversations into a team drive, and the restore from it.
//!
//! ```text
//! chat/<room>/<writer>/<seq>.seg      the segments of the store, sealed under the history key, one folder per device
//! chat/spaces/<writer>.sealed         the device's index of spaces, sealed under the history key
//! ```
//!
//! Each device writes its own folder only, so two devices never write the same file and a sync tool has no conflict to
//! solve. A segment is written once. The history key is one secret per person (kept in the drive's vault and in the
//! devices' keyrings), so a new device that has it reads every device's folders: `restore_room` lists all writer folders
//! and takes every id once. Without a drive nothing here runs and the chat works as before.

use std::fmt;

use azul_crypto::rng::{OsRng, Rng};
use azul_crypto::Secret;
use azul_storage::{Drive, DriveError, ListRequest};

use crate::seal::{self, SealError, SealKey};
use crate::space::Index;
use crate::store::{
    decode_segment, encode_segment, is_room_name, is_writer_name, merged, segment_context, segment_name, segment_seq, Loaded, Store,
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

    /// Copies the segments of `room` this device wrote that the drive does not have yet. Each is read from the store, and
    /// sealed again under the history key.
    pub fn push_room(&self, store: &Store, room: &str) -> Result<Pushed, BackupError> {
        if !is_room_name(room) {
            return Err(BackupError::Store(StoreError::BadName(room.to_string())));
        }
        let (_, there) = self.names_in(&format!("{ROOT}/{room}/{}/", self.writer))?;
        let there: Vec<u64> = there.iter().filter_map(|n| segment_seq(n)).collect();
        let mut out = Pushed::default();
        for seq in store.own_segments(room)? {
            if there.contains(&seq) {
                out.there += 1;
                continue;
            }
            let records = store.read_own_segment(room, seq)?;
            let context = segment_context(room, &self.writer, seq);
            let bytes = encode_segment(&self.key, &context, &records)?;
            self.drive.put(&self.key_of(room, &self.writer, seq), &bytes).map_err(drive)?;
            out.segments += 1;
        }
        Ok(out)
    }

    /// How many segments of `room` the drive lacks (what the status says is waiting).
    pub fn waiting(&self, store: &Store, room: &str) -> Result<usize, BackupError> {
        let (_, there) = self.names_in(&format!("{ROOT}/{room}/{}/", self.writer))?;
        let there: Vec<u64> = there.iter().filter_map(|n| segment_seq(n)).collect();
        Ok(store.own_segments(room)?.into_iter().filter(|s| !there.contains(s)).count())
    }

    /// The device's index of spaces, sealed, into the drive.
    pub fn push_index(&self, index: &Index) -> Result<(), BackupError> {
        let json = serde_json::to_vec(index).map_err(|e| BackupError::Store(StoreError::Json(e.to_string())))?;
        let bytes = seal::seal(&self.key, &format!("{ROOT}/spaces/{}", self.writer), &json)?;
        self.drive.put(&format!("{ROOT}/spaces/{}.sealed", self.writer), &bytes).map_err(drive)
    }

    /// Every room of the drive.
    pub fn rooms(&self) -> Result<Vec<String>, BackupError> {
        let (folders, _) = self.names_in(&format!("{ROOT}/"))?;
        let mut rooms: Vec<String> = folders.into_iter().filter(|f| is_room_name(f)).collect();
        rooms.sort();
        Ok(rooms)
    }

    /// Every record of `room` in the drive, from every device's folder: each id once, oldest first. A segment that does not
    /// read (another key, a cut upload) is counted.
    pub fn restore_room(&self, room: &str) -> Result<Loaded, BackupError> {
        if !is_room_name(room) {
            return Err(BackupError::Store(StoreError::BadName(room.to_string())));
        }
        let (writers, _) = self.names_in(&format!("{ROOT}/{room}/"))?;
        let mut parts = Vec::new();
        let mut skipped = 0;
        for writer in writers.iter().filter(|w| is_writer_name(w)) {
            let (_, files) = self.names_in(&format!("{ROOT}/{room}/{writer}/"))?;
            let mut seqs: Vec<u64> = files.iter().filter_map(|n| segment_seq(n)).collect();
            seqs.sort_unstable();
            for seq in seqs {
                let read = self
                    .drive
                    .get(&self.key_of(room, writer, seq))
                    .map_err(drive)
                    .map_err(|e| StoreError::Io(e.to_string()))
                    .and_then(|bytes| decode_segment(&self.key, &segment_context(room, writer, seq), &bytes));
                match read {
                    Ok(records) => parts.push(records),
                    Err(_) => skipped += 1,
                }
            }
        }
        Ok(Loaded { records: merged(parts), skipped })
    }

    /// The indexes of all devices, joined.
    pub fn restore_index(&self) -> Result<Index, BackupError> {
        let (_, files) = self.names_in(&format!("{ROOT}/spaces/"))?;
        let mut index = Index::default();
        for file in files {
            let Some(writer) = file.strip_suffix(".sealed").filter(|w| is_writer_name(w)) else { continue };
            let bytes = self.drive.get(&format!("{ROOT}/spaces/{file}")).map_err(drive)?;
            let Ok(json) = seal::open(&self.key, &format!("{ROOT}/spaces/{writer}"), &bytes) else { continue };
            if let Ok(theirs) = serde_json::from_slice::<Index>(&json) {
                index.merge(&theirs);
            }
        }
        Ok(index)
    }
}

#[cfg(test)]
#[path = "backup_test.rs"]
mod backup_test;
