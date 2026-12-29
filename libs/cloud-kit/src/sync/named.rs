//! A folder synced to a drive BY NAME ([`super::Target::Named`]): every file under its own key
//! (the prefix and its path), the drive's own index naming it. An encrypted drive keeps names,
//! sizes and the BLAKE3 of each file in its metadata repository, so the bucket holds no index
//! of the sync - only ciphertext under random names - and the drive browses as usual.
//!
//! - **The drive's state** is its listing under the prefix (an encrypted drive answers from its
//!   index, without a listing of the bucket): each file's hash is its BLAKE3 as the drive
//!   names it ([`azul_storage::CONTENT_HASH_METADATA`]), else the one this device knows for
//!   that version (it wrote or read it: a memo beside the local index), else a stand-in that
//!   matches no content (`version:<tag>`: the file changed there).
//! - **An upload** writes the file itself, conditional on the version the run read
//!   (`If-Match`; `If-None-Match` for a new name): a file another device changed meanwhile is
//!   never overwritten - the upload waits, and the next run sees both changes (a conflict).
//!   Small files go in batches ([`Drive::put_many`]): an encrypted drive packs them into shared
//!   objects with one index commit per pack, a plain one writes them one after the other. Large
//!   files go several at once ([`Drive::put_from_many`]), a batch named in one commit.
//! - **A move:** a new file whose content is a file this run deletes there (a folder renamed
//!   or moved here) is moved on the drive in one [`Drive::move_many`]: an encrypted drive
//!   changes its index once, nothing is uploaded again.
//! - **A delete** first checks the version is still the one read: an edit beats a delete. A
//!   run's deletes go in one [`Drive::delete_many`]: one commit of an encrypted drive's index,
//!   1,000 keys a request on a bucket.
//! - **The commit** is the files themselves; the run's marker is a hash of the names and
//!   versions, and the generation counts this device's commits.
//! - **The folder record** ([`super::record`]) keeps what the drive's index cannot: each file's
//!   modification time and executable bit, and the deletes (with whether the user confirmed
//!   them), so a device that lost its state does not send a deleted file again. A read lays it
//!   over the listing; a commit writes it before its deletes, over the version it read.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

use azul_crypto::hash::Blake3Hasher;
use azul_storage::{
    checked::HashCheck, limits::named::SYNC_OBJECT_CEILING, ops, BatchDelete, BatchMove, BatchPut,
    BatchStream, Drive, DriveError, Limit, Precondition, CONTENT_HASH_METADATA, SMALL_FILE_BYTES,
};
use serde::{Deserialize, Serialize};

use super::{
    blob_job, job_bytes, local, lock, open_job_file, record,
    remote::{self, DamagedEntry},
    uploaded_hash,
    verify::ReadBack, Action, BlobJob, BlobSource, CheckedRead, RemoteFile, RemoteIndex, SyncEvent,
    SyncRemote, SyncReport, Uploads, MAX_ATTEMPTS,
};
use crate::{
    error::{fail, CloudError, CloudResult},
    period::hex,
    state::{read_json, write_json},
};

/// What this device knows of the drive's versions, kept beside the local index.
#[derive(Default, Serialize, Deserialize)]
struct Memo {
    /// key -> (entity tag, BLAKE3 of that version's content).
    #[serde(default)]
    versions: BTreeMap<String, (String, String)>,
    /// This device's commits so far (the drive side's generation).
    #[serde(default)]
    generation: u64,
    /// The folder record as last read or written, with its entity tag: an unchanged record is
    /// not read again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record: Option<(String, RemoteIndex)>,
    /// The drive refused the record's name: it syncs without one (no times, bits or deletes
    /// beyond what its listing shows).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    no_record: bool,
}

/// The drive side of a folder synced by name.
pub(super) struct NamedFiles<'d> {
    drive: &'d dyn Drive,
    prefix: String,
    memo_path: PathBuf,
    memo: Mutex<Memo>,
    dirty: AtomicBool,
    /// The versions the last read saw: key -> entity tag (an upload's condition).
    seen: Mutex<BTreeMap<String, String>>,
    /// The drive keys (without the prefix) this run moved away: their delete is done already.
    moved: Mutex<BTreeSet<String>>,
    /// Whether this run moved a folder. An encrypted drive writes its record for that
    /// ([`azul_storage::folder_record`]), so the version that the run read is not the last one.
    moved_folders: AtomicBool,
    /// Whether an upload of this run reached the drive, and the first that failed by itself
    /// (no connection, a busy node): when none went through the run fails with it, as the
    /// index sync's does - the drive cannot be reached, which "files cannot sync" would hide.
    sent_any: AtomicBool,
    transient: Mutex<Option<CloudError>>,
    /// The folder record the last read laid over the listing, and its entity tag (`None`: the
    /// drive has none yet): what the commit's write is conditional on.
    record: Mutex<(RemoteIndex, Option<String>)>,
    /// The folders the last read listed as entries of their own (not only as the folders of
    /// files): a folder deleted here takes its entry away on the drive.
    markers: Mutex<BTreeSet<String>>,
    /// The drive as the last read saw it, the record laid over it: what the record's changes are
    /// told from (the run's own view may have folders moved already).
    last_read: Mutex<RemoteIndex>,
}

/// Large files a batch takes before it is sent (and named in one commit of an encrypted
/// drive's index): enough to keep several uploads in flight, few enough open files.
const LARGE_BATCH_FILES: usize = 16;
/// The large files' bytes a batch takes before it is sent: a crash before its commit sends at
/// most this much again.
const LARGE_BATCH_BYTES: u64 = 1 << 30;

/// A file the run sends: its key and target, what the target must hold, its content's hash.
struct Sending {
    /// The file's key in the folder (what the report and the events name).
    key: String,
    /// Where it goes in the folder: the key, or a conflict copy's name.
    target: String,
    /// What the drive must hold at the target: absent, or the version this run read.
    condition: Precondition,
    /// The BLAKE3 of what goes up.
    hash: String,
    /// Where its bytes come from.
    job: BlobJob,
}

/// A large file's bytes on their way up.
enum LargeBody {
    /// From its file, checked against its hash as it is read: a file that changed meanwhile
    /// fails its read, so its upload is never completed.
    Streamed(CheckedRead),
    /// Read whole (a merged JSON object) and checked already.
    Whole(Cursor<Vec<u8>>),
}

impl LargeBody {
    /// Whether the file changed while it was read.
    fn changed(&self) -> bool {
        matches!(self, LargeBody::Streamed(reader) if reader.changed())
    }

    /// The bytes read from the file, when it was streamed.
    fn bytes(&self) -> Option<u64> {
        match self {
            LargeBody::Streamed(reader) => Some(reader.bytes()),
            LargeBody::Whole(_) => None,
        }
    }
}

impl Read for LargeBody {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            LargeBody::Streamed(reader) => reader.read(buf),
            LargeBody::Whole(bytes) => bytes.read(buf),
        }
    }
}

/// A small file read for the next batch.
struct Batched {
    /// The file's key in the folder (what the report and the events name).
    key: String,
    /// Where it goes in the folder: the key, or a conflict copy's name.
    target: String,
    condition: Precondition,
    hash: String,
    bytes: Vec<u8>,
}

/// An entity tag as the drives compare it: without its quotes.
fn bare(etag: &str) -> String {
    etag.trim_matches('"').to_string()
}

/// The run's marker of an index: a hash of its names and versions.
fn marker_of(index: &RemoteIndex) -> String {
    let mut hasher = Blake3Hasher::new();
    for (key, file) in &index.files {
        hasher.update(key.as_bytes());
        hasher.update(b"\t");
        hasher.update(file.hash.as_bytes());
        hasher.update(b"\n");
    }
    hex(&hasher.snapshot())[..32].to_string()
}

impl<'d> NamedFiles<'d> {
    /// `drive`'s files under `prefix`, for the folder whose local index is `index_path`.
    pub(super) fn new(drive: &'d dyn Drive, prefix: &str, index_path: &Path) -> NamedFiles<'d> {
        let memo_path = index_path.with_extension("named.json");
        let memo = read_json::<Memo>(&memo_path).ok().flatten().unwrap_or_default();
        NamedFiles {
            drive,
            prefix: prefix.to_string(),
            memo_path,
            memo: Mutex::new(memo),
            dirty: AtomicBool::new(false),
            seen: Mutex::new(BTreeMap::new()),
            moved: Mutex::new(BTreeSet::new()),
            moved_folders: AtomicBool::new(false),
            sent_any: AtomicBool::new(false),
            transient: Mutex::new(None),
            record: Mutex::new((RemoteIndex::empty(), None)),
            markers: Mutex::new(BTreeSet::new()),
            last_read: Mutex::new(RemoteIndex::empty()),
        }
    }

    fn full(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    /// Whether the drive keeps the folder's record (it took its name so far).
    fn keeps_record(&self) -> bool {
        !lock(&self.memo).no_record
    }

    /// The drive refuses the record's name (a folder on disk keeps its root's `.azlin` to
    /// itself): this folder syncs without one from now on.
    fn without_record(&self, memo: &mut Memo) {
        memo.no_record = true;
        memo.record = None;
        self.dirty.store(true, Ordering::SeqCst);
    }

    /// The folder record and its entity tag (`None`: the drive has none, or keeps none). The
    /// copy in the memo answers while the tag is the one it was read or written at; a record
    /// that does not parse is an error, never an empty record: the next commit would write a
    /// new one over it and forget every delete and every folder's identity (X-DELTA-SYNC2-5).
    ///
    /// # Errors
    ///
    /// When the drive cannot be asked, or the record's bytes are no record (the pass fails and
    /// says so; the bytes stay as they are).
    fn read_record(&self, memo: &mut Memo) -> CloudResult<(RemoteIndex, Option<String>)> {
        if memo.no_record {
            return Ok((RemoteIndex::empty(), None));
        }
        let key = self.full(record::RECORD_FILE);
        let (tag, size) = match self.drive.head(&key) {
            Ok(info) => (
                info.etag.as_deref().map(bare).unwrap_or_default(),
                info.size,
            ),
            Err(DriveError::NotFound { .. }) => return Ok((RemoteIndex::empty(), None)),
            Err(DriveError::InvalidKey { .. }) => {
                self.without_record(memo);
                return Ok((RemoteIndex::empty(), None));
            }
            Err(e) => return Err(e.into()),
        };
        // Without a version no write can be conditional on it: two devices would overwrite
        // each other's record.
        if tag.is_empty() {
            self.without_record(memo);
            return Ok((RemoteIndex::empty(), None));
        }
        if let Some((cached_tag, cached)) = &memo.record {
            if *cached_tag == tag {
                return Ok((cached.clone(), Some(tag)));
            }
        }
        // Within the size the HEAD just said: a storage that streams on is refused on the way in, not
        // after the memory is full (X-DELTA-AZDRIVE-KEYS-43).
        let limit = Limit::as_the_head_said("the folder's record", size, SYNC_OBJECT_CEILING);
        let bytes = match self.drive.get_limited(&key, limit) {
            Ok(bytes) => bytes,
            Err(DriveError::NotFound { .. }) => return Ok((RemoteIndex::empty(), None)),
            Err(e) => return Err(e.into()),
        };
        let found = RemoteIndex::parse(&bytes).map_err(|e| {
            CloudError::failed(format!(
                "the folder's record {key} is damaged ({e}): nothing was changed here or on the \
                 drive, and the record was kept as it is"
            ))
        })?;
        memo.record = Some((tag.clone(), found.clone()));
        self.dirty.store(true, Ordering::SeqCst);
        Ok((found, Some(tag)))
    }

    /// Writes the folder record for a commit from `before` (the drive as read) to `next`, only
    /// over the version the run read: a record another device wrote meanwhile is read again and
    /// this run's changes are made to it.
    fn write_record(&self, before: &RemoteIndex, next: &RemoteIndex) -> CloudResult<()> {
        if !self.keeps_record() {
            return Ok(());
        }
        let key = self.full(record::RECORD_FILE);
        let (read, read_tag) = lock(&self.record).clone();
        let (mut current, mut tag) = if self.moved_folders.load(Ordering::SeqCst) {
            self.read_record(&mut lock(&self.memo))?
        } else {
            (read.clone(), read_tag)
        };
        for _ in 0..MAX_ATTEMPTS {
            let written = record::with_changes(&current, &read, before, next);
            let condition = match &tag {
                Some(tag) => Precondition::Matches(tag.clone()),
                None => Precondition::Absent,
            };
            match self.drive.put_if(&key, &written.to_bytes(), &condition) {
                Ok(etag) => {
                    // A write that named no tag is a record of unknown tag, never one whose tag
                    // is looked up afterwards (AZ-S18): another device may have written the
                    // record in between, and its tag taken for ours would serve our copy as the
                    // drive's and let our next conditional write overwrite theirs. The next
                    // read is a whole one.
                    let etag = etag.map(|etag| bare(&etag)).unwrap_or_default();
                    let mut memo = lock(&self.memo);
                    memo.record = (!etag.is_empty()).then(|| (etag.clone(), written.clone()));
                    self.dirty.store(true, Ordering::SeqCst);
                    drop(memo);
                    *lock(&self.record) = (written, (!etag.is_empty()).then_some(etag));
                    return Ok(());
                }
                Err(DriveError::Conflict { .. }) => {
                    let mut memo = lock(&self.memo);
                    (current, tag) = self.read_record(&mut memo)?;
                }
                Err(DriveError::InvalidKey { .. } | DriveError::Unsupported(_)) => {
                    self.without_record(&mut lock(&self.memo));
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
        }
        fail!(
            "other devices wrote this folder's record {MAX_ATTEMPTS} times while this one tried; \
             run again"
        )
    }

    /// The content hash of `key` at version `etag`.
    fn hash_of(&self, key: &str, etag: &str, memo: &mut Memo) -> String {
        if !etag.is_empty() {
            if let Some((tag, hash)) = memo.versions.get(key) {
                if tag == etag {
                    return hash.clone();
                }
            }
        }
        // The drive may name it (an encrypted drive's index keeps it).
        if let Ok(rows) = self.drive.metadata(&self.full(key)) {
            let named = rows
                .into_iter()
                .find(|(name, value)| name == CONTENT_HASH_METADATA && remote::is_hash(value));
            if let Some((_, hash)) = named {
                if !etag.is_empty() {
                    memo.versions
                        .insert(key.to_string(), (etag.to_string(), hash.clone()));
                    self.dirty.store(true, Ordering::SeqCst);
                }
                return hash;
            }
        }
        remote::version_stand_in(etag)
    }

    /// This device knows `key`'s version `etag` holds `hash`.
    fn remember(&self, key: &str, etag: &str, hash: &str) {
        if etag.is_empty() {
            return;
        }
        lock(&self.memo)
            .versions
            .insert(key.to_string(), (etag.to_string(), hash.to_string()));
        self.dirty.store(true, Ordering::SeqCst);
    }

    /// The tag of `key`'s version on the drive now (`""`: the drive says none).
    fn tag_now(&self, key: &str) -> Result<Option<String>, DriveError> {
        match self.drive.head(&self.full(key)) {
            Ok(info) => Ok(Some(info.etag.as_deref().map(bare).unwrap_or_default())),
            Err(DriveError::NotFound { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes `batch` in one [`Drive::put_many`], then tells each file's outcome as the single
    /// upload does; the first error other than a lost condition stops the run, after every file
    /// of the batch was told.
    fn send_batch(
        &self,
        batch: Vec<Batched>,
        work: &Uploads<'_>,
        report: &mut SyncReport,
        abandoned: &mut BTreeSet<String>,
    ) -> CloudResult<()> {
        if batch.is_empty() {
            return Ok(());
        }
        if work.hooks.cancelled() {
            // Stopped before the batch went: none of it is written, the next run sends it.
            for b in batch {
                tell_finished(work, &b.key, b.bytes.len() as u64, Some(String::from("stopped")));
                abandoned.insert(b.key);
            }
            return Ok(());
        }
        let fulls: Vec<String> = batch.iter().map(|b| self.full(&b.target)).collect();
        let items: Vec<BatchPut<'_>> = batch
            .iter()
            .zip(&fulls)
            .map(|(b, full)| BatchPut::new(full, &b.bytes).when(&b.condition))
            .collect();
        let results = self.drive.put_many(&items);
        let mut stop = None;
        for (b, result) in batch.iter().zip(results) {
            let bytes = b.bytes.len() as u64;
            match result {
                Ok(etag) => {
                    self.sent(&b.target, etag, &b.hash);
                    report.blobs_up += 1;
                    report.bytes_up += bytes;
                    tell_finished(work, &b.key, bytes, None);
                    work.hooks.point("after-blob");
                }
                Err(DriveError::Conflict { .. }) => {
                    lost_race(work, report, abandoned, &b.key, bytes);
                }
                Err(e) => {
                    tell_finished(work, &b.key, bytes, Some(e.to_string()));
                    let e = CloudError::from(e);
                    if !super::stops_the_run(&e) {
                        super::listed_upload_failure(report, &b.key, &e);
                        abandoned.insert(b.key.clone());
                        if super::passes(&e) {
                            self.passing(e);
                        }
                    } else {
                        stop.get_or_insert(e);
                    }
                }
            }
        }
        match stop {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Writes the large files of `batch` in one [`Drive::put_from_many`] (several at once; an
    /// encrypted drive names them in one commit), each streamed from its file and checked
    /// against its hash as it is read: one that changed meanwhile waits for the next run.
    fn send_large(
        &self,
        batch: Vec<(Sending, LargeBody)>,
        work: &Uploads<'_>,
        report: &mut SyncReport,
        abandoned: &mut BTreeSet<String>,
    ) -> CloudResult<()> {
        if batch.is_empty() {
            return Ok(());
        }
        if work.hooks.cancelled() {
            for (sending, _) in batch {
                tell_finished(work, &sending.key, sending.job.size, Some(String::from("stopped")));
                abandoned.insert(sending.key);
            }
            return Ok(());
        }
        let (sendings, mut bodies): (Vec<Sending>, Vec<LargeBody>) = batch.into_iter().unzip();
        let fulls: Vec<String> = sendings.iter().map(|s| self.full(&s.target)).collect();
        let results = {
            let mut items: Vec<BatchStream<'_>> = sendings
                .iter()
                .zip(&fulls)
                .zip(bodies.iter_mut())
                .map(|((sending, full), body)| {
                    BatchStream::new(full, body as &mut (dyn Read + Send)).when(&sending.condition)
                })
                .collect();
            self.drive.put_from_many(&mut items)
        };
        let mut stop = None;
        for ((sending, body), result) in sendings.iter().zip(&bodies).zip(results) {
            if body.changed() {
                give_up(
                    work,
                    report,
                    abandoned,
                    sending,
                    String::from("changed while it was synced"),
                );
                continue;
            }
            match result {
                Ok(etag) => {
                    self.sent(&sending.target, etag, &sending.hash);
                    report.blobs_up += 1;
                    report.bytes_up += body.bytes().unwrap_or(sending.job.size);
                    tell_finished(work, &sending.key, sending.job.size, None);
                    work.hooks.point("after-blob");
                }
                Err(DriveError::Conflict { .. }) => {
                    lost_race(work, report, abandoned, &sending.key, sending.job.size);
                }
                Err(e) => {
                    tell_finished(work, &sending.key, sending.job.size, Some(e.to_string()));
                    let e = CloudError::from(e);
                    if !super::stops_the_run(&e) {
                        super::listed_upload_failure(report, &sending.key, &e);
                        abandoned.insert(sending.key.clone());
                        if super::passes(&e) {
                            self.passing(e);
                        }
                    } else {
                        stop.get_or_insert(e);
                    }
                }
            }
        }
        match stop {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Moves on the drive the files this run found moved here (the same content under a new
    /// name, its old name going): one [`Drive::move_many`] - an encrypted drive changes its
    /// index once and moves no object, a bucket copies on the service. The ones that could not
    /// move (the old name changed meanwhile, the new one is taken) come back to be sent.
    fn send_moves(
        &self,
        moves: Vec<(Sending, String)>,
        work: &Uploads<'_>,
        report: &mut SyncReport,
        seen: &BTreeMap<String, String>,
        abandoned: &mut BTreeSet<String>,
    ) -> Vec<Sending> {
        if moves.is_empty() {
            return Vec::new();
        }
        if work.hooks.cancelled() {
            for (sending, _) in moves {
                tell_finished(work, &sending.key, sending.job.size, Some(String::from("stopped")));
                abandoned.insert(sending.key);
            }
            return Vec::new();
        }
        let paths: Vec<(String, String)> = moves
            .iter()
            .map(|(sending, from)| (self.full(from), self.full(&sending.target)))
            .collect();
        let items: Vec<BatchMove<'_>> = moves
            .iter()
            .zip(&paths)
            .map(|((_, from), (old, new))| {
                let item = BatchMove::new(old, new);
                match seen.get(from) {
                    Some(tag) if !tag.is_empty() => item.of_version(tag),
                    _ => item,
                }
            })
            .collect();
        let results = self.drive.move_many(&items);
        let mut unmoved = Vec::new();
        for ((sending, from), result) in moves.into_iter().zip(results) {
            if result.is_err() {
                unmoved.push(sending);
                continue;
            }
            lock(&self.moved).insert(from.clone());
            lock(&self.memo).versions.remove(&from);
            self.dirty.store(true, Ordering::SeqCst);
            self.sent(&sending.target, None, &sending.hash);
            report.blobs_reused += 1;
            tell_finished(work, &sending.key, sending.job.size, None);
        }
        unmoved
    }

    /// Moves on the drive the folders this run found renamed here, one after the other, each as
    /// one folder (an encrypted drive changes its index once, nothing is sent again); the
    /// versions the run read move with their files. A move that fails stops the run: the plan
    /// has the files at their new names already.
    fn move_folders(&self, moves: &[(String, String)]) -> CloudResult<()> {
        for (from, to) in moves {
            let source = format!("{}/", self.full(from));
            let target = format!("{}/", self.full(to));
            self.drive.rename(&source, &target)?;
            self.moved_folders.store(true, Ordering::SeqCst);
            let one = [(from.clone(), to.clone())];
            let mut seen = lock(&self.seen);
            *seen = std::mem::take(&mut *seen)
                .into_iter()
                .map(|(key, tag)| (super::folders::moved(&key, &one), tag))
                .collect();
            drop(seen);
            let mut memo = lock(&self.memo);
            memo.versions = std::mem::take(&mut memo.versions)
                .into_iter()
                .map(|(key, version)| (super::folders::moved(&key, &one), version))
                .collect();
            self.dirty.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// An upload failed by itself (it waits for the next run, listed): the first such error.
    fn passing(&self, e: CloudError) {
        lock(&self.transient).get_or_insert(e);
    }

    /// `target` now holds `hash` on the drive, at the version `etag` (asked of the drive when
    /// the write did not say).
    fn sent(&self, target: &str, etag: Option<String>, hash: &str) {
        self.sent_any.store(true, Ordering::SeqCst);
        let etag = match etag {
            Some(etag) => bare(&etag),
            None => self.tag_now(target).ok().flatten().unwrap_or_default(),
        };
        self.remember(target, &etag, hash);
    }
}

impl Drop for NamedFiles<'_> {
    fn drop(&mut self) {
        if self.dirty.load(Ordering::SeqCst) {
            let _ = write_json(&self.memo_path, &*lock(&self.memo), true);
        }
    }
}

impl SyncRemote for NamedFiles<'_> {
    fn names_versions(&self) -> bool {
        true
    }

    /// The generation of a drive synced by name is this device's own commit counter
    /// (`memo.generation`): it can never be older than what this device saw, and says nothing of
    /// a restore. Only the announced epoch decides (AZ-S5).
    fn clock(&self) -> azul_storage::restore::Clock {
        azul_storage::restore::Clock::Own
    }

    /// The folder record keeps each file's executable bit; a drive that keeps no record names
    /// a file's content only, and the bit stays out of every comparison there.
    fn tracks_exec(&self) -> bool {
        self.keeps_record()
    }

    /// The drive lists its folders; the record keeps their identities and deletes.
    fn keeps_folders(&self) -> bool {
        self.keeps_record()
    }

    /// A link is a small file of the drive holding its target; the record says it is a link.
    fn keeps_links(&self) -> bool {
        self.keeps_record()
    }

    fn read(
        &self,
        _cached: Option<&(String, RemoteIndex)>,
    ) -> CloudResult<(RemoteIndex, Option<String>)> {
        // The drive as it is now: a pass must see what another device committed a moment ago.
        let objects = ops::list_all_fresh(self.drive, &self.prefix)?;
        let mut memo = lock(&self.memo);
        let (found, found_tag) = self.read_record(&mut memo)?;
        let mut index = RemoteIndex::empty();
        index.generation = memo.generation;
        let mut seen = BTreeMap::new();
        let mut markers = BTreeSet::new();
        for object in objects {
            let Some(key) = object.key.strip_prefix(&self.prefix) else {
                continue;
            };
            // The bookkeeping of a plain sync under the same prefix and this folder's record
            // (its `.azlin/` at the prefix's root; a `.azlin` folder deeper down is the user's,
            // but never the record of a folder synced there).
            if key.is_empty()
                || key
                    .split('/')
                    .next()
                    .is_some_and(azul_storage::names::Protected::is_bookkeeping)
                || record::is_record(key)
            {
                continue;
            }
            // A folder's own entry (a marker).
            if let Some(folder) = key.strip_suffix('/') {
                if !folder.is_empty() {
                    markers.insert(folder.to_string());
                }
                continue;
            }
            // A name that cannot be a file here (`..`, a backslash) is never synced, and told: the folder
            // here lacks a file of the drive.
            if let Err(why) = remote::check_key(key) {
                let entry = DamagedEntry {
                    raw: serde_json::Value::Null,
                    why: why.to_string(),
                    tombstone: false,
                };
                index.damaged.insert(key.to_string(), entry);
                continue;
            }
            let etag = object.etag.as_deref().map(bare).unwrap_or_default();
            let hash = self.hash_of(key, &etag, &mut memo);
            index.files.insert(
                key.to_string(),
                RemoteFile {
                    hash,
                    size: object.size,
                    mtime: object.modified.and_then(|m| i64::try_from(m).ok()).unwrap_or(0),
                    mtime_ns: 0,
                    gen: memo.generation,
                    device: String::new(),
                    exec: false,
                    link: None,
                },
            );
            seen.insert(key.to_string(), etag);
        }
        let before = memo.versions.len();
        memo.versions.retain(|key, _| seen.contains_key(key));
        if memo.versions.len() != before {
            self.dirty.store(true, Ordering::SeqCst);
        }
        let keeps_folders = !memo.no_record;
        drop(memo);
        record::overlay(&mut index, &found);
        if keeps_folders {
            // Every folder the drive lists: its own entries and the folders its files lie in.
            let mut listed = markers.clone();
            for key in index.files.keys().chain(markers.iter()) {
                let mut folder = key.as_str();
                while let Some(end) = folder.rfind('/') {
                    folder = &folder[..end];
                    listed.insert(folder.to_string());
                }
            }
            record::overlay_folders(&mut index, &listed, &found);
        }
        *lock(&self.record) = (found, found_tag);
        *lock(&self.markers) = markers;
        *lock(&self.seen) = seen;
        lock(&self.last_read).clone_from(&index);
        let marker = marker_of(&index);
        Ok((index, Some(marker)))
    }

    fn fetch(&self, key: &str, hash: &str, _size: u64) -> CloudResult<Vec<u8>> {
        let bytes = self.drive.get(&self.full(key))?;
        let got = local::hash_bytes(&bytes);
        if remote::is_hash(hash) {
            if got != hash {
                fail!("{key} changed on the drive while it was fetched; the next run takes it");
            }
            return Ok(bytes);
        }
        // A version whose content was unknown: known now, if the drive still has it.
        let seen = lock(&self.seen).get(key).cloned();
        if let (Some(seen), Ok(Some(now))) = (seen, self.tag_now(key)) {
            if seen == now {
                self.remember(key, &now, &got);
            }
        }
        Ok(bytes)
    }

    /// Into the file `dest` in ranges (never whole in memory), checked like [`Self::fetch`].
    fn fetch_to(&self, key: &str, hash: &str, size: u64, dest: &Path) -> CloudResult<String> {
        self.fetch_to_with(key, hash, size, dest, &|| {})
    }

    fn fetch_to_with(
        &self,
        key: &str,
        hash: &str,
        size: u64,
        dest: &Path,
        mid: &dyn Fn(),
    ) -> CloudResult<String> {
        super::drive_store::download_told(self.drive, &self.full(key), size, dest, mid)?;
        let got = local::hash_file(dest)?;
        if remote::is_hash(hash) {
            if got != hash {
                let _ = std::fs::remove_file(dest);
                fail!("{key} changed on the drive while it was fetched; the next run takes it");
            }
            return Ok(got);
        }
        let seen = lock(&self.seen).get(key).cloned();
        if let (Some(seen), Ok(Some(now))) = (seen, self.tag_now(key)) {
            if seen == now {
                self.remember(key, &now, &got);
            }
        }
        Ok(got)
    }

    /// SYNC-4. The bytes are read whole and hashed. A hash that is not the listed one is DAMAGE
    /// only while the drive still names the version the listing carried (its tag is the one
    /// `read` saw): a different tag is another device's newer file, no tag is a file deleted
    /// meanwhile, and a drive that tells no tags cannot say either. A read that failed is no
    /// finding about the copy.
    fn read_back(&self, key: &str, file: &RemoteFile, spool: Option<&Path>) -> ReadBack {
        // A version whose content was never known has nothing to be compared with: read, and
        // remembered once the drive still has it, as a fetch does.
        if !remote::is_hash(&file.hash) {
            return super::verify::read_back_by_fetch(self, key, file, spool);
        }
        let full = self.full(key);
        let read = match spool {
            Some(dest) => {
                super::drive_store::download_told(self.drive, &full, file.size, dest, &|| {})
                    .map_err(CloudError::from)
                    .and_then(|_| local::hash_file(dest).map_err(CloudError::from))
            }
            None => self
                .drive
                .get(&full)
                .map(|bytes| local::hash_bytes(&bytes))
                .map_err(CloudError::from),
        };
        let got = match read {
            Ok(got) => got,
            // Deleted by another device since the listing.
            Err(e) if matches!(e.root(), CloudError::Drive(DriveError::NotFound { .. })) => {
                return ReadBack::Changed;
            }
            Err(e) => return ReadBack::Unread(e),
        };
        if got == file.hash {
            return ReadBack::Whole;
        }
        let listed = lock(&self.seen).get(key).cloned().unwrap_or_default();
        match self.tag_now(key) {
            Err(e) => ReadBack::Unread(e.into()),
            Ok(None) => ReadBack::Changed,
            Ok(Some(now)) if listed.is_empty() || now.is_empty() => {
                ReadBack::Unread(CloudError::failed(format!(
                    "the drive names no version of {key}, so its bytes cannot be told from a \
                     newer file"
                )))
            }
            Ok(Some(now)) if now == listed => ReadBack::Damaged,
            Ok(Some(_)) => ReadBack::Changed,
        }
    }

    /// SYNC-4. The write is conditional on the version the listing carried (`If-Match`; an
    /// encrypted drive: the index entry still names that object), so a file another device saved
    /// since is never overwritten, and the body is hashed as it is read: a file here that is not
    /// the version's fails the upload before it completes.
    fn heal(&self, key: &str, file: &RemoteFile, from: &Path) -> CloudResult<()> {
        let tag = lock(&self.seen).get(key).cloned().filter(|tag| !tag.is_empty());
        let Some(tag) = tag else {
            fail!(
                "the drive names no version of {key}, so a write over it could not be conditional"
            );
        };
        let mut body = HashCheck::new(std::fs::File::open(from)?, &file.hash);
        match self
            .drive
            .put_from_if(&self.full(key), &mut body, &Precondition::Matches(tag))
        {
            Ok(written) => {
                if let Some(written) = written {
                    self.remember(key, &bare(&written), &file.hash);
                }
                Ok(())
            }
            Err(DriveError::Conflict { .. }) => {
                fail!("{key} was changed on the drive meanwhile; it is left as it is")
            }
            Err(e) => Err(e.into()),
        }
    }

    fn fetch_hash(&self, hash: &str, _size: u64) -> CloudResult<Vec<u8>> {
        let key = lock(&self.memo)
            .versions
            .iter()
            .find(|(_, (_, h))| h == hash)
            .map(|(key, _)| key.clone());
        match key {
            Some(key) => {
                let bytes = self.drive.get(&self.full(&key))?;
                if local::hash_bytes(&bytes) != hash {
                    fail!("the version {hash} of {key} is gone from the drive");
                }
                Ok(bytes)
            }
            None => fail!("the drive keeps no file with the content {hash} any more"),
        }
    }

    fn upload(
        &self,
        work: &Uploads<'_>,
        report: &mut SyncReport,
    ) -> CloudResult<BTreeSet<String>> {
        self.move_folders(work.folder_moves)?;
        let seen = lock(&self.seen).clone();
        let mut abandoned = BTreeSet::new();
        // The files this run deletes on the drive, by content: a new file here with the same
        // bytes is the same file moved (a folder renamed here), moved on the drive, never sent.
        let mut leaving: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for action in work.actions {
            if let Action::DeleteRemote { key } = action {
                if let Some(file) = work.remote.files.get(key) {
                    if remote::is_hash(&file.hash) {
                        leaving.entry(file.hash.as_str()).or_default().push(key.as_str());
                    }
                }
            }
        }
        let mut sends: Vec<Sending> = Vec::new();
        let mut moves: Vec<(Sending, String)> = Vec::new();
        for action in work.actions {
            let Some(hash) = uploaded_hash(action, work.scan, work.merged) else {
                continue;
            };
            let key = action.key().to_string();
            let target = match action {
                Action::Conflict { copy, .. } => copy.clone(),
                _ => key.clone(),
            };
            if work.hooks.cancelled() {
                abandoned.insert(key);
                continue;
            }
            let job = blob_job(action, work, hash);
            work.hooks.tell(SyncEvent::Started {
                key: key.clone(),
                up: true,
                bytes: job.size,
            });
            let condition = match seen.get(&target) {
                Some(etag) if !etag.is_empty() => Precondition::Matches(etag.clone()),
                _ => Precondition::Absent,
            };
            let sending = Sending {
                key,
                target,
                condition,
                hash: hash.to_string(),
                job,
            };
            let from = match action {
                Action::Upload { .. } => leaving.get_mut(hash).and_then(Vec::pop),
                _ => None,
            };
            match from {
                Some(from) => moves.push((sending, from.to_string())),
                None => sends.push(sending),
            }
        }
        // The moves first, in one batch: what could not move is sent as usual.
        sends.extend(self.send_moves(moves, work, report, &seen, &mut abandoned));
        // Small files together, a batch at a time (an encrypted drive commits its index once per
        // pack); large ones streamed from their files, several at once, a batch named in one
        // commit.
        let mut small: Vec<Batched> = Vec::new();
        let mut small_bytes = 0u64;
        let mut large: Vec<(Sending, LargeBody)> = Vec::new();
        let mut large_bytes = 0u64;
        for sending in sends {
            work.hooks.point("mid-read");
            // Small files are never streamed (that starts at BIG_BLOB): read whole, sent together.
            if sending.job.size < SMALL_FILE_BYTES {
                match job_bytes(&sending.job) {
                    Ok(bytes) => {
                        small_bytes += bytes.len() as u64;
                        small.push(Batched {
                            key: sending.key,
                            target: sending.target,
                            condition: sending.condition,
                            hash: sending.hash,
                            bytes,
                        });
                        if small_bytes >= azul_storage::SMALL_BATCH_BYTES
                            || small.len() >= azul_storage::SMALL_BATCH_FILES
                        {
                            let full = std::mem::take(&mut small);
                            self.send_batch(full, work, report, &mut abandoned)?;
                            small_bytes = 0;
                        }
                    }
                    Err(why) => give_up(work, report, &mut abandoned, &sending, why),
                }
                continue;
            }
            match large_body(&sending.job) {
                Ok(body) => {
                    large_bytes += sending.job.size;
                    large.push((sending, body));
                    if large.len() >= LARGE_BATCH_FILES || large_bytes >= LARGE_BATCH_BYTES {
                        let full = std::mem::take(&mut large);
                        self.send_large(full, work, report, &mut abandoned)?;
                        large_bytes = 0;
                    }
                }
                Err(why) => give_up(work, report, &mut abandoned, &sending, why),
            }
        }
        self.send_batch(small, work, report, &mut abandoned)?;
        self.send_large(large, work, report, &mut abandoned)?;
        // Nothing went through and something failed by itself: the drive cannot be reached.
        if !self.sent_any.load(Ordering::SeqCst) {
            if let Some(e) = lock(&self.transient).take() {
                return Err(e);
            }
        }
        Ok(abandoned)
    }

    /// The files this run moved to their new names on the drive: their old names are gone from it.
    fn deleted_already(&self) -> BTreeSet<String> {
        lock(&self.moved).clone()
    }

    fn commit(
        &self,
        remote: &RemoteIndex,
        next: &RemoteIndex,
        _etag: Option<&str>,
        report: &mut SyncReport,
    ) -> CloudResult<Option<String>> {
        // The record first: a delete it names that a crash keeps from happening is of a file the
        // drive still lists (the listing wins), while a delete made without its tombstone would
        // let a device that lost its state send the file again. Its changes are told from the
        // drive as read (folders this run moved are at their new names in `remote` already).
        {
            let read = lock(&self.last_read);
            self.write_record(&read, next)?;
        }
        let seen = lock(&self.seen).clone();
        let moved = lock(&self.moved).clone();
        // Every delete in one batch (an encrypted drive: one commit of its index), each only
        // while the file is the version this run read: an edit beats a delete. A file this run
        // moved left its old name already.
        let gone: Vec<&String> = remote
            .files
            .keys()
            .filter(|key| !next.files.contains_key(*key) && !moved.contains(*key))
            .collect();
        let fulls: Vec<String> = gone.iter().map(|key| self.full(key)).collect();
        let mut items: Vec<BatchDelete<'_>> = gone
            .iter()
            .zip(&fulls)
            .map(|(key, full)| match seen.get(*key) {
                Some(tag) if !tag.is_empty() => BatchDelete::new(full).of_version(tag),
                _ => BatchDelete::new(full),
            })
            .collect();
        // The folders this run deleted that the drive lists as entries of their own go in the
        // same batch, after the files and deepest first: the drive takes such an entry away only
        // when nothing is left in the folder at the end of the batch.
        let markers = lock(&self.markers).clone();
        let mut emptied: Vec<&String> = remote
            .folders
            .keys()
            .filter(|key| !next.folders.contains_key(*key) && markers.contains(*key))
            .collect();
        emptied.sort_by_key(|key| std::cmp::Reverse(key.matches('/').count()));
        let folder_fulls: Vec<String> = emptied
            .iter()
            .map(|key| format!("{}/", self.full(key)))
            .collect();
        items.extend(folder_fulls.iter().map(|full| BatchDelete::new(full)));
        let mut results = self.drive.delete_many(&items).into_iter();
        let mut stop = None;
        for (key, result) in gone.iter().zip(results.by_ref()) {
            match result {
                Ok(()) => {
                    lock(&self.memo).versions.remove(*key);
                    self.dirty.store(true, Ordering::SeqCst);
                }
                Err(DriveError::Conflict { .. }) => report.notes.push(format!(
                    "{key} changed on the drive before it was deleted; it stays there"
                )),
                Err(e) => {
                    stop.get_or_insert(e);
                }
            }
        }
        for (key, result) in emptied.iter().zip(results) {
            if let Err(e) = result {
                report
                    .notes
                    .push(format!("{key}: the folder stays on the drive ({e})"));
            }
        }
        if let Some(e) = stop {
            return Err(e.into());
        }
        // A folder this run made that holds nothing on the drive gets an entry of its own there
        // (a folder with files in it is one already).
        for key in next.folders.keys().filter(|key| !remote.folders.contains_key(*key)) {
            let inside = format!("{key}/");
            let holds = next
                .files
                .range(inside.clone()..)
                .next()
                .is_some_and(|(k, _)| k.starts_with(&inside))
                || next
                    .folders
                    .range(inside.clone()..)
                    .next()
                    .is_some_and(|(k, _)| k.starts_with(&inside));
            if !holds {
                if let Err(e) = self.drive.create_folder(&format!("{}/", self.full(key))) {
                    report
                        .notes
                        .push(format!("{key}: the folder could not be made on the drive ({e})"));
                }
            }
        }
        lock(&self.memo).generation = next.generation;
        self.dirty.store(true, Ordering::SeqCst);
        Ok(Some(marker_of(next)))
    }
}

/// Tells the app a file of the run arrived (`error`: or why not).
fn tell_finished(work: &Uploads<'_>, key: &str, bytes: u64, error: Option<String>) {
    work.hooks.tell(SyncEvent::Finished {
        key: key.to_string(),
        up: true,
        bytes,
        error,
    });
}

/// A file that cannot go this run (`why`): told, and left for the next one.
fn give_up(
    work: &Uploads<'_>,
    report: &mut SyncReport,
    abandoned: &mut BTreeSet<String>,
    sending: &Sending,
    why: String,
) {
    report
        .changed_during_sync
        .push(format!("{}: {why}", sending.key));
    tell_finished(work, &sending.key, sending.job.size, Some(why));
    abandoned.insert(sending.key.clone());
}

/// A file another device changed while this one sent it: the next run compares them.
fn lost_race(
    work: &Uploads<'_>,
    report: &mut SyncReport,
    abandoned: &mut BTreeSet<String>,
    key: &str,
    bytes: u64,
) {
    let why = String::from("changed on the drive while it was synced; the next run compares them");
    report.changed_during_sync.push(format!("{key}: {why}"));
    tell_finished(work, key, bytes, Some(why));
    abandoned.insert(key.to_string());
}

/// A large file's reader: streamed from its file and checked against its hash as it is read
/// (a file on disk), or a merged JSON object read whole and checked already.
fn large_body(job: &BlobJob) -> Result<LargeBody, String> {
    match &job.source {
        // Reached without a link and checked to be the scanned file, never opened by its path.
        BlobSource::File(_) => open_job_file(job)
            .map(|(file, _)| LargeBody::Streamed(CheckedRead::new(file, &job.hash))),
        _ => job_bytes(job).map(|bytes| LargeBody::Whole(Cursor::new(bytes))),
    }
}
