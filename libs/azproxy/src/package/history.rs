//! The secrets of the git history of a repository, scanned by blob (DESIGN 2.4).
//!
//! 1. `git log --all --raw -m --root -z` lists, for every commit of every branch and tag, the blobs it added and their paths. It
//!    compares tree ids only and reads no file contents, so it is fast. Each distinct blob is noted once, with the commits that
//!    added it (oldest first) and its paths.
//! 2. `git cat-file --batch-check` gives the size of each blob. `git cat-file --batch` then reads each blob at most once, up to the
//!    caps (a blob over `max_blob_bytes` is judged by its name; the total is `max_history_bytes`), and scans it like a file.
//! 3. For the blobs with a finding, the tree of every branch and tag (`git ls-tree -r`) says whether the ref still holds it.
//!
//! There is no checkout and no text diff. git runs with the hooks, the file monitor, the pager, the replace refs, the text conversion
//! and the external diff of the repository turned off, because the repository is not trusted.

use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    thread::{self, JoinHandle},
};

use super::secrets::{scan_bytes, scan_name, Class, Finding, ScanLimits, Seen, Values, MAX_SEEN};

/// What the history scan found and how much it read.
#[derive(Debug, Default)]
pub struct History {
    pub findings: Vec<Finding>,
    /// The values of the live findings, for the replace file of the rewrite. Never printed.
    pub values: Values,
    /// A cap was reached: findings, blobs, bytes or refs. The report says which in `notes`.
    /// The scan ended at the cap of findings: later blobs were not read.
    pub stopped: bool,
    pub capped: bool,
    pub notes: Vec<String>,
    /// The commits of all refs.
    pub commits: usize,
    /// The distinct blobs that the commits added.
    pub blobs: usize,
    /// The blobs read and scanned, and their bytes.
    pub blobs_read: usize,
    pub bytes_read: u64,
    /// The blobs larger than the cap of one blob (judged by their names only).
    pub over_size: usize,
    /// The refs whose trees were checked.
    pub refs_checked: usize,
}

/// One distinct blob of the history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blob {
    pub oid: String,
    /// The commits (12 hex digits) that added it, oldest first, at most [`MAX_SEEN`].
    pub commits: Vec<String>,
    pub commit_count: usize,
    /// Its paths, the first one first, at most [`MAX_SEEN`].
    pub paths: Vec<String>,
    last: String,
}

/// Reads the NUL-separated output of `git log --raw -z --format=commit %H` and notes each blob that a commit added.
#[derive(Debug, Default)]
pub struct RawLog {
    commit: String,
    last_full: String,
    /// The blob of a `:` line, waiting for the path that follows; `Some("")` for an entry that is skipped.
    pending: Option<String>,
    pub blobs: Vec<Blob>,
    index: HashMap<String, usize>,
    pub commits: usize,
    pub capped: bool,
    max_blobs: usize,
}

impl RawLog {
    #[must_use]
    pub fn new(max_blobs: usize) -> RawLog {
        RawLog { max_blobs, ..RawLog::default() }
    }

    /// One NUL-separated field of the output.
    pub fn field(&mut self, field: &[u8]) {
        let start = field.iter().take_while(|&&byte| byte == b'\n').count();
        let field = &field[start..];
        if let Some(oid) = self.pending.take() {
            if !oid.is_empty() && !field.is_empty() {
                let path = String::from_utf8_lossy(field).into_owned();
                self.add(oid, path);
            }
            return;
        }
        if let Some(rest) = field.strip_prefix(b"commit ") {
            let full = String::from_utf8_lossy(rest).trim().to_string();
            if full != self.last_full {
                self.commits += 1;
                self.commit = full.chars().take(12).collect();
                self.last_full = full;
            }
            return;
        }
        if field.first() == Some(&b':') {
            // `:old_mode new_mode old_oid new_oid status`, then the path in the next field.
            let text = String::from_utf8_lossy(&field[1..]).into_owned();
            let parts: Vec<&str> = text.split(' ').collect();
            let wanted = parts.len() >= 5 && parts[1].starts_with("100") && !parts[3].is_empty() && parts[3].bytes().all(|byte| byte.is_ascii_hexdigit()) && !parts[3].bytes().all(|byte| byte == b'0');
            self.pending = Some(if wanted { parts[3].to_string() } else { String::new() });
        }
    }

    fn add(&mut self, oid: String, path: String) {
        if let Some(&at) = self.index.get(&oid) {
            let blob = &mut self.blobs[at];
            if blob.last != self.commit {
                blob.commit_count += 1;
                blob.last.clone_from(&self.commit);
                if blob.commits.len() < MAX_SEEN && !blob.commits.contains(&self.commit) {
                    blob.commits.push(self.commit.clone());
                }
            }
            if blob.paths.len() < MAX_SEEN && !blob.paths.contains(&path) {
                blob.paths.push(path);
            }
            return;
        }
        if self.blobs.len() >= self.max_blobs {
            self.capped = true;
            return;
        }
        self.index.insert(oid.clone(), self.blobs.len());
        self.blobs.push(Blob { oid, commits: vec![self.commit.clone()], commit_count: 1, paths: vec![path], last: self.commit.clone() });
    }
}

/// The URL of the remote `origin`, with a user name or token in it taken out (the second field says so). `None` without one.
#[must_use]
pub fn origin_url(repo: &Path) -> Option<(String, bool)> {
    let output = git(repo).args(["config", "--get", "remote.origin.url"]).output().ok()?;
    let url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || url.is_empty() || url.contains(['\n', '\'']) {
        return None;
    }
    Some(without_user_info(&url))
}

/// `https://user:token@host/x` becomes `https://host/x` (and `true`); `git@host:x` (ssh) stays as it is.
#[must_use]
pub fn without_user_info(url: &str) -> (String, bool) {
    let Some((scheme, rest)) = url.split_once("://") else { return (url.to_string(), false) };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    match rest[..authority_end].rfind('@') {
        Some(at) if scheme != "ssh" => (format!("{scheme}://{}", &rest[at + 1..]), true),
        _ => (url.to_string(), false),
    }
}

/// git in `repo`, with what the repository could make it run turned off.
fn git(repo: &Path) -> Command {
    let mut command = Command::new("git");
    azlin_start_mode::no_console_window(&mut command)
        .arg("-C")
        .arg(repo)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "core.pager=cat", "-c", "core.quotePath=false", "-c", "log.showSignature=false"])
        .args(["--no-pager", "--no-replace-objects"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Starts `git cat-file MODE` and writes `oids` to it from a thread of its own, so a full pipe never stops the reader.
fn cat_file(repo: &Path, mode: &str, oids: Vec<String>) -> Result<(Child, JoinHandle<()>), String> {
    let mut child = git(repo).args(["cat-file", mode]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|error| format!("git cat-file cannot be started: {error}"))?;
    let stdin = child.stdin.take().ok_or("git cat-file took no input")?;
    let writer = thread::spawn(move || {
        let mut writer = BufWriter::new(stdin);
        for oid in oids {
            if writeln!(writer, "{oid}").is_err() {
                return;
            }
        }
        let _ = writer.flush();
    });
    Ok((child, writer))
}

fn end(mut child: Child, writer: JoinHandle<()>, what: &str) -> Result<(), String> {
    let _ = writer.join();
    let status = child.wait().map_err(|error| format!("{what} did not end: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what} failed ({status})"))
    }
}

/// Step 1: the blobs that the commits added.
fn raw_log(repo: &Path, limits: ScanLimits) -> Result<RawLog, String> {
    let mut child = git(repo)
        .args(["log", "--all", "--topo-order", "--reverse", "--raw", "--no-abbrev", "--no-renames", "-m", "--root", "-z", "--no-textconv", "--no-ext-diff", "--no-color", "--format=commit %H"])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("git cannot be started ({error}): the history of {} was not scanned", repo.display()))?;
    let stdout = child.stdout.take().ok_or("git log gave no output")?;
    let mut reader = BufReader::new(stdout);
    let mut log = RawLog::new(limits.max_blobs);
    let mut field = Vec::new();
    loop {
        field.clear();
        let count = reader.by_ref().take(64 * 1024).read_until(0, &mut field).map_err(|error| format!("the output of git log cannot be read: {error}"))?;
        if count == 0 {
            break;
        }
        if field.last() == Some(&0) {
            field.pop();
        } else if count == 64 * 1024 {
            // A field longer than any path or header: skip to its end.
            let mut rest = Vec::new();
            let _ = reader.read_until(0, &mut rest);
            continue;
        }
        log.field(&field);
    }
    let status = child.wait().map_err(|error| format!("git log did not end: {error}"))?;
    if !status.success() {
        return Err(format!("git log failed in {} ({status})", repo.display()));
    }
    Ok(log)
}

/// Step 2: the size of each blob (`None` when git does not have it).
fn sizes(repo: &Path, blobs: &[Blob]) -> Result<Vec<Option<u64>>, String> {
    let (mut child, writer) = cat_file(repo, "--batch-check", blobs.iter().map(|blob| blob.oid.clone()).collect())?;
    let stdout = child.stdout.take().ok_or("git cat-file gave no output")?;
    let mut sizes = Vec::with_capacity(blobs.len());
    let mut line = String::new();
    let mut reader = BufReader::new(stdout);
    while sizes.len() < blobs.len() {
        line.clear();
        if reader.read_line(&mut line).map_err(|error| format!("git cat-file: {error}"))? == 0 {
            break;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        sizes.push(match parts.as_slice() {
            [_, "blob", size] => size.parse().ok(),
            _ => None,
        });
    }
    end(child, writer, "git cat-file --batch-check")?;
    Ok(sizes)
}

/// Step 3: the refs whose tree holds each of `wanted`.
fn refs_holding(repo: &Path, wanted: &HashSet<String>, limits: ScanLimits, history: &mut History) -> HashMap<String, Vec<String>> {
    let mut holding: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(output) = git(repo).args(["for-each-ref", "--format=%(objectname) %(refname)"]).output() else {
        history.notes.push("the branches and tags could not be listed: which of them still hold a finding is not known".to_string());
        return holding;
    };
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut by_commit: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let Some((object, name)) = line.split_once(' ') else { continue };
        match by_commit.iter_mut().find(|(known, _)| known == object) {
            Some((_, names)) => names.push(name.to_string()),
            None => by_commit.push((object.to_string(), vec![name.to_string()])),
        }
    }
    if by_commit.len() > limits.max_refs {
        history.capped = true;
        history.notes.push(format!("{} commits are named by refs; the trees of the first {} were checked", by_commit.len(), limits.max_refs));
        by_commit.truncate(limits.max_refs);
    }
    for (object, names) in by_commit {
        let Ok(output) = git(repo).args(["ls-tree", "-r", "-z", "--full-tree", &object]).output() else { continue };
        history.refs_checked += names.len();
        for entry in output.stdout.split(|&byte| byte == 0) {
            let Some(tab) = entry.iter().position(|&byte| byte == b'\t') else { continue };
            let head = String::from_utf8_lossy(&entry[..tab]);
            let Some(oid) = head.split(' ').nth(2) else { continue };
            if wanted.contains(oid) {
                let list = holding.entry(oid.to_string()).or_default();
                for name in &names {
                    if !list.contains(name) && list.len() < MAX_SEEN {
                        list.push(name.clone());
                    }
                }
            }
        }
    }
    holding
}

/// Scans the history of the repository at `repo` (see the module).
///
/// # Errors
///
/// A sentence when git is not on this computer or fails. A folder that is no git repository has no history: no error.
pub fn scan_history(repo: &Path, limits: ScanLimits, stock: &dyn Fn(&Finding) -> bool) -> Result<History, String> {
    let limits = limits.capped();
    let mut history = History::default();
    if !repo.join(".git").exists() {
        return Ok(history);
    }
    let log = raw_log(repo, limits)?;
    history.commits = log.commits;
    history.blobs = log.blobs.len();
    if log.capped {
        history.capped = true;
        history.notes.push(format!("the history adds more than {} distinct blobs: the rest were not scanned", limits.max_blobs));
    }
    let blobs = log.blobs;
    let sizes = sizes(repo, &blobs)?;
    // The blobs to read: under the cap of one blob, in order, until the cap of bytes.
    let mut chosen: Vec<usize> = Vec::new();
    let mut budget = limits.max_history_bytes;
    let mut over_budget = 0usize;
    for (at, size) in sizes.iter().enumerate() {
        match size {
            Some(size) if *size <= limits.max_blob_bytes && *size <= budget => {
                budget -= size;
                chosen.push(at);
            }
            Some(size) if *size <= limits.max_blob_bytes => over_budget += 1,
            _ => history.over_size += 1,
        }
    }
    if over_budget > 0 {
        history.capped = true;
        history.notes.push(format!("{over_budget} blobs were not read: the history is larger than the cap of {} bytes", limits.max_history_bytes));
    }
    let mut found: Vec<(Finding, usize)> = Vec::new();
    // What is refused counts to the cap; what is only shown (words, the code of the framework) is kept up to the cap and never ends the scan.
    let (mut live, mut others) = (0usize, 0usize);
    let mut take = |mut finding: Finding, at: usize, found: &mut Vec<(Finding, usize)>| {
        if finding.class == Class::Live && stock(&finding) {
            finding.class = Class::Listed;
        }
        let count = if finding.class == Class::Live { &mut live } else { &mut others };
        *count += 1;
        if *count <= limits.max_findings {
            found.push((finding, at));
        }
        live > limits.max_findings
    };
    // A blob that is read gets the name of its first path judged by the scan of its bytes. Its other paths, and every path of a
    // blob that is not read, are judged here by name.
    let read_set: HashSet<usize> = chosen.iter().copied().collect();
    for (at, blob) in blobs.iter().enumerate() {
        for path in blob.paths.iter().skip(usize::from(read_set.contains(&at))) {
            if let Some(finding) = scan_name(path) {
                let _ = take(finding, at, &mut found);
            }
        }
    }
    let (mut child, writer) = cat_file(repo, "--batch", chosen.iter().map(|&at| blobs[at].oid.clone()).collect())?;
    let stdout = child.stdout.take().ok_or("git cat-file gave no output")?;
    let mut reader = BufReader::new(stdout);
    let mut header = String::new();
    for &at in &chosen {
        header.clear();
        if reader.read_line(&mut header).map_err(|error| format!("git cat-file: {error}"))? == 0 {
            break;
        }
        let size: Option<usize> = match header.split_whitespace().collect::<Vec<_>>().as_slice() {
            [_, "blob", size] => size.parse().ok(),
            _ => None,
        };
        let Some(size) = size else { continue };
        let mut bytes = vec![0u8; size];
        reader.read_exact(&mut bytes).map_err(|error| format!("git cat-file: {error}"))?;
        let mut newline = [0u8; 1];
        reader.read_exact(&mut newline).map_err(|error| format!("git cat-file: {error}"))?;
        history.blobs_read += 1;
        history.bytes_read += size as u64;
        let Some(path) = blobs[at].paths.first() else { continue };
        let mut over = false;
        for finding in scan_bytes(path, &bytes, limits, Some(&mut history.values)) {
            over |= take(finding, at, &mut found);
        }
        if over {
            history.stopped = true;
            history.capped = true;
            history.notes.push(format!("more than {} findings in the history: the rest were not listed", limits.max_findings));
            break;
        }
    }
    drop(reader);
    let _ = child.kill();
    let _ = writer.join();
    let _ = child.wait();
    let wanted: HashSet<String> = found.iter().map(|(_, at)| blobs[*at].oid.clone()).collect();
    let holding = if wanted.is_empty() { HashMap::new() } else { refs_holding(repo, &wanted, limits, &mut history) };
    for (mut finding, at) in found {
        let blob = &blobs[at];
        let seen = Seen { commits: blob.commits.clone(), commit_count: blob.commit_count, paths: blob.paths.clone(), refs: holding.get(&blob.oid).cloned().unwrap_or_default() };
        // The same place and kind in several blobs (a .env changed five times) is one finding with the commits of all of them.
        if let Some(known) = history.findings.iter_mut().find(|known| known.path == finding.path && known.line == finding.line && known.kind == finding.kind) {
            if let Some(known_seen) = known.seen.as_deref_mut() {
                merge(known_seen, seen);
            }
            continue;
        }
        finding.commit = blob.commits.first().cloned();
        finding.seen = Some(Box::new(seen));
        history.findings.push(finding);
    }
    Ok(history)
}

/// Adds the commits, paths and refs of `more` to `into`, each once and up to [`MAX_SEEN`].
fn merge(into: &mut Seen, more: Seen) {
    into.commit_count += more.commit_count;
    for (list, extra) in [(&mut into.commits, more.commits), (&mut into.paths, more.paths), (&mut into.refs, more.refs)] {
        for item in extra {
            if list.len() < MAX_SEEN && !list.contains(&item) {
                list.push(item);
            }
        }
    }
}

#[cfg(test)]
#[path = "history_test.rs"]
pub(crate) mod tests;
