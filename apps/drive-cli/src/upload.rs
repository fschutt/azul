//! The uploader: one pass over the spool folder. For each sealed file without an ack it uploads
//! the file to `.azlin/drop/<name>`, reads the object back, compares every byte with its own
//! file and only then writes the ack. A pass that cannot reach the storage stops at the first
//! file; a file that is wrong in itself gets a note and a later try.
//!
//! The key of this server needs one right: to add objects under `.azlin/drop/`. With such a key nothing
//! can be read back. Then the storage's own answers have to prove the bytes: each request is signed over
//! the hash of its body, and the ETag of the answer must be the MD5 of what was sent. A bucket whose ETag
//! says something else (S3 with SSE-KMS) proves nothing: the check of the key says so (`etag-unproven`)
//! before the first copy, and a file that is there without a proof stays `readback-denied`.
//!
//! An object is only ever added, never written over. When the name is taken (an answer that was lost, or
//! somebody else), the object is compared; when it cannot be read or is another one, the file gets the
//! note `object-taken`, and the deliver side seals the message again under a new name.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use azlin_drop::{
    handover::{ack_file, err_file, name_of_sealed, object_key, to_hex, Ack, ErrNote, DROP_KEY_OBJECT, MAX_RECORD_BYTES, NAME_LEN},
    seal::MAX_SEALED,
    suite::Sha256Stream,
};
use azul_storage::{
    s3::{multipart_etag, object_etag},
    AzlinError, ByteRange, Credentials, Drive, DriveError, ListRequest, Precondition, S3Config,
    S3Drive,
};

use crate::{
    link::DriveLink,
    status::{self, Status},
    time::Clock,
    transport::UreqTransport,
};

/// Seconds between two passes.
pub const POLL_SECONDS: u64 = 20;
/// Seconds between two passes while the storage does not answer.
pub const DOWN_POLL_SECONDS: u64 = 60;
/// Files looked at in one pass.
pub const MAX_FILES_PER_PASS: usize = 500;
/// Bytes read back in one request.
pub const READ_BACK_CHUNK: u64 = 8 * 1024 * 1024;
/// The longest a file waits between two tries.
pub const MAX_BACKOFF_SECONDS: u64 = 3600;
/// A temp file of the spool is removed after this many seconds.
pub const TEMP_SWEEP_SECONDS: u64 = 24 * 3600;
/// The most bytes that go up in one request; a bigger file goes up in parts of this size.
pub const ADD_PART: usize = 8 * 1024 * 1024;
/// The note of a file whose object name is taken by something else.
pub use azlin_drop::handover::OBJECT_TAKEN;
/// The code of a storage that takes an object and gives no proof of its bytes.
pub static UNPROVEN: &str = "readback-denied";
/// What the check of a key uploads as a part, and gives up again.
const PROBE: &[u8] = b"azlin";
/// The start of the name of a file that is being written.
pub static TEMP_PREFIX: &str = ".tmp-";

/// Where the files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub link: PathBuf,
    pub spool: PathBuf,
    pub state: PathBuf,
}

impl Paths {
    /// The paths the install step makes.
    #[must_use]
    pub fn standard() -> Paths {
        Paths {
            link: PathBuf::from("/etc/azlin/drive.json"),
            spool: PathBuf::from("/var/lib/azlin/spool"),
            state: PathBuf::from("/var/lib/azlin/sync"),
        }
    }

    /// Where the state files of unfinished uploads go.
    #[must_use]
    pub fn resume_dir(&self) -> PathBuf {
        self.state.join("resume")
    }
}

/// A drive and what only its kind can do.
pub trait Handle {
    fn drive(&self) -> &dyn Drive;

    /// Adds the object, and never writes over one. Whether the answers of the storage prove that it has
    /// exactly these bytes.
    ///
    /// # Errors
    ///
    /// [`DriveError::Conflict`] when there is an object of this name; otherwise the drive's.
    fn add(&self, key: &str, bytes: &[u8]) -> Result<bool, DriveError> {
        self.drive()
            .put_if(key, bytes, &Precondition::Absent)
            .map(|etag| etag.is_some_and(|e| e.eq_ignore_ascii_case(&object_etag(bytes))))
    }

    /// Whether the key may add the object `key`, asked without leaving anything there. `Ok(true)` when the
    /// answers of the storage also prove which bytes it got.
    ///
    /// # Errors
    ///
    /// The drive's.
    fn may_add(&self, key: &str) -> Result<bool, DriveError> {
        Err(DriveError::Unsupported(key.to_string()))
    }

    /// Whether the key may begin to write the object `key`. What was begun is given up again, as far as the
    /// key may do that.
    ///
    /// # Errors
    ///
    /// The drive's.
    fn may_begin(&self, key: &str) -> Result<(), DriveError> {
        Err(DriveError::Unsupported(key.to_string()))
    }

    /// Aborts unfinished uploads that will not be resumed; how many.
    fn abort_stale(&self) -> usize {
        0
    }
}

/// Opens the drive a link names.
pub trait Opener {
    /// # Errors
    ///
    /// A code (`link-bad:config`, `trust-unreadable`).
    fn open(
        &self,
        link: &DriveLink,
        credentials: Credentials,
        resume_dir: &Path,
    ) -> Result<Box<dyn Handle>, String>;
}

struct S3Handle(S3Drive);

impl Handle for S3Handle {
    fn drive(&self) -> &dyn Drive {
        &self.0
    }

    fn add(&self, key: &str, bytes: &[u8]) -> Result<bool, DriveError> {
        let same = |etag: Option<String>, wanted: Option<String>| {
            etag.is_some() && etag.map(|e| e.to_ascii_lowercase()) == wanted
        };
        if bytes.len() <= ADD_PART {
            let etag = self.0.put_if(key, bytes, &Precondition::Absent)?;
            return Ok(same(etag, Some(object_etag(bytes))));
        }
        let upload = self.0.start_multipart(key)?;
        let sent = (|| -> Result<bool, DriveError> {
            let mut parts = Vec::new();
            let mut proved = true;
            for (at, part) in bytes.chunks(ADD_PART).enumerate() {
                let etag = self.0.upload_part(key, &upload, at + 1, part.to_vec())?;
                proved &= etag.trim_matches('"').eq_ignore_ascii_case(&object_etag(part));
                parts.push((at + 1, etag));
            }
            let whole = self
                .0
                .complete_multipart(key, &upload, &parts, Some(&Precondition::Absent))?;
            Ok(proved && same(whole, multipart_etag(&parts)))
        })();
        if sent.is_err() {
            let _ = self.0.abort_multipart(key, &upload);
        }
        sent
    }

    fn may_add(&self, key: &str) -> Result<bool, DriveError> {
        let upload = self.0.start_multipart(key)?;
        let sent = self.0.upload_part(key, &upload, 1, PROBE.to_vec());
        self.0.abort_multipart(key, &upload)?;
        Ok(sent?.trim_matches('"').eq_ignore_ascii_case(&object_etag(PROBE)))
    }

    fn may_begin(&self, key: &str) -> Result<(), DriveError> {
        let upload = self.0.start_multipart(key)?;
        let _ = self.0.abort_multipart(key, &upload);
        Ok(())
    }

    fn abort_stale(&self) -> usize {
        self.0.abort_stale_uploads()
    }
}

/// The real thing: an S3-compatible bucket over HTTPS.
#[derive(Clone, Debug, Default)]
pub struct S3Opener {
    transport: UreqTransport,
}

impl Opener for S3Opener {
    fn open(
        &self,
        link: &DriveLink,
        credentials: Credentials,
        resume_dir: &Path,
    ) -> Result<Box<dyn Handle>, String> {
        fs::create_dir_all(resume_dir).map_err(|_| "state-unusable".to_string())?;
        // the storage would seem to be down: every connection to it is refused here
        if link.endpoint.starts_with("https://") {
            if let Some(why) = self.transport.unreadable() {
                eprintln!("[azdrive] {why}");
                return Err("trust-unreadable".to_string());
            }
        }
        let config = S3Config {
            endpoint: link.endpoint.clone(),
            region: link.region.clone(),
            bucket: link.bucket.clone(),
            path_style: link.path_style,
        };
        let drive = S3Drive::new(config, credentials, Box::new(self.transport.clone()))
            .map_err(|_| "link-bad:config".to_string())?;
        Ok(Box::new(S3Handle(drive.with_resume_dir(resume_dir))))
    }
}

/// What went wrong with a drive call, in the terms the pass needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The storage does not answer: stop the pass, try later.
    Down,
    /// The storage refuses this server: stop the pass.
    Denied,
    /// The storage will not take more: stop the pass.
    Full,
    /// This file is the problem: go on with the next.
    File,
}

/// A failure with its code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: Kind,
    pub code: String,
}

impl Failure {
    fn file(code: &str) -> Failure {
        Failure {
            kind: Kind::File,
            code: code.to_string(),
        }
    }
}

/// A drive error as a code and a kind.
#[must_use]
pub fn classify(e: &DriveError) -> Failure {
    let (kind, code) = match e {
        // A file that is still on its way to the drive comes by itself, as a drive that is down does.
        DriveError::Transport(_) | DriveError::NotArrived { .. } => (Kind::Down, "storage-down"),
        DriveError::Denied { .. } | DriveError::Locked { .. } | DriveError::KeyRefused { .. } => {
            (Kind::Denied, "storage-denied")
        }
        DriveError::Service(service) => match service.azlin_error {
            Some(AzlinError::QuotaExceeded) => (Kind::Full, "storage-full"),
            Some(
                AzlinError::ReadOnlyUnpaid
                | AzlinError::ReadOnlyLockdown
                | AzlinError::ReadOnlyOperator
                | AzlinError::ReadOnlyMoving
                | AzlinError::DriveBanned
                | AzlinError::DriveArchived,
            ) => (Kind::Denied, "storage-readonly"),
            Some(AzlinError::CredentialsRevoked) => (Kind::Denied, "storage-denied"),
            Some(AzlinError::SessionExpired | AzlinError::CredentialsStale) => {
                (Kind::Denied, "credentials-expired")
            }
            Some(AzlinError::ClockSkew) => (Kind::Denied, "clock-skew"),
            Some(AzlinError::ObjectTooLarge) => (Kind::File, "file-too-large"),
            Some(
                AzlinError::Unavailable
                | AzlinError::Maintenance
                | AzlinError::Internal
                | AzlinError::MapStale
                | AzlinError::WrongBlock,
            ) => (Kind::Down, "storage-down"),
            _ => match service.status {
                401 | 403 => (Kind::Denied, "storage-denied"),
                404 => (Kind::Denied, "link-bad:bucket"),
                // a storage that does not know `If-None-Match`
                501 => (Kind::Denied, "storage-unsupported"),
                507 => (Kind::Full, "storage-full"),
                408 | 429 | 500..=599 => (Kind::Down, "storage-down"),
                _ => (Kind::File, "upload-failed"),
            },
        },
        DriveError::InvalidConfig(_) => (Kind::Denied, "link-bad:config"),
        DriveError::Io(_) => (Kind::File, "spool-read"),
        DriveError::Protocol(_) => (Kind::Down, "storage-down"),
        DriveError::InvalidKey { .. }
        | DriveError::NotFound { .. }
        | DriveError::InvalidRange { .. }
        | DriveError::Unsupported(_)
        | DriveError::Conflict { .. }
        | DriveError::Corrupt { .. }
        | DriveError::Cancelled => (Kind::File, "upload-failed"),
    };
    Failure {
        kind,
        code: code.to_string(),
    }
}

/// What one pass did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    /// The reason nothing was done: the link or the credentials are not usable (a code).
    pub waiting: Option<String>,
    pub uploaded: u64,
    pub acked: u64,
    /// Files whose upload or read-back went wrong in themselves.
    pub failed: u64,
    pub errors: Vec<String>,
    /// The storage did not answer.
    pub down: bool,
}

/// The uploader of one program run.
pub struct Uploader {
    paths: Paths,
    clock: Box<dyn Clock>,
    opener: Box<dyn Opener>,
    started: u64,
    pid: u32,
    /// Per file: tries so far and the earliest time of the next.
    tries: HashMap<String, (u32, u64)>,
    unreachable_since: Option<u64>,
    uploaded: u64,
    acked: u64,
    /// The storage proved a file in this run.
    proved: bool,
    /// Seconds between two passes, as the last pass left it.
    pub poll: u64,
}

fn read_capped(path: &Path, max: usize) -> Result<Option<Vec<u8>>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err("too-large".to_string());
    }
    Ok(Some(bytes))
}

/// Writes a file of the spool: the owner writes it, the group (`azlin`, which the deliver side is in) reads it.
fn write_shared(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o640);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

impl Uploader {
    #[must_use]
    pub fn new(paths: Paths, clock: Box<dyn Clock>, opener: Box<dyn Opener>) -> Uploader {
        let started = clock.now();
        Uploader {
            paths,
            clock,
            opener,
            started,
            pid: std::process::id(),
            tries: HashMap::new(),
            unreachable_since: None,
            uploaded: 0,
            acked: 0,
            proved: false,
            poll: POLL_SECONDS,
        }
    }

    fn load_link(&self) -> Result<DriveLink, String> {
        match read_capped(&self.paths.link, crate::link::MAX_FILE_BYTES) {
            Ok(Some(bytes)) => DriveLink::parse(&bytes),
            Ok(None) => Err("link-missing".to_string()),
            Err(e) if e == "too-large" => Err("link-bad:size".to_string()),
            Err(_) => Err("link-bad:unreadable".to_string()),
        }
    }

    fn waiting(&mut self, mut status: Status, mut report: PassReport, code: String) -> PassReport {
        self.poll = POLL_SECONDS;
        status.state = "waiting".to_string();
        status.waiting = Some(code.clone());
        status.last_error = Some(code.clone());
        self.fill_pending(&mut status);
        status.uploaded = self.uploaded;
        status.acked = self.acked;
        if status::write(&self.paths.state, &status).is_err() {
            report.errors.push("status-write".to_string());
        }
        report.waiting = Some(code);
        report
    }

    /// The sealed files without an ack, by name.
    fn pending(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.paths.spool) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for entry in entries.flatten().take(crate::upload::MAX_ENTRIES) {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str().and_then(name_of_sealed) else {
                continue;
            };
            if !self.paths.spool.join(ack_file(name)).exists() {
                names.push(name.to_string());
            }
        }
        names.sort();
        names
    }

    fn fill_pending(&self, status: &mut Status) {
        let now = self.clock.now();
        let mut oldest: Option<u64> = None;
        for name in self.pending() {
            status.pending_files += 1;
            if let Ok(meta) = fs::metadata(self.paths.spool.join(format!("{name}.azx"))) {
                status.pending_bytes += meta.len();
                let at = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());
                if let Some(at) = at {
                    oldest = Some(oldest.map_or(at, |o| o.min(at)));
                }
            }
            if self.paths.spool.join(err_file(&name)).exists() {
                status.failed_files += 1;
            }
        }
        status.oldest_pending_age = oldest.map(|at| now.saturating_sub(at));
        status.unreachable_since = self.unreachable_since;
    }

    /// One pass.
    pub fn pass(&mut self) -> PassReport {
        let now = self.clock.now();
        let mut report = PassReport::default();
        let mut status = Status::new(now, self.started, self.pid);
        let link = match self.load_link() {
            Ok(link) => link,
            Err(code) => return self.waiting(status, report, code),
        };
        status.drive = link.drive.clone();
        status.credentials_expire = link.credentials_expire;
        let (credentials, expire) = match link.credentials(now) {
            Ok(found) => found,
            Err(code) => return self.waiting(status, report, code),
        };
        status.credentials_expire = expire;
        if fs::create_dir_all(&self.paths.spool).is_err()
            || fs::create_dir_all(&self.paths.state).is_err()
        {
            return self.waiting(status, report, "spool-unusable".to_string());
        }
        let handle = match self
            .opener
            .open(&link, credentials, &self.paths.resume_dir())
        {
            Ok(handle) => handle,
            Err(code) => return self.waiting(status, report, code),
        };
        self.sweep_temp(now);
        for name in self.pending().into_iter().take(MAX_FILES_PER_PASS) {
            if self.tries.get(&name).is_some_and(|(_, next)| *next > now) {
                continue;
            }
            match self.send_one(handle.as_ref(), &name) {
                Ok(()) => {
                    report.uploaded += 1;
                    report.acked += 1;
                    self.uploaded += 1;
                    self.acked += 1;
                    self.proved = true;
                    self.unreachable_since = None;
                    self.tries.remove(&name);
                    let _ = fs::remove_file(self.paths.spool.join(err_file(&name)));
                }
                Err(failure) => {
                    report.errors.push(failure.code.clone());
                    self.note(&name, &failure);
                    match failure.kind {
                        Kind::Down => {
                            report.down = true;
                            self.unreachable_since.get_or_insert(now);
                            break;
                        }
                        Kind::Denied | Kind::Full => break,
                        Kind::File => report.failed += 1,
                    }
                }
            }
        }
        self.poll = if report.down {
            DOWN_POLL_SECONDS
        } else {
            POLL_SECONDS
        };
        let _ = handle.abort_stale();
        self.fill_pending(&mut status);
        status.uploaded = self.uploaded;
        status.acked = self.acked;
        status.last_error = report.errors.first().cloned();
        if status::write(&self.paths.state, &status).is_err() {
            report.errors.push("status-write".to_string());
        }
        report
    }

    /// Runs passes until `after` says to stop. `after` gets the report and the seconds to wait
    /// and returns whether to go on.
    pub fn run(&mut self, after: &mut dyn FnMut(&PassReport, u64) -> bool) {
        loop {
            let report = self.pass();
            if !after(&report, self.poll) {
                break;
            }
        }
    }

    /// Writes the note of a failure next to the file and sets the time of the next try.
    fn note(&mut self, name: &str, failure: &Failure) {
        let now = self.clock.now();
        let entry = self.tries.entry(name.to_string()).or_insert((0, 0));
        if failure.kind == Kind::File {
            entry.0 += 1;
            let backoff = (5u64.saturating_mul(1u64 << entry.0.min(20))).min(MAX_BACKOFF_SECONDS);
            entry.1 = now.saturating_add(backoff);
        }
        let note = ErrNote {
            code: failure.code.clone(),
            at: now,
            tries: entry.0,
        };
        let _ = fs::write(self.paths.spool.join(err_file(name)), note.to_json());
    }

    fn sweep_temp(&self, now: u64) {
        let Ok(entries) = fs::read_dir(&self.paths.spool) else {
            return;
        };
        for entry in entries.flatten().take(MAX_ENTRIES) {
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if !file_name.starts_with(TEMP_PREFIX) {
                continue;
            }
            let at = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            if at.is_some_and(|at| now.saturating_sub(at) > TEMP_SWEEP_SECONDS) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Uploads the file, makes sure that the storage has its bytes, writes the ack.
    fn send_one(&self, handle: &dyn Handle, name: &str) -> Result<(), Failure> {
        let path = self.paths.spool.join(format!("{name}.azx"));
        let len = fs::metadata(&path)
            .map_err(|_| Failure::file("spool-read"))?
            .len();
        if len == 0 {
            return Err(Failure::file("file-empty"));
        }
        if len > MAX_SEALED as u64 {
            return Err(Failure::file("file-too-large"));
        }
        let key = object_key(name).map_err(|_| Failure::file("name-bad"))?;
        // the object this file had no proof for is there: it is this file's own, not somebody else's
        let unproven = read_capped(&self.paths.spool.join(err_file(name)), MAX_RECORD_BYTES)
            .ok()
            .flatten()
            .and_then(|bytes| ErrNote::parse(&bytes).ok())
            .is_some_and(|note| note.code == UNPROVEN);
        let hash = place(handle, &key, &path, len, unproven && !self.proved)?;
        let ack = Ack {
            object: key,
            size: len,
            sha256: hash,
            at: self.clock.now(),
        };
        let temp = self
            .paths
            .spool
            .join(format!("{TEMP_PREFIX}{}", ack_file(name)));
        write_shared(&temp, ack.to_json().as_bytes()).map_err(|_| Failure::file("spool-write"))?;
        fs::rename(&temp, self.paths.spool.join(ack_file(name)))
            .map_err(|_| Failure::file("spool-write"))?;
        Ok(())
    }
}

/// The most entries of the spool that are looked at in one listing.
pub const MAX_ENTRIES: usize = 200_000;

/// Adds the file as the object `key` and makes sure that the storage has its bytes: by reading them back,
/// or, when this key may not read, by the storage's own answers. The hash of the bytes, as 64 digits.
/// `unproven`: this file was added before, nothing proved it, and this storage has proved no other since. It is not
/// sealed again under another name: that one would be as unproven, and the bucket would fill. The files behind it
/// go on.
fn place(handle: &dyn Handle, key: &str, path: &Path, len: u64, unproven: bool) -> Result<String, Failure> {
    let bytes = fs::read(path).map_err(|_| Failure::file("spool-read"))?;
    if bytes.len() as u64 != len {
        return Err(Failure::file("spool-read"));
    }
    let mut taken = false;
    let proved = match handle.add(key, &bytes) {
        Ok(proved) => proved,
        Err(DriveError::Conflict { .. }) => {
            taken = true;
            false
        }
        Err(e) => return Err(classify(&e)),
    };
    match read_back(handle.drive(), key, path, len) {
        Ok(hash) => Ok(hash),
        Err(e) if e.kind == Kind::Denied && e.code == "storage-denied" => {
            if proved {
                Ok(azlin_drop::handover::sha256_hex(&bytes))
            } else if taken {
                Err(Failure::file(if unproven { UNPROVEN } else { OBJECT_TAKEN }))
            } else {
                Err(Failure {
                    kind: Kind::Denied,
                    code: UNPROVEN.to_string(),
                })
            }
        }
        Err(e) if taken && e.kind == Kind::File && e.code.starts_with("readback-") => {
            Err(Failure::file(OBJECT_TAKEN))
        }
        Err(e) => Err(e),
    }
}

/// What the key of this server may do beyond adding mail copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// It adds under `.azlin/drop/` and was refused everywhere else.
    Drop,
    /// It can read, list, write or delete something more than this server needs.
    Wide,
}

/// Asks the storage whether this key does anything but add under `.azlin/drop/`. Only a refusal of every
/// question says that it does not.
///
/// - Read: the file every drive with a drop key has. S3 answers "refused" for an object that is not there to a
///   key that may read and not list, so an object that never exists alone proves nothing.
/// - Write: an upload is begun outside the folder and given up.
/// - Delete: a name that no object ever has. Where that is allowed, nothing is lost by it.
/// - List: the drive, its mail and its own folder.
///
/// It cannot know what the key may do in another bucket of the same account.
///
/// # Errors
///
/// The storage did not answer, or refused for another reason than the rights of the key.
pub fn reach(handle: &dyn Handle) -> Result<Reach, Failure> {
    let never = "0".repeat(NAME_LEN);
    let mail = format!("mail/Inbox/{never}.eml");
    let keys = format!(".azlin/keys/{never}");
    let dropped = object_key(&never).unwrap_or_default();
    let drive = handle.drive();
    let list = |prefix: &str| drive.list(&ListRequest::recursive(prefix)).map(drop);
    let questions: [&dyn Fn() -> Result<(), DriveError>; 9] = [
        &|| drive.head(DROP_KEY_OBJECT).map(drop),
        &|| drive.head(&mail).map(drop),
        &|| list(""),
        &|| list("mail/"),
        &|| list(".azlin/"),
        &|| handle.may_begin(&mail),
        &|| handle.may_begin(&keys),
        &|| drive.delete(&mail),
        &|| drive.delete(&dropped),
    ];
    for ask in questions {
        match ask() {
            Err(e) => {
                let failure = classify(&e);
                match (failure.kind, failure.code.as_str()) {
                    (Kind::Denied, "storage-denied") => {}
                    // "not found" and "not possible" are answers to a key that is let in
                    (Kind::File | Kind::Full, _) => return Ok(Reach::Wide),
                    _ => return Err(failure),
                }
            }
            Ok(()) => return Ok(Reach::Wide),
        }
    }
    Ok(Reach::Drop)
}

/// Reads the object back in pieces and compares every piece with the file; the hash of what was
/// read, as 64 hexadecimal digits.
fn read_back(drive: &dyn Drive, key: &str, path: &Path, len: u64) -> Result<String, Failure> {
    let info = drive.head(key).map_err(|e| classify(&e))?;
    if info.size != len {
        return Err(Failure::file("readback-size"));
    }
    let mut file = File::open(path).map_err(|_| Failure::file("spool-read"))?;
    let mut stream = Sha256Stream::new();
    let mut start = 0u64;
    while start < len {
        let end = (start + READ_BACK_CHUNK - 1).min(len - 1);
        let got = drive
            .get_range(key, ByteRange::new(start, Some(end)))
            .map_err(|e| classify(&e))?;
        let mut local =
            vec![0u8; usize::try_from(end - start + 1).map_err(|_| Failure::file("spool-read"))?];
        file.read_exact(&mut local)
            .map_err(|_| Failure::file("spool-read"))?;
        if got != local {
            return Err(Failure::file("readback-mismatch"));
        }
        stream.update(&got);
        start = end + 1;
    }
    Ok(to_hex(&stream.finish()))
}
