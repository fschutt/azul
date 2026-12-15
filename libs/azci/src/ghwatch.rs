//! `azci watch-github RUN|URL`: watches ONE run of GitHub Actions for an agent, with as few calls as there can be. A watch is a job of the
//! store: it has a number, `azci wait <job>` and `azci_wait` answer when the run has ended, `azci cancel <job>` ends it, and the hooks of a job
//! (`--then-resume` and the others) work on it. The process that watches (`azci __watch-github <job>`, detached) looks at the run every
//! `check_every` and sleeps in between; a tool call of an agent never loops, it makes at most one look and returns.
//!
//! What keeps the calls few (the limits of GitHub are read from its documentation, not measured here):
//! - One look is one conditional `GET` of the run (`If-None-Match` with the ETag of the last answer). The documentation says that an answer
//!   `304 Not Modified` does not count against the primary rate limit of an authorized call (read, not measured on the shared token).
//! - A look at least every 60 s (`LEAST_LOOK_S`, the least of `check_every`), at most every hour; the default is `[agent] check_every`, 10 minutes.
//! - At most 30 looks an hour for one watch and `[agent] watch_looks_per_hour` (120) for all the watches of the store together. A look
//!   that would pass either is not made, and one line in the log of the job says until when.
//! - GitHub says in every answer how many calls of the hour are left to the login (`x-ratelimit-remaining`), also in a 304. Under 500 no
//!   watch looks until the hour of the login is renewed, and `azci status` says so.
//! - A 403 or a 429 is not tried again at once: the watch waits until the reset time of the answer (15 minutes when there is none), and
//!   ends as lost after three of them in a row. Five failed looks in a row end it, too. A watch lives 24 hours at most.
//! - The token is `gh`'s: azci runs `gh api` and never sees, reads, passes or stores it. Nothing of the answer of GitHub that somebody else
//!   wrote (the title of a run, the name of a workflow, a commit message) is put in a log, a file or an answer, and the answer itself is not
//!   kept: only the status and the conclusion of the run, from a fixed list of words, and an address that azci builds from the run number.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use serde_json::{json, Value};

use crate::{
    agent,
    agentcfg::{show_seconds, Config},
    forge::{self, Gh, RealGh},
    job::{now_ms, Job, Spec, State, Status, Store},
    jobhook::{self, Clock, Flags, SystemClock},
};

/// The time between two looks when neither a flag nor the table says another.
pub const DEFAULT_LOOK_S: u64 = 600;
/// A look at a run at least this long after the one before: the same floor as the polls of the forge client.
pub const LEAST_LOOK_S: u64 = forge::LEAST_POLL_S;
pub const MOST_LOOK_S: u64 = 3600;
/// The looks of one watch in an hour.
pub const WATCH_LOOKS_PER_HOUR: u32 = 30;
/// No look is made while GitHub says fewer calls than this are left to the login.
pub const LEAST_REMAINING: u64 = 500;
/// A watch ends after this long, whatever the run does.
pub const MOST_WATCH_S: u64 = 24 * 3600;
/// Watches that run at once in one store.
pub const MOST_WATCHES: usize = 16;
const MOST_RUN_DIGITS: usize = 20;
const MOST_OWNER_BYTES: usize = 39;
const MOST_NAME_BYTES: usize = 100;
/// What is typed for a run is at most this long: no run or address of a run is.
const MOST_INPUT_BYTES: usize = 300;
/// What `gh` says about a run is far shorter than this.
const MOST_BODY_BYTES: usize = 1 << 20;
const MOST_REFUSALS: u32 = 3;
const MOST_FAILURES: u32 = 5;
/// The watch looks at the file of its job and at its clock this often, and renews `alive`, which a job loses after 15 s, every
/// [`BEAT_EVERY_MS`].
const SLICE: Duration = Duration::from_secs(1);
const BEAT_EVERY_MS: u64 = 5_000;
const HOUR_MS: u64 = 3_600_000;
/// After a 403 or a 429 that does not say when, and when the answer said the calls are used up without saying when they are renewed.
const HOLD_UNKNOWN_MS: u64 = 15 * 60_000;
const BUSY_MS: u64 = 5_000;
const LOCK_TRIES: u32 = 50;
const LOCK_PAUSE: Duration = Duration::from_millis(20);
/// A lock of a ledger that nobody released is taken over after this long.
const STALE_LOCK: Duration = Duration::from_secs(10);

pub const FORMS: &str = "a run number (digits only, at most 20) with --repo OWNER/REPO, or exactly https://github.com/OWNER/REPO/actions/runs/NUMBER (optionally followed by /job/NUMBER)";

static STATUSES: [&str; 6] = ["queued", "in_progress", "completed", "waiting", "requested", "pending"];
static CONCLUSIONS: [&str; 9] = ["success", "failure", "cancelled", "skipped", "timed_out", "neutral", "action_required", "startup_failure", "stale"];

// ---------------------------------------------------------------------------------------------------------------
// what is watched

/// A run of GitHub Actions, as azci checked it: the parts are letters, digits and `. _ -`, and the number is a number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub owner: String,
    pub name: String,
    pub run: u64,
}

impl Target {
    pub fn repo(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// The path of the API that `gh api` is given. Only the checked parts are in it.
    pub fn endpoint(&self) -> String {
        format!("repos/{}/{}/actions/runs/{}", self.owner, self.name, self.run)
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}/{}/actions/runs/{}", self.owner, self.name, self.run)
    }
}

/// A name of an owner or of a repository: no empty one, no `.` and no `..`, nothing but letters, digits and `. _ -`.
fn word(text: &str, most: usize) -> bool {
    !text.is_empty() && text.len() <= most && text != "." && text != ".." && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Digits only, at most 20 of them, a number that is not 0.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || text.len() > MOST_RUN_DIGITS || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().filter(|n| *n > 0)
}

fn split_repo(text: &str) -> Option<(String, String)> {
    let (owner, name) = text.split_once('/')?;
    (word(owner, MOST_OWNER_BYTES) && word(name, MOST_NAME_BYTES)).then(|| (owner.to_string(), name.to_string()))
}

/// A text of somebody else in a line of ours: no control character, at most 60 characters.
fn shown(text: &str) -> String {
    let mut line: String = text.chars().take(60).map(|c| if c.is_control() { '?' } else { c }).collect();
    if text.chars().count() > 60 {
        line.push_str("...");
    }
    line
}

/// The run that `what` names: a number (the repository is `--repo`, else `default_repo`), or the address of a run in the form
/// `https://github.com/OWNER/REPO/actions/runs/NUMBER`, with `/job/NUMBER` after it if you like. Nothing else is accepted, and the message of
/// a refusal says what is.
pub fn parse_target(what: &str, repo: Option<&str>, default_repo: Option<&str>) -> Result<Target, String> {
    let refused = |why: String| format!("{why}. Accepted: {FORMS}");
    if what.len() > MOST_INPUT_BYTES {
        return Err(refused(format!("{} bytes are no run", what.len())));
    }
    let given = match repo {
        Some(text) => Some(split_repo(text).ok_or_else(|| refused(format!("--repo {} is not OWNER/REPO", shown(text))))?),
        None => None,
    };
    if let Some(rest) = what.strip_prefix("https://github.com/") {
        let parts: Vec<&str> = rest.split('/').collect();
        let (owner, name, id) = match parts.as_slice() {
            [owner, name, "actions", "runs", id] => (*owner, *name, *id),
            [owner, name, "actions", "runs", id, "job", job] if number(job).is_some() => (*owner, *name, *id),
            _ => return Err(refused(format!("{} is not the address of a run", shown(what)))),
        };
        let run = number(id).ok_or_else(|| refused(format!("{} has no run number", shown(what))))?;
        if !word(owner, MOST_OWNER_BYTES) || !word(name, MOST_NAME_BYTES) {
            return Err(refused(format!("{} has no OWNER/REPO that GitHub would know", shown(what))));
        }
        let target = Target { owner: owner.to_string(), name: name.to_string(), run };
        if let Some((o, n)) = &given {
            if !(o.eq_ignore_ascii_case(&target.owner) && n.eq_ignore_ascii_case(&target.name)) {
                return Err(refused(format!("--repo {o}/{n} is not the repository of the address ({})", target.repo())));
            }
        }
        return Ok(target);
    }
    let run = number(what).ok_or_else(|| refused(format!("{} is not a run number or the address of a run", shown(what))))?;
    let (owner, name) = given
        .or_else(|| default_repo.and_then(split_repo))
        .ok_or_else(|| refused("a run number needs --repo OWNER/REPO (or exactly one forge node, see `azci forge ls`)".to_string()))?;
    Ok(Target { owner, name, run })
}

fn known(text: &str, list: &'static [&'static str]) -> &'static str {
    list.iter().copied().find(|w| *w == text).unwrap_or("unknown")
}

/// How a run stands: two words from fixed lists. A word that is not in the list is `unknown`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunState {
    pub status: &'static str,
    pub conclusion: Option<&'static str>,
}

/// The state of run `run` from the body of the answer of `repos/OWNER/REPO/actions/runs/RUN`.
pub fn run_state(body: &str, run: u64) -> Result<RunState, String> {
    let value: Value = serde_json::from_str(body).map_err(|e| format!("the answer of GitHub is not json: {e}"))?;
    if value.get("id").and_then(Value::as_u64).is_some_and(|id| id != run) {
        return Err("the answer of GitHub is about another run than the one that was asked for".to_string());
    }
    let status = value.get("status").and_then(Value::as_str).ok_or("the answer of GitHub has no status of the run")?;
    let conclusion = value.get("conclusion").and_then(Value::as_str).map(|c| known(c, &CONCLUSIONS));
    Ok(RunState { status: known(status, &STATUSES), conclusion })
}

impl RunState {
    /// The two words, one on a line: the copy of the answer that is kept instead of the answer.
    fn to_text(&self) -> String {
        format!("{}\n{}\n", self.status, self.conclusion.unwrap_or(""))
    }

    fn from_text(text: &str) -> RunState {
        let mut lines = text.lines();
        let status = known(lines.next().unwrap_or(""), &STATUSES);
        let conclusion = lines.next().filter(|c| !c.is_empty()).map(|c| known(c, &CONCLUSIONS));
        RunState { status, conclusion }
    }

    pub fn ended(&self) -> bool {
        self.status == "completed"
    }

    /// How a run that ended counts for the job: only `success` passes; a cancelled run is cancelled; every other end is a failure.
    pub fn end(&self) -> Option<(Status, Option<i32>)> {
        if !self.ended() {
            return None;
        }
        Some(match self.conclusion {
            Some("success") => (Status::Passed, Some(0)),
            Some("cancelled") => (Status::Cancelled, None),
            _ => (Status::Failed, Some(1)),
        })
    }

    pub fn word(&self) -> String {
        match (self.ended(), self.conclusion) {
            (true, Some(conclusion)) => format!("completed, {conclusion}"),
            (true, None) => "completed, no conclusion".to_string(),
            (false, _) => self.status.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the looks of the last hour

/// The looks that were made in the last hour, in a folder: a file for each hour of the clock, a line (milliseconds) for each look. The
/// global one is shared by all the watches of the store, the one of a watch is in its job folder.
pub struct Ledger {
    dir: PathBuf,
}

/// Why a look is not made, and when there is room again.
#[derive(Debug, PartialEq, Eq)]
pub struct Full {
    pub until_ms: u64,
    pub used: u32,
    /// The ledger could not be read or written: the cap cannot be kept, so no look is made.
    pub failure: Option<String>,
}

struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// When the hour has room for one look more: now, or the time at which enough of the looks are an hour old.
fn room_in(recent: &[u64], now: u64, limit: u32) -> Result<(), Full> {
    let used = recent.len() as u32;
    if used < limit {
        return Ok(());
    }
    let mut sorted = recent.to_vec();
    sorted.sort_unstable();
    // `used - limit + 1` looks must be an hour old: the youngest of them is at this place
    let last = sorted.get((used - limit) as usize).copied().unwrap_or(now);
    Err(Full { until_ms: last + HOUR_MS, used, failure: None })
}

impl Ledger {
    pub fn global(store: &Store) -> Ledger {
        Ledger { dir: store.root.join("watch").join("looks") }
    }

    pub fn of(job: &Job) -> Ledger {
        Ledger { dir: job.dir.join("looks") }
    }

    fn file(&self, hour: u64) -> PathBuf {
        self.dir.join(hour.to_string())
    }

    fn recent(&self, now: u64) -> Vec<u64> {
        let hour = now / HOUR_MS;
        let mut hours = vec![hour];
        if hour > 0 {
            hours.insert(0, hour - 1);
        }
        let mut times = Vec::new();
        for h in hours {
            let text = fs::read_to_string(self.file(h)).unwrap_or_default();
            times.extend(text.lines().filter_map(|l| l.trim().parse::<u64>().ok()).filter(|t| t + HOUR_MS > now));
        }
        times
    }

    /// The looks of the last hour.
    pub fn count(&self, now: u64) -> u32 {
        self.recent(now).len() as u32
    }

    /// Whether one look more fits into the hour, without taking it.
    pub fn room(&self, now: u64, limit: u32) -> Result<(), Full> {
        room_in(&self.recent(now), now, limit)
    }

    fn lock(&self) -> Option<Lock> {
        fs::create_dir_all(&self.dir).ok()?;
        let path = self.dir.join("lock");
        for _ in 0..LOCK_TRIES {
            match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Some(Lock(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // a lock that nobody released: the process that made it died
                    let stale = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > STALE_LOCK);
                    if stale {
                        let _ = fs::remove_file(&path);
                    } else {
                        thread::sleep(LOCK_PAUSE);
                    }
                }
                Err(_) => return None,
            }
        }
        None
    }

    fn append(&self, now: u64) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let path = self.file(now / HOUR_MS);
        let mut file = fs::OpenOptions::new().append(true).create(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        writeln!(file, "{now}").map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Writes down that a look is made now.
    pub fn record(&self, now: u64) -> Result<(), String> {
        self.append(now)
    }

    /// Takes one look of the hour when there is room, counting and writing under a lock so that two watches cannot take the last place
    /// together: the number of looks of the hour with this one.
    pub fn take(&self, now: u64, limit: u32) -> Result<u32, Full> {
        let busy = |why: &str| Full { until_ms: now + BUSY_MS, used: 0, failure: Some(why.to_string()) };
        let Some(_lock) = self.lock() else { return Err(busy("the list of the looks is in use by another watch, or cannot be written")) };
        let recent = self.recent(now);
        room_in(&recent, now, limit)?;
        self.append(now).map_err(|why| Full { until_ms: now + BUSY_MS, used: 0, failure: Some(why) })?;
        // the files of hours that are over are not needed any more; nobody appends to them
        let hour = now / HOUR_MS;
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if let Some(h) = entry.file_name().to_str().and_then(|n| n.parse::<u64>().ok()) {
                if h + 1 < hour {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(recent.len() as u32 + 1)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the calls that GitHub says are left

/// What the last answer of GitHub said about the hour of the login: the calls left, and when it is renewed. Shared by all the watches
/// of the store, as the login is shared by all the programs of the machine.
pub struct Quota {
    file: PathBuf,
}

impl Quota {
    pub fn of(store: &Store) -> Quota {
        Quota { file: store.root.join("watch").join("quota") }
    }

    fn read(&self) -> Option<(u64, u64)> {
        let text = fs::read_to_string(&self.file).ok()?;
        let value = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')?.parse::<u64>().ok());
        Some((value("remaining")?, value("until")?))
    }

    fn write(&self, remaining: u64, until_ms: u64) {
        if let Some(dir) = self.file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let tmp = self.file.with_extension(std::process::id().to_string());
        if fs::write(&tmp, format!("remaining={remaining}\nuntil={until_ms}\n")).is_ok() {
            let _ = fs::rename(&tmp, &self.file);
        }
    }

    /// Err with the time at which looks may begin again, and the line that says why, while fewer than [`LEAST_REMAINING`] calls are left.
    pub fn check(&self, now: u64) -> Result<(), (u64, String)> {
        let Some((remaining, until)) = self.read() else { return Ok(()) };
        if remaining >= LEAST_REMAINING || until <= now {
            return Ok(());
        }
        Err((
            until,
            format!(
                "GitHub said {remaining} calls of the hour are left to the login and azci looks no more with fewer than {LEAST_REMAINING}: no look before {} (the hour of the login is renewed then)",
                agent::clock(until)
            ),
        ))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the copy of the last answer

/// The ETag of the last answer and the state of the run in it, so that a 304 can be answered from the copy. The answer itself is not kept:
/// it holds texts that somebody else wrote.
pub struct Cache {
    dir: PathBuf,
}

/// An ETag of GitHub is a few printable characters; one that is not is not sent back.
fn valid_etag(etag: &str) -> bool {
    !etag.is_empty() && etag.len() <= 200 && etag.chars().all(|c| c.is_ascii_graphic())
}

impl Cache {
    pub fn of(job: &Job) -> Cache {
        Cache { dir: job.dir.join("cache") }
    }

    fn load(&self) -> Option<(String, RunState)> {
        let run = RunState::from_text(&fs::read_to_string(self.dir.join("state")).ok()?);
        let etag = fs::read_to_string(self.dir.join("etag")).ok()?.trim().to_string();
        valid_etag(&etag).then_some((etag, run))
    }

    /// The state first, then the ETag: a stop between the two leaves an ETag that GitHub does not know any more, and the next answer is 200.
    pub fn save(&self, etag: &str, run: &RunState) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        fs::write(self.dir.join("state"), run.to_text()).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        fs::write(self.dir.join("etag"), format!("{etag}\n")).map_err(|e| format!("{}: {e}", self.dir.display()))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// one look

pub struct Cx<'a> {
    pub gh: &'a dyn Gh,
    pub store: &'a Store,
    pub config: &'a Config,
}

/// What one look came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// The run as it stands. `etag` is the ETag of an answer 200; a 304 has none.
    Run { run: RunState, etag: Option<String> },
    /// No call was made: a cap or the calls left to the login. Looks may begin again at `until_ms`.
    Held { why: String, until_ms: u64 },
    /// GitHub answered 403 or 429. No look before `until_ms`.
    Refused { why: String, until_ms: u64 },
    /// GitHub answered 404: the run is not there, or the login cannot see it.
    Gone(String),
    Failed(String),
}

/// One line from an error that may hold a text of somebody else.
fn one_line(text: &str) -> String {
    text.chars().take(300).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn full_why(full: &Full, who: &str, limit: u32, knob: &str) -> String {
    match &full.failure {
        Some(failure) => one_line(failure),
        None => format!("{who} made {} looks at GitHub in the last hour, the most is {limit}{knob}: the next look is at {}", full.used, agent::clock(full.until_ms)),
    }
}

/// One look at the run, at `now` (milliseconds). The caps are checked first and the call is made only when none of them holds; `own` is the
/// ledger of the watch (none for the first look, before the job exists) and `cache` its copy of the last answer.
pub fn look(cx: &Cx, target: &Target, own: Option<&Ledger>, cache: Option<&Cache>, now: u64) -> Seen {
    if let Some(own) = own {
        if let Err(full) = own.room(now, WATCH_LOOKS_PER_HOUR) {
            return Seen::Held { why: full_why(&full, "this watch", WATCH_LOOKS_PER_HOUR, ""), until_ms: full.until_ms };
        }
    }
    let quota = Quota::of(cx.store);
    if let Err((until_ms, why)) = quota.check(now) {
        return Seen::Held { why, until_ms };
    }
    let cap = cx.config.watch_looks_per_hour;
    if let Err(full) = Ledger::global(cx.store).take(now, cap) {
        return Seen::Held { why: full_why(&full, "all the watches together", cap, " (watch_looks_per_hour in [agent] of ci.toml)"), until_ms: full.until_ms };
    }
    if let Some(own) = own {
        if let Err(why) = own.record(now) {
            return Seen::Failed(why);
        }
    }
    let have = cache.and_then(Cache::load);
    let reply = match cx.gh.get(&target.endpoint(), have.as_ref().map(|(etag, _)| etag.as_str())) {
        Ok(reply) => reply,
        Err(why) => return Seen::Failed(one_line(&why)),
    };
    if let Some(remaining) = reply.remaining {
        quota.write(remaining, reply.reset.map_or(now + HOLD_UNKNOWN_MS, |s| s.saturating_mul(1000)));
    }
    match reply.status {
        304 => match have {
            Some((_, run)) => Seen::Run { run, etag: None },
            None => Seen::Failed("GitHub said the run is not changed, and azci has no copy of the last answer".to_string()),
        },
        200 => {
            if reply.body.len() > MOST_BODY_BYTES {
                return Seen::Failed(format!("the answer of GitHub is {} bytes, the most azci reads is {MOST_BODY_BYTES}", reply.body.len()));
            }
            match run_state(&reply.body, target.run) {
                Ok(run) => {
                    let etag = reply.etag.filter(|e| valid_etag(e));
                    if let (Some(etag), Some(cache)) = (&etag, cache) {
                        let _ = cache.save(etag, &run);
                    }
                    Seen::Run { run, etag }
                }
                Err(why) => Seen::Failed(why),
            }
        }
        status @ (403 | 429) => {
            let until_ms = reply.reset.map(|s| s.saturating_mul(1000)).filter(|t| *t > now).unwrap_or(now + HOLD_UNKNOWN_MS);
            Seen::Refused { why: format!("GitHub answered {status}: a limit applies to the login. azci does not ask again before {}", agent::clock(until_ms)), until_ms }
        }
        404 => Seen::Gone("GitHub answered 404: the run is not there, or the login of gh cannot see it".to_string()),
        status => Seen::Failed(format!("GitHub answered {status}")),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the files of a watch

/// What a watch keeps in its job folder, in the file `watch`, for `azci status`, for the answer of a wait and for the process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub repo: String,
    pub run: u64,
    pub status: String,
    pub conclusion: String,
    pub look_every_s: u64,
    pub looked_ms: u64,
    pub next_ms: u64,
    pub looks: u32,
    /// The line that says why the last look was not made or failed; empty when it was.
    pub note: String,
}

impl Info {
    fn to_text(&self) -> String {
        format!(
            "azci-watch 1\nrepo={}\nrun={}\nstatus={}\nconclusion={}\nlook_every_s={}\nlooked={}\nnext={}\nlooks={}\nnote={}\n",
            self.repo,
            self.run,
            self.status,
            self.conclusion,
            self.look_every_s,
            self.looked_ms,
            self.next_ms,
            self.looks,
            self.note.replace(['\n', '\r'], " ")
        )
    }

    fn parse(text: &str) -> Option<Info> {
        let mut lines = text.lines();
        if lines.next()? != "azci-watch 1" {
            return None;
        }
        let mut info = Info::default();
        for line in lines {
            let Some((key, value)) = line.split_once('=') else { continue };
            match key {
                "repo" => info.repo = value.to_string(),
                "run" => info.run = value.parse().unwrap_or(0),
                "status" => info.status = value.to_string(),
                "conclusion" => info.conclusion = value.to_string(),
                "look_every_s" => info.look_every_s = value.parse().unwrap_or(0),
                "looked" => info.looked_ms = value.parse().unwrap_or(0),
                "next" => info.next_ms = value.parse().unwrap_or(0),
                "looks" => info.looks = value.parse().unwrap_or(0),
                "note" => info.note = value.to_string(),
                _ => {}
            }
        }
        (info.run > 0 && split_repo(&info.repo).is_some()).then_some(info)
    }

    fn target(&self) -> Option<Target> {
        let (owner, name) = split_repo(&self.repo)?;
        Some(Target { owner, name, run: self.run })
    }

    fn word(&self) -> String {
        match (self.status.as_str(), self.conclusion.as_str()) {
            ("completed", "") => "completed, no conclusion".to_string(),
            ("completed", conclusion) => format!("completed, {conclusion}"),
            (status, _) => status.to_string(),
        }
    }
}

fn info_path(job: &Job) -> PathBuf {
    job.dir.join("watch")
}

pub fn read_info(job: &Job) -> Option<Info> {
    Info::parse(&fs::read_to_string(info_path(job)).ok()?)
}

fn write_info(job: &Job, info: &Info) -> Result<(), String> {
    let new = job.dir.join(format!("watch.{}", std::process::id()));
    fs::write(&new, info.to_text()).map_err(|e| format!("{}: {e}", new.display()))?;
    fs::rename(&new, info_path(job)).map_err(|e| format!("{}: {e}", info_path(job).display()))
}

/// Is this job a watch of a GitHub run?
pub fn is_watch(job: &Job) -> bool {
    info_path(job).is_file()
}

/// What a watch watched and how it stands, as a sentence for the answer of a hook: the run, its state and its address.
pub fn summary(job: &Job) -> Option<String> {
    let info = read_info(job)?;
    let target = info.target()?;
    Some(format!("GitHub run {} of {}: {} ({})", info.run, info.repo, info.word(), target.url()))
}

/// The line `azci_wait` and the guard against polling say for a watch that goes on: the same line for the same state.
pub fn running_line(job: &Job, now: u64) -> Option<String> {
    let info = read_info(job)?;
    let next = if info.next_ms > now { format!("the next look is at {}", agent::clock(info.next_ms)) } else { "a look is due".to_string() };
    let note = if info.note.is_empty() { String::new() } else { format!(" ({})", info.note) };
    Some(format!("job {}: watching GitHub run {} of {}, last seen {}{note}; {next}; looks so far: {}.", job.number, info.run, info.repo, info.word(), info.looks))
}

/// How many watches of this store go on.
pub fn running_watches(store: &Store) -> usize {
    store.jobs().iter().filter(|j| is_watch(j) && !j.state().status.is_final()).count()
}

/// The state file as it is, without the rule that a job whose `alive` is old is lost: a watch that was stopped for a while (a laptop that
/// slept) must not take that for its end.
fn file_state(job: &Job) -> Option<State> {
    State::parse(&fs::read_to_string(job.dir.join("state")).ok()?)
}

/// A line in the log of the job: the time and the words.
fn log(job: &Job, now: u64, line: &str) {
    if let Ok(mut file) = fs::OpenOptions::new().append(true).create(true).open(job.log_path()) {
        let _ = writeln!(file, "{}: {line}", agent::clock(now));
    }
}

fn finish(job: &Job, status: Status, exit: Option<i32>) -> Status {
    let mut state = file_state(job).unwrap_or_else(|| State::new(status));
    state.status = status;
    state.exit = exit;
    state.ended_ms = now_ms();
    if state.started_ms == 0 {
        state.started_ms = state.ended_ms;
    }
    let _ = job.write_state(&state);
    status
}

fn end(job: &Job, status: Status, exit: Option<i32>, why: &str, now: u64) -> Status {
    log(job, now, why);
    finish(job, status, exit)
}

// ---------------------------------------------------------------------------------------------------------------
// the process that watches

/// Renews `alive`: a job whose `alive` is 15 s old is lost.
pub fn real_beat(job: &Job) {
    job.beat();
}

/// The loop of the detached process: until the run has ended, the job is cancelled or the watch gives up. It looks when a look is due, sleeps
/// one second at a time and renews `alive` every five. Its clock and its beat are parameters so that a test can run a day in a moment.
pub fn watch(cx: &Cx, job: &Job, clock: &dyn Clock, beat: &dyn Fn(&Job)) -> Status {
    let began = clock.now_ms();
    let Some(mut info) = read_info(job) else {
        return end(job, Status::Failed, Some(1), "the file `watch` of this job is not there or is damaged", began);
    };
    let Some(target) = info.target() else {
        return end(job, Status::Failed, Some(1), "the file `watch` of this job names no run", began);
    };
    let (own, cache) = (Ledger::of(job), Cache::of(job));
    let mut last_beat: Option<u64> = None;
    let (mut refusals, mut failures) = (0u32, 0u32);
    let mut said = String::new();
    loop {
        let now = clock.now_ms();
        if let Some(state) = file_state(job).filter(|s| s.status.is_final()) {
            return state.status;
        }
        if job.cancel_requested() {
            return end(job, Status::Cancelled, None, "cancelled: the watch stops, the run goes on", now);
        }
        if now.saturating_sub(began) > MOST_WATCH_S * 1000 {
            return end(job, Status::Lost, None, &format!("{} hours without the end of the run: azci stops watching it (it may still go on). {}", MOST_WATCH_S / 3600, target.url()), now);
        }
        if last_beat.map_or(true, |at| now.saturating_sub(at) >= BEAT_EVERY_MS) {
            beat(job);
            last_beat = Some(now);
        }
        if now >= info.next_ms {
            match look(cx, &target, Some(&own), Some(&cache), now) {
                Seen::Run { run, .. } => {
                    (refusals, failures) = (0, 0);
                    said.clear();
                    info.looks += 1;
                    info.looked_ms = now;
                    let changed = info.status != run.status || info.conclusion != run.conclusion.unwrap_or("");
                    info.status = run.status.to_string();
                    info.conclusion = run.conclusion.unwrap_or("").to_string();
                    info.note.clear();
                    if let Some((status, exit)) = run.end() {
                        let _ = write_info(job, &info);
                        return end(job, status, exit, &format!("the run ended: {}. {}", run.word(), target.url()), now);
                    }
                    if changed {
                        log(job, now, &format!("the run is {}", run.word()));
                    }
                    info.next_ms = now + info.look_every_s * 1000;
                }
                Seen::Held { why, until_ms } => {
                    if said != why {
                        log(job, now, &why);
                        said = why.clone();
                    }
                    info.note = why;
                    info.next_ms = until_ms.max(now + 1000);
                }
                Seen::Refused { why, until_ms } => {
                    refusals += 1;
                    log(job, now, &why);
                    if refusals >= MOST_REFUSALS {
                        let _ = write_info(job, &info);
                        return end(job, Status::Lost, None, &format!("GitHub refused {refusals} looks in a row: azci stops watching the run. {}", target.url()), now);
                    }
                    info.note = why;
                    info.next_ms = until_ms;
                }
                Seen::Gone(why) => {
                    let _ = write_info(job, &info);
                    return end(job, Status::Lost, None, &format!("{why}. {}", target.url()), now);
                }
                Seen::Failed(why) => {
                    failures += 1;
                    if said != why {
                        log(job, now, &format!("a look failed: {why}"));
                        said = why.clone();
                    }
                    if failures >= MOST_FAILURES {
                        let _ = write_info(job, &info);
                        return end(job, Status::Lost, None, &format!("{failures} looks in a row failed: azci stops watching the run. {}", target.url()), now);
                    }
                    info.note = why;
                    info.next_ms = now + info.look_every_s * 1000;
                }
            }
            let _ = write_info(job, &info);
        }
        clock.sleep(SLICE);
    }
}

/// `azci __watch-github <job>`: what [`Real::watcher`] starts.
pub fn process(store: &Store, args: &[String]) -> Result<u8, String> {
    let number: u64 = args.first().and_then(|n| n.parse().ok()).ok_or("usage: azci __watch-github <job>")?;
    let job = store.job(number)?;
    let (config, _notes) = Config::load(&store.root);
    let cx = Cx { gh: &RealGh, store, config: &config };
    watch(&cx, &job, &SystemClock, &real_beat);
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// starting a watch

/// What starting a watch does in the world: a fake in the tests.
pub trait Spawn {
    /// The detached process that looks at the run.
    fn watcher(&self, store: &Store, job: &Job) -> Result<(), String>;
    /// The detached process that delivers the hooks of the job (`hook-run`).
    fn supervisor(&self, store: &Store, job: &Job) -> Result<(), String>;
}

pub struct Real;

impl Spawn for Real {
    fn watcher(&self, store: &Store, job: &Job) -> Result<(), String> {
        let me = std::env::current_exe().map_err(|e| format!("this program: {e}"))?;
        let mut command = Command::new(me);
        command.arg("__watch-github").arg(job.number.to_string()).env("AZCI_HOME", &store.root).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        jobhook::detach(&mut command);
        command.spawn().map(|_| ()).map_err(|e| format!("starting the process that watches the run: {e}"))
    }

    fn supervisor(&self, store: &Store, job: &Job) -> Result<(), String> {
        jobhook::spawn_supervisor(store, job)
    }
}

/// A watch that was started.
#[derive(Debug)]
pub struct Begun {
    pub job: Job,
    pub info: Info,
    pub target: Target,
    /// The looks of this watch and of all the watches in the last hour, with the first one.
    pub own_looks: u32,
    pub all_looks: u32,
    pub cap: u32,
    pub notes: Vec<String>,
}

impl Begun {
    pub fn ended(&self) -> bool {
        self.info.status == "completed"
    }

    /// The answer in a few lines, for a person and for an agent.
    pub fn text(&self, now: u64) -> String {
        let n = self.job.number;
        if self.ended() {
            return format!("job {n} watched run {} of {}: it had ended already, {}. job {n} is {}.", self.target.run, self.target.repo(), self.info.word(), file_state(&self.job).map_or("over", |s| s.status.name()));
        }
        format!(
            "job {n} watches run {} of {}: {}.\nA look every {}, the next at {} ({} of at most {WATCH_LOOKS_PER_HOUR} an hour for this watch, {} of {} for all watches).",
            self.target.run,
            self.target.repo(),
            self.info.word(),
            show_seconds(self.info.look_every_s),
            agent::clock(self.info.next_ms.max(now)),
            self.own_looks,
            self.all_looks,
            self.cap
        )
    }

    pub fn json(&self, now: u64) -> Value {
        json!({
            "id": self.job.number,
            "repo": self.target.repo(),
            "run": self.target.run,
            "url": self.target.url(),
            "state": self.info.word(),
            "ended": self.ended(),
            "look_every_s": self.info.look_every_s,
            "next_look_s": self.info.next_ms.saturating_sub(now) / 1000,
            "looks_of_this_watch": self.own_looks,
            "looks_of_all_watches": self.all_looks,
            "looks_cap_of_all_watches": self.cap,
            "text": self.text(now),
        })
    }
}

/// A job that could not be started is a failed job, with the reason in its log.
fn failed(job: &Job, why: &str) {
    log(job, now_ms(), why);
    finish(job, Status::Failed, None);
}

/// Starts a watch of `target`: one look first, so that a run that is not there (or a login that cannot see it) is an error at once and no job
/// is made; then the job, its files, its hook (when `intent` is given) and the detached process. The run that has ended already is a job that
/// is over, with no process. `look_every_s` is within the floor and the ceiling already.
pub fn begin(cx: &Cx, spawn: &dyn Spawn, target: &Target, look_every_s: u64, intent: Option<&jobhook::Intent>, now: u64) -> Result<Begun, String> {
    let running = running_watches(cx.store);
    if running >= MOST_WATCHES {
        return Err(format!("{running} watches go on, the most is {MOST_WATCHES}: `azci status` lists them and `azci cancel <job>` ends one"));
    }
    let (run, etag) = match look(cx, target, None, None, now) {
        Seen::Run { run, etag } => (run, etag),
        Seen::Held { why, .. } | Seen::Refused { why, .. } | Seen::Gone(why) | Seen::Failed(why) => return Err(why),
    };
    let spec = Spec { command: format!("github-watch {} {}", target.repo(), target.run), ..Spec::default() };
    let job = cx.store.create(&spec).map_err(|e| format!("new job: {e}"))?;
    let info = Info {
        repo: target.repo(),
        run: target.run,
        status: run.status.to_string(),
        conclusion: run.conclusion.unwrap_or("").to_string(),
        look_every_s,
        looked_ms: now,
        next_ms: now + look_every_s * 1000,
        looks: 1,
        note: String::new(),
    };
    let prepared = (|| -> Result<(), String> {
        Ledger::of(&job).record(now)?;
        if let Some(etag) = &etag {
            Cache::of(&job).save(etag, &run)?;
        }
        write_info(&job, &info)?;
        if let Some(intent) = intent {
            jobhook::write_intent(cx.store, &job, intent)?;
        }
        Ok(())
    })();
    if let Err(why) = prepared {
        failed(&job, &why);
        return Err(why);
    }
    let mut notes = Vec::new();
    match run.end() {
        Some((status, exit)) => {
            let mut state = State::new(status);
            state.exit = exit;
            state.started_ms = now_ms();
            job.write_state(&state).map_err(|e| e.to_string())?;
            end(&job, status, exit, &format!("the run had ended already: {}. {}", run.word(), target.url()), now);
        }
        None => {
            let mut state = State::new(Status::Running);
            state.started_ms = now_ms();
            // `alive` before the process, as for every job: a job that is made and has no `alive` is waiting to start
            job.beat();
            job.write_state(&state).map_err(|e| e.to_string())?;
            log(&job, now, &format!("watching run {} of {}: {}. {}", target.run, target.repo(), run.word(), target.url()));
            log(&job, now, &format!("a look every {}; the next at {}", show_seconds(look_every_s), agent::clock(info.next_ms)));
            if let Err(why) = spawn.watcher(cx.store, &job) {
                failed(&job, &why);
                return Err(why);
            }
        }
    }
    if intent.is_some() {
        if let Err(why) = spawn.supervisor(cx.store, &job) {
            notes.push(format!("{why}; the hook of job {} is delivered by the next start of azci", job.number));
        }
    }
    Ok(Begun {
        own_looks: Ledger::of(&job).count(now),
        all_looks: Ledger::global(cx.store).count(now),
        cap: cx.config.watch_looks_per_hour,
        job,
        info,
        target: target.clone(),
        notes,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// what `azci status` says

/// The one line about the watches of the store, when there is something to say: how many go on, how many looks the last hour had of the
/// cap for all of them, and that no look is made while the calls left to the login are few.
pub fn status_line(store: &Store, config: &Config, now: u64) -> Option<String> {
    let running = running_watches(store);
    let used = Ledger::global(store).count(now);
    if running == 0 && used == 0 {
        return None;
    }
    let mut line = format!("GitHub watches: {running} going on, {used} of {} looks in the last hour, all together (watch_looks_per_hour)", config.watch_looks_per_hour);
    if let Err((_, why)) = Quota::of(store).check(now) {
        line.push_str(&format!(". {why}"));
    }
    Some(line)
}

// ---------------------------------------------------------------------------------------------------------------
// the command

pub const USAGE: &str = "usage: azci watch-github RUN|URL [--repo OWNER/REPO] [--json] [--on-finish A] [--on-fail A] [--on-any A] [--on-check A] [--then-resume] \
                         [--check-every T] [--wake-after T] [--keepalive-every T] [--force-keepalive] [--max-resumes N] [--resume-run NAME] [--job-timeout T]";

#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub what: String,
    pub repo: Option<String>,
    pub json: bool,
    pub flags: Flags,
}

/// `RUN|URL [--repo OWNER/REPO] [--json] [the flags of the hooks and the timers]`; after `--` comes the run, whatever it looks like.
pub fn parse(args: &[String]) -> Result<Request, String> {
    let mut flags = Flags::default();
    let (mut what, mut repo, mut json) = (None::<String>, None::<String>, false);
    let mut args = args.iter();
    let mut positional_only = false;
    while let Some(arg) = args.next() {
        if positional_only {
            if what.replace(arg.clone()).is_some() {
                return Err(USAGE.to_string());
            }
            continue;
        }
        match arg.as_str() {
            "--" => positional_only = true,
            "--json" => json = true,
            "--repo" => repo = Some(args.next().ok_or(USAGE)?.clone()),
            flag if flags.take(flag, &mut args, USAGE)? => {}
            word if !word.starts_with('-') => {
                if what.replace(word.to_string()).is_some() {
                    return Err(USAGE.to_string());
                }
            }
            _ => return Err(USAGE.to_string()),
        }
    }
    Ok(Request { what: what.ok_or(USAGE)?, repo, json, flags })
}

/// The repository of the one forge node of the store, when there is exactly one.
fn default_repo(store: &Store) -> Option<String> {
    match forge::names(store).as_slice() {
        [name] => forge::ForgeNode::load(store, name).ok().map(|node| node.repo),
        _ => None,
    }
}

/// The time between two looks: `--check-every`, else `[agent] check_every`, else ten minutes; within a minute and an hour. The notes are
/// for stderr.
pub fn look_interval(flags: &Flags, config: &Config) -> Result<(u64, Vec<String>), String> {
    let mut notes = Vec::new();
    let wanted = match (flags.timers.check_every, config.check_every) {
        (Some(every), _) if every.is_zero() => return Err("--check-every 0 means never, and a watch that never looks is no watch: give a time from 1m to 1h".to_string()),
        (Some(every), _) => every.as_secs(),
        (None, Some(every)) => every.as_secs(),
        (None, None) => {
            notes.push(format!("[agent] check_every is off: a watch looks every {}", show_seconds(DEFAULT_LOOK_S)));
            DEFAULT_LOOK_S
        }
    };
    let used = wanted.clamp(LEAST_LOOK_S, MOST_LOOK_S);
    if used != wanted {
        notes.push(format!("a watch looks no oftener than every minute and no seldomer than every hour: {} is taken as {}", show_seconds(wanted), show_seconds(used)));
    }
    Ok((used, notes))
}

/// `azci watch-github`: the number of the job, or one JSON object with `--json`.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let request = parse(args)?;
    let (config, config_notes) = Config::load(&store.root);
    for note in &config_notes {
        eprintln!("AzCI: {note}");
    }
    let default = default_repo(store);
    let target = parse_target(&request.what, request.repo.as_deref(), default.as_deref())?;
    let (look_every_s, interval_notes) = look_interval(&request.flags, &config)?;
    let caller = agent::caller();
    let here = std::env::current_dir().map_err(|e| format!("this folder: {e}"))?;
    let config = jobhook::config_with_run(&config, std::env::var("MINI_CC_RUN").ok().as_deref(), request.flags.resume_run.as_deref())?;
    let planned = jobhook::intent_for(&request.flags.hooks, caller.session(), request.flags.job_timeout, &here, &request.flags.timers, &config)?;
    for note in interval_notes.iter().chain(planned.iter().flat_map(|p| &p.notes)) {
        eprintln!("AzCI: {note}");
    }
    let cx = Cx { gh: &RealGh, store, config: &config };
    let now = now_ms();
    let begun = begin(&cx, &Real, &target, look_every_s, planned.as_ref().map(|p| &p.intent), now)?;
    for note in &begun.notes {
        eprintln!("AzCI: {note}");
    }
    if request.json {
        crate::say(&begun.json(now).to_string());
    } else {
        crate::say(&begun.job.number.to_string());
        eprintln!("AzCI: {}", begun.text(now));
        if planned.as_ref().is_some_and(|p| p.intent.parks()) {
            eprintln!("AzCI: {}", jobhook::parked_note(begun.job.number));
        }
    }
    Ok(0)
}

#[cfg(test)]
#[path = "ghwatch_test.rs"]
mod tests;
