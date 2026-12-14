//! The hooks of a job, like the hooks of git: when a job ends, azci does what the one who started it asked for. `azci run ... --on-finish
//! resume --on-fail resume` (or `--then-resume`) restarts the agent session that started the job with one short message, so that the
//! agent does not poll and does not wake every few minutes. An action is `resume`, `notify` or `exec:<script>`. A script
//! `$AZCI_HOME/hooks/on-finish`, `on-fail`, `on-cancel`, `on-timeout` or `on-lost` runs when it is there, and so does one of the repository
//! (`.azci/hooks/`) once it was trusted with `azci hooks trust <file>`: an untrusted script of a repository is never run.
//!
//! What makes it keep its word, and what does not:
//! - The wish is an INTENT, a file of the job folder written (flushed, then renamed) BEFORE the job starts. A delivery is done by whoever
//!   renames the intent first, so a job that ends is acted on once, whichever of the paths below gets there first.
//! - A guard object with `Drop` ([`Guard`]) delivers when the process that started the job leaves its scope. That covers a normal return,
//!   an early return with `?` and a panic that unwinds. It does NOT run on SIGKILL, `std::process::abort`, a build with `panic = "abort"`, a
//!   segfault, `std::process::exit`, the OOM killer or a power loss. It is the fast path, not the guarantee.
//! - The guarantee is the journal and two other paths. A small detached process, `azci hook-run <job>` (the same program, its own process
//!   group), waits for the job to end and delivers; it survives the death of the process that started it, and a job that vanished without
//!   a final state is event `lost`. And every start of azci sweeps the intents of jobs that ended while nothing ran and delivers them, so
//!   even a reboot ends in one delivery, late. If the process dies between the claim and the end of the delivery, the claim is taken back
//!   after ten minutes: that one window is at-least-once.
//! - No signal handlers: they would need a global flag or a crate for the signals, and the two paths above do not depend on them.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::{
    follow,
    job::{now_ms, Job, State, Status, Store},
    replicate, runner,
};

/// More jobs than this waiting for a hook are refused with a diagnostic.
pub const MOST_PENDING: usize = 64;
/// The message that wakes a session is at most this long.
pub const MOST_TEXT_BYTES: usize = 2048;
/// A script of a hook runs this long unless the config says another time.
pub const HOOK_TIMEOUT: Duration = Duration::from_secs(60);
/// A session whose transcript was written within this long is working, and is not woken.
const IDLE_AFTER_MS: u64 = 60_000;
/// A busy session is looked at again this often by the process that waits for the job.
const BUSY_WAIT: Duration = Duration::from_secs(5);
/// How often a job is looked at.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// The process that waits for a job gives up after this long; the sweep of the next start takes over.
const SUPERVISOR_LIFE: Duration = Duration::from_secs(7 * 24 * 3600);
/// A busy session is waited for this many times, a resume that cannot be started is tried this many times.
const MOST_TRIES: u32 = 3;
/// A claim that nobody finished is taken back after this long.
const STALE_CLAIM_MS: u64 = 600_000;
/// A job that was made and never started is lost after this long.
const NEVER_STARTED_MS: u64 = 60_000;
/// The lines of a log a hook is given.
const TAIL_LINES: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Finish,
    Fail,
    Cancel,
    Timeout,
    Lost,
}

impl Event {
    pub fn name(self) -> &'static str {
        match self {
            Event::Finish => "finish",
            Event::Fail => "fail",
            Event::Cancel => "cancel",
            Event::Timeout => "timeout",
            Event::Lost => "lost",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Restart the agent session that started the job: `claude --resume <session> -p "<the answer and the log command>"`.
    Resume,
    /// A desktop notification.
    Notify,
    /// A script, called with the event, the job number and the one-line answer, and with `AZCI_*` variables.
    Exec(PathBuf),
}

impl Action {
    pub fn parse(text: &str) -> Result<Action, String> {
        match text {
            "resume" => Ok(Action::Resume),
            "notify" => Ok(Action::Notify),
            _ => match text.strip_prefix("exec:") {
                Some(path) if !path.is_empty() && !path.contains(char::is_control) => {
                    let path = std::path::absolute(path).map_err(|e| format!("{path}: {e}"))?;
                    Ok(Action::Exec(path))
                }
                _ => Err(format!("{text:?} is not an action: resume, notify or exec:<script>")),
            },
        }
    }

    fn to_text(&self) -> String {
        match self {
            Action::Resume => "resume".to_string(),
            Action::Notify => "notify".to_string(),
            Action::Exec(path) => format!("exec:{}", path.display()),
        }
    }
}

/// What `--on-finish`, `--on-fail`, `--on-any` and `--then-resume` asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hooks {
    pub on_finish: Option<Action>,
    pub on_fail: Option<Action>,
    pub on_any: Option<Action>,
}

impl Hooks {
    pub fn is_empty(&self) -> bool {
        self.on_finish.is_none() && self.on_fail.is_none() && self.on_any.is_none()
    }

    /// A job that was cancelled, timed out or lost did not give the one who waits what it waited for: it is a failure to him, unless
    /// `--on-any` says another thing.
    pub fn action_for(&self, event: Event) -> Option<&Action> {
        match event {
            Event::Finish => self.on_finish.as_ref().or(self.on_any.as_ref()),
            Event::Fail => self.on_fail.as_ref().or(self.on_any.as_ref()),
            Event::Cancel | Event::Timeout | Event::Lost => self.on_any.as_ref().or(self.on_fail.as_ref()),
        }
    }

    pub fn wants_resume(&self) -> bool {
        [&self.on_finish, &self.on_fail, &self.on_any].into_iter().flatten().any(|a| *a == Action::Resume)
    }
}

/// The wish of the one who started a job, as it is kept in the job folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Intent {
    pub hooks: Hooks,
    /// The agent session a `resume` restarts.
    pub session: Option<String>,
    /// The folder the session was started in: `claude --resume` finds a session by it.
    pub cwd: PathBuf,
    /// The job is stopped after this many seconds, and the event is `timeout`.
    pub timeout_s: Option<u64>,
    /// How often a busy session was waited for, and how often a resume failed to start.
    pub skips: u32,
    pub attempts: u32,
}

impl Intent {
    pub fn to_text(&self) -> String {
        let mut text = String::from("azci-hooks 1\n");
        for (key, action) in [("on_finish", &self.hooks.on_finish), ("on_fail", &self.hooks.on_fail), ("on_any", &self.hooks.on_any)] {
            if let Some(action) = action {
                text.push_str(&format!("{key}={}\n", action.to_text()));
            }
        }
        if let Some(session) = &self.session {
            text.push_str(&format!("session={session}\n"));
        }
        text.push_str(&format!("cwd={}\n", self.cwd.display()));
        if let Some(limit) = self.timeout_s {
            text.push_str(&format!("timeout_s={limit}\n"));
        }
        text.push_str(&format!("skips={}\nattempts={}\n", self.skips, self.attempts));
        text
    }

    pub fn parse(text: &str) -> Option<Intent> {
        let mut lines = text.lines();
        if lines.next()? != "azci-hooks 1" {
            return None;
        }
        let mut out = Intent::default();
        for line in lines {
            let Some((key, value)) = line.split_once('=') else { continue };
            match key {
                "on_finish" => out.hooks.on_finish = Action::parse(value).ok(),
                "on_fail" => out.hooks.on_fail = Action::parse(value).ok(),
                "on_any" => out.hooks.on_any = Action::parse(value).ok(),
                "session" => out.session = Some(value.to_string()),
                "cwd" => out.cwd = PathBuf::from(value),
                "timeout_s" => out.timeout_s = value.parse().ok(),
                "skips" => out.skips = value.parse().unwrap_or(0),
                "attempts" => out.attempts = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        Some(out)
    }
}

/// The intent of a job that starts now: what the flags asked for, the session of the caller and the folder it works in. None when no
/// hook was asked for. `--then-resume` of a caller that is not a session with an id is an error, said before the job is started.
pub fn intent_for(hooks: &Hooks, session: Option<&str>, timeout: Option<Duration>, cwd: &Path) -> Result<Option<Intent>, String> {
    if hooks.is_empty() && timeout.is_none() {
        return Ok(None);
    }
    if hooks.wants_resume() && session.is_none() {
        return Err("resume restarts the agent session that started the job, and this caller has none: CLAUDE_CODE_SESSION_ID is not set. Use --on-finish exec:<script> or notify, or start azci from a session of Claude Code".to_string());
    }
    if cwd.to_string_lossy().contains(char::is_control) {
        return Err("the folder of this shell has a control character in its name: a hook is not kept for it".to_string());
    }
    let session = session.map(|s| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(128).collect::<String>()).filter(|s| !s.is_empty());
    if hooks.wants_resume() && session.is_none() {
        return Err("the session id has no characters that a command line takes (letters, digits, - and _)".to_string());
    }
    Ok(Some(Intent { hooks: hooks.clone(), session, cwd: cwd.to_path_buf(), timeout_s: timeout.map(|t| t.as_secs()), ..Intent::default() }))
}

// ---------------------------------------------------------------------------------------------------------------
// the files

fn hooks_dir(job: &Job) -> PathBuf {
    job.dir.join("hooks")
}

fn intent_path(job: &Job) -> PathBuf {
    hooks_dir(job).join("intent")
}

fn claim_path(job: &Job) -> PathBuf {
    hooks_dir(job).join("intent.claimed")
}

/// What a delivery did, one line each. A job with this file has had its hook.
pub fn delivered_path(job: &Job) -> PathBuf {
    hooks_dir(job).join("delivered")
}

/// The answer of the event, for the one who wants it when no session could be woken.
pub fn digest_path(job: &Job) -> PathBuf {
    hooks_dir(job).join("digest")
}

fn timed_out_path(job: &Job) -> PathBuf {
    hooks_dir(job).join("timed_out")
}

fn pending_dir(store: &Store) -> PathBuf {
    store.root.join("hooks").join("pending")
}

fn write_durable(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = fs::File::create(&tmp).map_err(failed)?;
    file.write_all(text.as_bytes()).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    drop(file);
    fs::rename(&tmp, path).map_err(failed)
}

fn count_pending(store: &Store) -> usize {
    fs::read_dir(pending_dir(store)).map_or(0, |d| d.flatten().count())
}

/// Keeps the wish of a job, flushed, under the name `intent`, and puts the job in the list of the sweep. Before the job starts.
pub fn write_intent(store: &Store, job: &Job, intent: &Intent) -> Result<(), String> {
    if count_pending(store) >= MOST_PENDING {
        return Err(format!("{MOST_PENDING} jobs wait for a hook already: `azci hooks pending` lists them, and `azci cancel <job>` ends one"));
    }
    fs::create_dir_all(hooks_dir(job)).map_err(|e| format!("{}: {e}", hooks_dir(job).display()))?;
    fs::create_dir_all(pending_dir(store)).map_err(|e| format!("{}: {e}", pending_dir(store).display()))?;
    write_durable(&intent_path(job), &intent.to_text())?;
    fs::write(pending_dir(store).join(job.number.to_string()), "").map_err(|e| format!("{}: {e}", pending_dir(store).display()))
}

fn read_intent(job: &Job) -> Option<Intent> {
    Intent::parse(&fs::read_to_string(intent_path(job)).ok()?)
}

fn note_to_log(job: &Job, line: &str) {
    if let Ok(mut file) = fs::OpenOptions::new().append(true).create(true).open(hooks_dir(job).join("log")) {
        let _ = writeln!(file, "{line}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what ended

/// The event a job is at, or none while it runs.
pub fn event_of(job: &Job, state: &State, now: u64) -> Option<Event> {
    match state.status {
        Status::Passed => Some(Event::Finish),
        Status::Failed => Some(Event::Fail),
        Status::Cancelled => Some(if timed_out_path(job).exists() { Event::Timeout } else { Event::Cancel }),
        Status::Lost => Some(Event::Lost),
        Status::Preparing | Status::Running => {
            // a job that was made and never started: the process that was to start it died, and nothing will end it
            let never_started = state.status == Status::Preparing && !job.dir.join("alive").exists();
            let waited = now.saturating_sub(job.queued_ms().unwrap_or(now));
            (never_started && waited > NEVER_STARTED_MS).then_some(Event::Lost)
        }
    }
}

fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// The answer of an event in one line, and the command that reads the whole log: what a woken session is told.
pub fn digest_text(store: &Store, job: &Job, state: &State, event: Event) -> String {
    let n = job.number;
    let head = match event {
        Event::Timeout => format!("azci job {n} was stopped when its time limit came"),
        Event::Lost => format!("azci job {n} was lost: nothing is left that runs it"),
        Event::Cancel => format!("azci job {n} was cancelled"),
        Event::Finish | Event::Fail => format!("azci job {n}: {}", state.describe()),
    };
    let (step, log) = match follow::digest(store, job, state) {
        Some(d) => {
            let step = match d.number {
                Some(k) => format!(". It stopped at step {k}, {}", one_line(&d.step)),
                None => format!(". It ran {}", one_line(&d.step)),
            };
            (step, d.log_command())
        }
        None => (String::new(), format!("azci log {n}")),
    };
    cut_text(&format!("{head}{step}. The whole log: {log}"))
}

/// The last lines of the log of the failed step, for a script.
fn tail_text(store: &Store, job: &Job, state: &State) -> String {
    match follow::digest(store, job, state) {
        Some(d) => d.tail.iter().take(TAIL_LINES).map(|l| one_line(l).chars().take(300).collect::<String>()).collect::<Vec<_>>().join("\n"),
        None => String::new(),
    }
}

/// A text of more than [`MOST_TEXT_BYTES`] is cut at a character.
fn cut_text(text: &str) -> String {
    if text.len() <= MOST_TEXT_BYTES {
        return text.to_string();
    }
    let mut end = MOST_TEXT_BYTES - 3;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

// ---------------------------------------------------------------------------------------------------------------
// what is done

/// What azci does in the world. A fake in the tests.
pub trait Effects: Sync {
    /// Starts `claude --resume <session> -p <text>` in `cwd`, detached; its output goes to `log`. Ok when it was started.
    fn resume(&self, session: &str, cwd: &Path, text: &str, log: &Path) -> Result<(), String>;
    fn notify(&self, text: &str) -> Result<(), String>;
    /// When the transcript of the session was last written (milliseconds since 1970), when it can be found.
    fn session_activity_ms(&self, session: &str) -> Option<u64>;
    /// Stops a job that has run for too long.
    fn cancel(&self, job: &Job);
}

/// The real effects. `claude` is the program that is started to resume a session (`AZCI_CLAUDE` names another one).
pub struct Real {
    pub claude: PathBuf,
}

impl Real {
    pub fn from_env() -> Real {
        let claude = std::env::var_os("AZCI_CLAUDE").filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from("claude"), PathBuf::from);
        Real { claude }
    }
}

/// Starts the command. A program that was written a moment ago can be "text file busy" while another thread forks: that is tried again.
fn spawn_again(command: &mut Command) -> std::io::Result<std::process::Child> {
    let mut tries = 0;
    loop {
        match command.spawn() {
            Err(e) if e.raw_os_error() == Some(26) && tries < 5 => {
                tries += 1;
                thread::sleep(Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

fn detach(command: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    // DETACHED_PROCESS and CREATE_NEW_PROCESS_GROUP
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0000_0208);
    let _ = command;
}

impl Effects for Real {
    fn resume(&self, session: &str, cwd: &Path, text: &str, log: &Path) -> Result<(), String> {
        // the form of claude 2.1.347, read from its --help (no session was started): `claude --resume <session-id> -p <prompt>`
        let out = fs::OpenOptions::new().append(true).create(true).open(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let mut command = Command::new(&self.claude);
        command.arg("--resume").arg(session).arg("-p").arg(text).current_dir(cwd).stdin(Stdio::null()).stdout(out).stderr(err);
        detach(&mut command);
        let mut child = spawn_again(&mut command).map_err(|e| format!("{}: {e}", self.claude.display()))?;
        // nobody waits for the answer of the session, but the child is not left as a zombie while this process lives
        thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn notify(&self, text: &str) -> Result<(), String> {
        let text: String = text.chars().filter(|c| !c.is_control() && *c != '"' && *c != '\\').take(300).collect();
        let status = if cfg!(target_os = "macos") {
            Command::new("osascript").arg("-e").arg(format!("display notification \"{text}\" with title \"AzCI\"")).stdin(Stdio::null()).status()
        } else {
            Command::new("notify-send").arg("AzCI").arg(&text).stdin(Stdio::null()).status()
        };
        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("the notification program ended with {s}")),
            Err(e) => Err(format!("no notification program: {e}")),
        }
    }

    fn session_activity_ms(&self, session: &str) -> Option<u64> {
        if session.is_empty() || !session.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let base = match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(std::env::var_os("HOME")?).join(".claude"),
        };
        let mut latest: Option<u64> = None;
        for project in fs::read_dir(base.join("projects")).ok()?.flatten() {
            let modified = fs::metadata(project.path().join(format!("{session}.jsonl"))).and_then(|m| m.modified()).ok();
            let ms = modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64);
            latest = latest.max(ms);
        }
        latest
    }

    fn cancel(&self, job: &Job) {
        let _ = runner::cancel(job);
    }
}

pub struct Cx<'a> {
    pub store: &'a Store,
    pub effects: &'a dyn Effects,
    /// How long a script of a hook may run.
    pub hook_timeout: Duration,
}

/// What `deliver` came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The job has not ended.
    NotDue,
    /// There is no intent: it was delivered, or never made, or another process has it.
    Gone,
    /// It ended, and the wish stays: the session is working, or the resume could not be started. Try again.
    Later,
    Done,
}

/// Acts on a job that has ended, once. Whoever renames the intent first is the one that acts.
pub fn deliver(cx: &Cx, job: &Job, now: u64) -> Delivery {
    let Some(mut intent) = read_intent(job) else { return Delivery::Gone };
    let state = job.state();
    let Some(event) = event_of(job, &state, now) else { return Delivery::NotDue };
    if fs::rename(intent_path(job), claim_path(job)).is_err() {
        return Delivery::Gone;
    }
    let digest = digest_text(cx.store, job, &state, event);
    let _ = fs::write(digest_path(job), format!("{}\n{digest}\n{}\n", event.name(), tail_text(cx.store, job, &state)));
    let mut notes: Vec<String> = Vec::new();
    let action = intent.hooks.action_for(event).cloned();
    if action == Some(Action::Resume) {
        let session = intent.session.clone().unwrap_or_default();
        let busy = cx.effects.session_activity_ms(&session).is_some_and(|at| now.saturating_sub(at) < IDLE_AFTER_MS);
        if busy && intent.skips + 1 < MOST_TRIES {
            intent.skips += 1;
            return keep_for_later(job, &intent, "the session is working: it is waited for");
        }
        if busy {
            notes.push(format!("resume: not done, the session was working {MOST_TRIES} times when the job had ended; the answer is in {}", digest_path(job).display()));
        } else {
            match cx.effects.resume(&session, &intent.cwd, &digest, &hooks_dir(job).join("resume.log")) {
                Ok(()) => notes.push(format!("resume: started claude for session {session}")),
                Err(why) if intent.attempts + 1 < MOST_TRIES => {
                    intent.attempts += 1;
                    return keep_for_later(job, &intent, &format!("the resume could not be started ({why}): it is tried again"));
                }
                Err(why) => notes.push(format!("resume: not done, it could not be started {MOST_TRIES} times ({why}); the answer is in {}", digest_path(job).display())),
            }
        }
    }
    match &action {
        Some(Action::Notify) => notes.push(match cx.effects.notify(&digest) {
            Ok(()) => "notify: sent".to_string(),
            Err(why) => format!("notify: not sent, {why}"),
        }),
        Some(Action::Exec(script)) => notes.push(run_script(cx, job, script, event, &digest, &tail_text(cx.store, job, &state))),
        _ => {}
    }
    let tail = tail_text(cx.store, job, &state);
    for script in default_scripts(cx.store, &intent, event, &mut notes) {
        notes.push(run_script(cx, job, &script, event, &digest, &tail));
    }
    for note in &notes {
        note_to_log(job, note);
    }
    let mut record = intent.to_text();
    record.push_str(&format!("event={}\n", event.name()));
    for note in &notes {
        record.push_str(&format!("result={}\n", one_line(note)));
    }
    let _ = fs::write(claim_path(job), record);
    let _ = fs::rename(claim_path(job), delivered_path(job));
    let _ = fs::remove_file(pending_dir(cx.store).join(job.number.to_string()));
    Delivery::Done
}

/// The wish stays, with the count that was raised, and a line in the log of the job.
fn keep_for_later(job: &Job, intent: &Intent, why: &str) -> Delivery {
    note_to_log(job, why);
    let _ = fs::write(claim_path(job), intent.to_text());
    if fs::rename(claim_path(job), intent_path(job)).is_err() {
        return Delivery::Gone;
    }
    Delivery::Later
}

/// The scripts of the folder of azci and of the repository that are there for this event. A script of the repository that was not
/// trusted is said, and not run.
fn default_scripts(store: &Store, intent: &Intent, event: Event, notes: &mut Vec<String>) -> Vec<PathBuf> {
    let name = format!("on-{}", event.name());
    let mut found = Vec::new();
    let own = store.root.join("hooks").join(&name);
    if own.is_file() {
        found.push(own);
    }
    let repo = intent.cwd.join(".azci").join("hooks").join(&name);
    if repo.is_file() {
        if is_trusted(store, &repo) {
            found.push(repo);
        } else {
            notes.push(format!("{}: a script of the repository, not run, it was not trusted: azci hooks trust {}", repo.display(), repo.display()));
        }
    }
    found
}

/// Runs a script with the event, the job number and the answer; at most `cx.hook_timeout`. One line says how it ended.
fn run_script(cx: &Cx, job: &Job, script: &Path, event: Event, digest: &str, tail: &str) -> String {
    if !script.is_file() {
        return format!("exec {}: there is no such script, nothing ran", script.display());
    }
    let out = match fs::OpenOptions::new().append(true).create(true).open(hooks_dir(job).join("script.out")) {
        Ok(f) => f,
        Err(e) => return format!("exec {}: {e}", script.display()),
    };
    let Ok(err) = out.try_clone() else { return format!("exec {}: the output file could not be shared", script.display()) };
    let mut command = Command::new(script);
    command
        .arg(event.name())
        .arg(job.number.to_string())
        .arg(digest)
        .env("AZCI_EVENT", event.name())
        .env("AZCI_JOB", job.number.to_string())
        .env("AZCI_DIGEST", digest)
        .env("AZCI_TAIL", tail)
        .env("AZCI_LOG_COMMAND", format!("azci log {}", job.number))
        .env("AZCI_HOME", &cx.store.root)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    detach(&mut command);
    let mut child = match spawn_again(&mut command) {
        Ok(child) => child,
        Err(e) => return format!("exec {}: {e}", script.display()),
    };
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return format!("exec {}: {status}", script.display()),
            Ok(None) if began.elapsed() >= cx.hook_timeout => {
                let _ = child.kill();
                // the processes the script started are in its group
                let _ = Command::new("kill").arg("-KILL").arg("--").arg(format!("-{}", child.id())).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
                let _ = child.wait();
                return format!("exec {}: stopped after {} s, it did not end", script.display(), cx.hook_timeout.as_secs());
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => return format!("exec {}: {e}", script.display()),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// trust

fn trust_file(store: &Store) -> PathBuf {
    store.root.join("hooks").join("trusted")
}

/// Is this script one that the owner of this machine has said may run? Its sha384 and its path are in the file.
pub fn is_trusted(store: &Store, script: &Path) -> bool {
    let Ok(digest) = replicate::sha384_of(script) else { return false };
    let Ok(path) = std::path::absolute(script) else { return false };
    let line = format!("{digest}\t{}", path.display());
    fs::read_to_string(trust_file(store)).is_ok_and(|text| text.lines().any(|l| l == line))
}

/// `azci hooks trust <script>`: the script as it is now may run for the jobs of this machine.
pub fn trust(store: &Store, script: &Path) -> Result<String, String> {
    let digest = replicate::sha384_of(script)?;
    let path = std::path::absolute(script).map_err(|e| format!("{}: {e}", script.display()))?;
    if path.to_string_lossy().contains(char::is_control) {
        return Err("a path with a control character is not trusted".to_string());
    }
    let line = format!("{digest}\t{}", path.display());
    if let Some(dir) = trust_file(store).parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let old = fs::read_to_string(trust_file(store)).unwrap_or_default();
    if old.lines().any(|l| l == line) {
        return Ok(format!("{} is trusted already", path.display()));
    }
    let new = format!("{old}{}{line}\n", if old.is_empty() || old.ends_with('\n') { "" } else { "\n" });
    write_durable(&trust_file(store), &new)?;
    Ok(format!("{} is trusted as it is now ({}): a change of the file takes the trust away", path.display(), &digest[..digest.len().min(23)]))
}

// ---------------------------------------------------------------------------------------------------------------
// the three paths

/// The fast path: when the process that started a job leaves the scope of this, the job is delivered if it has ended. See the top of this file
/// for what it does not cover.
pub struct Guard<'a> {
    cx: &'a Cx<'a>,
    job: Job,
}

impl<'a> Guard<'a> {
    pub fn new(cx: &'a Cx<'a>, job: Job) -> Guard<'a> {
        Guard { cx, job }
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        // a panic in a drop that runs because of a panic is an abort: this one does not let any out
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| deliver(self.cx, &self.job, now_ms())));
    }
}

/// The time and the pauses of the process that waits for a job: a fake in the tests.
pub trait Clock {
    fn now_ms(&self) -> u64;
    fn sleep(&self, time: Duration);
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        now_ms()
    }

    fn sleep(&self, time: Duration) {
        thread::sleep(time);
    }
}

/// The detached process of a job (`azci hook-run <job>`): looks at the job, stops it when its time limit has come, and delivers when it has
/// ended. It ends when the delivery is done, when there is nothing to deliver, or after [`SUPERVISOR_LIFE`].
pub fn supervise(cx: &Cx, job: &Job, clock: &dyn Clock) -> Delivery {
    let began = clock.now_ms();
    loop {
        let now = clock.now_ms();
        if let Some(limit) = read_intent(job).and_then(|i| i.timeout_s) {
            let state = job.state();
            let ran = now.saturating_sub(state.started_ms);
            if state.status == Status::Running && state.started_ms > 0 && ran > limit.saturating_mul(1000) && !timed_out_path(job).exists() {
                let _ = fs::write(timed_out_path(job), "");
                cx.effects.cancel(job);
            }
        }
        match deliver(cx, job, now) {
            Delivery::Later => clock.sleep(BUSY_WAIT),
            Delivery::NotDue => {
                if now.saturating_sub(began) > SUPERVISOR_LIFE.as_millis() as u64 {
                    return Delivery::NotDue;
                }
                clock.sleep(WATCH_EVERY);
            }
            done => return done,
        }
    }
}

/// Every start of azci: the jobs that wait for a hook and have ended are delivered. One line for each that was.
pub fn sweep(cx: &Cx, now: u64) -> Vec<String> {
    let mut said = Vec::new();
    let Ok(entries) = fs::read_dir(pending_dir(cx.store)) else { return said };
    for entry in entries.flatten() {
        let Some(number) = entry.file_name().to_str().and_then(|n| n.parse::<u64>().ok()) else { continue };
        let marker = entry.path();
        let Ok(job) = cx.store.job(number) else {
            let _ = fs::remove_file(marker);
            continue;
        };
        // a claim that nobody finished: its process died between the claim and the end
        let stale = fs::metadata(claim_path(&job)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_millis() as u64 > STALE_CLAIM_MS);
        if stale && !intent_path(&job).exists() {
            let _ = fs::rename(claim_path(&job), intent_path(&job));
            note_to_log(&job, "a claim of the hook was not finished: it is taken back");
        }
        match deliver(cx, &job, now) {
            Delivery::Done => said.push(format!("job {number} ended while no azci watched it: its hook was delivered now")),
            // delivered, or never there; while a claim is there another process is at it, and may yet die
            Delivery::Gone => {
                if !claim_path(&job).exists() {
                    let _ = fs::remove_file(marker);
                }
            }
            Delivery::Later | Delivery::NotDue => {}
        }
    }
    said
}

/// Starts `azci hook-run <job>` as a process of its own.
pub fn spawn_supervisor(store: &Store, job: &Job) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| format!("this program: {e}"))?;
    let mut command = Command::new(me);
    command.arg("hook-run").arg(job.number.to_string()).env("AZCI_HOME", &store.root).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    detach(&mut command);
    command.spawn().map(|_| ()).map_err(|e| format!("starting the process that waits for the job: {e}"))
}

// ---------------------------------------------------------------------------------------------------------------
// the commands

/// What an agent is told when it asked for a resume: the answer comes later, and until then it has nothing to do.
pub fn parked_note(number: u64) -> String {
    format!("job {number} started. This session will be resumed when it ends, with one short message. End your turn now with a summary of what you wait for, and do not poll.")
}

const HOOKS_USAGE: &str = "usage: azci hooks trust <script> | azci hooks pending";

/// `azci hooks trust <script>` and `azci hooks pending`.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    match args {
        [verb, file] if verb == "trust" => {
            crate::say(&trust(store, Path::new(file))?);
            Ok(0)
        }
        [verb] if verb == "pending" => {
            let mut numbers: Vec<u64> = fs::read_dir(pending_dir(store)).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
            numbers.sort_unstable();
            if numbers.is_empty() {
                crate::say("no job waits for a hook");
            }
            for n in numbers {
                let what = store.job(n).ok().and_then(|j| read_intent(&j)).map_or_else(
                    || "no intent (it is delivered or the job is gone)".to_string(),
                    |i| {
                        let mut parts = Vec::new();
                        for (name, action) in [("finish", &i.hooks.on_finish), ("fail", &i.hooks.on_fail), ("any", &i.hooks.on_any)] {
                            if let Some(a) = action {
                                parts.push(format!("on {name}: {}", a.to_text()));
                            }
                        }
                        parts.join(", ")
                    },
                );
                crate::say(&format!("job {n}: {what}"));
            }
            Ok(0)
        }
        _ => Err(HOOKS_USAGE.to_string()),
    }
}

/// `azci hook-run <job>`: what `spawn_supervisor` starts.
pub fn hook_run(store: &Store, args: &[String]) -> Result<u8, String> {
    let number: u64 = args.first().and_then(|n| n.parse().ok()).ok_or("usage: azci hook-run <job>")?;
    let job = store.job(number)?;
    let real = Real::from_env();
    let cx = Cx { store, effects: &real, hook_timeout: HOOK_TIMEOUT };
    supervise(&cx, &job, &SystemClock);
    Ok(0)
}

/// What every start of azci does first: the sweep, with a line on stderr for each delivery.
pub fn sweep_at_start(store: &Store) {
    if !pending_dir(store).is_dir() {
        return;
    }
    let real = Real::from_env();
    let cx = Cx { store, effects: &real, hook_timeout: HOOK_TIMEOUT };
    for line in sweep(&cx, now_ms()) {
        eprintln!("AzCI: {line}");
    }
}

#[cfg(test)]
#[path = "jobhook_test.rs"]
mod tests;
