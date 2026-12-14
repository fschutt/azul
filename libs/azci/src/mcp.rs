//! `azci mcp`: the tools of azci for an agent, over stdin and stdout (the Model Context Protocol, JSON-RPC 2.0, one message a line).
//! It has no window and no dependency of its own: the messages are written by hand with serde_json.
//!
//! The descriptions of the tools are input tokens on every request of the session, so there are four, of one sentence each, and
//! a test keeps the whole list under 400 tokens. A big answer is never put into a message: it is a path and the command that reads it.
//! The server writes nothing to stdout but answers; a job it starts is started by a child of this program, whose output is read here.
//!
//! Watching a GitHub run is NOT available yet. There is no tool for it, and the text the server gives a client says so, so that an
//! agent does not look for one.

use std::{
    fs,
    io::{self, BufRead, Read, Write},
    process::{Command, Stdio},
    time::Duration,
};

use serde_json::{json, Value};

use crate::{
    agent::{self, Advice, Caller},
    follow,
    job::{now_ms, Job, Store},
    runner,
};

/// The versions of the protocol this server speaks, the newest first. A client that asks for another one is given the first.
static VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// More than this in one message is skipped with an error: nothing here is read into memory without a limit.
const MOST_MESSAGE_BYTES: usize = 1 << 20;
/// The text of one answer is cut here, with a line that says where the rest is.
const MOST_TEXT_BYTES: usize = 8000;
/// The longest wait of one `azci_wait`: a tool call of the client has a timeout of its own.
pub const MOST_WAIT_S: u64 = 540;
/// The lines of a log `azci_log` gives when it is not asked for another number, and the most it gives.
const DEFAULT_TAIL: u64 = 40;
const MOST_TAIL: u64 = 200;
/// The longest command a job is started with.
const MOST_COMMAND_BYTES: usize = 20_000;
/// A log of more than this is not counted line by line.
const MOST_COUNTED_LOG: u64 = 64 << 20;
/// The tools of azci together with the sentences of the server stay under this many tokens (bytes / 4, model output).
pub const TOKEN_BUDGET: usize = 400;

/// What the client is told about the server. It says what is not built, so that no agent looks for it.
pub const INSTRUCTIONS: &str = "AzCI runs commands as background jobs: start one with azci_run, call azci_wait once, do not poll. Watching a GitHub run is NOT available yet: there is no tool for it, do not look for one.";

struct Tool {
    name: &'static str,
    description: &'static str,
    schema: &'static str,
}

static TOOLS: [Tool; 4] = [
    Tool {
        name: "azci_run",
        description: "Starts a shell command as a background job and returns its number and an estimate at once.",
        schema: r#"{"type":"object","properties":{"command":{"type":"string"}},"required":["command"]}"#,
    },
    Tool {
        name: "azci_wait",
        description: "Waits up to timeout_s (at most 540) for the jobs to end and answers once, or says still_running with the estimated end and you call it again.",
        schema: r#"{"type":"object","properties":{"jobs":{"type":"array","items":{"type":"integer"}},"timeout_s":{"type":"integer"}},"required":["jobs"]}"#,
    },
    Tool {
        name: "azci_log",
        description: "Gives the last lines of a job's log (tail, 40 by default), or of one step of a workflow job; a longer log is a path and a command.",
        schema: r#"{"type":"object","properties":{"job":{"type":"integer"},"step":{"type":"integer"},"tail":{"type":"integer"}},"required":["job"]}"#,
    },
    Tool {
        name: "azci_cancel",
        description: "Stops a job.",
        schema: r#"{"type":"object","properties":{"job":{"type":"integer"}},"required":["job"]}"#,
    },
];

/// The `tools` of a `tools/list` answer.
fn tools_json() -> Value {
    Value::Array(
        TOOLS
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "inputSchema": serde_json::from_str::<Value>(t.schema).unwrap_or(Value::Null)}))
            .collect(),
    )
}

/// What the tools and the sentences of the server cost a session in every request: bytes / 4. Model output, not a count of a tokenizer.
pub fn tokens() -> usize {
    (tools_json().to_string().len() + INSTRUCTIONS.len()) / 4
}

/// Starts a job. The server asks it for the command, and the answer is the estimate `azci run --json` prints.
pub trait Starter {
    fn start(&self, command: &str) -> Result<Value, String>;
}

/// Starts the job with a child of this program: `azci run --json -- <command>`. The child answers on a pipe, so that nothing it
/// prints reaches the stdout of the server, and it is not an agent: it keeps the hint of the session for the agent's own shell.
pub struct Child;

impl Starter for Child {
    fn start(&self, command: &str) -> Result<Value, String> {
        let me = std::env::current_exe().map_err(|e| format!("this program: {e}"))?;
        let out = Command::new(me)
            .args(["run", "--json", "--", command])
            .env("AZCI_AGENT", "off")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("starting the job: {e}"))?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            let why: String = why.trim().chars().take(400).collect();
            return Err(if why.is_empty() { format!("azci run ended with {}", out.status) } else { why });
        }
        serde_json::from_slice(&out.stdout).map_err(|e| format!("azci run printed no estimate: {e}"))
    }
}

/// What a tool says: text, and whether it is an error of the tool (a job that failed is no error of the tool).
enum Reply {
    Text(String),
    Failed(String),
}

/// A JSON-RPC error: its code and message.
type Rpc = (i64, String);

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
        loop {
            let answer = match read_line_capped(input, MOST_MESSAGE_BYTES)? {
                Line::Eof => return Ok(()),
                Line::TooLong => Some(error_line(&Value::Null, -32600, &format!("a message is {MOST_MESSAGE_BYTES} bytes at most: it was skipped"))),
                Line::Message(text) if text.trim().is_empty() => None,
                Line::Message(text) => self.handle(&text, now_ms()),
            };
            if let Some(line) = answer {
                writeln!(output, "{line}")?;
                output.flush()?;
            }
        }
    }

    /// The answer to one message, or none when it is a notification.
    pub fn handle(&self, text: &str, now: u64) -> Option<String> {
        let value: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => return Some(error_line(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        let Some(request) = value.as_object() else {
            return Some(error_line(&Value::Null, -32600, "a request is a JSON object"));
        };
        let id = request.get("id").cloned();
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            // an answer of the client to a request of ours (there is none), or a message that is none
            return if request.contains_key("result") || request.contains_key("error") { None } else { id.map(|id| error_line(&id, -32600, "a request has a method")) };
        };
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        let outcome: Result<Value, Rpc> = match method {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools_json() })),
            "tools/call" => self.call(&params, now),
            m if m.starts_with("notifications/") => return None,
            other => Err((-32601, format!("no method {other}"))),
        };
        let id = id?;
        Some(match outcome {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string(),
            Err((code, message)) => error_line(&id, code, &message),
        })
    }

    fn initialize(&self, params: &Value) -> Value {
        let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
        let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "azci", "version": env!("CARGO_PKG_VERSION")},
            "instructions": INSTRUCTIONS,
        })
    }

    fn call(&self, params: &Value, now: u64) -> Result<Value, Rpc> {
        let name = params.get("name").and_then(Value::as_str).ok_or((-32602, "tools/call needs the name of a tool".to_string()))?;
        if !TOOLS.iter().any(|t| t.name == name) {
            return Err((-32602, format!("no tool {name}")));
        }
        let none = json!({});
        let args = params.get("arguments").filter(|a| a.is_object()).unwrap_or(&none);
        let reply = match name {
            "azci_run" => self.run(args),
            "azci_wait" => self.wait(args, now),
            "azci_log" => self.log(args),
            _ => self.cancel(args),
        };
        let (text, is_error) = match reply {
            Reply::Text(t) => (t, false),
            Reply::Failed(t) => (t, true),
        };
        Ok(json!({"content": [{"type": "text", "text": cut(&text)}], "isError": is_error}))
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

    fn wait(&self, args: &Value, now: u64) -> Reply {
        let ids = match numbers(args.get("jobs")) {
            Ok(ids) if !ids.is_empty() => ids,
            Ok(_) => return Reply::Failed("azci_wait needs jobs: the numbers of the jobs".to_string()),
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
            let ids: Vec<String> = running.iter().map(|j| j.number.to_string()).collect();
            text.push_str(&format!("Call azci_wait again with jobs [{}].", ids.join(", ")));
        }
        if let Some(note) = note {
            text.push_str(&format!("\n{note}"));
        }
        Reply::Text(text)
    }

    fn log(&self, args: &Value) -> Reply {
        let number = match whole(args.get("job")) {
            Ok(Some(n)) => n,
            Ok(None) => return Reply::Failed("azci_log needs job: the number of a job".to_string()),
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
            Some(n) if n as u64 > tail => format!("the last {tail} of {n} lines. The whole log: azci log {}, or the file {}\n", source.number, path.display()),
            None => format!("the last {tail} lines of a long log. The whole log: azci log {}, or the file {}\n", source.number, path.display()),
            Some(_) => String::new(),
        };
        out.push_str(text.trim_end());
        if let Some(note) = note {
            out.push_str(&format!("\n{note}"));
        }
        Reply::Text(out)
    }

    fn cancel(&self, args: &Value) -> Reply {
        let number = match whole(args.get("job")) {
            Ok(Some(n)) => n,
            Ok(None) => return Reply::Failed("azci_cancel needs job: the number of a job".to_string()),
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

// ---------------------------------------------------------------------------------------------------------------
// the text of the answers

/// Three lines: the job, the estimate, what to call next.
fn started_text(estimate: &Value) -> String {
    let id = estimate.get("id").and_then(Value::as_u64).unwrap_or(0);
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
    format!("job {id} {state} on {node}{queue}.\n{eta}\nnext: azci_wait with jobs [{id}]")
}

/// A text of more than [`MOST_TEXT_BYTES`] is cut at a character, with the line that says so.
fn cut(text: &str) -> String {
    if text.len() <= MOST_TEXT_BYTES {
        return text.to_string();
    }
    let mut end = MOST_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... cut at {MOST_TEXT_BYTES} bytes: azci_log gives the end of a log, `azci log <job>` the whole of it", &text[..end])
}

fn error_line(id: &Value, code: i64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

/// A whole number from a JSON value that may be missing.
fn whole(value: Option<&Value>) -> Result<Option<u64>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("{v} is not a whole number of 0 or more")),
    }
}

/// A list of whole numbers.
fn numbers(value: Option<&Value>) -> Result<Vec<u64>, String> {
    let Some(Value::Array(items)) = value else {
        return Err("a list of job numbers".to_string());
    };
    let mut out = Vec::new();
    for item in items {
        let n = item.as_u64().ok_or_else(|| format!("{item} is not a job number"))?;
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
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
// the lines of the input

enum Line {
    Eof,
    Message(String),
    TooLong,
}

/// One line of `input`, without reading more than `most` bytes of it into memory: a longer line is read to its end and dropped.
fn read_line_capped(input: &mut dyn BufRead, most: usize) -> io::Result<Line> {
    let mut buf: Vec<u8> = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok(match (too_long, buf.is_empty()) {
                (true, _) => Line::TooLong,
                (false, true) => Line::Eof,
                (false, false) => Line::Message(String::from_utf8_lossy(&buf).into_owned()),
            });
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let take = end.unwrap_or(chunk.len());
        if !too_long {
            if buf.len() + take > most {
                too_long = true;
                buf = Vec::new();
            } else {
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        input.consume(end.map_or(take, |at| at + 1));
        if end.is_some() {
            if too_long {
                return Ok(Line::TooLong);
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(Line::Message(String::from_utf8_lossy(&buf).into_owned()));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the command

const USAGE: &str = "usage: azci mcp [--tools]";

const HELP: &str = "usage: azci mcp [--tools]

Speaks the Model Context Protocol on stdin and stdout, for an agent that starts it: the tools azci_run, azci_wait, azci_log and
azci_cancel. It has no window. Register it with Claude Code: claude mcp add azci -- azci mcp
Watching a GitHub run is NOT available yet: there is no tool for it.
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
            for tool in &TOOLS {
                crate::say(&format!("{}: {}", tool.name, tool.description));
            }
            crate::say(INSTRUCTIONS);
            crate::say(&format!("about {} tokens in every request of a session (bytes / 4: model output; the budget is {TOKEN_BUDGET})", tokens()));
            Ok(0)
        }
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "mcp_test.rs"]
mod tests;
