//! The CLI door: the user's own `gh` / `glab` as an [`ApiTransport`].
//!
//! The CLI keeps the credential. This process runs `gh api --include ...` (or `glab api`), sends
//! a body on stdin and reads the status, headers and body the CLI prints. No token is ever
//! on a command line, in an environment variable we set, or in our memory.
//!
//! One function starts a child: [`ProcessSpawner::run`]. A [`Spawner`] seam stands in for it in
//! the tests. Every child: stdin closed after the body (it never waits for input), prompts and
//! update notices switched off by the environment, stdout and stderr capped, a time limit, a
//! cancel flag, and no shell (the arguments are a list built from validated parts).
//!
//! Desktop only. A phone cannot start a program: [`DoorProblem::Unavailable`].

use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    error::{DoorProblem, ForgeError},
    limits::{cap_text, CLI_TIMEOUT_SECS, MAX_CLI_STDERR, MAX_CLI_STDOUT, MAX_HEADERS, MAX_MESSAGE_LEN},
    transport::{valid_host, ApiMethod, ApiReply, ApiRequest, ApiTransport, TransportKind},
};

/// Which CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliTool {
    Gh,
    Glab,
}

/// What `gh` is told so it never waits and never prints a notice (names read in
/// `gh help environment`, VERIFIED with gh 2.103.3).
static GH_ENV: [(&str, &str); 5] = [
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1"),
    ("GH_SPINNER_DISABLED", "1"),
    ("NO_COLOR", "1"),
];

/// The same for `glab`. NOT VERIFIED: glab is not installed on the development machine, so these
/// names are from its documentation as remembered; harmless if a name is unknown to it.
static GLAB_ENV: [(&str, &str); 3] = [
    ("NO_PROMPT", "1"),
    ("NO_COLOR", "1"),
    ("GLAB_CHECK_UPDATE", "false"),
];

impl CliTool {
    /// The program name searched on the path.
    #[must_use]
    pub const fn program(self) -> &'static str {
        match self {
            CliTool::Gh => "gh",
            CliTool::Glab => "glab",
        }
    }

    /// The environment every child of this tool gets.
    #[must_use]
    pub fn env(self) -> Vec<(String, String)> {
        let table: &[(&str, &str)] = match self {
            CliTool::Gh => &GH_ENV,
            CliTool::Glab => &GLAB_ENV,
        };
        table
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    /// The oldest version we use. gh 2.40 has the several-account `auth status` and
    /// `auth switch`; glab's number is not researched (1.0.0 means "any").
    #[must_use]
    pub const fn min_version(self) -> (u32, u32, u32) {
        match self {
            CliTool::Gh => (2, 40, 0),
            CliTool::Glab => (1, 0, 0),
        }
    }
}

/// One child to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliJob {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// What goes to its stdin before it is closed.
    pub stdin: Vec<u8>,
    pub timeout: Duration,
    pub max_stdout: usize,
    pub max_stderr: usize,
}

/// What a child did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliOutput {
    /// The exit code; `None` when it was stopped by a signal or by us.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// More than `max_stdout` bytes came; the child was stopped.
    pub stdout_truncated: bool,
    pub timed_out: bool,
}

/// Why a child did not run to an end we can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnError {
    NotFound,
    Cancelled,
    Failed(String),
}

/// Runs a [`CliJob`]. Blocking.
pub trait Spawner: Send + Sync {
    /// Runs the job and waits for it.
    ///
    /// # Errors
    ///
    /// The program is missing, the caller cancelled, or the system refused.
    fn run(&self, job: &CliJob) -> Result<CliOutput, SpawnError>;
}

/// The real thing: `std::process`, with threads that feed stdin and drain stdout and stderr.
#[derive(Debug, Clone, Default)]
pub struct ProcessSpawner {
    cancel: Option<Arc<AtomicBool>>,
}

impl ProcessSpawner {
    /// A spawner that stops its child when `cancel` is set.
    #[must_use]
    pub fn with_cancel(cancel: Arc<AtomicBool>) -> Self {
        ProcessSpawner {
            cancel: Some(cancel),
        }
    }
}

/// Keeps at most `max` bytes of what `reader` gives and drains the rest (so the child never
/// blocks on a full pipe). Sets `overflow` when more than `max` came.
fn read_capped<R: Read>(reader: Option<R>, max: usize, overflow: &AtomicBool) -> Vec<u8> {
    let mut kept = Vec::new();
    let Some(mut reader) = reader else {
        return kept;
    };
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = max.saturating_sub(kept.len());
                if n > room {
                    overflow.store(true, Ordering::Relaxed);
                }
                kept.extend_from_slice(buf.get(..n.min(room)).unwrap_or_default());
            }
        }
    }
    kept
}

impl Spawner for ProcessSpawner {
    fn run(&self, job: &CliJob) -> Result<CliOutput, SpawnError> {
        let mut command = Command::new(&job.program);
        command
            .args(&job.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in &job.env {
            command.env(name, value);
        }
        let mut child = azlin_start_mode::no_console_window(&mut command).spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                SpawnError::NotFound
            } else {
                SpawnError::Failed(e.to_string())
            }
        })?;
        // The body goes in on its own thread (a big body must not block the draining), and the
        // pipe is closed when the thread ends: the child sees the end of its input.
        let stdin = child.stdin.take();
        let body = job.stdin.clone();
        let writer = thread::spawn(move || {
            if let Some(mut pipe) = stdin {
                let _ = pipe.write_all(&body);
            }
        });
        let overflow = Arc::new(AtomicBool::new(false));
        let stdout_pipe = child.stdout.take();
        let stdout_flag = Arc::clone(&overflow);
        let max_out = job.max_stdout;
        let out_reader = thread::spawn(move || read_capped(stdout_pipe, max_out, &stdout_flag));
        let stderr_pipe = child.stderr.take();
        let stderr_flag = Arc::new(AtomicBool::new(false));
        let max_err = job.max_stderr;
        let err_reader = thread::spawn(move || read_capped(stderr_pipe, max_err, &stderr_flag));

        let started = Instant::now();
        let mut timed_out = false;
        let mut cancelled = false;
        let mut failure: Option<String> = None;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {}
                Err(e) => {
                    failure = Some(e.to_string());
                    let _ = child.kill();
                    break child.wait().ok();
                }
            }
            let cancel_set = self
                .cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed));
            if cancel_set {
                cancelled = true;
                let _ = child.kill();
                break child.wait().ok();
            }
            if overflow.load(Ordering::Relaxed) || started.elapsed() >= job.timeout {
                timed_out = !overflow.load(Ordering::Relaxed);
                let _ = child.kill();
                break child.wait().ok();
            }
            thread::sleep(Duration::from_millis(10));
        };
        let _ = writer.join();
        let stdout = out_reader.join().unwrap_or_default();
        let stderr = err_reader.join().unwrap_or_default();
        if cancelled {
            return Err(SpawnError::Cancelled);
        }
        if let Some(why) = failure {
            return Err(SpawnError::Failed(why));
        }
        Ok(CliOutput {
            code: status.and_then(|s| s.code()),
            stdout,
            stderr,
            stdout_truncated: overflow.load(Ordering::Relaxed),
            timed_out,
        })
    }
}

/// The CLI door to one host.
pub struct CliTransport {
    tool: CliTool,
    host: String,
    program: String,
    spawner: Arc<dyn Spawner>,
    timeout: Duration,
}

impl std::fmt::Debug for CliTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CliTransport")
            .field("tool", &self.tool)
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

impl CliTransport {
    /// A door through `tool` to `host`, starting children with `spawner`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a host that is no plausible name: it goes onto a command line.
    pub fn new(tool: CliTool, host: &str, spawner: Arc<dyn Spawner>) -> Result<Self, ForgeError> {
        if !valid_host(host) {
            return Err(ForgeError::Limit(String::from(
                "the host is no plausible name (letters, digits, - and . only)",
            )));
        }
        Ok(CliTransport {
            tool,
            host: host.to_string(),
            program: tool.program().to_string(),
            spawner,
            timeout: Duration::from_secs(CLI_TIMEOUT_SECS),
        })
    }

    /// Runs `program` (a full path) instead of the name on the path.
    #[must_use]
    pub fn with_program(mut self, program: &str) -> Self {
        self.program = program.to_string();
        self
    }

    /// The child for `request`: `api --include --hostname H -X M [-H h]... [--input -] path`.
    #[must_use]
    pub fn job_for(&self, request: &ApiRequest) -> CliJob {
        let mut args: Vec<String> = vec![
            String::from("api"),
            String::from("--include"),
            String::from("--hostname"),
            self.host.clone(),
            String::from("-X"),
            request.method.as_str().to_string(),
        ];
        for (name, value) in &request.headers {
            args.push(String::from("-H"));
            args.push(format!("{name}: {value}"));
        }
        let body = request.body.clone().unwrap_or_default();
        if request.body.is_some() {
            args.push(String::from("--input"));
            args.push(String::from("-"));
            if request.method != ApiMethod::Get {
                args.push(String::from("-H"));
                args.push(String::from("Content-Type: application/json"));
            }
        }
        args.push(request.path.trim_start_matches('/').to_string());
        CliJob {
            program: self.program.clone(),
            args,
            env: self.tool.env(),
            stdin: body,
            // A block of a file on a slow line takes longer than a document.
            timeout: match request.size {
                crate::transport::ReplySize::Part { .. } => self.timeout * 5,
                _ => self.timeout,
            },
            max_stdout: MAX_CLI_STDOUT,
            max_stderr: MAX_CLI_STDERR,
        }
    }
}

impl ApiTransport for CliTransport {
    fn kind(&self) -> TransportKind {
        TransportKind::Cli
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        request.validate()?;
        let job = self.job_for(request);
        let out = self.spawner.run(&job).map_err(|e| match e {
            SpawnError::NotFound => ForgeError::DoorClosed(DoorProblem::NotInstalled),
            SpawnError::Cancelled => ForgeError::Cancelled,
            SpawnError::Failed(why) => ForgeError::Transport(cap_text(&why, MAX_MESSAGE_LEN).0),
        })?;
        if out.timed_out {
            return Err(ForgeError::Transport(String::from(
                "the CLI did not answer in time",
            )));
        }
        if out.stdout_truncated {
            return Err(ForgeError::Limit(String::from(
                "the CLI's answer is bigger than the cap",
            )));
        }
        match parse_include(&out.stdout) {
            Some(reply) => Ok(reply),
            None => Err(failure_of(&out)),
        }
    }
}

/// The status, headers and body of `gh api --include`: a status line (`HTTP/2.0 200 OK`), header
/// lines, an empty line, the body. `None` when the output does not start with a status line (the
/// CLI failed before it sent a request).
#[must_use]
pub fn parse_include(bytes: &[u8]) -> Option<ApiReply> {
    let (head, body) = split_head(bytes);
    let head = String::from_utf8_lossy(head);
    let mut lines = head.lines();
    let status_line = lines.next()?;
    let rest = status_line.strip_prefix("HTTP/")?;
    let status: u16 = rest.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .take(MAX_HEADERS)
        .filter_map(|line| line.split_once(':'))
        .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
        .collect();
    Some(ApiReply {
        status,
        headers,
        body: body.to_vec(),
    })
}

/// The head and the body: split at the first empty line (`\r\n\r\n` or `\n\n`). Without an empty
/// line the whole text is the head.
fn split_head(bytes: &[u8]) -> (&[u8], &[u8]) {
    let crlf = bytes.windows(4).position(|w| w == b"\r\n\r\n");
    let lf = bytes.windows(2).position(|w| w == b"\n\n");
    let (at, len) = match (crlf, lf) {
        (Some(a), Some(b)) if a < b => (a, 4),
        (Some(a), None) => (a, 4),
        (_, Some(b)) => (b, 2),
        (None, None) => return (bytes, &[]),
    };
    (
        bytes.get(..at).unwrap_or_default(),
        bytes.get(at + len..).unwrap_or_default(),
    )
}

/// Why the CLI printed no status line: its stderr says which door problem it is.
fn failure_of(out: &CliOutput) -> ForgeError {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let lower = stderr.to_ascii_lowercase();
    let problem = if lower.contains("auth login")
        || lower.contains("not logged in")
        || lower.contains("not logged into")
        || lower.contains("no oauth token")
    {
        DoorProblem::NotSignedIn
    } else if lower.contains("http 401")
        || lower.contains("401 unauthorized")
        || lower.contains("bad credentials")
        || (lower.contains("token") && lower.contains("invalid"))
    {
        DoorProblem::LoginRejected
    } else if lower.contains("unknown flag") || lower.contains("unknown command") {
        DoorProblem::TooOld {
            found: String::new(),
        }
    } else if lower.contains("prompt")
        || lower.contains("interactive")
        || lower.contains("not a terminal")
    {
        DoorProblem::WantedInput
    } else {
        DoorProblem::Failed(cap_text(stderr.trim(), MAX_MESSAGE_LEN).0)
    };
    ForgeError::DoorClosed(problem)
}

/// The three numbers of the first version-looking word (`gh version 2.103.3 (2026-10-26)`).
#[must_use]
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    for word in text.split_whitespace() {
        let word = word.trim_start_matches('v');
        let mut parts = word.split('.');
        let (Some(a), Some(b), Some(c)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        // `3-beta` and `3+build`: the number is what comes before the first non-digit.
        let digits = |s: &str| -> Option<u32> {
            let end = s.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(s.len());
            s.get(..end)?.parse().ok()
        };
        if let (Some(a), Some(b), Some(c)) = (digits(a), digits(b), digits(c)) {
            return Some((a, b, c));
        }
    }
    None
}

/// One signed-in account a CLI knows for a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliAccount {
    pub host: String,
    pub login: String,
    /// The CLI's active account for that host (the one `gh api` uses).
    pub active: bool,
    /// The CLI says the stored login works.
    pub ok: bool,
}

/// The accounts in the text of `gh auth status` (stdout and stderr together):
/// `Logged in to github.com account NAME (path)` or `Failed to log in to HOST account NAME`,
/// each followed by `- Active account: true|false`. VERIFIED against gh 2.103.3 for the
/// signed-in form; the failure form is from memory.
#[must_use]
pub fn parse_gh_status(text: &str) -> Vec<CliAccount> {
    let mut accounts: Vec<CliAccount> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let found = line
            .split_once("Logged in to ")
            .map(|(_, rest)| (true, rest))
            .or_else(|| {
                line.split_once("Failed to log in to ")
                    .map(|(_, rest)| (false, rest))
            });
        if let Some((ok, rest)) = found {
            if let Some((host, after)) = rest.split_once(" account ") {
                if let Some(login) = after.split_whitespace().next() {
                    accounts.push(CliAccount {
                        host: host.trim().to_string(),
                        login: login.to_string(),
                        active: false,
                        ok,
                    });
                }
            }
            continue;
        }
        if let Some(value) = line.split_once("Active account:").map(|(_, v)| v.trim()) {
            if let Some(last) = accounts.last_mut() {
                last.active = value.eq_ignore_ascii_case("true");
            }
        }
    }
    accounts
}

/// The accounts in the text of `glab auth status` (stdout and stderr together). glab keeps one
/// login per host, so the one it shows is the active one.
///
/// ```text
/// gitlab.com
///   ✓ Logged in to gitlab.com as NAME (/home/u/.config/glab-cli/config.yml)
///   ✓ Token found: ****
/// ```
///
/// A token the host refuses shows as `x gitlab.com: API call failed: GET .../user: 401 ...` with no
/// name. FROM GLAB'S DOCUMENTATION AND SOURCE AS REMEMBERED, NOT VERIFIED: glab is not installed on the
/// development machine. The stand-in tests keep this shape; a real glab may differ, and then only
/// the tests and this function change.
#[must_use]
pub fn parse_glab_status(text: &str) -> Vec<CliAccount> {
    let mut accounts: Vec<CliAccount> = Vec::new();
    let mut host = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        // The host heads its block: one word, no spaces, no mark.
        if !raw.starts_with(char::is_whitespace)
            && !line.is_empty()
            && !line.contains(char::is_whitespace)
        {
            host = line.to_string();
            continue;
        }
        let line = line.trim_start_matches(|c: char| !c.is_ascii_alphanumeric()).trim_start();
        if let Some(rest) = line.strip_prefix("Logged in to ") {
            if let Some((at, after)) = rest.split_once(" as ") {
                if let Some(login) = after.split_whitespace().next() {
                    accounts.push(CliAccount {
                        host: at.trim().to_string(),
                        login: login.to_string(),
                        active: true,
                        ok: true,
                    });
                }
            }
        } else if line.contains("API call failed") || line.starts_with("Invalid token") {
            let failed_host = line
                .split_once(": API call failed")
                .and_then(|(h, _)| h.split_whitespace().last())
                .map_or_else(|| host.clone(), str::to_string);
            if !failed_host.is_empty() && !accounts.iter().any(|a| a.host == failed_host) {
                accounts.push(CliAccount {
                    host: failed_host,
                    login: String::new(),
                    active: true,
                    ok: false,
                });
            }
        }
    }
    accounts
}

/// What a probe of a CLI found for one host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliLogin {
    pub version: (u32, u32, u32),
    /// Every account the CLI has for the host.
    pub accounts: Vec<CliAccount>,
}

impl CliLogin {
    /// The active account of the host.
    #[must_use]
    pub fn active(&self) -> Option<&CliAccount> {
        self.accounts.iter().find(|a| a.active)
    }
}

/// Probes `tool` for `host`: is it installed, new enough, signed in; and, when `want_login` is
/// given, is that account the active one (the CLI serves the active account only).
///
/// # Errors
///
/// The [`DoorProblem`] that closes the door.
pub fn probe(
    spawner: &dyn Spawner,
    tool: CliTool,
    program: &str,
    host: &str,
    want_login: Option<&str>,
) -> Result<CliLogin, DoorProblem> {
    if !valid_host(host) {
        return Err(DoorProblem::Failed(String::from("the host is no plausible name")));
    }
    let run = |args: &[&str]| -> Result<CliOutput, DoorProblem> {
        spawner
            .run(&CliJob {
                program: program.to_string(),
                args: args.iter().map(|a| (*a).to_string()).collect(),
                env: tool.env(),
                stdin: Vec::new(),
                timeout: Duration::from_secs(CLI_TIMEOUT_SECS),
                max_stdout: MAX_CLI_STDOUT,
                max_stderr: MAX_CLI_STDERR,
            })
            .map_err(|e| match e {
                SpawnError::NotFound => DoorProblem::NotInstalled,
                SpawnError::Cancelled => DoorProblem::Failed(String::from("cancelled")),
                SpawnError::Failed(why) => DoorProblem::Failed(cap_text(&why, MAX_MESSAGE_LEN).0),
            })
    };
    let version_out = run(&["--version"])?;
    let version_text = String::from_utf8_lossy(&version_out.stdout).to_string();
    let Some(version) = parse_version(&version_text) else {
        return Err(DoorProblem::TooOld {
            found: String::new(),
        });
    };
    if version < tool.min_version() {
        return Err(DoorProblem::TooOld {
            found: format!("{}.{}.{}", version.0, version.1, version.2),
        });
    }
    let status_out = run(&["auth", "status", "--hostname", host])?;
    let mut text = String::from_utf8_lossy(&status_out.stdout).to_string();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&status_out.stderr));
    let found = match tool {
        CliTool::Gh => parse_gh_status(&text),
        CliTool::Glab => parse_glab_status(&text),
    };
    let accounts: Vec<CliAccount> = found
        .into_iter()
        .filter(|a| a.host.eq_ignore_ascii_case(host))
        .collect();
    if accounts.is_empty() {
        return Err(DoorProblem::NotSignedIn);
    }
    let login = CliLogin { version, accounts };
    let Some(active) = login.active() else {
        return Err(DoorProblem::NotSignedIn);
    };
    if !active.ok {
        return Err(DoorProblem::LoginRejected);
    }
    if let Some(want) = want_login {
        if !active.login.eq_ignore_ascii_case(want) {
            return Err(DoorProblem::WrongAccount {
                active: active.login.clone(),
            });
        }
    }
    Ok(login)
}

#[cfg(test)]
#[path = "cli_test.rs"]
mod cli_test;

#[cfg(test)]
#[path = "cli_glab_test.rs"]
mod cli_glab_test;
