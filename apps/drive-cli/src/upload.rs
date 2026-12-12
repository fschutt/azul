//! The uploader: one pass over the spool folder. For each sealed file without an ack it uploads
//! the file to `.azlin/drop/<name>`, reads the object back, compares every byte with its own
//! file and only then writes the ack. A pass that cannot reach the storage stops at the first
//! file; a file that is wrong in itself gets a note and a later try.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use azlin_drop::{
    handover::{ack_file, err_file, name_of_sealed, object_key, to_hex, Ack, ErrNote},
    seal::MAX_SEALED,
    suite::Sha256Stream,
};
use azul_storage::{
    ctl::Quiet, AzlinError, ByteRange, Credentials, Drive, DriveError, S3Config, S3Drive,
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

    /// Aborts unfinished uploads that will not be resumed; how many.
    fn abort_stale(&self) -> usize {
        0
    }
}

/// Opens the drive a link names.
pub trait Opener {
    /// # Errors
    ///
    /// A code (`link-bad:config`).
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
        DriveError::Transport(_) => (Kind::Down, "storage-down"),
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
                507 => (Kind::Full, "storage-full"),
                408 | 429 | 500..=599 => (Kind::Down, "storage-down"),
                _ => (Kind::File, "upload-failed"),
            },
        },
        DriveError::InvalidConfig(_) => (Kind::Denied, "link-bad:config"),
        DriveError::Io(_) => (Kind::File, "spool-read"),
        DriveError::Protocol(_) => (Kind::Down, "storage-down"),
        _ => (Kind::File, "upload-failed"),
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
            match self.send_one(handle.drive(), &name) {
                Ok(()) => {
                    report.uploaded += 1;
                    report.acked += 1;
                    self.uploaded += 1;
                    self.acked += 1;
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

    /// Uploads the file, reads it back, writes the ack.
    fn send_one(&self, drive: &dyn Drive, name: &str) -> Result<(), Failure> {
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
        drive
            .put_file(&key, &path, &Quiet)
            .map_err(|e| classify(&e))?;
        let hash = read_back(drive, &key, &path, len)?;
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
