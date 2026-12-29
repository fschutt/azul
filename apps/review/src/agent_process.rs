//! Running a program for an agent: `claude -p` and `gemini` are programs.
//!
//! [`run`] starts a program with the prompt on its standard input (not on its command line: no
//! limit on the size, nothing for `ps` to show), reads its standard output and standard error into
//! buffers that are capped (a program that writes a gigabyte keeps the first megabytes and says so),
//! and waits for it on the clock it is given: the deadline ends it, and so does the window's cancel.
//! Both end the helpers that it started too, for example the `node` behind `claude.cmd`.
//! [`find_program`] looks for the program where a program started from the Finder (a thin PATH)
//! would not find it: on the PATH, then in the places such tools are installed.
//!
//! Nothing here reads the environment: the PATH and the home folder come in as [`Host`], the
//! environment the program gets is the app's own plus what the call adds.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{Cap, End, Env, Input, Output as Kept, Program, Rest, Run, Stop, Time, Why, Zeroizing};

use crate::agent_backend::{AgentError, Control};

/// How often a running program is looked at, ms.
const POLL_MS: u64 = 15;

/// How long, in real time, what a finished program still wrote is waited for (a helper that
/// outlives it may hold the pipe open).
const TAIL: Duration = Duration::from_millis(1_500);

/// How long, in real time, a program that is told to end has to write down what it did.
const GRACE: Duration = Duration::from_secs(1);

/// What to run.
#[derive(Debug, Clone)]
pub struct Spec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Set in the environment the program gets (it inherits the app's).
    pub env_set: Vec<(String, String)>,
    /// Taken out of it.
    pub env_remove: Vec<String>,
    /// Written to its standard input, which is then closed.
    pub stdin: Vec<u8>,
    pub timeout_ms: u64,
    pub max_stdout: usize,
    pub max_stderr: usize,
}

/// What a program that ran to its end left.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// The exit code (`None`: ended by a signal).
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// More was written than the caps keep.
    pub stdout_cut: bool,
    pub stderr_cut: bool,
    /// How long it ran, ms of the clock.
    pub elapsed_ms: u64,
}

impl Output {
    #[must_use]
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    #[must_use]
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Why a program did not run to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    NotFound,
    PermissionDenied,
    Spawn(String),
    /// Ended at the deadline.
    TimedOut,
    /// Ended because the window cancelled it.
    Cancelled,
}

impl Failure {
    /// The failure in the words of an [`AgentError`]; `timeout_ms` is the deadline that was set.
    #[must_use]
    pub fn into_error(self, program: &str, searched: Vec<String>, timeout_ms: u64) -> AgentError {
        match self {
            Self::NotFound => AgentError::NotInstalled {
                program: program.to_string(),
                searched,
            },
            Self::PermissionDenied => AgentError::Spawn {
                program: program.to_string(),
                why: "permission denied (is the file executable?)".to_string(),
            },
            Self::Spawn(why) => AgentError::Spawn {
                program: program.to_string(),
                why,
            },
            Self::TimedOut => AgentError::Timeout {
                secs: u32::try_from(timeout_ms.div_ceil(1_000)).unwrap_or(u32::MAX),
            },
            Self::Cancelled => AgentError::Cancelled,
        }
    }
}

/// Runs `spec`, waiting on `ctl`'s clock.
///
/// # Errors
/// [`Failure`]: not found, not allowed, not startable, past its deadline, cancelled.
pub fn run(spec: &Spec, ctl: &mut Control<'_>) -> Result<Output, Failure> {
    let program = std::path::absolute(&spec.program).map_err(|e| Failure::Spawn(e.to_string()))?;
    let env = Env::WholeOfThePerson { because: "it is the person's own agent, and it finds its sign-in and its settings there, for example CLAUDE_CONFIG_DIR" };
    let time = Time::NoLimit { because: "the clock of the caller ends it" };
    let mut run = Run::new(Program::File(program), &spec.args, env, time)
        .input(Input::Bytes(Zeroizing::new(spec.stdin.clone())))
        .out(Kept::Kept(Cap::first(spec.max_stdout)))
        .err(Kept::Kept(Cap::first(spec.max_stderr)))
        .grace(GRACE)
        .drain(TAIL);
    if let Some(dir) = &spec.cwd {
        run = run.folder(dir);
    }
    for (name, value) in &spec.env_set {
        run = run.variable(name, value);
    }
    for name in &spec.env_remove {
        run = run.without(name);
    }
    let started = ctl.now_ms();
    let deadline = started.saturating_add(spec.timeout_ms);
    let ended_by_us = Cell::new(None);
    let clock = RefCell::new(&mut *ctl);
    let ran = run.run_until(&|| {
        let mut clock = clock.borrow_mut();
        let why = if clock.cancelled() {
            Failure::Cancelled
        } else if clock.now_ms() >= deadline {
            Failure::TimedOut
        } else {
            clock.sleep_ms(POLL_MS);
            return Stop::GoOn;
        };
        ended_by_us.set(Some(why));
        Stop::Now
    });
    let ran = ran.map_err(|not| match not.why {
        Why::NoSuchProgram | Why::NeedsDeveloperTools => Failure::NotFound,
        Why::NotAllowed => Failure::PermissionDenied,
        Why::NoInterpreter
        | Why::NoFolder
        | Why::OtherMachine
        | Why::Busy
        | Why::NotAbsolute
        | Why::OnTheWindowThread
        | Why::Variable(_)
        | Why::NoGroup(_)
        | Why::Other(_) => Failure::Spawn(not.to_string()),
    })?;
    if let Some(why) = ended_by_us.take() {
        return Err(why);
    }
    let code = match ran.end {
        End::Code(code) => Some(code),
        End::Signal(_) => None,
        End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => {
            return Err(Failure::Spawn(format!("{} {}", spec.program.display(), ran.end)));
        }
    };
    let is_cut = |rest: Rest| match rest {
        Rest::Complete => false,
        Rest::StillOpen { dropped } => dropped > 0,
        Rest::Dropped(_) | Rest::Broken(_) => true,
    };
    Ok(Output {
        code,
        stdout_cut: is_cut(ran.out.rest),
        stderr_cut: is_cut(ran.err.rest),
        stdout: ran.out.bytes,
        stderr: ran.err.bytes,
        elapsed_ms: ctl.now_ms().saturating_sub(started),
    })
}

// ==== Finding a program ====

/// Where programs are looked for besides the PATH: the places such tools install themselves. `~`
/// is the home folder.
pub static USUAL_PLACES: [&str; 6] = [
    "~/.local/bin",
    "~/.claude/local",
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "~/.npm-global/bin",
    "~/.bun/bin",
];

/// What the search needs to know about the machine, taken once at the start of the app.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Host {
    /// The folders of the PATH, in order.
    pub path: Vec<PathBuf>,
    pub home: Option<PathBuf>,
}

impl Host {
    /// From the text of the PATH variable and the home folder.
    #[must_use]
    pub fn new(path_var: Option<&str>, home: Option<&str>) -> Self {
        Self {
            path: path_var
                .map(|p| {
                    std::env::split_paths(p)
                        .filter(|d| !d.as_os_str().is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            home: home.filter(|h| !h.trim().is_empty()).map(PathBuf::from),
        }
    }

    /// Every folder a program is looked for in: the PATH, then the usual places.
    #[must_use]
    pub fn folders(&self) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = self.path.clone();
        for place in &USUAL_PLACES {
            let folder = match place.strip_prefix("~/") {
                Some(rest) => match &self.home {
                    Some(home) => home.join(rest),
                    None => continue,
                },
                None => PathBuf::from(place),
            };
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }
}

/// Whether `path` is a file a program can be started from.
#[must_use]
pub fn is_program(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// What the file of a program ends with. npm puts a shell script `claude` beside `claude.cmd`, and
/// Windows cannot start the first one.
#[cfg(windows)]
static ENDINGS: [&str; 3] = [".exe", ".cmd", ".bat"];
#[cfg(not(windows))]
static ENDINGS: [&str; 1] = [""];

/// The program to run: `configured` (a path, or a name to look for; empty: `default_name`), looked
/// for in `host`'s folders with `exists` (the real one is [`is_program`]).
///
/// # Errors
/// The places that were looked in, for the words "X is not installed (looked in ...)".
pub fn find_program(
    configured: &str,
    default_name: &str,
    host: &Host,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, Vec<String>> {
    let configured = configured.trim();
    let name = if configured.is_empty() {
        default_name
    } else {
        configured
    };
    if name.contains('/') || name.contains('\\') {
        let path = PathBuf::from(name);
        return if exists(&path) {
            Ok(path)
        } else {
            Err(vec![path.display().to_string()])
        };
    }
    let folders = host.folders();
    for folder in &folders {
        for ending in ENDINGS {
            let path = folder.join(format!("{name}{ending}"));
            if exists(&path) {
                return Ok(path);
            }
        }
    }
    Err(folders.iter().map(|f| f.display().to_string()).collect())
}

#[cfg(test)]
#[path = "agent_process_test.rs"]
mod agent_process_test;
