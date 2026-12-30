//! A forge as a node. A repository on GitHub is a machine that runs ONE whole command on a runner of its own and hands back the
//! log and the files: it provides the machine and decides nothing. `azci forge` does what `scripts/remote.sh` does (dispatch, wait,
//! log, download), and `azci job <file> <job> --forge NODE` (offload.rs) sends one whole job through it.
//!
//! The credential is the login of the machine (`gh auth login`). AzCI never reads, writes, prints or passes it: every call is
//! made by the `gh` program, which holds it. The quota of a login (5000 calls an hour) is shared with every program that uses the
//! login, so AzCI counts its own calls for each node (`calls_per_hour`, 1000 until the node says otherwise) and refuses to make
//! more. A call that GitHub answers with 304 (nothing changed, asked with the ETag of the last answer) costs nothing and is not
//! counted. A node never has more runs in flight than `parallel`. Nothing is polled faster than every 60 seconds.
//!
//! A node is a folder `<root>/forges/<name>/`: `node` (the settings), `calls` (when AzCI called GitHub in the last hour), `running`
//! (the runs it started and has not seen end), `cache/` (the ETags and answers of the conditional reads).

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use azlin_known::text_of;
use azlin_run_program::{Cap, End, Env, Output, Program, Ran, Run, Time};
use serde_json::Value;

use crate::{job::Store, ledger::{shown, Full, Ledger}};

/// The workflow of the repository that runs one command (`.github/workflows/remote.yml`).
const WORKFLOW: &str = "remote.yml";
/// The branch that holds it: GitHub dispatches a workflow only from a branch that has the file.
const BRANCH: &str = "master";
pub const DEFAULT_CALLS: u32 = 1000;
/// GitHub gives a login 5000 calls an hour; more than this would leave the other programs of the login nothing.
pub const MOST_CALLS: u32 = 4500;
pub const DEFAULT_PARALLEL: u32 = 4;
pub const MOST_PARALLEL: u32 = 16;
/// The shortest time between two looks at a run.
pub const LEAST_POLL_S: u64 = 60;
const PAUSE_TO_FIND_S: u64 = 5;
const TRIES_TO_FIND: u32 = 30;
const MOST_FAILED_POLLS: u32 = 90;
/// A run of the thin workflow times out after 120 minutes; a wait ends with an error after four hours.
const MOST_WAIT_S: u64 = 4 * 3600;
const HOUR_S: u64 = 3600;
/// GitHub takes 65535 characters in an input of a dispatch.
const MOST_COMMAND_BYTES: usize = 60_000;

// ---------------------------------------------------------------------------------------------------------------
// the node

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeNode {
    pub name: String,
    /// `owner/name`
    pub repo: String,
    pub workflow: String,
    pub branch: String,
    pub calls_per_hour: u32,
    pub parallel: u32,
}

/// `github:owner/name`, the repository part of it.
pub fn parse_repo(target: &str) -> Result<String, String> {
    let bad = || format!("{target:?} is not github:owner/name");
    let repo = target.strip_prefix("github:").ok_or_else(bad)?;
    let word = |w: &str| !w.is_empty() && !w.starts_with(['.', '-']) && w.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    match repo.split_once('/') {
        Some((owner, name)) if word(owner) && word(name) => Ok(repo.to_string()),
        _ => Err(bad()),
    }
}

pub fn folder(store: &Store) -> PathBuf {
    store.root.join("forges")
}

fn dir_of(store: &Store, name: &str) -> PathBuf {
    folder(store).join(name)
}

impl ForgeNode {
    pub fn to_text(&self) -> String {
        format!(
            "kind=github\nrepo={}\nworkflow={}\nbranch={}\ncalls_per_hour={}\nparallel={}\n",
            self.repo, self.workflow, self.branch, self.calls_per_hour, self.parallel
        )
    }

    pub fn parse(name: &str, text: &str) -> Option<ForgeNode> {
        let value = |key: &str| crate::fsio::field(text, key);
        if value("kind")? != "github" {
            return None;
        }
        Some(ForgeNode {
            name: name.to_string(),
            repo: parse_repo(&format!("github:{}", value("repo")?)).ok()?,
            workflow: value("workflow")?.to_string(),
            branch: value("branch")?.to_string(),
            calls_per_hour: value("calls_per_hour")?.parse().ok()?,
            parallel: value("parallel")?.parse().ok()?,
        })
    }

    pub fn load(store: &Store, name: &str) -> Result<ForgeNode, String> {
        let unknown = || format!("there is no forge node {name:?}, see `azci forge ls`");
        if !crate::node::valid_name(name) {
            return Err(unknown());
        }
        let text = fs::read_to_string(dir_of(store, name).join("node")).map_err(|_| unknown())?;
        ForgeNode::parse(name, &text).ok_or_else(|| format!("the file of forge node {name:?} is damaged"))
    }
}

/// The names of the forge nodes, sorted.
pub fn names(store: &Store) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder(store))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("node").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

// ---------------------------------------------------------------------------------------------------------------
// the budget and the runs in flight

/// When AzCI called GitHub for this node in the last hour: the ledger of the node, a line for each call.
pub struct Budget {
    ledger: Ledger,
    limit: u32,
}

impl Budget {
    pub fn of(store: &Store, node: &ForgeNode) -> Budget {
        Budget { ledger: Ledger::at(&dir_of(store, &node.name).join("ledger")), limit: node.calls_per_hour }
    }

    pub fn used(&self, now: u64) -> Result<u32, String> {
        self.ledger.count(now * 1000)
    }

    /// Whether one more call fits in the hour. The answer is for a look: `spend_if_room` is the check that counts.
    pub fn room(&self, now: u64) -> Result<(), String> {
        self.ledger.room(now * 1000, self.limit).map_err(|full| self.full(&full, now))
    }

    fn full(&self, full: &Full, now: u64) -> String {
        if let Some(why) = &full.failure {
            return why.clone();
        }
        format!(
            "AzCI made {} calls to GitHub for this node in the last hour and the limit is {} (calls_per_hour; the login has 5000 an hour, shared with every program that uses it). The oldest call leaves the hour in {} s.",
            full.used,
            self.limit,
            (full.until_ms / 1000).saturating_sub(now)
        )
    }

    /// Takes `calls` calls from the hour when one more call fits: the check and the write happen under one lock, so that two processes that
    /// look at the same moment leave the last call to one of them. It runs ahead of the call that it counts.
    pub fn spend_if_room(&self, now: u64, calls: u32) -> Result<(), String> {
        self.ledger.take_calls(now * 1000, self.limit, calls).map(|_| ()).map_err(|full| self.full(&full, now))
    }

    /// Gives back `calls` calls that `spend_if_room` took at the second given: an answer that is read from the cache is free.
    pub fn refund(&self, now: u64, calls: u32) -> Result<(), String> {
        self.ledger.give_back(now * 1000, calls)
    }
}

/// Writes a counter file whole and makes its data durable, so that a power loss leaves the old counter or the new one in full.
fn write_counter(file: &Path, text: &str) -> Result<(), String> {
    crate::fsio::write_whole(file, text)?;
    fs::File::open(file).and_then(|opened| opened.sync_all()).map_err(|e| crate::fsio::io_error(file, &e))
}

/// The size limit for the file with the list of running jobs.
const MOST_RUNNING_BYTES: u64 = 4 * 1024 * 1024;

/// The runs this node started and has not seen end: `<run id> <second it began>`.
pub struct Running {
    file: PathBuf,
    most: u32,
}

impl Running {
    pub fn of(store: &Store, node: &ForgeNode) -> Running {
        Running { file: dir_of(store, &node.name).join("running"), most: node.parallel }
    }

    /// Fails when the list cannot be read, so that the limit on parallel runs stays in force.
    fn entries(&self, now: u64) -> Result<Vec<(u64, u64)>, String> {
        let text = text_of(&self.file, MOST_RUNNING_BYTES).or_empty(String::new()).map_err(|why| format!("{}: {why}", self.file.display()))?;
        Ok(text
            .lines()
            .filter_map(|l| {
                let (id, began) = l.split_once(' ')?;
                Some((id.parse::<u64>().ok()?, began.parse::<u64>().ok()?))
            })
            // a run that nobody has asked about for this long is over, or its wait is gone
            .filter(|(_, began)| began + MOST_WAIT_S > now)
            .collect())
    }

    pub fn count(&self, now: u64) -> Result<u32, String> {
        Ok(self.entries(now)?.len() as u32)
    }

    pub fn room(&self, now: u64) -> Result<(), String> {
        let count = self.count(now)?;
        if count < self.most {
            return Ok(());
        }
        Err(self.full(count))
    }

    fn full(&self, count: u32) -> String {
        format!("{count} runs of this node are in flight and `parallel` is {}: wait for one (azci forge wait) first", self.most)
    }

    fn write(&self, entries: &[(u64, u64)]) -> Result<(), String> {
        let text: String = entries.iter().map(|(id, began)| format!("{id} {began}\n")).collect();
        write_counter(&self.file, &text)
    }

    /// Takes a place for a run that is about to start: the count and the write happen under one lock, so that two processes that look at the
    /// same moment leave the last place to one of them. `held` stands for the run until `settle` puts its id there.
    pub fn hold(&self, held: u64, now: u64) -> Result<(), String> {
        crate::fsio::locked(&self.file, || {
            let mut entries = self.entries(now)?;
            entries.retain(|(id, _)| *id != held);
            if entries.len() as u32 >= self.most {
                return Err(self.full(entries.len() as u32));
            }
            entries.push((held, now));
            self.write(&entries)
        })
    }

    /// Puts the id of a run in the list, in the place that `hold` took for it.
    pub fn settle(&self, held: Option<u64>, id: u64, now: u64) -> Result<(), String> {
        crate::fsio::locked(&self.file, || {
            let mut entries = self.entries(now)?;
            entries.retain(|(there, _)| *there != id && Some(*there) != held);
            entries.push((id, now));
            self.write(&entries)
        })
    }

    pub fn add(&self, id: u64, now: u64) -> Result<(), String> {
        self.settle(None, id, now)
    }

    pub fn remove(&self, id: u64, now: u64) {
        let _ = crate::fsio::locked(&self.file, || {
            let entries: Vec<(u64, u64)> = self.entries(now)?.into_iter().filter(|(there, _)| *there != id).collect();
            self.write(&entries)
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what a forge is

/// One command to run on a runner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// The branch, tag or commit of the repository the runner checks out.
    pub reference: String,
    /// The label of the runner: ubuntu-22.04, macos-15, windows-2022, ...
    pub runner: String,
    /// What bash runs at the root of the checkout. An input of the workflow, never a part of a script.
    pub command: String,
    /// Globs of the files to upload when it is done, one on a line.
    pub artifacts: String,
    pub codegen: bool,
    pub lineage: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handle {
    pub id: u64,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    /// Over, and how: `success`, `failure`, `cancelled`, ...
    Done(String),
}

impl State {
    pub fn word(&self) -> &str {
        match self {
            State::Queued => "queued",
            State::Running => "in_progress",
            State::Done(how) => how,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub passed: bool,
    pub conclusion: String,
    pub seconds: u64,
}

/// What AzCI made on a forge, to be removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A branch of the repository.
    Ref(String),
    Run(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub calls_per_hour: u32,
    pub parallel: u32,
}

/// The four verbs of a forge, and what it knows about its quota.
pub trait Forge {
    /// Starts one command on a runner. The handle of the run.
    fn dispatch(&self, request: &Request) -> Result<Handle, String>;
    /// One look at a run.
    fn state(&self, handle: &Handle) -> Result<State, String>;
    /// Waits ONCE until the command is done and its files are uploaded.
    fn wait(&self, handle: &Handle) -> Result<Outcome, String>;
    /// The last `lines` lines of what the command printed.
    fn log(&self, handle: &Handle, lines: usize) -> Result<String, String>;
    /// The log and the files the run uploaded, into `dir`.
    fn fetch(&self, handle: &Handle, dir: &Path) -> Result<(), String>;
    fn delete(&self, target: &Target) -> Result<(), String>;
    /// The branches whose names start with `prefix`.
    fn refs(&self, prefix: &str) -> Result<Vec<String>, String>;
    /// Whether everybody can read the repository of the forge.
    fn is_public(&self) -> Result<bool, String>;
    fn limits(&self) -> Limits;
}

// ---------------------------------------------------------------------------------------------------------------
// GitHub, through the `gh` program

/// One answer of the REST API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub etag: Option<String>,
    /// The second at which the quota is renewed, when the answer says.
    pub reset: Option<u64>,
    /// The calls of the hour that are left to the login, when the answer says (`x-ratelimit-remaining`).
    pub remaining: Option<u64>,
    pub body: String,
}

/// What AzCI asks of the `gh` program. The real one runs it; the tests give scripted answers.
pub trait Gh {
    /// `gh api -i`: a GET, with `If-None-Match` when an ETag is known.
    fn get(&self, endpoint: &str, etag: Option<&str>) -> Result<Reply, String>;
    /// `gh workflow run`: starts the workflow on a branch with these inputs.
    fn dispatch(&self, repo: &str, workflow: &str, branch: &str, inputs: &[(String, String)]) -> Result<(), String>;
    /// `gh run download`: every file of the run into `dir`.
    fn download(&self, repo: &str, run: u64, dir: &Path) -> Result<(), String>;
    /// `gh api -X DELETE`.
    fn delete(&self, endpoint: &str) -> Result<(), String>;
    /// The text a log endpoint gives.
    fn logs(&self, endpoint: &str) -> Result<String, String>;
}

pub struct RealGh;

/// The longest that GitHub is waited for: the log of a run is the largest answer.
const GH_WITHIN: Duration = Duration::from_secs(10 * 60);

fn gh(args: &[String]) -> Result<Ran, String> {
    let env = Env::WholeOfThePerson { because: "gh takes the login and the server from GH_TOKEN, GH_HOST and GH_CONFIG_DIR" };
    // not in the folder that azci was started in: gh asks git there, and that one obeys the settings of the repository
    let run = Run::new(Program::on_path("gh"), args, env, Time::AtMost(GH_WITHIN)).folder(std::env::temp_dir());
    let ran = run.out(Output::Kept(Cap::first(MOST_ANSWER))).run().map_err(|e| format!("{e}; {LOG_IN}"))?;
    match ran.end {
        End::Code(_) => Ok(ran),
        end => Err(format!("gh {end}")),
    }
}

/// The largest answer that is read. A longer log is cut at its end.
const MOST_ANSWER: usize = 64 << 20;
static LOG_IN: &str = "install the GitHub command line and log in with `gh auth login`";

/// The first line of what `gh` said on stderr, without more than 300 characters.
fn why(errors: &[u8]) -> String {
    let text = String::from_utf8_lossy(errors);
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("no message");
    line.chars().take(300).collect()
}

/// The answer that `gh api -i` printed: the status line, the headers, an empty line, the body.
pub fn parse_reply(raw: &str) -> Option<Reply> {
    let text = raw.replace('\r', "");
    let (head, body) = text.split_once("\n\n").unwrap_or((text.as_str(), ""));
    let mut lines = head.lines();
    let status: u16 = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let (mut etag, mut reset, mut remaining) = (None, None, None);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        match name.trim().to_ascii_lowercase().as_str() {
            "etag" => etag = Some(value.trim().to_string()),
            "x-ratelimit-reset" => reset = value.trim().parse().ok(),
            "x-ratelimit-remaining" => remaining = value.trim().parse().ok(),
            _ => {}
        }
    }
    Some(Reply { status, etag, reset, remaining, body: body.to_string() })
}

impl Gh for RealGh {
    fn get(&self, endpoint: &str, etag: Option<&str>) -> Result<Reply, String> {
        let mut args = vec!["api".to_string(), "-i".to_string()];
        if let Some(etag) = etag {
            args.push("-H".to_string());
            args.push(format!("If-None-Match: {etag}"));
        }
        args.push(endpoint.to_string());
        let output = gh(&args)?;
        parse_reply(&output.out.text()).ok_or_else(|| format!("gh api {endpoint}: no answer: {}", why(&output.err.bytes)))
    }

    fn dispatch(&self, repo: &str, workflow: &str, branch: &str, inputs: &[(String, String)]) -> Result<(), String> {
        let mut args: Vec<String> = ["workflow", "run", workflow, "--repo", repo, "--ref", branch].iter().map(|a| a.to_string()).collect();
        for (name, value) in inputs {
            args.push("-f".to_string());
            args.push(format!("{name}={value}"));
        }
        let output = gh(&args)?;
        if output.went_well() {
            Ok(())
        } else {
            Err(format!("gh workflow run {workflow}: {}", why(&output.err.bytes)))
        }
    }

    fn download(&self, repo: &str, run: u64, dir: &Path) -> Result<(), String> {
        let dir = std::path::absolute(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let args = vec!["run".to_string(), "download".to_string(), run.to_string(), "--repo".to_string(), repo.to_string(), "--dir".to_string(), dir.display().to_string()];
        // the artifacts go into a folder of the user: gh makes the files with the umask of the user
        let mut command = Command::new("gh");
        command.args(args).current_dir(std::env::temp_dir()).stdin(Stdio::null());
        crate::private::like_the_user(&mut command);
        let output = command.output().map_err(|e| format!("gh: {e}; {LOG_IN}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!("gh run download {run}: {}", why(&output.stderr)))
        }
    }

    fn delete(&self, endpoint: &str) -> Result<(), String> {
        let args = vec!["api".to_string(), "-X".to_string(), "DELETE".to_string(), "--silent".to_string(), endpoint.to_string()];
        let output = gh(&args)?;
        if output.went_well() {
            Ok(())
        } else {
            Err(format!("gh api DELETE {endpoint}: {}", why(&output.err.bytes)))
        }
    }

    fn logs(&self, endpoint: &str) -> Result<String, String> {
        let args = vec!["api".to_string(), "--allow-escape-sequences".to_string(), endpoint.to_string()];
        let output = gh(&args)?;
        if output.went_well() {
            Ok(output.out.text().into_owned())
        } else {
            Err(format!("gh api {endpoint}: {}", why(&output.err.bytes)))
        }
    }
}

/// The id of the run whose title ends with the tag, in the list of the runs of the workflow.
pub fn find_by_tag(body: &str, tag: &str) -> Option<u64> {
    let value: Value = serde_json::from_str(body).ok()?;
    let suffix = format!(" {tag}");
    value
        .get("workflow_runs")?
        .as_array()?
        .iter()
        .find(|run| run.get("display_title").and_then(Value::as_str).is_some_and(|title| title.ends_with(&suffix)))?
        .get("id")?
        .as_u64()
}

/// How the command of a run of the thin workflow stands, from the jobs of the run. The command is done when its step and the step
/// that uploads its files are done, as soon as that is true: the runner needs a minute more to save its build cache, and nobody
/// needs to wait for that.
pub fn command_state(body: &str) -> Result<State, String> {
    let value: Value = serde_json::from_str(body).map_err(|e| format!("the answer of GitHub is not json: {e}"))?;
    let Some(job) = value.get("jobs").and_then(Value::as_array).and_then(|jobs| jobs.first()) else {
        return Ok(State::Queued);
    };
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    if text(job, "status").as_deref() == Some("completed") {
        return Ok(State::Done(text(job, "conclusion").unwrap_or_else(|| "failure".to_string())));
    }
    let step = |name: &str| {
        job.get("steps")
            .and_then(Value::as_array)
            .and_then(|steps| steps.iter().find(|s| s.get("name").and_then(Value::as_str) == Some(name)))
    };
    let done = |s: Option<&Value>| s.is_some_and(|s| s.get("status").and_then(Value::as_str) == Some("completed"));
    let (uploaded, ran) = (step("Upload the log and the files asked for"), step("Run the command"));
    if done(uploaded) && done(ran) {
        return Ok(State::Done(ran.and_then(|r| text(r, "conclusion")).unwrap_or_else(|| "failure".to_string())));
    }
    Ok(if text(job, "status").as_deref() == Some("queued") { State::Queued } else { State::Running })
}

fn job_id(body: &str) -> Option<u64> {
    let value: Value = serde_json::from_str(body).ok()?;
    value.get("jobs")?.as_array()?.first()?.get("id")?.as_u64()
}

/// A log of GitHub as text: no colour codes, no time at the start of a line, the output of the command between the markers of
/// the thin workflow when it has begun (else the log of the runner so far), the last `lines` lines.
pub fn clean_log(raw: &str, lines: usize) -> String {
    let mut clean: Vec<String> = Vec::new();
    for line in raw.lines() {
        let mut out = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' && chars.peek() == Some(&'[') {
                chars.next();
                for end in chars.by_ref() {
                    if end.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        let out = out.trim_start_matches('\u{feff}');
        let out = match out.split_once(' ') {
            Some((first, rest)) if first.ends_with('Z') && first.contains('T') => rest,
            _ => out,
        };
        clean.push(out.to_string());
    }
    let begins = clean.iter().position(|l| l == "=== remote: begins ===");
    let kept: Vec<&String> = match begins {
        Some(start) => {
            let end = clean[start..].iter().position(|l| l.starts_with("=== remote: finished")).map_or(clean.len(), |p| start + p + 1);
            clean[start..end].iter().collect()
        }
        None => {
            let end = clean.iter().position(|l| l == "Post job cleanup.").unwrap_or(clean.len());
            clean[..end].iter().collect()
        }
    };
    let from = kept.len().saturating_sub(lines);
    kept[from..].iter().map(|l| l.as_str()).collect::<Vec<_>>().join("\n")
}

/// A name of a cache file from an endpoint.
fn cache_key(endpoint: &str) -> String {
    endpoint.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// What AzCI refuses before it calls GitHub: an input GitHub would take and then fail on, or one that is too long to be one.
pub fn check_request(request: &Request) -> Result<(), String> {
    let line = |what: &str, text: &str| {
        if text.is_empty() || text.contains(['\n', '\r']) {
            Err(format!("{what} must be one non-empty line"))
        } else {
            Ok(())
        }
    };
    line("the ref", &request.reference)?;
    line("the runner", &request.runner)?;
    if request.command.is_empty() {
        return Err("the command is empty".to_string());
    }
    if request.command.len() > MOST_COMMAND_BYTES {
        return Err(format!(
            "the command is {} bytes; an input of GitHub holds 65535 characters and AzCI takes {MOST_COMMAND_BYTES}: put the work in a script of the repository",
            request.command.len()
        ));
    }
    if !request.lineage.is_empty() {
        line("the lineage", &request.lineage)?;
    }
    Ok(())
}

fn valid_ref_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("//")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c))
}

pub struct Github<'a> {
    pub gh: &'a dyn Gh,
    pub node: &'a ForgeNode,
    pub budget: Budget,
    pub running: Running,
    pub cache: PathBuf,
    /// Between two looks at a run.
    pub poll: Duration,
    /// Between two looks for the run that was just started.
    pub pause: Duration,
    pub clock: fn() -> u64,
}

impl<'a> Github<'a> {
    pub fn new(store: &Store, node: &'a ForgeNode, gh: &'a dyn Gh) -> Github<'a> {
        Github {
            gh,
            node,
            budget: Budget::of(store, node),
            running: Running::of(store, node),
            cache: dir_of(store, &node.name).join("cache"),
            poll: Duration::from_secs(LEAST_POLL_S),
            pause: Duration::from_secs(PAUSE_TO_FIND_S),
            clock: crate::clock::now_s,
        }
    }

    /// The same, looking at a run every `seconds` (never faster than every 60).
    pub fn polling_every(mut self, seconds: u64) -> Github<'a> {
        self.poll = Duration::from_secs(seconds.max(LEAST_POLL_S));
        self
    }

    /// A GET with the ETag of the last answer. A 304 is read from the cache and costs nothing; every other answer is counted.
    fn cond_get(&self, endpoint: &str) -> Result<String, String> {
        let now = (self.clock)();
        self.budget.spend_if_room(now, 1)?;
        let key = cache_key(endpoint);
        let etag_file = self.cache.join(format!("{key}.etag"));
        let body_file = self.cache.join(format!("{key}.body"));
        let etag = if body_file.is_file() {
            fs::read_to_string(&etag_file).ok().map(|e| e.trim().to_string()).filter(|e| !e.is_empty())
        } else {
            None
        };
        let reply = self.gh.get(endpoint, etag.as_deref())?;
        if reply.status == 304 {
            self.budget.refund(now, 1)?;
            return fs::read_to_string(&body_file).map_err(|e| format!("{}: {e}", body_file.display()));
        }
        match (reply.status, &reply.etag) {
            (200, Some(etag)) => {
                fs::create_dir_all(&self.cache).map_err(|e| format!("{}: {e}", self.cache.display()))?;
                fs::write(&body_file, &reply.body).map_err(|e| format!("{}: {e}", body_file.display()))?;
                fs::write(&etag_file, format!("{etag}\n")).map_err(|e| format!("{}: {e}", etag_file.display()))?;
                Ok(reply.body)
            }
            (200, None) => Ok(reply.body),
            (status, _) => {
                let more = match status {
                    403 | 429 => format!(
                        "; the quota of the login is used up or a limit applies{}: look with `gh api rate_limit`",
                        reply.reset.map_or(String::new(), |t| format!(", it is renewed in {} s", t.saturating_sub(now)))
                    ),
                    404 => "; the repository or the run is not there, or the login cannot see it".to_string(),
                    _ => String::new(),
                };
                Err(format!("GitHub answered {status} for {endpoint}{more}"))
            }
        }
    }

    /// Whether the login reaches the repository and the thin workflow is in it. A line for the node to say.
    pub fn check(&self) -> Result<String, String> {
        let body = self.cond_get(&format!("repos/{}", self.node.repo))?;
        let value: Value = serde_json::from_str(&body).map_err(|e| format!("the answer of GitHub is not json: {e}"))?;
        let push = value.get("permissions").and_then(|p| p.get("push")).and_then(Value::as_bool);
        if push == Some(false) {
            return Err(format!("the login of gh cannot push to {}: a workflow is dispatched by someone with write access", self.node.repo));
        }
        self.cond_get(&format!("repos/{}/actions/workflows/{}", self.node.repo, self.node.workflow))
            .map_err(|e| format!("the workflow {} is not in {}: {e}", self.node.workflow, self.node.repo))?;
        Ok(format!("{} is reached with the login of gh, write access {}, workflow {} is there", self.node.repo, push.map_or("not said", |_| "yes"), self.node.workflow))
    }
}

impl Forge for Github<'_> {
    fn dispatch(&self, request: &Request) -> Result<Handle, String> {
        check_request(request)?;
        let now = (self.clock)();
        let held = u64::MAX - u64::from(std::process::id());
        self.running.hold(held, now)?;
        if let Err(why) = self.budget.spend_if_room(now, 1) {
            self.running.remove(held, now);
            return Err(why);
        }
        let tag = format!("r{now}{}", std::process::id());
        let mut inputs = vec![
            ("ref".to_string(), request.reference.clone()),
            ("os".to_string(), request.runner.clone()),
            ("command".to_string(), request.command.clone()),
            ("tag".to_string(), tag.clone()),
            ("codegen".to_string(), request.codegen.to_string()),
        ];
        if !request.artifacts.is_empty() {
            inputs.push(("artifacts".to_string(), request.artifacts.clone()));
        }
        if !request.lineage.is_empty() {
            inputs.push(("lineage".to_string(), request.lineage.clone()));
        }
        if let Err(why) = self.gh.dispatch(&self.node.repo, &self.node.workflow, &self.node.branch, &inputs) {
            self.running.remove(held, now);
            return Err(why);
        }
        let endpoint = format!("repos/{}/actions/workflows/{}/runs?per_page=30", self.node.repo, self.node.workflow);
        let mut failed = 0;
        for attempt in 0..TRIES_TO_FIND {
            if attempt > 0 {
                thread::sleep(self.pause);
            }
            match self.cond_get(&endpoint) {
                Ok(body) => {
                    if let Some(id) = find_by_tag(&body, &tag) {
                        self.running.settle(Some(held), id, now)?;
                        return Ok(Handle { id, url: format!("https://github.com/{}/actions/runs/{id}", self.node.repo) });
                    }
                }
                Err(why) => {
                    failed += 1;
                    if failed >= 3 {
                        self.running.remove(held, now);
                        return Err(format!("the run was started (tag {tag}) but it could not be looked for: {why}"));
                    }
                }
            }
        }
        self.running.remove(held, now);
        Err(format!("the run did not appear in {TRIES_TO_FIND} looks (tag {tag}); it may still start: azci forge ls shows the runs of the workflow"))
    }

    fn state(&self, handle: &Handle) -> Result<State, String> {
        let body = self.cond_get(&format!("repos/{}/actions/runs/{}/jobs", self.node.repo, handle.id))?;
        let state = command_state(&body)?;
        if matches!(state, State::Done(_)) {
            self.running.remove(handle.id, (self.clock)());
        }
        Ok(state)
    }

    fn wait(&self, handle: &Handle) -> Result<Outcome, String> {
        let began = (self.clock)();
        let mut failed = 0;
        loop {
            let now = (self.clock)();
            // a quota that is used up does not come back by asking again
            self.budget.room(now)?;
            match self.state(handle) {
                Ok(State::Done(how)) => {
                    return Ok(Outcome { passed: how == "success", conclusion: how, seconds: (self.clock)().saturating_sub(began) });
                }
                Ok(_) => failed = 0,
                Err(why) => {
                    failed += 1;
                    if failed >= MOST_FAILED_POLLS {
                        return Err(format!("GitHub does not answer: {why}"));
                    }
                }
            }
            if now.saturating_sub(began) > MOST_WAIT_S {
                return Err(format!("run {} did not end in {} hours", handle.id, MOST_WAIT_S / HOUR_S));
            }
            thread::sleep(self.poll);
        }
    }

    fn log(&self, handle: &Handle, lines: usize) -> Result<String, String> {
        let body = self.cond_get(&format!("repos/{}/actions/runs/{}/jobs", self.node.repo, handle.id))?;
        let job = job_id(&body).ok_or_else(|| format!("run {} has no job yet", handle.id))?;
        let now = (self.clock)();
        self.budget.spend_if_room(now, 2)?;
        let raw = self.gh.logs(&format!("repos/{}/actions/jobs/{job}/logs", self.node.repo))?;
        Ok(clean_log(&raw, lines))
    }

    fn fetch(&self, handle: &Handle, dir: &Path) -> Result<(), String> {
        let now = (self.clock)();
        // the list of the artifacts and one download for each
        self.budget.spend_if_room(now, 3)?;
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        self.gh.download(&self.node.repo, handle.id, dir)
    }

    fn delete(&self, target: &Target) -> Result<(), String> {
        let endpoint = match target {
            Target::Ref(name) if valid_ref_name(name) => format!("repos/{}/git/refs/heads/{name}", self.node.repo),
            Target::Ref(name) => return Err(format!("{name:?} is not the name of a branch")),
            Target::Run(id) => format!("repos/{}/actions/runs/{id}", self.node.repo),
        };
        let now = (self.clock)();
        self.budget.spend_if_room(now, 1)?;
        self.gh.delete(&endpoint)?;
        if let Target::Run(id) = target {
            self.running.remove(*id, now);
        }
        Ok(())
    }

    fn refs(&self, prefix: &str) -> Result<Vec<String>, String> {
        if !valid_ref_name(prefix.trim_end_matches('-')) {
            return Err(format!("{prefix:?} is not the start of a branch name"));
        }
        let body = self.cond_get(&format!("repos/{}/git/matching-refs/heads/{prefix}", self.node.repo))?;
        let value: Value = serde_json::from_str(&body).map_err(|e| format!("the answer of GitHub is not json: {e}"))?;
        Ok(value
            .as_array()
            .map(|refs| refs.iter().filter_map(|r| r.get("ref")?.as_str()?.strip_prefix("refs/heads/").map(str::to_string)).collect::<Vec<String>>())
            .unwrap_or_default())
    }

    fn is_public(&self) -> Result<bool, String> {
        let body = self.cond_get(&format!("repos/{}", self.node.repo))?;
        let value: Value = serde_json::from_str(&body).map_err(|e| format!("the answer of GitHub fails to parse as json: {e}"))?;
        match value.get("private").and_then(Value::as_bool) {
            Some(private) => Ok(!private),
            None => Err(format!("GitHub left the field `private` out of its answer for {}", self.node.repo)),
        }
    }

    fn limits(&self) -> Limits {
        Limits { calls_per_hour: self.node.calls_per_hour, parallel: self.node.parallel }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// `azci forge`

const USAGE: &str = "usage: azci forge VERB (`azci forge --help` lists the verbs)";

fn add(store: &Store, args: &[String]) -> Result<u8, String> {
    let (mut target, mut name, mut branch, mut workflow) = (None, None, BRANCH.to_string(), WORKFLOW.to_string());
    let (mut calls, mut parallel) = (DEFAULT_CALLS, DEFAULT_PARALLEL);
    let mut it = args.iter();
    let number = |value: Option<&String>| -> Result<u32, String> {
        value.and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0).ok_or_else(|| USAGE.to_string())
    };
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--name" => name = Some(it.next().ok_or(USAGE)?.clone()),
            "--branch" => branch = it.next().ok_or(USAGE)?.clone(),
            "--workflow" => workflow = it.next().ok_or(USAGE)?.clone(),
            "--calls-per-hour" => calls = number(it.next())?,
            "--parallel" => parallel = number(it.next())?,
            _ if target.is_none() => target = Some(arg),
            _ => return Err(USAGE.to_string()),
        }
    }
    let repo = parse_repo(target.ok_or(USAGE)?)?;
    let name = name.unwrap_or_else(|| repo.replace('/', "-"));
    if !crate::node::valid_name(&name) {
        return Err(format!("{name:?} cannot be a node name: use letters, digits, . _ -"));
    }
    if !valid_ref_name(&branch) || workflow.is_empty() || workflow.contains(|c: char| c == '/' || c.is_whitespace() || c.is_control()) {
        return Err("the branch or the workflow file is not a plain name".to_string());
    }
    if calls > MOST_CALLS {
        crate::say(&format!("calls_per_hour {calls} is more than a login can give a program that shares it: {MOST_CALLS} is used"));
        calls = MOST_CALLS;
    }
    if parallel > MOST_PARALLEL {
        crate::say(&format!("parallel {parallel} is more than {MOST_PARALLEL}: {MOST_PARALLEL} is used"));
        parallel = MOST_PARALLEL;
    }
    let node = ForgeNode { name, repo, workflow, branch, calls_per_hour: calls, parallel };
    let said = Github::new(store, &node, &RealGh).check()?;
    let dir = dir_of(store, &node.name);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    fs::write(dir.join("node"), node.to_text()).map_err(|e| format!("{}: {e}", dir.join("node").display()))?;
    crate::say(&said);
    crate::say(&format!("forge node {} is ready: azci forge run {0} <ref> ubuntu-22.04 '<command>'", node.name));
    Ok(0)
}

fn list(store: &Store) {
    let names = names(store);
    if names.is_empty() {
        crate::say("no forge nodes yet");
    }
    for name in names {
        if let Ok(node) = ForgeNode::load(store, &name) {
            let now = crate::clock::now_s();
            let github = Github::new(store, &node, &RealGh);
            let limits = github.limits();
            crate::say(&format!(
                "{name:<16}  github:{}  {}  {} of {} calls in the last hour, {} of {} runs in flight",
                node.repo,
                node.workflow,
                shown(&github.budget.used(now)),
                limits.calls_per_hour,
                shown(&github.running.count(now)),
                limits.parallel
            ));
        }
    }
}

fn run_id(text: Option<&String>) -> Result<u64, String> {
    text.and_then(|t| t.parse::<u64>().ok()).ok_or_else(|| USAGE.to_string())
}

fn handle_of(node: &ForgeNode, id: u64) -> Handle {
    Handle { id, url: format!("https://github.com/{}/actions/runs/{id}", node.repo) }
}

/// `azci forge ...`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let Some((verb, rest)) = args.split_first() else { return Err(USAGE.to_string()) };
    match verb.as_str() {
        "add" => return add(store, rest),
        "ls" => {
            list(store);
            return Ok(0);
        }
        _ => {}
    }
    let node = ForgeNode::load(store, rest.first().ok_or(USAGE)?)?;
    let rest = &rest[1..];
    let github = Github::new(store, &node, &RealGh);
    match verb.as_str() {
        "run" => {
            let [reference, runner, command, options @ ..] = rest else { return Err(USAGE.to_string()) };
            let mut request = Request { reference: reference.clone(), runner: runner.clone(), command: command.clone(), ..Request::default() };
            let mut it = options.iter();
            while let Some(option) = it.next() {
                match option.as_str() {
                    "--artifacts" => request.artifacts = it.next().ok_or(USAGE)?.clone(),
                    "--codegen" => request.codegen = true,
                    "--lineage" => request.lineage = it.next().ok_or(USAGE)?.clone(),
                    _ => return Err(USAGE.to_string()),
                }
            }
            let handle = github.dispatch(&request)?;
            crate::say(&handle.id.to_string());
            eprintln!("{}", handle.url);
            Ok(0)
        }
        "status" => {
            let handle = handle_of(&node, run_id(rest.first())?);
            crate::say(github.state(&handle)?.word());
            Ok(0)
        }
        "wait" => {
            let handle = handle_of(&node, run_id(rest.first())?);
            let mut github = github;
            if let [_, option, seconds] = rest {
                let seconds = (option == "--poll").then(|| seconds.parse::<u64>().ok()).flatten().ok_or(USAGE)?;
                if seconds < LEAST_POLL_S {
                    eprintln!("--poll {seconds} is faster than the quota of the login allows: every {LEAST_POLL_S} s is used");
                }
                github = github.polling_every(seconds);
            }
            match github.wait(&handle) {
                Ok(outcome) => {
                    crate::say(&outcome.conclusion);
                    Ok(if outcome.passed { 0 } else { 1 })
                }
                Err(why) => {
                    crate::say("api-unavailable");
                    eprintln!("AzCI: {why}");
                    Ok(2)
                }
            }
        }
        "log" => {
            let handle = handle_of(&node, run_id(rest.first())?);
            let lines = match rest.get(1) {
                Some(n) => n.parse::<usize>().ok().filter(|n| (1..=100_000).contains(n)).ok_or(USAGE)?,
                None => 150,
            };
            crate::say(&github.log(&handle, lines)?);
            Ok(0)
        }
        "download" => {
            let handle = handle_of(&node, run_id(rest.first())?);
            let dir = rest.get(1).ok_or(USAGE)?;
            github.fetch(&handle, Path::new(dir))?;
            crate::say(dir);
            Ok(0)
        }
        "delete" => {
            let target = match rest {
                [kind, id] if kind == "run" => Target::Run(run_id(Some(id))?),
                [kind, name] if kind == "ref" => Target::Ref(name.clone()),
                _ => return Err(USAGE.to_string()),
            };
            github.delete(&target)?;
            Ok(0)
        }
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "forge_test.rs"]
mod tests;
