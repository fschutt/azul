//! The history of a local clone through the `git` program: branches and tags, commits, and who
//! wrote each line of a file. The same shapes the host providers give ([`crate::model::Commit`],
//! [`crate::model::RefEntry`]), so the Code tab reads a clone with no account and no network.
//!
//! Every name that goes to git (a revision, a path) is checked first and put after `--` where git
//! allows it, so a name that looks like an option is never one. Nothing here writes to the clone.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::error::ForgeError;
use crate::limits::MAX_MESSAGE_LEN;
use crate::local::{Local, QUICK_TIMEOUT};
use crate::model::{Commit, RefEntry, RefKind};

/// The most commits one call returns.
pub const MAX_COMMITS: usize = 500;
/// The most refs one call returns.
pub const MAX_REFS: usize = 5_000;
/// The most lines of one file that are blamed.
pub const MAX_BLAME_LINES: usize = 20_000;
/// A blame of a long file takes its time.
const BLAME_TIMEOUT: Duration = Duration::from_secs(120);

/// One line of a file with the commit that wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    /// 1-based, in the file as it is at the revision asked for.
    pub line: u32,
    pub sha: String,
    pub author: String,
    /// UTC milliseconds.
    pub committed_at: i64,
    pub text: String,
}

/// A revision as git takes it (`main`, `v1.2`, `origin/dev`, a commit id, `HEAD~3`), with no
/// space, control character, option-looking start, or `..` range.
fn valid_rev(rev: &str) -> bool {
    !rev.is_empty()
        && rev.len() <= 255
        && !rev.starts_with('-')
        && !rev.contains("..")
        && rev.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b'~' | b'^' | b'@'))
}

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.starts_with('/')
        && !path.starts_with('-')
        && !path.split('/').any(|part| part == "..")
        && !path.chars().any(char::is_control)
}

fn limit(what: &str) -> ForgeError {
    ForgeError::Limit(format!("{what} cannot be right"))
}

/// The branches and tags. A tag that points at a tag object is read through it to its commit.
///
/// # Errors
///
/// [`ForgeError::Transport`] with git's first line when git fails.
pub fn refs(local: &Local<'_>) -> Result<Vec<RefEntry>, ForgeError> {
    let out = local.run(
        &[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(*objectname)",
            "refs/heads",
            "refs/tags",
        ],
        QUICK_TIMEOUT,
    )?;
    let mut list = Vec::new();
    for line in out.lines().take(MAX_REFS) {
        let mut parts = line.split('\t');
        let (Some(name), Some(sha)) = (parts.next(), parts.next()) else {
            continue;
        };
        let peeled = parts.next().filter(|s| !s.is_empty());
        let (kind, short) = if let Some(rest) = name.strip_prefix("refs/heads/") {
            (RefKind::Branch, rest)
        } else if let Some(rest) = name.strip_prefix("refs/tags/") {
            (RefKind::Tag, rest)
        } else {
            continue;
        };
        list.push(RefEntry {
            name: short.to_string(),
            kind,
            sha: peeled.unwrap_or(sha).to_string(),
            protected: false,
        });
    }
    Ok(list)
}

/// Up to `count` commits of `rev` (at most [`MAX_COMMITS`]), newest first, after skipping `skip`.
///
/// # Errors
///
/// [`ForgeError::Limit`] for a revision that cannot be right; [`ForgeError::Transport`] with git's
/// first line when git fails (an unknown revision).
pub fn commits(local: &Local<'_>, rev: &str, skip: usize, count: usize) -> Result<Vec<Commit>, ForgeError> {
    if !valid_rev(rev) {
        return Err(limit("the revision"));
    }
    let count = count.clamp(1, MAX_COMMITS);
    let n = format!("-n{count}");
    let skipped = format!("--skip={skip}");
    // Fields apart by 0x1f, commits apart by 0x1e: a message may hold anything else.
    let out = local.run(
        &["log", &n, &skipped, "--format=%H%x1f%P%x1f%an%x1f%ct%x1f%B%x1e", rev, "--"],
        QUICK_TIMEOUT,
    )?;
    Ok(out.split('\u{1e}').filter_map(commit_from).collect())
}

fn commit_from(record: &str) -> Option<Commit> {
    let mut fields = record.trim_start_matches('\n').splitn(5, '\u{1f}');
    let sha = fields.next()?.trim();
    if sha.len() < 7 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let parents = fields.next()?.split_whitespace().map(str::to_string).collect();
    let author_name = fields.next()?.to_string();
    let seconds: i64 = fields.next()?.trim().parse().ok()?;
    let message = fields.next().unwrap_or_default().trim_end().to_string();
    Some(Commit {
        sha: sha.to_string(),
        message,
        author: None,
        author_name,
        committed_at: seconds.saturating_mul(1000),
        parents,
        url: String::new(),
    })
}

/// Who wrote each line of `path` at `rev`.
///
/// # Errors
///
/// [`ForgeError::Limit`] for a revision or path that cannot be right, or a file with more than
/// [`MAX_BLAME_LINES`] lines (the first ones are not given as if they were the whole file);
/// [`ForgeError::Transport`] with git's first line when git fails.
pub fn blame(local: &Local<'_>, rev: &str, path: &str) -> Result<Vec<BlameLine>, ForgeError> {
    if !valid_rev(rev) {
        return Err(limit("the revision"));
    }
    if !valid_path(path) {
        return Err(limit("the path"));
    }
    let out = local.raw(&["blame", "--porcelain", rev, "--", path], BLAME_TIMEOUT)?;
    if out.timed_out || out.code != Some(0) || out.stdout_truncated {
        if out.stdout_truncated {
            return Err(ForgeError::Limit(String::from("the blame of this file is bigger than the cap")));
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        let line = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("git blame failed");
        return Err(ForgeError::Transport(line.chars().take(MAX_MESSAGE_LEN).collect()));
    }
    parse_blame(&String::from_utf8_lossy(&out.stdout))
}

/// The porcelain format: a header `<sha> <old line> <new line> [<group size>]`, the commit's own
/// lines the first time a commit is seen (`author`, `author-time`, ...), then `\t<text>`.
fn parse_blame(text: &str) -> Result<Vec<BlameLine>, ForgeError> {
    let mut who: BTreeMap<String, (String, i64)> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut current: Option<(String, u32)> = None;
    for raw in text.lines() {
        if let Some(code) = raw.strip_prefix('\t') {
            let Some((sha, line)) = current.take() else {
                continue;
            };
            if lines.len() >= MAX_BLAME_LINES {
                return Err(ForgeError::Limit(format!("the file has more than {MAX_BLAME_LINES} lines to blame")));
            }
            let (author, at) = who.get(&sha).cloned().unwrap_or_default();
            lines.push(BlameLine { line, sha, author, committed_at: at, text: code.to_string() });
            continue;
        }
        let mut words = raw.split(' ');
        let first = words.next().unwrap_or_default();
        let is_header = first.len() >= 40 && first.bytes().all(|b| b.is_ascii_hexdigit());
        if is_header {
            let _old = words.next();
            let new: u32 = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            who.entry(first.to_string()).or_default();
            current = Some((first.to_string(), new));
            continue;
        }
        if let Some((sha, _)) = &current {
            if let Some(name) = raw.strip_prefix("author ") {
                who.entry(sha.clone()).or_default().0 = name.to_string();
            } else if let Some(time) = raw.strip_prefix("author-time ") {
                who.entry(sha.clone()).or_default().1 = time.trim().parse::<i64>().unwrap_or(0).saturating_mul(1000);
            }
        }
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "local_history_test.rs"]
mod local_history_test;
