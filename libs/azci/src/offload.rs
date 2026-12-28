//! `azci job <file.yml> <job> --forge NODE`: ONE whole job on the runner of a forge (forge.rs), with the log and the files coming back.
//!
//! The runner needs the checkout and the job's small input files, so the submitter makes a branch of the repository for it:
//! a commit with the files of this working tree (what `git ls-files` lists, as they are on disk) and the folders of `--assume`
//! under `azci-forge/assume/`. The tracked files that differ from HEAD and the assumed files are listed by name ahead of the push; a
//! name that looks like a key (`.env`, `*.pem`, `id_*`) stays here, and a repository that everybody can read takes them only with
//! `--allow-public`. The branch is `ci-wip/azci-forge-<job>-<second>`; AzCI deletes it when the job is over, whatever
//! the job came to, and deletes the ones that an earlier run left behind (a kill, a lost network) when they are a day old. The
//! workflow of the forge runs one command: it builds AzCI from that branch and runs `azci job <file> <job> --native` with the
//! same options. The files the job collects and the report of the job are uploaded and come back into `--collect` and `--json-to`.
//!
//! Never offloaded: a job whose steps name a secret (no secret goes to a forge, and the workflow of the forge holds none), a job with
//! a step that publishes, a job that calls another workflow, a job whose assumed files are more than 20 MiB (the branch holds them).
//! The job then stays where it is, and the message says which rule held it back.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use azlin_run_program::{Cap, End, Input, Output, Program, Run, Time, Zeroizing};

use crate::{
    forge::{Forge, ForgeNode, Github, Handle, RealGh, Request, Target},
    git::{Repository, Trouble},
    job::Store,
    ready::{self, Ask},
    shell::quote,
    workflow::{Job, What, Workflow},
};

/// The start of the name of a branch AzCI makes.
pub const REF_PREFIX: &str = "ci-wip/azci-forge-";
/// Where the files of the assumed jobs are in the branch.
const ASSUME_DIR: &str = "azci-forge/assume";
/// Where the job writes what comes back, on the runner.
const OUT_DIR: &str = "azci-forge-out";
/// The branch of a job that was killed is deleted by the next run after this long.
const STALE_S: u64 = 24 * 3600;
/// The files of the assumed jobs are in a commit: this much of them, in so many files.
pub const MOST_EXTRA_BYTES: u64 = 20 * 1024 * 1024;
const MOST_EXTRA_FILES: usize = 5000;

/// A file that goes into the branch though no commit has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extra {
    pub path: String,
    pub bytes: Vec<u8>,
    pub exec: bool,
}

/// What `azci job` was asked to do, for the forge.
pub struct Offer<'a> {
    /// The checkout.
    pub root: PathBuf,
    pub file: &'a str,
    pub job: &'a str,
    pub runner: String,
    /// The options of `azci job` that the runner takes too: `--cell`, `--unknown`, `--keep-going`.
    pub forward: &'a [String],
    pub assume: &'a [(String, PathBuf)],
    pub collect: Option<&'a Path>,
    pub json_to: Option<&'a Path>,
    /// `--allow-public`: the branch may go to a repository that everybody can read.
    pub allow_public: bool,
}

/// The git of the checkout.
pub trait Repo {
    /// A commit with the files of the working tree and these files. Its id.
    fn commit(&self, extras: &[Extra], message: &str) -> Result<String, String>;
    /// Makes the branch of the remote hold the commit.
    fn push(&self, commit: &str, branch: &str) -> Result<(), String>;
    /// The tracked files whose content on disk differs from HEAD: the commit holds them as they are on disk.
    fn changes(&self) -> Result<Vec<String>, String>;
}

// ---------------------------------------------------------------------------------------------------------------
// what is never offloaded

/// The names of the secrets the steps of a job ask for.
pub fn secrets_named(workflow: &Workflow, job: &Job) -> BTreeSet<String> {
    let scope = ready::Scope::of_in(workflow, job);
    let mut texts: Vec<(Option<usize>, &str)> = job.env_open.values().map(|v| (None, v.as_str())).collect();
    for (index, step) in job.steps.iter().enumerate() {
        texts.extend(step.env_open.values().map(|v| (Some(index), v.as_str())));
        match &step.what {
            What::Run { script, .. } => texts.push((Some(index), script.as_str())),
            What::Uses { with, .. } => texts.extend(with.values().map(|v| (Some(index), v.as_str()))),
            What::Nothing => {}
        }
    }
    let mut names = BTreeSet::new();
    for (step, text) in texts {
        for demand in ready::demands_of_text(&scope, &job.key, step, text) {
            if demand.kind == Ask::Secret {
                names.insert(demand.what);
            }
        }
    }
    names
}

/// Why a job is not offloaded, or `None`.
pub fn refusal(secrets: &BTreeSet<String>, publishers: &[String], reusable: bool) -> Option<String> {
    if let Some(name) = secrets.iter().next() {
        return Some(format!(
            "the job names the secret {name}{}: no secret goes to a forge, so the job stays on a machine that holds it",
            if secrets.len() > 1 { format!(" and {} more", secrets.len() - 1) } else { String::new() }
        ));
    }
    if let Some(step) = publishers.first() {
        return Some(format!("{step}: a step that publishes never runs on a forge from here"));
    }
    if reusable {
        return Some("the job calls another workflow; offload the jobs of that workflow".to_string());
    }
    None
}

/// Whether the name of a file is the name of a key or of the environment of a machine: `.env` and `.env.*`, `.netrc`, `*.pem`, `*.key`,
/// `*.p12`, `*.pfx` and `id_*` (a name ending in `.pub`, `.example`, `.sample` or `.template` is a public part or a form).
pub fn secret_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if [".pub", ".example", ".sample", ".template"].iter().any(|end| name.ends_with(end)) {
        return false;
    }
    name == ".env"
        || name.starts_with(".env.")
        || name == ".netrc"
        || [".pem", ".key", ".p12", ".pfx"].iter().any(|end| name.ends_with(end))
        || name.starts_with("id_")
}

/// The files that the branch holds besides the history of the checkout: the tracked files that differ from HEAD, then the files of
/// `--assume`.
fn leaving_of(changed: &[String], extras: &[Extra]) -> Vec<String> {
    changed.iter().cloned().chain(extras.iter().map(|extra| extra.path.clone())).collect()
}

/// The line that says which files go to GitHub with the branch: the first eight names and the count of the rest.
pub fn leaving_line(paths: &[String]) -> String {
    const SHOWN: usize = 8;
    let names = paths.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join(", ");
    let more = if paths.len() > SHOWN { format!(" and {} more", paths.len() - SHOWN) } else { String::new() };
    format!("files that go to GitHub with the branch, besides the history of this checkout ({}): {names}{more}", paths.len())
}

/// Why the files that leave with the branch stay here, or `Ok`: a name that looks like a key or like the environment of a machine is
/// refused whatever the repository, and a repository that everybody can read takes the files only with `--allow-public`. When GitHub
/// leaves the visibility out of its answer, the files stay here as well.
pub fn leak_refusal(leaving: &[String], forge: &dyn Forge, allow_public: bool) -> Result<(), String> {
    if leaving.is_empty() {
        return Ok(());
    }
    let named: Vec<String> = leaving.iter().filter(|path| secret_name(path)).cloned().collect();
    if !named.is_empty() {
        return Err(format!(
            "{} look{} like a key or like the environment of a machine and would go to GitHub with the branch: take {} out of the checkout or of the assumed folders, or commit {} when {} belong in its history",
            named.join(", "),
            if named.len() == 1 { "s" } else { "" },
            if named.len() == 1 { "it" } else { "them" },
            if named.len() == 1 { "it" } else { "them" },
            if named.len() == 1 { "it belongs" } else { "they belong" },
        ));
    }
    if !allow_public && forge.is_public()? {
        let line = leaving_line(leaving);
        return Err(format!("the repository of the forge is public: {line}; use a private repository for the forge node, or add --allow-public"));
    }
    Ok(())
}

/// The label of the runner for a job, when it names one.
pub fn runner_of(job: &Job) -> Result<String, String> {
    let label = job.platform.label.as_str();
    if label.is_empty() || label.contains([',', '$', '{', ' ']) {
        return Err(format!("the job runs on {label:?}, which is not one runner of the forge: name a job that runs on one label such as ubuntu-22.04"));
    }
    Ok(label.to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// the branch and the command

/// A piece of a path for a name: letters, digits, `.`, `_` and `-`.
fn plain(name: &str) -> String {
    let word: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    word.trim_start_matches(['.', '-']).chars().take(40).collect()
}

/// `ci-wip/azci-forge-<job>-<second>`
pub fn ref_name(job: &str, now: u64) -> String {
    let job = plain(job);
    format!("{REF_PREFIX}{}-{now}", if job.is_empty() { "job" } else { job.as_str() })
}

/// The branches of the list that AzCI made more than a day before `now`. A name that does not end in a second is not ours.
pub fn stale(refs: &[String], now: u64) -> Vec<String> {
    refs.iter()
        .filter(|name| name.starts_with(REF_PREFIX))
        .filter(|name| name.rsplit_once('-').and_then(|(_, second)| second.parse::<u64>().ok()).is_some_and(|made| made + STALE_S < now))
        .cloned()
        .collect()
}

/// Where the files of an assumed job are in the branch, and so on the runner.
fn assumed_at(name: &str) -> String {
    format!("{ASSUME_DIR}/{}", plain(name))
}

/// What the workflow of the forge runs: AzCI is built from the branch, and runs the job on the runner itself.
pub fn runner_command(file: &str, job: &str, forward: &[String], assumed: &[String]) -> String {
    let mut words = vec!["job".to_string(), quote(file), quote(job)];
    words.extend(forward.iter().map(|w| quote(w)));
    words.push("--native".to_string());
    for name in assumed {
        words.push("--assume".to_string());
        words.push(quote(&format!("{name}={}", assumed_at(name))));
    }
    words.extend(["--collect".to_string(), format!("{OUT_DIR}/collect"), "--json-to".to_string(), format!("{OUT_DIR}/result.json")]);
    format!(
        "set -e; AZCI_COMMIT=$(git rev-parse HEAD) cargo build --profile e2e-dll -p azlin-azci --no-default-features --features metrics-db; export AZCI_HOME=\"$RUNNER_TEMP/azci-home\"; mkdir -p {OUT_DIR}/collect; target/e2e-dll/azci {}",
        words.join(" ")
    )
}

/// The files of the folders of `--assume`, as they go into the branch. More than `most_bytes` or `MOST_EXTRA_FILES` is an error that
/// says how much it is.
pub fn gather(assume: &[(String, PathBuf)], most_bytes: u64) -> Result<Vec<Extra>, String> {
    fn walk(dir: &Path, base: &Path, at: &str, out: &mut Vec<Extra>, bytes: &mut u64, most_bytes: u64) -> Result<(), String> {
        let mut entries: Vec<_> = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
            if kind.is_dir() {
                walk(&path, base, at, out, bytes, most_bytes)?;
            } else if kind.is_file() {
                let meta = entry.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
                *bytes += meta.len();
                if *bytes > most_bytes || out.len() >= MOST_EXTRA_FILES {
                    return Err(format!(
                        "the files the job assumes are more than {} MiB or {MOST_EXTRA_FILES} files (at {}): the branch of the forge does not take them",
                        most_bytes / (1024 * 1024),
                        path.display()
                    ));
                }
                let relative = path.strip_prefix(base).map_err(|e| e.to_string())?;
                let parts: Vec<String> = relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                #[cfg(unix)]
                let exec = {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o111 != 0
                };
                #[cfg(not(unix))]
                let exec = false;
                out.push(Extra {
                    path: format!("{at}/{}", parts.join("/")),
                    bytes: fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?,
                    exec,
                });
            } else {
                return Err(format!("{}: a link is not copied into the branch of the forge", path.display()));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    let mut bytes = 0u64;
    for (name, dir) in assume {
        walk(dir, dir, &assumed_at(name), &mut out, &mut bytes, most_bytes)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// the git of the checkout

pub struct GitRepo {
    /// The new objects are in it until they are pushed.
    pub repository: Repository,
    /// The address on github.com of the remote of this checkout that is the repository of the forge.
    pub remote: String,
    /// A copy of the index, which the commit is made in: the index of the checkout is not touched.
    pub index: PathBuf,
}

/// The host and the path of the address of a remote: `https://[user@]host[:port]/path` and `[user@]host:path`.
fn address_of(url: &str) -> Option<(String, String)> {
    let (authority, path) = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None => url.split_once(':')?,
    };
    let host = authority.rsplit('@').next()?;
    let host = if url.contains("://") { host.split(':').next()? } else { host };
    Some((host.to_ascii_lowercase(), path.trim_end_matches('/').trim_end_matches(".git").to_string()))
}

/// The address to push to: the first one that is the repository on github.com, where the host is github.com itself and the path is the repository. It is
/// the address that counts and not the name of the remote, because a remote can have several, and git would push to all of them.
pub fn remote_of(addresses: &[String], repo: &str) -> Option<String> {
    let is_it = |url: &&String| address_of(url).is_some_and(|(host, path)| host == "github.com" && path.eq_ignore_ascii_case(repo));
    addresses.iter().find(is_it).cloned()
}

/// The addresses that a push to each of the remotes goes to.
fn addresses_of(repository: &Repository) -> Result<Vec<String>, Trouble> {
    let mut found = Vec::new();
    // one without an address is nothing to push to
    let has = |remote: &&str| ["url", "pushurl"].iter().any(|name| !repository.settings.all("remote", Some(remote), name).is_empty());
    for remote in repository.remotes().into_iter().filter(has) {
        found.extend(repository.line(&["remote", "get-url", "--push", "--all", "--", remote])?.lines().map(str::to_string));
    }
    Ok(found)
}

impl GitRepo {
    pub fn open(store: &Store, root: &Path, node: &ForgeNode) -> Result<GitRepo, String> {
        let repository = Repository::at(root)?;
        let remote = remote_of(&addresses_of(&repository)?, &node.repo)
            .ok_or_else(|| format!("no remote of this checkout is github.com/{}: add it with `git remote add`", node.repo))?;
        let index = crate::forge::folder(store).join(&node.name).join("index");
        Ok(GitRepo { repository, remote, index })
    }

    /// git with the copy of the index.
    fn git(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<String, String> {
        run_git(self.command()?.args(args), stdin, LOCAL_GIT, Asks::Never)
    }

    fn command(&self) -> Result<Command, String> {
        // git begins in the folder of the files, where a way that is no whole one leads elsewhere
        let index = std::path::absolute(&self.index).map_err(|e| format!("{}: {e}", self.index.display()))?;
        let mut command = self.repository.command();
        command.env("GIT_INDEX_FILE", index);
        Ok(command)
    }
}

/// The first file with a filter, and the name of it, in what `git check-attr -z filter` printed.
fn filtered(said: &str) -> Option<(&str, &str)> {
    let words: Vec<&str> = said.split('\0').collect();
    words.chunks_exact(3).find(|three| !["unspecified", "unset"].contains(&three[2])).map(|three| (three[0], three[2]))
}

/// Whether a folder of the way to a file, as git writes it, is a link or no folder.
fn is_behind_a_link(top: &Path, name: &[u8]) -> bool {
    let name = String::from_utf8_lossy(name);
    let mut at = top.to_path_buf();
    let folders: Vec<&str> = name.split('/').collect();
    folders[..folders.len() - 1].iter().any(|folder| {
        at.push(folder);
        fs::symlink_metadata(&at).is_ok_and(|meta| !meta.is_dir())
    })
}

/// How long git may work on the files of a checkout, for example hash an assumed file on a slow disk.
const LOCAL_GIT: Duration = Duration::from_secs(10 * 60);
/// How long the branch of a job may take to go up over a slow line.
const PUSH: Duration = Duration::from_secs(60 * 60);
/// The most that git may say, for example the names of all changed files.
const MOST_SAID: usize = 64 << 20;

/// Whether git can ask the person something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    Never,
    /// A push over ssh can need the passphrase of the key.
    AtTheTerminal,
}

/// Runs a git that `crate::git` has put together: what it printed.
fn run_git(command: &Command, stdin: Option<&[u8]>, limit: Duration, asks: Asks) -> Result<String, String> {
    let mut run = Run::new(Program::named(&command.get_program().to_string_lossy()), command.get_args(), Time::AtMost(limit)).out(Output::Kept(Cap::first(MOST_SAID).ends_over()));
    if let Some(folder) = command.get_current_dir() {
        run = run.folder(folder);
    }
    for (name, value) in command.get_envs() {
        run = match value {
            Some(value) => run.variable(name, value),
            None => run.without(name),
        };
    }
    if let Some(bytes) = stdin {
        run = run.input(Input::Bytes(Zeroizing::new(bytes.to_vec())));
    }
    if asks == Asks::AtTheTerminal {
        run = run.may_ask_at_the_terminal();
    }
    let ran = run.run().map_err(|why| why.to_string())?;
    let word = crate::git::word_of(command);
    match ran.end {
        End::Code(0) => Ok(ran.out.text().trim_end().to_string()),
        End::Code(_) => Err(format!("git {word}: {}", ran.err.text().lines().next().unwrap_or("failed"))),
        end => Err(format!("git {word} {end}")),
    }
}

impl Repo for GitRepo {
    fn commit(&self, extras: &[Extra], message: &str) -> Result<String, String> {
        if let Some(parent) = self.index.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let real = self.repository.folder.join("index");
        crate::git::copy_index(&real, &self.index)?;
        // the files git knows, as they are on disk now; a file that is only staged stays in the copy of the index. Not `git add -u`: that one starts a
        // git in each submodule, with the settings there
        let top = self.repository.top.as_deref().ok_or("the repository has no files")?;
        // the second folder counts: what git lists is named from the top
        let top = top.to_str().ok_or("the folder of the repository is not UTF-8")?;
        let changed = crate::git::out(self.command()?.args(["-C", top, "diff-files", "--name-only", "-z", crate::git::NOT_IN_SUBMODULES]))?;
        if let Some((path, filter)) = filtered(&self.git(&["-C", top, "check-attr", "-z", "--stdin", "filter"], Some(&changed))?) {
            return Err(format!("{path} is not as in the last commit, and .gitattributes names the filter {filter:?} for it: azci starts no program of a repository. Run `git status`, and commit the file if it is named there"));
        }
        // what lies behind a link is no file of the repository any more
        let (gone, there): (Vec<&[u8]>, Vec<&[u8]>) = changed.split(|b| *b == 0).filter(|name| !name.is_empty()).partition(|name| is_behind_a_link(Path::new(top), name));
        for (names, how) in [(there, "--remove"), (gone, "--force-remove")] {
            if !names.is_empty() {
                self.git(&["-C", top, "update-index", how, "-z", "--stdin"], Some(&names.join(&0)))?;
            }
        }
        for extra in extras {
            let id = self.git(&["hash-object", "-w", "--stdin"], Some(&extra.bytes))?;
            let entry = format!("{},{id},{}", if extra.exec { "100755" } else { "100644" }, extra.path);
            self.git(&["update-index", "--add", "--cacheinfo", &entry], None)?;
        }
        let tree = self.git(&["write-tree"], None)?;
        let parent = self.repository.line(&["rev-parse", "HEAD"])?;
        self.git(&["-c", "user.name=AzCI", "-c", "user.email=azci@localhost", "commit-tree", &tree, "-p", &parent, "-m", message], None)
    }

    fn push(&self, commit: &str, branch: &str) -> Result<(), String> {
        // the new commit is in the folder of the repository that is open
        let reached = self.repository.reach_address(&self.remote)?;
        let args = ["push", "--quiet", "--no-verify", "--recurse-submodules=no", "--", &self.remote, &format!("{commit}:refs/heads/{branch}")];
        run_git(reached.command().args(args), None, PUSH, Asks::AtTheTerminal).map(|_| ()).map_err(|why| why + &reached.note())
    }

    fn changes(&self) -> Result<Vec<String>, String> {
        let said = run_git(self.repository.command().args(["diff", "--name-only", "-z", crate::git::NOT_IN_SUBMODULES, "HEAD"]), None, LOCAL_GIT, Asks::Never)?;
        Ok(said.split('\0').filter(|name| !name.is_empty()).map(str::to_string).collect())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the job

/// The files that come back from a run: this many files and this many bytes, with the names of the files in the answer.
const MOST_BACK_FILES: usize = 20_000;
const MOST_BACK_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Copies the files of a folder into another, below it: the files of a run come back where the caller asked.
fn copy_tree(from: &Path, to: &Path) -> Result<usize, String> {
    copy_capped(from, to, MOST_BACK_FILES, MOST_BACK_BYTES)
}

/// [`copy_tree`] with the largest count and the largest sum of bytes named; a folder that holds more is an error that names the
/// limit and the first file past it.
fn copy_capped(from: &Path, to: &Path, most_files: usize, most_bytes: u64) -> Result<usize, String> {
    fn walk(from: &Path, to: &Path, count: &mut usize, bytes: &mut u64, most: (usize, u64)) -> Result<(), String> {
        fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
        let mut entries: Vec<_> = fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let kind = entry.file_type().map_err(|e| format!("{}: {e}", entry.path().display()))?;
            let target = to.join(entry.file_name());
            if kind.is_dir() {
                walk(&entry.path(), &target, count, bytes, most)?;
            } else if kind.is_file() {
                let size = entry.metadata().map_err(|e| format!("{}: {e}", entry.path().display()))?.len();
                *count += 1;
                *bytes = bytes.saturating_add(size);
                if *count > most.0 || *bytes > most.1 {
                    return Err(format!(
                        "the files that came back are more than {} files or {} bytes (at {}): the rest stays in the download of the run",
                        most.0,
                        most.1,
                        entry.path().display()
                    ));
                }
                fs::copy(entry.path(), &target).map_err(|e| format!("{}: {e}", target.display()))?;
            }
        }
        Ok(())
    }
    let (mut count, mut bytes) = (0, 0);
    walk(from, to, &mut count, &mut bytes, (most_files, most_bytes))?;
    Ok(count)
}

/// The folder of the files the job uploaded, in a download of the run: `<dir>/<artifact>/azci-forge-out`.
fn out_of(download: &Path) -> Option<PathBuf> {
    fs::read_dir(download).ok()?.flatten().map(|e| e.path().join(OUT_DIR)).find(|p| p.is_dir())
}

/// What happens to a job on a forge once the branch is pushed: the dispatch, the wait, the files. The exit code of the job.
fn through(forge: &dyn Forge, offer: &Offer, branch: &str, keep: &Path) -> Result<u8, String> {
    let assumed: Vec<String> = offer.assume.iter().map(|(name, _)| name.clone()).collect();
    let request = Request {
        reference: branch.to_string(),
        runner: offer.runner.clone(),
        command: runner_command(offer.file, offer.job, offer.forward, &assumed),
        artifacts: format!("{OUT_DIR}/**"),
        ..Request::default()
    };
    let handle: Handle = forge.dispatch(&request)?;
    crate::say(&format!("job {} of {} is run {} on {}: {}", offer.job, offer.file, handle.id, offer.runner, handle.url));
    let outcome = forge.wait(&handle)?;
    let download = keep.join(handle.id.to_string());
    // the files of a job that failed are as useful as the files of one that passed
    forge.fetch(&handle, &download)?;
    if let Some(out) = out_of(&download) {
        if let Some(to) = offer.collect {
            let copied = copy_tree(&out.join("collect"), to)?;
            crate::say(&format!("{copied} files of the job are in {}", to.display()));
        }
        if let Some(to) = offer.json_to {
            fs::copy(out.join("result.json"), to).map_err(|e| format!("the report of the job is not in the files of the run: {}: {e}", to.display()))?;
        }
    } else if offer.collect.is_some() || offer.json_to.is_some() {
        return Err(format!("the run uploaded no {OUT_DIR}: the job did not get as far as writing its files; the log: {}", handle.url));
    }
    match forge.log(&handle, if outcome.passed { 20 } else { 80 }) {
        Ok(log) => crate::say(&log),
        Err(why) => crate::say(&format!("the log was not read: {why}")),
    }
    crate::say(&format!(
        "job {} on the forge: {} in {} s (run {}, the files are in {})",
        offer.job,
        if outcome.passed { "passed" } else { outcome.conclusion.as_str() },
        outcome.seconds,
        handle.id,
        download.display()
    ));
    Ok(if outcome.passed { 0 } else { 1 })
}

/// The job on the forge: the files that leave with the branch are judged and listed, the old branches of AzCI are deleted, the branch
/// is made and pushed, the job runs, the branch is deleted whatever came of it.
pub fn run(forge: &dyn Forge, repo: &dyn Repo, offer: &Offer, extras: &[Extra], keep: &Path, now: u64) -> Result<u8, String> {
    let leaving = leaving_of(&repo.changes()?, extras);
    leak_refusal(&leaving, forge, offer.allow_public)?;
    if !leaving.is_empty() {
        crate::say(&leaving_line(&leaving));
    }
    match forge.refs(REF_PREFIX) {
        Ok(refs) => {
            for old in stale(&refs, now) {
                match forge.delete(&Target::Ref(old.clone())) {
                    Ok(()) => crate::say(&format!("branch {old} of an earlier run was a day old: deleted")),
                    Err(why) => crate::say(&format!("branch {old} of an earlier run is a day old and is still there: {why}")),
                }
            }
        }
        Err(why) => crate::say(&format!("the old branches of AzCI were not looked for: {why}")),
    }
    let branch = ref_name(offer.job, now);
    let commit = repo.commit(extras, &format!("AzCI: job {} of {}", offer.job, offer.file))?;
    repo.push(&commit, &branch)?;
    let result = through(forge, offer, &branch, keep);
    if let Err(why) = forge.delete(&Target::Ref(branch.clone())) {
        crate::say(&format!("the branch {branch} is still there, the next run deletes it after a day: {why}"));
    }
    result
}

/// The job file and the job, read by `azci job`, for a forge: the refusals first, then the run.
pub fn command(store: &Store, node_name: &str, offer: Offer, secrets: &BTreeSet<String>, publishers: &[String], reusable: bool) -> Result<u8, String> {
    let not_offloaded = |why: String| format!("job {} is not offloaded to {node_name}: {why}", offer.job);
    if let Some(why) = refusal(secrets, publishers, reusable) {
        return Err(not_offloaded(why));
    }
    // the folders of --assume go into the branch: more than 20 MiB of them is a reason to keep the job where its files are
    let extras = gather(offer.assume, MOST_EXTRA_BYTES).map_err(not_offloaded)?;
    let node = ForgeNode::load(store, node_name)?;
    let github = Github::new(store, &node, &RealGh);
    let repo = GitRepo::open(store, &offer.root, &node)?;
    let keep = crate::forge::folder(store).join(&node.name).join("runs");
    run(&github, &repo, &offer, &extras, &keep, crate::clock::now_s())
}

#[cfg(test)]
#[path = "offload_test.rs"]
mod tests;
