//! The engine: one pass of what `azdrive deliver` does, and the loop around it.
//!
//! A pass reads the rule file and the drop file again, then for each mailbox: reads the acks of the
//! sync side (a message is `verified` only when enough servers of the storage have signed that they
//! hold each piece of it, with the hash that this program noted), notices new mail, notices old mail
//! when the user chose to copy it, seals what is noticed, and deletes what is verified when the rule
//! says so and the delay has passed.
//! Every step is written to the journal before the next one starts, so a crash at any point
//! leaves a journal that says where each message was. A message is never deleted before its
//! `verified` line, and a failed step leaves the message where it is.

use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
};

use azlin_content::pack::pack_name;
use azlin_drop::{
    handover::{self, sha256_hex},
    Entropy,
};
use azlin_regbase::{DocumentKey, DropId, LeaderTime};
use azlin_requests::{Folder, Mail};
use azlin_wire::values::ObjectLength;

use crate::{
    disk,
    dropfile::{self, Dropped},
    first_key,
    jmap::{self, EmailInfo, Folders, Jmap, JmapConnect, JmapError, When},
    journal::{At, Event, Item, Journal, Now, Piece, PieceLine, Step, DEFAULT_ROTATE_BYTES},
    letter::{self, NotSealed},
    proof::{NewestMap, Next, Unproved},
    rules::{self, mailbox_id, Backlog, Loaded, MailboxRule, Rules},
    spool::{Spool, Usage},
    status::{self, MailboxStatus, Status},
    time::Clock,
};

/// Messages sealed per mailbox in one pass.
pub const MAX_SEAL_PER_PASS: usize = 100;
/// Messages deleted per mailbox in one pass.
pub const MAX_DELETE_PER_PASS: usize = 500;
/// Old messages noticed per mailbox in one pass (each is one flushed journal line).
pub const MAX_NOTICE_PER_PASS: usize = 2000;
/// Pages of `Email/changes` read per mailbox in one pass.
pub const MAX_CHANGE_PAGES: usize = 100;
/// Pages of one folder listing (500 ids each) read in one pass.
pub const MAX_QUERY_PAGES: usize = 4000;
/// Tries of a download that answers wrongly before the message is given up (`failed`).
pub const MAX_ATTEMPTS: u32 = 5;
/// How often one message is sealed again in one run because its object name was taken.
pub const MAX_RESEALS: u32 = 3;
/// After this many seconds a message whose download failed for good is tried again (and at each start).
pub const RETRY_FAILED_SECONDS: u64 = 24 * 3600;
/// An ack the journal does not know is removed after this many seconds.
pub const FOREIGN_ACK_SECONDS: u64 = 7 * 24 * 3600;
/// A temp file of the spool is removed after this many seconds.
pub const TEMP_SWEEP_SECONDS: u64 = 24 * 3600;
/// The longest password file that is read.
pub const MAX_PASSWORD_BYTES: u64 = 4096;
/// The name of the global hold flag in the state folder; `hold.<mailbox>` holds one mailbox.
pub static HOLD_FILE: &str = "hold";

/// Where the files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub rules: PathBuf,
    pub drop_file: PathBuf,
    pub spool: PathBuf,
    pub state: PathBuf,
}

impl Paths {
    /// The paths the install step makes.
    #[must_use]
    pub fn standard() -> Paths {
        Paths {
            rules: PathBuf::from("/etc/azlin/rules.json"),
            drop_file: PathBuf::from("/etc/azlin/drop.json"),
            spool: PathBuf::from("/var/lib/azlin/spool"),
            state: PathBuf::from("/var/lib/azlin/state"),
        }
    }

    /// The flag that holds every mailbox (`None`) or one (`Some(first 8 digits)`).
    #[must_use]
    pub fn hold(&self, mailbox: Option<&str>) -> PathBuf {
        match mailbox {
            None => self.state.join(HOLD_FILE),
            Some(id) => self.state.join(format!("{HOLD_FILE}.{id}")),
        }
    }
}

/// What one pass did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    /// The reason nothing was done: a file is missing or refused (a stable code).
    pub waiting: Option<String>,
    pub noticed: u64,
    pub sealed: u64,
    pub verified: u64,
    pub deleted: u64,
    pub skipped: u64,
    /// The codes of what went wrong, in order.
    pub errors: Vec<String>,
    /// Some mailbox could not be reached.
    pub down: bool,
}

/// How many messages of a mailbox are on the server, for the app's question about old mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklogCount {
    pub id: String,
    pub address: String,
    pub inbox: u64,
    pub junk: u64,
    /// Of those, how many arrived before the first look (all of them until there is one).
    pub old: u64,
    pub backlog: Backlog,
    pub error: Option<String>,
}

enum Stop {
    /// Ends the work of this mailbox in this pass.
    Jmap(JmapError),
    Mailbox(String),
    /// Ends the pass: something the program cannot work without (the journal, the spool).
    Pass(String),
}

impl From<JmapError> for Stop {
    fn from(e: JmapError) -> Stop {
        Stop::Jmap(e)
    }
}

/// What is the same for every mailbox of a pass.
struct Cx {
    spool: Spool,
    /// Where the copies go, and the key that they are sealed to.
    drop: Dropped,
    sender: Rc<DocumentKey>,
    max_message: usize,
    base: String,
}

/// Whether the spool may take more.
struct Gate {
    bytes: u64,
    cap: u64,
    min_free: u64,
    full: bool,
    low: bool,
}

impl Gate {
    fn blocked(&mut self, free: Option<u64>) -> bool {
        if self.bytes >= self.cap {
            self.full = true;
            return true;
        }
        if free.is_some_and(|f| f < self.min_free) {
            self.low = true;
            return true;
        }
        false
    }
}

/// The file whose lock says that a program works on the journal of a state folder.
pub static LOCK_FILE: &str = "lock";

/// The one program that works on the journal of `state`: `run` and `restore` hold it, so what one writes
/// is never missed by the other. The lock ends with the file (also when the program is killed).
///
/// # Errors
///
/// `state-unusable`, or `busy` when another program has it.
pub fn lock_state(state: &Path) -> Result<fs::File, String> {
    fs::create_dir_all(state).map_err(|_| "state-unusable".to_string())?;
    let file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(state.join(LOCK_FILE))
        .map_err(|_| "state-unusable".to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err("busy".to_string()),
        Err(fs::TryLockError::Error(_)) => Err("state-unusable".to_string()),
    }
}

fn read_capped(path: &Path, max: usize) -> Result<Option<Vec<u8>>, String> {
    let file = match fs::File::open(path) {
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

fn load_rules(paths: &Paths) -> Result<Loaded, String> {
    let bytes = match read_capped(&paths.rules, rules::MAX_FILE_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err("rules-missing".to_string()),
        Err(e) if e == "too-large" => return Err("rules-too-big".to_string()),
        Err(_) => return Err("rules-bad:unreadable".to_string()),
    };
    Rules::parse(&bytes)
}

pub(crate) fn read_password(path: &str) -> Result<String, &'static str> {
    let file = fs::File::open(path).map_err(|_| "password-missing")?;
    let mut bytes = Vec::new();
    file.take(MAX_PASSWORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "password-missing")?;
    if bytes.len() as u64 > MAX_PASSWORD_BYTES {
        return Err("password-bad");
    }
    let text = String::from_utf8(bytes).map_err(|_| "password-bad")?;
    let trimmed = text.trim_end_matches(['\n', '\r']);
    if trimmed.is_empty() || trimmed.contains(['\n', '\r']) {
        return Err("password-bad");
    }
    Ok(trimmed.to_string())
}

fn hash8(hash: &str) -> String {
    hash.chars().take(8).collect()
}

/// The code for a JMAP error of one mailbox.
fn jmap_code(e: &JmapError, id: &str) -> String {
    match e {
        JmapError::Down(_) => format!("jmap-down:{id}"),
        JmapError::Denied => format!("jmap-denied:{id}"),
        other => format!("{}:{id}", other.code()),
    }
}

/// What came of giving a message a new name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Again {
    /// It has a new name and is sealed under it.
    Waits,
    /// It had [`MAX_RESEALS`] names in this run: it stays on the server and is not sealed again.
    TooOften,
}

/// Whether the sync side says about a piece that it has to be sealed again: the storage has something else under its name, or
/// its files are not the ones that this program wrote.
fn has_to_be_new(spool: &Spool, piece: &Piece) -> bool {
    let code = spool.note_code(&piece.name());
    code.is_some_and(|code| code == handover::OBJECT_TAKEN || code == handover::FILE_CHANGED)
}

/// Whether the files of a message in the spool are all there, with the bytes that this program sealed for it.
fn has_our_files(spool: &Spool, item: &Item) -> bool {
    let is_there = |piece: &Piece| {
        let sealed = spool.read_sealed(&piece.name(), ObjectLength::MOST);
        piece.at == At::Storage || sealed.is_ok_and(|sealed| pack_name(&sealed) == piece.hash)
    };
    !item.pieces.is_empty() && item.pieces.iter().all(is_there)
}

/// Reads the bytes free on the disk at a path, `None` when it cannot.
pub type FreeReading = Box<dyn Fn(&Path) -> Option<u64>>;

/// The engine of one program run.
pub struct Engine {
    paths: Paths,
    clock: Box<dyn Clock>,
    connect: Box<dyn JmapConnect>,
    entropy: Box<dyn Entropy>,
    /// The key that signs the mails, once it was read.
    sender: Option<Rc<DocumentKey>>,
    free: FreeReading,
    journal: Journal,
    started: u64,
    pid: u32,
    rotate_bytes: u64,
    attempts: HashMap<(String, String), u32>,
    /// How often a message was sealed again because its object name was taken, in this run.
    resealed: HashMap<(String, String), u32>,
    /// When the messages whose download failed are tried again.
    retry_failed_at: u64,
    reconciled: bool,
    notice_budget: usize,
    /// Seconds between two passes of `run`, as the last pass read them from the rule file.
    pub poll: u64,
}

impl Engine {
    /// An engine for these paths. Opens the journal (and makes the state folder).
    ///
    /// # Errors
    ///
    /// The reason the journal cannot be used.
    pub fn new(
        paths: Paths,
        clock: Box<dyn Clock>,
        connect: Box<dyn JmapConnect>,
        entropy: Box<dyn Entropy>,
    ) -> Result<Engine, String> {
        let journal = Journal::open(&paths.state)?;
        let started = clock.now();
        Ok(Engine {
            paths,
            clock,
            connect,
            entropy,
            sender: None,
            free: Box::new(disk::free_bytes),
            journal,
            started,
            pid: std::process::id(),
            rotate_bytes: DEFAULT_ROTATE_BYTES,
            attempts: HashMap::new(),
            resealed: HashMap::new(),
            retry_failed_at: 0,
            reconciled: false,
            notice_budget: MAX_NOTICE_PER_PASS,
            poll: rules::DEFAULT_POLL_SECONDS,
        })
    }

    /// Replaces the free-space reading (a test pretends the disk is full).
    pub fn set_free(&mut self, free: FreeReading) {
        self.free = free;
    }

    /// Replaces the length at which the journal is rotated.
    pub fn set_rotate_bytes(&mut self, bytes: u64) {
        self.rotate_bytes = bytes;
    }

    /// Replaces how many old messages one pass notices.
    pub fn set_notice_budget(&mut self, budget: usize) {
        self.notice_budget = budget;
    }

    #[must_use]
    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    /// Whether a "Stop deleting" flag holds this mailbox. When the disk does not say whether there is one, it does: a mail that was deleted is gone.
    #[must_use]
    pub fn held(&self, mailbox: &str) -> bool {
        let is_free = |flag: PathBuf| matches!(flag.try_exists(), Ok(false));
        !(is_free(self.paths.hold(None)) && is_free(self.paths.hold(Some(mailbox))))
    }

    fn log(&mut self, ev: &Event) -> Result<(), Stop> {
        self.journal
            .append(ev)
            .map_err(|_| Stop::Pass("journal-write".to_string()))
    }

    fn load_rules(&self) -> Result<Loaded, String> {
        load_rules(&self.paths)
    }

    /// The rule file of these paths, without an engine.
    ///
    /// # Errors
    ///
    /// The code of the file when it is missing or refused.
    pub fn rules_at(paths: &Paths) -> Result<Rules, String> {
        load_rules(paths).map(|loaded| loaded.rules)
    }

    fn load_drop(&self) -> Result<Dropped, String> {
        let bytes = match read_capped(&self.paths.drop_file, dropfile::MAX_FILE_BYTES) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Err("drop-file-missing".to_string()),
            Err(e) if e == "too-large" => return Err("drop-file-bad:size".to_string()),
            Err(_) => return Err("drop-file-bad:unreadable".to_string()),
        };
        dropfile::load_drop(&bytes)
    }

    /// The key that signs the mails of this server.
    fn load_sender(&mut self) -> Result<Rc<DocumentKey>, String> {
        if let Some(key) = &self.sender {
            return Ok(Rc::clone(key));
        }
        let key = letter::sender(&self.paths.state, &mut *self.entropy).map_err(|why| why.code().to_string())?;
        Ok(Rc::clone(self.sender.insert(Rc::new(key))))
    }

    fn finish_waiting(
        &mut self,
        mut status: Status,
        mut report: PassReport,
        code: String,
    ) -> PassReport {
        self.poll = rules::DEFAULT_POLL_SECONDS;
        status.state = "waiting".to_string();
        status.waiting = Some(code.clone());
        status.last_error = Some(code.clone());
        // a folder that is not there holds nothing
        let usage = Spool::open(&self.paths.spool).map_or_else(|_| Usage::default(), |spool| spool.usage());
        status.spool_files = usage.files;
        status.spool_bytes = usage.bytes;
        if status::write(&self.paths.state, &status).is_err() {
            report.errors.push("status-write".to_string());
        }
        report.waiting = Some(code);
        report
    }

    /// One pass.
    pub fn pass(&mut self) -> PassReport {
        let now = self.clock.now();
        let mut report = PassReport::default();
        let mut status = Status::new(now, self.started, self.pid);
        status.journal_damaged = self.journal.damaged;
        if self.journal.rotate_if_over(self.rotate_bytes, now).is_err() {
            report.errors.push("journal-rotate".to_string());
        }
        let loaded = match self.load_rules() {
            Ok(loaded) => loaded,
            Err(code) => return self.finish_waiting(status, report, code),
        };
        let drop = match self.load_drop() {
            Ok(drop) => drop,
            Err(code) => return self.finish_waiting(status, report, code),
        };
        // Before anything else: a receipt for a mail that was sealed to a wrong key would have the mail deleted here.
        if let Err(why) = first_key::is_the_first(&self.paths.state, &drop) {
            return self.finish_waiting(status, report, why.code().to_string());
        }
        let sender = match self.load_sender() {
            Ok(sender) => sender,
            Err(code) => return self.finish_waiting(status, report, code),
        };
        let rules = loaded.rules;
        self.poll = rules.poll_seconds;
        status.notes = loaded.notes;
        status.drop_suite = Some(drop.suite());
        status.drop_key_id = Some(drop.key_id());
        status.spool_cap_bytes = rules.spool_max_bytes;
        let Ok(spool) = Spool::open_or_make(&self.paths.spool) else {
            report.errors.push("spool-unusable".to_string());
            return self.finish_waiting(status, report, "spool-unusable".to_string());
        };
        spool.sweep_temp(now, TEMP_SWEEP_SECONDS);
        self.reconcile(&spool, &rules, !self.reconciled, &mut report);
        self.reconciled = true;
        if now >= self.retry_failed_at {
            self.retry_failed_at = now.saturating_add(RETRY_FAILED_SECONDS);
            self.try_failed_again(&rules, &mut report);
        }
        self.collect_acks(&spool, &drop, &mut report, &mut status);
        let usage = spool.usage();
        let mut gate = Gate {
            bytes: usage.bytes,
            cap: rules.spool_max_bytes,
            min_free: rules.min_free_bytes,
            full: false,
            low: false,
        };
        let cx = Cx {
            spool,
            drop,
            sender,
            max_message: usize::try_from(rules.max_message_bytes).unwrap_or(usize::MAX),
            base: rules.jmap.clone(),
        };
        for rule in &rules.mailboxes {
            let id = mailbox_id(&rule.address);
            let result = self.mailbox_work(&cx, rule, &id, &mut gate, &mut report);
            let mut jmap_state = "ok";
            let mut last_error = None;
            let mut stop_pass = false;
            match result {
                Ok(()) => {}
                Err(Stop::Jmap(e)) => {
                    jmap_state = match e {
                        JmapError::Down(_) => "down",
                        JmapError::Denied => "denied",
                        _ => "ok",
                    };
                    if matches!(e, JmapError::Down(_)) {
                        report.down = true;
                    }
                    last_error = Some(jmap_code(&e, &id));
                }
                Err(Stop::Mailbox(code)) => {
                    if code.starts_with("password-") {
                        jmap_state = "unknown";
                    }
                    last_error = Some(code);
                }
                Err(Stop::Pass(code)) => {
                    last_error = Some(code);
                    stop_pass = true;
                }
            }
            if let Some(code) = &last_error {
                report.errors.push(code.clone());
            }
            status
                .mailboxes
                .push(self.mailbox_status(rule, &id, jmap_state, last_error, now));
            if stop_pass {
                break;
            }
        }
        let usage = cx.spool.usage();
        status.spool_files = usage.files;
        status.spool_bytes = usage.bytes;
        status.spool_full = gate.full || usage.bytes >= rules.spool_max_bytes;
        status.disk_low =
            gate.low || (self.free)(&self.paths.spool).is_some_and(|f| f < rules.min_free_bytes);
        if status.spool_full {
            report.errors.push("spool-full".to_string());
        }
        if status.disk_low {
            report.errors.push("disk-low".to_string());
        }
        status.last_error = report.errors.first().cloned();
        if status::write(&self.paths.state, &status).is_err() {
            report.errors.push("status-write".to_string());
        }
        report
    }

    /// Runs passes until `after` says to stop. `after` gets the report of the pass, waits as long
    /// as the engine's `poll` says and returns whether to go on.
    pub fn run(&mut self, after: &mut dyn FnMut(&PassReport, u64) -> bool) {
        loop {
            let report = self.pass();
            if !after(&report, self.poll) {
                break;
            }
        }
    }

    fn mailbox_status(
        &self,
        rule: &MailboxRule,
        id: &str,
        jmap_state: &str,
        last_error: Option<String>,
        now: u64,
    ) -> MailboxStatus {
        let mut counts = self.journal.counts(id);
        let (fresh, old) = self.journal.verified_split(id);
        let waiting = if rule.delete_after_sync {
            fresh
                + if rule.backlog == Backlog::CopyDelete {
                    old
                } else {
                    0
                }
        } else {
            0
        };
        counts.kept += counts.verified.saturating_sub(waiting);
        counts.verified = waiting;
        let state = self.journal.mailbox(id);
        let last_verified_at = self.journal.last_verified(id);
        let (oldest_verified, oldest_unverified) = self.journal.oldest(id);
        let next_delete_at = if waiting > 0 {
            oldest_verified.map(|at| at.saturating_add(rule.delay_seconds))
        } else {
            None
        };
        MailboxStatus {
            id: id.to_string(),
            address: rule.address.clone(),
            delete_after_sync: rule.delete_after_sync,
            delay_seconds: rule.delay_seconds,
            backlog: rule.backlog,
            counts,
            jmap: jmap_state.to_string(),
            held: self.held(id),
            next_delete_at,
            oldest_unverified_age: oldest_unverified.map(|at| now.saturating_sub(at)),
            backlog_done: state.bdone,
            backlog_total: state.bpos.values().sum(),
            last_verified_at,
            last_error,
        }
    }

    /// A sealed message is sealed again under new names when the sync side's note says so about one of its pieces and, at the
    /// first pass of a run (`first`), when a file of it is not in the spool any more (someone removed it) or the journal does
    /// not know what the files were.
    fn reconcile(&mut self, spool: &Spool, rules: &Rules, first: bool, report: &mut PassReport) {
        for rule in &rules.mailboxes {
            let id = mailbox_id(&rule.address);
            let lost = self
                .journal
                .items_where(&id, &[Step::Sealed], usize::MAX, |item| {
                    let mut waiting = item.pieces.iter().filter(|piece| piece.at == At::Spool);
                    (first && item.pieces.is_empty())
                        || waiting.any(|piece| (first && !spool.has_sealed(&piece.name())) || has_to_be_new(spool, piece))
                });
            for (email, item) in lost {
                match self.seal_again(spool, &id, &email, &item) {
                    Ok(Again::Waits) => {}
                    Ok(Again::TooOften) => report.errors.push(format!("{}:{id}", handover::OBJECT_TAKEN)),
                    Err(code) => {
                        report.errors.push(code.to_string());
                        return;
                    }
                }
            }
        }
    }

    /// Takes the files of a message out of the spool: it is sealed again under new names in this pass or the next. All of its
    /// pieces are new then, because each one names the first. What the storage has of the old ones is a mail that never becomes
    /// whole, and no device files it.
    fn seal_again(&mut self, spool: &Spool, id: &str, email: &str, item: &Item) -> Result<Again, &'static str> {
        if item.pieces.iter().any(|piece| spool.has_sealed(&piece.name())) {
            // a name of 128 random bits is taken once in a lifetime: a storage that says so of every
            // name is not filled with copies of one message
            let times = self.resealed.entry((id.to_string(), email.to_string())).or_insert(0);
            if *times >= MAX_RESEALS {
                return Ok(Again::TooOften);
            }
            *times += 1;
        }
        for old in &item.pieces {
            spool.remove_all(&old.name());
        }
        let ev = Event::new(self.clock.now(), id, Step::Sealing).email(email).hash(&item.hash);
        self.log(&ev).map_err(|_| "journal-write")?;
        Ok(Again::Waits)
    }

    /// A message whose bytes the server did not give is no lost message: it is tried again.
    fn try_failed_again(&mut self, rules: &Rules, report: &mut PassReport) {
        for rule in &rules.mailboxes {
            let id = mailbox_id(&rule.address);
            let failed = self.journal.items_where(&id, &[Step::Failed], usize::MAX, |_| true);
            for (email, _) in failed {
                let now = self.clock.now();
                if self.log(&Event::new(now, &id, Step::Seen).email(&email)).is_err() {
                    report.errors.push("journal-write".to_string());
                    return;
                }
            }
        }
    }

    /// The message that the spool name `name` belongs to, and which of its pieces it is.
    fn piece_of(&self, name: &str) -> Option<(String, String, Item, Piece)> {
        let (mailbox, email) = self.journal.by_object(name)?;
        let item = self.journal.item(mailbox, email)?;
        let drop: DropId = name.parse().ok()?;
        let piece = item.pieces.iter().find(|piece| piece.drop == drop)?;
        Some((mailbox.to_string(), email.to_string(), item.clone(), *piece))
    }

    /// Reads the acks. A piece counts as stored when its paper proves it for the hash that the journal noted; the message is
    /// `verified` with the last of its pieces.
    fn collect_acks(&mut self, spool: &Spool, drop: &Dropped, report: &mut PassReport, status: &mut Status) {
        let now = self.clock.now();
        let acked = spool.acked_names();
        if acked.is_empty() {
            return;
        }
        let mut newest = match NewestMap::open(&self.paths.state, &drop.place) {
            Ok(newest) => newest,
            Err(lost) => {
                report.errors.push(Unproved::Map(lost).code().to_string());
                return;
            }
        };
        for name in acked {
            let Some((mailbox, email, item, piece)) = self.piece_of(&name) else {
                status.foreign_acks += 1;
                if spool.ack_age(&name, now).is_some_and(|age| age > FOREIGN_ACK_SECONDS) {
                    spool.remove_all(&name);
                }
                continue;
            };
            if piece.at == At::Storage {
                // the program stopped between the line and the files
                spool.remove_all(&name);
                continue;
            }
            let paper = spool.read_ack(&name).ok().flatten().ok_or(Unproved::NoPaper);
            let proved = paper.and_then(|paper| newest.stored(&drop.place, (piece.drop, piece.hash), &paper));
            let why = match proved {
                Ok(stored) => {
                    match self.journal.stored(self.clock.now(), &mailbox, &email, &stored) {
                        Ok(Now::TheMessage) => report.verified += 1,
                        Ok(Now::OnePiece) => {}
                        Err(_) => {
                            report.errors.push("journal-write".to_string());
                            return;
                        }
                    }
                    spool.remove_all(&name);
                    continue;
                }
                Err(why) => why,
            };
            report.errors.push(format!("{}:{name}", why.code()));
            match why.next() {
                Next::Wait => {}
                Next::AnotherPaper => spool.remove_ack(&name),
                Next::SealAgain => {
                    spool.remove_ack(&name);
                    match self.seal_again(spool, &mailbox, &email, &item) {
                        Ok(Again::Waits) => {}
                        Ok(Again::TooOften) => report.errors.push(format!("{}:{mailbox}", handover::OBJECT_TAKEN)),
                        Err(code) => {
                            report.errors.push(code.to_string());
                            return;
                        }
                    }
                }
            }
        }
    }

    fn mailbox_work(
        &mut self,
        cx: &Cx,
        rule: &MailboxRule,
        id: &str,
        gate: &mut Gate,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        let password = read_password(&rule.password_file)
            .map_err(|code| Stop::Mailbox(format!("{code}:{id}")))?;
        let mut jmap = self.connect.connect(&cx.base, &rule.login, &password)?;
        self.note_account(id, &jmap.account())?;
        self.note_store(id, cx)?;
        let mut folders = jmap.folders()?;
        if folders.inbox.is_none() && folders.junk.is_none() {
            return Err(Stop::Mailbox(format!("jmap-protocol:no-folders:{id}")));
        }
        if self.journal.mailbox(id).baseline_state.is_none() {
            let state = jmap.email_state()?;
            let now = self.clock.now();
            self.log(&Event::new(now, id, Step::Baseline).value(&state))?;
        }
        self.notice_new(jmap.as_mut(), id, &mut folders, report)?;
        if rule.backlog != Backlog::Undecided {
            self.notice_backlog(jmap.as_mut(), id, &folders, report)?;
        }
        self.seal_pending(jmap.as_mut(), cx, rule, id, &folders, gate, report)?;
        self.delete_verified(jmap.as_mut(), rule, id, &folders, report)
    }

    /// Writes the account the ids of this mailbox belong to. When it is another one than before, the
    /// journal forgets the old one's messages: the mailbox was deleted and made again.
    fn note_account(&mut self, id: &str, account: &str) -> Result<(), Stop> {
        if self.journal.mailbox(id).account.as_deref() == Some(account) {
            return Ok(());
        }
        let now = self.clock.now();
        self.log(&Event::new(now, id, Step::Account).value(account))?;
        // the failed tries of a message of the old account are not those of a new one with the same id
        self.attempts.retain(|(mailbox, _), _| mailbox != id);
        self.resealed.retain(|(mailbox, _), _| mailbox != id);
        Ok(())
    }

    /// Writes the storage the copies of this mailbox go to. When it is another one than before, the journal
    /// forgets the messages: the new storage has none of them, so everything on the server is old mail, which is
    /// copied and kept. What was sealed for the storage before is taken out of the spool.
    fn note_store(&mut self, id: &str, cx: &Cx) -> Result<(), Stop> {
        let store = cx.drop.place.store();
        let known = self.journal.mailbox(id).drive;
        if known.as_ref() == Some(&store) {
            return Ok(());
        }
        if known.is_some() {
            for (_, item) in self.journal.items_at(id, &[Step::Sealing, Step::Sealed, Step::Verified], usize::MAX) {
                for piece in &item.pieces {
                    cx.spool.remove_all(&piece.name());
                }
            }
            self.attempts.retain(|(mailbox, _), _| mailbox != id);
            self.resealed.retain(|(mailbox, _), _| mailbox != id);
        }
        let now = self.clock.now();
        self.log(&Event::new(now, id, Step::Drive).value(&store))
    }

    /// Mail that arrived after the first look: `Email/changes` from the cursor.
    fn notice_new(
        &mut self,
        jmap: &mut dyn Jmap,
        id: &str,
        folders: &mut Folders,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        for _ in 0..MAX_CHANGE_PAGES {
            let state = self.journal.mailbox(id);
            let Some(cursor) = state.cursor.clone() else {
                return Ok(());
            };
            match jmap.changes(&cursor, jmap::PAGE) {
                Ok(changes) => {
                    self.notice_ids(jmap, id, folders, &changes.created, false, report)?;
                    // a draft that was sent, a message taken back out of the trash
                    self.notice_ids(jmap, id, folders, &changes.updated, true, report)?;
                    if changes.new_state != cursor {
                        let now = self.clock.now();
                        self.log(&Event::new(now, id, Step::Cursor).value(&changes.new_state))?;
                    }
                    if !changes.has_more {
                        return Ok(());
                    }
                }
                Err(JmapError::CannotCalculateChanges) => {
                    // The new state is read BEFORE the folders are listed, so mail that arrives
                    // while they are listed is found by the next `changes`.
                    let fresh = jmap.email_state()?;
                    let window = When {
                        after: Some(state.baseline_at.unwrap_or(0)),
                        before: None,
                    };
                    self.notice_window(jmap, id, folders, window, false, usize::MAX, report)?;
                    // and mail that was moved in meanwhile with a date from before: nobody can say since when it is
                    // there, so it is old mail
                    self.notice_window(jmap, id, folders, When::default(), true, usize::MAX, report)?;
                    let now = self.clock.now();
                    self.log(&Event::new(now, id, Step::Cursor).value(&fresh))?;
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// The messages of `ids` the journal does not know (drafts and the trash are left out).
    ///
    /// Only what arrives is ever deleted by the rule. A message that came into sight later than it arrived
    /// (`late`), or that has a date from before the first look (one that was moved in, or put back from the
    /// storage), stays.
    fn notice_ids(
        &mut self,
        jmap: &mut dyn Jmap,
        id: &str,
        folders: &mut Folders,
        ids: &[String],
        late: bool,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        let first_look = self.journal.mailbox(id).baseline_at.unwrap_or(0);
        let mut again = true;
        for chunk in ids.chunks(jmap::PAGE) {
            let fresh: Vec<String> = chunk
                .iter()
                .filter(|e| self.journal.item(id, e).is_none())
                .cloned()
                .collect();
            if fresh.is_empty() {
                continue;
            }
            for info in jmap.get(&fresh)? {
                let wanted = |folders: &Folders| folders.ids().any(|f| info.mailbox_ids.contains(f));
                if again && !wanted(folders) {
                    // it may be in a folder that was made after the folders were listed
                    again = false;
                    *folders = jmap.folders()?;
                }
                if self.journal.item(id, &info.id).is_some() || !wanted(folders) {
                    continue;
                }
                let now = self.clock.now();
                let mut ev = Event::new(now, id, Step::Seen).email(&info.id);
                if late && info.received_at <= first_look {
                    ev = ev.old();
                }
                if late || info.received_at < first_look || !folders.is_incoming(&info.mailbox_ids) {
                    ev = ev.stays();
                }
                self.log(&ev)?;
                report.noticed += 1;
            }
        }
        Ok(())
    }

    /// Lists the folders in a time window and notices the ids the journal does not know. Returns
    /// the number of ids found per folder, and whether the whole window was looked at and held nothing new.
    #[allow(clippy::too_many_arguments)]
    fn notice_window(
        &mut self,
        jmap: &mut dyn Jmap,
        id: &str,
        folders: &Folders,
        when: When,
        old: bool,
        budget: usize,
        report: &mut PassReport,
    ) -> Result<(Vec<(String, u64)>, bool), Stop> {
        let mut totals = Vec::new();
        let mut complete = true;
        let mut noticed = 0usize;
        for folder in folders.ids() {
            let incoming = folders.is_incoming(std::slice::from_ref(folder));
            let mut position = 0usize;
            let mut total = 0u64;
            let mut finished = false;
            for _ in 0..MAX_QUERY_PAGES {
                let page = jmap.query(folder, when, position, jmap::QUERY_PAGE)?;
                let count = page.ids.len();
                total += count as u64;
                for email in &page.ids {
                    if self.journal.item(id, email).is_some() {
                        continue;
                    }
                    if noticed >= budget {
                        complete = false;
                        continue;
                    }
                    let now = self.clock.now();
                    let mut ev = Event::new(now, id, Step::Seen).email(email);
                    if old {
                        ev = ev.old();
                    }
                    if !incoming {
                        ev = ev.stays();
                    }
                    self.log(&ev)?;
                    noticed += 1;
                    report.noticed += 1;
                }
                if count < jmap::QUERY_PAGE {
                    finished = true;
                    break;
                }
                position += count;
            }
            if !finished {
                complete = false;
            }
            totals.push((folder.clone(), total));
        }
        // The pages are counted from the newest message on: when one is deleted while they are read, the next page
        // begins too late. So the end is reached only by a look that finds nothing new.
        Ok((totals, complete && noticed == 0))
    }

    /// Mail that was on the server before the first look, when the user chose to copy it.
    fn notice_backlog(
        &mut self,
        jmap: &mut dyn Jmap,
        id: &str,
        folders: &Folders,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        let state = self.journal.mailbox(id);
        if state.bdone {
            return Ok(());
        }
        // Everything that is there and that no change has named is old mail, whatever its date says: one that
        // arrived in the second of the first look, one with a date in the future.
        let (totals, complete) =
            self.notice_window(jmap, id, folders, When::default(), true, self.notice_budget, report)?;
        if complete {
            let now = self.clock.now();
            for (folder, total) in totals {
                self.log(&Event::new(now, id, Step::Bpos).value(&folder).number(total))?;
            }
            self.log(&Event::new(now, id, Step::Bdone))?;
        }
        Ok(())
    }

    fn skip(
        &mut self,
        id: &str,
        email: &str,
        code: &str,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        let now = self.clock.now();
        self.log(&Event::new(now, id, Step::Skipped).email(email).code(code))?;
        report.skipped += 1;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn seal_pending(
        &mut self,
        jmap: &mut dyn Jmap,
        cx: &Cx,
        rule: &MailboxRule,
        id: &str,
        folders: &Folders,
        gate: &mut Gate,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        let steps = [Step::Seen, Step::Sealing];
        let mut work = self
            .journal
            .items_where(id, &steps, MAX_SEAL_PER_PASS, |item| !item.backlog);
        if work.len() < MAX_SEAL_PER_PASS && rule.backlog != Backlog::Undecided {
            let more =
                self.journal
                    .items_where(id, &steps, MAX_SEAL_PER_PASS - work.len(), |item| {
                        item.backlog
                    });
            work.extend(more);
        }
        for chunk in work.chunks(jmap::PAGE) {
            let mut need: Vec<(String, Item)> = Vec::new();
            for (email, item) in chunk {
                // A crash between the files and their journal line: the files are there. When one is missing or is not ours,
                // the message is sealed again under new names.
                if item.step == Step::Sealing && has_our_files(&cx.spool, item) {
                    let now = self.clock.now();
                    self.log(&Event::new(now, id, Step::Sealed).email(email))?;
                    report.sealed += 1;
                    continue;
                }
                for old in &item.pieces {
                    cx.spool.remove_all(&old.name());
                }
                need.push((email.clone(), item.clone()));
            }
            if need.is_empty() {
                continue;
            }
            let ids: Vec<String> = need.iter().map(|(email, _)| email.clone()).collect();
            let infos = jmap.get(&ids)?;
            for (email, _) in need {
                if gate.blocked((self.free)(&self.paths.spool)) {
                    return Ok(());
                }
                let Some(info) = infos.iter().find(|i| i.id == email) else {
                    self.skip(id, &email, "gone", report)?;
                    continue;
                };
                self.seal_one(jmap, cx, rule, id, folders, &email, info, gate, report)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn seal_one(
        &mut self,
        jmap: &mut dyn Jmap,
        cx: &Cx,
        rule: &MailboxRule,
        id: &str,
        folders: &Folders,
        email: &str,
        info: &EmailInfo,
        gate: &mut Gate,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        if info.size > cx.max_message as u64 {
            return self.skip(id, email, "message-too-large", report);
        }
        let bytes = match jmap.download(&info.blob_id, cx.max_message) {
            Ok(bytes) => bytes,
            Err(JmapError::TooLarge) => return self.skip(id, email, "message-too-large", report),
            Err(e @ (JmapError::Down(_) | JmapError::Denied)) => return Err(e.into()),
            Err(_) => return self.attempt_failed(id, email, "download-failed", report),
        };
        if bytes.len() as u64 != info.size {
            return self.attempt_failed(id, email, "download-size", report);
        }
        self.attempts.remove(&(id.to_string(), email.to_string()));
        let hash = sha256_hex(&bytes);
        let in_junk = folders
            .junk
            .as_ref()
            .is_some_and(|junk| info.mailbox_ids.contains(junk));
        let folder = if in_junk {
            Folder::Junk
        } else if folders.is_incoming(&info.mailbox_ids) {
            Folder::Inbox
        } else {
            folders.place_of(&info.mailbox_ids).map_or(Folder::Inbox, |name| Folder::Other(name.to_owned()))
        };
        let received = LeaderTime::from_secs(info.received_at);
        let mail = Mail::new(received, folder, &info.keywords, Some(&rule.address));
        let Dropped { place, key } = &cx.drop;
        let pieces = letter::pieces(place, key, &cx.sender, mail, &bytes, &mut *self.entropy).map_err(|why| match why {
            NotSealed::Random => Stop::Pass(why.code().to_string()),
            NotSealed::Key | NotSealed::Form => Stop::Mailbox(format!("{}:{id}", why.code())),
        })?;
        drop(bytes);
        // the names and the hashes are on disk before the files are
        let now = self.clock.now();
        let lines = pieces.iter().map(|piece| PieceLine {
            drop: piece.drop,
            hash: piece.hash,
        });
        let mut ev = Event::new(now, id, Step::Sealing).email(email).hash(&hash8(&hash)).pieces(lines.collect());
        if jmap.max_upload().is_some_and(|max| info.size > max) {
            // Stalwart takes in by SMTP what it would not take back from us: such a message is copied and stays
            ev = ev.stays();
        }
        self.log(&ev)?;
        // The first piece comes last. The storage takes no other piece before it, so nothing of the message goes up before all
        // of it is here, and a stop in between leaves nothing there.
        for piece in pieces.iter().rev() {
            cx.spool
                .write_sealed(&piece.drop.to_string(), &piece.ask, &piece.sealed)
                .map_err(|_| Stop::Pass("spool-write".to_string()))?;
            gate.bytes = gate.bytes.saturating_add(piece.sealed.len() as u64);
        }
        let now = self.clock.now();
        self.log(&Event::new(now, id, Step::Sealed).email(email))?;
        report.sealed += 1;
        Ok(())
    }

    /// A download that came back wrong: tried again in the next pass, given up after
    /// [`MAX_ATTEMPTS`] (the message stays on the server).
    fn attempt_failed(
        &mut self,
        id: &str,
        email: &str,
        code: &str,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        let tries = self
            .attempts
            .entry((id.to_string(), email.to_string()))
            .or_insert(0);
        *tries += 1;
        if *tries < MAX_ATTEMPTS {
            return Ok(());
        }
        self.attempts.remove(&(id.to_string(), email.to_string()));
        let now = self.clock.now();
        self.log(&Event::new(now, id, Step::Failed).email(email).code(code))?;
        report.errors.push(format!("{code}:{id}"));
        Ok(())
    }

    fn delete_verified(
        &mut self,
        jmap: &mut dyn Jmap,
        rule: &MailboxRule,
        id: &str,
        folders: &Folders,
        report: &mut PassReport,
    ) -> Result<(), Stop> {
        if !rule.delete_after_sync || self.held(id) {
            return Ok(());
        }
        let now = self.clock.now();
        let with_old = rule.backlog == Backlog::CopyDelete;
        let delay = rule.delay_seconds;
        let due = self
            .journal
            .items_where(id, &[Step::Verified], MAX_DELETE_PER_PASS, |item| {
                (!item.backlog || with_old)
                    && !item.stays
                    && item
                        .verified_at
                        .is_some_and(|at| at.saturating_add(delay) <= now)
            });
        let mut refusal = None;
        for chunk in due.chunks(jmap::PAGE) {
            if self.held(id) {
                break;
            }
            // Where the message is now decides, not where it arrived. The state is read first: a move between this
            // look and the deletion makes the server refuse, and the next pass looks again.
            let state = jmap.email_state()?;
            let all: Vec<String> = chunk.iter().map(|(email, _)| email.clone()).collect();
            let infos = jmap.get(&all)?;
            let mut ids = Vec::new();
            for email in all {
                let at = self.clock.now();
                match infos.iter().find(|info| info.id == email) {
                    None => {
                        // the person deleted it
                        self.log(&Event::new(at, id, Step::Deleted).email(&email))?;
                    }
                    Some(info) if folders.is_only_incoming(&info.mailbox_ids) => ids.push(email),
                    // it was moved: this mark keeps it here, and it is stored as before
                    Some(_) => self.log(&Event::new(at, id, Step::Seen).email(&email).stays())?,
                }
            }
            if ids.is_empty() {
                continue;
            }
            let out = match jmap.destroy(&ids, &state) {
                Err(JmapError::StateMismatch) => return Ok(()),
                other => other?,
            };
            for email in out.gone.iter().filter(|e| ids.contains(e)) {
                let at = self.clock.now();
                self.log(&Event::new(at, id, Step::Deleted).email(email))?;
                report.deleted += 1;
            }
            if let Some((_, kind)) = out.refused.first() {
                refusal.get_or_insert_with(|| format!("jmap-refused:{id}:{kind}"));
            }
        }
        match refusal {
            Some(code) => Err(Stop::Mailbox(code)),
            None => Ok(()),
        }
    }

    /// How many messages each mailbox has on the server now, for the question about old mail.
    ///
    /// # Errors
    ///
    /// The code of the rule file when it is missing or refused.
    pub fn backlog_counts(&mut self) -> Result<Vec<BacklogCount>, String> {
        let rules = self.load_rules()?.rules;
        let mut out = Vec::new();
        for rule in &rules.mailboxes {
            let id = mailbox_id(&rule.address);
            let mut row = BacklogCount {
                id: id.clone(),
                address: rule.address.clone(),
                inbox: 0,
                junk: 0,
                old: 0,
                backlog: rule.backlog,
                error: None,
            };
            match self.count_mailbox(&rules.jmap, rule, &id) {
                Ok((inbox, junk, old)) => {
                    row.inbox = inbox;
                    row.junk = junk;
                    row.old = old;
                }
                Err(code) => row.error = Some(code),
            }
            out.push(row);
        }
        Ok(out)
    }

    fn count_mailbox(
        &mut self,
        base: &str,
        rule: &MailboxRule,
        id: &str,
    ) -> Result<(u64, u64, u64), String> {
        let password = read_password(&rule.password_file).map_err(|code| format!("{code}:{id}"))?;
        let mut jmap = self
            .connect
            .connect(base, &rule.login, &password)
            .map_err(|e| jmap_code(&e, id))?;
        let folders = jmap.folders().map_err(|e| jmap_code(&e, id))?;
        let baseline = self.journal.mailbox(id).baseline_at;
        let mut count = |folder: &Option<String>, when: When| -> Result<u64, String> {
            let Some(folder) = folder else { return Ok(0) };
            let mut total = 0u64;
            let mut position = 0usize;
            for _ in 0..MAX_QUERY_PAGES {
                let page = jmap
                    .query(folder, when, position, jmap::QUERY_PAGE)
                    .map_err(|e| jmap_code(&e, id))?;
                total += page.ids.len() as u64;
                if page.ids.len() < jmap::QUERY_PAGE {
                    break;
                }
                position += page.ids.len();
            }
            Ok(total)
        };
        let everything = When::default();
        let before = When {
            after: None,
            before: baseline,
        };
        let inbox = count(&folders.inbox, everything)?;
        let junk = count(&folders.junk, everything)?;
        let old = if baseline.is_some() {
            count(&folders.inbox, before)? + count(&folders.junk, before)?
        } else {
            inbox + junk
        };
        Ok((inbox, junk, old))
    }
}
