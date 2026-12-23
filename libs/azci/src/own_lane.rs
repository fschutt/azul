//! The own lane: the jobs of a repository that the person at this machine put on its list run on the machine itself, with its own compilers
//! and its warm build folders.
//!
//! `azci native allow repo OWNER/NAME` puts the repository there. Then `azci run ci:push --native` runs the jobs of its workflows here, and
//! `azci run --native -- 'COMMAND'` one command. What is on the list is the repository that the `origin` of the checkout names; a repository
//! that is not there, a pull request and a job that came from another machine stay in the WASM lane.
//!
//! A workflow job runs in a place: a checkout of azci's own below `places` of its folder, at exactly the commit of the run. Before a job
//! everything goes that is not a file of the commit, but for the folders that a build tool marks as a cache (`CACHEDIR.TAG`, as cargo does for
//! `target`). So the next commit compiles what it changed.
//!
//! One number says how much of the disk azci may hold for this lane, the compile cache, the build folders and the files of its jobs together:
//! `AZCI_DISK_MAX_MB`, else `[disk] max_mb` of ci.toml, else a third of the disk. A fifth of it is the compile cache's and a tenth the jobs'. When
//! the build folders are over the rest, those that were used longest ago go first, and the compile cache fills them again. A place holds one job at a time. `env: AZCI_PLACE: NAME` of a job names the place;
//! jobs of one name take turns and share its build folders, jobs of two names run side by side.
//!
//! The steps get the short list of variables that native steps get, and never one that looks like a secret. `sudo` and its like are never the
//! real ones.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::{
    ci_run::Fate,
    dircache::Listing,
    follow::{self, StepLine},
    job::{Job, Spec, State, Status, Store},
    job_run::{self, StepReport},
    native_linux, nodejs, own_box, own_limits, private, runner,
    system::{self, Ended},
    verdict::{JobVerdict, Lane},
    workflow::{self, Workflow},
};

/// The variable of a job that names its place.
pub static PLACE_VARIABLE: &str = "AZCI_PLACE";
/// The place of a job that names none.
static DEFAULT_PLACE: &str = "build";
/// The folder of the places, in the folder of the store.
const PLACES: &str = "places";
/// The file in the folder of a job that makes it a command of this lane: the folder that the command runs in.
const FOLDER_FILE: &str = "own-folder";
/// The file in the folder of a job that marks a workflow job of this lane.
const PLACE_FILE: &str = "own-place";
/// The file in the folder of a job with the number of the process group that runs for it now.
const GROUP_FILE: &str = "own-group";
/// The mark of a folder that a build tool can make again.
const CACHE_MARK: &str = "CACHEDIR.TAG";
/// How long a job waits for its place.
const MOST_WAIT: Duration = Duration::from_secs(12 * 3600);
/// How long a command has to end after the first signal.
pub const GRACE: Duration = Duration::from_secs(3);
/// How long a command that names no limit may run.
const COMMAND_LIMIT: Duration = Duration::from_secs(24 * 3600);
const BEAT_EVERY: Duration = Duration::from_secs(1);
const MOST_CONTROL_BYTES: u64 = 4096;
/// How far below the top of a checkout a build folder is looked for.
const MOST_DEEP: usize = 5;
/// What the compile cache did for a job, in the folder of the job.
const CACHE_LOG: &str = "rustc-cache.log";
const MOST_CACHE_LOG_BYTES: u64 = 16 << 20;

// ---------------------------------------------------------------------------------------------------------------
// who may

/// The repository of the checkout when the person at this machine put it on the list, else the line to type.
pub fn admitted(root: &Path, checkout: &Path) -> Result<String, String> {
    admitted_from(root, checkout, "origin")
}

/// [`admitted`] for the repository that the remote `remote` of the checkout names: what a watcher follows is what runs.
pub fn admitted_from(root: &Path, checkout: &Path, remote: &str) -> Result<String, String> {
    if native_linux::current_uid() == 0 {
        return Err("a native job does not start as root: run azci as a user of its own on this machine".to_string());
    }
    let repo = git_line(checkout, &["remote", "get-url", "--", remote])
        .ok()
        .and_then(|url| crate::github::repository(&url))
        .ok_or_else(|| format!("--native runs the jobs of a repository on the list of this machine, and the remote {remote} of this checkout names none on github.com"))?
        .to_ascii_lowercase();
    let (list, why) = native_linux::read(root);
    if list.repos.contains(&repo) {
        return not_of_a_job(&list.repos, checkout).map(|()| repo);
    }
    let counted = why.map(|why| format!(" ({why})")).unwrap_or_default();
    Err(format!("{repo} is not on the list of this machine{counted}. Its jobs run natively after: azci native allow repo {repo}"))
}

/// A repository inside of a checkout where native jobs run can be the work of a job: its address, its settings and its list of objects are then the
/// words of that job. Only what the outer repository knows runs from there: a submodule of it and a worktree of it.
fn not_of_a_job(repos: &[String], checkout: &Path) -> Result<(), String> {
    let (top, _) = checkout_with(checkout)?;
    for above in top.ancestors().skip(1).filter(|above| fs::symlink_metadata(above.join(".git")).is_ok()) {
        let named = git_line(above, &["remote", "get-url", "--", "origin"]).ok().and_then(|url| crate::github::repository(&url));
        if !named.is_some_and(|name| repos.contains(&name.to_ascii_lowercase())) {
            continue;
        }
        let known = common_folder(&top).is_some_and(|own| common_folder(above) == Some(own))
            || top.strip_prefix(above).is_ok_and(|below| submodules(above).iter().any(|(path, there)| *there && path == below));
        if !known {
            return Err(format!("{} is a repository inside of {} and no submodule or worktree of it: a job there could have made it, so nothing runs natively from it", top.display(), above.display()));
        }
    }
    Ok(())
}

/// Whether a run may use this lane for the ref it is for: a pull request holds what somebody else wrote.
pub fn takes_event(event: Option<&str>, full_ref: Option<&str>) -> Result<(), String> {
    let pulls = event.is_some_and(|name| name.starts_with("pull_request")) || full_ref.is_some_and(|name| name.starts_with("refs/pull/"));
    if pulls {
        return Err("--native is for commits of the repository itself: a pull request runs in the WASM lane".to_string());
    }
    Ok(())
}

/// Whether a ref holds commits of somebody else: a pull request, or a branch of another remote than origin.
fn is_foreign(reference: &str) -> bool {
    match reference.strip_prefix("refs/remotes/") {
        Some(rest) => rest.strip_prefix("origin/").is_none_or(|name| ["pr/", "pull/", "pulls/", "pull-requests/", "merge-requests/"].iter().any(|word| name.starts_with(word))),
        None => reference.starts_with("refs/pull/") || reference.starts_with("refs/merge-requests/") || reference.starts_with("refs/azci/watch/pull"),
    }
}

/// What was fetched last into each worktree of the clone: git writes one FETCH_HEAD for each, and a run has a worktree of its own.
fn fetched_into(checkout: &Path) -> Result<String, String> {
    let common = checkout.join(git_line(checkout, &["rev-parse", "--git-common-dir"])?);
    let others = fs::read_dir(common.join("worktrees")).into_iter().flatten().flatten().map(|entry| entry.path());
    Ok(std::iter::once(common.clone()).chain(others).filter_map(|folder| fs::read_to_string(folder.join("FETCH_HEAD")).ok()).collect::<Vec<_>>().join("\n"))
}

/// Refuses a commit that this clone knows from a pull request or from another remote only. One that no ref holds is the person's own.
pub fn own_commit(checkout: &Path, sha: &str) -> Result<(), String> {
    let refs = git_line(checkout, &["for-each-ref", "--format=%(refname)", "--contains", sha])?;
    // a pull request that was fetched and has no name yet
    let fetched = fetched_into(checkout)?;
    let of_a_pull = |line: &str| line.starts_with(sha) && ["refs/pull/", "refs/merge-requests/"].iter().any(|word| line.contains(word));
    if refs.is_empty() && fetched.lines().any(of_a_pull) {
        return Err(format!("{} was fetched from a pull request: a commit of somebody else runs in the WASM lane", crate::textfmt::id8(sha)));
    }
    match refs.lines().next() {
        Some(first) if refs.lines().all(is_foreign) => Err(format!("{} is known here from {first} only: a commit of somebody else runs in the WASM lane", crate::textfmt::id8(sha))),
        _ => Ok(()),
    }
}

/// What becomes of a job in this lane: as in the WASM lane where its own condition, a step that publishes or another system decide, and else it
/// runs. What only GitHub has stays with GitHub.
pub fn fate(workflow: &Workflow, job: &workflow::Job, verdict: Option<&JobVerdict>, listing: &Listing) -> Fate {
    match crate::ci_run::fate_of(workflow, job, None, listing) {
        Fate::Run if unmet(job).is_some() => Fate::Block(unmet(job).unwrap_or_default()),
        Fate::Run => match verdict {
            Some(v) if v.lane == Lane::GitHubOnly => Fate::Lane(format!("{}: {}", v.lane.phrase(), crate::ci_run::first_blocker(v))),
            _ => Fate::Run,
        },
        other => other,
    }
}

/// What a job asks for that a machine itself does not give: its steps would run without it, and their result would say nothing.
pub fn unmet(job: &workflow::Job) -> Option<String> {
    if !job.services.is_empty() {
        Some("it has services:, which azci starts for jobs in WASM".to_string())
    } else if job.container {
        Some("it names a container:, and a native job runs on the machine itself".to_string())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the place of a job

/// The name of a place: letters, digits, `-` and `_`.
fn is_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The place that the variables of a job name.
pub fn place_of(env: &[(String, String)]) -> Result<String, String> {
    match env.iter().rev().find(|(name, _)| name == PLACE_VARIABLE) {
        None => Ok(DEFAULT_PLACE.to_string()),
        Some((_, name)) if is_name(name) => Ok(name.clone()),
        Some((_, name)) => Err(format!("{PLACE_VARIABLE}: {name:?}: a place is named with letters, digits, - and _")),
    }
}

/// A checkout of this lane, held by one job.
#[derive(Debug)]
pub struct Place {
    pub dir: PathBuf,
    _held: fs::File,
}

/// The variables that name a repository to every git below them (`git rev-parse --local-env-vars`): a hook, `git rebase -x` and a shell alias
/// of git set them. A git of this lane that kept them would work on the repository of the person instead of the place.
static OF_A_REPOSITORY: [&str; 15] = [
    "GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE", "GIT_PREFIX", "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT", "GIT_SHALLOW_FILE", "GIT_GRAFT_FILE", "GIT_REPLACE_REF_BASE", "GIT_IMPLICIT_WORK_TREE",
];

/// Whether this process was told a repository.
pub fn names_a_repository() -> bool {
    OF_A_REPOSITORY.iter().any(|name| std::env::var_os(name).is_some())
}

/// Starts this command again without the variables of a repository: every git of the run then finds the repository of the folder it is in.
pub fn again_without_a_named_repository() -> Result<u8, String> {
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command.args(std::env::args_os().skip(1));
    OF_A_REPOSITORY.iter().for_each(|name| drop(command.env_remove(name)));
    let status = command.status().map_err(|e| format!("starting azci again: {e}"))?;
    Ok(status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1))
}

/// The checkout that a folder is in, and the way from its top to the folder.
fn checkout_with(folder: &Path) -> Result<(PathBuf, PathBuf), String> {
    let prefix = git_line(folder, &["rev-parse", "--show-prefix"])?;
    Ok((PathBuf::from(git_line(folder, &["rev-parse", "--show-toplevel"])?), PathBuf::from(prefix.trim_end_matches('/'))))
}

/// How the repository of a person is stored, as settings without a login, a program or an address with a token.
pub fn plain_settings(files: &Path) -> String {
    let asked = git_line(files, &["config", "--local", "--get-regexp", "^(extensions\\..*|core\\.(repositoryformatversion|filemode|bare|ignorecase|symlinks|precomposeunicode|sparsecheckout|sparsecheckoutcone))$"]).unwrap_or_default();
    let mut out = String::new();
    for (name, value) in asked.lines().filter_map(|line| line.split_once(' ')) {
        let plain = |text: &str| text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if let Some((part, key)) = name.split_once('.').filter(|(part, key)| plain(part) && plain(key) && plain(value)) {
            out.push_str(&format!("[{part}]\n\t{key} = {value}\n"));
        }
    }
    let url = address_of(files).ok().filter(|url| url.starts_with("https://github.com/")).unwrap_or_default();
    out + &format!("[remote \"origin\"]\n\turl = {url}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n")
}

/// The submodules of a checkout from its top, also those of submodules, and whether each one was fetched. git looks for a repository in the
/// folder of any of them.
pub fn submodules(files: &Path) -> Vec<(PathBuf, bool)> {
    let (mut found, mut todo) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(at) = todo.pop() {
        let list = git(&files.join(&at), &["ls-files", "--stage", "-z"]).unwrap_or_default();
        let named = list.split(|b| *b == 0).filter(|line| line.starts_with(b"160000 ")).filter_map(|line| file_name(line.splitn(2, |b| *b == b'\t').nth(1)?).ok());
        let all: Vec<(PathBuf, bool)> = named.map(|name| at.join(name)).map(|path| (path.clone(), fs::symlink_metadata(files.join(path).join(".git")).is_ok())).collect();
        todo.extend(all.iter().filter(|(_, there)| *there).map(|(path, _)| path.clone()));
        found.extend(all);
    }
    found
}

/// The folder of the repository that a worktree belongs to.
pub fn common_folder(files: &Path) -> Option<PathBuf> {
    git_line(files, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok().map(PathBuf::from)
}

/// git in `dir`, which starts no program that somebody's settings name.
pub(crate) fn git_command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    OF_A_REPOSITORY.iter().for_each(|name| drop(command.env_remove(name)));
    // the settings of the person name hooks and filters of theirs: none of them starts over the files of a job
    command.env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false"]);
    command.arg("-C").arg(dir);
    command
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = git_command(dir).args(args).stdin(Stdio::null()).output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn git_line(dir: &Path, args: &[&str]) -> Result<String, String> {
    git(dir, args).map(|out| String::from_utf8_lossy(&out).trim().to_string())
}

fn is_commit(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The commit that the checkout is at, in full.
pub fn head_of(checkout: &Path) -> Result<String, String> {
    git_line(checkout, &["rev-parse", "--verify", "HEAD^{commit}"]).and_then(|sha| if is_commit(&sha) { Ok(sha) } else { Err(format!("{sha:?} is no commit")) })
}

/// The first line of the message of the commit that the checkout is at; empty where git does not say.
pub fn subject_of(checkout: &Path) -> String {
    git_line(checkout, &["log", "-1", "--format=%s"]).unwrap_or_default()
}

/// How many files of the checkout differ from its commit: a job of this lane runs the commit.
pub fn changed_files(checkout: &Path) -> usize {
    git(checkout, &["status", "--porcelain", "-z", "--untracked-files=no"]).map_or(0, |out| out.split(|b| *b == 0).filter(|line| !line.is_empty()).count())
}

impl Place {
    /// Puts the checkout on the branch of the run, as the checkout of GitHub does: a plain `git push` goes there.
    pub fn on_branch(&self, branch: &str, sha: &str) -> Result<(), String> {
        let full = format!("refs/heads/{branch}");
        git(&self.dir, &["update-ref", &full, sha])?;
        git(&self.dir, &["symbolic-ref", "HEAD", &full])?;
        git(&self.dir, &["config", &format!("branch.{branch}.remote"), "origin"])?;
        git(&self.dir, &["config", &format!("branch.{branch}.merge"), &full]).map(|_| ())
    }

    /// Takes the place `name` for `repo` and puts the commit `sha` of the repository at `from` into it. Waits while another job has it, and says so.
    /// `stop` is asked while it waits.
    #[allow(clippy::too_many_arguments)]
    pub fn take(root: &Path, from: &Path, repo: &str, sha: &str, name: &str, wait: Duration, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Place, String> {
        if !is_commit(sha) {
            return Err(format!("{sha:?} is no commit"));
        }
        let folder = root.join(PLACES).join(repo.replace('/', "--"));
        private::make_folder(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let lock = folder.join(format!("{name}.lock"));
        // a lock that is free can look taken for a moment: a program that starts right now has the open file until its exec
        let held = match crate::fsio::lock_file_for(&lock, Duration::from_secs(2).min(wait))? {
            Some(held) => held,
            None => {
                say(&format!("another job has the place {name}: this one waits for it"));
                let began = Instant::now();
                loop {
                    if let Some(held) = crate::fsio::lock_file_for(&lock, Duration::from_secs(1).min(wait))? {
                        break held;
                    }
                    if stop() {
                        return Err("the job was cancelled while it waited for its place".to_string());
                    }
                    if began.elapsed() >= wait {
                        return Err(format!("the place {name} was not free for {} s", wait.as_secs()));
                    }
                }
            }
        };
        let dir = folder.join(name);
        // the box of the last job of the place, when its azci was killed: as long as it stands, its programs write here
        let stands = box_file(&dir);
        if let Ok(last) = crate::fsio::read_text_capped(&stands, 4096) {
            if !own_box::gone_from(last.trim()) {
                return Err(format!("the place {}: the box of its last job ({}) does not end, and nothing runs beside it", dir.display(), last.trim()));
            }
            let _ = fs::remove_file(&stands);
        }
        // what lies behind a link is not azci's
        if [&folder, &dir].iter().any(|at| fs::symlink_metadata(at).is_ok_and(|meta| meta.file_type().is_symlink())) {
            return Err(format!("the place {} is a link: remove it", dir.display()));
        }
        let source = Source::of(from, sha)?;
        if let Err(why) = prepare(&dir, &source, sha, say) {
            // a job can leave a folder that nobody may write, or a repository that git does not read: the place is made anew, once
            say(&format!("the place {} is made anew: {why}", dir.display()));
            remove_tree(&dir).and_then(|()| prepare(&dir, &source, sha, say)).map_err(|why| format!("the place {}: {why}", dir.display()))?;
        }
        let _ = private::write(&used_file(&dir), "");
        for line in make_room(&root.join(PLACES), &dir, Room::here(root).places, short_of(system::disk_kb(root))) {
            say(&line);
        }
        Ok(Place { dir, _held: held })
    }
}

/// The clone of the person that a commit is taken from.
struct Source {
    /// The folder with its objects.
    common: PathBuf,
    /// The address of its origin.
    url: String,
}

/// The address of the repository without a login that the address of the clone can hold: it is written where a job reads it.
fn address_of(clone: &Path) -> Result<String, String> {
    let url = git_line(clone, &["remote", "get-url", "origin"])?;
    Ok(crate::github::repository(&url).map_or(url, |name| format!("https://github.com/{name}")))
}

impl Source {
    fn of(from: &Path, sha: &str) -> Result<Source, String> {
        git(from, &["cat-file", "-e", &format!("{sha}^{{commit}}")]).map_err(|_| format!("the clone {} has no commit {sha}", from.display()))?;
        Ok(Source { common: PathBuf::from(git_line(from, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?), url: address_of(from)? })
    }
}

/// Makes `dir` the checkout of `sha`. The objects are read from the clone, so a new commit costs no copy of the history.
fn prepare(dir: &Path, source: &Source, sha: &str, say: &mut dyn FnMut(&str)) -> Result<(), String> {
    let Source { common, url } = source;
    let own = dir.join(".git");
    let there = fs::symlink_metadata(&own);
    // a link leads to the repository of somebody else, and what follows would write there
    if there.as_ref().is_ok_and(|meta| !meta.is_dir()) {
        return Err("its .git is no folder".to_string());
    }
    // the repository of the place is made anew: nothing that a job wrote there is obeyed, and no link of it is followed. The list of the files with
    // their times is the one that azci kept beside the place, so that what is the same is not written again
    let mut index = None;
    if there.is_ok() {
        index = fs::read(index_file(dir)).ok();
        remove_tree(&own)?;
    }
    private::make_folder(dir).map_err(|e| e.to_string())?;
    git(dir, &["init", "-q", "--template=", if sha.len() == 64 { "--object-format=sha256" } else { "--object-format=sha1" }])?;
    settle(&own, url, sha.len() == 64)?;
    if let Some(index) = &index {
        crate::fsio::write_whole(&own.join("index"), index)?;
    }
    let info = own.join("objects/info");
    fs::create_dir_all(&info).map_err(|e| format!("{}: {e}", info.display()))?;
    let objects = common.join("objects");
    crate::fsio::write_whole(&info.join("alternates"), format!("{}\n", objects.display()))?;
    // the history of a clone with a cut history ends where the clone says
    match fs::read(common.join("shallow")) {
        Ok(cut) => crate::fsio::write_whole(&own.join("shallow"), cut)?,
        Err(_) => {
            let _ = fs::remove_file(own.join("shallow"));
        }
    }
    // a file that a job told git not to look at would stay as that job left it
    if index.is_some() && git(dir, &["ls-files", "-v"])?.split(|b| *b == b'\n').any(|line| line.first().is_some_and(|mark| *mark != b'H')) {
        fs::remove_file(own.join("index")).map_err(|e| format!("the index: {e}"))?;
    }
    git(dir, &["checkout", "-q", "--force", "--detach", sha])?;
    let kept = sweep(dir)?;
    fs::copy(own.join("index"), index_file(dir)).map_err(|e| crate::fsio::io_error(&own, &e))?;
    if head_of(dir)? != sha {
        return Err(format!("it is not at {sha}"));
    }
    let kept = if kept.is_empty() { "nothing is kept from the job before".to_string() } else { format!("kept from the jobs before: {}", kept.join(", ")) };
    say(&format!("{} is at {}; {kept}", dir.display(), crate::textfmt::id8(sha)));
    Ok(())
}

/// The settings of the repository of a place, written before each job: a job can set what the next one would obey (hooks, a sparse checkout,
/// another work tree).
fn settle(own: &Path, url: &str, sha256: bool) -> Result<(), String> {
    if url.contains(['\n', '\r', '"', '\\']) {
        return Err("the address of origin holds a sign that no address has".to_string());
    }
    for left in ["hooks", "info/sparse-checkout", "info/attributes", "info/exclude", "info/grafts", "config.worktree", "config.lock", "index.lock", "HEAD.lock", "commondir", "refs/replace", "refs/heads", "packed-refs", "logs"] {
        remove_tree(&own.join(left))?;
    }
    fs::create_dir_all(own.join("info")).map_err(|e| crate::fsio::io_error(own, &e))?;
    crate::fsio::write_whole(&own.join("info/exclude"), crate::repo_steps::OWN_FILES)?;
    let (version, format) = if sha256 { (1, "[extensions]\n\tobjectformat = sha256\n") } else { (0, "") };
    // a push of a job is for the door of azci (`door.rs`), and without the door for nobody
    let push = crate::github::repository(url).map(|name| format!("\tpushurl = https://{}/{name}\n", crate::door::OWN_GIT)).unwrap_or_default();
    let text = format!("[core]\n\trepositoryformatversion = {version}\n\tfilemode = {}\n\tbare = false\n{format}[remote \"origin\"]\n\turl = {url}\n{push}\tfetch = +refs/heads/*:refs/remotes/origin/*\n", cfg!(unix));
    crate::fsio::write_whole(&own.join("config"), text)
}

/// Removes a file, a link or a folder with all that is in it, also one whose folders nobody may write. What is not there is gone already.
pub fn remove_tree(path: &Path) -> Result<(), String> {
    let Ok(meta) = fs::symlink_metadata(path) else { return Ok(()) };
    let gone = |result: std::io::Result<()>| match result {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    };
    if !meta.is_dir() {
        return gone(fs::remove_file(path)).map_err(|e| format!("{}: {e}", path.display()));
    }
    if fs::remove_dir_all(path).is_ok() {
        return Ok(());
    }
    gone(remove_closed(path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Removes a folder whose folders nobody may write, or that is deeper than a program may have files open or a path may be long: what lies two levels
/// down is moved to the top until nothing does. Everything goes by handles, so a link that a program puts into the way leads nowhere.
#[cfg(target_os = "linux")]
fn remove_closed(path: &Path) -> std::io::Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::{OpenOptionsExt, PermissionsExt}};
    // the folder behind the last name of the path, open for this user: the handle, and the path that means it
    let opened = |path: &Path| -> std::io::Result<(fs::File, PathBuf)> {
        let folder = fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)?;
        let at = PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd()));
        fs::set_permissions(&at, fs::Permissions::from_mode(0o700))?;
        Ok((folder, at))
    };
    let names = |at: &Path| fs::read_dir(at)?.map(|entry| entry.map(|entry| entry.file_name())).collect::<std::io::Result<Vec<_>>>();
    let (_top, top) = opened(path)?;
    let mut number = 0u64;
    loop {
        let all = names(&top)?;
        if all.is_empty() {
            break;
        }
        for name in all {
            let entry = top.join(&name);
            if fs::remove_file(&entry).is_ok() || fs::remove_dir(&entry).is_ok() {
                continue;
            }
            let (_folder, folder) = opened(&entry)?;
            for inner in names(&folder)? {
                let from = folder.join(&inner);
                if fs::remove_file(&from).is_ok() || fs::remove_dir(&from).is_ok() {
                    continue;
                }
                // a folder that moves is written: its way up changes
                drop(opened(&from)?);
                loop {
                    number += 1;
                    let to = top.join(format!(".azci-{}-{number}", std::process::id()));
                    if fs::symlink_metadata(&to).is_err() {
                        fs::rename(&from, &to)?;
                        break;
                    }
                }
            }
            fs::remove_dir(&entry)?;
        }
    }
    fs::remove_dir(path)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn remove_closed(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut todo = vec![path.to_path_buf()];
    while let Some(at) = todo.pop() {
        let _ = fs::set_permissions(&at, fs::Permissions::from_mode(0o700));
        todo.extend(fs::read_dir(&at).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path()));
    }
    fs::remove_dir_all(path)
}

#[cfg(not(unix))]
fn remove_closed(path: &Path) -> std::io::Result<()> {
    fs::remove_dir_all(path)
}

/// The repositories below a checkout that git does not know as its submodules, by the folder that each is in. Links are not followed.
fn strangers(top: &Path) -> BTreeSet<PathBuf> {
    let (known, mut found, mut todo) = (submodules(top), BTreeSet::new(), vec![top.to_path_buf()]);
    while let Some(at) = todo.pop() {
        for entry in fs::read_dir(&at).into_iter().flatten().flatten() {
            if entry.file_name() == ".git" {
                if at != top && !known.iter().any(|(path, _)| top.join(path) == at) {
                    found.insert(at.clone());
                }
            } else if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                todo.push(entry.path());
            }
        }
    }
    found
}

/// The name of a file as git writes it.
#[cfg(unix)]
fn file_name(bytes: &[u8]) -> Result<PathBuf, String> {
    Ok(PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn file_name(bytes: &[u8]) -> Result<PathBuf, String> {
    std::str::from_utf8(bytes).map(PathBuf::from).map_err(|_| "a file name is not UTF-8".to_string())
}

/// What this lane may hold on the disk, and how it is shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub all: u64,
    pub cache: u64,
    pub places: u64,
}

impl Room {
    fn of(all: u64) -> Room {
        Room { all, cache: all / 5, places: all - all / 5 - all / 10 }
    }

    /// The room on this machine: the variable, the setting, or a third of the disk.
    pub fn here(root: &Path) -> Room {
        let named = std::env::var("AZCI_DISK_MAX_MB").ok().and_then(|text| text.trim().parse::<u64>().ok()).filter(|mb| *mb > 0);
        let set = named.or_else(crate::mesh::settings::disk_max_mb_setting).map(|mb| mb.saturating_mul(1 << 20));
        Room::of(set.or_else(|| system::disk_kb(root).map(|(total, _)| total.saturating_mul(1024) / 3)).unwrap_or(u64::MAX / 2))
    }
}

/// The build folders of the places below `places`: the checkout, its bytes and when it was last used, the oldest first.
fn build_folders(places: &Path) -> Vec<(std::time::SystemTime, PathBuf, u64)> {
    let folders = |at: &Path| fs::read_dir(at).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())).collect::<Vec<_>>();
    let mut found = Vec::new();
    for dir in folders(places).iter().flat_map(|repo| folders(repo)) {
        let folders = marked(&dir);
        // a folder of a job that is closed to this user is counted by the root of a box
        let bytes = folders.iter().map(|path| bytes_of(path)).sum();
        let used = fs::metadata(used_file(&dir)).and_then(|meta| meta.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        found.push((used, dir, bytes));
    }
    found.sort();
    found
}

/// The file beside a place whose time says when a job took it last.
fn used_file(dir: &Path) -> PathBuf {
    dir.with_extension("used")
}

/// The file beside a place with the name of the box that its last job had.
fn box_file(dir: &Path) -> PathBuf {
    dir.with_extension("box")
}

/// git's list of the files of a place as azci left them for the last job.
fn index_file(dir: &Path) -> PathBuf {
    dir.with_extension("index")
}

/// The bytes that are missing to a twentieth of the disk (at most 10 GB) that stays free: the total and the free kilobytes of it.
fn short_of(disk: Option<(u64, u64)>) -> u64 {
    disk.map_or(0, |(total, free)| (total / 20).min(10 << 20).saturating_sub(free).saturating_mul(1024))
}

/// Removes build folders until all of them together are within `most`: of the places that no job has, the one used longest ago first, and that of
/// `own`, which the caller holds, last. The others also go while the disk is `short` of that many bytes. What it did, for the log.
fn make_room(places: &Path, own: &Path, most: u64, mut short: u64) -> Vec<String> {
    let mut all = build_folders(places);
    let mut sum: u64 = all.iter().map(|(_, _, bytes)| *bytes).sum();
    all.sort_by_key(|(used, dir, _)| (dir == own, *used));
    let mut said = Vec::new();
    for (_, dir, bytes) in all.into_iter().filter(|(_, _, bytes)| *bytes > 0) {
        if sum <= most && (short == 0 || dir == own) {
            break;
        }
        // the lock of a place that a job has stays with that job
        let held = if dir == own { None } else { crate::fsio::lock_file(&dir.with_extension("lock")).unwrap_or_default() };
        if dir != own && held.is_none() {
            continue;
        }
        match marked(&dir).iter().try_for_each(|folder| remove_tree(folder)) {
            Ok(()) => {
                let why = if sum > most { format!("all of them together may have {}", crate::textfmt::size(most)) } else { "the disk is nearly full".to_string() };
                (sum, short) = (sum.saturating_sub(bytes), short.saturating_sub(bytes));
                said.push(format!("the build folder of {} is removed ({}): {why}", dir.display(), crate::textfmt::size(bytes)));
            }
            Err(why) => said.push(format!("the build folder of {} stays: {why}", dir.display())),
        }
    }
    said
}

/// The line for `azci check` on a machine that has a repository on its list: what this lane may hold on the disk, and what it holds.
pub fn room_line(root: &Path) -> Option<String> {
    if native_linux::read(root).0.repos.is_empty() {
        return None;
    }
    let (room, size) = (Room::here(root), crate::textfmt::size);
    let places: u64 = build_folders(&root.join(PLACES)).iter().map(|(_, _, bytes)| *bytes).sum();
    let cache = bytes_of(&cache_folder(root));
    Some(format!("disk: native jobs may hold {} (AZCI_DISK_MAX_MB, or [disk] max_mb of ci.toml); now build folders {} of {}, compile cache {} of {}", size(room.all), size(places), size(room.places), size(cache), size(room.cache)))
}

/// The folder of the compile cache of this lane. It is not the one of the person: jobs write there, and what they write goes into no program that
/// the person builds.
fn cache_folder(root: &Path) -> PathBuf {
    root.join("box/cache")
}

/// What the compile cache of a repository may hold in MB, as its jobs are told.
pub fn most_cache_mb(root: &Path) -> u64 {
    std::env::var("AZCI_CACHE_MAX_MB").ok().and_then(|text| text.trim().parse().ok()).unwrap_or_else(|| (Room::here(root).cache >> 20).max(1))
}

/// The bytes that a folder takes on the disk. A file with two names (cargo links its results) counts once, and a link is not followed.
pub fn bytes_of(folder: &Path) -> u64 {
    walked(folder).0
}

/// The same, and whether something below cannot be read or is a folder that nobody may write.
fn walked(folder: &Path) -> (u64, bool) {
    let (mut sum, mut seen, mut todo) = (0u64, std::collections::HashSet::new(), vec![folder.to_path_buf()]);
    let mut closed = fs::symlink_metadata(folder).is_ok_and(|meta| is_closed(&meta));
    while let Some(at) = todo.pop() {
        let entries = fs::read_dir(&at);
        closed |= entries.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
        for entry in entries.into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            closed |= is_closed(&meta);
            if meta.is_dir() {
                todo.push(entry.path());
            } else if counts_once(&meta, &mut seen) {
                sum = sum.saturating_add(meta.len());
            }
        }
    }
    (sum, closed)
}

#[cfg(unix)]
fn is_closed(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    let needs = if meta.is_dir() { 0o700 } else { 0o400 };
    meta.uid() != native_linux::current_uid() || (!meta.is_symlink() && meta.mode() & needs != needs)
}

#[cfg(not(unix))]
fn is_closed(_meta: &fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
fn counts_once(meta: &fs::Metadata, seen: &mut std::collections::HashSet<u64>) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.nlink() < 2 || seen.insert(meta.ino())
}

#[cfg(not(unix))]
fn counts_once(_meta: &fs::Metadata, _seen: &mut std::collections::HashSet<u64>) -> bool {
    true
}

/// For a place whose repository azci has just made itself: what it holds besides the files of its commit, below its top: a folder is named once, not each file in it.
fn others(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let list = git(dir, &["ls-files", "--others", "--directory", "-z"])?;
    list.split(|b| *b == 0).filter(|name| !name.is_empty()).map(|name| file_name(name.strip_suffix(b"/").unwrap_or(name))).collect()
}

/// Whether this is a `target` that cargo marked as its cache. A link to one is none, and a folder of another name that a job marked goes: the next
/// job would find it in its checkout (`.cargo`).
fn is_marked(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "target") && fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) && path.join(CACHE_MARK).is_file()
}

/// The build folders of a place, also those of a workspace below its top (`iso/target`). They are looked up without git: the repository of a
/// place is what its last job left, and git on this machine starts the programs that the settings of a repository name.
fn marked(dir: &Path) -> Vec<PathBuf> {
    let (mut found, mut todo) = (Vec::new(), vec![(dir.to_path_buf(), 0)]);
    while let Some((at, depth)) = todo.pop() {
        for entry in fs::read_dir(&at).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())) {
            let path = entry.path();
            if is_marked(&path) {
                found.push(path);
            } else if depth < MOST_DEEP && !matches!(entry.file_name().to_str(), None | Some(".git" | "node_modules")) {
                todo.push((path, depth + 1));
            }
        }
    }
    found.sort();
    found
}

/// Removes everything that is not a file of the commit, and leaves the folders that a build tool marked as its cache. The names of those.
fn sweep(dir: &Path) -> Result<Vec<String>, String> {
    let mut kept = Vec::new();
    for name in others(dir)? {
        let path = dir.join(&name);
        // a build folder with something that the next job cannot write would be red in it
        if is_marked(&path) && !walked(&path).1 {
            kept.push(name.display().to_string());
            continue;
        }
        remove_tree(&path)?;
    }
    Ok(kept)
}

// ---------------------------------------------------------------------------------------------------------------
// the job of the store that a workflow job of this lane is

/// The job of the store that shows a workflow job of this lane: its log grows while a step runs, and its state says how it ended.
pub struct Record {
    pub job: Job,
    _beats: runner::Heartbeat,
}

impl Record {
    pub fn start(store: &Store, id: &str, checkout: &Path) -> Result<Record, String> {
        let spec = Spec { command: format!("job {id}"), ..Spec::default() };
        let job = runner::prepare(store, &spec, |_| Ok(()))?;
        runner::note_origin(&job, "local")?;
        runner::note_repo(&job, checkout)?;
        crate::fsio::write_whole(&job.dir.join(PLACE_FILE), "")?;
        let mut state = State::new(Status::Running);
        state.started_ms = crate::clock::now_ms();
        job.beat();
        job.write_state(&state).map_err(|e| e.to_string())?;
        // `azci run` reads the code of the job from here while the job runs
        if let Some(file) = std::env::var_os("AZCI_CI_CODE_FILE") {
            let _ = fs::write(file, job.code.to_string());
        }
        let beats = runner::Heartbeat::start(&job, BEAT_EVERY);
        Ok(Record { job, _beats: beats })
    }

    pub fn total(&self, total: usize) {
        let _ = follow::write_total(&self.job, total);
    }

    pub fn step(&self, report: &StepReport, exit: Option<i32>) {
        let line = StepLine { number: report.number, state: report.state.word().to_string(), ms: report.ms, exit, job: None, label: report.label.clone() };
        let _ = follow::append_step(&self.job, &line);
        let reason = if report.reason.is_empty() { String::new() } else { format!(": {}", report.reason) };
        crate::ci_log::line(&self.job, &format!("step {} {}: {}, {}{reason}", report.number, report.label, report.state.word(), crate::clock::seconds(report.ms)));
    }

    /// Says how the job ended. One that was cancelled stays cancelled.
    pub fn finish(&self, passed: bool) {
        end(&self.job, if passed { Status::Passed } else { Status::Failed }, None, None);
    }
}

fn end(job: &Job, status: Status, exit: Option<i32>, signal: Option<i32>) {
    let status = if job.cancel_requested() { Status::Cancelled } else { status };
    let mut state = State::new(status);
    (state.exit, state.signal) = (exit, signal);
    state.started_ms = match job.state().started_ms {
        0 => crate::clock::now_ms(),
        began => began,
    };
    state.ended_ms = crate::clock::now_ms();
    job.mark_log();
    let _ = job.write_state(&state);
}

/// Ends what runs for a job of this lane. Whether something did.
pub fn stop(job: &Job) -> bool {
    let file = job.dir.join(GROUP_FILE);
    let Some(group) = fs::read_to_string(&file).ok().and_then(|text| text.trim().parse::<u32>().ok()) else { return false };
    let _ = fs::remove_file(&file);
    system::kill_group(group)
}

/// The compile cache of azci for the steps of a workflow job: every compiler is asked for through this program, the packages of the workspace
/// too, and what it did goes into the log `log`. A machine that sets `AZCI_RUSTC_CACHE=0` has none.
pub fn cache_variables(root: &Path, log: &Path) -> Vec<(String, String)> {
    let on = crate::rustc_cache::cache_enabled(&|name| std::env::var(name).ok());
    let (Some(own), Some(folder)) = (std::env::current_exe().ok().filter(|_| on), Some(cache_folder(root))) else { return Vec::new() };
    let mut variables = vec![
        ("RUSTC_WRAPPER".to_string(), own.display().to_string()),
        (crate::rustc_cache::PRIMARY_VARIABLE.to_string(), "1".to_string()),
        (crate::rustc_cache::TESTS_VARIABLE.to_string(), "0".to_string()),
        ("AZCI_CACHE_LOG".to_string(), log.display().to_string()),
    ];
    variables.push(("AZCI_CACHE_DIR".to_string(), folder.display().to_string()));
    if std::env::var_os("AZCI_CACHE_MAX_MB").is_none() {
        variables.push(("AZCI_CACHE_MAX_MB".to_string(), most_cache_mb(root).to_string()));
    }
    variables
}

/// Runs `command` for a job: its process group is noted while it runs, so that a cancelled run ends it, and what it leaves running ends with it.
/// `watch` ends it when it takes too much of the machine.
pub fn run_noted(job: &Job, command: &mut Command, limit: Duration, watch: Option<&std::cell::RefCell<own_limits::Watch>>) -> std::io::Result<Ended> {
    let file = job.dir.join(GROUP_FILE);
    let said = std::cell::Cell::new(false);
    let too_much = || {
        said.get()
            || watch.and_then(|watch| watch.borrow_mut().over()).is_some_and(|why| {
                crate::ci_log::line(job, &format!("the job was ended: {why}"));
                said.set(true);
                true
            })
    };
    let ended = system::run_watched(command, limit, GRACE, &mut |group| drop(private::write(&file, group.to_string())), &|| job.cancel_requested() || too_much());
    let _ = fs::remove_file(&file);
    ended
}

// ---------------------------------------------------------------------------------------------------------------
// the variables of the steps

/// The settings of a machine for its native jobs. A service has none of the variables of the person who installs it: it keeps these.
static OF_THE_MACHINE: [&str; 11] = [
    "AZCI_NATIVE_NICE", "AZCI_NATIVE_LIMITS", "AZCI_NATIVE_MOST", "AZCI_DISK_MAX_MB", "AZCI_CACHE_MAX_MB", "AZCI_CACHE_REMOTE", "AZCI_RUSTC_CACHE", "AZCI_RUSTC_THROUGH", "AZCI_STEP_KEEP", "CARGO_HOME", "RUSTUP_HOME",
];

/// The variables that a service of native jobs is installed with: the settings of the machine that are set now, and the variables that
/// `AZCI_STEP_KEEP` hands to the steps. Never one that looks like a secret: the file of a service is no place for it. Those names are the second
/// answer: the jobs of the service run without them.
pub fn for_a_service(get: &dyn Fn(&str) -> Option<String>) -> (Vec<(String, String)>, Vec<String>) {
    let kept = get(job_run::KEEP_VARIABLE).unwrap_or_default();
    let names = OF_THE_MACHINE.iter().copied().chain(kept.split(',').map(str::trim).filter(|name| !name.is_empty()));
    let (mut out, mut without): (Vec<(String, String)>, Vec<String>) = (Vec::new(), Vec::new());
    for name in names {
        let Some(value) = get(name).filter(|value| !value.is_empty()) else { continue };
        if out.iter().any(|(there, _)| there == name) || without.iter().any(|there| there == name) {
            continue;
        }
        if job_run::withheld(name) || ["_KEY", "PASSPHRASE", "_PASS"].iter().any(|word| name.to_ascii_uppercase().ends_with(word)) || value.contains(char::is_control) {
            without.push(name.to_string());
        } else {
            out.push((name.to_string(), value));
        }
    }
    (out, without)
}

/// How far a native job gives way to the rest of the machine: `AZCI_NATIVE_NICE`, 0 (not at all) to 19, which is the default.
fn rank(named: Option<&str>) -> u8 {
    named.and_then(|text| text.trim().parse().ok()).filter(|rank| *rank <= 19).unwrap_or(19)
}

/// The program that starts a job: a native one gives way to everything else on the machine, unless the machine is there for the jobs.
pub fn program(exe: &Path, native: bool) -> Command {
    if cfg!(unix) && native {
        let mut command = Command::new("nice");
        command.args(["-n", &rank(std::env::var("AZCI_NATIVE_NICE").ok().as_deref()).to_string()]).arg(exe);
        command
    } else {
        Command::new(exe)
    }
}

/// The variables that a workflow job of this lane gets besides those of the list: what GitHub sets for a step, with paths of this machine.
pub fn job_variables(place: &Path, temporary: &Path) -> Vec<(String, String)> {
    let mut variables = Vec::new();
    crate::github::add(&mut variables, place);
    // the script around each step names these files itself
    variables.retain(|(name, _)| !matches!(name.as_str(), "GITHUB_ENV" | "GITHUB_OUTPUT" | "GITHUB_PATH" | "GITHUB_WORKSPACE" | "GITHUB_STEP_SUMMARY" | "RUNNER_TEMP"));
    // a guest has a /tmp of its own; here every job needs its own files
    let summary = temporary.join("summary").display().to_string();
    let temporary = temporary.display().to_string();
    variables.extend(
        [("GITHUB_WORKSPACE", place.display().to_string()), ("GITHUB_STEP_SUMMARY", summary), ("RUNNER_TEMP", temporary.clone()), ("TMPDIR", temporary)].map(|(name, value)| (name.to_string(), value)),
    );
    variables
}

/// PATH with the folder of cargo in front, which a service does not have.
pub fn with_cargo(path: &str, cargo: Option<PathBuf>) -> String {
    match cargo.filter(|folder| folder.is_dir()).map(|folder| folder.display().to_string()) {
        Some(folder) if !path.split(':').any(|there| there == folder) => format!("{folder}:{path}"),
        _ => path.to_string(),
    }
}

/// The folder of the programs that rustup and cargo install.
pub fn cargo_folder() -> Option<PathBuf> {
    let home = std::env::var_os("CARGO_HOME").filter(|home| !home.is_empty()).map(PathBuf::from).or_else(|| crate::nodehome::home_folder().map(|home| home.join(".cargo")))?;
    Some(home.join("bin"))
}

/// The first folder of PATH, with cargo's in front, that has the program.
pub fn folder_of(program: &str) -> Option<PathBuf> {
    let path = with_cargo(&std::env::var("PATH").unwrap_or_default(), cargo_folder());
    path.split(':').filter(|folder| !folder.is_empty()).map(PathBuf::from).find(|folder| is_name(program) && folder.join(program).is_file())
}

/// Node in the major version `asked` or a later one: the pinned one of azci, which is fetched once from nodejs.org and checked. The folder
/// above its `bin`.
fn node(store: &Path, asked: &str) -> Result<PathBuf, String> {
    let digits: String = asked.trim_start_matches('v').chars().take_while(char::is_ascii_digit).collect();
    let pin = nodejs::pin_here(crate::runtime::MANIFEST)?;
    let floor: u32 = digits.parse().unwrap_or(pin.floor);
    if pin.floor < floor {
        return Err(format!("the job asks for Node {asked}, and azci has Node {}", pin.version));
    }
    let program = match nodejs::verified_program(store, &pin) {
        Ok(program) => program,
        Err(_) => {
            // two jobs that start together fetch it once
            let folder = store.join(PLACES);
            private::make_folder(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            crate::fsio::locked(&folder.join(nodejs::FOLDER), || {
                nodejs::verified_program(store, &pin).or_else(|_| nodejs::install(store, &pin, &nodejs::Host::here(), &nodejs::fetch_archive).and_then(|_| nodejs::verified_program(store, &pin)))
            })?
        }
    };
    Ok(program.parent().and_then(Path::parent).ok_or("the pinned Node has no folder")?.to_path_buf())
}

/// Puts `more` over `variables`, and the folders `programs` and cargo's into PATH.
pub fn merged(mut variables: Vec<(String, String)>, more: &[(String, String)], programs: &[PathBuf]) -> Vec<(String, String)> {
    for (name, value) in more {
        variables.retain(|(there, _)| there != name);
        variables.push((name.clone(), value.clone()));
    }
    let path = variables.iter().find(|(name, _)| name == "PATH").map_or("/usr/local/bin:/usr/bin:/bin".to_string(), |(_, value)| value.clone());
    variables.retain(|(name, _)| name != "PATH");
    let first: String = programs.iter().map(|folder| format!("{}:", folder.display())).collect();
    variables.push(("PATH".to_string(), format!("{first}{}", with_cargo(&path, cargo_folder()))));
    variables
}

// ---------------------------------------------------------------------------------------------------------------
// one workflow job in this lane

/// What `azci job --native --at SHA` runs in: the record, then the place, which is held until this is dropped.
///
/// The fields go in this order: the box is gone before the place is free, else its programs would still write there while the next job prepares it.
pub struct Own {
    /// The box that every step runs in.
    pub sealed: own_box::Sealed,
    pub record: Record,
    pub place: Place,
    pub variables: Vec<(String, String)>,
    /// Folders in front of PATH: the programs that an action of the job asked for.
    pub programs: Vec<PathBuf>,
}

/// What the steps of a job need of their box, as far as the file says it before they run.
fn needs(store: &Path, of: &workflow::Job, plan: &job_run::Plan) -> Result<own_box::Needs, String> {
    let scripts = plan.steps.iter().filter_map(|step| step.act.script()).map(|(script, _)| script);
    let asked = plan.steps.iter().find_map(|step| match &step.act {
        job_run::Act::StandIn { tools, asked, .. } if tools.contains(&"node") => Some(asked.as_str()),
        _ => None,
    });
    Ok(own_box::Needs { label: of.runs_on.clone(), packages: own_box::packages_in(scripts), node: asked.map(|asked| node(store, asked)).transpose()? })
}

/// The limits of the line `native` of azci.json, when the owner of this machine has approved it.
fn approved(store: &Path, checkout: &Path) -> Result<Option<own_limits::Limits>, String> {
    let loaded = crate::azci_approve::load(store, checkout, None)?;
    Ok(loaded.rules.asks.iter().find_map(|ask| if let crate::azci_json::Ask::Native(limits) = ask { Some(*limits) } else { None }))
}

/// The branch that origin names as its own, else master or main, whichever is there.
fn default_branch(clone: &Path) -> String {
    let named = git_line(clone, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"]).ok().and_then(|full| full.strip_prefix("refs/remotes/origin/").map(str::to_string));
    named.unwrap_or_else(|| if git(clone, &["rev-parse", "-q", "--verify", "refs/remotes/origin/main"]).is_ok() { "main" } else { "master" }.to_string())
}

/// Whether the default branch has the commit. A tag, a branch of somebody else or a commit without a branch can be anything.
fn of_the_default(clone: &Path, sha: &str) -> bool {
    git(clone, &["merge-base", "--is-ancestor", sha, &format!("refs/remotes/origin/{}", default_branch(clone))]).is_ok()
}

impl Own {
    /// `branch`: the run is for this one. `door`: the address of the door of the job, the only way out of its box.
    #[allow(clippy::too_many_arguments)]
    pub fn enter(store: &Store, checkout: &Path, sha: &str, branch: Option<&str>, of: &workflow::Job, plan: &job_run::Plan, door: Option<&str>) -> Result<Own, String> {
        let repo = admitted(&store.root, checkout)?;
        // what a run of another branch leaves is not what the runs of the default branch begin with: a place of its own, and of the caches it reads only
        let keeps = branch.map_or_else(|| of_the_default(checkout, sha), |branch| branch == default_branch(checkout));
        let name = place_of(&plan.job_env)? + if keeps { "" } else { "-other" };
        let record = Record::start(store, &of.id, checkout)?;
        let job = record.job.clone();
        let entered = Place::take(&store.root, checkout, &repo, sha, &name, MOST_WAIT, &|| job.cancel_requested(), &mut |text| crate::ci_log::line(&job, text)).and_then(|place| {
            let temporary = job.dir.join("tmp");
            private::make_folder(&temporary).map_err(|e| format!("{}: {e}", temporary.display()))?;
            if let Some(branch) = branch {
                place.on_branch(branch, sha)?;
            }
            let limits = own_limits::Limits::here(approved(&store.root, checkout)?)?;
            let outside = own_box::Outside { store: &store.root, limits, stop: &|| job.cancel_requested(), job: &job.dir, files: &place.dir, below: Path::new(""), temporary: &temporary, persons: false, keeps, repo: &repo, cache: cache_folder(&store.root).join(repo.replace('/', "--")) };
            let file = box_file(&place.dir);
            private::write(&file, own_box::name_of(&job.dir)).map_err(|e| crate::fsio::io_error(&file, &e))?;
            let sealed = own_box::Sealed::start(&outside, &needs(&store.root, of, plan)?, door, &mut |text| crate::ci_log::line(&job, text))?;
            Ok((place, temporary, sealed))
        });
        match entered {
            Ok((place, temporary, sealed)) => Ok(Own { variables: job_variables(&place.dir, &temporary).into_iter().chain(cache_variables(&store.root, &sealed.seen().join(CACHE_LOG))).collect(), programs: Vec::new(), sealed, record, place }),
            Err(why) => {
                crate::ci_log::line(&job, &why);
                record.finish(false);
                Err(why)
            }
        }
    }

    /// What of this machine does for an action that sets up `tools` in the version `asked`, or why nothing does. Nothing is installed but the
    /// pinned Node of azci.
    pub fn stand_in(&mut self, tools: &[&str], asked: &str) -> Result<String, String> {
        // Node was put into the box before it started
        let missing = tools.iter().map(|tool| if *tool == "python" { "python3" } else { *tool }).find(|program| !self.sealed.has(program));
        missing.map_or_else(|| Ok(tools.join(" and ")), |program| Err(format!("the box of the job has no {program} {asked}, and the job asks for it")))
    }

    pub fn finish(&self, passed: bool) {
        let log = self.sealed.told(CACHE_LOG, MOST_CACHE_LOG_BYTES);
        if let Some(text) = crate::rustc_cache::said(&log) {
            crate::ci_log::line(&self.record.job, &text);
        }
        self.record.finish(passed);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// one command in this lane: `azci run --native -- 'COMMAND'`

/// Makes the job a command of this lane that runs in `folder`. Only the command line of this machine calls it.
pub fn note_command(job: &Job, folder: &Path) -> Result<(), String> {
    crate::fsio::write_whole(&job.dir.join(FOLDER_FILE), folder.as_os_str().as_encoded_bytes())
}

/// Whether the job is a command of this lane.
pub fn is_command(job: &Job) -> bool {
    job.dir.join(FOLDER_FILE).is_file()
}

/// Whether programs of this machine run the job: a command or a workflow job of this lane.
pub fn is_native(job: &Job) -> bool {
    is_command(job) || job.dir.join(PLACE_FILE).is_file()
}

/// Runs the command of the job in its folder. How it ended: its status, exit code and signal.
pub fn supervise(store: &Store, job: &Job) -> (Status, Option<i32>, Option<i32>) {
    let began = Instant::now();
    let ran = (|| -> Result<Ended, String> {
        let folder = PathBuf::from(crate::fsio::read_text_capped(&job.dir.join(FOLDER_FILE), MOST_CONTROL_BYTES)?);
        // the list is read again: a repository that was taken off it runs nothing more
        let repo = admitted(&store.root, &folder)?;
        let temporary = job.dir.join("tmp");
        private::make_folder(&temporary).map_err(|e| format!("{}: {e}", temporary.display()))?;
        let keeper = crate::door_guest::Keeper::for_a_command(store, &folder, job, COMMAND_LIMIT.as_secs())?;
        let (top, below) = checkout_with(&folder)?;
        let limits = own_limits::Limits::here(approved(&store.root, &folder)?)?;
        let outside = own_box::Outside { store: &store.root, limits, stop: &|| job.cancel_requested(), job: &job.dir, files: &top, below: &below, temporary: &temporary, persons: true, keeps: head_of(&top).is_ok_and(|head| of_the_default(&top, &head)), repo: &repo, cache: cache_folder(&store.root).join(repo.replace('/', "--")) };
        keeper.notes.iter().for_each(|line| crate::ci_log::line(job, line));
        let wanted = own_box::Needs { label: "ubuntu-24.04".to_string(), packages: own_box::packages_in(std::iter::once(job.spec().command.as_str())), node: None };
        let before = strangers(&top);
        let sealed = own_box::Sealed::start(&outside, &wanted, keeper.address().as_deref(), &mut |text| crate::ci_log::line(job, text))?;
        let open = || private::append(&job.log_path()).map_err(|e| format!("{}: {e}", job.log_path().display()));
        let vars = crate::environment::variables();
        let own = std::env::current_exe().ok();
        let (kept, left) = job_run::step_environment(vars, std::env::var(job_run::KEEP_VARIABLE).ok().as_deref(), own.as_deref());
        if !left.is_empty() {
            crate::ci_log::line(job, &job_run::left_out_text(&left));
        }
        let log = sealed.seen().join(CACHE_LOG);
        let mut more = cache_variables(&store.root, &log);
        let pass = keeper.let_native_in(sealed.seen(), 1, "the command")?;
        more.extend(pass.iter().flat_map(|(variables, _)| variables.clone()));
        let mut command = sealed.step(&job.spec().command, &merged(kept, &more, &[]));
        command.stdin(Stdio::null()).stdout(open()?).stderr(open()?);
        private::like_the_user(&mut command);
        sealed.wake()?;
        let ended = run_noted(job, &mut command, COMMAND_LIMIT.min(sealed.left()), Some(sealed.watch())).map_err(|e| format!("the step: {e}"));
        if let Some((_, pass)) = &pass {
            keeper.end(pass).refused.iter().for_each(|line| crate::ci_log::line(job, &format!("closed: {line}")));
        }
        let whole = sealed.rest();
        if let Some(text) = crate::rustc_cache::said(&sealed.told(CACHE_LOG, MOST_CACHE_LOG_BYTES)) {
            crate::ci_log::line(job, &text);
        }
        // the next git of the person that looks into such a folder starts the programs that its settings name
        for made in strangers(&top).difference(&before) {
            crate::ci_log::line(job, &format!("the command made a repository in {}: look at its .git/config before you use git there", made.display()));
        }
        // a command whose box did not last to its end has not passed, whatever its code says
        ended.and_then(|ended| whole.map(|()| ended))
    })();
    let cancelled = job.cancel_requested();
    match ran {
        Err(why) => {
            crate::ci_log::line(job, &why);
            (Status::Failed, Some(127), None)
        }
        Ok(_) if cancelled => (Status::Cancelled, None, None),
        Ok(Ended::Code(0)) => (Status::Passed, Some(0), None),
        Ok(Ended::Code(code)) => (Status::Failed, Some(code), None),
        Ok(Ended::Signal(signal)) => (Status::Failed, None, Some(signal)),
        Ok(Ended::Limit) => {
            crate::ci_log::line(job, &format!("the limit of {} s ended it", began.elapsed().as_secs()));
            (Status::Failed, Some(system::LIMIT_EXIT), None)
        }
        Ok(Ended::Unknown) => (Status::Failed, None, None),
    }
}

/// The words of a command line as one command for bash: one word is the command as it is written, several are the words of one program.
pub fn command_of(words: &[String]) -> String {
    let plain = |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c));
    match words {
        [one] => one.clone(),
        many => many.iter().map(|word| if plain(word) { word.clone() } else { crate::shell::quote(word) }).collect::<Vec<_>>().join(" "),
    }
}

#[cfg(test)]
#[path = "own_lane_test.rs"]
mod tests;
