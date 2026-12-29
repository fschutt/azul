//! The commit of a native job, copied out of the clone of the person.
//!
//! A clone holds more than the commit of a job: a branch that was never published, a file that was taken out again before a push, the branches of other
//! people. A job can read every object that lies in its box. So it gets a repository with its commit and nothing else, as `actions/checkout` gives it on
//! GitHub, and with `fetch-depth: 0` the commits before it too. Example: the clone has the branches `main` and `offer-to-acme`, and the job tests `main`.
//! No file of the other branch is in its box, whatever name it asks git for.
//!
//! The copy is a bare repository below `commits` in the folder of azci. All jobs of one commit read the same one, and in their boxes nobody can write it.
//! It is made once: a commit with 37,000 files of 120 MB together takes some seconds.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use crate::{
    fsio::{self, io_error},
    git,
    job_run::{Act, Plan},
    own_lane::remove_tree,
    private, repo_steps, textfmt,
};

/// The folder of the copies, in the folder of the store.
pub const COMMITS: &str = "commits";
/// The most copies that stay for later jobs. One that a job reads stays in any case.
const MOST_COPIES: usize = 8;
/// How long a job waits while another one makes a copy.
const MOST_WAIT: Duration = Duration::from_secs(1800);
/// The end of the name of the file whose lock says that a job reads the copy.
const USED: &str = ".used";
/// The end of the name of a copy that is not whole yet.
const HALF: &str = ".half";

/// How much of the history a job gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    /// Its commit alone.
    OneCommit,
    /// Its commit and all commits before it.
    Whole,
}

impl History {
    /// What the checkout steps of a job ask for: `fetch-depth: 0` is the whole history.
    pub fn of(plan: &Plan) -> History {
        if plan.steps.iter().any(|step| matches!(step.act, Act::Checkout { whole: true, .. })) { History::Whole } else { History::OneCommit }
    }
}

/// The copy of one commit. It stays as long as this value is there.
#[derive(Debug)]
pub struct Copied {
    folder: PathBuf,
    _used: fs::File,
}

impl Copied {
    /// The copy of `sha` out of the clone `from`, which is one of `repo`. It is made when there is none.
    pub fn of(root: &Path, repo: &str, from: &git::Source, sha: &str, history: History, say: &mut dyn FnMut(&str)) -> Result<Copied, String> {
        let all = root.join(COMMITS);
        private::make_folder(&all).map_err(|e| io_error(&all, &e))?;
        // git in the box finds the objects by this path, so it is the one without links
        let all = fs::canonicalize(&all).map_err(|e| io_error(&all, &e))?;
        let end = match history {
            History::OneCommit => "",
            History::Whole => "-history",
        };
        let name = format!("{}--{sha}{end}", repo.replace('/', "--"));
        // one job at a time makes a copy or takes old ones away
        let _turn = fsio::lock_file_for(&all.join("turn.lock"), MOST_WAIT)?.ok_or_else(|| format!("another job copies a commit for more than {} s", MOST_WAIT.as_secs()))?;
        let file = all.join(format!("{name}{USED}"));
        let used = private::options_for_lock(&file).map_err(|e| io_error(&file, &e))?;
        used.lock_shared().map_err(|e| io_error(&file, &e))?;
        // drop: the time says which copies go first, and with an old one this copy goes a little earlier
        let _ = used.set_modified(SystemTime::now());
        let folder = all.join(&name);
        if !folder.is_dir() {
            let began = Instant::now();
            let half = all.join(format!("{name}{HALF}"));
            remove_tree(&half)?;
            private::make_folder(&half).map_err(|e| io_error(&half, &e))?;
            git::init(&half, git::Made::Bare, git::Format::of(sha))?;
            let mut fetch = git::own_from(&half, None, from);
            fetch.args(git::FETCH).arg("--no-tags").arg(match history {
                History::OneCommit => "--depth=1",
                // a clone whose own history is cut gives what it has
                History::Whole => "--update-shallow",
            });
            repo_steps::run(fetch.args(["--", &from.address(), sha])).map_err(|why| format!("the commit {sha} is not copied out of the clone: {why}"))?;
            fs::rename(&half, &folder).map_err(|e| io_error(&folder, &e))?;
            let what = match history {
                History::OneCommit => "",
                History::Whole => " with all commits before it",
            };
            say(&format!("the commit {}{what} is copied out of the clone in {} s", textfmt::id8(sha), began.elapsed().as_secs()));
        }
        tidy(&all, &name);
        Ok(Copied { folder, _used: used })
    }

    /// The repository. Azci has made it and no job writes there.
    pub fn repository(&self) -> &Path {
        &self.folder
    }
}

/// Takes away the copies that were used longest ago, and what is left of one that was not finished. The caller has the turn.
fn tidy(all: &Path, own: &str) {
    let mut others: Vec<(SystemTime, String)> = Vec::new();
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if name.ends_with(HALF) {
            // drop: what stays goes with a later job, and the copy with this name removes it first
            let _ = remove_tree(&entry.path());
        } else if let Some(copy) = name.strip_suffix(USED).filter(|copy| *copy != own) {
            others.push((entry.metadata().and_then(|meta| meta.modified()).unwrap_or(SystemTime::UNIX_EPOCH), copy.to_string()));
        }
    }
    others.sort();
    for (_, copy) in others.iter().take(others.len().saturating_sub(MOST_COPIES - 1)) {
        let file = all.join(format!("{copy}{USED}"));
        // a job reads it: a later one takes it away
        let Ok(Some(_free)) = fsio::lock_file(&file) else { continue };
        if remove_tree(&all.join(copy)).is_ok() {
            // drop: the file is empty, and a later job removes it
            let _ = fs::remove_file(&file);
        }
    }
}

#[cfg(test)]
#[path = "own_commit_test.rs"]
mod tests;
