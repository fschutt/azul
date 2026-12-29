//! What `actions/checkout` gives a job besides the files: a git repository of the commit, for the steps that ask git, and the files of
//! another repository.
//!
//! The files of a job are the ones that git tracks in the checkout, copied without `.git`. A step that runs git gets a repository made for
//! the job: the commit of the checkout with its files (`fetch-depth: 0`: with its history), the branch and the address of its origin, and
//! nothing of the settings, the hooks and the logins of the checkout. Another repository is fetched from GitHub over https without a login, so a
//! private one is refused by GitHub and the step says so. azci does this itself, on this machine and not in the guest, which has no network: no git program
//! is needed.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use gix::worktree::stack::state::attributes::Source;

use crate::{
    git::{Format, Repository},
    git_checkout::Lines,
    git_config::Settings,
    git_files,
    git_made::{self, Made, New},
    git_read::{Head, Reader},
    git_tree::{self, Tree},
    git_wire::{self, Address, Ask, Depth, Door, Files, Id, Login, NoId, Server},
    job_run,
};

/// The most time for one repository to come, and for its files to be written.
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
    let here = crate::github::Checkout::of(root);
    let origin = here.origin.as_deref().and_then(crate::github::repository);
    let own = repository.is_empty() || expression(repository) == Some("github.repository") || origin.as_ref().is_some_and(|name| name.eq_ignore_ascii_case(repository));
    // the commit that the run is about is the one of this checkout
    let current = reference.is_empty()
        || expression(reference).is_some_and(|text| ["github.sha", "github.ref", "github.ref_name", "github.head_ref"].contains(&text))
        || here.commit.is_some_and(|commit| commit == reference)
        || here.branch.is_some_and(|branch| branch == reference || branch.strip_prefix("refs/heads/") == Some(reference));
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

/// The settings of the repository of a job, beside those that each new one has.
fn settings_of_a_job() -> Settings {
    let mut settings = Settings::default();
    // the guest shows one mode for every file, and the times of a file are not the ones of the checkout
    // the threads with which git looks at the files of a large repository end in the guest with a trap
    for (section, name, value) in [("core", "preloadindex", "false"), ("core", "filemode", "false"), ("core", "checkstat", "minimal"), ("core", "trustctime", "false"), ("gc", "auto", "0")] {
        settings.put(section, None, name, value);
    }
    settings
}

/// Puts the commit into the new repository: alone, or with its history and all tags.
fn taken(new: &New, from: &Reader, commit: Id, whole: bool) -> Result<(), String> {
    let tags = if whole { from.refs("refs/tags/")? } else { Vec::new() };
    let wants: Vec<Id> = std::iter::once(commit).chain(tags.iter().map(|(_, id)| *id)).collect();
    new.take(from, &wants, if whole { Depth::Whole } else { Depth::One })?;
    tags.iter().try_for_each(|(name, id)| new.point(name, *id)).map_err(String::from)
}

/// Fetches a repository of GitHub into the new one, without a login, and says which commit the reference is.
fn brought(new: &New, repository: &str, reference: &str, whole: bool) -> Result<Id, String> {
    let said = |why: git_wire::Fault| why.to_string();
    let address = Address::read(&format!("https://github.com/{repository}")).map_err(said)?;
    let (web, limits) = (crate::door_out::Web::new(&[])?, git_wire::Limits { time: LIMIT, ..Default::default() });
    let hosts = |host: &str| if host == "github.com" { Door::Open } else { Door::Closed };
    let server = Server::meet(&web, &address, &Login::Nobody, &hosts, &limits).map_err(said)?;
    let commit = match Id::read(reference) {
        Ok(id) => id,
        Err(NoId::Sha256) => return Err(NoId::Sha256.to_string()),
        Err(NoId::Other(_)) => {
            let found = server.find(reference).map_err(said)?.ok_or_else(|| format!("it has no branch and no tag {reference}"))?;
            found.commit.unwrap_or(found.id)
        }
    };
    let tags = if whole { server.names(&["refs/tags/"]).map_err(said)? } else { Vec::new() };
    let mut wants: Vec<Id> = std::iter::once(commit).chain(tags.iter().map(|tag| tag.id)).collect();
    wants.sort();
    wants.dedup();
    let ask = Ask { wants, haves: Vec::new(), shallow: Vec::new(), depth: if whole { Depth::Whole } else { Depth::One }, files: Files::All };
    server.fetch(&ask, new.folder()).map_err(said)?;
    for tag in tags {
        new.point(&tag.name, tag.id)?;
    }
    Ok(commit)
}

/// Takes away what lies in the folder of a checkout, as `actions/checkout` does before it writes another repository there. What azci itself needs in the
/// folder of a job stays.
fn emptied(folder: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
    for entry in std::fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        if name != ".azci-job" && !name.to_string_lossy().starts_with(".azci-github-") {
            crate::own_lane::remove_tree(&entry.path())?;
        }
    }
    Ok(())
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
    let repository = Repository::at(root)?;
    let reader = repository.reader()?;
    let head = reader.head()?;
    let commit = reader.head_commit()?;
    without_repository(work)?;
    let new = git_made::init(work, Made::ForFiles, Format::Sha1)?;
    taken(&new, reader, commit, whole)?;
    let mut settings = settings_of_a_job();
    if let Some(name) = repository.address("origin").ok().and_then(|url| crate::github::repository(&url)) {
        // the address without a login that may stand in it
        settings.put("remote", Some("origin"), "url", &format!("https://github.com/{name}"));
        settings.put("remote", Some("origin"), "fetch", "+refs/heads/*:refs/remotes/origin/*");
        // a plain `git push` goes to the branch of the run
        if let Head::Branch { name, .. } = &head {
            if let Some(branch) = name.strip_prefix("refs/heads/") {
                settings.put("branch", Some(branch), "remote", "origin");
                settings.put("branch", Some(branch), "merge", name);
            }
        }
    }
    new.set(&settings)?;
    new.leave_out(OWN_FILES)?;
    new.stand_as(&head)?;
    // the index has the files of the commit; a change of the checkout that is not committed shows as one. A submodule that is not fetched is an empty folder on
    // GitHub too
    Ok(new.list(work, commit, git_made::Files::AreUnknown)?)
}

/// Fetches another checkout into its folder below `work`, and says which commit it is.
pub fn fetch(other: &Other, work: &Path) -> Result<String, String> {
    let named = |why: String| format!("the checkout of {} is not possible: {why}", other.repository);
    if let Some(link) = job_run::link_on_the_way(work, &other.path) {
        return Err(named(format!("{} is a link", link.display())));
    }
    let folder = work.join(&other.path);
    std::fs::create_dir_all(&folder).map_err(|e| named(e.to_string()))?;
    let files = || -> Result<String, String> {
        without_repository(&folder)?;
        emptied(&folder)?;
        let new = git_made::init(&folder, Made::ForFiles, Format::Sha1)?;
        new.set(&settings_of_a_job())?;
        let commit = match &other.local {
            Some(root) => {
                let repository = Repository::at(root)?;
                let commit = repository.commit(&other.reference)?;
                taken(&new, repository.reader()?, commit, other.whole)?;
                commit
            }
            None => brought(&new, &other.repository, &other.reference, other.whole)?,
        };
        let reader = new.reader(Some(&folder))?;
        let tree = Tree::of(&reader.objects, commit, &git_tree::Limits::default()).map_err(|why| why.to_string())?;
        let mut lines = Lines::of(&reader, commit, Source::IdMapping)?;
        git_files::write_into(&reader.objects, &tree, &folder, LIMIT, git_files::Folders::AreNew, &mut |path, content| lines.on_disk(path, content)).map_err(|why| why.to_string())?;
        new.on_commit(commit)?;
        new.list(&folder, commit, git_made::Files::AreOfTheCommit)?;
        Ok(commit.to_string())
    };
    files().map_err(|why| {
        let _ = without_repository(&folder);
        named(why)
    })
}

#[cfg(test)]
#[path = "repo_steps_test.rs"]
mod tests;
