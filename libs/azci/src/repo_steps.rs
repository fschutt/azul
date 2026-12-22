//! What `actions/checkout` gives a job besides the files: a git repository of the commit, for the steps that ask git, and the files of
//! another repository.
//!
//! The files of a job are the ones that git tracks in the checkout, copied without `.git`. A step that runs git gets a repository made for
//! the job: the commit of the checkout with its files (`fetch-depth: 0`: with its history), the branch and the address of its origin, and
//! nothing of the settings, the hooks and the logins of the checkout. Another repository is fetched from GitHub over https without a login, so a
//! private one is refused by GitHub and the step says so. git runs on this machine and not in the guest, which has no network.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use crate::{job_run, system::{self, Ended}};

/// The most time of one git command.
const LIMIT: Duration = Duration::from_secs(900);
const LONGEST_REF: usize = 200;

/// A checkout that is not the files of this checkout at the top of the job's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Other {
    /// `owner/name`, or "this repository".
    pub repository: String,
    /// The folder that is fetched from in place of GitHub: this checkout.
    pub local: Option<PathBuf>,
    pub reference: String,
    /// Below the folder of the job.
    pub path: String,
    pub whole: bool,
}

impl Other {
    /// Whether the reference is a commit and not a name that can move.
    pub fn is_one_commit(&self) -> bool {
        self.reference.len() == 40 && self.reference.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

fn name_fits(repository: &str) -> bool {
    let part = |text: &str| !text.is_empty() && text.len() <= 100 && !text.starts_with(['.', '-']) && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    repository.split_once('/').is_some_and(|(owner, name)| part(owner) && part(name))
}

fn reference_fits(reference: &str) -> bool {
    !reference.is_empty()
        && reference.len() <= LONGEST_REF
        && !reference.starts_with('-')
        && !reference.contains("..")
        && reference.chars().all(|c| c.is_ascii_alphanumeric() || "-_./+".contains(c))
}

/// What the inputs of an `actions/checkout` step ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The files of this checkout at the top of the job's folder. The text is a `ref` that is known only when GitHub runs the job.
    Here(Option<String>),
    Other(Other),
}

/// Reads the inputs of an `actions/checkout` step. An error is a checkout that cannot be made here: its files are not there.
pub fn asked(with: &BTreeMap<String, String>, root: &Path) -> Result<Asked, String> {
    let input = |name: &str| with.get(name).map(|value| value.trim()).unwrap_or("");
    let (repository, path, reference) = (input("repository"), input("path"), input("ref"));
    let path = if path.is_empty() || path == "./" { "." } else { path };
    let whole = input("fetch-depth") == "0";
    if !job_run::plain_relative(path) {
        return Err(format!("the path {path:?} of the checkout is not a folder below the job's"));
    }
    let of_root = |args: &[&str]| git(at(root).args(args)).ok();
    let origin = of_root(&["remote", "get-url", "origin"]).and_then(|url| crate::github::repository(&url));
    let own = repository.is_empty() || expression(repository) == Some("github.repository") || origin.as_ref().is_some_and(|name| name.eq_ignore_ascii_case(repository));
    // the commit that the run is about is the one of this checkout
    let current = reference.is_empty()
        || expression(reference).is_some_and(|text| ["github.sha", "github.ref", "github.ref_name", "github.head_ref"].contains(&text))
        || of_root(&["rev-parse", "HEAD"]).is_some_and(|commit| commit == reference)
        || of_root(&["symbolic-ref", "-q", "HEAD"]).is_some_and(|branch| branch == reference || branch.strip_prefix("refs/heads/") == Some(reference));
    if own && current {
        let here = || Other { repository: "this repository".to_string(), local: Some(root.to_path_buf()), reference: "HEAD".to_string(), path: path.to_string(), whole };
        return Ok(if path == "." { Asked::Here(None) } else { Asked::Other(here()) });
    }
    if own && path == "." {
        return if reference.contains("${{") {
            Ok(Asked::Here(Some(reference.to_string())))
        } else {
            Err(format!("the job starts from this checkout, and the step asks for its ref {reference:?}"))
        };
    }
    let repository = if own { origin.unwrap_or_default() } else { repository.to_string() };
    if !name_fits(&repository) {
        return Err(format!("the repository {repository:?} of the checkout is not known here"));
    }
    let reference = if reference.is_empty() { "HEAD" } else { reference };
    if !reference_fits(reference) {
        return Err(format!("the ref {reference:?} of the checkout of {repository} is not known here"));
    }
    Ok(Asked::Other(Other { repository, local: None, reference: reference.to_string(), path: path.to_string(), whole }))
}

/// The text of a value that is one `${{ }}` and nothing else.
fn expression(value: &str) -> Option<&str> {
    value.strip_prefix("${{")?.strip_suffix("}}").map(str::trim).filter(|text| !text.contains("${{"))
}

/// Takes the settings and the logins of the person from a git that works for a job.
pub(crate) fn without_settings(command: &mut Command) {
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        // no ~/.netrc, and no program that is asked for a login: a workflow of somebody else may name a private repository
        .env("HOME", "/dev/null")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env("LC_ALL", "C")
        // azci may be started by a hook of a repository, which names that repository to every git below it
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");
}

/// Runs git without the settings and the logins of the person, and gives what it printed.
fn git(command: &mut Command) -> Result<String, String> {
    let (log, out) = output_file()?;
    let failed = |e: std::io::Error| format!("git: {e}");
    let errors = out.try_clone().map_err(failed)?;
    without_settings(command);
    command.stdin(Stdio::null()).stdout(out).stderr(errors);
    let ended = system::run_limited_how(command, LIMIT, Duration::from_secs(5)).map_err(failed);
    let said = String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).trim().to_string();
    let _ = std::fs::remove_file(&log);
    match ended? {
        Ended::Code(0) => Ok(said),
        Ended::Limit => Err(format!("git did not end in {} s", LIMIT.as_secs())),
        _ => Err(format!("git: {}", said.lines().last().unwrap_or("it failed and printed nothing"))),
    }
}

/// A new file for the output of one git command: one that is there already is not taken.
fn output_file() -> Result<(PathBuf, std::fs::File), String> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut last = String::new();
    for number in 0..100u32 {
        let path = std::env::temp_dir().join(format!("azci-git-{}-{nanos}-{number}", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) => last = format!("{}: {e}", path.display()),
        }
    }
    Err(last)
}

fn at(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(folder).args(["-c", "core.hooksPath=/dev/null", "-c", "credential.helper="]);
    command
}

/// Takes away what stands at `folder/.git`: a step of the job may have made it, and git on this machine runs the programs that its settings name.
pub(crate) fn without_repository(folder: &Path) -> Result<(), String> {
    let there = folder.join(".git");
    let gone = match std::fs::symlink_metadata(&there) {
        Err(_) => return Ok(()),
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&there),
        Ok(_) => std::fs::remove_file(&there),
    };
    gone.map_err(|e| format!("{}: {e}", there.display()))
}

/// An empty repository in `folder`, and the commit `reference` of `from` in it as `FETCH_HEAD`.
fn fetched(folder: &Path, from: &str, reference: &str, whole: bool) -> Result<String, String> {
    without_repository(folder)?;
    git(at(folder).args(["init", "-q", "--template="]))?;
    // the guest shows one mode for every file, and the times of a file are not the ones of the checkout
    // the threads with which git looks at the files of a large repository end in the guest with a trap
    for (name, value) in [("core.preloadIndex", "false"), ("core.fileMode", "false"), ("core.checkStat", "minimal"), ("core.trustctime", "false"), ("gc.auto", "0")] {
        git(at(folder).args(["config", name, value]))?;
    }
    let mut fetch = at(folder);
    fetch.args(["fetch", "-q"]);
    fetch.args(if whole { vec!["--tags"] } else { vec!["--no-tags", "--depth=1"] });
    git(fetch.arg(from).arg(reference))?;
    git(at(folder).args(["rev-parse", "FETCH_HEAD^{commit}"]))
}

fn address(root: &Path) -> String {
    format!("file://{}", root.display())
}

/// Makes `work`, which has the files of the checkout `root`, a git repository of the commit of `root`. After an error there is none: in a
/// half-made one `git diff --quiet` finds no change.
pub fn give(root: &Path, work: &Path, whole: bool) -> Result<(), String> {
    made(root, work, whole).inspect_err(|_| {
        let _ = without_repository(work);
    })
}

/// What azci puts into the folder of a job, for git's list of files that nobody adds: a job that commits all that is new leaves it out.
pub(crate) static OWN_FILES: &str = "/.azci-job/\n/.azci-github-*\n";

fn made(root: &Path, work: &Path, whole: bool) -> Result<(), String> {
    let commit = fetched(work, &address(root), "HEAD", whole)?;
    let full = git(at(root).args(["symbolic-ref", "-q", "HEAD"])).unwrap_or_default();
    let branch = full.strip_prefix("refs/heads/");
    match branch {
        Some(_) => {
            git(at(work).args(["update-ref", &full, &commit]))?;
            git(at(work).args(["symbolic-ref", "HEAD", &full]))?;
        }
        None => {
            git(at(work).args(["update-ref", "--no-deref", "HEAD", &commit]))?;
        }
    }
    if let Some(name) = git(at(root).args(["remote", "get-url", "origin"])).ok().and_then(|url| crate::github::repository(&url)) {
        // the address without a login that may stand in it
        git(at(work).args(["remote", "add", "origin", &format!("https://github.com/{name}")]))?;
        // a plain `git push` goes to the branch of the run
        if let Some(branch) = branch {
            git(at(work).args(["config", &format!("branch.{branch}.remote"), "origin"]))?;
            git(at(work).args(["config", &format!("branch.{branch}.merge"), &format!("refs/heads/{branch}")]))?;
        }
    }
    let info = work.join(".git/info");
    std::fs::create_dir_all(&info).and_then(|()| std::fs::write(info.join("exclude"), OWN_FILES)).map_err(|e| format!("{}: {e}", info.display()))?;
    // the index has the files of the commit; a change of the checkout that is not committed shows as one
    git(at(work).args(["reset", "-q", "--mixed", &commit]))?;
    // a submodule that is not fetched is an empty folder on GitHub; without the folder git says that it was deleted
    for line in git(at(work).args(["ls-files", "-s"]))?.lines().filter(|line| line.starts_with("160000 ")) {
        let Some((_, path)) = line.split_once('\t') else { continue };
        if job_run::plain_relative(path) && job_run::link_on_the_way(work, path).is_none() {
            let _ = std::fs::create_dir_all(work.join(path));
        }
    }
    Ok(())
}

/// Fetches another checkout into its folder below `work`, and says which commit it is.
pub fn fetch(other: &Other, work: &Path) -> Result<String, String> {
    let named = |why: String| format!("the checkout of {} is not possible: {why}", other.repository);
    if let Some(link) = job_run::link_on_the_way(work, &other.path) {
        return Err(named(format!("{} is a link", link.display())));
    }
    let folder = work.join(&other.path);
    std::fs::create_dir_all(&folder).map_err(|e| named(e.to_string()))?;
    let from = match &other.local {
        Some(root) => address(root),
        None => format!("https://github.com/{}", other.repository),
    };
    let files = || {
        let commit = fetched(&folder, &from, &other.reference, other.whole)?;
        git(at(&folder).args(["checkout", "-q", "--force", "--detach", &commit]))?;
        Ok(commit)
    };
    files().map_err(|why| {
        let _ = without_repository(&folder);
        named(why)
    })
}

#[cfg(test)]
#[path = "repo_steps_test.rs"]
mod tests;
