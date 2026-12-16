//! `azci run ci:push --on-push [--remote origin] [--every S]`: a new commit on the remote is run as it arrives.
//!
//! The watcher asks the remote for its branches (`ci:push`) or its pull requests (`ci:pr`) with `git ls-remote`, which is no call of
//! a web API and opens no port. A ref that has a new commit gets a run of `azci run` for that commit. The run that is still going
//! for the earlier commit of the same ref is stopped first. The first look only notes what is there: the commits that exist when
//! the watch starts are not run.
//!
//! `azci run ci:push --on-push` installs a user service for itself (a systemd unit, a launchd agent or a scheduled task) and says so in one line;
//! the service runs the hidden `__ci-watch`. `--once` looks once and starts the runs that are due, and `--remove` takes the service
//! away.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use crate::{
    ci_files, ci_run,
    job::{Code, Store},
    service::{self, Manager, Unit},
};

pub const DEFAULT_EVERY_S: u64 = 60;
const LEAST_EVERY_S: u64 = 10;
const MOST_EVERY_S: u64 = 86_400;
/// The most refs of a remote that are followed.
const MOST_REFS: usize = 2000;

/// The run that was started for a ref, and the commit it was started for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Active {
    pub sha: String,
    pub run: Code,
}

/// What the watcher knows from the last look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The refs and their commits at the last look. `None` before the first look.
    pub seen: Option<BTreeMap<String, String>>,
    pub active: BTreeMap<String, Active>,
}

impl State {
    pub fn to_text(&self) -> String {
        let mut out = String::from("azci-watch 1\n");
        if let Some(seen) = &self.seen {
            out.push_str("looked\n");
            for (name, sha) in seen {
                out.push_str(&format!("seen\t{name}\t{sha}\n"));
            }
        }
        for (name, active) in &self.active {
            out.push_str(&format!("run\t{name}\t{}\t{}\n", active.sha, active.run));
        }
        out
    }

    pub fn parse(text: &str) -> State {
        let mut state = State::default();
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.as_slice() {
                ["looked"] => state.seen = Some(BTreeMap::new()),
                ["seen", name, sha] => {
                    state.seen.get_or_insert_with(BTreeMap::new).insert((*name).to_string(), (*sha).to_string());
                }
                ["run", name, sha, run] => {
                    if let Ok(run) = run.parse() {
                        state.active.insert((*name).to_string(), Active { sha: (*sha).to_string(), run });
                    }
                }
                _ => {}
            }
        }
        state
    }

    pub fn load(file: &Path) -> State {
        State::parse(&fs::read_to_string(file).unwrap_or_default())
    }

    pub fn save(&self, file: &Path) -> Result<(), String> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let new = file.with_extension(format!("{}.new", std::process::id()));
        fs::write(&new, self.to_text()).map_err(|e| format!("{}: {e}", new.display()))?;
        fs::rename(&new, file).map_err(|e| format!("{}: {e}", file.display()))
    }
}

/// The refs and commits of the answer of `git ls-remote`, for the refs that match the patterns (`refs/heads/`, or the pull
/// requests `refs/pull/N/head`).
pub fn parse_refs(answer: &str, pull_requests: bool) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in answer.lines() {
        let Some((sha, name)) = line.split_once('\t') else { continue };
        let fine_sha = (40..=64).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit());
        let wanted = if pull_requests {
            name.strip_prefix("refs/pull/").and_then(|rest| rest.strip_suffix("/head")).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        } else {
            name.starts_with("refs/heads/") && name.len() > "refs/heads/".len()
        };
        if fine_sha && wanted && !name.chars().any(char::is_control) && out.len() < MOST_REFS {
            out.insert(name.to_string(), sha.to_string());
        }
    }
    out
}

/// What is asked of git.
pub trait Git {
    /// The answer of `git ls-remote` for the branches or the pull requests of the remote.
    fn ls_remote(&self, remote: &str, pull_requests: bool) -> Result<String, String>;
    /// Brings the commit of the ref to this repository, and says which commit it is.
    fn fetch(&self, remote: &str, reference: &str) -> Result<String, String>;
}

/// What starts and stops the runs.
pub trait Runs {
    /// Starts `azci run ci:EVENT` for the commit; the code of the run.
    fn start(&self, word: &str, sha: &str) -> Result<Code, String>;
    /// Whether the run is still going.
    fn going(&self, run: Code) -> bool;
    /// Stops the run and the jobs it started.
    fn stop(&self, run: Code);
}

pub struct Watch<'a> {
    pub remote: String,
    pub word: String,
    pub git: &'a dyn Git,
    pub runs: &'a dyn Runs,
}

fn short(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

/// One look at the remote. The lines say what was done; the state is what to keep for the next look.
pub fn look(watch: &Watch, state: &mut State) -> Result<Vec<String>, String> {
    let name = ci_files::event_of(&watch.word)?;
    let pull_requests = match name.as_str() {
        "push" => false,
        "pull_request" => true,
        other => return Err(format!("`azci run ci:push --on-push` follows ci:push and ci:pr, not {other}\nNext: azci run ci:{other} runs that event once")),
    };
    let answer = watch.git.ls_remote(&watch.remote, pull_requests).map_err(|why| format!("{}: {why}\nNext: check the remote with `git ls-remote {}`", watch.remote, watch.remote))?;
    let current = parse_refs(&answer, pull_requests);
    let mut lines = Vec::new();
    let Some(before) = state.seen.clone() else {
        lines.push(format!("{}: {} {} are there; a new commit on one of them runs {}", watch.remote, current.len(), if pull_requests { "pull requests" } else { "branches" }, watch.word));
        state.seen = Some(current);
        return Ok(lines);
    };
    let mut seen = before.clone();
    for (reference, sha) in &current {
        if before.get(reference) == Some(sha) {
            continue;
        }
        if let Some(active) = state.active.remove(reference) {
            if watch.runs.going(active.run) {
                watch.runs.stop(active.run);
                lines.push(format!("{reference}: run {} of {} stopped, {} is newer", active.run, short(&active.sha), short(sha)));
            }
        }
        let fetched = match watch.git.fetch(&watch.remote, reference) {
            Ok(sha) => sha,
            Err(why) => {
                lines.push(format!("{reference}: {why}; looked at again next time"));
                continue;
            }
        };
        match watch.runs.start(&watch.word, &fetched) {
            Ok(run) => {
                lines.push(format!("{reference}: {} is new, {} runs it as run {run}", short(&fetched), watch.word));
                state.active.insert(reference.clone(), Active { sha: fetched, run });
                seen.insert(reference.clone(), sha.clone());
            }
            Err(why) => lines.push(format!("{reference}: the run of {} did not start: {why}", short(&fetched))),
        }
    }
    // a ref that is gone has no run to follow
    for reference in before.keys().filter(|r| !current.contains_key(*r)).cloned().collect::<Vec<_>>() {
        if let Some(active) = state.active.remove(&reference) {
            if watch.runs.going(active.run) {
                watch.runs.stop(active.run);
                lines.push(format!("{reference}: gone from {}, run {} stopped", watch.remote, active.run));
            }
        }
        seen.remove(&reference);
    }
    state.seen = Some(seen);
    Ok(lines)
}

// ---------------------------------------------------------------------------------------------------------------
// the real git and the real runs

pub struct RealGit {
    pub repo: PathBuf,
}

impl RealGit {
    fn git(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new("git").arg("-C").arg(&self.repo).args(args).stdin(Stdio::null()).output().map_err(|e| format!("git: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("git failed").to_string())
        }
    }
}

impl Git for RealGit {
    fn ls_remote(&self, remote: &str, pull_requests: bool) -> Result<String, String> {
        let pattern = if pull_requests { "refs/pull/*/head" } else { "refs/heads/*" };
        self.git(&["ls-remote", "--", remote, pattern])
    }

    fn fetch(&self, remote: &str, reference: &str) -> Result<String, String> {
        self.git(&["fetch", "--quiet", "--", remote, reference])?;
        self.git(&["rev-parse", "FETCH_HEAD"])
    }
}

pub struct RealRuns {
    pub exe: PathBuf,
    pub repo: PathBuf,
    pub store: Store,
    pub extra: Vec<String>,
}

/// The words of `azci` that start the run of one commit: the form `azci run ci:EVENT` with the commit and the code of the run.
fn run_arguments(word: &str, sha: &str, run: &str) -> Vec<String> {
    ["run", word, "--ref", sha, "--run", run].iter().map(|a| (*a).to_string()).collect()
}

/// The line that says what `azci uninstall --watcher` found: a service that it took away, or none that was there.
fn removal_line(manager_word: &str, unit_name: &str, was_there: bool) -> String {
    if was_there {
        format!("removed the {manager_word} {unit_name}")
    } else {
        format!("no {manager_word} {unit_name} is installed here")
    }
}

impl Runs for RealRuns {
    fn start(&self, word: &str, sha: &str) -> Result<Code, String> {
        let (run, dir) = ci_run::new_run(&self.store)?;
        let log = fs::File::create(dir.join("watch.log")).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut command = Command::new(&self.exe);
        command
            .args(run_arguments(word, sha, &run.to_string()))
            .args(&self.extra)
            .current_dir(&self.repo)
            .env("AZCI_HOME", &self.store.root)
            .envs(crate::nodehome::pairs())
            .stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
            .stderr(Stdio::from(log));
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command.spawn().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        Ok(run)
    }

    fn going(&self, run: Code) -> bool {
        ci_run::is_going(&self.store, run)
    }

    fn stop(&self, run: Code) {
        let _ = ci_run::cancel_run(&self.store, run);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the command

const USAGE: &str = "usage: azci run ci:push --on-push [--remote NAME] [--every SECONDS] [--parallel N] [--manifest FILE] [--once]; azci uninstall --watcher takes the service away";

#[derive(Debug, PartialEq, Eq)]
pub struct Arguments {
    pub word: String,
    pub remote: String,
    pub every: u64,
    pub once: bool,
    pub remove: bool,
    /// The options of `ci run` that the runs get.
    pub extra: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<(Arguments, Vec<String>), String> {
    let mut out = Arguments { word: ci_files::DEFAULT_WORD.to_string(), remote: "origin".to_string(), every: DEFAULT_EVERY_S, once: false, remove: false, extra: Vec::new() };
    let mut notes = Vec::new();
    let mut named = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |what: &str| it.next().cloned().ok_or_else(|| format!("{what} needs a value"));
        match arg.as_str() {
            "--remote" => {
                let remote = value("--remote")?;
                if remote.is_empty() || remote.starts_with('-') || remote.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    return Err(format!("--remote {remote:?}: the name of a remote of this repository"));
                }
                out.remote = remote;
            }
            "--every" => {
                let text = value("--every")?;
                let seconds: u64 = text.parse().map_err(|_| format!("--every {text:?}: a number of seconds"))?;
                out.every = seconds.clamp(LEAST_EVERY_S, MOST_EVERY_S);
                if out.every != seconds {
                    notes.push(format!("--every {seconds} is outside {LEAST_EVERY_S} to {MOST_EVERY_S} seconds: {} is used", out.every));
                }
            }
            "--parallel" | "--manifest" => {
                let text = value(arg)?;
                out.extra.push(arg.clone());
                out.extra.push(text);
            }
            "--once" => out.once = true,
            "--remove" => out.remove = true,
            other if other.starts_with("--") => return Err(format!("unknown option {other}\n{USAGE}")),
            word if word.starts_with("ci:") => {
                if named {
                    return Err("name one ci:push or ci:pr".to_string());
                }
                named = true;
                out.word = word.to_string();
            }
            other => return Err(format!("{other:?}: `azci run ci:push --on-push` follows ci:push or ci:pr\n{USAGE}")),
        }
    }
    if out.once && out.remove {
        return Err("--once and --remove exclude each other".to_string());
    }
    Ok((out, notes))
}

/// Where the watcher keeps what it saw: one file for each repository, remote and event.
pub fn state_file(store: &Store, repo: &Path, remote: &str, word: &str) -> PathBuf {
    let key = service::clean_name(&format!("{}-{remote}-{word}", repo.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
    // two repositories of one name stay apart by a digest of the whole path
    let digest: u32 = repo.display().to_string().bytes().fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
    store.root.join("ci").join("watch").join(format!("{key}-{digest:08x}.state"))
}

/// The unit of the service of this watch.
pub fn unit_of(arguments: &Arguments, repo: &Path, exe: &Path, store: &Store, node_dir: &Path) -> Unit {
    let mut args = vec!["__ci-watch".to_string(), arguments.word.clone(), "--remote".to_string(), arguments.remote.clone(), "--every".to_string(), arguments.every.to_string()];
    args.extend(arguments.extra.iter().cloned());
    let repo_name = repo.file_name().map_or("repo".to_string(), |n| n.to_string_lossy().into_owned());
    Unit {
        name: service::clean_name(&format!("azci-watch-{repo_name}-{}-{}", arguments.remote, arguments.word)),
        program: exe.to_path_buf(),
        args,
        folder: repo.to_path_buf(),
        env: service::env_for(store, node_dir),
        about: format!("azci run {1} --on-push --remote {0} in {2}", arguments.remote, arguments.word, repo.display()),
    }
}

fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).ok_or_else(|| "no home folder".to_string())
}

/// The one line that says what was installed, which port it opens (none) and how to take it away.
pub fn installed_line(manager: Manager, unit: &Unit, arguments: &Arguments) -> String {
    format!(
        "installed the {} {}: it looks at {} every {} s and runs {} for each new commit; it opens no port; remove it with: azci uninstall --watcher {} --remote {}",
        manager.word(),
        unit.name,
        arguments.remote,
        arguments.every,
        arguments.word,
        arguments.word,
        arguments.remote
    )
}

/// `azci run ci:push --on-push ...` and `azci uninstall --watcher ...`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let (arguments, notes) = parse(args)?;
    for note in &notes {
        eprintln!("AzCI: {note}");
    }
    let repo = crate::check::repo_root().ok_or("no .github/workflows here: run it in a checkout")?;
    let repo = crate::runner::checkout_root().unwrap_or(repo);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if arguments.once {
        return once(store, &arguments, &repo, &exe);
    }
    let manager = service::manager_here().ok_or("no service manager on this system\nNext: azci run ci:push --on-push --once, from a timer of your own")?;
    let node_dir = crate::nodehome::node_dir()?;
    let unit = unit_of(&arguments, &repo, &exe, store, &node_dir);
    let home = home_dir()?;
    if arguments.remove {
        // a scheduled task is a service with a name only: it is asked for by that name
        let was_there = service::unit_path(manager, &home, &unit).is_none_or(|file| file.is_file());
        service::remove(manager, &home, &unit, &mut service::run_for_real)?;
        crate::say(&removal_line(manager.word(), &unit.name, was_there));
        return Ok(0);
    }
    service::install(manager, &home, &unit, &mut service::run_for_real).map_err(|why| {
        format!("{why}\nNext: azci run {} --on-push --remote {} --once looks once, from a timer of your own", arguments.word, arguments.remote)
    })?;
    crate::say(&installed_line(manager, &unit, &arguments));
    Ok(0)
}

fn once(store: &Store, arguments: &Arguments, repo: &Path, exe: &Path) -> Result<u8, String> {
    let git = RealGit { repo: repo.to_path_buf() };
    let runs = RealRuns { exe: exe.to_path_buf(), repo: repo.to_path_buf(), store: store.clone(), extra: arguments.extra.clone() };
    let watch = Watch { remote: arguments.remote.clone(), word: arguments.word.clone(), git: &git, runs: &runs };
    let file = state_file(store, repo, &arguments.remote, &arguments.word);
    let mut state = State::load(&file);
    let lines = look(&watch, &mut state)?;
    state.save(&file)?;
    for line in lines {
        crate::say(&line);
    }
    Ok(0)
}

/// The hidden entry of the service: look, wait, look again. A failed look is said once and tried again at the next one.
pub fn serve(store: &Store, args: &[String]) -> Result<u8, String> {
    let (arguments, _) = parse(args)?;
    let repo = std::env::current_dir().map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let git = RealGit { repo: repo.clone() };
    let runs = RealRuns { exe, repo: repo.clone(), store: store.clone(), extra: arguments.extra.clone() };
    let watch = Watch { remote: arguments.remote.clone(), word: arguments.word.clone(), git: &git, runs: &runs };
    let file = state_file(store, &repo, &arguments.remote, &arguments.word);
    let mut last_failure = String::new();
    loop {
        let mut state = State::load(&file);
        match look(&watch, &mut state) {
            Ok(lines) => {
                last_failure.clear();
                if let Err(why) = state.save(&file) {
                    eprintln!("AzCI: {why}");
                }
                for line in lines {
                    crate::say(&line);
                }
            }
            Err(why) if why != last_failure => {
                eprintln!("AzCI: {why}");
                last_failure = why;
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_secs(arguments.every));
    }
}

#[cfg(test)]
#[path = "ci_watch_test.rs"]
mod tests;
