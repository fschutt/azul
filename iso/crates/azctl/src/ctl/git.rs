//! Every git operation of azctl, in one place. A repository's own work runs in-process (gix): a
//! new repository, a commit of its files, the time each file last changed, the remotes it names.
//! The secrets store (ctl/secrets.rs) and the local environment's throwaway store use these, and
//! need no git program for them.
//!
//! What a repository exchanges with its remote (clone, pull, push) and the release work in a
//! checkout of the source ([`run`]) start the git program, found by ctl/tools.rs and named when it
//! is missing: gix 0.89 cannot push, and its fetch would bring reqwest 0.13 into the tree and still
//! start `ssh` for an SSH remote. A store without a remote never needs the program.
//!
//! A commit records the work tree as it is, the way `git add -A` and `git commit` would for the
//! files the caller keeps (its `keep`) and for every file the last commit holds: a changed one
//! with its new contents, a missing one as deleted. Anything else beside them (a `.DS_Store`, an
//! editor's backup) stays out of the history. The index is written to match each commit, so the
//! git program, when it pulls or pushes, finds a clean work tree.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gix::objs::tree::EntryKind;
use gix::ObjectId;

use super::tools::{self, Program};

/// The store's commits are azctl's, whatever git identity the computer has (or none).
const NAME: &str = "azctl";
const EMAIL: &str = "azctl@localhost";

/// How long a git program may take (a clone of the secrets store, a pull, a push): it is ended
/// after this, never waited for until a hung connection gives up by itself (REVIEW28 X-AR4-18).
/// Git is quiet by design (`-q`), so it is not held to a silence.
const LIMITS: tools::Limits = tools::Limits::overall(std::time::Duration::from_secs(10 * 60));

/// The git program with `args`, in `dir` (none: where azctl runs), for `purpose` ("send the
/// secrets store to its remote"); its stdout. A run without a terminal (the GUI's) never waits
/// for a password prompt: git fails at once and says why.
///
/// # Errors
/// git not installed (`not_configured`, naming it and the purpose), or its own failure with its
/// stderr.
pub fn run(dir: Option<&Path>, args: &[&str], purpose: &str) -> anyhow::Result<String> {
    let mut c = tools::command(Program::Git, purpose)?;
    c.args(args);
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    if !crate::ctx::terminal() {
        c.env("GIT_TERMINAL_PROMPT", "0");
    }
    // git ends a transfer that crawls by itself too, after a minute below 1 kB/s
    c.env("GIT_HTTP_LOW_SPEED_LIMIT", "1000")
        .env("GIT_HTTP_LOW_SPEED_TIME", "60");
    let o = tools::run(&mut c, Program::Git, purpose, LIMITS)?.finished(
        Program::Git,
        &args.join(" "),
        LIMITS,
    )?;
    if !o.status.success() {
        return Err(tools::failure(Program::Git, &args.join(" "), &o));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Copies the repository at `remote` (any address git takes, or a path) into `dir`.
pub fn clone(remote: &str, dir: &Path) -> anyhow::Result<()> {
    let target = dir.to_string_lossy().into_owned();
    run(
        None,
        &["clone", "-q", remote, &target],
        &format!("copy the repository {remote}"),
    )
    .map(|_| ())
}

/// Brings the repository at `dir` up to date with its remote, only when that needs no merge.
pub fn pull(dir: &Path) -> anyhow::Result<()> {
    run(
        Some(dir),
        &["pull", "-q", "--ff-only"],
        "bring the repository up to date with its remote",
    )
    .map(|_| ())
}

/// Sends the commits of the repository at `dir` to its remote.
pub fn push(dir: &Path) -> anyhow::Result<()> {
    run(
        Some(dir),
        &["push", "-q"],
        "send the repository's commits to its remote",
    )
    .map(|_| ())
}

/// The repository whose work tree is `dir`.
fn open(dir: &Path) -> anyhow::Result<gix::Repository> {
    gix::open(dir).map_err(|e| {
        anyhow::anyhow!(
            "{} is not a git repository azctl can use: {e}",
            dir.display()
        )
    })
}

/// Makes `dir` a git repository with a work tree; one that is already there stays as it is.
pub fn init(dir: &Path) -> anyhow::Result<()> {
    if super::look::present(&dir.join(".git"))? {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    gix::init(dir).map_err(|e| anyhow::anyhow!("a git repository in {}: {e}", dir.display()))?;
    Ok(())
}

/// Whether the repository at `dir` names a remote.
pub fn has_remote(dir: &Path) -> anyhow::Result<bool> {
    Ok(!open(dir)?.remote_names().is_empty())
}

/// The fetch URL of the remote `name` of the repository at `dir` or above it, as its
/// configuration writes it; none when it has no such remote. It may carry a password: show it to
/// nobody.
pub fn remote_url(dir: &Path, name: &str) -> anyhow::Result<Option<String>> {
    let repo = gix::discover(dir)
        .map_err(|e| anyhow::anyhow!("no git repository at or above {}: {e}", dir.display()))?;
    let Some(remote) = repo.try_find_remote(name) else {
        return Ok(None);
    };
    let remote =
        remote.map_err(|e| anyhow::anyhow!("the remote {name} of {}: {e}", dir.display()))?;
    Ok(remote
        .url(gix::remote::Direction::Fetch)
        .map(|u| u.to_bstring().to_string()))
}

/// The files (not the folders) of the tree `tree`: `/`-separated path -> object.
pub(crate) fn files_of(
    repo: &gix::Repository,
    tree: ObjectId,
) -> anyhow::Result<BTreeMap<String, ObjectId>> {
    let tree = repo.find_tree(tree)?;
    Ok(tree
        .traverse()
        .breadthfirst
        .files()?
        .into_iter()
        .filter(|e| !e.mode.is_tree())
        .map(|e| (e.filepath.to_string(), e.oid))
        .collect())
}

/// A file of the work tree as a commit records it.
struct Snapshot {
    /// Its path in the repository, `/`-separated.
    path: String,
    kind: EntryKind,
    /// Its contents (a link: its target).
    data: Vec<u8>,
}

/// Whether a file's mode lets anyone run it (git records that bit, and only that one).
#[cfg(unix)]
fn executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_meta: &std::fs::Metadata) -> bool {
    false
}

/// The files under `root` a commit records: those `tracked` by the last commit and those `keep`
/// picks, skipping the repository's own `.git`. A name that is not UTF-8 is never one of them.
fn snapshot(
    root: &Path,
    tracked: &BTreeSet<String>,
    keep: &dyn Fn(&str) -> bool,
) -> anyhow::Result<Vec<Snapshot>> {
    let mut out = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(rel) = folders.pop() {
        for entry in std::fs::read_dir(root.join(&rel))? {
            let entry = entry?;
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            let rel_path = rel.join(name);
            let path = if rel.as_os_str().is_empty() {
                name.to_string()
            } else {
                format!("{}/{name}", to_slashes(&rel))
            };
            let ty = entry.file_type()?;
            if ty.is_dir() {
                if !(rel.as_os_str().is_empty() && name == ".git") {
                    folders.push(rel_path);
                }
                continue;
            }
            if !(tracked.contains(&path) || keep(&path)) {
                continue;
            }
            if ty.is_symlink() {
                let target = std::fs::read_link(root.join(&rel_path))?;
                out.push(Snapshot {
                    path,
                    kind: EntryKind::Link,
                    data: link_text(&target).into_bytes(),
                });
            } else if ty.is_file() {
                // opened without following a link: the file is the one that was looked at, or none
                let mut file = azinit::util::safe_fs::open_beneath(root, &rel_path)?;
                let kind = if executable(&file.metadata()?) {
                    EntryKind::BlobExecutable
                } else {
                    EntryKind::Blob
                };
                let mut data = Vec::new();
                file.read_to_end(&mut data)?;
                out.push(Snapshot { path, kind, data });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// `rel` with `/` between its parts, as git writes paths on every system.
pub fn to_slashes(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The target of a link as git keeps it: the text of the link, with `/` between its parts on
/// Windows too. (`to_slashes` makes `//tmp/a` of `/tmp/a`, another target than git's own commit has.)
fn link_text(target: &Path) -> String {
    let text = target.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

/// Commits the work tree of the repository at `dir` as it is now (see the module's text), with
/// `message`; true when it made a commit, false when nothing changed since the last one.
pub fn commit(dir: &Path, message: &str, keep: &dyn Fn(&str) -> bool) -> anyhow::Result<bool> {
    commit_at(dir, message, keep, gix::date::Time::now_utc())
}

/// [`commit`] made at `time`.
pub(crate) fn commit_at(
    dir: &Path,
    message: &str,
    keep: &dyn Fn(&str) -> bool,
    time: gix::date::Time,
) -> anyhow::Result<bool> {
    let repo = open(dir)?;
    let root = repo
        .workdir()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{} is a bare repository: the secrets store keeps its files in a work tree",
                dir.display()
            )
        })?
        .to_path_buf();
    let parent = repo.head()?.try_into_peeled_id()?.map(|id| id.detach());
    let tracked: BTreeSet<String> = match parent {
        Some(id) => files_of(&repo, repo.find_commit(id)?.tree_id()?.detach())?
            .into_keys()
            .collect(),
        None => BTreeSet::new(),
    };
    let mut editor = repo.edit_tree(ObjectId::empty_tree(repo.object_hash()))?;
    for file in snapshot(&root, &tracked, keep)? {
        let blob = repo.write_blob(&file.data)?.detach();
        editor.upsert(file.path.as_str(), file.kind, blob)?;
    }
    let tree = editor.write()?.detach();
    if tree == repo.head_tree_id_or_empty()?.detach() {
        return Ok(false);
    }
    let who = gix::actor::Signature {
        name: NAME.into(),
        email: EMAIL.into(),
        time,
    };
    let mut time_buf = gix::date::parse::TimeBuf::default();
    let who = who.to_ref(&mut time_buf);
    repo.commit_as(who, who, "HEAD", message, tree, parent)?;
    let mut index = repo.index_from_tree(&tree)?;
    // the second default: the index gets the rights that every new file of this user gets
    index.write(gix::index::write::Options::default(), Default::default())?;
    Ok(true)
}

/// When each of `files` (`/`-separated, relative to the work tree) last changed: the commit time
/// of the newest commit that changed it, as `git log -1 --format=%ct -- <file>` says. A file no
/// commit holds has none; so has every file of a repository without a commit.
pub fn last_changes(dir: &Path, files: &[String]) -> anyhow::Result<BTreeMap<String, i64>> {
    use gix::revision::walk::Sorting;
    use gix::traverse::commit::simple::CommitTimeOrder;

    let repo = open(dir)?;
    let mut found = BTreeMap::new();
    let Some(head) = repo.head()?.try_into_peeled_id()?.map(|id| id.detach()) else {
        return Ok(found);
    };
    let mut open_files: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    // each commit's files, once: a commit is read as itself and as its children's parent
    let mut trees: HashMap<ObjectId, Rc<BTreeMap<String, ObjectId>>> = HashMap::new();
    let mut files_at = |id: ObjectId| -> anyhow::Result<Rc<BTreeMap<String, ObjectId>>> {
        if let Some(t) = trees.get(&id) {
            return Ok(t.clone());
        }
        let t = Rc::new(files_of(&repo, repo.find_commit(id)?.tree_id()?.detach())?);
        trees.insert(id, t.clone());
        Ok(t)
    };
    let walk = repo
        .rev_walk([head])
        .sorting(Sorting::ByCommitTime(CommitTimeOrder::NewestFirst))
        .all()?;
    for info in walk {
        if open_files.is_empty() {
            break;
        }
        let info = info?;
        let mine = files_at(info.id)?;
        let parents = info
            .parent_ids
            .iter()
            .map(|p| files_at(*p))
            .collect::<anyhow::Result<Vec<_>>>()?;
        // a commit changed a file when it differs from every parent (a merge that took one
        // side's version did not change it), or, without a parent, when it holds it
        let changed: Vec<&str> = open_files
            .iter()
            .copied()
            .filter(|f| {
                let now = mine.get(*f);
                if parents.is_empty() {
                    now.is_some()
                } else {
                    parents.iter().all(|p| p.get(*f) != now)
                }
            })
            .collect();
        if changed.is_empty() {
            continue;
        }
        let when = match info.commit_time {
            Some(t) => t,
            None => repo.find_commit(info.id)?.time()?.seconds,
        };
        for f in changed {
            open_files.remove(f);
            found.insert(f.to_string(), when);
        }
    }
    Ok(found)
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
