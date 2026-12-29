//! Actions on the local clone that belong to a forge's page: check out a pull request or a merge
//! request. Through the `git` program (so the user's own credential helper and config apply),
//! never through a shell: every argument is its own list entry and every name that comes from the
//! page is checked first.
//!
//! The rules:
//!
//! - The work tree is never touched while it has changes: a dirty tree is refused with a sentence.
//! - Nothing is forced and nothing is discarded. The fetched head goes to its own ref
//!   (`refs/forge/changes/<n>`), which only this function writes. A local branch that already has
//!   commits the change does not have is left alone and the person is told.
//! - Git never waits for a prompt (`GIT_TERMINAL_PROMPT=0`).
//! - The folder can come from somebody else, and its git settings can name programs. Git does not
//!   start in such a folder ([`Before`]), and it starts no hook of the folder.

use std::path::Path;
use std::time::Duration;

use azlin_foreign_folder::start::Before;

use crate::cli::{CliJob, CliOutput, End, SpawnError, Spawner, GIT_OURS};
use crate::error::ForgeError;
use crate::limits::{MAX_CLI_STDERR, MAX_MESSAGE_LEN};
use crate::model::ForgeKind;

/// The most git may print on stdout for one of these calls.
const MAX_GIT_STDOUT: usize = 1024 * 1024;
/// A fetch of a big repository takes its time.
const FETCH_TIMEOUT: Duration = Duration::from_secs(300);
pub(crate) const QUICK_TIMEOUT: Duration = Duration::from_secs(30);

/// A clone and the way to run git in it.
pub struct Local<'a> {
    pub spawner: &'a dyn Spawner,
    /// The work tree.
    pub dir: &'a Path,
    /// The program to run (`git`, or the full path the settings name).
    pub program: &'a str,
    /// What git gets before each command. It comes from a look at the settings of the folder.
    pub before: &'a Before,
}

/// Looks at the settings of the repository around `dir`, and says what git is told there.
///
/// # Errors
///
/// [`ForgeError::Limit`] when `dir` is in no repository, or when the settings of the repository can start a program.
pub fn before_git(dir: &Path) -> Result<Before, ForgeError> {
    Before::around(dir).map_err(|why| ForgeError::Limit(why.to_string()))
}

/// What a check-out did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The local branch now checked out.
    pub branch: String,
    /// The branch was made by this call.
    pub created: bool,
    /// The commit the change's head is at.
    pub commit: String,
    /// The ref the head was fetched to.
    pub fetched_ref: String,
}

/// Where a host keeps the head of a change, and the name of the local branch that follows it.
/// `None` for a host with no such ref.
#[must_use]
pub fn change_refs(forge: ForgeKind, number: u64) -> Option<(String, String)> {
    match forge {
        ForgeKind::Github | ForgeKind::Forgejo => Some((format!("refs/pull/{number}/head"), format!("pr-{number}"))),
        ForgeKind::Gitlab => Some((format!("refs/merge-requests/{number}/head"), format!("mr-{number}"))),
        ForgeKind::Bitbucket => None,
    }
}

/// A remote name as git allows it in practice: no leading `-`, no space, no control character.
fn valid_remote(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('-')
        && !name.contains("..")
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

impl Local<'_> {
    fn job(&self, args: &[&str], timeout: Duration) -> CliJob {
        let mut all = vec![String::from("-C"), self.dir.to_string_lossy().into_owned()];
        all.extend(self.before.words.iter().map(|word| word.to_string_lossy().into_owned()));
        all.extend(args.iter().map(|a| (*a).to_string()));
        let mut env = vec![
            (String::from("GIT_TERMINAL_PROMPT"), String::from("0")),
            (String::from("GCM_INTERACTIVE"), String::from("never")),
            (String::from("LC_ALL"), String::from("C")),
        ];
        env.extend(self.before.variables.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())));
        CliJob {
            program: self.program.to_string(),
            args: all,
            ours: GIT_OURS,
            env,
            stdin: Vec::new(),
            timeout,
            max_stdout: MAX_GIT_STDOUT,
            max_stderr: MAX_CLI_STDERR,
        }
    }

    /// Runs git and returns what it did, whatever its exit code was. One that was stopped before it could answer is an error: a branch that git had no
    /// time to look up is not a missing branch.
    pub(crate) fn raw(&self, args: &[&str], timeout: Duration) -> Result<CliOutput, ForgeError> {
        let out = self.spawner.run(&self.job(args, timeout)).map_err(|e| match e {
            SpawnError::NotFound => ForgeError::Transport(String::from("git is not installed or not on the path")),
            SpawnError::Cancelled => ForgeError::Transport(String::from("cancelled")),
            SpawnError::Failed(why) => ForgeError::Transport(why.chars().take(MAX_MESSAGE_LEN).collect()),
        })?;
        match out.end {
            End::Code(_) | End::TooMuch => Ok(out),
            End::OverTime(_) => Err(ForgeError::Transport(String::from("git took too long"))),
            End::Signal(_) | End::Quiet(_) | End::Stopped | End::NotKnown(_) => Err(ForgeError::Transport(format!("git {}", out.end))),
        }
    }

    /// Runs git; a non-zero exit is an error carrying git's first line.
    pub(crate) fn run(&self, args: &[&str], timeout: Duration) -> Result<String, ForgeError> {
        let out = self.raw(args, timeout)?;
        if out.end != End::Code(0) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let line = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("git failed");
            return Err(ForgeError::Transport(line.chars().take(MAX_MESSAGE_LEN).collect()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
}

/// Fetches the head of change `number` of `remote` and checks it out as `pr-<n>` / `mr-<n>`.
///
/// # Errors
///
/// [`ForgeError::Limit`] for a remote name that cannot be right, a host with no change refs, a work
/// tree with changes, a local branch with commits of its own; [`ForgeError::Transport`] with git's
/// own line when git fails.
pub fn checkout_change(
    local: &Local<'_>,
    remote: &str,
    forge: ForgeKind,
    number: u64,
) -> Result<Checkout, ForgeError> {
    if !valid_remote(remote) {
        return Err(ForgeError::Limit(String::from("the remote name cannot be right")));
    }
    if number == 0 {
        return Err(ForgeError::Limit(String::from("a change number starts at 1")));
    }
    let Some((head_ref, branch)) = change_refs(forge, number) else {
        return Err(ForgeError::Limit(String::from(
            "this host keeps no ref for the head of a change; fetch the branch instead",
        )));
    };
    // A submodule has settings of its own, which nobody has looked at: git is not started in it. That goes for the lists of changes that `status` makes,
    // and `switch` without `--quiet`.
    if !local.run(&["status", "--porcelain", "--ignore-submodules=all"], QUICK_TIMEOUT)?.is_empty() {
        return Err(ForgeError::Limit(String::from(
            "the work tree has changes; commit or stash them before switching",
        )));
    }
    let ours = format!("refs/forge/changes/{number}");
    // The leading `+` is for OUR ref: a force-pushed change moves it, nothing of the person's.
    let refspec = format!("+{head_ref}:{ours}");
    local.run(&["fetch", "--no-tags", "--", remote, &refspec], FETCH_TIMEOUT)?;
    let commit = local.run(&["rev-parse", "--verify", &format!("{ours}^{{commit}}")], QUICK_TIMEOUT)?;
    let own = format!("refs/heads/{branch}");
    let exists = local.raw(&["rev-parse", "--verify", "--quiet", &format!("{own}^{{commit}}")], QUICK_TIMEOUT)?;
    if exists.end != End::Code(0) {
        local.run(&["switch", "--quiet", "--create", &branch, &ours], QUICK_TIMEOUT)?;
        return Ok(Checkout { branch, created: true, commit, fetched_ref: ours });
    }
    let at = String::from_utf8_lossy(&exists.stdout).trim().to_string();
    if at != commit {
        // Behind the change: the branch can follow it. Anything else is the person's own work.
        let behind = local.raw(&["merge-base", "--is-ancestor", &own, &ours], QUICK_TIMEOUT)?;
        if behind.end != End::Code(0) {
            return Err(ForgeError::Limit(format!(
                "the branch {branch} has commits that are not in the change; rename it first"
            )));
        }
    }
    local.run(&["switch", "--quiet", &branch], QUICK_TIMEOUT)?;
    if at != commit {
        local.run(&["merge", "--quiet", "--no-stat", "--ff-only", &ours], QUICK_TIMEOUT)?;
    }
    Ok(Checkout { branch, created: false, commit, fetched_ref: ours })
}

#[cfg(test)]
#[path = "local_test.rs"]
mod local_test;
