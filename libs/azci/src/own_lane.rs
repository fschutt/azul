//! The own lane: the jobs of a repository whose line `native` is approved run on the machine itself, with its own compilers and its warm build
//! folders.
//!
//! The line stands in the azci.json of the main branch, and a person approves it with everything else there (`azci config approve`, or AzWorkspace).
//! Then `azci run ci:push --native` runs the jobs of its workflows here, and `azci run --native -- 'COMMAND'` one command. The repository is the one that
//! the `origin` of the checkout names. One without that line and a pull request stay in the WASM lane. So does what another machine sends, unless it is a
//! single command and both the owner of the network and the person at this machine allowed that here (`native_sent.rs`). When the line goes from the main branch, or the approval does (`azci config forget`), the lane is shut again.
//!
//! A workflow job runs in a place: a checkout of azci's own below `places` of its folder, at exactly the commit of the run. Before a job
//! everything goes that is not a file of the commit, but for the folders that a build tool marks as a cache (`CACHEDIR.TAG`, as cargo does for
//! `target`). So the next commit compiles what it changed. The job reads its commit and no other one of the clone (`own_commit.rs`).
//!
//! One number says how much of the disk azci may hold for this lane, the compile cache, the build folders and the files of its jobs together:
//! `AZCI_DISK_MAX_MB`, else `[disk] max_mb` of ci.toml, else a third of the disk. A fifth of it is the compile cache's and a tenth the jobs'. When
//! the build folders are over the rest, those that were used longest ago go first, and the compile cache fills them again. A place holds one job at a time. `env: AZCI_PLACE: NAME` of a job names the place;
//! jobs of one name take turns and share its build folders, jobs of two names run side by side.
//!
//! The steps get the short list of variables that native steps get, and never one that looks like a secret. `sudo` and its like are never the
//! real ones.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use crate::{
    approval::Shut,
    azci_approve::{native_lane, recorded, Find, NotNative},
    azci_json::Rules,
    ci_run::Fate,
    dircache::Listing,
    end::{Cause, Full},
    export::Unknown,
    follow::{self, StepLine},
    git,
    job::{Job, Printed, Spec, State, Status, Store},
    job_run::{self, StepReport},
    job_walls::{JobWalls, Steps},
    native_linux, nodejs,
    own_box::{self, By, Leaves},
    own_commit::{self, Copied, History},
    own_end::{BoxEnd, Has, Left, Limit, NoBox, NotStarted, Refused},
    own_leave::Leave,
    own_limits,
    own_size::Size,
    own_sources::Whose,
    private, processor,
    refusal::Refusal,
    runner,
    standing::KeptFor,
    system,
    tool_version::{self, Ours, Program},
    verdict::{JobVerdict, Lane},
    workflow::{self, Workflow},
};

/// The variable of a job that names its place.
pub static PLACE_VARIABLE: &str = "AZCI_PLACE";
/// The place of a job that names none.
static DEFAULT_PLACE: &str = "build";
/// The folder of the places, in the folder of the store.
pub const PLACES: &str = "places";
/// The file in the folder of a job that makes it a command of this lane: the folder that the command runs in.
const FOLDER_FILE: &str = "own-folder";
/// The file in the folder of a job that marks a workflow job of this lane.
const PLACE_FILE: &str = "own-place";
/// Says that a step of the job ran emulated, and by what.
const EMULATED_FILE: &str = "emulated";
/// The file in the folder of a job with the number of the process group that runs for it now.
const GROUP_FILE: &str = "own-group";
/// The mark of a folder that a build tool can make again.
const CACHE_MARK: &str = "CACHEDIR.TAG";
/// How long a job waits for its place.
pub const MOST_WAIT: Duration = Duration::from_secs(12 * 3600);
/// How long a command has to end after the first signal.
pub const GRACE: Duration = Duration::from_secs(3);
/// How long a command that names no limit may run.
pub const COMMAND_LIMIT: Duration = Duration::from_secs(24 * 3600);
const BEAT_EVERY: Duration = Duration::from_secs(1);
const MOST_CONTROL_BYTES: u64 = 4096;
/// How far below the top of a checkout a build folder is looked for.
const MOST_DEEP: usize = 5;
/// What the compile cache did for a job, in the folder of the job.
const CACHE_LOG: &str = "rustc-cache.log";
const MOST_CACHE_LOG_BYTES: u64 = 16 << 20;

// ---------------------------------------------------------------------------------------------------------------
// who may

/// A checkout whose jobs may run on this machine. What follows takes the folder from here and asks git no second time: a job that runs beside it can have
/// changed what git says.
#[derive(Debug)]
pub struct Admitted {
    pub repo: String,
    /// The folder of the checkout, without a link in its path.
    pub top: PathBuf,
    /// The way from there to the folder where the person stands.
    pub below: PathBuf,
    /// The folder of the repository that the checkout belongs to.
    pub common: PathBuf,
}

/// Says whether the line `native` of a repository, `owner/name` in small letters, is approved ([`native_lane`]).
type May<'a> = &'a dyn Fn(&str) -> Result<(), NotNative>;

/// The checkout that `folder` is in when the line `native` of its repository is approved, else what is missing. Whether the line counts for the commit
/// that runs is asked again with the commit ([`in_its_box`]).
pub fn admitted(root: &Path, folder: &Path) -> Result<Admitted, Refused> {
    admitted_from(root, folder, "origin")
}

/// [`admitted`] for the repository that the remote `remote` of the checkout names: what a watcher follows is what runs.
pub fn admitted_from(root: &Path, folder: &Path, remote: &str) -> Result<Admitted, Refused> {
    admitted_with(root, folder, remote, &|repo| native_lane(repo, &recorded))
}

fn admitted_with(root: &Path, folder: &Path, remote: &str, may: May) -> Result<Admitted, Refused> {
    if native_linux::current_uid() == 0 {
        return Err(Refused::Root);
    }
    let (top, below) = checkout_with(folder)?;
    let approved = |at: &Path| -> Result<String, Refused> {
        let url = git::Repository::at(at).and_then(|repository| repository.address(remote)).ok();
        let repo = url.and_then(|url| crate::github::repository(&url)).ok_or_else(|| Refused::NoRepository { remote: remote.to_string() })?.to_ascii_lowercase();
        may(&repo).map(|()| repo.clone()).map_err(|why| Refused::NotApproved { repo, why })
    };
    let repo = approved(&top)?;
    let (repo, common) = match not_of_a_job(root, may, &top)? {
        Stands::Alone => (repo, common_folder(&top)),
        Stands::WorktreeOf(outer) => (approved(&outer)?, common_folder(&outer)),
    };
    let common = common.and_then(|common| fs::canonicalize(common).ok()).ok_or_else(|| Refused::NoCheckout(format!("{}: its repository is not known", top.display())))?;
    Ok(Admitted { repo, top, below, common })
}

/// Whose word counts for a checkout.
enum Stands {
    /// Its own.
    Alone,
    /// The one of the checkout that it lies in: a job that runs there can write its `.git`, which is a file.
    WorktreeOf(PathBuf),
}

/// A repository inside of a checkout where native jobs run can be the work of a job: its address, its settings and its list of objects are then the
/// words of that job. Only what the outer repository knows runs from there: a submodule of it and a worktree of it. In the folders of azci where jobs write
/// everything is the work of a job.
fn not_of_a_job(root: &Path, may: May, top: &Path) -> Result<Stands, Refused> {
    // where azci cannot say whether jobs run in a repository, they may have
    let has_jobs = |name: String| match may(&name.to_ascii_lowercase()) {
        Err(NotNative::NoLine | NotNative::Shut(Shut::NoRecord)) => false,
        Ok(()) | Err(NotNative::Gone | NotNative::Shut(_)) => true,
    };
    if let Some(store) = fs::canonicalize(root).ok().filter(|store| store.starts_with(top)) {
        return Err(Refused::HoldsStore { top: top.to_path_buf(), store });
    }
    let mut stands = Stands::Alone;
    let by_a_job = |inside: &Path| Err(Refused::OfAJob { made: top.to_path_buf(), inside: inside.to_path_buf() });
    if let Some(folder) = [PLACES, own_commit::COMMITS, own_box::FOLDER, "jobs"].iter().filter_map(|name| fs::canonicalize(root.join(name)).ok()).find(|folder| top.starts_with(folder)) {
        return by_a_job(&folder);
    }
    let not_known = |outer: &Path, why: git::Trouble| Refused::OuterNotKnown { made: top.to_path_buf(), outer: outer.to_path_buf(), why };
    for above in top.ancestors().skip(1).filter(|above| fs::symlink_metadata(above.join(".git")).is_ok()) {
        let repository = match git::Repository::at(above) {
            Ok(repository) => repository,
            // no job of this user runs in one of another user, or in a folder that only looks like one
            Err(git::Trouble::NoRepository(_) | git::Trouble::OfAnother { .. }) => continue,
            Err(why) => return Err(not_known(above, why)),
        };
        if repository.settings.all("remote", Some("origin"), "url").is_empty() {
            continue;
        }
        let url = repository.address("origin").map_err(|why| not_known(above, why))?;
        if !crate::github::repository(&url).is_some_and(has_jobs) {
            continue;
        }
        if is_worktree(top, above) {
            stands = Stands::WorktreeOf(above.to_path_buf());
        } else {
            let submodules = submodules(above).map_err(|why| not_known(above, why))?;
            if !top.strip_prefix(above).is_ok_and(|below| submodules.iter().any(|(path, there)| *there && path == below)) {
                return by_a_job(above);
            }
        }
    }
    Ok(stands)
}

/// Whether the repository at `of` made the checkout `top` with `git worktree`: the folder that its `.git` file names is one of the list that this repository
/// keeps, where no job writes.
fn is_worktree(top: &Path, of: &Path) -> bool {
    let is_file = fs::symlink_metadata(top.join(".git")).is_ok_and(|meta| meta.is_file());
    let own = git::Repository::at(top).ok().and_then(|repository| fs::canonicalize(repository.folder).ok());
    let list = common_folder(of).and_then(|common| fs::canonicalize(common.join("worktrees")).ok());
    is_file && own.is_some_and(|own| own.parent().is_some_and(|parent| Some(parent) == list.as_deref()))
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
fn fetched_into(common: &Path) -> Result<String, String> {
    let list = common.join("worktrees");
    let mut folders = vec![common.to_path_buf()];
    match fs::read_dir(&list) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        others => {
            for entry in others.map_err(|e| crate::fsio::io_error(&list, &e))? {
                folders.push(entry.map_err(|e| crate::fsio::io_error(&list, &e))?.path());
            }
        }
    }
    let mut all = String::new();
    for file in folders.into_iter().map(|folder| folder.join("FETCH_HEAD")) {
        match fs::metadata(&file) {
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => continue,
            Err(e) => return Err(crate::fsio::io_error(&file, &e)),
            // a pipe would keep the reader waiting
            Ok(meta) if !meta.is_file() => return Err(format!("{}: not a file", file.display())),
            Ok(_) => {}
        }
        // the name of a branch need not be text
        all.push_str(&String::from_utf8_lossy(&fs::read(&file).map_err(|e| crate::fsio::io_error(&file, &e))?));
        all.push('\n');
    }
    Ok(all)
}

/// Refuses a commit that this clone knows from a pull request or from another remote only. One that no ref holds is the person's own.
pub fn own_commit(checkout: &Path, sha: &str) -> Result<(), String> {
    let repository = git::Repository::at(checkout)?;
    let refs = repository.line(&["for-each-ref", "--format=%(refname)", "--contains", sha])?;
    // a pull request that was fetched and has no name yet
    let fetched = fetched_into(&repository.common)?;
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
    match crate::ci_run::fate_on(this_system(), workflow, job, None, listing) {
        Fate::Run => match (unmet(job).or_else(|| other_processor(job)).or_else(|| job_run::plan_with(workflow, job, Unknown::Skip, listing).map_or_else(Some, |plan| node_of(&plan).err())), verdict.map(|verdict| verdict.of_cell(&job.id))) {
            (Some(why), _) => Fate::Block(why),
            (None, Some(v)) if v.lane == Lane::GitHubOnly => Fate::LeaveOut(Cause::OnlyOnGitHub, format!("{}: {}", v.lane.phrase(), crate::ci_run::first_blocker(v))),
            (None, _) => Fate::Run,
        },
        other => other,
    }
}

/// The versions of a program that azci itself can put into a native job: of Node the pinned ones. What the system of the box brings is not
/// known here.
pub fn own_versions(program: Program) -> Vec<Ours> {
    match program {
        Program::Node => nodejs::pins_here(crate::runtime::MANIFEST).unwrap_or_default().into_iter().map(|pin| Ours::Known(pin.version)).collect(),
        Program::Python | Program::Ruby | Program::Go => Vec::new(),
    }
}

/// Why a job whose `runs-on` names another system than this machine has is not started here.
pub fn other_system(job: &workflow::Job) -> Option<String> {
    let (asked, here) = (job.platform.os, this_system());
    let name = |system: workflow::Os| system.runner_name().unwrap_or("a system that azci does not know");
    // on Linux the label of a machine of one's own is taken, as ever
    let differs = asked != here && (asked != workflow::Os::Unknown || here != workflow::Os::Linux);
    differs.then(|| format!("it runs on {}, and this machine is {}", name(asked), name(here)))
}

/// The system of this machine, as a workflow names it.
pub fn this_system() -> workflow::Os {
    match std::env::consts::OS {
        "macos" => workflow::Os::Mac,
        "windows" => workflow::Os::Windows,
        _ => workflow::Os::Linux,
    }
}

/// Why a job whose `runs-on` names another kind of processor than this machine has is not started here. One that names none runs on any.
pub fn other_processor(job: &workflow::Job) -> Option<String> {
    let (asked, here) = (job.platform.arch, crate::plan::this_arch());
    let differs = asked != workflow::Arch::Unknown && asked != here;
    differs.then(|| format!("it runs on {}, and this machine is {}", crate::plan::arch_name(asked), crate::plan::arch_name(here)))
}

/// The Node that the box of a job gets; `None` when no step sets one up.
///
/// # Errors
///
/// Why the job is not started: it asks for a major version that azci does not have, or for two, or no Node is pinned for this machine.
fn node_of(plan: &job_run::Plan) -> Result<Option<nodejs::Pin>, String> {
    if !plan.steps.iter().any(|step| matches!(&step.act, job_run::Act::StandIn { tools, .. } if tools.contains(&"node"))) {
        return Ok(None);
    }
    let pins = nodejs::pins_here(crate::runtime::MANIFEST)?;
    let mut taken: Option<String> = None;
    for (program, fit, ours) in tool_version::of_plan(plan, &own_versions) {
        if let Some(why) = tool_version::refusal(program, &fit, &own_versions(program)) {
            return Err(why);
        }
        let Ours::Known(version) = ours else { continue };
        match &taken {
            Some(first) if *first != version => return Err(format!("its steps ask for Node {first} and Node {version}, and the box of a native job has one")),
            Some(_) => {}
            None => taken = Some(version),
        }
    }
    let wanted = |pin: &nodejs::Pin| taken.as_ref().is_none_or(|version| pin.version == *version);
    Ok(pins.into_iter().find(wanted))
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

/// The place of the commands that the member `sender` sends. Each one has a place of its own for each repository: what one leaves in the build folders
/// decides no result of another. No job can name it, because a name has no `+`.
fn place_of_member(sender: &str) -> String {
    let id = crate::cache::id_of(azul_crypto::hash::HashRole::Id, &[b"the place of a member\0", sender.as_bytes()]);
    format!("{OF_A_MEMBER}{}", &id[id.len() - 24..])
}

/// How the name of a member's place begins.
const OF_A_MEMBER: &str = "by+";

/// Whose place it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner<'a> {
    Person,
    /// The name that all places of this member have, one in the folder of each repository.
    Member(&'a str),
}

fn owner_of(place: &Path) -> Owner<'_> {
    match place.file_name().and_then(|name| name.to_str()) {
        Some(name) if name.starts_with(OF_A_MEMBER) => Owner::Member(name),
        Some(_) | None => Owner::Person,
    }
}

/// What the jobs of one member for one repository left for the next one of his: what cargo fetched, and what was compiled. The folder lies beside their
/// place and goes with it. No other job reads it, and his jobs read nothing of the person's: the first one fetches and compiles everything itself.
#[derive(Debug)]
pub struct Leftovers(PathBuf);

impl Leftovers {
    pub fn cargo(&self) -> PathBuf {
        self.0.join("cargo")
    }

    pub fn cache(&self) -> PathBuf {
        self.0.join("cache")
    }
}

/// The folder of [`Leftovers`] beside a place. No place has such a name, because a name has no dot.
fn leftovers_of(place: &Path) -> PathBuf {
    place.with_extension(LEFTOVERS)
}

const LEFTOVERS: &str = "left";

/// The place that the variables of a job name.
pub fn place_of(env: &[(String, String)]) -> Result<String, String> {
    match env.iter().rev().find(|(name, _)| name == PLACE_VARIABLE) {
        None => Ok(DEFAULT_PLACE.to_string()),
        Some((_, name)) if is_name(name) => Ok(name.clone()),
        Some((_, name)) => Err(format!("{PLACE_VARIABLE}: {name:?}: a place is named with letters, digits, - and _")),
    }
}

/// How the name of a place begins that belongs to the runs of other branches. It stands in front, so that no name of a job makes the beginning of a
/// member's place out of it.
const OF_OTHER_BRANCHES: &str = "other+";

/// The place of a job in its run. What a run of another branch leaves is not what the runs of the default branch begin with, so it has a place of its
/// own, and no job of the default branch can name that one: a name has no `+`.
fn place_in_run(env: &[(String, String)], leaves: Leaves) -> Result<String, String> {
    let name = place_of(env)?;
    Ok(match leaves {
        Leaves::ForTheNext => name,
        Leaves::Nothing => format!("{OF_OTHER_BRANCHES}{name}"),
    })
}

/// A checkout of this lane, held by one job.
#[derive(Debug)]
pub struct Place {
    pub dir: PathBuf,
    _held: crate::fsio::Lock,
    /// The commit whose files are in the place; `None`: another member sent them.
    commit: Option<Copied>,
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

/// The checkout that a folder is in, and the way from its top to the folder. The top is where the nearest `.git` lies. git is not asked for it: the settings
/// of a repository can name any other folder as the one of its files (`core.worktree`), and a file in it any other repository as the one of its history.
fn checkout_with(folder: &Path) -> Result<(PathBuf, PathBuf), Refused> {
    let none = |why: String| Refused::NoCheckout(format!("{} is in no checkout of git: {why}", folder.display()));
    let real = fs::canonicalize(folder).map_err(|e| none(e.to_string()))?;
    let top = real.ancestors().find(|at| fs::symlink_metadata(at.join(".git")).is_ok()).ok_or_else(|| none("no folder above it has a .git".to_string()))?;
    let away = |to: PathBuf| Refused::PointsAway { made: top.to_path_buf(), to };
    let own = top.join(".git");
    if fs::symlink_metadata(&own).is_ok_and(|meta| meta.is_symlink()) {
        return Err(away(fs::canonicalize(&own).unwrap_or(own)));
    }
    if own.is_dir() && fs::symlink_metadata(own.join("commondir")).is_ok() {
        return Err(away(common_folder(top).unwrap_or_else(|| own.join("commondir"))));
    }
    let repository = git::Repository::at(top).map_err(|why| none(why.into()))?;
    // the git of a step, and that of the person, go where the settings say
    let says = repository.settings.last("core", None, "worktree").map(|to| repository.folder.join(to));
    if let Some(says) = says.filter(|says| fs::canonicalize(says).ok().as_deref() != Some(top)) {
        return Err(away(says));
    }
    if repository.top.as_deref() != Some(top) {
        return Err(away(repository.folder));
    }
    Ok((top.to_path_buf(), real.strip_prefix(top).unwrap_or(Path::new("")).to_path_buf()))
}

/// How the repository of a person is stored, as settings without a login, a program or an address with a token.
pub fn plain_settings(files: &Path) -> String {
    let settings = git::Repository::at(files).map(|repository| repository.settings).unwrap_or_default();
    let core = ["repositoryformatversion", "filemode", "bare", "ignorecase", "symlinks", "precomposeunicode", "sparsecheckout", "sparsecheckoutcone"];
    let mut out = String::new();
    for one in settings.0.iter().filter(|one| one.part.is_none() && (one.section == "extensions" || (one.section == "core" && core.contains(&one.name.as_str())))) {
        let value = one.value.as_deref().unwrap_or("true");
        if value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            out.push_str(&format!("[{}]\n\t{} = {value}\n", one.section, one.name));
        }
    }
    let url = git::Repository::at(files).ok().and_then(|repository| address_of(&repository).ok()).filter(|url| url.starts_with("https://github.com/") && !url.contains(char::is_control)).unwrap_or_default();
    out + &format!("[remote \"origin\"]\n\turl = {url}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n")
}

/// The submodules of a checkout from its top, also those of submodules, and whether each one was fetched. git looks for a repository in the
/// folder of any of them.
pub fn submodules(files: &Path) -> Result<Vec<(PathBuf, bool)>, git::Trouble> {
    let (mut found, mut todo) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(at) = todo.pop() {
        let list = git::out_in(&files.join(&at), &["ls-files", "--stage", "-z"])?;
        let named = list.split(|b| *b == 0).filter(|line| line.starts_with(b"160000 ")).filter_map(|line| file_name(line.splitn(2, |b| *b == b'\t').nth(1)?).ok());
        let all: Vec<(PathBuf, bool)> = named.map(|name| at.join(name)).map(|path| (path.clone(), fs::symlink_metadata(files.join(path).join(".git")).is_ok())).collect();
        todo.extend(all.iter().filter(|(_, there)| *there).map(|(path, _)| path.clone()));
        found.extend(all);
    }
    Ok(found)
}

/// The worktrees of the repository at `common` that lie below the checkout `top`, by their way from there. The list is the one that this repository
/// keeps, and what it names counts when it is there. One in the `.git` of the checkout is left out: a job writes nothing there.
pub fn worktrees(common: &Path, top: &Path) -> Vec<PathBuf> {
    let lists = fs::read_dir(common.join("worktrees")).into_iter().flatten().flatten().map(|entry| entry.path());
    // with `worktree.useRelativePaths` the way begins at the folder of the list
    let named = lists.filter_map(|at| crate::fsio::read_text_capped(&at.join("gitdir"), MOST_CONTROL_BYTES).ok().map(|text| at.join(text.trim_end_matches('\n'))));
    let there = named.filter(|own| fs::symlink_metadata(own).is_ok_and(|meta| meta.is_file())).filter_map(|own| fs::canonicalize(own.parent()?).ok());
    let mut found: Vec<PathBuf> = there.filter_map(|at| at.strip_prefix(top).ok().filter(|below| !below.as_os_str().is_empty() && !below.starts_with(".git")).map(Path::to_path_buf)).collect();
    found.sort();
    found
}

/// The folder of the repository that a worktree belongs to.
pub fn common_folder(files: &Path) -> Option<PathBuf> {
    git::Repository::at(files).ok().map(|repository| repository.common)
}

/// git in the place `dir`, whose repository azci has just made.
fn in_place(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    git::out(git::own(&dir.join(".git"), Some(dir)).args(args)).map_err(String::from)
}

fn is_commit(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The commit that the checkout is at, in full.
pub fn head_of(checkout: &Path) -> Result<String, String> {
    git::line_in(checkout, &["rev-parse", "--verify", "HEAD^{commit}"]).map_err(String::from).and_then(|sha| if is_commit(&sha) { Ok(sha) } else { Err(format!("{sha:?} is no commit")) })
}

/// The first line of the message of the commit that the checkout is at; empty where git does not say.
pub fn subject_of(checkout: &Path) -> String {
    git::line_in(checkout, &["log", "-1", "--format=%s"]).unwrap_or_default()
}

/// How many files of the checkout differ from its commit: a job of this lane runs the commit.
pub fn changed_files(checkout: &Path) -> Result<usize, git::Trouble> {
    git::out_in(checkout, &["status", "--porcelain", "-z", "--untracked-files=no", git::NOT_IN_SUBMODULES]).map(|out| out.split(|b| *b == 0).filter(|line| !line.is_empty()).count())
}

/// Whether a file lies in the checkout and says the same as the commit has at its place. The ends of its lines may be those of Windows.
pub fn is_of_commit(checkout: &Path, file: &Path, sha: &str) -> bool {
    const MOST: u64 = 4 << 20;
    let whole = |path: &Path| fs::canonicalize(path).ok();
    let (Some(top), Some(at)) = (whole(checkout), whole(file)) else { return false };
    let Ok(inside) = at.strip_prefix(&top) else { return false };
    let Some(name) = inside.components().map(|part| part.as_os_str().to_str()).collect::<Option<Vec<_>>>() else { return false };
    let unix = |text: String| text.replace("\r\n", "\n");
    match (crate::fsio::read_text_capped(&at, MOST), crate::azci_json::blob_at(checkout, sha, &name.join("/"), MOST)) {
        (Ok(here), Ok(Some(there))) => unix(here) == unix(there),
        _ => false,
    }
}

impl Place {
    /// Puts the checkout on the branch of the run, as the checkout of GitHub does: a plain `git push` goes there.
    pub fn on_branch(&self, branch: &str, sha: &str) -> Result<(), String> {
        let full = format!("refs/heads/{branch}");
        in_place(&self.dir, &["update-ref", &full, sha])?;
        in_place(&self.dir, &["symbolic-ref", "HEAD", &full])?;
        in_place(&self.dir, &["config", &format!("branch.{branch}.remote"), "origin"])?;
        in_place(&self.dir, &["config", &format!("branch.{branch}.merge"), &full]).map(|_| ())
    }

    /// The repository with the commit of the place, and with nothing else of the clone.
    pub fn repository(&self) -> Result<&Path, String> {
        self.commit.as_ref().map(Copied::repository).ok_or_else(|| format!("the place {} has files without a commit", self.dir.display()))
    }

    /// Takes the place `name` for `repo` and puts the commit `sha` of the repository at `from` into it. Waits while another job has it, and says so.
    /// `stop` is asked while it waits.
    #[allow(clippy::too_many_arguments)]
    pub fn take(root: &Path, from: &Path, repo: &str, sha: &str, history: History, name: &str, wait: Duration, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Place, String> {
        if !is_commit(sha) {
            return Err(format!("{sha:?} is no commit"));
        }
        let mut place = Place::hold(root, repo, name, wait, stop, say)?;
        let dir = &place.dir;
        let source = Source::of(from, sha)?;
        let commit = Copied::of(root, repo, &source.clone, sha, history, say)?;
        if let Err(why) = prepare(dir, &source.url, &commit, sha, say) {
            // a job can leave a folder that nobody may write, or a repository that git does not read: the place is made anew, once
            say(&format!("the place {} is made anew: {why}", dir.display()));
            remove_tree(dir).and_then(|()| prepare(dir, &source.url, &commit, sha, say)).map_err(|why| format!("the place {}: {why}", dir.display()))?;
        }
        // drop: a job of the person starts all the same, and the look at the disk before its box says what is missing for it
        let _ = place.room(root, 0, say);
        place.commit = Some(commit);
        Ok(place)
    }

    /// Takes the place of the commands that the member `sender` sends for `repo`, and what they left. No job of this machine reads either. Its files are
    /// those of the job before until [`Place::fill`].
    pub fn of_member(root: &Path, sender: &str, repo: &str, wait: Duration, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<(Place, Leftovers), String> {
        let place = Place::hold(root, repo, &place_of_member(sender), wait, stop, say)?;
        let leftovers = Leftovers(leftovers_of(&place.dir));
        Ok((place, leftovers))
    }

    /// Moves the files of `from`, which another member sent for `repo`, into the place. Without room for them they stay where they are, and the error is
    /// the reason.
    pub fn fill(&self, root: &Path, from: &Path, repo: &str, say: &mut dyn FnMut(&str)) -> Result<(), String> {
        // the sender reads the log of the job, and what goes here are places of other repositories
        self.room(root, bytes_of(from), &mut |line| eprintln!("AzCI: {line}")).map_err(String::from)?;
        self.take_files(from, repo, say)
    }

    fn take_files(&self, from: &Path, repo: &str, say: &mut dyn FnMut(&str)) -> Result<(), String> {
        let dir = &self.dir;
        let below = walked(dir).below;
        if below != Below::Open {
            // the files of the job are moved, so a second try would not find them: a place in which something cannot be read or written goes before
            say(&format!("the place {} is made anew: the job before left something in it that cannot be read or written", dir.display()));
            remove_tree(dir)?;
        }
        let filled = (|| {
            let kept = crate::native_sent::settle(from, dir, &is_marked_and_open)?;
            git::init(dir, git::Made::ForFiles, git::Format::Sha1)?;
            settle(&dir.join(".git"), &format!("https://github.com/{repo}"), false)?;
            crate::native_sent::name_files(dir)?;
            Ok::<Vec<String>, String>(kept)
        })();
        let kept = filled.map_err(|why| {
            // half of it is no place for the next one
            let left = remove_tree(dir).err().map(|why| format!("; it stays: {why}")).unwrap_or_default();
            format!("the place {}: {why}{left}", dir.display())
        })?;
        let kept = if kept.is_empty() { "nothing".to_string() } else { kept.join(", ") };
        say(&format!("the place {} has the files of the sender; kept from the jobs before: {kept}", dir.file_name().unwrap_or_default().display()));
        Ok(())
    }

    /// Notes that the place was used, and makes room for its job, which brings `more` bytes. An error: there is not enough.
    fn room(&self, root: &Path, more: u64, say: &mut dyn FnMut(&str)) -> Result<(), Refusal> {
        // drop: without the note the place counts as used at its last note, so it goes a little earlier when the disk is full
        let _ = private::write(&used_file(&self.dir), "");
        let (said, missing) = make_room(&root.join(PLACES), &self.dir, Room::here(root).places.saturating_sub(more), Short::of(system::disk_kb(root), system::inodes(root)));
        said.iter().for_each(|line| say(line));
        missing.refusal()
    }

    /// The box `name` writes in the place from now on: whoever takes the place next looks whether it is gone.
    pub fn note_box(&self, name: &str) -> Result<(), String> {
        let file = box_file(&self.dir);
        private::write(&file, name).map_err(|e| crate::fsio::io_error(&file, &e))
    }

    /// Waits until no other job has the place `name` of `repo`, and nothing of an earlier one runs in it.
    fn hold(root: &Path, repo: &str, name: &str, wait: Duration, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Place, String> {
        let folder = root.join(PLACES).join(repo.replace('/', "--"));
        private::make_folder(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let dir = folder.join(name);
        let lock = lock_file_of(&dir);
        // a lock that is free can look taken for a moment: a program that a killed azci was starting has the open file until its exec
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
        // the box of the last job of the place, when its azci was killed: as long as it stands, its programs write here
        let stands = box_file(&dir);
        if let Ok(last) = crate::fsio::read_text_capped(&stands, 4096) {
            if own_box::gone_from(last.trim()) == Left::Programs {
                return Err(format!("the place {}: the box of its last job ({}) does not end, and nothing runs beside it", dir.display(), last.trim()));
            }
            let _ = fs::remove_file(&stands);
        }
        // what lies behind a link is not azci's
        if [&folder, &dir].iter().any(|at| fs::symlink_metadata(at).is_ok_and(|meta| meta.file_type().is_symlink())) {
            return Err(format!("the place {} is a link: remove it", dir.display()));
        }
        Ok(Place { dir, _held: held, commit: None })
    }
}

/// The clone of the person that a commit is taken from.
struct Source {
    clone: git::Source,
    /// The address of its origin.
    url: String,
}

/// The address of the repository without a login that the address of the clone can hold: it is written where a job reads it.
fn address_of(clone: &git::Repository) -> Result<String, String> {
    let url = clone.address("origin")?;
    Ok(crate::github::repository(&url).map_or(url, |name| format!("https://github.com/{name}")))
}

impl Source {
    fn of(from: &Path, sha: &str) -> Result<Source, String> {
        let clone = git::Repository::at(from)?;
        clone.out(&["cat-file", "-e", &format!("{sha}^{{commit}}")]).map_err(|_| format!("the clone {} has no commit {sha}", from.display()))?;
        Ok(Source { url: address_of(&clone)?, clone: git::Source::Here(Box::new(clone)) })
    }
}

/// Makes `dir` the checkout of `sha`. The objects are read from `commit`, which all jobs of this commit share.
fn prepare(dir: &Path, url: &str, commit: &Copied, sha: &str, say: &mut dyn FnMut(&str)) -> Result<(), String> {
    let repository = commit.repository();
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
    git::init(dir, git::Made::ForFiles, git::Format::of(sha))?;
    settle(&own, url, sha.len() == 64)?;
    if let Some(index) = &index {
        crate::fsio::write_whole(&own.join("index"), index)?;
    }
    let info = own.join("objects/info");
    fs::create_dir_all(&info).map_err(|e| format!("{}: {e}", info.display()))?;
    let objects = repository.join("objects");
    crate::fsio::write_whole(&info.join("alternates"), format!("{}\n", objects.display()))?;
    // the history ends where the copy says
    match fs::read(repository.join("shallow")) {
        Ok(cut) => crate::fsio::write_whole(&own.join("shallow"), cut)?,
        Err(_) => {
            let _ = fs::remove_file(own.join("shallow"));
        }
    }
    // a file that a job told git not to look at would stay as that job left it
    if index.is_some() && in_place(dir, &["ls-files", "-v"])?.split(|b| *b == b'\n').any(|line| line.first().is_some_and(|mark| *mark != b'H')) {
        fs::remove_file(own.join("index")).map_err(|e| format!("the index: {e}"))?;
    }
    in_place(dir, &["checkout", "-q", "--force", "--detach", sha])?;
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
    // the library goes down as deep as this program may have files open: with room for many a folder of a job could take the whole stack
    if system::open_files().is_some_and(|most| most <= 4096) && fs::remove_dir_all(path).is_ok() {
        return Ok(());
    }
    gone(remove_closed(path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Removes a folder whose folders nobody may write, or that is deeper than a program may have files open or a path may be long: what lies two levels
/// down is moved to the top until nothing does. Everything goes by handles, so a link that a program puts into the way leads nowhere.
#[cfg(target_os = "linux")]
fn remove_closed(path: &Path) -> std::io::Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
    // the folder behind the last name of the path, open for this user: the handle, and the path that means it
    let opened = |path: &Path| -> std::io::Result<(fs::File, PathBuf)> {
        let folder = system::place_of(path, libc::O_DIRECTORY)?;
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

/// What a repository tells git to start or to read stands in some files of it. For each that is there: which one it is and when it was changed last, as the
/// kernel says.
pub type Settings = BTreeMap<PathBuf, (u64, i64, i64)>;

/// The settings and the hooks of a repository, and those of its submodules and worktrees, which lie in `modules/NAME` and `worktrees/NAME`; the name of a
/// submodule can have a slash.
fn settings_of(repository: &Path) -> Settings {
    let below = |at: &Path| fs::read_dir(at).into_iter().flatten().flatten().collect::<Vec<_>>();
    let (mut found, mut todo) = (Settings::new(), vec![repository.to_path_buf()]);
    // the `.git` of a worktree is a file that names a folder
    found.extend(changed_at(repository).filter(|_| repository.is_file()).map(|when| (repository.to_path_buf(), when)));
    while let Some(at) = todo.pop() {
        let hooks = at.join("hooks");
        let files = ["config", "config.worktree", "commondir"].map(|name| at.join(name)).into_iter().chain(below(&hooks).into_iter().map(|entry| entry.path())).chain([hooks]);
        found.extend(files.filter_map(|path| changed_at(&path).map(|when| (path, when))));
        if at == repository {
            todo.extend(["modules", "worktrees"].map(|name| at.join(name)));
        } else {
            // these names are folders of a repository, or parts of the name of a submodule
            let is_one = fs::symlink_metadata(at.join("HEAD")).is_ok();
            let known = |entry: &fs::DirEntry| ["objects", "refs", "logs", "info", "hooks"].iter().any(|name| entry.file_name() == *name);
            todo.extend(below(&at).iter().filter(|entry| !(is_one && known(entry)) && entry.file_type().is_ok_and(|kind| kind.is_dir())).map(fs::DirEntry::path));
        }
    }
    found
}

/// The repositories below a checkout that git does not know as its submodules, by the folder that each is in, also those without files (`git init
/// --bare`) and those that say where the rest of them lies: git takes a folder with these names for one. Links are not followed.
pub fn strangers(top: &Path) -> Result<BTreeMap<PathBuf, Settings>, git::Trouble> {
    let (known, mut found, mut todo) = (submodules(top)?, BTreeMap::new(), vec![top.to_path_buf()]);
    while let Some(at) = todo.pop() {
        let own = at.join(".git");
        let has = |name: &str| fs::symlink_metadata(at.join(name)).is_ok();
        let bare = has("HEAD") && (has("commondir") || (has("objects") && has("refs")));
        let there = fs::symlink_metadata(&own).is_ok();
        if at != top && (there || bare) && !known.iter().any(|(path, _)| top.join(path) == at) {
            let repository = if there { own } else { at.clone() };
            found.insert(at.clone(), settings_of(&repository));
        }
        todo.extend(fs::read_dir(&at).into_iter().flatten().flatten().filter(|entry| entry.file_name() != ".git" && entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path()));
    }
    Ok(found)
}

/// A folder of a repository that a command sees and only reads.
pub struct Shown {
    pub folder: PathBuf,
    /// Whether the checkout or a submodule of it has its repository there: a job must not put another one in its place.
    pub known: bool,
    /// Files of it, by their way from there, and what the command reads in their place.
    pub covers: BTreeMap<PathBuf, String>,
}

/// The folders of repositories that a command in the checkout `top` reads and does not write: the one of its own repository (`common`), those of its
/// submodules, and of `strangers`, the ones that git does not know there, each that can hold a login. The settings in them are plain: they say how the
/// repository is stored. `say` hears of those that are not the repository's own.
pub fn shown(top: &Path, common: &Path, submodules: &[(PathBuf, bool)], strangers: &BTreeMap<PathBuf, Settings>, say: &mut dyn FnMut(&str)) -> Result<Vec<Shown>, String> {
    let mut covers = BTreeMap::from([(common.join("config"), plain_settings(top))]);
    let mut known = BTreeMap::from([(common.to_path_buf(), settings_of(common))]);
    for files in submodules.iter().filter(|(_, there)| *there).map(|(at, _)| top.join(at)) {
        let own = common_folder(&files).and_then(|own| fs::canonicalize(own).ok()).ok_or_else(|| format!("{}: its repository is not known", files.display()))?;
        covers.insert(own.join("config"), plain_settings(&files));
        known.insert(own.clone(), settings_of(&own));
    }
    let mut folders: BTreeSet<PathBuf> = known.keys().cloned().collect();
    let of = |at: &PathBuf| if at.join(".git").is_dir() { at.join(".git") } else { at.clone() };
    for (folder, settings) in strangers.iter().map(|(at, settings)| (of(at), settings)).chain(known.iter().map(|(folder, settings)| (folder.clone(), settings))) {
        // a pipe in the place of one would keep azci waiting
        for path in settings.keys().filter(|path| path.file_name().is_some_and(|name| name == "config" || name == "config.worktree") && path.is_file()) {
            // one that cannot be read here can still be read by the command
            let text = crate::fsio::read_text_capped(path, 1 << 20);
            if !covers.contains_key(path) && text.as_ref().map_or(true, |text| crate::own_sources::holds_a_login(text)) {
                say(&format!("{} can hold a login: the job sees settings without one there, and only reads that repository", path.display()));
                let files = path.parent().filter(|_| path.ends_with("config")).map(|at| if at.ends_with(".git") { at.parent().unwrap_or(at) } else { at });
                covers.insert(path.clone(), files.map(plain_settings).unwrap_or_default());
                folders.insert(folder.clone());
            }
            // the files that the settings read, and those that these read
            let mut todo: Vec<(PathBuf, String)> = text.into_iter().map(|text| (path.clone(), text)).collect();
            while let Some((at, text)) = todo.pop() {
                let beside = crate::own_sources::included(&text).into_iter().filter_map(|name| fs::canonicalize(at.parent()?.join(name)).ok());
                for file in beside.filter(|file| file.starts_with(&folder) && file.is_file()).collect::<Vec<_>>() {
                    if !covers.contains_key(&file) {
                        todo.extend(crate::fsio::read_text_capped(&file, 1 << 20).into_iter().map(|text| (file.clone(), text)));
                        covers.insert(file, String::new());
                        folders.insert(folder.clone());
                    }
                }
            }
        }
    }
    // git writes new settings into the first of these two, and makes the second when somebody asks for settings of one worktree: that can be while a job runs
    for at in covers.keys().filter(|path| path.ends_with("config")).filter_map(|path| path.parent().map(Path::to_path_buf)).collect::<Vec<_>>() {
        covers.insert(at.join("config.lock"), String::new());
        if fs::symlink_metadata(at.join("config.worktree")).is_err() {
            covers.insert(at.join("config.worktree"), String::new());
        }
    }
    // a folder in another one comes with it
    let mut all: Vec<Shown> = Vec::new();
    for folder in folders {
        if !all.iter().any(|one| folder.starts_with(&one.folder)) {
            all.push(Shown { known: known.keys().any(|at| at.starts_with(&folder)), folder, covers: BTreeMap::new() });
        }
    }
    for (path, text) in covers {
        for one in &mut all {
            if let Ok(below) = path.strip_prefix(&one.folder) {
                one.covers.insert(below.to_path_buf(), text.clone());
            }
        }
    }
    Ok(all)
}

/// Which file it is, and when it was changed last. No program can set that time.
#[cfg(unix)]
fn changed_at(path: &Path) -> Option<(u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).ok().map(|meta| (meta.ino(), meta.ctime(), meta.ctime_nsec()))
}

#[cfg(not(unix))]
fn changed_at(path: &Path) -> Option<(u64, i64, i64)> {
    let time = fs::symlink_metadata(path).and_then(|meta| meta.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((0, i64::try_from(time.as_secs()).ok()?, i64::from(time.subsec_nanos())))
}

/// The name of a file as git writes it.
#[cfg(unix)]
fn file_name(bytes: &[u8]) -> Result<PathBuf, String> {
    Ok(PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn file_name(bytes: &[u8]) -> Result<PathBuf, String> {
    git::file_name(bytes).map(PathBuf::from)
}

/// What this lane may hold on the disk, and how it is shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub all: u64,
    pub cache: u64,
    pub places: u64,
    /// The layers with the packages that jobs install.
    pub layers: u64,
}

impl Room {
    fn of(all: u64) -> Room {
        Room { all, cache: all / 5, places: all - all / 5 - all / 10, layers: all / 10 }
    }

    /// The room on this machine: the variable, the setting, or a third of the disk.
    pub fn here(root: &Path) -> Room {
        let named = std::env::var("AZCI_DISK_MAX_MB").ok().and_then(|text| text.trim().parse::<u64>().ok()).filter(|mb| *mb > 0);
        let set = named.or_else(crate::mesh::settings::disk_max_mb_setting).map(|mb| mb.saturating_mul(1 << 20));
        Room::of(set.or_else(|| system::disk_kb(root).map(|(total, _)| total.saturating_mul(1024) / 3)).unwrap_or(u64::MAX / 2))
    }
}

/// The places below `places`: each with its folder, all that is in it and when it was last used, the oldest first. What the jobs of a member left counts
/// with their place, also when the place itself is gone.
fn all_places(places: &Path) -> Vec<(std::time::SystemTime, PathBuf, Held)> {
    let folders = |at: &Path| fs::read_dir(at).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())).collect::<Vec<_>>();
    let mut found = Vec::new();
    let place_of = |folder: PathBuf| if folder.extension().is_some_and(|end| end == LEFTOVERS) { folder.with_extension("") } else { folder };
    for dir in folders(places).iter().flat_map(|repo| folders(repo)).map(place_of).collect::<std::collections::BTreeSet<PathBuf>>() {
        let used = fs::metadata(used_file(&dir)).and_then(|meta| meta.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let held = held_by(&dir);
        found.push((used, dir, held));
    }
    found.sort_by(|one, other| (one.0, &one.1).cmp(&(other.0, &other.1)));
    found
}

/// All that is in a place, with what the jobs of its member left beside it.
fn held_by(place: &Path) -> Held {
    let own = walked(place);
    match owner_of(place) {
        Owner::Person => own,
        Owner::Member(_) => {
            let left = walked(&leftovers_of(place));
            Held { bytes: own.bytes.saturating_add(left.bytes), files: own.files.saturating_add(left.files), below: own.below.max(left.below) }
        }
    }
}

/// The lock beside a place: whoever has it has the place.
fn lock_file_of(dir: &Path) -> PathBuf {
    dir.with_extension("lock")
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

/// What is missing on the disk to what a job needs to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Short {
    bytes: u64,
    files: u64,
}

impl Short {
    const OF_NOTHING: Short = Short { bytes: 0, files: 0 };

    /// `disk`: its kilobytes, all and the free ones. `files`: how many it can have, and how many more. A disk that does not say it is short of nothing.
    fn of(disk: Option<(u64, u64)>, files: Option<(u64, u64)>) -> Short {
        // a job on a Mac says what it needs before it starts (`mac_room.rs`)
        let job = if this_system() == workflow::Os::Mac { 0 } else { own_limits::Limits::small().disk };
        let starts = (job + own_limits::FLOOR_MB) * 1024;
        Short {
            bytes: disk.map_or(0, |(_, free)| starts.saturating_sub(free).saturating_mul(1024)),
            files: files.map_or(0, |(all, free)| all.saturating_mul(own_limits::FILES_FREE).div_ceil(100).saturating_sub(free)),
        }
    }

    fn less(self, held: &Held) -> Short {
        Short { bytes: self.bytes.saturating_sub(held.bytes), files: self.files.saturating_sub(held.files) }
    }

    /// The same, when all places together have `sum` bytes and may have `most`.
    fn over(self, sum: u64, most: u64) -> Short {
        Short { bytes: self.bytes.max(sum.saturating_sub(most)), files: self.files }
    }

    fn refusal(self) -> Result<(), Refusal> {
        if self == Short::OF_NOTHING { Ok(()) } else { Err(Refusal::NoRoom { bytes: self.bytes, files: self.files }) }
    }
}

/// When a place goes to make room for a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    First,
    Second,
    Last,
}

/// When the place `place` goes for the job that has the place `own`; `None`: never. A job of the person takes the place that was used longest ago, whoever
/// used it, and the build folders of its own place last. A job of another member first takes what the jobs of this member left, in the other repositories
/// and then in its own place, and after that what other members left. The places of the person never go for it: whoever may send jobs cannot make this
/// machine forget what the person compiled.
fn turn_of(own: &Path, place: &Path) -> Option<Turn> {
    match (owner_of(own), owner_of(place)) {
        (Owner::Person, Owner::Person | Owner::Member(_)) => Some(if place == own { Turn::Last } else { Turn::First }),
        (Owner::Member(_), Owner::Person) => None,
        (Owner::Member(one), Owner::Member(other)) if one == other => Some(if place == own { Turn::Second } else { Turn::First }),
        (Owner::Member(_), Owner::Member(_)) => Some(Turn::Last),
    }
}

/// Whether the machine has room for a job of another member once everything is gone that may go for it. It is asked before a file of the job is taken, and
/// nothing is removed yet.
pub fn room_for_a_member(root: &Path) -> Result<(), Refusal> {
    without_members(&root.join(PLACES), Room::here(root).places, Short::of(system::disk_kb(root), system::inodes(root))).refusal()
}

fn without_members(places: &Path, most: u64, short: Short) -> Short {
    let (mut of_the_person, mut short) = (0u64, short);
    for (_, dir, held) in all_places(places) {
        match owner_of(&dir) {
            Owner::Person => of_the_person = of_the_person.saturating_add(held.bytes),
            Owner::Member(_) => short = short.less(&held),
        }
    }
    short.over(of_the_person, most)
}

/// Removes places until all of them together are within `most` and the disk is `short` of nothing: in the order of [`turn_of`], of those with the same turn
/// the one used longest ago first, and one that cannot be counted before all. One that a job has stays. A place goes whole, because a job can leave its files
/// anywhere in it. Of `own`, which the caller holds, the build folders go and what the jobs of its member left; for a job of the person not because the disk is
/// short, it would write them again. What it did, for the log, and what is missing still.
fn make_room(places: &Path, own: &Path, most: u64, mut short: Short) -> (Vec<String>, Short) {
    let all = all_places(places);
    let mut sum = all.iter().fold(0u64, |sum, (_, _, held)| sum.saturating_add(held.bytes));
    let by_the_person = owner_of(own) == Owner::Person;
    let mut goes: Vec<_> = all.into_iter().filter_map(|(used, dir, held)| Some((turn_of(own, &dir)?, used, dir, held))).collect();
    goes.sort_by_key(|(turn, used, _, held)| (*turn, held.below != Below::Uncounted, *used));
    let mut said = Vec::new();
    for (turn, _, dir, held) in goes {
        let is_own = dir == own;
        // the job of a member leaves such a place of another member to the next job of the person
        let uncounted = held.below == Below::Uncounted && (by_the_person || turn != Turn::Last);
        if sum <= most && (short == Short::OF_NOTHING || (is_own && by_the_person)) && !uncounted {
            continue;
        }
        let done = if is_own {
            let folders = marked(&dir).into_iter().chain((!by_the_person).then(|| leftovers_of(&dir)));
            folders.map(|folder| remove_tree(&folder)).collect::<Result<(), String>>().map(|()| "what the jobs before built in ")
        } else {
            // the lock of a place that a job has stays with that job
            let Ok(Some(_held)) = crate::fsio::lock_file(&lock_file_of(&dir)) else { continue };
            // a box that outlived its azci still writes there
            if fs::symlink_metadata(box_file(&dir)).is_ok() && crate::fsio::read_text_capped(&box_file(&dir), 4096).map_or(Left::Programs, |name| own_box::gone_from(name.trim())) == Left::Programs {
                Err("the box of its last job does not end".to_string())
            } else {
                remove_tree(&dir).and_then(|()| remove_tree(&leftovers_of(&dir))).map(|()| "")
            }
        };
        match done {
            Ok(what) => {
                let why = if uncounted {
                    "a job left something in it that cannot be counted".to_string()
                } else if sum > most {
                    format!("all places together may have {}", crate::textfmt::size(most))
                } else if short.bytes > 0 {
                    "the disk is nearly full".to_string()
                } else {
                    "the disk has hardly room for more files".to_string()
                };
                // the files of a place that stays are in it still
                let stays = if is_own { held_by(&dir) } else { Held { bytes: 0, files: 0, below: Below::Open } };
                let freed = Held { bytes: held.bytes.saturating_sub(stays.bytes), files: held.files.saturating_sub(stays.files), below: Below::Open };
                (sum, short) = (sum.saturating_sub(freed.bytes), short.less(&freed));
                said.push(format!("{what}{} is removed ({}): {why}", dir.display(), crate::textfmt::size(freed.bytes)));
            }
            Err(why) => said.push(format!("{} stays: {why}", dir.display())),
        }
    }
    (said, short.over(sum, most))
}

/// The line for `azci check` on a machine where native jobs have run: what this lane may hold on the disk, and what it holds.
pub fn room_line(root: &Path) -> Option<String> {
    let there = all_places(&root.join(PLACES));
    if there.is_empty() {
        return None;
    }
    let (room, size) = (Room::here(root), crate::textfmt::size);
    let places = there.iter().fold(0u64, |sum, (_, _, held)| sum.saturating_add(held.bytes));
    let cache = bytes_of(&cache_folder(root));
    Some(format!("disk: native jobs may hold {} (AZCI_DISK_MAX_MB, or [disk] max_mb of ci.toml); now checkouts and build folders {} of {}, compile cache {} of {}, packages {} of {}", size(room.all), size(places), size(room.places), size(cache), size(room.cache), size(own_box::package_bytes(root)), size(room.layers)))
}

/// The folder of the compile cache of this lane. It is not the one of the person: jobs write there, and what they write goes into no program that
/// the person builds.
pub fn cache_folder(root: &Path) -> PathBuf {
    root.join("box/cache")
}

/// What the compile cache of a repository may hold in MB, as its jobs are told.
pub fn most_cache_mb(root: &Path) -> u64 {
    std::env::var("AZCI_CACHE_MAX_MB").ok().and_then(|text| text.trim().parse().ok()).unwrap_or_else(|| (Room::here(root).cache >> 20).max(1))
}

/// The bytes that a folder takes on the disk. A file with two names (cargo links its results) counts once, and a link is not followed.
pub fn bytes_of(folder: &Path) -> u64 {
    walked(folder).bytes
}

/// What a folder holds.
struct Held {
    bytes: u64,
    files: u64,
    below: Below,
}

/// What the look through a folder came to, the worst last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Below {
    Open,
    /// Something in it is a folder that nobody may write, or belongs to somebody else.
    Closed,
    /// Something in it could not be looked at: a path that is too long, a folder that nobody may read.
    Uncounted,
}

/// All that is in a folder. What goes while it is looked at is not in it.
fn walked(folder: &Path) -> Held {
    let (mut bytes, mut files, mut seen, mut todo) = (0u64, 0u64, std::collections::HashSet::new(), vec![folder.to_path_buf()]);
    let mut below = Below::Open;
    let unseen = |e: &std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Below::Open } else { Below::Uncounted };
    match fs::symlink_metadata(folder) {
        Ok(meta) if is_closed(&meta) => below = Below::Closed,
        Ok(_) => {}
        Err(e) => below = unseen(&e),
    }
    while let Some(at) = todo.pop() {
        let entries = match fs::read_dir(&at) {
            Ok(entries) => entries,
            Err(e) => {
                below = below.max(unseen(&e));
                continue;
            }
        };
        for entry in entries {
            match entry.and_then(|entry| entry.metadata().map(|meta| (entry, meta))) {
                Ok((entry, meta)) => {
                    if is_closed(&meta) {
                        below = below.max(Below::Closed);
                    }
                    if meta.is_dir() {
                        files += 1;
                        todo.push(entry.path());
                    } else if counts_once(&meta, &mut seen) {
                        files += 1;
                        bytes = bytes.saturating_add(own_limits::on_disk(&meta));
                    }
                }
                Err(e) => below = below.max(unseen(&e)),
            }
        }
    }
    Held { bytes, files, below }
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
    let list = in_place(dir, &["ls-files", "--others", "--directory", "-z"])?;
    list.split(|b| *b == 0).filter(|name| !name.is_empty()).map(|name| file_name(name.strip_suffix(b"/").unwrap_or(name))).collect()
}

/// Whether this is a `target` that cargo marked as its cache. A link to one is none, and a folder of another name that a job marked goes: the next
/// job would find it in its checkout (`.cargo`).
pub fn is_marked(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "target") && fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) && path.join(CACHE_MARK).is_file()
}

/// A build folder with something that the next job cannot write would be red in it.
fn is_marked_and_open(path: &Path) -> bool {
    is_marked(path) && walked(path).below == Below::Open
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
        if is_marked_and_open(&path) {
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
        let job = runner::prepare(store, &spec, crate::rights::Asked::Judged, |_| Ok(()))?;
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
        follow::note_step(&self.job, &StepLine::of(report, exit, None));
        crate::ci_log::line(&self.job, &report.line());
    }

    /// Says how the job ended. One that was cancelled stays cancelled.
    pub fn finish(&self, status: Status) {
        end(&self.job, status, None, None);
    }
}

/// Says at the start of a job when this machine gives it less than it asks for, and keeps that for its result.
pub(crate) fn note_size(job: &Job, size: Size) -> Result<(), String> {
    size.at_the_start().iter().for_each(|text| crate::ci_log::line(job, text));
    job.write_state(&State { size, ..job.state() }).map_err(|e| e.to_string())
}

fn end(job: &Job, status: Status, exit: Option<i32>, signal: Option<i32>) {
    let status = if job.cancel_requested() { Status::Cancelled } else { status };
    let mut state = State::new(status);
    (state.exit, state.signal) = (exit, signal);
    let before = job.state();
    state.size = before.size;
    state.started_ms = match before.started_ms {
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
    variables.push(("AZCI_CACHE_MAX_MB".to_string(), most_cache_mb(root).to_string()));
    variables
}

/// Runs a step of a job in its box and says how it ended. Its process group is noted while it runs, so that a cancelled run ends it. What ended it, when
/// that was not the step itself, stands in the log of the job. A step whose `leave` is gone is ended like one of a cancelled job.
pub fn run_noted(job: &Job, walls: &dyn Steps, step: own_box::Step, limit: Duration, leave: &Leave) -> BoxEnd {
    let end = leave.end(noted(job, |started| walls.run(step, limit, started, &|| job.cancel_requested() || leave.is_gone())));
    walls.take_told().iter().for_each(|line| crate::ci_log::line(job, line));
    if let Some(why) = end.stopped() {
        crate::ci_log::line(job, &why);
    }
    end
}

/// The number of the process group that `run` tells stands in the file [`GROUP_FILE`] of the job while it runs.
fn noted<T>(job: &Job, run: impl FnOnce(&mut dyn FnMut(u32)) -> T) -> T {
    let file = job.dir.join(GROUP_FILE);
    let done = run(&mut |group| {
        if let Err(why) = private::write(&file, group.to_string()) {
            crate::ci_log::line(job, &format!("{}: {why}: a cancel ends this step a little later", file.display()));
        }
    });
    // drop: a file that stays names a group that is gone, and whoever reads it looks at that first
    let _ = fs::remove_file(&file);
    done
}

// ---------------------------------------------------------------------------------------------------------------
// the variables of the steps

/// The settings of a machine for its native jobs. A service has none of the variables of the person who installs it: it keeps these.
static OF_THE_MACHINE: [&str; 12] = [
    "AZCI_NATIVE_NICE", "AZCI_NATIVE_LIMITS", "AZCI_NATIVE_MOST", crate::own_jail::Without::VARIABLE, "AZCI_DISK_MAX_MB", "AZCI_CACHE_MAX_MB", "AZCI_CACHE_REMOTE", "AZCI_RUSTC_CACHE", "AZCI_RUSTC_THROUGH", "AZCI_STEP_KEEP", "CARGO_HOME", "RUSTUP_HOME",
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

/// A pinned Node of azci, which is fetched once from nodejs.org and checked. The folder above its `bin`.
fn node(store: &Path, pin: &nodejs::Pin) -> Result<PathBuf, String> {
    let program = match nodejs::verified_program(store, pin) {
        Ok(program) => program,
        Err(_) => {
            // two jobs that start together fetch it once
            let folder = store.join(PLACES);
            private::make_folder(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            crate::fsio::locked(&folder.join(pin.name()), || {
                nodejs::verified_program(store, pin).or_else(|_| nodejs::install(store, pin, &nodejs::Host::here(), &nodejs::fetch_archive).and_then(|_| nodejs::verified_program(store, pin)))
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
    pub sealed: JobWalls,
    pub record: Record,
    pub place: Place,
    pub variables: Vec<(String, String)>,
    /// Folders in front of PATH: the programs that an action of the job asked for.
    pub programs: Vec<PathBuf>,
    /// Whether the job asks for programs of other processors by an emulator.
    pub emulation: processor::Emulation,
}

/// The emulation that a workflow job asks for: by an action of its steps, or in the azci.json of its files.
pub fn emulation_of(plan: &job_run::Plan, files: &Path) -> Result<processor::Emulation, String> {
    let actions = plan.steps.iter().filter_map(|step| match step.source.as_ref().map(|step| &step.what) {
        Some(workflow::What::Uses { action, .. }) => Some(action.as_str()),
        _ => None,
    });
    Ok(processor::Emulation::of(actions, &crate::azci_json::of(files)?.unwrap_or_default().emulate))
}

/// Says of a job that a step ran emulated: the list of the jobs shows it. `by`: the emulator or the processor.
pub fn note_emulated(job: &Job, by: &str) {
    if let Err(why) = private::write(&job.dir.join(EMULATED_FILE), by) {
        crate::ci_log::line(job, &format!("a step ran emulated ({by}), and the list of the jobs does not say so: {why}"));
    }
}

/// Whether a step of the job ran emulated, or its box had an emulator of the machine at hand.
pub fn is_emulated(job: &Job) -> bool {
    job.dir.join(EMULATED_FILE).is_file()
}

/// Notes a job whose box goes by the handlers of the machine, when it has one.
fn note_handlers(job: &Job, emulation: &processor::Emulation) {
    if emulation.box_is_closed() {
        return;
    }
    match processor::handlers(Path::new(processor::HANDLERS)).iter().find(|handler| handler.is_for_programs()) {
        Some(handler) => {
            crate::ci_log::line(job, "programs of other processors run emulated in this job");
            note_emulated(job, &handler.name);
        }
        None => crate::ci_log::line(job, "the job asks for emulation, and this machine has no emulator for programs of other processors"),
    }
}

/// What the steps of a job need of their box, as far as the file says it before they run.
fn needs(store: &Path, of: &workflow::Job, plan: &job_run::Plan, emulation: processor::Emulation) -> Result<own_box::Needs, String> {
    let scripts = plan.steps.iter().filter_map(|step| step.act.script()).map(|(script, _)| script);
    // a job that is started by itself was not looked at before
    let pin = node_of(plan)?;
    let of_rust = |step: &job_run::Planned| match &step.act {
        job_run::Act::Toolchain { .. } => true,
        act => act.script().is_some_and(|(script, _)| own_box::Rust::in_script(script) == own_box::Rust::Asked),
    };
    let rust = if plan.steps.iter().any(of_rust) { own_box::Rust::Asked } else { own_box::Rust::NotAsked };
    // the pinned Node is a program for Linux
    let node = pin.as_ref().filter(|_| this_system() == workflow::Os::Linux).map(|pin| node(store, pin)).transpose()?;
    Ok(own_box::Needs { label: of.runs_on.clone(), packages: own_box::packages_in(scripts), node, emulation, rust })
}

/// The compile cache lies in a folder that the box on Linux has too, and a job on a Mac sees no cache.
fn with_the_cache(variables: Vec<(String, String)>, root: &Path, walls: &JobWalls) -> Vec<(String, String)> {
    match walls {
        JobWalls::Linux(sealed) => variables.into_iter().chain(cache_variables(root, &sealed.seen().join(CACHE_LOG))).collect(),
        JobWalls::Mac(_) => variables,
    }
}

/// The size of the box, out of the rules of a run: the line `native` as far as it is approved, as the main branch still has it, and as the commit of the run
/// has it. Without one the lane is shut for this commit, whatever was approved before.
pub fn in_its_box(repo: &str, rules: &Rules) -> Result<own_limits::Limits, Refused> {
    rules.limits().ok_or_else(|| Refused::NotApproved { repo: repo.to_string(), why: NotNative::Gone })
}

/// The room on the disk that a line `native` names, when that is another than every job has.
pub fn disk_of(line: own_limits::Limits) -> Option<u64> {
    (line.disk != own_limits::Limits::small().disk).then_some(line.disk)
}

/// The branch that origin names as its own, else master or main, whichever is there.
fn default_branch(clone: &Path) -> String {
    let named = git::line_in(clone, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"]).ok().and_then(|full| full.strip_prefix("refs/remotes/origin/").map(str::to_string));
    named.unwrap_or_else(|| if git::out_in(clone, &["rev-parse", "-q", "--verify", "refs/remotes/origin/main"]).is_ok() { "main" } else { "master" }.to_string())
}

/// Whether the default branch has the commit. A tag, a branch of somebody else or a commit without a branch can be anything.
fn of_the_default(clone: &Path, sha: &str) -> bool {
    git::out_in(clone, &["merge-base", "--is-ancestor", sha, &format!("refs/remotes/origin/{}", default_branch(clone))]).is_ok()
}

/// What a job leaves for the next ones: one of the default branch all that it fetched and compiled.
fn leaves_of(is_default: bool) -> Leaves {
    if is_default { Leaves::ForTheNext } else { Leaves::Nothing }
}

impl Own {
    /// `branch`: the run is for this one. `kept_for`: only a commit of the main branch leaves something for the next jobs. `door`: the address of the door of the job, the only way out of its box. `rules`: those of the run.
    #[allow(clippy::too_many_arguments)]
    pub fn enter(store: &Store, checkout: &Path, sha: &str, branch: Option<&str>, of: &workflow::Job, plan: &job_run::Plan, door: Option<&str>, rules: &Rules, kept_for: &KeptFor) -> Result<Own, String> {
        let let_in = admitted(&store.root, checkout)?;
        let Admitted { repo, top: checkout, .. } = &let_in;
        let line = in_its_box(repo, rules)?;
        let leaves = leaves_of(kept_for.is_main());
        let name = place_in_run(&plan.job_env, leaves)?;
        let record = Record::start(store, &of.id, checkout)?;
        let job = record.job.clone();
        let entered = (|| -> Result<_, NotStarted> {
            let place = Place::take(&store.root, checkout, repo, sha, History::of(plan), &name, MOST_WAIT, &|| job.cancel_requested(), &mut |text| crate::ci_log::line(&job, text))?;
            let temporary = job.dir.join("tmp");
            private::make_folder(&temporary).map_err(|e| format!("{}: {e}", temporary.display()))?;
            if let Some(branch) = branch {
                place.on_branch(branch, sha)?;
            }
            let limits = own_limits::Limits::here(line)?;
            note_size(&job, line.beside(limits))?;
            let cache = cache_folder(&store.root).join(repo.replace('/', "--"));
            let by = own_box::By::Person { repository: place.repository()?, files: Whose::Azci, leaves, cache: &cache };
            let outside = own_box::Outside { by, store: &store.root, limits, stop: &|| job.cancel_requested(), job: &job.dir, files: &place.dir, below: Path::new(""), temporary: &temporary, repo };
            place.note_box(&own_box::name_of(&job.dir))?;
            let emulation = emulation_of(plan, &place.dir)?;
            note_handlers(&job, &emulation);
            let sealed = JobWalls::start(&outside, &needs(&store.root, of, plan, emulation.clone())?, &of.id, disk_of(line), door, &mut |text| crate::ci_log::line(&job, text))?;
            Ok((place, temporary, sealed, emulation))
        })();
        match entered {
            Ok((place, temporary, sealed, emulation)) => Ok(Own { emulation, variables: with_the_cache(job_variables(&place.dir, &temporary), &store.root, &sealed), programs: Vec::new(), sealed, record, place }),
            Err(why) => {
                let why = why.to_string();
                crate::ci_log::line(&job, &why);
                record.finish(Status::Failed);
                Err(why)
            }
        }
    }

    /// What of this machine does for an action that sets up `tools` in the version `asked`, or why nothing does. Nothing is installed but the
    /// pinned Node of azci.
    pub fn stand_in(&mut self, tools: &[&str], asked: &str) -> Result<String, String> {
        // Node was put into the box before it started
        for program in tools.iter().map(|tool| if *tool == "python" { "python3" } else { *tool }) {
            match self.sealed.has(program) {
                Has::Yes => {}
                Has::No => return Err(format!("the box of the job has no {program} {asked}, and the job asks for it")),
                Has::NotKnown(end) => return Err(format!("whether the box of the job has {program} is not known: {}", end.stopped().unwrap_or_else(|| "the look for it failed".to_string()))),
            }
        }
        Ok(tools.join(" and "))
    }

    /// Says how the job ended; `None` when it has no report.
    pub fn finish(&self, report: Option<&job_run::Report>) {
        let log = self.sealed.told(CACHE_LOG, MOST_CACHE_LOG_BYTES);
        if let Some(text) = crate::rustc_cache::said(&log) {
            crate::ci_log::line(&self.record.job, &text);
        }
        self.record.finish(report.map_or(Status::Failed, |report| job_run::note_end(&self.record.job, report)));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// one command in this lane: `azci run --native -- 'COMMAND'`

/// Makes the job a command of this lane that runs in `folder`. Only the command line of this machine calls it.
pub fn note_command(job: &Job, folder: &Path) -> Result<(), String> {
    crate::fsio::write_whole(&job.dir.join(FOLDER_FILE), folder.as_os_str().as_encoded_bytes())
}

/// Whether the job is a command of this lane, of this machine or of another one.
pub fn is_command(job: &Job) -> bool {
    job.dir.join(FOLDER_FILE).is_file() || crate::native_sent::is_one(job)
}

/// Whether programs of this machine run the job: a command or a workflow job of this lane.
pub fn is_native(job: &Job) -> bool {
    is_command(job) || job.dir.join(PLACE_FILE).is_file()
}

/// Runs the command of the job in its folder. How it ended: its status, exit code and signal.
pub fn supervise(store: &Store, job: &Job) -> native_linux::Done {
    if crate::native_sent::is_one(job) {
        return told(job, crate::native_sent::run(store, job, &crate::native_sent::ThisMachine { store }));
    }
    supervise_by(store, job, &recorded)
}

/// Runs the command of the job in a box of its own, and says in its log what the door closed and what the compile cache did.
pub fn in_a_box(store: &Store, job: &Job, outside: &own_box::Outside, keeper: &crate::door_guest::Keeper, boxes: &dyn own_box::Boxes) -> Result<(BoxEnd, Box<dyn own_box::Stands>), NotStarted> {
    let (command, machine) = (job.spec().command, processor::Machine::here());
    let emulation = match outside.by {
        By::Person { .. } => processor::Emulation::of(std::iter::empty(), &crate::azci_json::of(outside.files)?.unwrap_or_default().emulate),
        By::Member { emulate, .. } => processor::Emulation::of(std::iter::empty(), emulate),
    };
    match machine.check_script(&command, outside.files, outside.below, &emulation) {
        Ok(processor::Runs::Itself) => {}
        Ok(processor::Runs::Emulated(by)) => {
            crate::ci_log::line(job, &format!("emulated: {by}"));
            note_emulated(job, &by);
        }
        Err(foreign) => return Err(NotStarted::Processor { who: foreign.cpu.arch().map(|arch| processor::who_has(store, arch)).unwrap_or_default(), foreign }),
    }
    note_handlers(job, &emulation);
    keeper.notes.iter().for_each(|line| crate::ci_log::line(job, line));
    let packages = match outside.by {
        By::Person { .. } => own_box::packages_in(std::iter::once(command.as_str())),
        // a layer stays for days: the command of another member installs its packages into its box, and they go with it
        By::Member { .. } => Vec::new(),
    };
    let wanted = own_box::Needs { label: "ubuntu-24.04".to_string(), packages, node: None, emulation, rust: own_box::Rust::in_script(&command) };
    let sealed = boxes.start(outside, &wanted, keeper.address().as_deref(), &mut |text| crate::ci_log::line(job, text))?;
    let vars = crate::environment::variables();
    let kept = match outside.by {
        By::Person { .. } => {
            let (kept, left) = job_run::step_environment(vars, std::env::var(job_run::KEEP_VARIABLE).ok().as_deref(), std::env::current_exe().ok().as_deref());
            if !left.is_empty() {
                crate::ci_log::line(job, &job_run::left_out_text(&left));
            }
            kept
        }
        // the sender reads the log: it says nothing about the variables of this machine
        By::Member { .. } => job_run::member_environment(vars),
    };
    let log = sealed.seen().join(CACHE_LOG);
    let mut more = cache_variables(&store.root, &log);
    let pass = keeper.let_native_in(sealed.seen(), Path::new(own_box::SEEN), 1, "the command")?;
    more.extend(pass.iter().flat_map(|(variables, _)| variables.clone()));
    match outside.by {
        By::Person { .. } => {}
        By::Member { still, .. } => still()?,
    }
    let leave = match outside.by {
        By::Person { .. } => Leave::of_the_person(),
        By::Member { goes_on, .. } => Leave::of_a_member(goes_on),
    };
    let end = sealed.command(job, &command, &merged(kept, &more, &[]), COMMAND_LIMIT, &leave)?;
    if let (BoxEnd::Code(_), Some(foreign)) = (&end, machine.refused_in(&crate::stepwise::tail_of(&job.log_path()), outside.files, outside.below)) {
        crate::ci_log::line(job, &foreign.with_member(store));
    }
    if let Some((_, pass)) = &pass {
        keeper.end(pass).refused.iter().for_each(|line| crate::ci_log::line(job, &format!("closed: {line}")));
    }
    if let Some(text) = crate::rustc_cache::said(&sealed.told(CACHE_LOG, MOST_CACHE_LOG_BYTES)) {
        crate::ci_log::line(job, &text);
    }
    Ok((end, sealed))
}

fn supervise_by(store: &Store, job: &Job, find: Find) -> native_linux::Done {
    let ran = (|| -> Result<BoxEnd, NotStarted> {
        if this_system() == workflow::Os::Mac {
            return Err(NoBox::MacCommand.into());
        }
        let folder = PathBuf::from(crate::fsio::read_text_capped(&job.dir.join(FOLDER_FILE), MOST_CONTROL_BYTES)?);
        // asked again: a repository whose approval was taken back runs no command more
        let let_in = admitted_with(&store.root, &folder, "origin", &|repo| native_lane(repo, find))?;
        let Admitted { repo, top, below, common } = &let_in;
        let temporary = job.dir.join("tmp");
        private::make_folder(&temporary).map_err(|e| format!("{}: {e}", temporary.display()))?;
        let keeper = crate::door_guest::Keeper::for_a_command(store, &let_in, job, COMMAND_LIMIT.as_secs(), find)?;
        let line = in_its_box(repo, &crate::azci_approve::load_of(&store.root, top, common, None, find)?.rules)?;
        let limits = own_limits::Limits::here(line)?;
        note_size(job, line.beside(limits))?;
        let cache = cache_folder(&store.root).join(repo.replace('/', "--"));
        let by = own_box::By::Person { repository: common, files: Whose::Persons, leaves: leaves_of(head_of(top).is_ok_and(|head| of_the_default(common, &head))), cache: &cache };
        let outside = own_box::Outside { by, store: &store.root, limits, stop: &|| job.cancel_requested(), job: &job.dir, files: top, below, temporary: &temporary, repo };
        let (end, sealed) = in_a_box(store, job, &outside, &keeper, &own_box::OfThisMachine)?;
        // the next git of the person that looks into such a folder starts the programs that its settings name
        match strangers(top) {
            Ok(after) => {
                for (made, _) in after.into_iter().filter(|(made, settings)| sealed.repositories().get(made) != Some(settings)) {
                    crate::ci_log::line(job, &format!("the command made or changed the repository in {}: look at its settings before you use git there", made.display()));
                }
            }
            Err(why) => crate::ci_log::line(job, &format!("azci cannot say whether the command made a repository in this checkout: {why}")),
        }
        Ok(end)
    })();
    told(job, ran)
}

/// How a command ended, for the state of its job; one that did not start says why in its log.
fn told(job: &Job, ran: Result<BoxEnd, NotStarted>) -> native_linux::Done {
    let end = ran.unwrap_or_else(|why| {
        crate::ci_log::line(job, &why.to_string());
        why.into()
    });
    let printed = match &end {
        BoxEnd::NotStarted(why) => Printed::NotStarted(why.to_string()),
        BoxEnd::Passed | BoxEnd::Limit(_) | BoxEnd::Code(_) | BoxEnd::NoAnswer(_) | BoxEnd::Signal(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) => Printed::NotKnown,
    };
    let done = |status, exit, signal, full| native_linux::Done { status, exit, signal, full, why: end.stopped().unwrap_or_default(), printed: printed.clone() };
    match &end {
        BoxEnd::Passed => done(Status::Passed, end.exit(), None, None),
        BoxEnd::Limit(Limit::Memory { megabytes }) => done(Status::Failed, None, None, Some(Full::Memory(*megabytes))),
        BoxEnd::Limit(Limit::MachineFull { .. }) => done(Status::Failed, None, None, Some(Full::Disk)),
        BoxEnd::Limit(Limit::StepTime { .. } | Limit::JobTime { .. } | Limit::Log { .. } | Limit::Disk { .. } | Limit::Files { .. } | Limit::SharedObjects { .. } | Limit::NotCounted(_)) | BoxEnd::Code(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_) => {
            done(Status::Failed, end.exit(), None, None)
        }
        BoxEnd::Signal(signal) => done(Status::Failed, None, Some(*signal), None),
        BoxEnd::Cancelled | BoxEnd::TakenBack(_) => done(Status::Cancelled, None, None, None),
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
