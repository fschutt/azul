//! How long the log of a finished job stays in its folder, and where a copy of it is kept.
//!
//! The rules, in this order:
//! - a log that a person read stays: `azci logs CODE` and a job picked in the window write the file `pinned` ([`Job::pin`]);
//! - the log of a passed job stays `[logs] passed_minutes` after the end of the job (10 by default), the log of a failed, cancelled
//!   or lost job `[logs] failed_days` (7 by default);
//! - a log that the storage location holds stays `passed_minutes`, whatever the result: `azci logs CODE` brings it back;
//! - a log that was there before the first start of an azci with these rules counts from that start, so an update removes a log
//!   at the earliest `passed_minutes` after it ([`kept_since`]).
//!
//! The size rule is the one of the work folders (`retention.rs`): logs count toward `[jobs] max_mb`.
//!
//! ```toml
//! [storage]
//! location = "drive:ci-logs"
//! [logs]
//! passed_minutes = 10
//! failed_days = 7
//! stream = "all"
//! stream_kinds = ["generator", "builder", "runner", "publisher"]
//! important = ["warning"]
//! shorten = 0
//! ```
//!
//! With a storage location the supervisor of a job puts the log there every 30 seconds while the job runs and once at its end
//! ([`Streamer`]). `stream = "failed"` puts the log of a job that failed, once, at its end. `stream_kinds` names the classes of
//! commands whose logs go there (`step_class.rs`); a command whose class cannot be read counts for every list.
//!
//! `shorten = N` keeps the last N lines of a finished log and every important line before them. A line is important when it holds
//! `error`, `FAILED` or `panicked` in any case, or a word of `[logs] important`.

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use crate::{
    clock::{iso_time, now_ms},
    job::{Code, Job, Printed, Spec, State, Status, Store},
    location::Folder,
    mesh::settings::{self, Settings, Stream},
    shell::{self, Shell},
    step_class::{self, Class, Context, InScript, PathState},
};

/// How long the log of a passed job stays, in minutes, when `ci.toml` says nothing.
pub const PASSED_MINUTES: u64 = 10;
/// How long the log of a failed job stays, in days, when `ci.toml` says nothing.
pub const FAILED_DAYS: u64 = 7;
/// The most days a setting may keep a log.
pub const MOST_FAILED_DAYS: u64 = 3650;
/// The most minutes a setting may keep a log: the same span.
pub const MOST_PASSED_MINUTES: u64 = MOST_FAILED_DAYS * 24 * 60;
/// The most lines `[logs] shorten` may name.
pub const MOST_SHORTEN: u64 = 1_000_000;
/// The words that mark a line as important in every setting, in any case.
pub static BUILT_IN: [&str; 3] = ["error", "FAILED", "panicked"];
/// How often the log of a running job goes to the storage location, in milliseconds.
pub const PUT_EVERY_MS: u64 = 30_000;
/// A longer line of a log is read in pieces of this size, in bytes.
const LONGEST_LINE: u64 = 1 << 20;
/// The file of the AzCI folder that holds when the first azci with these rules started here, in milliseconds.
const SINCE: &str = "logs-kept-since";
/// The file of a job folder that says the storage location holds the log: `<bytes> <ms>`.
const STORED: &str = "log-stored";
/// The file of a job folder that says why the log did not reach the storage location.
const MISSED: &str = "log-missed";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub passed_ms: u64,
    pub failed_ms: u64,
    /// Where a copy of the logs is kept; `None` keeps them on this machine only.
    pub location: Option<Folder>,
    pub stream: Stream,
    /// The classes of commands whose logs go to the storage location.
    pub kinds: Vec<Class>,
    /// The words that mark a line as important: the three that are built in, then the ones of `ci.toml`.
    pub important: Vec<String>,
    /// How many of its last lines a finished log keeps; 0 keeps the whole log.
    pub shorten: u64,
}

impl Policy {
    /// The policy of the settings, each value brought into its range; the second item holds what was brought.
    pub fn of(file: &Settings) -> (Policy, Vec<String>) {
        let mut notes = Vec::new();
        let mut capped = |name: &str, value: Option<u64>, default: u64, most: u64| match value {
            None => default,
            Some(n) if n > most => {
                notes.push(format!("[logs] {name} {n} is over the most, {most}; {most} is used"));
                most
            }
            Some(n) => n,
        };
        let passed = capped("passed_minutes", file.logs_passed_minutes, PASSED_MINUTES, MOST_PASSED_MINUTES);
        let failed = capped("failed_days", file.logs_failed_days, FAILED_DAYS, MOST_FAILED_DAYS);
        let shorten = capped("shorten", file.logs_shorten, 0, MOST_SHORTEN);
        let kinds = match &file.logs_stream_kinds {
            None => Class::ALL.to_vec(),
            Some(names) => Class::ALL.into_iter().filter(|class| names.iter().any(|name| name == class.name())).collect(),
        };
        let policy = Policy {
            passed_ms: passed * 60_000,
            failed_ms: failed * 86_400_000,
            location: file.storage_location.as_deref().and_then(Folder::of_location),
            stream: file.logs_stream.unwrap_or_default(),
            kinds,
            important: BUILT_IN.iter().map(|word| word.to_string()).chain(file.logs_important.iter().cloned()).collect(),
            shorten,
        };
        (policy, notes)
    }

    /// The policy of `ci.toml`.
    pub fn load(store: &Store) -> (Policy, Vec<String>) {
        Policy::of(&settings::load(store))
    }

    /// Whether the log of a job that runs `command` goes to the storage location.
    pub fn streams(&self, command: &str) -> bool {
        self.location.is_some() && self.stream != Stream::None && class_of(command).is_none_or(|class| self.kinds.contains(&class))
    }
}

/// The class of the command of a job: the highest class of its commands. `None` when the class of one of them cannot be read, or when
/// the command starts no program.
pub fn class_of(command: &str) -> Option<Class> {
    let functions = step_class::functions_of(command);
    let path_state = |_: &str| PathState::Missing;
    let programs_in = |_: &str, _: &str| InScript::NotThere;
    let earlier: Vec<(usize, String, Option<Class>)> = Vec::new();
    let cx = Context { path_state: &path_state, programs_in: &programs_in, earlier: &earlier, functions: &functions, artifacts: false, checkout: false };
    let mut highest: Option<Class> = None;
    for command in shell::commands(command, Shell::Bash) {
        if let Some(judgement) = step_class::judge(&command, &cx) {
            highest = highest.max(Some(judgement.class?));
        }
    }
    highest
}

/// How a job ended and when: `(true, ms)` for a failure, a cancel or a loss, `(false, ms)` for a pass, `None` while it goes on. A job
/// whose last sign of life is older than [`crate::retention::LOST_FOR_MS`] has ended with that sign.
pub fn ended_at(job: &Job, at: u64) -> Option<(bool, u64)> {
    let state = job.state();
    let beat = fs::read_to_string(job.dir.join("alive")).ok().and_then(|t| t.trim().parse::<u64>().ok());
    let last = beat.or(job.queued_ms()).unwrap_or(0);
    let end = if state.ended_ms > 0 { state.ended_ms } else { last };
    match state.status {
        Status::Passed => Some((false, end)),
        Status::Failed | Status::Partly | Status::Cancelled => Some((true, end)),
        Status::Preparing | Status::Running | Status::Lost => (at.saturating_sub(last) > crate::retention::LOST_FOR_MS).then_some((true, last)),
    }
}

/// When the first azci with these rules started in this folder, in milliseconds, and whether that is this call. The first call writes
/// `at`; every later call reads it.
pub fn kept_since(store: &Store, at: u64) -> (u64, bool) {
    let note = store.root.join(SINCE);
    if let Some(since) = fs::read_to_string(&note).ok().and_then(|t| t.trim().parse().ok()) {
        return (since, false);
    }
    (at, crate::private::write(&note, at.to_string()).is_ok())
}

/// How long the log of `job` stays after its end, in milliseconds.
fn stays_ms(job: &Job, failed: bool, policy: &Policy) -> u64 {
    // a log that should be in the storage location and is not (the drive is full) stays as long as the log of a failure
    let missed = job.dir.join(MISSED).exists();
    if (failed || missed) && !holds(job) {
        policy.failed_ms
    } else {
        policy.passed_ms
    }
}

/// The line of the first start: how many logs that were here before it stay, and until when. `None` when there is none.
pub fn first_notice(store: &Store, policy: &Policy, at: u64) -> Option<String> {
    let (mut short, mut long) = (0usize, 0usize);
    for job in store.jobs() {
        if job.log_bytes() == 0 || job.pinned() {
            continue;
        }
        if let Some((failed, _)) = ended_at(&job, at) {
            if stays_ms(&job, failed, policy) == policy.failed_ms {
                long += 1;
            } else {
                short += 1;
            }
        }
    }
    let part = |count: usize, kind: &str, stays: u64| {
        let word = if count == 1 { "log" } else { "logs" };
        let verb = if count == 1 { "stays" } else { "stay" };
        format!("{count} {word} of {kind} jobs {verb} until {}", iso_time(at.saturating_add(stays)))
    };
    let parts: Vec<String> = [(short, "passed", policy.passed_ms), (long, "failed", policy.failed_ms)]
        .into_iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, kind, stays)| part(count, kind, stays))
        .collect();
    (!parts.is_empty()).then(|| format!("{} ([logs] of ci.toml)", parts.join(", ")))
}

/// What a sweep of the logs did.
#[derive(Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub struct Aged {
    pub passed: usize,
    pub failed: usize,
    pub bytes: u64,
}

/// Removes the logs that are past their time. `at` and `since` are in milliseconds; a log counts from the end of its job or from
/// `since`, whichever is later.
pub fn sweep(store: &Store, policy: &Policy, at: u64, since: u64) -> Aged {
    let mut aged = Aged::default();
    for job in store.jobs() {
        let bytes = job.log_bytes();
        if bytes == 0 || job.pinned() {
            continue;
        }
        let Some((failed, end)) = ended_at(&job, at) else { continue };
        let stays = stays_ms(&job, failed, policy);
        if at.saturating_sub(end.max(since)) <= stays || crate::retention::held(&job) {
            continue;
        }
        let why = if holds(&job) {
            "the storage location holds the log ([storage] location of ci.toml)".to_string()
        } else if failed {
            format!("the log of a failed job stays {} days ([logs] failed_days of ci.toml)", policy.failed_ms / 86_400_000)
        } else {
            format!("the log of a passed job stays {} minutes ([logs] passed_minutes of ci.toml)", policy.passed_ms / 60_000)
        };
        if job.remove_log(&why).is_ok() {
            if failed {
                aged.failed += 1;
            } else {
                aged.passed += 1;
            }
            aged.bytes += bytes;
        }
    }
    aged
}

// ---------------------------------------------------------------------------------------------------------------
// the storage location

/// The name of the log of a job in the storage location.
pub fn name_of(code: Code) -> String {
    format!("logs/{code}.log")
}

/// The size of the log that the storage location holds, in bytes, when a put reached it.
fn stored_bytes(job: &Job) -> Option<u64> {
    fs::read_to_string(job.dir.join(STORED)).ok()?.split(' ').next()?.trim().parse().ok()
}

/// Whether the storage location holds the log as it is now: the last put was of this size, or the log has left this folder since.
pub fn holds(job: &Job) -> bool {
    stored_bytes(job).is_some_and(|bytes| !job.log_path().exists() || bytes == job.log_bytes())
}

/// Puts the log of `job` into `folder` and notes its size. The size is read first: a log that grows during the put is put again.
pub fn put(store: &Store, job: &Job, folder: &Folder) -> Result<u64, String> {
    let bytes = job.log_bytes();
    if let Err(why) = crate::kept_places::put(store, folder, &name_of(job.code), &job.log_path(), bytes) {
        let _ = crate::private::write(&job.dir.join(MISSED), format!("{why}\n"));
        return Err(why);
    }
    let _ = fs::remove_file(job.dir.join(MISSED));
    crate::private::write(&job.dir.join(STORED), format!("{bytes} {}\n", now_ms())).map_err(|e| format!("noting the copy of the log: {e}"))?;
    Ok(bytes)
}

/// Brings the log of `job` back from `folder` into its folder.
pub fn fetch(store: &Store, job: &Job, folder: &Folder) -> Result<(), String> {
    let scratch = store.root.join("log-fetch");
    let found = folder.get_sealed(&name_of(job.code), &scratch)?.ok_or_else(|| format!("{} holds no log of job {}", folder.name(), job.code))?;
    let part = job.dir.join("log.part");
    let copied = fs::File::open(&found).and_then(|mut from| io::copy(&mut from, &mut crate::private::create(&part)?)).and_then(|_| fs::rename(&part, job.log_path()));
    if matches!(folder, Folder::Drive { .. }) {
        let _ = fs::remove_file(&found);
    }
    copied.map(|_| ()).map_err(|e| {
        let _ = fs::remove_file(&part);
        format!("the log of job {}: {e}", job.code)
    })
}

/// A log that a person asks for: one that left this folder comes back from the storage location, or the answer says why it is gone.
pub fn bring_back(store: &Store, job: &Job) -> Result<(), String> {
    let Some(why) = job.log_removed() else { return Ok(()) };
    let folder = Policy::load(store).0.location.filter(|_| stored_bytes(job).is_some());
    match folder {
        Some(folder) => fetch(store, job, &folder),
        None => Err(format!("job {} has no log here: {why}", job.code)),
    }
}

/// The copy of a finished log for the storage location, when the settings ask for one. `None`: no copy is due.
fn put_final(store: &Store, job: &Job, policy: &Policy, failed: bool) -> Option<Result<u64, String>> {
    let due = match policy.stream {
        Stream::All => true,
        Stream::Failed => failed,
        Stream::None => false,
    };
    let folder = policy.location.as_ref().filter(|_| due && policy.streams(&job.spec().command))?;
    Some(put(store, job, folder))
}

/// Adds a line of azci to the log of a job.
fn note_in_log(job: &Job, line: &str) {
    if let Ok(mut log) = crate::private::append(&job.log_path()) {
        let _ = writeln!(log, "AzCI: {line}");
    }
}

/// The copies of the log of a running job: a thread puts the log into the storage location every `every` while the job runs, when
/// the settings ask for all logs. The thread ends when the value is dropped.
pub struct Streamer {
    store: Store,
    policy: Policy,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Streamer {
    /// The streamer of a job by the settings of `ci.toml`.
    pub fn start(store: &Store, job: &Job) -> Streamer {
        Streamer::with(store, job, Policy::load(store).0, Duration::from_millis(PUT_EVERY_MS))
    }

    pub fn with(store: &Store, job: &Job, policy: Policy, every: Duration) -> Streamer {
        let stop = Arc::new(AtomicBool::new(false));
        let live = policy.location.clone().filter(|_| policy.stream == Stream::All && policy.streams(&job.spec().command));
        let thread = live.map(|folder| {
            let (store, job, flag) = (store.clone(), job.clone(), stop.clone());
            let slice = Duration::from_millis(50).min(every);
            thread::spawn(move || {
                let mut sent = 0;
                loop {
                    let mut waited = Duration::ZERO;
                    while waited < every {
                        if flag.load(Ordering::Relaxed) {
                            return;
                        }
                        thread::sleep(slice);
                        waited += slice;
                    }
                    // a log that has grown since the last put goes again
                    if job.log_bytes() > sent {
                        if let Ok(bytes) = put(&store, &job, &folder) {
                            sent = bytes;
                        }
                    }
                }
            })
        });
        Streamer { store: store.clone(), policy, stop, thread }
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// The job has ended and nothing writes its log: the log is shortened when the settings say so, `ended` records the end, and the
    /// last copy goes to the storage location. A copy that fails is a line of the log.
    /// `printed` is the part of the log that the program wrote; `ended` gets where that part is in the log as it stays.
    pub fn finish(mut self, job: &Job, failed: bool, mut printed: Printed, ended: impl FnOnce(Printed) -> Result<(), String>) -> Result<(), String> {
        self.halt();
        if self.policy.shorten > 0 {
            if let Err(why) = shorten(job, self.policy.shorten, &self.policy.important, &mut printed) {
                note_in_log(job, &format!("the log stays whole: {why}"));
            }
        }
        ended(printed)?;
        if let Some(Err(why)) = put_final(&self.store, job, &self.policy, failed) {
            note_in_log(job, &format!("the log did not reach the storage location: {why}"));
        }
        Ok(())
    }
}

impl Drop for Streamer {
    fn drop(&mut self) {
        self.halt();
    }
}

/// The log of a step that failed outside a guest becomes a job of the store, so that `azci logs CODE` shows it and the rules of the
/// logs hold for it. The job has no work folder: the files of the step are in its checkout.
pub fn keep_step(store: &Store, command: &str, log: &Path, exit: Option<i32>, signal: Option<i32>, started_ms: u64) -> Result<Code, String> {
    let mut from = fs::File::open(log).map_err(|e| format!("the log of the step: {e}"))?;
    let job = store.create(&Spec { command: command.to_string(), ..Spec::default() }).map_err(|e| format!("a job for the log of the step: {e}"))?;
    let _ = fs::remove_dir(job.work());
    let _ = crate::private::write(&job.dir.join("work-removed"), "a step of the native lane: its files are in the checkout\n");
    crate::private::create(&job.log_path()).and_then(|mut to| io::copy(&mut from, &mut to)).map_err(|e| format!("the log of the step: {e}"))?;
    let state = State { exit, signal, started_ms, ended_ms: now_ms(), ..State::new(Status::Failed) };
    job.write_state(&state).map_err(|e| format!("the state of the log of the step: {e}"))?;
    let policy = Policy::load(store).0;
    if let Some(Err(why)) = put_final(store, &job, &policy, true) {
        note_in_log(&job, &format!("the log did not reach the storage location: {why}"));
    }
    Ok(job.code)
}

// ---------------------------------------------------------------------------------------------------------------
// a shorter log

/// Whether a line holds one of the words, in any case.
pub fn is_important(line: &[u8], words: &[String]) -> bool {
    words.iter().map(String::as_bytes).any(|word| !word.is_empty() && line.windows(word.len()).any(|part| part.eq_ignore_ascii_case(word)))
}

/// The next line of a log with its end of line, at most [`LONGEST_LINE`] bytes of it. False at the end of the log.
fn next_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<bool> {
    line.clear();
    Ok(reader.by_ref().take(LONGEST_LINE).read_until(b'\n', line)? > 0)
}

/// Shortens the log of a finished job to its last `keep` lines and every important line before them. A line in the place of the lines
/// that were left out says how many they were. The answer is the lines the log had and the lines that were left out; `None` when the log
/// stays as it is. The time notes of the log go with the lines. `printed`, the part of the log that the program wrote, moves with its lines.
pub fn shorten(job: &Job, keep: u64, words: &[String], printed: &mut Printed) -> io::Result<Option<(u64, u64)>> {
    let path = job.log_path();
    let mut line = Vec::new();
    let mut total = 0u64;
    let mut reader = BufReader::new(fs::File::open(&path)?);
    while next_line(&mut reader, &mut line)? {
        total += 1;
    }
    if total <= keep {
        return Ok(None);
    }
    let first_kept = total - keep;
    let part = job.dir.join("log.part");
    let mut out = io::BufWriter::new(crate::private::create(&part)?);
    let mut reader = BufReader::new(fs::File::open(&path)?);
    let (mut index, mut gap, mut left, mut at_line_start) = (0u64, 0u64, 0u64, true);
    // where the line begins, and how many bytes of the shorter log are written
    let (mut at, mut written) = (0u64, 0u64);
    let old = match printed {
        Printed::Between(from, to) => Some((*from, *to)),
        Printed::NotKnown | Printed::NotStarted(_) => None,
    };
    let (mut from, mut to) = (None, None);
    while next_line(&mut reader, &mut line)? {
        if index >= first_kept || is_important(&line, words) {
            // the line about a gap is azci's: it is no first line of the program, and no last one
            if old.is_some_and(|(_, old)| at >= old) {
                to.get_or_insert(written);
            }
            if gap > 0 {
                if !at_line_start {
                    out.write_all(b"\n")?;
                    written += 1;
                }
                let told = format!("AzCI: {gap} {} left out ([logs] shorten of ci.toml)\n", if gap == 1 { "line" } else { "lines" });
                out.write_all(told.as_bytes())?;
                written += told.len() as u64;
                gap = 0;
            }
            if old.is_some_and(|(old, _)| at >= old) {
                from.get_or_insert(written);
            }
            out.write_all(&line)?;
            written += line.len() as u64;
            at_line_start = line.ends_with(b"\n");
        } else {
            gap += 1;
            left += 1;
        }
        at += line.len() as u64;
        index += 1;
    }
    out.flush()?;
    drop(out);
    if left == 0 {
        fs::remove_file(&part)?;
        return Ok(None);
    }
    fs::rename(&part, &path)?;
    let _ = fs::remove_file(job.dir.join("log.times"));
    if old.is_some() {
        *printed = Printed::Between(from.unwrap_or(written), to.unwrap_or(written));
    }
    Ok(Some((total, left)))
}

#[cfg(test)]
#[path = "log_keep_test.rs"]
mod tests;
