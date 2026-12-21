//! Moving a plaintext drive's files into its encrypted namespace, resumably (feature
//! `encryption`).
//!
//! A drive that was plaintext holds its files in its bucket under their names. Once the drive
//! is encrypted ([`crate::crypto::device::setup_new_drive`]), [`migrate`] moves every such file
//! through the [`EncryptedDrive`]: read in ranges of 8 MiB, written as an AZL1 object under a
//! random key (named in the index only, `Expect::Absent`), checked (the BLAKE3 the index keeps
//! against the one of the bytes read), then - only then - the plaintext object is deleted.
//!
//! Resumable: the caller saves the [`MigrationState`] after every file (a state file); a run
//! stopped half way (a crash, a closed laptop, `stop`) starts over by listing what is still
//! plaintext - the files moved are gone from the listing. A file a crash left half moved (in
//! the index, its plaintext not yet deleted) is finished: same bytes, the plaintext goes; other
//! bytes, both stay and the file is reported. A file that changes while it is moved keeps its
//! plaintext (the new bytes), its encrypted copy is taken back, and the next run moves it.
//!
//! Not plaintext files: the data objects (`data/<2 hex>/<32 hex>`) and the bucket's own
//! bookkeeping under `.azlin/` (the keys, the metadata repository). A folder marker becomes an
//! index marker. A key an encrypted drive cannot name (`..`, an empty segment, a backslash)
//! stays where it is and is reported.
//!
//! The other devices must have stopped writing plaintext (they see `.azlin/keys/` and open the
//! drive encrypted): a plaintext write between the last check and the delete would be lost.

// panic = "abort" in every shipped profile, and this module reads bytes other people wrote: no
// unwrap, expect, panic, todo or unreachable in its shipped code (ARCH28 RF50).
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::{
    collections::BTreeMap,
    io::{self, Read},
};

use azul_crypto::{ct::ct_eq, hash::Blake3Hasher};
use serde::{Deserialize, Serialize};

use crate::{
    crypto::ObjectId,
    encrypted::{EncryptedDrive, Expect},
    key::check_key,
    ops::list_all,
    transfer::CHUNK,
    verbs::retention,
    BatchDelete, ByteRange, Drive, DriveError, ObjectInfo,
};

/// The `format` of a saved state.
pub const STATE_FORMAT: &str = "azul-storage.migration";

/// Where a migration is: what the caller saves after every file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationState {
    pub format: String,
    /// Files moved (an interrupted move finished counts too).
    pub moved: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Plaintext keys left where they are, with why: shown to the user, not tried again.
    #[serde(default)]
    pub skipped: BTreeMap<String, String>,
    /// Every plaintext file was moved or skipped.
    #[serde(default)]
    pub done: bool,
}

impl Default for MigrationState {
    fn default() -> Self {
        MigrationState {
            format: STATE_FORMAT.to_string(),
            moved: 0,
            bytes: 0,
            skipped: BTreeMap::new(),
            done: false,
        }
    }
}

impl MigrationState {
    /// The state as the state file keeps it.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// A state file read back.
    pub fn from_json(text: &str) -> Result<MigrationState, DriveError> {
        let state: MigrationState = serde_json::from_str(text).map_err(|e| {
            DriveError::InvalidConfig(format!("not a migration state (line {})", e.line()))
        })?;
        if state.format != STATE_FORMAT {
            return Err(DriveError::InvalidConfig(format!(
                "not a migration state (format {:?})",
                state.format
            )));
        }
        Ok(state)
    }
}

/// Whether `key` of a bucket is a plaintext file of the drive (not its encrypted objects, not
/// its bookkeeping).
#[must_use]
pub fn is_plaintext_key(key: &str) -> bool {
    !key.starts_with(".azlin/") && ObjectId::from_bucket_key(key).is_none()
}

/// Whether `object` is a backup that a server made with `azdrive`, or the record beside one. It is
/// sealed already, to a key that is not the drive's, and `azdrive restore` reads it at its place in
/// the bucket: moved into the encryption, nobody would find it there. The name alone is not enough
/// (a file of the user may have it): a backup starts with the stream's magic. A record names a
/// server by a hash and nothing else.
///
/// # Errors
///
/// The bucket's, when the first bytes do not read.
fn is_server_backup(bucket: &dyn Drive, object: &ObjectInfo) -> Result<bool, DriveError> {
    if retention::parse_record(&object.key).is_some() {
        return Ok(true);
    }
    let magic = retention::MAGIC;
    let sealed_name = object.key.rsplit_once('.').is_some_and(|(_, end)| end == retention::EXTENSION);
    if !sealed_name || object.size < magic.len() as u64 {
        return Ok(false);
    }
    let first = bucket.get_range(&object.key, ByteRange::new(0, Some(magic.len() as u64 - 1)))?;
    Ok(first == magic)
}

/// An object read in ranged GETs of [`CHUNK`] bytes: one chunk in memory.
struct Ranges<'a> {
    drive: &'a dyn Drive,
    key: &'a str,
    size: u64,
    offset: u64,
    chunk: Vec<u8>,
    at: usize,
}

impl Read for Ranges<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.chunk.len() {
            if self.offset >= self.size {
                return Ok(0);
            }
            let end = (self.offset + CHUNK).min(self.size) - 1;
            self.chunk = self
                .drive
                .get_range(self.key, ByteRange::new(self.offset, Some(end)))
                .map_err(io::Error::other)?;
            if self.chunk.is_empty() {
                return Err(io::Error::other(format!(
                    "\"{}\" ended at byte {} of {}",
                    self.key, self.offset, self.size
                )));
            }
            self.offset += self.chunk.len() as u64;
            self.at = 0;
        }
        let n = buf.len().min(self.chunk.len() - self.at);
        buf[..n].copy_from_slice(&self.chunk[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// A reader that hashes what passes through it.
struct Hashing<R> {
    inner: R,
    hasher: Blake3Hasher,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

/// What became of one plaintext file.
enum Outcome {
    /// Moved: its bytes.
    Moved(u64),
    /// Left where it is: why.
    Skipped(String),
    /// It changed while it was moved: left for the next run.
    Again,
}

/// The BLAKE3 of the plaintext object `object`, streamed.
fn hash_of(bucket: &dyn Drive, object: &ObjectInfo) -> Result<[u8; 32], DriveError> {
    let mut reader = Hashing {
        inner: Ranges {
            drive: bucket,
            key: &object.key,
            size: object.size,
            offset: 0,
            chunk: Vec::new(),
            at: 0,
        },
        hasher: Blake3Hasher::new(),
    };
    io::copy(&mut reader, &mut io::sink())?;
    Ok(reader.hasher.snapshot())
}

/// Whether the plaintext object is still the version the listing showed.
fn unchanged(bucket: &dyn Drive, object: &ObjectInfo) -> Result<bool, DriveError> {
    let now = match bucket.head(&object.key) {
        Ok(now) => now,
        Err(DriveError::NotFound { .. }) => return Ok(false),
        Err(e) => return Err(e),
    };
    Ok(now.size == object.size && now.etag == object.etag && now.modified == object.modified)
}

/// Deletes the plaintext object `object` only while it is still the version the listing showed (its
/// entity tag; a drive that tells none has only the HEAD of [`unchanged`] before it): a file another
/// device saved under the name since the look beats the delete (X-DELTA-SYNC4-16). `Ok(false)`: it
/// changed, and stays.
///
/// What this guarantees and what it does not (X-DELTA-SYNC6-4): the plaintext bucket's version
/// delete is a check, then an act - a HEAD that compares the tag (the trait's `delete_many` of a
/// drive without a conditional delete, an S3 bucket's DeleteObjects after a HEAD per item: a
/// general-purpose bucket takes no condition on a delete). The window is the one round trip between
/// that HEAD and the DELETE: a plaintext object another device saves INSIDE it is deleted with the
/// old one, and the encrypted copy of the old bytes is then the only one left. Nothing closes that
/// window in the bucket; what keeps it from mattering is the module's premise - the other devices
/// have stopped writing plaintext (they see `.azlin/keys/` and open the drive encrypted) - and the
/// pin in `x_delta_sync6_4_*`, which says what is and is not guaranteed. Only an encrypted drive's
/// own `of_version` is one atomic index change, and this is not one.
fn delete_unchanged(bucket: &dyn Drive, object: &ObjectInfo) -> Result<bool, DriveError> {
    let item = match object.etag.as_deref() {
        Some(etag) => BatchDelete::new(&object.key).of_version(etag),
        None => BatchDelete::new(&object.key),
    };
    // ARCH30-4: needs Why::Superseded bound to the key it retires (a receipt that names the plaintext object
    // once its encrypted copy landed); until then the delete keeps `delete_many`.
    match bucket.delete_many(&[item]).into_iter().next() {
        Some(Ok(())) => Ok(true),
        Some(Err(DriveError::Conflict { .. })) => Ok(false),
        Some(Err(e)) => Err(e),
        None => Err(DriveError::Protocol(String::from(
            "the storage answered for fewer deletes than were asked",
        ))),
    }
}

/// Takes back the encrypted copy THIS run wrote of `key`: the entry that still names the object
/// `written` says (its tag is the object's id), and no other. Another device that has the drive open
/// encrypted may have saved the name since our write landed, and its newer entry is not ours to remove:
/// a delete by name took it (X-DELTA-SYNC6-8). A name that is another entry's now answers a conflict -
/// it stays; a name that is gone is gone.
///
/// # Errors
///
/// The index's or the bucket's, for an undo that could not be made: the plaintext stays and the next
/// run compares the bytes again.
fn undo_our_copy<D: Drive>(
    encrypted: &EncryptedDrive<D>,
    key: &str,
    written: &ObjectInfo,
) -> Result<(), DriveError> {
    // No object id, nothing that is certainly ours to take back.
    let Some(version) = written.etag.as_deref() else {
        return Ok(());
    };
    // ARCH30-4: needs a Refused that binds the object id our write returned (not the name): the undo of a
    // write that landed.
    match encrypted
        .delete_many(&[BatchDelete::new(key).of_version(version)])
        .into_iter()
        .next()
    {
        Some(Ok(()) | Err(DriveError::Conflict { .. })) => Ok(()),
        Some(Err(e)) => Err(e),
        None => Err(DriveError::Protocol(String::from(
            "the storage answered for fewer deletes than were asked",
        ))),
    }
}

/// Moves one plaintext file.
fn move_one<D: Drive>(
    encrypted: &EncryptedDrive<D>,
    object: &ObjectInfo,
) -> Result<Outcome, DriveError> {
    let bucket: &dyn Drive = encrypted.inner();
    let key = object.key.as_str();
    if key.ends_with('/') {
        return match encrypted.create_folder(key) {
            Ok(()) => {
                // ARCH30-4: needs Why::Superseded for a folder marker (no data object; the encrypted
                // marker landed first).
                bucket.delete(key)?;
                Ok(Outcome::Moved(0))
            }
            Err(DriveError::InvalidKey { reason, .. }) => Ok(Outcome::Skipped(format!(
                "an encrypted drive cannot name this folder: {reason}"
            ))),
            Err(e) => Err(e),
        };
    }
    if let Err(DriveError::InvalidKey { reason, .. }) = check_key(key) {
        return Ok(Outcome::Skipped(format!(
            "an encrypted drive cannot name this file: {reason}"
        )));
    }
    match encrypted.entry(key) {
        // An earlier run moved it and stopped before the delete - or the path was written
        // encrypted since: the bytes decide.
        Ok(entry) => {
            let hash = hash_of(bucket, object)?;
            let same = entry
                .object
                .as_ref()
                .is_some_and(|stored| ct_eq(&hash, &stored.blake3));
            if !same {
                return Ok(Outcome::Skipped(String::from(
                    "the encrypted drive has other contents under this name: both are kept",
                )));
            }
            if !unchanged(bucket, object)? || !delete_unchanged(bucket, object)? {
                return Ok(Outcome::Again);
            }
            Ok(Outcome::Moved(object.size))
        }
        Err(DriveError::NotFound { .. }) => {
            let mut reader = Hashing {
                inner: Ranges {
                    drive: bucket,
                    key,
                    size: object.size,
                    offset: 0,
                    chunk: Vec::new(),
                    at: 0,
                },
                hasher: Blake3Hasher::new(),
            };
            let written = match encrypted.write_from(key, &mut reader, Expect::Absent) {
                Ok(written) => written,
                // Written encrypted meanwhile (another device): the next run compares.
                Err(DriveError::Conflict { .. }) => return Ok(Outcome::Again),
                Err(e) => return Err(e),
            };
            let read = reader.hasher.snapshot();
            let stored = encrypted.entry(key)?.object;
            let checked = stored.as_ref().is_some_and(|stored| ct_eq(&read, &stored.blake3));
            // The delete names the version the listing showed (and has the window the doc of
            // `delete_unchanged` names).
            if !checked || !unchanged(bucket, object)? || !delete_unchanged(bucket, object)? {
                // Not the bytes the bucket holds now: the encrypted copy THIS run wrote goes - the
                // entry that names our object, never another device's newer one under the same
                // name - and the plaintext stays for the next run.
                undo_our_copy(encrypted, key, &written)?;
                return Ok(Outcome::Again);
            }
            Ok(Outcome::Moved(object.size))
        }
        Err(DriveError::InvalidKey { reason, .. }) => Ok(Outcome::Skipped(format!(
            "an encrypted drive cannot name this file: {reason}"
        ))),
        Err(e) => Err(e),
    }
}

/// Moves the plaintext files of `encrypted`'s bucket into it, one at a time, handing `save`
/// the state after every file (keep it: a stopped run resumes from it). `stop` is asked before
/// every file. `Ok(true)` when every plaintext file was moved or skipped (`state.done`),
/// `Ok(false)` when `stop` stopped it or files changed while they moved (run it again). An
/// error (no answer from the bucket, a full disk) stops the run; the state saved so far stays
/// good.
pub fn migrate<D: Drive>(
    encrypted: &EncryptedDrive<D>,
    state: &mut MigrationState,
    save: &mut dyn FnMut(&MigrationState) -> Result<(), DriveError>,
    stop: &dyn Fn() -> bool,
) -> Result<bool, DriveError> {
    let bucket: &dyn Drive = encrypted.inner();
    let plaintext: Vec<ObjectInfo> = list_all(bucket, "")?
        .into_iter()
        .filter(|o| is_plaintext_key(&o.key) && !state.skipped.contains_key(&o.key))
        .collect();
    let mut again = false;
    for object in &plaintext {
        if stop() {
            return Ok(false);
        }
        if is_server_backup(bucket, object)? {
            continue;
        }
        match move_one(encrypted, object)? {
            Outcome::Moved(bytes) => {
                state.moved += 1;
                state.bytes += bytes;
            }
            Outcome::Skipped(why) => {
                state.skipped.insert(object.key.clone(), why);
            }
            Outcome::Again => again = true,
        }
        save(state)?;
    }
    if again {
        return Ok(false);
    }
    state.done = true;
    save(state)?;
    Ok(true)
}
