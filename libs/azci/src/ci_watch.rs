//! `azci run ci:push --on-push [--remote origin] [--every S]`: a new commit on the remote is run as it arrives.
//!
//! The watcher asks the remote for its branches (`ci:push`) or its pull requests (`ci:pr`) with `git ls-remote`, a call over the git
//! transport. A ref that has a new commit gets a run of `azci run` for that commit. The run that still goes for the commit that the ref
//! held is stopped first. At most [`MOST_RUNS_GOING`] runs go at once: a ref that is new while they go waits, stays unseen and is taken
//! at a later look. A pull request runs when its author is the owner of the repository, the account that `gh` is logged in with, or an
//! account that `--accept ACCOUNTS` adds; `--accept any` runs the pull requests of every account. The watcher asks `gh` once for the
//! author of a head that is new, keeps the answer with the head, and asks at most [`MOST_AUTHOR_ASKS`] times in one look. The first
//! look only notes what is there: the commits that exist when the watch starts stay unrun.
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
/// The most runs of the watcher that go at the same time.
pub const MOST_RUNS_GOING: usize = 2;
/// The most questions for the author of a pull request that one look asks `gh`.
pub const MOST_AUTHOR_ASKS: usize = 10;
/// The most accounts that `--accept` names.
pub const MOST_ACCOUNTS: usize = 50;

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
    /// The account that opened each pull request, with the head it was asked for: a head is asked once.
    pub authors: BTreeMap<String, (String, String)>,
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
        for (name, (sha, login)) in &self.authors {
            out.push_str(&format!("author\t{name}\t{sha}\t{login}\n"));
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
                ["author", name, sha, login] if state.authors.len() < MOST_REFS => {
                    state.authors.insert((*name).to_string(), ((*sha).to_string(), (*login).to_string()));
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
        if fine_sha && wanted && ref_name_is_fine(name) && out.len() < MOST_REFS {
            out.insert(name.to_string(), sha.to_string());
        }
    }
    out
}

/// Whether a ref name follows the rules of `git check-ref-format`: printable characters other than space, `~`, `^`, `:`, `?`, `*`, `[` and
/// backslash; the sequences `..`, `@{` and `//` stay out; every component starts with a character other than a dot and ends with
/// something other than `.lock`; the name ends in a character other than a dot or a slash.
pub fn ref_name_is_fine(name: &str) -> bool {
    if name.is_empty() || name == "@" || name.chars().any(|c| c.is_control() || c == ' ' || "~^:?*[\\".contains(c)) {
        return false;
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") || name.ends_with('/') || name.ends_with('.') {
        return false;
    }
    name.split('/').all(|part| !part.starts_with('.') && !part.ends_with(".lock"))
}

/// What is asked of git.
pub trait Git {
    /// The answer of `git ls-remote` for the branches or the pull requests of the remote.
    fn ls_remote(&self, remote: &str, pull_requests: bool) -> Result<String, String>;
    /// Brings the commit of the ref to this repository, and says which commit it is.
    fn fetch(&self, remote: &str, reference: &str) -> Result<String, String>;
    /// The account that opened the pull request of a ref `refs/pull/N/head`.
    fn author(&self, remote: &str, reference: &str) -> Result<String, String>;
    /// The account that owns the repository of the remote.
    fn owner(&self, remote: &str) -> Result<String, String>;
    /// The account that `gh` is logged in with.
    fn login(&self) -> Result<String, String>;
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
    pub accept: &'a Accepted,
}

/// Whose pull requests run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    /// `--accept any`: the pull requests of every account run.
    pub any: bool,
    /// The accounts that run otherwise: the owner of the repository, the login of `gh` and the accounts of `--accept`.
    pub accounts: Vec<String>,
}

fn push_account(list: &mut Vec<String>, name: &str) {
    if !list.iter().any(|known| known.eq_ignore_ascii_case(name)) {
        list.push(name.to_string());
    }
}

/// The accounts whose pull requests run, and the lines to say when the watcher starts. The owner comes from the address of the remote,
/// the login from one call of `gh`; a login that `gh` fails to name leaves the owner alone, told in one line.
pub fn accepted(extra: &[String], any: bool, remote: &str, git: &dyn Git) -> (Accepted, Vec<String>) {
    if any {
        return (Accepted { any: true, accounts: Vec::new() }, Vec::new());
    }
    let mut lines = Vec::new();
    let mut accounts = Vec::new();
    let owner = git.owner(remote);
    match &owner {
        Ok(name) => push_account(&mut accounts, name),
        Err(why) => lines.push(format!("the owner of {remote} is unknown ({why})")),
    }
    match git.login() {
        Ok(name) => push_account(&mut accounts, &name),
        Err(why) => lines.push(format!(
            "your own account is unknown ({why}): {}",
            if owner.is_ok() { "the pull requests of the owner of the repository run" } else { "the pull requests of the accounts of --accept run" }
        )),
    }
    for name in extra {
        push_account(&mut accounts, name);
    }
    if accounts.is_empty() {
        lines.push("the pull requests of no account run: --accept ACCOUNTS names accounts".to_string());
    } else {
        lines.push(format!("pull requests of {} run here", accounts.join(", ")));
    }
    (Accepted { any: false, accounts }, lines)
}

fn short(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

/// `1 ref`, `2 refs`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The first three refs of a list, and how many more there are.
fn named(refs: &[&str]) -> String {
    let shown: Vec<&str> = refs.iter().copied().take(3).collect();
    if refs.len() > shown.len() {
        format!("{} and {} more", shown.join(", "), refs.len() - shown.len())
    } else {
        shown.join(", ")
    }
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
    if pull_requests && watch.accept.any {
        lines.push("pull requests of every account run here".to_string());
    }
    let Some(before) = state.seen.clone() else {
        lines.push(format!("{}: {} {} are there; a new commit on one of them runs {}", watch.remote, current.len(), if pull_requests { "pull requests" } else { "branches" }, watch.word));
        state.seen = Some(current);
        return Ok(lines);
    };
    let mut seen = before.clone();
    let (mut waiting, mut unasked, mut unknown): (Vec<&str>, Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new(), Vec::new());
    let (mut asked, mut unknown_why) = (0usize, String::new());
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
        // the runs that go are counted at each ref: a run that ended frees its place
        if state.active.values().filter(|active| watch.runs.going(active.run)).count() >= MOST_RUNS_GOING {
            waiting.push(reference);
            continue;
        }
        if pull_requests && !watch.accept.any {
            // the answer for a head is kept with it: one call of gh for each head
            let known = state.authors.get(reference).filter(|(head, _)| head == sha).map(|(_, login)| login.clone());
            let author = match known {
                Some(login) => login,
                None => {
                    if asked >= MOST_AUTHOR_ASKS {
                        unasked.push(reference);
                        continue;
                    }
                    asked += 1;
                    match watch.git.author(&watch.remote, reference) {
                        Ok(login) => {
                            state.authors.insert(reference.clone(), (sha.clone(), login.clone()));
                            login
                        }
                        Err(why) => {
                            if unknown.is_empty() {
                                unknown_why = why;
                            }
                            unknown.push(reference);
                            continue;
                        }
                    }
                }
            };
            if !watch.accept.accounts.iter().any(|name| name.eq_ignore_ascii_case(&author)) {
                lines.push(format!("{reference}: {} is by {author}, who is not one of {}: not run (--accept {author} adds the account)", short(sha), watch.accept.accounts.join(", ")));
                seen.insert(reference.clone(), sha.clone());
                continue;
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
    if !waiting.is_empty() {
        lines.push(format!("waiting for a free place among {MOST_RUNS_GOING} runs: {} ({}); they are taken at a later look", counted(waiting.len(), "ref", "refs"), named(&waiting)));
    }
    if !unasked.is_empty() {
        lines.push(format!("waiting for the question of their author, {MOST_AUTHOR_ASKS} for each look: {} ({}); they are taken at a later look", counted(unasked.len(), "pull request", "pull requests"), named(&unasked)));
    }
    if !unknown.is_empty() {
        lines.push(format!("the author is unknown ({unknown_why}): {} ({}); they are asked again at the next look", counted(unknown.len(), "pull request", "pull requests"), named(&unknown)));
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
    state.authors.retain(|name, (head, _)| current.get(name) == Some(head));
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

    fn author(&self, remote: &str, reference: &str) -> Result<String, String> {
        let number = reference.strip_prefix("refs/pull/").and_then(|rest| rest.strip_suffix("/head")).ok_or_else(|| format!("{reference} is not a pull request"))?;
        let repository = self.repository(remote)?;
        gh_account(&["pr", "view", number, "--repo", &repository, "--json", "author", "--jq", ".author.login"])
    }

    fn owner(&self, remote: &str) -> Result<String, String> {
        let repository = self.repository(remote)?;
        repository.split_once('/').map(|(owner, _)| owner.to_string()).ok_or_else(|| format!("{repository} has no owner"))
    }

    fn login(&self) -> Result<String, String> {
        gh_account(&["api", "user", "--jq", ".login"])
    }
}

impl RealGit {
    /// `OWNER/NAME` of the remote; the question of the author goes to GitHub, so the address is a github.com one.
    fn repository(&self, remote: &str) -> Result<String, String> {
        let url = self.git(&["remote", "get-url", "--", remote])?;
        github_repository(&url).ok_or_else(|| format!("the address of {remote} ({url}) is not a github.com repository: --accept any runs the pull requests of every account without the question of the author"))
    }
}

/// The account that one call of `gh` names.
fn gh_account(args: &[&str]) -> Result<String, String> {
    let out = Command::new("gh")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("gh: {e}; install the GitHub command line and log in with `gh auth login`"))?;
    if !out.status.success() {
        return Err(format!("gh: {}", String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("failed")));
    }
    let login = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !account_is_fine(&login) {
        return Err(format!("gh named {login:?}, which is not the name of an account"));
    }
    Ok(login)
}

/// `OWNER/NAME` of a remote address on github.com: `https://github.com/o/n(.git)`, `git@github.com:o/n(.git)` or `ssh://git@github.com/o/n`.
pub fn github_repository(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = ["https://github.com/", "http://github.com/", "ssh://git@github.com/", "git@github.com:", "git://github.com/"].iter().find_map(|prefix| url.strip_prefix(prefix))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let fine = |part: &str| !part.is_empty() && part.len() <= 100 && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (fine(owner) && fine(name)).then(|| format!("{owner}/{name}"))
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

const USAGE: &str = "usage: azci run ci:push --on-push [--remote NAME] [--every SECONDS] [--accept ACCOUNTS] [--parallel N] [--manifest FILE] [--once]; azci uninstall --watcher takes the service away";

#[derive(Debug, PartialEq, Eq)]
pub struct Arguments {
    pub word: String,
    pub remote: String,
    pub every: u64,
    pub once: bool,
    pub remove: bool,
    /// `--accept ACCOUNTS`: accounts that run besides the owner of the repository and the login of `gh`.
    pub accept: Vec<String>,
    /// `--accept any`: the pull requests of every account run.
    pub any: bool,
    /// The options of `ci run` that the runs get.
    pub extra: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<(Arguments, Vec<String>), String> {
    let mut out = Arguments { word: ci_files::DEFAULT_WORD.to_string(), remote: "origin".to_string(), every: DEFAULT_EVERY_S, once: false, remove: false, accept: Vec::new(), any: false, extra: Vec::new() };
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
            "--accept" => {
                let text = value("--accept")?;
                for account in text.split(',').map(str::trim).filter(|account| !account.is_empty()) {
                    if account.eq_ignore_ascii_case("any") {
                        out.any = true;
                        continue;
                    }
                    if !account_is_fine(account) {
                        return Err(format!("--accept {account:?}: the name of an account on GitHub (letters, digits, - _ [ ] /)"));
                    }
                    if out.accept.len() >= MOST_ACCOUNTS {
                        notes.push(format!("--accept names more than {MOST_ACCOUNTS} accounts: the first {MOST_ACCOUNTS} are used"));
                        break;
                    }
                    if !out.accept.iter().any(|known| known.eq_ignore_ascii_case(account)) {
                        out.accept.push(account.to_string());
                    }
                }
                if out.accept.is_empty() && !out.any {
                    return Err("--accept needs the name of an account, or any".to_string());
                }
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
    if out.any && !out.accept.is_empty() {
        return Err("--accept any runs the pull requests of every account: leave the names of accounts out".to_string());
    }
    if (out.any || !out.accept.is_empty()) && ci_files::event_of(&out.word).is_ok_and(|event| event == "push") {
        return Err("--accept chooses the pull requests that run: name ci:pr".to_string());
    }
    Ok((out, notes))
}

/// Whether the text can be the login of an account on GitHub (an app has `[bot]` or `app/` in its name).
fn account_is_fine(text: &str) -> bool {
    !text.is_empty() && text.len() <= 64 && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '[' | ']' | '/'))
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
    if arguments.any {
        args.extend(["--accept".to_string(), "any".to_string()]);
    } else if !arguments.accept.is_empty() {
        args.extend(["--accept".to_string(), arguments.accept.join(",")]);
    }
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

/// The accounts of a watch of pull requests, asked once when the watcher starts, and the lines that say who runs. A watch of branches
/// answers the default `Accepted`.
pub fn policy(arguments: &Arguments, git: &dyn Git) -> (Accepted, Vec<String>) {
    if ci_files::event_of(&arguments.word).is_ok_and(|event| event == "pull_request") {
        accepted(&arguments.accept, arguments.any, &arguments.remote, git)
    } else {
        (Accepted::default(), Vec::new())
    }
}

fn once(store: &Store, arguments: &Arguments, repo: &Path, exe: &Path) -> Result<u8, String> {
    let git = RealGit { repo: repo.to_path_buf() };
    let runs = RealRuns { exe: exe.to_path_buf(), repo: repo.to_path_buf(), store: store.clone(), extra: arguments.extra.clone() };
    let (accept, start) = policy(arguments, &git);
    for line in start {
        crate::say(&line);
    }
    let watch = Watch { remote: arguments.remote.clone(), word: arguments.word.clone(), git: &git, runs: &runs, accept: &accept };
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
    let (accept, start) = policy(&arguments, &git);
    for line in start {
        crate::say(&line);
    }
    let watch = Watch { remote: arguments.remote.clone(), word: arguments.word.clone(), git: &git, runs: &runs, accept: &accept };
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
