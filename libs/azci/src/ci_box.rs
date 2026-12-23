//! The machine that takes a job of a workflow run from another machine of the network. The job folder holds:
//!
//! ```text
//! <job folder>/ci            this is a workflow job (the digest of the question)
//!              heard         when the machine that sent it last asked for it, in milliseconds
//!              inner         the code of the job that `azci job` made for its steps
//!              inner.pid     the process of `azci job`
//!              waits         the answer is ready and was not fetched yet
//!              work/src      the checkout, a git folder of its own
//!                   given    what the jobs before it uploaded
//!                   out      what goes back: result.json and art/<artifact>/... (see `ci_ask.rs`)
//! ```
//!
//! `azci __ci-job CODE` is the one process that watches the job: it starts `azci job` in the checkout, stops it when the sender says so,
//! when nobody asked for it for a quarter of an hour, when its time is over or when the disk is full, and writes the answer before it
//! writes the state. When that process is killed the job reads as lost, never as passed.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use azlin_secrets::Zeroizing;

use crate::{
    ci_ask::{self, Answer, Ask},
    ci_run::{self, JobLine},
    clock::now_ms,
    disk_guard,
    fsio::write_whole,
    job::{Code, Job, Spec, State, Status, Store},
    rights, runner,
};

/// The hidden verb of the process that watches the job.
pub const VERB: &str = "__ci-job";
/// The variable that makes `azci job` print the output of its steps on its error output, which is the log of the job here.
pub const STEP_LOG: &str = "AZCI_STEP_LOG";
/// The variable that names the machine and the repository a job came from, for `azci job`: its caches are apart from those of this machine.
pub const SENDER: &str = "AZCI_CI_SENDER";
/// A job that its sender has not asked for in this long is stopped: the sender gave it up and may run it elsewhere.
pub const LEASE: Duration = Duration::from_secs(15 * 60);
/// The longest a job runs. The listener stops a job at six hours without an answer; this comes first and gives one.
const MOST_SECONDS: u64 = 6 * 3600 - 180;
/// The most workflow jobs a machine runs at once for others.
pub const MOST_SLOTS: usize = 8;
const LOOK: Duration = Duration::from_millis(200);
/// The most bytes of the log of one job. The machine that sent it takes a little more, so this stop is the one with a reason.
pub const MOST_LOG_BYTES: u64 = 1 << 30;
/// The note of `heard` is written at most this often.
const HEARD_EVERY_MS: u64 = 5_000;

/// How many workflow jobs this machine takes at once: one for each four cores.
pub fn slots() -> usize {
    let cores = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    (cores / crate::plan::JOB_CORES as usize).clamp(1, MOST_SLOTS)
}

/// Why this machine takes no workflow job now, whoever sends it; `Ok` when it takes one. The disk is only read here, never cleaned.
pub fn ready(store: &Store) -> Result<(), String> {
    if let Some(disk) = disk_guard::look(&store.root) {
        let keep = disk_guard::keep_free(&crate::mesh::settings::load(store), disk);
        // a machine that would clean up first still takes the job; one with nothing left does not
        if disk.free < keep / 2 {
            return Err(format!("its disk is low ({} free)", crate::textfmt::size(disk.free)));
        }
    }
    Ok(())
}

fn mark(job: &Job, name: &str) -> PathBuf {
    job.dir.join(name)
}

/// Whether the job is a workflow job that another machine sent.
pub fn is_one(job: &Job) -> bool {
    mark(job, "ci").is_file()
}

/// Whether the answer of the job is ready and nobody has fetched it: its files stay until the sender has them or gave the job up.
pub fn waits(job: &Job, at: u64) -> bool {
    let since = fs::read_to_string(mark(job, "waits")).ok().and_then(|t| t.trim().parse::<u64>().ok());
    since.is_some_and(|since| at.saturating_sub(since) < LEASE.as_millis() as u64)
}

/// The sender has the files: they need not stay.
pub fn fetched(job: &Job) {
    let _ = fs::remove_file(mark(job, "waits"));
}

/// The sender asked for the job just now.
pub fn heard(job: &Job) {
    let at = now_ms();
    if at.saturating_sub(last_heard(job)) >= HEARD_EVERY_MS {
        let _ = write_whole(&mark(job, "heard"), at.to_string());
    }
}

fn last_heard(job: &Job) -> u64 {
    fs::read_to_string(mark(job, "heard")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

/// The jobs of this kind that go on.
pub fn going(store: &Store) -> Vec<Job> {
    store.jobs().into_iter().filter(|job| is_one(job) && !job.state().status.is_final()).collect()
}

/// A folder or a file named `.git` in a tree from another machine: git reads settings from it that start programs, so it is refused.
fn git_inside(root: &Path) -> Result<Option<PathBuf>, String> {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?.flatten() {
            if entry.file_name().to_string_lossy().eq_ignore_ascii_case(".git") {
                return Ok(Some(entry.path()));
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(entry.path());
            }
        }
    }
    Ok(None)
}

/// The first link below `root`.
fn link_inside(root: &Path) -> Result<Option<PathBuf>, String> {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", folder.display()))?;
            let kind = entry.file_type().map_err(|e| format!("{}: {e}", folder.display()))?;
            if kind.is_symlink() {
                return Ok(Some(entry.path()));
            }
            if kind.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    Ok(None)
}

/// Makes the checkout a git folder whose index names every file: a job copies the files that git knows. The settings of the user of this
/// machine are left out, and no content goes into the git folder.
fn make_checkout(src: &Path) -> Result<(), String> {
    let git = |args: &[&str]| -> Result<(), String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(src)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .map_err(|e| format!("git: {e}"))?;
        out.status.success().then_some(()).ok_or_else(|| format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
    };
    git(&["init", "-q"])?;
    git(&["add", "-f", "-N", "."])?;
    // on no branch: the name of the branch that `git init` picks would pass for the ref of a run whose ref is not known
    fs::write(src.join(".git/HEAD"), format!("{}\n", "0".repeat(40))).map_err(|e| format!("the checkout of the job: {e}"))
}

/// Makes the folder of the job from the files that `fill` writes and starts the process that watches it. `secrets` are the packed
/// secrets of the job: they go to that process over its standard input and are in no file.
/// `sender` is the id of the machine that signed the job.
pub fn start(store: &Store, spec: &Spec, secrets: &[u8], sender: &str, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Job, String> {
    let ask = Ask::parse(&spec.command)?;
    // the job runs from the very files that the sender has: another version of a tool, or another shell, could judge it differently
    if let Some(base) = crate::tool_use::BASE.iter().find(|base| !spec.tools.iter().any(|used| crate::tool_use::base_of(used).is_some_and(|of| of.tool == base.tool))) {
        return Err(format!("the job came without the {} that this machine runs jobs from (another version of azci: azci update)", base.tool));
    }
    if Command::new("git").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
        return Err("this machine has no git, which a workflow job needs".to_string());
    }
    // who sends it and which secrets it names, before a file is taken
    let origin = rights::Origin::Member(sender);
    let applied = rights::here()?;
    if let Some(applied) = &applied {
        applied.takes_from(origin)?;
        applied.may_see_all(ask.secrets.iter().map(String::as_str))?;
    }
    rights::admit_secrets(secrets)?;
    disk_guard::admit(store)?;
    crate::retention::admit(store)?;
    let job = store.create(spec).map_err(|e| format!("new job: {e}"))?;
    let made = (|| -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        crate::private::write(&mark(&job, "ci"), ci_ask::digest_of(&spec.command)).map_err(io)?;
        heard(&job);
        let repo = ask.variables.iter().find(|(name, _)| name == "GITHUB_REPOSITORY").map_or("", |(_, repo)| repo.as_str());
        crate::private::write(&mark(&job, "sender"), format!("{sender} {repo}")).map_err(io)?;
        let (src, given) = (job.work().join("src"), job.work().join("given"));
        fs::create_dir_all(&src).map_err(io)?;
        fill(&src)?;
        let brought = src.join(ci_ask::GIVEN);
        if fs::symlink_metadata(&brought).is_ok_and(|m| m.is_dir()) {
            fs::rename(&brought, &given).map_err(io)?;
            // the folder lies elsewhere now, so a link in it points elsewhere too; an artifact never holds one
            if let Some(link) = link_inside(&given)? {
                return Err(format!("the artifacts that came with the job hold the link {}", link.strip_prefix(&given).unwrap_or(&link).display()));
            }
        }
        if let Some(path) = git_inside(&src)? {
            return Err(format!("the files of the job hold {}: a git folder is not taken from another machine", path.strip_prefix(&src).unwrap_or(&path).display()));
        }
        // an artifact without a file has no folder in the transfer
        for (number, need) in ask.needs.iter().enumerate() {
            for name in &need.artifacts {
                fs::create_dir_all(given.join(number.to_string()).join(name)).map_err(io)?;
            }
        }
        if !src.join(&ask.file).is_file() {
            return Err(format!("the files of the job have no {}", ask.file));
        }
        // what it is stands in its workflow, which came with the files
        if let Some(applied) = &applied {
            applied.takes_job(origin, &src.join(&ask.file), &ask.key, &src)?;
        }
        make_checkout(&src)
    })();
    made.and_then(|()| runner::spawn_process(store, &job, VERB, secrets, &job.log_path())).map_err(|why| runner::failed(&job, why))?;
    Ok(job)
}

/// How the watch over `azci job` ended.
struct Ended {
    exit: Option<i32>,
    /// Why this process stopped it.
    stopped: String,
    cancelled: bool,
}

/// Stops `azci job`, the guest it has going and every process of its group.
fn stop_inner(store: &Store, job: &Job, pid: u32) {
    if let Some(code) = fs::read_to_string(mark(job, "inner")).ok().and_then(|t| Code::parse(t.trim())) {
        let _ = ci_run::stop_workspace(store, code);
    }
    crate::system::kill_own_group(pid);
    // a step that began between the look and the kill
    if let Some(code) = fs::read_to_string(mark(job, "inner")).ok().and_then(|t| Code::parse(t.trim())) {
        let _ = ci_run::stop_workspace(store, code);
    }
}

/// `azci __ci-job CODE`: runs the job to its end and writes the answer.
pub fn supervise(store: &Store, job: &Job) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut packed = Zeroizing::new(Vec::new());
    std::io::Read::read_to_end(&mut std::io::Read::take(std::io::stdin(), crate::secrets::LARGEST_PACK as u64), &mut packed).map_err(|e| format!("reading the job's secrets: {e}"))?;
    supervise_with(store, job, &me, &packed, LEASE)
}

pub fn supervise_with(store: &Store, job: &Job, program: &Path, secrets: &[u8], lease: Duration) -> Result<(), String> {
    let mut state = State::new(Status::Running);
    state.started_ms = now_ms();
    job.beat();
    job.write_state(&state).map_err(|e| e.to_string())?;
    let _heartbeat = runner::Heartbeat::start(job, Duration::from_millis(runner::BEAT_EVERY_MS));
    let command = job.spec().command;
    let out = job.work().join("out");
    let report = mark(job, "report");
    let ended = run_inner(store, job, program, secrets, lease, &command, &report).unwrap_or_else(|why| Ended { exit: None, stopped: why, cancelled: false });
    if !ended.stopped.is_empty() {
        eprintln!("AzCI: {}", ended.stopped);
    }
    let answer = answer_of(job, &command, &ended, &report, &out);
    let passed = answer.exit == Some(0);
    let written = fs::create_dir_all(&out)
        .map_err(|e| e.to_string())
        .and_then(|()| write_whole(&out.join(ci_ask::RESULT), answer.to_text()))
        .and_then(|()| {
            let names: String = std::iter::once(ci_ask::RESULT.to_string()).chain(answer.files.iter().map(|f| format!("{}/{}", ci_ask::ART, f.path))).map(|name| format!("{name}\0")).collect();
            write_whole(&mark(job, "outputs"), names)
        })
        .and_then(|()| write_whole(&mark(job, "waits"), now_ms().to_string()));
    // the checkout has done its work: what a person looks at after a failure is the workspace of `azci job`
    let _ = fs::remove_dir_all(job.work().join("src"));
    let _ = fs::remove_dir_all(job.work().join("given"));
    (state.status, state.exit) = match (&written, ended.cancelled, passed) {
        (Ok(()), true, _) => (Status::Cancelled, None),
        (Ok(()), false, true) => (Status::Passed, Some(0)),
        // an answer that could not be written is no answer
        _ => (Status::Failed, answer.exit.filter(|exit| *exit != 0).or(Some(1))),
    };
    state.ended_ms = now_ms();
    job.write_state(&state).map_err(|e| e.to_string())?;
    written
}

fn run_inner(store: &Store, job: &Job, program: &Path, secrets: &[u8], lease: Duration, command: &str, report: &Path) -> Result<Ended, String> {
    let ask = Ask::parse(command)?;
    let tools = job.spec().tools;
    let art = job.work().join("out").join(ci_ask::ART);
    fs::create_dir_all(&art).map_err(|e| format!("{}: {e}", art.display()))?;
    let given: Vec<(String, PathBuf)> = ask.needs.iter().enumerate().map(|(number, need)| (need.id.clone(), job.work().join("given").join(number.to_string()))).filter(|(_, dir)| dir.is_dir()).collect();
    let line = JobLine { file: Path::new(&ask.file), key: &ask.key, id: &ask.id, art: &art, no_cache: ask.no_cache, tools: &[], files: &tools, given: &given, bust: &ask.bust, secrets: !secrets.is_empty(), native_at: None };
    let log = crate::private::append(&job.log_path()).map_err(|e| format!("the log: {e}"))?;
    let printed = crate::private::create(report).map_err(|e| format!("the report: {e}"))?;
    let mut inner = Command::new(program);
    inner
        .args(line.arguments())
        .env(crate::github::OF_A_RUN, "1")
        .envs(ask.variables.iter().map(|(name, value)| (name, value)))
        .env("AZCI_HOME", &store.root)
        .envs(crate::nodehome::pairs())
        .env("AZCI_CI_CODE_FILE", mark(job, "inner"))
        .env(STEP_LOG, "stderr")
        .env(SENDER, fs::read_to_string(mark(job, "sender")).map_err(|e| format!("who sent the job: {e}"))?)
        .current_dir(job.work().join("src"))
        .stdin(if secrets.is_empty() { Stdio::null() } else { Stdio::piped() })
        .stdout(Stdio::from(printed))
        .stderr(Stdio::from(log));
    // what the variables of this machine say about a ref is not the ref of the run
    for name in crate::ci_ref::VARIABLES.iter().filter(|name| !ask.variables.iter().any(|(sent, _)| sent == *name)) {
        inner.env_remove(name);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut inner, 0);
    let mut child = inner.spawn().map_err(|e| format!("starting azci job: {e}"))?;
    let pid = child.id();
    // with the time it started: after a restart of the machine the number belongs to another process
    let _ = crate::private::write(&mark(job, "inner.pid"), format!("{pid} {}", crate::system::started(pid).unwrap_or_default()));
    if let Some(mut stdin) = child.stdin.take() {
        // a pack is small enough for the pipe or is read at once: `azci job` reads it before anything else
        stdin.write_all(secrets).map_err(|e| format!("giving the job its secrets: {e}"))?;
    }
    let (began, mut disk) = (Instant::now(), disk_guard::Watch::start(store));
    loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("waiting for azci job: {e}"))? {
            let stopped = if status.code().is_none() { format!("azci job was ended by {}", crate::system::signal_of(&status).map_or("a signal".to_string(), |s| format!("signal {}", crate::system::signal_text(s)))) } else { String::new() };
            return Ok(Ended { exit: status.code(), stopped, cancelled: false });
        }
        let silent = now_ms().saturating_sub(last_heard(job));
        let stop = if job.cancel_requested() {
            Some(("the job was cancelled".to_string(), true))
        } else if silent > lease.as_millis() as u64 {
            Some((format!("the machine that sent the job has not asked for it for {} s: the job was stopped", silent / 1000), true))
        } else if began.elapsed().as_secs() > MOST_SECONDS {
            Some((format!("the job ran over {} hours and was stopped", MOST_SECONDS.div_ceil(3600)), false))
        } else if job.log_bytes() > MOST_LOG_BYTES {
            Some((format!("the log is over {} MiB: the job was stopped", MOST_LOG_BYTES >> 20), false))
        } else {
            disk.full().map(|why| (why, false))
        };
        if let Some((why, cancelled)) = stop {
            stop_inner(store, job, pid);
            let _ = child.wait();
            return Ok(Ended { exit: None, stopped: why, cancelled });
        }
        thread::sleep(LOOK);
    }
}

/// The answer of a job that ended. Whatever cannot be read or kept makes it an answer without exit 0.
fn answer_of(job: &Job, command: &str, ended: &Ended, report: &Path, out: &Path) -> Answer {
    let art = out.join(ci_ask::ART);
    let printed = crate::fsio::read_text_capped_as(report, "the report", ci_ask::MOST_RESULT_BYTES / 2);
    let mut answer = Answer {
        ask: ci_ask::digest_of(command),
        exit: ended.exit,
        stopped: ended.stopped.clone(),
        report: printed.as_deref().map(ci_ask::report_in).unwrap_or_default(),
        artifacts: ci_ask::artifacts_in(&art),
        ..Answer::default()
    };
    // a job that never began has no folder of artifacts, and its reason stays
    let rows = if art.is_dir() { ci_ask::rows_of(&art, ci_ask::MOST_ART_FILES) } else { Ok(Vec::new()) };
    match rows {
        Ok(rows) => answer.files = rows,
        Err(why) => {
            answer.artifacts.clear();
            answer.stopped = format!("the artifacts of the job cannot be sent: {why}");
            answer.exit = None;
        }
    }
    if answer.exit == Some(0) {
        if let Err(why) = ci_ask::report_passes(&answer.report) {
            answer.stopped = format!("azci job ended with 0, but {why}");
            answer.exit = None;
        }
    }
    answer.log_bytes = job.log_bytes();
    answer
}

/// Where the files of the answer are, below the job folder.
pub fn out_of(job: &Job) -> PathBuf {
    job.work().join("out")
}

/// The process that watched the job was killed: what it left running is stopped, once.
pub fn reap(store: &Store, job: &Job) {
    let done = mark(job, "reaped");
    if !is_one(job) || done.exists() || crate::private::write(&done, "").is_err() {
        return;
    }
    let noted = fs::read_to_string(mark(job, "inner.pid")).unwrap_or_default();
    let (pid, since) = noted.split_once(' ').unwrap_or((noted.as_str(), ""));
    if let Some(pid) = pid.parse::<u32>().ok().filter(|pid| !since.is_empty() && crate::system::started(*pid).as_deref() == Some(since)) {
        if let Some(code) = fs::read_to_string(mark(job, "inner")).ok().and_then(|t| Code::parse(t.trim())) {
            let _ = ci_run::stop_workspace(store, code);
        }
        crate::system::kill_group(pid);
    }
}

#[cfg(all(test, unix))]
#[path = "ci_box_test.rs"]
mod tests;
