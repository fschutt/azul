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
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use azlin_deliver::spool::{Spool, SpoolError};
use azlin_drop::{
    handover::{object_key, to_hex, Ack, ErrNote, DROP_KEY_OBJECT, NAME_LEN},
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
pub const READ_BACK_CHUNK: usize = 8 * 1024 * 1024;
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

    /// Ends a pass that could not begin. What waits in the spool is said all the same.
    fn waiting(&mut self, mut status: Status, mut report: PassReport, code: String) -> PassReport {
        self.poll = POLL_SECONDS;
        status.state = "waiting".to_string();
        status.waiting = Some(code.clone());
        status.last_error = Some(code.clone());
        status.unreachable_since = self.unreachable_since;
        // a folder that is not there holds nothing
        if let Ok(spool) = Spool::open(&self.paths.spool) {
            self.fill_pending(&spool, &mut status);
        }
        status.uploaded = self.uploaded;
        status.acked = self.acked;
        if status::write(&self.paths.state, &status).is_err() {
            report.errors.push("status-write".to_string());
        }
        report.waiting = Some(code);
        report
    }

    fn fill_pending(&self, spool: &Spool, status: &mut Status) {
        let mut oldest: Option<u64> = None;
        for name in spool.waiting() {
            status.pending_files += 1;
            if let Some(sealed) = spool.sealed(&name) {
                status.pending_bytes += sealed.bytes;
                oldest = Some(oldest.map_or(sealed.at, |o| o.min(sealed.at)));
            }
            if spool.has_note(&name) {
                status.failed_files += 1;
            }
        }
        let now = self.clock.now();
        status.oldest_pending_age = oldest.map(|at| now.saturating_sub(at));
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
        // The folder is opened here, once. Every file of this pass is reached from it.
        let (Ok(spool), Ok(())) = (Spool::open_or_make(&self.paths.spool), fs::create_dir_all(&self.paths.state)) else {
            return self.waiting(status, report, "spool-unusable".to_string());
        };
        let handle = match self
            .opener
            .open(&link, credentials, &self.paths.resume_dir())
        {
            Ok(handle) => handle,
            Err(code) => return self.waiting(status, report, code),
        };
        spool.sweep_temp(now, TEMP_SWEEP_SECONDS);
        for name in spool.waiting().into_iter().take(MAX_FILES_PER_PASS) {
            if self.tries.get(&name).is_some_and(|(_, next)| *next > now) {
                continue;
            }
            match self.send_one(&spool, handle.as_ref(), &name) {
                Ok(()) => {
                    report.uploaded += 1;
                    report.acked += 1;
                    self.uploaded += 1;
                    self.acked += 1;
                    self.proved = true;
                    self.unreachable_since = None;
                    self.tries.remove(&name);
                    spool.remove_note(&name);
                }
                Err(failure) => {
                    report.errors.push(failure.code.clone());
                    self.note(&spool, &name, &failure);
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
        self.fill_pending(&spool, &mut status);
        status.unreachable_since = self.unreachable_since;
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
    fn note(&mut self, spool: &Spool, name: &str, failure: &Failure) {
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
        // drop: the next try of this file writes the note again, and the status of this pass holds the same code.
        let _ = spool.write_note(name, &note.to_json());
    }

    /// Uploads the file, makes sure that the storage has its bytes, writes the ack.
    fn send_one(&self, spool: &Spool, handle: &dyn Handle, name: &str) -> Result<(), Failure> {
        // Read once: what goes up, what is compared with the storage and what the ack says are the same bytes.
        let bytes = spool.read_sealed(name, MAX_SEALED as u64).map_err(|e| {
            Failure::file(match e {
                SpoolError::TooLarge => "file-too-large",
                SpoolError::Missing | SpoolError::NoFile | SpoolError::Io(_) => "spool-read",
            })
        })?;
        if bytes.is_empty() {
            return Err(Failure::file("file-empty"));
        }
        let key = object_key(name).map_err(|_| Failure::file("name-bad"))?;
        // the object this file had no proof for is there: it is this file's own, not somebody else's
        let unproven = spool.note_code(name).as_deref() == Some(UNPROVEN);
        let hash = place(handle, &key, &bytes, unproven && !self.proved)?;
        let ack = Ack {
            object: key,
            size: bytes.len() as u64,
            sha256: hash,
            at: self.clock.now(),
        };
        spool.write_ack(name, &ack.to_json()).map_err(|_| Failure::file("spool-write"))
    }
}

/// Adds the bytes of a file as the object `key` and makes sure that the storage has its bytes: by reading them back,
/// or, when this key may not read, by the storage's own answers. The hash of the bytes, as 64 digits.
/// `unproven`: this file was added before, nothing proved it, and this storage has proved no other since. It is not
/// sealed again under another name: that one would be as unproven, and the bucket would fill. The files behind it
/// go on.
fn place(handle: &dyn Handle, key: &str, bytes: &[u8], unproven: bool) -> Result<String, Failure> {
    let mut taken = false;
    let proved = match handle.add(key, bytes) {
        Ok(proved) => proved,
        Err(DriveError::Conflict { .. }) => {
            taken = true;
            false
        }
        Err(e) => return Err(classify(&e)),
    };
    match read_back(handle.drive(), key, bytes) {
        Ok(hash) => Ok(hash),
        Err(e) if e.kind == Kind::Denied && e.code == "storage-denied" => {
            if proved {
                Ok(azlin_drop::handover::sha256_hex(bytes))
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

/// Reads the object back in pieces and compares every piece with the bytes of the file; the hash of what was
/// read, as 64 hexadecimal digits.
fn read_back(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<String, Failure> {
    let len = bytes.len() as u64;
    let info = drive.head(key).map_err(|e| classify(&e))?;
    if info.size != len {
        return Err(Failure::file("readback-size"));
    }
    let mut stream = Sha256Stream::new();
    let mut start = 0u64;
    for piece in bytes.chunks(READ_BACK_CHUNK) {
        let end = start + piece.len() as u64;
        let got = drive
            .get_range(key, ByteRange::new(start, Some(end - 1)))
            .map_err(|e| classify(&e))?;
        if got != piece {
            return Err(Failure::file("readback-mismatch"));
        }
        stream.update(&got);
        start = end;
    }
    Ok(to_hex(&stream.finish()))
}
