//! Where a folder's repository lives on the web: the address of its remote, read from git's own files (no git process),
//! and the addresses of the forge's web pages that a click in a repository view opens in the browser.
//!
//! AzCode and AzDrive both read the folder they show through this module; the file is theirs to share, not the forge's
//! own business, so it knows no account and no host.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

/// The most parent folders looked through for a `.git` (a folder nested deeper than this is not looked for).
const MAX_UP: usize = 64;

/// The largest git config read (a config of a megabyte is not one).
const MAX_CONFIG_BYTES: u64 = 1_000_000;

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
/// of a worktree or a submodule).
#[must_use]
pub fn find_repo(folder: &Path) -> Option<Repo> {
    for dir in folder.ancestors().take(MAX_UP) {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some(Repo { root: dir.to_path_buf(), git_dir: dot_git });
        }
        if dot_git.is_file() {
            let text = read_capped(&dot_git)?;
            let named = text.lines().find_map(|l| l.trim().strip_prefix("gitdir:"))?.trim();
            if named.is_empty() {
                return None;
            }
            let named = Path::new(named);
            let git_dir = if named.is_absolute() { named.to_path_buf() } else { dir.join(named) };
            return Some(Repo { root: dir.to_path_buf(), git_dir });
        }
    }
    None
}

/// The file `git_dir`'s remotes are in: its own `config`, or - for a worktree, whose directory holds a `commondir` - the
/// main repository's.
#[must_use]
pub fn config_file(git_dir: &Path) -> PathBuf {
    if let Some(common) = read_capped(&git_dir.join("commondir")) {
        let common = common.trim();
        if !common.is_empty() {
            let common = Path::new(common);
            let dir = if common.is_absolute() { common.to_path_buf() } else { git_dir.join(common) };
            return dir.join("config");
        }
    }
    git_dir.join("config")
}

/// The address of the remote of the repository `folder` is in: `origin`'s, else the first remote that has one.
#[must_use]
pub fn remote_url(folder: &Path) -> Option<String> {
    let repo = find_repo(folder)?;
    let text = read_capped(&config_file(&repo.git_dir))?;
    url_in(&text)
}

/// The name and the address of the remote of the repository `folder` is in: `origin`'s, else the first remote that has
/// one. A check-out of a pull request fetches from that remote by its name.
#[must_use]
pub fn remote_of(folder: &Path) -> Option<(String, String)> {
    let repo = find_repo(folder)?;
    let text = read_capped(&config_file(&repo.git_dir))?;
    remote_in(&text)
}

/// The `url` of `[remote "origin"]` in the text of a git config, else the first remote's.
#[must_use]
pub fn url_in(config: &str) -> Option<String> {
    remote_in(config).map(|(_, url)| url)
}

/// The name and the `url` of `[remote "origin"]` in the text of a git config, else the first remote's.
#[must_use]
pub fn remote_in(config: &str) -> Option<(String, String)> {
    let mut section: Option<String> = None;
    let mut found: Vec<(String, String)> = Vec::new();
    for line in config.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(head) = line.strip_prefix('[') {
            section = remote_name(head);
            continue;
        }
        let Some(name) = section.as_ref() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("url") {
            let value = unquote(value.trim());
            if !value.is_empty() {
                found.push((name.clone(), value));
            }
        }
    }
    found
        .iter()
        .find(|(name, _)| name == "origin")
        .or_else(|| found.first())
        .map(|(name, url)| (name.clone(), url.clone()))
}

/// The name in a header `remote "name"]`, `None` for any other section.
fn remote_name(head: &str) -> Option<String> {
    let inner = head.split(']').next()?.trim();
    let (kind, rest) = inner.split_once(char::is_whitespace)?;
    if !kind.eq_ignore_ascii_case("remote") {
        return None;
    }
    let name = rest.trim().strip_prefix('"')?.strip_suffix('"')?;
    Some(name.to_string())
}

/// A config value without its quotes and without a trailing comment.
fn unquote(value: &str) -> String {
    let value = value.trim();
    if let Some(inner) = value.strip_prefix('"') {
        if let Some(end) = inner.find('"') {
            return inner[..end].to_string();
        }
    }
    let cut = value.find([' ', '\t']).map_or(value, |i| &value[..i]);
    cut.trim().to_string()
}

/// The file's text, `None` for a file that is not there, not text or larger than [`MAX_CONFIG_BYTES`].
fn read_capped(path: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(MAX_CONFIG_BYTES + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_CONFIG_BYTES).then_some(text)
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
