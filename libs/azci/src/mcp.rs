//! `azci mcp`: the tools of azci for an agent, over stdin and stdout (the Model Context Protocol, JSON-RPC 2.0, one message a line).
//! It has no window and no dependency of its own: the protocol, the caps and the count of the tokens are in `azlin-agent-kit`, the same for
//! every program; what is azci's is the table of tools and what each of them does.
//!
//! The descriptions of the tools are input tokens on every request of the session, so there are five, of one sentence each, and
//! a test keeps the whole list under 400 tokens. A big answer is never put into a message: it is a path and the command that reads it.
//! The server writes nothing to stdout but answers; a job it starts is started by a child of this program, whose output is read here.
//!
//! Watching a GitHub run is `azci_watch_github`: the child (`azci watch-github`) makes ONE look, starts a watch job whose own process
//! looks every ten minutes and not oftener, and the tool returns at once. A tool call never loops on GitHub and never waits for it: the
//! agent calls `azci_wait` on the job, which only reads files of the store.

use std::{
    fs,
    io::{self, BufRead, Read, Write},
    process::{Command, Stdio},
    time::Duration,
};

use azlin_agent_kit::rpc::{self, whole, Handler, Reply, Spec, Tool};
use serde_json::Value;

use crate::{
    agent::{self, Advice, Caller},
    follow,
    job::{now_ms, Code, Job, Store},
    runner,
};

/// The longest wait of one `azci_wait`: a tool call of the client has a timeout of its own.
pub const MOST_WAIT_S: u64 = 540;
/// The lines of a log `azci_logs` gives when it is not asked for another number, and the most it gives.
const DEFAULT_TAIL: u64 = 40;
const MOST_TAIL: u64 = 200;
/// The longest command a job is started with.
const MOST_COMMAND_BYTES: usize = 20_000;
/// The longest run or repository of a watch: an address of a run is far shorter.
const MOST_RUN_BYTES: usize = 300;
/// A log of more than this is not counted line by line.
const MOST_COUNTED_LOG: u64 = 64 << 20;
/// What the client is told about the server: how its tools are used together.
pub const INSTRUCTIONS: &str = "AzCI runs commands as background jobs: start one with azci_run, call azci_wait once, do not poll. For a GitHub Actions run call azci_watch_github once, then azci_wait on its job: never poll GitHub.";

static TOOLS: [Tool; 5] = [
    Tool {
        name: "azci_run",
        description: "Starts a shell command as a background job and returns its code and an estimate at once.",
        schema: r#"{"type":"object","properties":{"command":{"type":"string"}},"required":["command"]}"#,
    },
    Tool {
        name: "azci_wait",
        description: "Waits up to timeout_s (at most 540) for the jobs to end and answers once, or says still_running with the estimated end and you call it again.",
        schema: r#"{"type":"object","properties":{"jobs":{"type":"array","items":{"type":"string"}},"timeout_s":{"type":"integer"}},"required":["jobs"]}"#,
    },
    Tool {
        name: "azci_logs",
        description: "Gives the last lines of a job's log (tail, 40 by default), or of one step of a workflow job; a longer log is a path and a command.",
        schema: r#"{"type":"object","properties":{"job":{"type":"string"},"step":{"type":"integer"},"tail":{"type":"integer"}},"required":["job"]}"#,
    },
    Tool {
        name: "azci_cancel",
        description: "Stops a job.",
        schema: r#"{"type":"object","properties":{"job":{"type":"string"}},"required":["job"]}"#,
    },
    Tool {
        name: "azci_watch_github",
        description: "Watches a GitHub Actions run (number and repo, or URL) with few calls and returns a job for azci_wait.",
        schema: r#"{"type":"object","properties":{"run":{"type":"string"},"repo":{"type":"string"}},"required":["run"]}"#,
    },
];

/// What the kit tells a client about azci, and where it says the rest of a cut text is.
pub static SPEC: Spec = Spec {
    name: "azci",
    version: env!("CARGO_PKG_VERSION"),
    instructions: INSTRUCTIONS,
    tools: &TOOLS,
    cut_note: "azci_logs gives the end of a log, `azci logs CODE` the whole of it",
};

/// Starts a job. The server asks it for the command, and the answer is the estimate `azci run --json` prints.
pub trait Starter {
    fn start(&self, command: &str) -> Result<Value, String>;
    /// Starts the watch of a GitHub run: `azci watch-github --json`, which makes one look and answers with one JSON object.
    fn watch(&self, run: &str, repo: Option<&str>) -> Result<Value, String>;
}

/// Starts the job with a child of this program: `azci run --json -- <command>`. The child answers on a pipe, so that nothing it
/// prints reaches the stdout of the server, and it is not an agent: it keeps the hint of the session for the agent's own shell.
pub struct Child;

impl Child {
    /// Runs `azci <args>` and reads the one JSON object it prints. The environment says the caller is not an agent: the hint is for the
    /// shell of the agent, and the hooks of a session are not the business of a tool.
    fn ask(args: &[&str]) -> Result<Value, String> {
        let me = std::env::current_exe().map_err(|e| format!("this program: {e}"))?;
        let out = Command::new(me)
            .args(args)
            .env("AZCI_AGENT", "off")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("starting azci: {e}"))?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            let why: String = why.trim().chars().take(400).collect();
            return Err(if why.is_empty() { format!("azci ended with {}", out.status) } else { why });
        }
        serde_json::from_slice(&out.stdout).map_err(|e| format!("azci printed no answer: {e}"))
    }
}

impl Starter for Child {
    fn start(&self, command: &str) -> Result<Value, String> {
        Child::ask(&["run", "--json", "--", command])
    }

    fn watch(&self, run: &str, repo: Option<&str>) -> Result<Value, String> {
        // the run goes after `--`: a text that begins with a dash is a run to refuse, never a flag
        let mut args = vec!["watch-github", "--json"];
        if let Some(repo) = repo {
            args.extend(["--repo", repo]);
        }
        args.extend(["--", run]);
        Child::ask(&args)
    }
}

pub struct Server<'a> {
    pub store: &'a Store,
    pub starter: &'a dyn Starter,
    /// The agent this server speaks for: one session, as long as the server runs.
    pub caller: Caller,
}

impl<'a> Server<'a> {
    pub fn new(store: &'a Store, starter: &'a dyn Starter) -> Server<'a> {
        let session = format!("mcp-{}-{}", std::process::id(), now_ms());
        Server { store, starter, caller: Caller::Agent { session: Some(session) } }
    }

    /// Reads messages from `input` until it ends, and writes one line for each that asks for an answer.
    pub fn serve(&self, input: &mut dyn BufRead, output: &mut dyn Write) -> io::Result<()> {
        rpc::serve(&SPEC, self, input, output, &now_ms)
    }

    fn run(&self, args: &Value) -> Reply {
        let Some(command) = args.get("command").and_then(Value::as_str).filter(|c| !c.trim().is_empty()) else {
            return Reply::Failed("azci_run needs a command (a string)".to_string());
        };
        if command.len() > MOST_COMMAND_BYTES {
            return Reply::Failed(format!("the command is {} bytes, the most is {MOST_COMMAND_BYTES}: put it in a script of the checkout and run that", command.len()));
        }
        match self.starter.start(command) {
            Ok(estimate) => Reply::Text(started_text(&estimate)),
            Err(why) => Reply::Failed(why),
        }
    }

    fn watch(&self, args: &Value) -> Reply {
        let run = match args.get("run") {
            Some(Value::String(text)) if !text.trim().is_empty() => text.trim().to_string(),
            Some(Value::Number(n)) if n.is_u64() => n.to_string(),
            _ => return Reply::Failed("azci_watch_github needs run: the number of the run, or its address (https://github.com/OWNER/REPO/actions/runs/NUMBER)".to_string()),
        };
        let repo = match args.get("repo") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
            Some(_) => return Reply::Failed("repo is OWNER/REPO, a string".to_string()),
        };
        if run.len() > MOST_RUN_BYTES || repo.as_ref().is_some_and(|r| r.len() > MOST_RUN_BYTES) {
            return Reply::Failed(format!("run and repo are at most {MOST_RUN_BYTES} bytes: give the number of the run, or its address"));
        }
        match self.starter.watch(&run, repo.as_deref()) {
            Ok(started) => Reply::Text(watch_text(&started)),
            Err(why) => Reply::Failed(why),
        }
    }

    fn wait(&self, args: &Value, now: u64) -> Reply {
        let ids = match codes(args.get("jobs")) {
            Ok(ids) if !ids.is_empty() => ids,
            Ok(_) => return Reply::Failed("azci_wait needs jobs: the codes of the jobs, like [\"abc-defg-hij\"]".to_string()),
            Err(why) => return Reply::Failed(format!("jobs: {why}")),
        };
        if ids.len() > follow::MOST_JOBS {
            return Reply::Failed(format!("{} jobs: at most {} in one call", ids.len(), follow::MOST_JOBS));
        }
        let (timeout_s, note) = match whole(args.get("timeout_s")) {
            Ok(None) => (MOST_WAIT_S, None),
            Ok(Some(t)) => {
                let used = t.clamp(1, MOST_WAIT_S);
                (used, (used != t).then(|| format!("timeout_s {t} is taken as {used}: a wait is a second at least and {MOST_WAIT_S} seconds at most")))
            }
            Err(why) => return Reply::Failed(format!("timeout_s: {why}")),
        };
        let jobs = match ids.iter().map(|n| self.store.job(*n)).collect::<Result<Vec<Job>, String>>() {
            Ok(jobs) => jobs,
            Err(why) => return Reply::Failed(why),
        };
        let mut text = String::new();
        if let ([job], true) = (jobs.as_slice(), timeout_s < agent::LOOK_UNDER.as_secs()) {
            if let Some(guard) = agent::poll_guard(self.store, &self.caller, job, now, Advice::Mcp) {
                return Reply::Text(format!("still_running. {guard}"));
            }
        }
        let outcome = follow::wait_for(jobs, false, Some(Duration::from_secs(timeout_s)));
        let running: Vec<Job> = outcome.running;
        let ended = follow::Outcome { ended: outcome.ended, running: Vec::new(), timed_out: false };
        if !ended.ended.is_empty() {
            text.push_str(&follow::answer(self.store, &ended, None, false).0);
        }
        if !running.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            for job in &running {
                text.push_str(&format!("still_running: {}\n", agent::running_line(self.store, job, now)));
            }
            let ids: Vec<String> = running.iter().map(|j| format!("\"{}\"", j.code)).collect();
            text.push_str(&format!("Call azci_wait again with jobs [{}].", ids.join(", ")));
        }
        if let Some(note) = note {
            text.push_str(&format!("\n{note}"));
        }
        Reply::Text(text)
    }

    fn log(&self, args: &Value) -> Reply {
        let number = match code(args.get("job")) {
            Ok(Some(n)) => n,
            Ok(None) => return Reply::Failed("azci_logs needs job: the code of a job, like \"abc-defg-hij\"".to_string()),
            Err(why) => return Reply::Failed(format!("job: {why}")),
        };
        let step = match whole(args.get("step")) {
            Ok(step) => step,
            Err(why) => return Reply::Failed(format!("step: {why}")),
        };
        let (tail, note) = match whole(args.get("tail")) {
            Ok(None) => (DEFAULT_TAIL, None),
            Ok(Some(t)) => {
                let used = t.clamp(1, MOST_TAIL);
                (used, (used != t).then(|| format!("tail {t} is taken as {used}: the whole log is read from the file")))
            }
            Err(why) => return Reply::Failed(format!("tail: {why}")),
        };
        let job = match self.store.job(number) {
            Ok(job) => job,
            Err(why) => return Reply::Failed(why),
        };
        // the log of a step is the log of the guest job that ran it
        let source = match step {
            None => job,
            Some(n) => {
                let guest = follow::read_steps(&job).into_iter().find(|s| s.number as u64 == n).and_then(|s| s.job);
                match guest.map(|g| self.store.job(g)) {
                    Some(Ok(guest)) => guest,
                    _ => return Reply::Failed(format!("job {number} has no log of step {n}: the step is not over, did not run in a guest, or the job has no steps")),
                }
            }
        };
        let path = source.log_path();
        let lines = count_lines(&path);
        let text = source.log_tail(tail as usize);
        let mut out = match lines {
            Some(0) => return Reply::Text("the log is empty".to_string()),
            Some(n) if n as u64 > tail => format!("the last {tail} of {n} lines. The whole log: azci logs {}, or the file {}\n", source.code, path.display()),
            None => format!("the last {tail} lines of a long log. The whole log: azci logs {}, or the file {}\n", source.code, path.display()),
            Some(_) => String::new(),
        };
        out.push_str(text.trim_end());
        if let Some(note) = note {
            out.push_str(&format!("\n{note}"));
        }
        Reply::Text(out)
    }

    fn cancel(&self, args: &Value) -> Reply {
        let number = match code(args.get("job")) {
            Ok(Some(n)) => n,
            Ok(None) => return Reply::Failed("azci_cancel needs job: the code of a job, like \"abc-defg-hij\"".to_string()),
            Err(why) => return Reply::Failed(format!("job: {why}")),
        };
        let job = match self.store.job(number) {
            Ok(job) => job,
            Err(why) => return Reply::Failed(why),
        };
        match runner::cancel(&job) {
            Ok(state) => Reply::Text(format!("job {number}: {}", state.describe())),
            Err(why) => Reply::Failed(why),
        }
    }
}

impl Handler for Server<'_> {
    fn call(&self, tool: &str, args: &Value, now: u64) -> Reply {
        match tool {
            "azci_run" => self.run(args),
            "azci_wait" => self.wait(args, now),
            "azci_logs" => self.log(args),
            "azci_watch_github" => self.watch(args),
            _ => self.cancel(args),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the text of the answers

/// Three lines: the job, the estimate, what to call next.
fn started_text(estimate: &Value) -> String {
    let id = estimate.get("id").and_then(Value::as_str).unwrap_or("-");
    let node = estimate.get("node").and_then(Value::as_str).unwrap_or("here");
    let state = estimate.get("state").and_then(Value::as_str).unwrap_or("started");
    let queue = match estimate.get("over_slots").and_then(Value::as_bool) {
        Some(true) => format!(", {} job(s) ahead of it", estimate.get("position").and_then(Value::as_u64).unwrap_or(0)),
        _ => String::new(),
    };
    let eta = match estimate.get("eta_min").and_then(Value::as_f64) {
        Some(minutes) => {
            let basis = estimate.get("basis").and_then(Value::as_str).unwrap_or("");
            format!("estimate: {minutes:.1} min, {basis}.")
        }
        None => "estimate: none, no earlier passed run of this command.".to_string(),
    };
    format!("job {id} {state} on {node}{queue}.\n{eta}\nnext: azci_wait with jobs [\"{id}\"]")
}

/// What `azci watch-github --json` printed: its own sentences, and the call that comes next.
fn watch_text(started: &Value) -> String {
    let id = started.get("id").and_then(Value::as_str).unwrap_or("-");
    let text = started.get("text").and_then(Value::as_str).unwrap_or("the watch was started");
    format!("{text}\nnext: azci_wait with jobs [\"{id}\"]")
}

/// A list of job codes.
fn codes(value: Option<&Value>) -> Result<Vec<Code>, String> {
    let Some(Value::Array(items)) = value else {
        return Err("a list of job codes, like [\"abc-defg-hij\"]".to_string());
    };
    let mut out = Vec::new();
    for item in items {
        let text = item.as_str().ok_or_else(|| format!("{item} is not a job code: a code is a string like \"abc-defg-hij\""))?;
        let found = Code::read(text)?;
        if !out.contains(&found) {
            out.push(found);
        }
    }
    Ok(out)
}

/// One job code, or none when the argument is absent.
fn code(value: Option<&Value>) -> Result<Option<Code>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Code::read(text).map(Some),
        Some(other) => Err(format!("{other} is not a job code: a code is a string like \"abc-defg-hij\"")),
    }
}

/// How many lines a log has, or none when it is too long to count.
fn count_lines(path: &std::path::Path) -> Option<usize> {
    let mut file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MOST_COUNTED_LOG {
        return None;
    }
    let (mut lines, mut last, mut buf) = (0usize, b'\n', [0u8; 65536]);
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        lines += buf[..n].iter().filter(|b| **b == b'\n').count();
        last = buf[n - 1];
    }
    // a last line that has no newline yet is a line
    Some(if last == b'\n' { lines } else { lines + 1 })
}

// ---------------------------------------------------------------------------------------------------------------
// the command

const USAGE: &str = "usage: azci mcp [--tools]";

const HELP: &str = "usage: azci mcp [--tools]

Speaks the Model Context Protocol on stdin and stdout, for an agent that starts it: the tools azci_run, azci_wait, azci_logs,
azci_cancel and azci_watch_github (one look at a GitHub Actions run, then a job that looks every ten minutes by itself: call azci_wait on
it). It has no window. Register it with Claude Code: claude mcp add azci -- azci mcp
  --tools    print the tools and what they cost a session, and end";

pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    match args {
        [] => {
            let server = Server::new(store, &Child);
            let stdin = io::stdin();
            server.serve(&mut stdin.lock(), &mut io::stdout().lock()).map_err(|e| format!("mcp: {e}"))?;
            Ok(0)
        }
        [flag] if flag == "--help" || flag == "-h" => {
            crate::say(HELP);
            Ok(0)
        }
        [flag] if flag == "--tools" => {
            for line in rpc::tool_lines(&SPEC) {
                crate::say(&line);
            }
            Ok(0)
        }
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "mcp_test.rs"]
mod tests;
