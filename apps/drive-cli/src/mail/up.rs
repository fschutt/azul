//! One pass over the spool: every sealed file without an ack goes to the storage, and its paper comes back.
//!
//! A pass that cannot reach the storage ends at the first file. A file that is wrong in itself gets a note and a later try, and the files
//! behind it go on. Nothing is deleted here.
//!
//! A long mail lies in several files. The storage takes a later one only when the first one is there, so the first ones of all mails go
//! first.
//!
//! What the sealing side has asked for is compared with the file before it leaves. Another file or another question under a name gets the
//! note `file-changed`, and the sealing side seals the mail again.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use azlin_content::pack::pack_name;
use azlin_deliver::spool::{Spool, SpoolError};
use azlin_drop::handover::{ErrNote, FILE_CHANGED, OBJECT_TAKEN};
use azlin_wire::{
    head::Header,
    values::{ObjectLength, Setting},
    verbs::RequestUpload,
};

use super::{
    link::{MailLink, MAX_FILE_BYTES},
    storage::{Failure, Handed, Opener, Reach, Storage},
};
use crate::{
    status::{self, Status},
    time::Clock,
};

/// Seconds between two passes.
pub const POLL_SECONDS: u64 = 20;
/// Seconds between two passes while the storage does not answer.
pub const DOWN_POLL_SECONDS: u64 = 60;
/// Files looked at in one pass.
pub const MAX_FILES_PER_PASS: usize = 500;
/// The longest a file waits between two tries.
pub const MAX_BACKOFF_SECONDS: u64 = 3600;
/// A temp file of the spool is removed after this many seconds.
pub const TEMP_SWEEP_SECONDS: u64 = 24 * 3600;
/// So often a later piece is offered to a storage that does not have the first one, before the mail is sealed again. It can be that one
/// server has not heard of the first piece yet, and it can be that somebody has deleted the half mail in the storage.
pub const TRIES_WITHOUT_FIRST: u32 = 6;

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
}

/// What one pass did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    /// The reason nothing was done: the link or the storage cannot be used (a code).
    pub waiting: Option<String>,
    /// Files that the storage has now, by its receipts. Each has its ack.
    pub acked: u64,
    /// Files that are wrong in themselves, or that the storage did not take.
    pub failed: u64,
    pub errors: Vec<String>,
    /// The storage did not answer.
    pub down: bool,
}

/// What this run knows of a file that is not done.
#[derive(Clone, Copy, Debug, Default)]
struct Tries {
    so_far: u32,
    next: u64,
}

/// The uploader of one program run.
pub struct Uploader {
    paths: Paths,
    clock: Box<dyn Clock>,
    opener: Box<dyn Opener>,
    /// The open storage, and the link by which it was opened. Another link closes it.
    open: Option<(MailLink, Box<dyn Storage>)>,
    started: u64,
    pid: u32,
    tries: HashMap<String, Tries>,
    unreachable_since: Option<u64>,
    acked: u64,
    /// Seconds between two passes, as the last pass left it.
    pub poll: u64,
}

fn read_capped(path: &Path, max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    // one byte more than a link has: the reader of the link refuses it
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// Reads the link file.
///
/// # Errors
///
/// `link-missing`, `link-bad:unreadable`, or a code of [`MailLink::parse`].
pub fn read_link(path: &Path) -> Result<MailLink, String> {
    match read_capped(path, MAX_FILE_BYTES) {
        Ok(Some(bytes)) => MailLink::parse(&bytes),
        Ok(None) => Err("link-missing".to_string()),
        Err(_) => Err("link-bad:unreadable".to_string()),
    }
}

/// The question that lies next to a sealed file, when it is one about this name.
fn ask_of(spool: &Spool, name: &str) -> Result<RequestUpload, Failure> {
    let bytes = spool.read_ask(name).map_err(|why| match why {
        // the sealing side writes it before the file, so somebody has taken it away
        SpoolError::Missing | SpoolError::NoFile | SpoolError::TooLarge => Failure::new(Reach::File, FILE_CHANGED),
        SpoolError::Io(_) => Failure::new(Reach::File, "spool-read"),
    })?;
    RequestUpload::decode(&bytes)
        .ok()
        .filter(|ask| ask.drop.to_string() == name)
        .ok_or(Failure::new(Reach::File, FILE_CHANGED))
}

impl Uploader {
    #[must_use]
    pub fn new(paths: Paths, clock: Box<dyn Clock>, opener: Box<dyn Opener>) -> Uploader {
        let started = clock.now();
        Uploader {
            paths,
            clock,
            opener,
            open: None,
            started,
            pid: std::process::id(),
            tries: HashMap::new(),
            unreachable_since: None,
            acked: 0,
            poll: POLL_SECONDS,
        }
    }

    /// Ends a pass that could not begin. What waits in the spool is said all the same.
    fn waiting(&mut self, mut status: Status, mut report: PassReport, code: String) -> PassReport {
        self.poll = POLL_SECONDS;
        status.state = "waiting".to_string();
        status.waiting = Some(code.clone());
        status.last_error = Some(code.clone());
        // a folder that is not there holds nothing
        if let Ok(spool) = Spool::open(&self.paths.spool) {
            self.fill_pending(&spool, &mut status);
        }
        self.write_status(status, &mut report);
        report.waiting = Some(code);
        report
    }

    fn write_status(&self, mut status: Status, report: &mut PassReport) {
        status.unreachable_since = self.unreachable_since;
        status.acked = self.acked;
        if status::write(&self.paths.state, &status).is_err() {
            report.errors.push("status-write".to_string());
        }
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

    /// Opens the storage of `link`, unless it is open already.
    fn open_storage(&mut self, link: MailLink) -> Result<(), Failure> {
        if self.open.as_ref().is_some_and(|(open, _)| *open == link) {
            return Ok(());
        }
        // the old one goes first: it holds the folder of the account
        self.open = None;
        let storage = self.opener.open(&link, &self.paths.state)?;
        self.open = Some((link, storage));
        // It was closed because it could not be reached the first time, or because it had refused this server, which is an answer too.
        self.unreachable_since = None;
        Ok(())
    }

    /// One pass.
    pub fn pass(&mut self) -> PassReport {
        let now = self.clock.now();
        let mut report = PassReport::default();
        let mut status = Status::new(now, self.started, self.pid);
        let link = match read_link(&self.paths.link) {
            Ok(link) => link,
            Err(code) => {
                self.open = None;
                return self.waiting(status, report, code);
            }
        };
        status.space = link.space.to_string();
        // The folder is opened here, once. Every file of this pass is reached from it.
        let (Ok(spool), Ok(())) = (Spool::open_or_make(&self.paths.spool), fs::create_dir_all(&self.paths.state)) else {
            return self.waiting(status, report, "spool-unusable".to_string());
        };
        if let Err(Failure { reach, code }) = self.open_storage(link) {
            if reach == Reach::Down {
                report.down = true;
                self.unreachable_since.get_or_insert(now);
            }
            return self.waiting(status, report, code.to_string());
        }
        spool.sweep_temp(now, TEMP_SWEEP_SECONDS);
        self.send_all(&spool, now, &mut report);
        self.poll = if report.down { DOWN_POLL_SECONDS } else { POLL_SECONDS };
        self.fill_pending(&spool, &mut status);
        status.last_error = report.errors.first().cloned();
        self.write_status(status, &mut report);
        report
    }

    fn send_all(&mut self, spool: &Spool, now: u64, report: &mut PassReport) {
        let waiting = spool.waiting();
        self.tries.retain(|name, _| waiting.binary_search(name).is_ok());
        let due: Vec<String> = waiting.into_iter().filter(|name| self.tries.get(name).is_none_or(|tries| tries.next <= now)).collect();
        let mut asks: Vec<(String, Result<RequestUpload, Failure>)> =
            due.into_iter().take(MAX_FILES_PER_PASS).map(|name| (ask_of(spool, &name), name)).map(|(ask, name)| (name, ask)).collect();
        asks.sort_by_key(|(_, ask)| ask.as_ref().is_ok_and(|ask| ask.first != Setting::Unset));
        for (name, ask) in asks {
            let sent = ask.and_then(|ask| self.send_one(spool, &name, &ask));
            let failure = match sent {
                Ok(Sent::Acked) => {
                    report.acked += 1;
                    self.acked += 1;
                    self.tries.remove(&name);
                    spool.remove_note(&name);
                    continue;
                }
                Ok(Sent::NotYet) => continue,
                Err(failure) => failure,
            };
            report.errors.push(failure.code.to_string());
            self.note(spool, &name, failure);
            match failure.reach {
                Reach::Down => {
                    report.down = true;
                    self.unreachable_since.get_or_insert(now);
                    return;
                }
                // The next pass opens the storage anew: the key of this server may have been changed for that.
                Reach::Refused => {
                    self.unreachable_since = None;
                    self.open = None;
                    return;
                }
                Reach::Full => {
                    self.unreachable_since = None;
                    return;
                }
                Reach::File => report.failed += 1,
            }
        }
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
    fn note(&mut self, spool: &Spool, name: &str, failure: Failure) {
        let now = self.clock.now();
        let tries = self.tries.entry(name.to_string()).or_default();
        if failure.reach == Reach::File {
            tries.so_far += 1;
            let backoff = (5u64 << tries.so_far.min(20)).min(MAX_BACKOFF_SECONDS);
            tries.next = now.saturating_add(backoff);
        }
        let note = ErrNote {
            code: failure.code.to_string(),
            at: now,
            tries: tries.so_far,
        };
        // drop: the next try of this file writes the note again, and the status of this pass holds the same code.
        let _ = spool.write_note(name, &note.to_json());
    }

    fn send_one(&mut self, spool: &Spool, name: &str, ask: &RequestUpload) -> Result<Sent, Failure> {
        let file = |code| Failure::new(Reach::File, code);
        let first_waits = match ask.first {
            Setting::Unset => false,
            Setting::Is(first) => spool.waiting().contains(&first.to_string()),
        };
        if first_waits {
            return Ok(Sent::NotYet);
        }
        let sealed = spool.read_sealed(name, ObjectLength::MOST).map_err(|why| match why {
            // something else lies there, a link for example
            SpoolError::TooLarge | SpoolError::NoFile => file(FILE_CHANGED),
            // taken away since the list of this pass was made
            SpoolError::Missing | SpoolError::Io(_) => file("spool-read"),
        })?;
        if sealed.len() as u64 != ask.length.get() || pack_name(&sealed) != ask.hash {
            return Err(file(FILE_CHANGED));
        }
        let Some((_, storage)) = &self.open else {
            return Err(Failure::new(Reach::Down, "storage-down"));
        };
        let handed = storage.hand_over(ask, sealed)?;
        // Whatever it says, it has answered.
        self.unreachable_since = None;
        match handed {
            Handed::Stored { paper } => {
                spool.write_ack(name, &paper).map_err(|_| file("spool-write"))?;
                Ok(Sent::Acked)
            }
            Handed::TooFew => Err(file("too-few-receipts")),
            // For a mail that a device has filed already there is no paper any more. Under a new name it gets one, and the devices file it once.
            Handed::IdTaken | Handed::TakenOut => Err(file(OBJECT_TAKEN)),
            Handed::NoFirst => {
                let tries = self.tries.get(name).map_or(0, |tries| tries.so_far);
                Err(file(if tries < TRIES_WITHOUT_FIRST { "first-missing" } else { OBJECT_TAKEN }))
            }
            Handed::Over => Err(Failure::new(Reach::Refused, "request-over")),
            Handed::OtherSender => Err(Failure::new(Reach::Refused, "other-sender")),
            Handed::TooManyFiles | Handed::TooManyBytes => Err(Failure::new(Reach::Full, "request-full")),
        }
    }
}

/// What came of one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    Acked,
    /// The first piece of its mail has to go before it.
    NotYet,
}

#[cfg(test)]
#[path = "up_test.rs"]
mod tests;
