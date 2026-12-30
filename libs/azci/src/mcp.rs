//! `azci mcp`: the tools of azci for an agent, over stdin and stdout (the Model Context Protocol, JSON-RPC 2.0, one message a line).
//! It has no window and no dependency of its own: the protocol, the caps and the count of the tokens are in `azlin-agent-kit`, the same for
//! every program; what is azci's is the table of tools and what each of them does.
//!
//! The descriptions of the tools are input tokens on every request of the session, so there are six, of one sentence each, and
//! a test keeps the whole list under 400 tokens. A big answer is never put into a message: it is a path and the command that reads it.
//! The server writes nothing to stdout but answers; a job it starts is started by a child of this program, whose output is read here.
//!
//! Watching a GitHub run is `azci_watch_github`: the child (`azci watch-github`) makes ONE look, starts a watch job whose own process
//! looks every ten minutes and not oftener, and the tool returns at once. A tool call never loops on GitHub and never waits for it: the
//! agent calls `azci_wait` on the job, which only reads files of the store.

use std::{
    fs,
    io::{self, BufRead, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use azlin_agent_kit::rpc::{self, whole, Handler, Reply, Spec, Tool};
use azlin_run_program::{Env, Program, Run, Time};
use serde_json::Value;

use crate::{
    agent::{self, Advice, Caller},
    as_data, follow,
    clock::now_ms,
    job::{Code, Job, Store},
    nodes::{self, Resolved},
    remote, runner, system,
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
pub const INSTRUCTIONS: &str = "Background jobs: azci_run starts one, azci_wait waits; for a GitHub Actions run, azci_watch_github first.";

/// Whose words the lines of a log are, and those of a machine that tells how a job of it ended.
static OF_THE_JOB: &str = "The lines come from the job";
static OF_A_NODE: &str = "The end of the job and its lines come from the node";

static TOOLS: [Tool; 6] = [
    Tool {
        name: "azci_run",
        description: "Starts a shell command as a background job (node: where, network: which one); returns its code and estimate.",
        schema: r#"{"type":"object","properties":{"command":{"type":"string"},"node":{"type":"string"},"network":{"type":"string"}},"required":["command"]}"#,
    },
    Tool {
        name: "azci_wait",
        description: "Waits up to timeout_s (max 540) for the jobs, or says still_running: call again.",
        schema: r#"{"type":"object","properties":{"jobs":{"type":"array","items":{"type":"string"}},"node":{"type":"string"},"timeout_s":{"type":"integer"}},"required":["jobs"]}"#,
    },
    Tool {
        name: "azci_logs",
        description: "Gives the last log lines (tail, 40 by default) of a job or workflow step, as data.",
        schema: r#"{"type":"object","properties":{"job":{"type":"string"},"node":{"type":"string"},"step":{"type":"integer"},"tail":{"type":"integer"}},"required":["job"]}"#,
    },
    Tool {
        name: "azci_cancel",
        description: "Stops a job.",
        schema: r#"{"type":"object","properties":{"job":{"type":"string"},"node":{"type":"string"}},"required":["job"]}"#,
    },
    Tool {
        name: "azci_watch_github",
        description: "Watches a GitHub Actions run (number and repo, or URL) as a job for azci_wait.",
        schema: r#"{"type":"object","properties":{"run":{"type":"string"},"repo":{"type":"string"}},"required":["run"]}"#,
    },
    Tool {
        name: "azci_credits",
        description: "Shows credit balance, limits and run costs (pay 0) or a pay link for a person.",
        schema: r#"{"type":"object","properties":{"pay":{"type":"number"}},"required":["pay"]}"#,
    },
];

/// The descriptions of the tools, as the client reads them.
#[cfg(test)]
pub fn descriptions() -> Vec<&'static str> {
    TOOLS.iter().map(|tool| tool.description).collect()
}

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
    /// `node` names the machine the job goes to. `json`: the child can print the estimate; an ssh node prints the code only.
    fn start(&self, command: &str, node: Option<&str>, json: bool) -> Result<Value, String>;
    /// `azci VERB CODE --node NODE ...` for a job that is not in the store of this machine, ended when `limit` is over.
    fn on_node(&self, verb: &str, node: &str, code: &str, extra: &[String], limit: Duration) -> Result<Ended, String>;
    /// Starts the watch of a GitHub run: `azci watch-github --json`, which makes one look and answers with one JSON object.
    fn watch(&self, run: &str, repo: Option<&str>) -> Result<Value, String>;
    /// `azci credits ARGS`, ended when `limit` is over.
    fn credits(&self, args: &[String], limit: Duration) -> Result<Ended, String> {
        let _ = (args, limit);
        Err("credits are reached through the azci program".to_string())
    }
}

/// Starts the job with a child of this program: `azci run --json -- <command>`. The child answers on a pipe, so that nothing it
/// prints reaches the stdout of the server, and it is not an agent: it keeps the hint of the session for the agent's own shell.
pub struct Child {
    /// The folder of the store: the answers of a verb on a node are kept here until they are read.
    pub dir: PathBuf,
}

/// What a verb on a node answered.
#[derive(Clone, Debug)]
pub struct Ended {
    /// The exit code of the verb; `None` when the limit ended it.
    pub exit: Option<i32>,
    pub text: String,
}

/// The most bytes of the answer of a verb on a node that are read.
const MOST_ANSWER_BYTES: u64 = 1 << 20;
/// The exit code that `system::run_limited` gives for a verb that the limit ended.
const LIMIT_EXIT: i32 = 124;

/// `azci run` answers when the job has started, and a large checkout takes a while to reach another machine.
const START_WITHIN: Duration = Duration::from_secs(30 * 60);

impl Child {
    /// Runs `azci <args>` and reads the one JSON object it prints. The environment says the caller is not an agent: the hint is for the
    /// shell of the agent, and the hooks of a session are not the business of a tool.
    fn ask(args: &[&str]) -> Result<Value, String> {
        let out = Child::run(args)?;
        serde_json::from_str(&out).map_err(|e| format!("azci printed no answer: {e}"))
    }

    /// Runs `azci <args>` and reads what it prints.
    fn run(args: &[&str]) -> Result<String, String> {
        let me = std::env::current_exe().map_err(|e| format!("this program: {e}"))?;
        let env = Env::WholeOfThePerson { because: "it is azci again, for the same person" };
        Child::answer(Run::new(Program::File(me), args, env, Time::AtMost(START_WITHIN)).variable("AZCI_AGENT", "off"))
    }

    /// Runs it and reads what it prints. The job or the watch that it started goes on after this answer. On Windows both are in one job object with
    /// `azci run`, so they would end together with it.
    fn answer(run: Run) -> Result<String, String> {
        let ran = run.what_it_leaves_may_stay().run().map_err(|e| format!("starting azci: {e}"))?;
        if !ran.went_well() {
            let why: String = ran.err.text().trim().chars().take(400).collect();
            return Err(if why.is_empty() { format!("azci {}", ran.end) } else { why });
        }
        Ok(ran.out.text().into_owned())
    }
}

impl Starter for Child {
    fn start(&self, command: &str, node: Option<&str>, json: bool) -> Result<Value, String> {
        let mut args = vec!["run"];
        if json {
            args.push("--json");
        }
        if let Some(node) = node {
            args.extend(["--node", node]);
        }
        args.extend(["--", command]);
        if json {
            return Child::ask(&args);
        }
        let out = Child::run(&args)?;
        let node = node.unwrap_or("here");
        let code = out.lines().map(str::trim).find(|line| Code::parse(line).is_some()).ok_or_else(|| format!("azci printed no job code: {}", out.trim()))?;
        Ok(serde_json::json!({"id": code, "node": node, "state": "started"}))
    }

    fn on_node(&self, verb: &str, node: &str, code: &str, extra: &[String], limit: Duration) -> Result<Ended, String> {
        let mut args = vec![verb.to_string(), code.to_string(), "--node".to_string(), node.to_string()];
        args.extend(extra.iter().cloned());
        self.limited(&args, limit)
    }

    fn credits(&self, args: &[String], limit: Duration) -> Result<Ended, String> {
        let mut all = vec!["credits".to_string()];
        all.extend(args.iter().cloned());
        self.limited(&all, limit)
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

impl Child {
    /// Runs `azci ARGS` with its output in a file of the store, ended when `limit` is over.
    fn limited(&self, args: &[String], limit: Duration) -> Result<Ended, String> {
        let me = std::env::current_exe().map_err(|e| format!("this program: {e}"))?;
        let file = self.dir.join(format!("mcp-node-{}-{}.out", std::process::id(), now_ms()));
        let out = fs::File::create(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let errors = out.try_clone().map_err(|e| e.to_string())?;
        let mut command = Command::new(me);
        command.args(args).env("AZCI_AGENT", "off").stdin(Stdio::null()).stdout(out).stderr(errors);
        let began = Instant::now();
        let exit = system::run_limited(&mut command, limit, Duration::from_secs(5)).map_err(|e| format!("starting azci: {e}"));
        let mut text = String::new();
        if let Ok(read) = fs::File::open(&file) {
            let _ = read.take(MOST_ANSWER_BYTES).read_to_string(&mut text);
        }
        let _ = fs::remove_file(&file);
        let exit = exit?;
        let over = exit == Some(LIMIT_EXIT) && began.elapsed() >= limit;
        Ok(Ended { exit: if over { None } else { exit }, text })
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
        if let Some(asked) = args.get("network").and_then(Value::as_str).filter(|n| !n.trim().is_empty()) {
            if let Err(why) = crate::mesh::check_selected(asked.trim()) {
                return Reply::Failed(why);
            }
        }
        let (node, json) = match self.target(args.get("node")) {
            Ok(target) => target,
            Err(why) => return Reply::Failed(why),
        };
        match self.starter.start(command, node.as_deref(), json) {
            Ok(estimate) => Reply::Text(started_text(&estimate)),
            Err(why) => Reply::Failed(why),
        }
    }

    /// The node a job goes to, and whether the child can print the estimate of it: an ssh node answers with its code only.
    fn target(&self, value: Option<&Value>) -> Result<(Option<String>, bool), String> {
        let Some(node) = self.node_of(value)? else { return Ok((None, true)) };
        match nodes::pick(&node, nodes::resolve(self.store, &node)?, None)? {
            Resolved::Here => Ok((None, true)),
            Resolved::Ssh(_) => Ok((Some(node), false)),
            _ => Ok((Some(node), true)),
        }
    }

    /// The `node` of a call: the name of a node, or none.
    fn node_of(&self, value: Option<&Value>) -> Result<Option<String>, String> {
        match value {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
            Some(Value::String(text)) if nodes::is_node_name(text.trim()) => Ok(Some(text.trim().to_string())),
            Some(Value::String(text)) => Err(format!("node {text:?} is not a node name: letters, digits, - _ . and at most {} characters\nNext: azci list lists the nodes", nodes::MOST_NODE_NAME)),
            Some(other) => Err(format!("node is the name of a node, a string: {other} is not")),
        }
    }

    /// Where the job is: a job of this machine (a job on a member of the network has its record here), or a job on the ssh node that
    /// `node` names, whose verbs run there.
    fn place(&self, code: Code, node: Option<&str>) -> Result<Place, String> {
        match (self.store.job(code), node) {
            (Ok(job), None) => Ok(Place::Here(job)),
            (Ok(job), Some(want)) => match remote::node_of(&job) {
                Some(have) if have == want => Ok(Place::Here(job)),
                Some(have) => Err(format!("job {} runs on {have}, not on {want}: ask with node {have}", job.code)),
                None if matches!(nodes::resolve(self.store, want), Ok(Resolved::Here)) => Ok(Place::Here(job)),
                None => Err(format!("job {} runs on this machine, not on {want}: ask without node", job.code)),
            },
            (Err(_), Some(node)) => Ok(Place::Node(node.to_string(), code)),
            (Err(why), None) => Err(format!("{why}; a job on an ssh node is found with its node")),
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
        let node = match self.node_of(args.get("node")) {
            Ok(node) => node,
            Err(why) => return Reply::Failed(why),
        };
        let (timeout_s, note) = match whole(args.get("timeout_s")) {
            Ok(None) => (MOST_WAIT_S, None),
            Ok(Some(t)) => {
                let used = t.clamp(1, MOST_WAIT_S);
                (used, (used != t).then(|| format!("timeout_s {t} is taken as {used}: a wait is a second at least and {MOST_WAIT_S} seconds at most")))
            }
            Err(why) => return Reply::Failed(format!("timeout_s: {why}")),
        };
        let (mut jobs, mut away) = (Vec::new(), Vec::new());
        for id in &ids {
            match self.place(*id, node.as_deref()) {
                Ok(Place::Here(job)) => jobs.push(job),
                Ok(Place::Node(node, code)) => away.push((node, code)),
                Err(why) => return Reply::Failed(why),
            }
        }
        let deadline = Instant::now() + Duration::from_secs(timeout_s);
        let mut text = String::new();
        if let ([job], true) = (jobs.as_slice(), timeout_s < agent::LOOK_UNDER.as_secs()) {
            if let Some(guard) = agent::poll_guard(self.store, &self.caller, job, now, Advice::Mcp) {
                return Reply::Text(format!("still_running. {guard}"));
            }
        }
        let mut again: Vec<String> = Vec::new();
        if !jobs.is_empty() {
            let outcome = follow::wait_for(jobs, false, Some(deadline.saturating_duration_since(Instant::now())));
            let running: Vec<Job> = outcome.running;
            let ended = follow::Outcome { ended: outcome.ended, running: Vec::new(), timed_out: false };
            if !ended.ended.is_empty() {
                text.push_str(&follow::answer(self.store, &ended, None, false, follow::Reader::Agent).0);
            }
            if !running.is_empty() && !text.is_empty() {
                text.push('\n');
            }
            for job in &running {
                text.push_str(&format!("still_running: {}\n", agent::running_line(self.store, job, now)));
            }
            again.extend(running.iter().map(|j| format!("\"{}\"", j.code)));
        }
        // the jobs on nodes are waited for in the time that is left, one after the other: a second at least for each
        for (node, code) in &away {
            let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_secs(1));
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            match self.starter.on_node("wait", node, &code.text(), &[], left) {
                Ok(Ended { exit: None, .. }) => {
                    text.push_str(&format!("still_running: job {code} on {node}\n"));
                    again.push(format!("\"{code}\""));
                }
                Ok(Ended { exit: Some(exit), text: said }) => {
                    text.push_str(&as_data::lines(OF_A_NODE, &said));
                    text.push_str(&format!("\njob {code} on {node} ended with exit code {exit}\n"));
                }
                Err(why) => return Reply::Failed(why),
            }
        }
        if !again.is_empty() {
            let more = if away.is_empty() { String::new() } else { format!(" and node {}", away[0].0) };
            text.push_str(&format!("Call azci_wait again with jobs [{}]{more}.", again.join(", ")));
        }
        if let Some(note) = note {
            text.push_str(&format!("\n{note}"));
        }
        Reply::Text(text)
    }

    fn log(&self, args: &Value) -> Reply {
        let id = match code(args.get("job")) {
            Ok(Some(id)) => id,
            Ok(None) => return Reply::Failed("azci_logs needs job: the code of a job, like \"abc-defg-hij\"".to_string()),
            Err(why) => return Reply::Failed(format!("job: {why}")),
        };
        let node = match self.node_of(args.get("node")) {
            Ok(node) => node,
            Err(why) => return Reply::Failed(why),
        };
        let step = match whole(args.get("step")) {
            Ok(step) => step,
            Err(why) => return Reply::Failed(format!("step: {why}")),
        };
        let place = match self.place(id, node.as_deref()) {
            Ok(place) => place,
            Err(why) => return Reply::Failed(why),
        };
        let (job, number) = match place {
            Place::Here(job) => {
                let number = job.code;
                (job, number)
            }
            Place::Node(node, number) => return self.log_on(&node, number, step, args.get("tail")),
        };
        let (tail, note) = match whole(args.get("tail")) {
            Ok(None) => (DEFAULT_TAIL, None),
            Ok(Some(t)) => {
                let used = t.clamp(1, MOST_TAIL);
                (used, (used != t).then(|| format!("tail {t} is taken as {used}: the whole log is read from the file")))
            }
            Err(why) => return Reply::Failed(format!("tail: {why}")),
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
        // a log that is asked for stays past its time, and one that left this folder comes back
        source.pin();
        if let Err(why) = crate::log_keep::bring_back(&self.store, &source) {
            return Reply::Failed(why);
        }
        let path = source.log_path();
        let lines = count_lines(&path);
        let text = source.log_tail(tail as usize);
        let mut out = match lines {
            Some(0) => return Reply::Text("the log is empty".to_string()),
            Some(n) if n as u64 > tail => format!("the last {tail} of {n} lines. The whole log: azci logs {}, or the file {}\n", source.code, path.display()),
            None => format!("the last {tail} lines of a long log. The whole log: azci logs {}, or the file {}\n", source.code, path.display()),
            Some(_) => String::new(),
        };
        out.push_str(&as_data::lines(OF_THE_JOB, &text));
        if let Some(note) = note {
            out.push_str(&format!("\n{note}"));
        }
        Reply::Text(out)
    }

    fn cancel(&self, args: &Value) -> Reply {
        let id = match code(args.get("job")) {
            Ok(Some(id)) => id,
            Ok(None) => return Reply::Failed("azci_cancel needs job: the code of a job, like \"abc-defg-hij\"".to_string()),
            Err(why) => return Reply::Failed(format!("job: {why}")),
        };
        let node = match self.node_of(args.get("node")) {
            Ok(node) => node,
            Err(why) => return Reply::Failed(why),
        };
        let job = match self.place(id, node.as_deref()) {
            Ok(Place::Here(job)) => job,
            Ok(Place::Node(node, number)) => {
                return match self.starter.on_node("cancel", &node, &number.text(), &[], ON_NODE_LIMIT) {
                    Ok(Ended { exit: Some(0), text }) => Reply::Text(format!("job {number} on {node}: {}", text.trim())),
                    Ok(Ended { text, .. }) => Reply::Failed(text.trim().to_string()),
                    Err(why) => Reply::Failed(why),
                };
            }
            Err(why) => return Reply::Failed(why),
        };
        let number = job.code;
        match runner::cancel(&job) {
            Ok(state) => Reply::Text(format!("job {number}: {}", state.describe())),
            Err(why) => Reply::Failed(why),
        }
    }

    /// The end of the log of a job on a node: the verb runs there, and what it prints is the answer.
    fn log_on(&self, node: &str, number: Code, step: Option<u64>, tail: Option<&Value>) -> Reply {
        if step.is_some() {
            return Reply::Failed(format!("step: the log of one step is read from a job of this machine; azci logs {number} --node {node} --tail N gives the end of the whole log"));
        }
        let tail = match whole(tail) {
            Ok(None) => DEFAULT_TAIL,
            Ok(Some(t)) => t.clamp(1, MOST_TAIL),
            Err(why) => return Reply::Failed(format!("tail: {why}")),
        };
        match self.starter.on_node("logs", node, &number.text(), &["--tail".to_string(), tail.to_string()], ON_NODE_LIMIT) {
            Ok(Ended { exit: Some(0), text }) if text.trim().is_empty() => Reply::Text("the log is empty".to_string()),
            Ok(Ended { exit: Some(0), text }) => Reply::Text(format!("the last {tail} lines of {number} on {node}. The whole log: azci logs {number} --node {node}\n{}", as_data::lines(OF_THE_JOB, &text))),
            Ok(Ended { exit: None, .. }) => Reply::Failed(format!("{node} did not answer in {} seconds", ON_NODE_LIMIT.as_secs())),
            Ok(Ended { text, .. }) => Reply::Failed(text.trim().to_string()),
            Err(why) => Reply::Failed(why),
        }
    }
}

impl Server<'_> {
    /// `azci_credits`: `pay` 0 shows the balance, the limits and the latest run costs; an amount starts a top-up and gives its
    /// payment link, which a person opens. Raising a limit is a person's step at a terminal and has no tool.
    fn credits(&self, args: &Value) -> Reply {
        let Some(pay) = args.get("pay").and_then(Value::as_f64) else {
            return Reply::Failed("azci_credits needs pay: 0 shows the balance, an amount like 20 gives a payment link".to_string());
        };
        if !pay.is_finite() || pay < 0.0 || pay > 100_000.0 {
            return Reply::Failed(format!("pay is 0, or an amount from 1 to 100000; {pay} is outside"));
        }
        let words: Vec<String> = if pay == 0.0 {
            Vec::new()
        } else {
            ["topup".to_string(), format!("{pay:.2}"), "--wait".to_string(), "1s".to_string()].to_vec()
        };
        match self.starter.credits(&words, CREDITS_LIMIT) {
            Ok(Ended { exit: Some(0), text }) => Reply::Text(text.trim_end().to_string()),
            Ok(Ended { exit: Some(code), text }) if i32::from(follow::STILL_RUNNING) == code => {
                Reply::Text(format!("{}\nnext: a person pays at the link; then azci_credits with pay 0", text.trim_end()))
            }
            Ok(Ended { exit: None, .. }) => Reply::Failed(format!("azci credits took over {} seconds", CREDITS_LIMIT.as_secs())),
            Ok(Ended { text, .. }) => Reply::Failed(text.trim().to_string()),
            Err(why) => Reply::Failed(why),
        }
    }
}

/// The longest `azci credits` of a tool call: one request, or a top-up that waits one second.
const CREDITS_LIMIT: Duration = Duration::from_secs(45);

impl Handler for Server<'_> {
    fn call(&self, tool: &str, args: &Value, now: u64) -> Reply {
        match tool {
            "azci_run" => self.run(args),
            "azci_wait" => self.wait(args, now),
            "azci_logs" => self.log(args),
            "azci_watch_github" => self.watch(args),
            "azci_credits" => self.credits(args),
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

/// Where a job is: in the store of this machine, or on a node whose verbs read it.
enum Place {
    Here(Job),
    Node(String, Code),
}

/// The longest a verb on a node takes before it is ended: the node did not answer.
const ON_NODE_LIMIT: Duration = Duration::from_secs(30);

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

pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    match args {
        [] => {
            let child = Child { dir: store.root.clone() };
            let server = Server::new(store, &child);
            let stdin = io::stdin();
            server.serve(&mut stdin.lock(), &mut io::stdout().lock()).map_err(|e| format!("mcp: {e}"))?;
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
