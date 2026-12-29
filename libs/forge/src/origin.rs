//! Where a folder's repository lives on the web: the address of its remote, read from git's own files (no git process; a program that they name is not started),
//! and the addresses of the forge's web pages that a click in a repository view opens in the browser.
//!
//! AzCode and AzDrive both read the folder they show through this module; the file is theirs to share, not the forge's
//! own business, so it knows no account and no host.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use azlin_foreign_folder::Repository;

/// What the Repository page opens in the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Web<'a> {
    /// The list of releases.
    Releases,
    /// One release (its tag).
    Release(&'a str),
    /// The form for a new issue.
    NewIssue,
}

/// The repository a folder is in: the folder that holds its `.git`, and the git directory itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// The top of the working tree.
    pub root: PathBuf,
    /// The directory git keeps the repository in (`<root>/.git`, or the one a `.git` file names).
    pub git_dir: PathBuf,
}

/// The repository `folder` is in or below: the nearest parent with a `.git` (a folder; a file that names the directory
/// of a worktree or a submodule, when that directory names this folder too).
#[must_use]
pub fn find_repo(folder: &Path) -> Option<Repo> {
    let place = azlin_foreign_folder::place::around(folder).ok()?;
    Some(Repo { root: place.top?, git_dir: place.folder })
}

/// The address of the remote of the repository `folder` is in: `origin`'s, else the first remote that has one.
#[must_use]
pub fn remote_url(folder: &Path) -> Option<String> {
    remote_of(folder).map(|(_, url)| url)
}

/// The name and the address of the remote of the repository `folder` is in: `origin`'s, else the first remote that has
/// one. A check-out of a pull request fetches from that remote by its name.
#[must_use]
pub fn remote_of(folder: &Path) -> Option<(String, String)> {
    let remote = Repository::around(folder).ok()?.remote()?;
    Some((remote.name, remote.address))
}

/// The address of `page` of the repository `repo_path` (`owner/name`, or `group/sub/name`) on `host`. GitHub's pages have no
/// `/-/` in them; every other host is GitLab's (or a self-hosted one that is), whose pages do.
#[must_use]
pub fn web_url(host: &str, repo_path: &str, page: Web<'_>) -> String {
    let github = host.to_ascii_lowercase().contains("github");
    let dash = if github { "" } else { "/-" };
    let base = format!("https://{host}/{repo_path}");
    match page {
        Web::Releases => format!("{base}{dash}/releases"),
        Web::Release(tag) if github => format!("{base}/releases/tag/{}", encode(tag)),
        Web::Release(tag) => format!("{base}/-/releases/{}", encode(tag)),
        Web::NewIssue => format!("{base}{dash}/issues/new"),
    }
}

/// `text` as a path of a web address: a letter, a digit and `-._~/` stay, every other byte is `%XX`.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => out.push(byte as char),
            other => {
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "origin_test.rs"]
mod origin_test;
