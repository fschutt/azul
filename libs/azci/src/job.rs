//! The jobs on disk, one folder each. The command line and the window read the same
//! folders; there is no daemon.
//!
//! ```text
//! <root>/jobs/<number>/spec     the command and the Wasmer packages
//!                      state    status, exit code, times
//!                      alive    rewritten every second while the job runs
//!                      cancel   asks the job's supervisor to stop it
//!                      queued   when the job was made, in milliseconds
//!                      metrics  the numbers of the job, one numbered line each (the ring of `metrics.rs`)
//!                      steps    of a workflow job (`azci job`): one line for each step, added when the step ends (`follow.rs`)
//!                      log      stdout and stderr
//!                      trace    Wasmer's syscall log, of a speculative step until it is read
//!                      work/    the checkout, mounted at /work
//! ```

use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::tool_use::Used;

/// A job whose supervisor was silent for this long is lost (killed, or the machine restarted).
pub const LOST_AFTER_MS: u64 = 15_000;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Preparing,
    Running,
    Passed,
    Failed,
    Cancelled,
    Lost,
}

impl Status {
    const ALL: [Status; 6] = [
        Status::Preparing,
        Status::Running,
        Status::Passed,
        Status::Failed,
        Status::Cancelled,
        Status::Lost,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Status::Preparing => "preparing",
            Status::Running => "running",
            Status::Passed => "passed",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
            Status::Lost => "lost",
        }
    }

    pub fn parse(name: &str) -> Option<Status> {
        Status::ALL.into_iter().find(|s| s.name() == name)
    }

    pub fn is_final(self) -> bool {
        !matches!(self, Status::Preparing | Status::Running)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub status: Status,
    pub exit: Option<i32>,
    pub started_ms: u64,
    pub ended_ms: u64,
}

impl State {
    pub fn new(status: Status) -> State {
        State { status, exit: None, started_ms: 0, ended_ms: 0 }
    }

    pub fn to_text(&self) -> String {
        let exit = self.exit.map_or(String::new(), |e| e.to_string());
        format!(
            "status={}\nexit={exit}\nstarted={}\nended={}\n",
            self.status.name(),
            self.started_ms,
            self.ended_ms
        )
    }

    pub fn parse(text: &str) -> Option<State> {
        let mut state = State::new(Status::Preparing);
        let mut status = None;
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "status" => status = Status::parse(value),
                "exit" => state.exit = value.parse().ok(),
                "started" => state.started_ms = value.parse().unwrap_or(0),
                "ended" => state.ended_ms = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        state.status = status?;
        Some(state)
    }

    /// How long the command ran, or has been running.
    pub fn duration_ms(&self) -> u64 {
        match (self.started_ms, self.ended_ms, self.status) {
            (0, _, _) => 0,
            (start, 0, Status::Running) => now_ms().saturating_sub(start),
            (start, end, _) => end.saturating_sub(start),
        }
    }

    /// `failed (exit 2), 3.1 s`
    pub fn describe(&self) -> String {
        let exit = match (self.status, self.exit) {
            (Status::Failed, Some(code)) => format!(" (exit {code})"),
            _ => String::new(),
        };
        format!("{}{exit}, {}", self.status.name(), seconds(self.duration_ms()))
    }
}

/// What runs the WebAssembly: one of Wasmer's backends. Other engines come later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Cranelift,
    Singlepass,
    Llvm,
    V8,
}

impl Engine {
    const ALL: [Engine; 4] = [Engine::Cranelift, Engine::Singlepass, Engine::Llvm, Engine::V8];

    pub fn name(self) -> &'static str {
        match self {
            Engine::Cranelift => "wasmer:cranelift",
            Engine::Singlepass => "wasmer:singlepass",
            Engine::Llvm => "wasmer:llvm",
            Engine::V8 => "wasmer:v8",
        }
    }

    /// The flag of `wasmer run` that picks it.
    pub fn wasmer_flag(self) -> &'static str {
        match self {
            Engine::Cranelift => "--cranelift",
            Engine::Singlepass => "--singlepass",
            Engine::Llvm => "--llvm",
            Engine::V8 => "--v8",
        }
    }

    pub fn parse(name: &str) -> Result<Engine, String> {
        Engine::ALL
            .into_iter()
            .find(|e| e.name() == name)
            .ok_or_else(|| {
                let known: Vec<&str> = Engine::ALL.into_iter().map(Engine::name).collect();
                format!("unknown engine {name:?}, there is {}", known.join(", "))
            })
    }
}

/// What a job runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    /// Wasmer packages besides bash (`--use`).
    pub packages: Vec<String>,
    pub command: String,
    /// Log what the command looks at (`split --speculate`).
    pub trace: bool,
    pub engine: Engine,
    /// Keep the list of the files the job writes, for the machine that sent it.
    pub outputs: bool,
    /// Environment variables, none of them secret ([`crate::github::add`]).
    pub variables: Vec<(String, String)>,
    /// Tools of the tool store (`--tool`).
    pub tools: Vec<Used>,
}

impl Spec {
    pub fn to_text(&self) -> String {
        let mut head: String = self.packages.iter().map(|p| format!("use={p}\n")).collect();
        if self.trace {
            head.push_str("trace=1\n");
        }
        head += &format!("engine={}\n", self.engine.name());
        if self.outputs {
            head.push_str("outputs=1\n");
        }
        for (name, value) in &self.variables {
            head += &format!("var={name}={value}\n");
        }
        for used in &self.tools {
            head += &format!("tool={}\n", used.to_text());
        }
        format!("{head}\n{}", self.command)
    }

    pub fn parse(text: &str) -> Spec {
        let mut spec = Spec::default();
        let mut rest = text;
        while let Some((line, after)) = rest.split_once('\n') {
            rest = after;
            // an empty line ends the head
            if line.is_empty() {
                break;
            }
            match line.split_once('=') {
                Some(("use", package)) => spec.packages.push(package.to_string()),
                Some(("trace", on)) => spec.trace = on == "1",
                Some(("outputs", on)) => spec.outputs = on == "1",
                Some(("engine", name)) => spec.engine = Engine::parse(name).unwrap_or_default(),
                Some(("tool", text)) => spec.tools.extend(Used::parse(text)),
                Some(("var", pair)) => {
                    if let Some((name, value)) = pair.split_once('=') {
                        spec.variables.push((name.to_string(), value.to_string()));
                    }
                }
                _ => {}
            }
        }
        spec.command = rest.to_string();
        spec
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    /// `$AZCI_HOME`, else the user's data folder.
    pub fn open_default() -> Result<Store, String> {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        if let Some(root) = var("AZCI_HOME") {
            let root = std::path::absolute(root).map_err(|e| format!("AZCI_HOME: {e}"))?;
            return Ok(Store { root });
        }
        if cfg!(windows) {
            if let Some(data) = var("LOCALAPPDATA").or_else(|| var("APPDATA")) {
                return Ok(Store { root: data.join("AzCI") });
            }
        }
        let home = var("HOME").ok_or("HOME is not set: set AZCI_HOME")?;
        let root = if cfg!(target_os = "macos") {
            home.join("Library/Application Support/AzCI")
        } else {
            var("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local/share"))
                .join("azci")
        };
        Ok(Store { root })
    }

    fn jobs_dir(&self) -> PathBuf {
        self.root.join("jobs")
    }

    /// All jobs, the newest first.
    pub fn jobs(&self) -> Vec<Job> {
        let mut numbers: Vec<u64> = fs::read_dir(self.jobs_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect();
        numbers.sort_unstable_by(|a, b| b.cmp(a));
        numbers.into_iter().map(|n| self.job_at(n)).collect()
    }

    fn job_at(&self, number: u64) -> Job {
        Job { number, dir: self.jobs_dir().join(number.to_string()) }
    }

    pub fn job(&self, number: u64) -> Result<Job, String> {
        let job = self.job_at(number);
        if job.dir.is_dir() {
            Ok(job)
        } else {
            Err(format!("there is no job {number}"))
        }
    }

    /// A new job folder under the next free number.
    pub fn create(&self, spec: &Spec) -> io::Result<Job> {
        fs::create_dir_all(self.jobs_dir())?;
        let mut number = self.jobs().first().map_or(1, |j| j.number + 1);
        let job = loop {
            let job = self.job_at(number);
            match fs::create_dir(&job.dir) {
                Ok(()) => break job,
                // another AzCI took the number
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(e),
            }
        };
        fs::create_dir(job.work())?;
        fs::write(job.dir.join("spec"), spec.to_text())?;
        fs::write(job.dir.join("queued"), now_ms().to_string())?;
        fs::write(job.log_path(), "")?;
        job.write_state(&State::new(Status::Preparing))?;
        Ok(job)
    }
}

/// A file in a job's work folder.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Relative to the work folder, with `/`.
    pub path: String,
    pub bytes: u64,
    /// The window lists the newest files first.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub modified_ms: u64,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub number: u64,
    pub dir: PathBuf,
}

impl Job {
    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }

    pub fn log_path(&self) -> PathBuf {
        self.dir.join("log")
    }

    pub fn trace_path(&self) -> PathBuf {
        self.dir.join("trace")
    }

    /// The steps of a workflow job, one line each, as they ended.
    pub fn steps_path(&self) -> PathBuf {
        self.dir.join("steps")
    }

    /// When the job was made, in milliseconds since 1970.
    pub fn queued_ms(&self) -> Option<u64> {
        fs::read_to_string(self.dir.join("queued")).ok()?.trim().parse().ok()
    }

    pub fn spec(&self) -> Spec {
        Spec::parse(&fs::read_to_string(self.dir.join("spec")).unwrap_or_default())
    }

    /// Replaces a file in one step, so that a reader never sees half of it.
    fn replace(&self, name: &str, text: &str) -> io::Result<()> {
        let new = self.dir.join(format!("{name}.{}", std::process::id()));
        fs::write(&new, text)?;
        fs::rename(new, self.dir.join(name))
    }

    pub fn write_state(&self, state: &State) -> io::Result<()> {
        self.replace("state", &state.to_text())
    }

    pub fn state(&self) -> State {
        let mut state = fs::read_to_string(self.dir.join("state"))
            .ok()
            .and_then(|t| State::parse(&t))
            .unwrap_or_else(|| State::new(Status::Preparing));
        // No `alive` file yet: the checkout is still being copied.
        let beat = fs::read_to_string(self.dir.join("alive"))
            .ok()
            .and_then(|t| t.parse::<u64>().ok());
        if !state.status.is_final()
            && beat.is_some_and(|b| now_ms().saturating_sub(b) > LOST_AFTER_MS)
        {
            state.status = Status::Lost;
        }
        state
    }

    pub fn beat(&self) {
        let _ = self.replace("alive", &now_ms().to_string());
    }

    pub fn request_cancel(&self) -> io::Result<()> {
        fs::write(self.dir.join("cancel"), "")
    }

    pub fn cancel_requested(&self) -> bool {
        self.dir.join("cancel").exists()
    }

    /// The files of the work folder, by path. Symbolic links are left out.
    pub fn files(&self) -> Vec<Entry> {
        let work = self.work();
        let mut found = Vec::new();
        let mut folders = vec![work.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                // does not follow symbolic links
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() {
                    folders.push(entry.path());
                } else if meta.is_file() {
                    let path = entry.path();
                    let Ok(relative) = path.strip_prefix(&work) else { continue };
                    let modified_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_millis() as u64);
                    found.push(Entry {
                        path: relative.to_string_lossy().replace('\\', "/"),
                        bytes: meta.len(),
                        modified_ms,
                    });
                }
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }

    /// The host path of one file of the work folder. A job can write any symbolic link, so
    /// the path is resolved and must still be inside the work folder.
    pub fn file(&self, path: &str) -> Result<PathBuf, String> {
        let missing = || format!("job {} has no file {path:?}", self.number);
        let work = self.work().canonicalize().map_err(|_| missing())?;
        let relative = path.strip_prefix("/work/").unwrap_or(path);
        let full = work.join(relative).canonicalize().map_err(|_| missing())?;
        if full.starts_with(&work) && full.is_file() {
            Ok(full)
        } else {
            Err(missing())
        }
    }

    /// The last `lines` lines of the log (looks at its last 256 KB).
    pub fn log_tail(&self, lines: usize) -> String {
        last_lines(&self.log_end(256 * 1024), lines)
    }

    /// The last `most` bytes of the log as text; a first line that is cut in the middle is left as it is.
    pub fn log_end(&self, most: u64) -> String {
        let mut bytes = Vec::new();
        if let Ok(mut file) = fs::File::open(self.log_path()) {
            let length = file.metadata().map_or(0, |m| m.len());
            let _ = file.seek(SeekFrom::Start(length.saturating_sub(most)));
            let _ = file.take(most).read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

pub fn last_lines(text: &str, count: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(count)..]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect()
}

#[cfg(test)]
#[path = "job_test.rs"]
mod tests;
