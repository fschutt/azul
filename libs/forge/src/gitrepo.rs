//! The user's own `git` as a [`ShardRepo`]: plumbing commands, started through the [`Spawner`] seam.
//!
//! One function of this module is the only way the shard store touches a repository on a desktop.
//! Every child is `git -C <dir> -c gc.auto=0 ...` with a list of arguments (no shell), the
//! environment set so it never asks a question (`GIT_TERMINAL_PROMPT=0`) and speaks English
//! (`LC_ALL=C`), and the caps and the time limit of [`CliJob`]. Where the settings of the
//! repository name a program no child starts ([`GitRepo::open`]).
//!
//! | store call   | git                                                                      |
//! | ------------ | ------------------------------------------------------------------------ |
//! | `ref_tip`    | `rev-parse --verify --quiet <ref>^{commit}`                              |
//! | `list_refs`  | `for-each-ref --format=... <prefix>`                                     |
//! | `list`       | `ls-tree -r -z --full-tree <commit>`                                     |
//! | `read_blobs` | `cat-file --batch`, in chunks that halve when the output is too big      |
//! | `is_ancestor`| `merge-base --is-ancestor`                                               |
//! | `commit_add` | `fast-import` writes blobs, trees and the commit onto a private ref, then `update-ref <ref> <new> <old>` is the compare-and-swap, then the private ref goes |
//! | `set_ref`    | `update-ref <ref> <to> <old>`                                            |
//! | `fetch`      | `fetch <remote> +refs/azlin/*:refs/azlin-remote/<remote>/*`              |
//! | `push`       | `push --porcelain --no-verify <remote> <ref>:<ref>...`                   |
//!
//! Why `fast-import`: it takes the old tree from the parent commit and the new files inline, so no
//! index file and no temporary directory are needed, and the objects of a small commit are written
//! loose. The compare-and-swap is NOT left to it: `update-ref` with the old value is atomic under
//! git's own ref lock, and when it fails this module reads the ref again to tell "someone moved it"
//! ([`StoreError::Moved`]) from "git broke" ([`StoreError::Backend`]).
//!
//! Nothing here reads a token. The remote's credentials are git's business (its helper, its SSH
//! agent); a remote URL with a password in it is cut out of every message this module returns.
//!
//! Desktop only: a phone has no `git` to start; the gix backend does the same on those devices.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use azlin_foreign_folder::{
    start::{Before, NoStart},
    NoPlace,
};

use crate::cli::{CliJob, CliOutput, End, SpawnError, Spawner, GIT_OURS};
use crate::limits::{cap_text, MAX_MESSAGE_LEN};
use crate::store::{CommitId, FileEntry, ShardRepo, StoreError, FILES_PREFIX};

/// What a local command may take.
const LOCAL_TIMEOUT_SECS: u64 = 60;
/// What a command that talks to a remote may take.
const NETWORK_TIMEOUT_SECS: u64 = 180;
/// What moving a group of file refs may take. git itself gives up on a line that stands still
/// ([`STALLED`]).
const FILES_TIMEOUT_SECS: u64 = 3600;
/// Less than 1,000 bytes a second for a minute is no transfer.
static STALLED: [&str; 4] = ["-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=60"];
/// The file refs one `fetch` or `push` is given: each may hold megabytes.
const FILES_CHUNK: usize = 8;
/// The most a small answer (a ref, a verdict) may print.
const MAX_SMALL_STDOUT: usize = 1024 * 1024;
/// The most a listing (refs, a tree) may print.
const MAX_LIST_STDOUT: usize = 512 * 1024 * 1024;
/// The most one `cat-file --batch` answer may print before the ask is halved.
const MAX_BLOB_STDOUT: usize = 128 * 1024 * 1024;
/// The most blobs one `cat-file` is asked for at once.
const BLOB_CHUNK: usize = 2048;
/// The most refs one `push` is given (a command line has a length limit on some systems).
const PUSH_CHUNK: usize = 64;
/// The most a ref name may be.
const MAX_REF_LEN: usize = 255;
/// The most stderr kept.
const MAX_STDERR: usize = 16 * 1024;
/// Where the commit of a write is built before the real ref moves.
const TMP_PREFIX: &str = "refs/azlin/tmp/";
/// Refs of this computer alone (the notes of half-read files). NOT under `refs/azlin/` for the same reason
/// as [`REMOTE_PREFIX`].
const LOCAL_ONLY_PREFIX: &str = "refs/azlin-local/";
/// Where the refs of a remote are kept after a fetch. NOT under `refs/azlin/`: a person who pushes
/// `refs/azlin/*` must not carry the tracking copies of somebody else's refs along.
const REMOTE_PREFIX: &str = "refs/azlin-remote/";
/// The local namespace the remote's shard refs are renamed to.
const LOCAL_PREFIX: &str = "refs/azlin/";
/// The only refs this module writes or pushes.
const OWN_PREFIX: &str = "refs/azlin/";

/// What `git` is told so it never waits for a person and its words can be read.
static GIT_ENV: [(&str, &str); 5] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("LC_ALL", "C"),
    ("LANGUAGE", "C"),
];

/// A repository on this machine, reached through `git`.
pub struct GitRepo {
    spawner: Arc<dyn Spawner>,
    program: String,
    dir: String,
    /// What git gets before each command: which repository it is, and no hooks of it.
    before: Before,
    name: String,
    email: String,
    fixed_time: Option<u64>,
    /// Why the files of the last fetch did not all come.
    shortfall: Option<StoreError>,
    /// Makes the private ref of each write unique within this value; the process id does the rest.
    writes: u64,
}

impl std::fmt::Debug for GitRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitRepo")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl GitRepo {
    /// The repository in `dir` (a working copy, or a bare one that is exactly this folder), through `spawner`.
    ///
    /// # Errors
    ///
    /// There is no repository, or its settings can start a program.
    pub fn open(dir: &str, spawner: Arc<dyn Spawner>) -> Result<Self, StoreError> {
        let folder = std::path::Path::new(dir);
        let before = match Before::around(folder) {
            Err(NoStart::Place(NoPlace::None(_))) => Before::named(folder),
            found => found,
        };
        let before = before.map_err(|why| StoreError::Backend(why_text(&why.to_string())))?;
        Ok(GitRepo::told(dir, spawner, before))
    }

    /// The one in `dir`, where git gets `before`.
    pub(crate) fn told(dir: &str, spawner: Arc<dyn Spawner>, before: Before) -> Self {
        GitRepo {
            spawner,
            program: String::from("git"),
            dir: dir.to_string(),
            before,
            name: String::from("azlin"),
            email: String::from("noreply@azlin.invalid"),
            fixed_time: None,
            shortfall: None,
            writes: 0,
        }
    }

    /// Runs `program` (a full path) instead of `git` on the path.
    #[must_use]
    pub fn with_program(mut self, program: &str) -> Self {
        self.program = program.to_string();
        self
    }

    /// The name and address written into the commits of the shards. They are carriers; the
    /// authors of the packs are inside the packs.
    #[must_use]
    pub fn with_identity(mut self, name: &str, email: &str) -> Self {
        self.name = clean_ident(name);
        self.email = clean_ident(email);
        self
    }

    /// Every commit gets this time (seconds since 1970) instead of the clock: for tests.
    #[must_use]
    pub fn with_fixed_time(mut self, secs: u64) -> Self {
        self.fixed_time = Some(secs);
        self
    }

    fn job(&self, args: &[&str], stdin: Vec<u8>, timeout_secs: u64, max_stdout: usize) -> CliJob {
        let mut all: Vec<String> = vec![String::from("-C"), self.dir.clone()];
        all.extend(self.before.words.iter().map(|word| word.to_string_lossy().into_owned()));
        all.extend([
            String::from("-c"),
            String::from("gc.auto=0"),
            String::from("-c"),
            String::from("maintenance.auto=false"),
        ]);
        all.extend(args.iter().map(|a| (*a).to_string()));
        CliJob {
            program: self.program.clone(),
            args: all,
            ours: GIT_OURS,
            env: GIT_ENV
                .iter()
                .chain(&self.before.variables)
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            stdin,
            timeout: Duration::from_secs(timeout_secs),
            max_stdout,
            max_stderr: MAX_STDERR,
        }
    }

    /// Starts the child and waits; a timeout is an error, an exit code is not.
    fn spawn(&self, job: &CliJob) -> Result<CliOutput, StoreError> {
        let out = self.spawner.run(job).map_err(|e| match e {
            SpawnError::NotFound => {
                StoreError::Backend(String::from("git is not installed (or not on the path)"))
            }
            SpawnError::Cancelled => StoreError::Backend(String::from("cancelled")),
            SpawnError::Failed(why) => StoreError::Backend(why_text(&why)),
        })?;
        if matches!(out.end, End::OverTime(_)) {
            return Err(StoreError::Backend(String::from("git took too long")));
        }
        Ok(out)
    }

    /// Runs one git command and returns what it printed, whatever its exit code was.
    fn run(&self, job: &CliJob) -> Result<CliOutput, StoreError> {
        let out = self.spawn(job)?;
        if out.end == End::TooMuch {
            return Err(StoreError::Backend(String::from(
                "git printed more than this build reads",
            )));
        }
        Ok(out)
    }

    /// Runs one git command that must exit with 0.
    fn run_ok(
        &self,
        args: &[&str],
        stdin: Vec<u8>,
    ) -> Result<CliOutput, StoreError> {
        let out = self.run(&self.job(args, stdin, LOCAL_TIMEOUT_SECS, MAX_SMALL_STDOUT))?;
        if out.end == End::Code(0) {
            Ok(out)
        } else {
            Err(StoreError::Backend(failure_text(&out)))
        }
    }

    fn object_exists(&self, oid: &str) -> Result<bool, StoreError> {
        let spec = format!("{oid}^{{commit}}");
        let out = self.run(&self.job(
            &["cat-file", "-e", &spec],
            Vec::new(),
            LOCAL_TIMEOUT_SECS,
            MAX_SMALL_STDOUT,
        ))?;
        match out.end {
            End::Code(0) => Ok(true),
            End::Code(_) => Ok(false),
            // git was stopped before it had looked
            _ => Err(StoreError::Backend(failure_text(&out))),
        }
    }

    /// After a refused `update-ref`: moved by someone, or broken?
    fn why_not_moved(&self, name: &str, expect: Option<&CommitId>, out: &CliOutput) -> StoreError {
        match self.ref_tip(name) {
            Ok(tip) if tip.as_ref() != expect => StoreError::Moved,
            _ => StoreError::Backend(failure_text(out)),
        }
    }

    fn update_ref(
        &self,
        name: &str,
        to: &str,
        expect: Option<&CommitId>,
    ) -> Result<(), StoreError> {
        if let Some(e) = expect {
            if !valid_oid(e) {
                return Err(bad_oid(e));
            }
        }
        let zero = "0".repeat(to.len());
        let old = expect.map_or(zero.as_str(), String::as_str);
        let out = self.run(&self.job(
            &["update-ref", name, to, old],
            Vec::new(),
            LOCAL_TIMEOUT_SECS,
            MAX_SMALL_STDOUT,
        ))?;
        if out.end == End::Code(0) {
            return Ok(());
        }
        match self.why_not_moved(name, expect, &out) {
            StoreError::Moved => Err(StoreError::Moved),
            other => {
                if self.object_exists(to)? {
                    Err(other)
                } else {
                    Err(StoreError::Missing(format!("commit {to}")))
                }
            }
        }
    }
}

/// Whether `name` is a ref this module may write or push: under `refs/azlin/`, made of plain
/// characters, and nothing that git or a command line could read as something else.
#[must_use]
pub fn valid_ref(name: &str) -> bool {
    plain_ref(name, OWN_PREFIX)
}

/// Whether `name` is a ref this module may read: [`valid_ref`], or a tracking copy of a remote's.
#[must_use]
pub fn valid_read_ref(name: &str) -> bool {
    valid_write_ref(name) || plain_ref(name, REMOTE_PREFIX)
}

/// Whether `name` is a ref this module may write: [`valid_ref`], or one of this computer alone.
fn valid_write_ref(name: &str) -> bool {
    plain_ref(name, OWN_PREFIX) || plain_ref(name, LOCAL_ONLY_PREFIX)
}

fn plain_ref(name: &str, prefix: &str) -> bool {
    if !name.starts_with(prefix) || name.len() > MAX_REF_LEN || name.len() <= prefix.len() {
        return false;
    }
    if name.ends_with('/') || name.ends_with(".lock") || name.contains("..") || name.contains("//")
    {
        return false;
    }
    if !name
        .chars()
        // `+` stands between the groups of a GitLab project in the ref of a source.
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '.' | '-' | '+'))
    {
        return false;
    }
    name.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with('.'))
}

/// Whether `text` is a git remote's name: one word, no slash, no colon, no leading dash.
#[must_use]
pub fn valid_remote(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 100
        && !text.starts_with('-')
        && !text.starts_with('.')
        && !text.contains("..")
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Whether `text` is an object id: 40 (SHA-1) or 64 (SHA-256) lowercase hex digits.
#[must_use]
pub fn valid_oid(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64)
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn bad_ref(name: &str) -> StoreError {
    StoreError::Backend(format!("{name:?} is not a ref this store may touch"))
}

fn bad_oid(text: &str) -> StoreError {
    StoreError::Backend(format!("{:?} is not a commit id", cap_text(text, 80).0))
}

/// A name or address for a commit line: no angle brackets, no line breaks, not empty.
fn clean_ident(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>'))
        .take(100)
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        String::from("azlin")
    } else {
        cleaned
    }
}

/// Cuts `user:password@` out of every `scheme://...` in `text`.
#[must_use]
pub fn strip_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '/' || c == '\'' || c == '"')
            .unwrap_or(tail.len());
        let (authority, after) = tail.split_at(end);
        match authority.rfind('@') {
            Some(i) => out.push_str(authority.get(i + 1..).unwrap_or_default()),
            None => out.push_str(authority),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn why_text(text: &str) -> String {
    cap_text(&strip_userinfo(text), MAX_MESSAGE_LEN).0
}

/// What a failed child said: its last lines of stderr, scrubbed and capped.
fn failure_text(out: &CliOutput) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("hint:"))
        .collect();
    let start = lines.len().saturating_sub(3);
    let tail = lines.get(start..).unwrap_or_default().join(" / ");
    let tail = if tail.is_empty() {
        match out.end {
            End::Code(code) => format!("git exited with {code}"),
            end => format!("git {end}"),
        }
    } else {
        tail
    };
    why_text(&tail)
}

/// The refs of a `for-each-ref --format=%(objectname) %(refname)` answer.
fn parse_refs(out: &[u8]) -> Result<Vec<(String, CommitId)>, StoreError> {
    let text = String::from_utf8_lossy(out);
    let mut refs = Vec::new();
    for line in text.lines() {
        let Some((oid, name)) = line.split_once(' ') else {
            continue;
        };
        if !valid_oid(oid) {
            return Err(StoreError::Backend(String::from(
                "git printed a ref line this build cannot read",
            )));
        }
        refs.push((name.to_string(), oid.to_string()));
    }
    refs.sort();
    Ok(refs)
}

/// The files of an `ls-tree -r -z` answer: blobs only.
fn parse_tree(out: &[u8]) -> Result<Vec<FileEntry>, StoreError> {
    let mut files = Vec::new();
    for entry in out.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
            return Err(StoreError::Backend(String::from(
                "git printed a tree line this build cannot read",
            )));
        };
        let (meta, path) = entry.split_at(tab);
        let meta = String::from_utf8_lossy(meta);
        let mut parts = meta.split(' ');
        let (_mode, kind, oid) = (parts.next(), parts.next(), parts.next());
        if kind != Some("blob") {
            continue;
        }
        let Some(oid) = oid.filter(|o| valid_oid(o)) else {
            return Err(StoreError::Backend(String::from(
                "git printed a tree line this build cannot read",
            )));
        };
        let path = String::from_utf8_lossy(path.get(1..).unwrap_or_default()).into_owned();
        files.push(FileEntry {
            path,
            blob: oid.to_string(),
        });
    }
    Ok(files)
}

/// The contents of a `cat-file --batch` answer, one per id asked, in order.
fn parse_batch(out: &[u8], asked: &[String]) -> Result<Vec<Vec<u8>>, StoreError> {
    let torn = || StoreError::Backend(String::from("git's answer for the blobs was cut short"));
    let mut blobs = Vec::with_capacity(asked.len());
    let mut pos = 0usize;
    for want in asked {
        let rest = out.get(pos..).ok_or_else(torn)?;
        let nl = rest.iter().position(|b| *b == b'\n').ok_or_else(torn)?;
        let header = String::from_utf8_lossy(rest.get(..nl).unwrap_or_default()).into_owned();
        pos += nl + 1;
        let mut parts = header.split(' ');
        let (_oid, kind, size) = (parts.next(), parts.next(), parts.next());
        match kind {
            Some("missing") => return Err(StoreError::Missing(format!("blob {want}"))),
            Some("blob") => {}
            _ => {
                return Err(StoreError::Backend(format!(
                    "{want} is not a blob ({})",
                    cap_text(&header, 80).0
                )))
            }
        }
        let size: usize = size.and_then(|s| s.parse().ok()).ok_or_else(torn)?;
        let end = pos.checked_add(size).ok_or_else(torn)?;
        blobs.push(out.get(pos..end).ok_or_else(torn)?.to_vec());
        pos = end + 1;
    }
    Ok(blobs)
}

/// What a `push --porcelain` answer says: the refs the remote refused because it moved on, or the
/// reason it will never take them.
fn parse_push(out: &[u8]) -> Result<Vec<String>, StoreError> {
    let text = String::from_utf8_lossy(out);
    let mut refused = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix('!') else {
            continue;
        };
        let mut cols = rest.trim_start_matches('\t').split('\t');
        let refspec = cols.next().unwrap_or_default();
        let summary = cols.next().unwrap_or_default();
        if summary.contains("remote rejected") || summary.contains("remote failure") {
            return Err(StoreError::Backend(why_text(&format!(
                "the remote refused {refspec}: {summary}"
            ))));
        }
        let to = refspec.rsplit_once(':').map_or(refspec, |(_, to)| to);
        refused.push(to.to_string());
    }
    Ok(refused)
}

fn git_time(fixed: Option<u64>) -> u64 {
    fixed.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    })
}

/// What one commit of `fast-import` is made of.
struct Import<'a> {
    tmp_ref: &'a str,
    name: &'a str,
    email: &'a str,
    time: u64,
    message: &'a str,
    first_parent: Option<&'a str>,
    merges: &'a [&'a str],
    start_empty: bool,
    add: &'a [(String, Vec<u8>)],
}

fn push_line(stream: &mut Vec<u8>, text: &str) {
    stream.extend_from_slice(text.as_bytes());
    stream.push(b'\n');
}

impl Import<'_> {
    /// The stream. The old tree comes from the first parent, the new files are inline, and `done`
    /// ends it (so a torn stream is an error, not a commit).
    fn stream(&self) -> Vec<u8> {
        let mut s: Vec<u8> = Vec::new();
        push_line(&mut s, &format!("commit {}", self.tmp_ref));
        push_line(
            &mut s,
            &format!(
                "committer {} <{}> {} +0000",
                self.name, self.email, self.time
            ),
        );
        let message = format!("{}\n", self.message);
        push_line(&mut s, &format!("data {}", message.len()));
        s.extend_from_slice(message.as_bytes());
        if let Some(p) = self.first_parent {
            push_line(&mut s, &format!("from {p}"));
        }
        for m in self.merges {
            push_line(&mut s, &format!("merge {m}"));
        }
        if self.start_empty {
            push_line(&mut s, "deleteall");
        }
        for (path, bytes) in self.add {
            push_line(&mut s, &format!("M 100644 inline {path}"));
            push_line(&mut s, &format!("data {}", bytes.len()));
            s.extend_from_slice(bytes);
            s.push(b'\n');
        }
        s.extend_from_slice(b"done\n");
        s
    }
}

impl ShardRepo for GitRepo {
    fn ref_tip(&self, name: &str) -> Result<Option<CommitId>, StoreError> {
        if !valid_read_ref(name) {
            return Err(bad_ref(name));
        }
        let spec = format!("{name}^{{commit}}");
        let out = self.run(&self.job(
            &["rev-parse", "--verify", "--quiet", &spec],
            Vec::new(),
            LOCAL_TIMEOUT_SECS,
            MAX_SMALL_STDOUT,
        ))?;
        match out.end {
            End::Code(0) => {
                let oid = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if valid_oid(&oid) {
                    Ok(Some(oid))
                } else {
                    Err(bad_oid(&oid))
                }
            }
            End::Code(1) => Ok(None),
            _ => Err(StoreError::Backend(failure_text(&out))),
        }
    }

    fn list_refs(&self, prefix: &str) -> Result<Vec<(String, CommitId)>, StoreError> {
        let trimmed = prefix.trim_end_matches('/');
        // A prefix is valid when a ref below it would be.
        if !valid_read_ref(&format!("{trimmed}/x")) {
            return Err(bad_ref(prefix));
        }
        let out = self.run(&self.job(
            &["for-each-ref", "--format=%(objectname) %(refname)", trimmed],
            Vec::new(),
            LOCAL_TIMEOUT_SECS,
            MAX_LIST_STDOUT,
        ))?;
        if out.end != End::Code(0) {
            return Err(StoreError::Backend(failure_text(&out)));
        }
        parse_refs(&out.stdout)
    }

    fn list(&self, commit: &CommitId) -> Result<Vec<FileEntry>, StoreError> {
        if !valid_oid(commit) {
            return Err(bad_oid(commit));
        }
        let out = self.run(&self.job(
            &["ls-tree", "-r", "-z", "--full-tree", commit],
            Vec::new(),
            LOCAL_TIMEOUT_SECS,
            MAX_LIST_STDOUT,
        ))?;
        match out.end {
            End::Code(0) => parse_tree(&out.stdout),
            _ if !self.object_exists(commit)? => {
                Err(StoreError::Missing(format!("commit {commit}")))
            }
            _ => Err(StoreError::Backend(failure_text(&out))),
        }
    }

    fn read_blobs(&self, blobs: &[String]) -> Result<Vec<Vec<u8>>, StoreError> {
        if let Some(bad) = blobs.iter().find(|b| !valid_oid(b)) {
            return Err(bad_oid(bad));
        }
        let mut all = Vec::with_capacity(blobs.len());
        for chunk in blobs.chunks(BLOB_CHUNK) {
            all.extend(self.read_chunk(chunk)?);
        }
        Ok(all)
    }

    fn is_ancestor(&self, ancestor: &CommitId, of: &CommitId) -> Result<bool, StoreError> {
        for oid in [ancestor, of] {
            if !valid_oid(oid) {
                return Err(bad_oid(oid));
            }
        }
        let out = self.run(&self.job(
            &["merge-base", "--is-ancestor", ancestor, of],
            Vec::new(),
            LOCAL_TIMEOUT_SECS,
            MAX_SMALL_STDOUT,
        ))?;
        match out.end {
            End::Code(0) => Ok(true),
            End::Code(1) => Ok(false),
            _ => {
                for oid in [ancestor, of] {
                    if !self.object_exists(oid)? {
                        return Err(StoreError::Missing(format!("commit {oid}")));
                    }
                }
                Err(StoreError::Backend(failure_text(&out)))
            }
        }
    }

    fn commit_add(
        &mut self,
        name: &str,
        expect: Option<&CommitId>,
        extra_parents: &[CommitId],
        add: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<CommitId, StoreError> {
        if !valid_write_ref(name) {
            return Err(bad_ref(name));
        }
        for oid in expect.into_iter().chain(extra_parents.iter()) {
            if !valid_oid(oid) {
                return Err(bad_oid(oid));
            }
        }
        for (path, _) in add {
            if !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
                || path.is_empty()
                || path.starts_with('/')
                || path.contains("..")
                || path.contains("//")
            {
                return Err(StoreError::Backend(format!(
                    "{:?} is no path of a shard file",
                    cap_text(path, 80).0
                )));
            }
        }
        // The parents: the expected tip first, then the others, each once.
        let mut parents: Vec<&str> = Vec::new();
        for oid in expect.into_iter().chain(extra_parents.iter()) {
            if !parents.contains(&oid.as_str()) {
                parents.push(oid.as_str());
            }
        }
        // Without an expected tip the tree starts empty even when there are parents.
        let start_empty = expect.is_none() && !parents.is_empty();
        let (first, merges) = match parents.split_first() {
            Some((first, rest)) => (Some(*first), rest),
            None => (None, &[][..]),
        };
        self.writes += 1;
        let tmp = format!("{TMP_PREFIX}{}-{}", std::process::id(), self.writes);
        let stream = Import {
            tmp_ref: &tmp,
            name: &self.name,
            email: &self.email,
            time: git_time(self.fixed_time),
            message,
            first_parent: first,
            merges,
            start_empty,
            add,
        }
        .stream();
        let imported = self.run(&self.job(
            &["fast-import", "--quiet", "--done", "--force"],
            stream,
            LOCAL_TIMEOUT_SECS,
            MAX_SMALL_STDOUT,
        ))?;
        let made = if imported.end == End::Code(0) {
            self.ref_tip_raw(&tmp)
        } else {
            // A parent the repository does not have is a missing object, not a broken git.
            for oid in &parents {
                if !self.object_exists(oid)? {
                    return Err(StoreError::Missing(format!("commit {oid}")));
                }
            }
            Err(StoreError::Backend(failure_text(&imported)))
        };
        let result = match made {
            Ok(new) => self.update_ref(name, &new, expect).map(|()| new),
            Err(e) => Err(e),
        };
        // The private ref has done its job, whatever came of it.
        let _ = self.run(&self.job(
            &["update-ref", "-d", &tmp],
            Vec::new(),
            LOCAL_TIMEOUT_SECS,
            MAX_SMALL_STDOUT,
        ));
        result
    }

    fn set_ref(
        &mut self,
        name: &str,
        expect: Option<&CommitId>,
        to: &CommitId,
    ) -> Result<(), StoreError> {
        if !valid_write_ref(name) {
            return Err(bad_ref(name));
        }
        if !valid_oid(to) {
            return Err(bad_oid(to));
        }
        self.update_ref(name, to, expect)
    }

    fn fetch(&mut self, remote: &str) -> Result<Vec<(String, CommitId)>, StoreError> {
        if !valid_remote(remote) {
            return Err(StoreError::Backend(format!(
                "{:?} is no name of a remote",
                cap_text(remote, 80).0
            )));
        }
        let ask = |what: &[&str], timeout: u64| -> Result<CliOutput, StoreError> {
            let mut args: Vec<&str> = STALLED.to_vec();
            args.extend(what);
            let out = self.run(&self.job(&args, Vec::new(), timeout, MAX_SMALL_STDOUT))?;
            if out.end == End::Code(0) {
                Ok(out)
            } else {
                Err(StoreError::Backend(failure_text(&out)))
            }
        };
        // One question says which refs moved, and those are fetched by name in groups: the issues and
        // the people first, then the blocks of the files, last the list that names them. Each group
        // that came is kept, and a file that does not come does not hold up the issues.
        let theirs = ask(&["ls-remote", remote, "refs/azlin/*"], NETWORK_TIMEOUT_SECS)?;
        let have: BTreeMap<String, CommitId> =
            self.list_refs(&format!("{REMOTE_PREFIX}{remote}"))?.into_iter().collect();
        let (mut packs, mut blocks, mut index) = (Vec::new(), Vec::new(), Vec::new());
        for line in String::from_utf8_lossy(&theirs.stdout).lines() {
            let Some((tip, name)) = line.split_once('\t').filter(|(t, n)| valid_oid(t) && valid_ref(n)) else {
                continue;
            };
            let rest = name.strip_prefix(LOCAL_PREFIX).unwrap_or_default();
            let kept = format!("{REMOTE_PREFIX}{remote}/{rest}");
            if have.get(&kept).map(String::as_str) == Some(tip) {
                continue;
            }
            let spec = format!("+{name}:{kept}");
            match name.strip_prefix(FILES_PREFIX) {
                None => packs.push(spec),
                Some("index") => index.push(spec),
                Some(_) => blocks.push(spec),
            }
        }
        let fetch = ["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--no-recurse-submodules", remote];
        let get = |group: &[String], timeout: u64| -> Result<(), StoreError> {
            let group: Vec<&str> = group.iter().map(String::as_str).collect();
            ask(&[&fetch[..], &group].concat(), timeout).map(|_| ())
        };
        for group in packs.chunks(PUSH_CHUNK) {
            get(group, NETWORK_TIMEOUT_SECS)?;
        }
        let files = blocks.chunks(FILES_CHUNK).chain(index.chunks(1));
        let short = files.map(|g| get(g, FILES_TIMEOUT_SECS)).find_map(Result::err);
        self.shortfall = short;
        let kept = format!("{REMOTE_PREFIX}{remote}/");
        let tips = self.list_refs(&kept)?;
        Ok(tips
            .into_iter()
            .filter_map(|(name, tip)| {
                name.strip_prefix(&kept)
                    .map(|rest| (format!("{LOCAL_PREFIX}{rest}"), tip))
            })
            .collect())
    }

    fn shortfall(&mut self) -> Option<StoreError> {
        self.shortfall.take()
    }

    fn push(&mut self, remote: &str, refs: &[String]) -> Result<Vec<String>, StoreError> {
        if !valid_remote(remote) {
            return Err(StoreError::Backend(format!(
                "{:?} is no name of a remote",
                cap_text(remote, 80).0
            )));
        }
        if let Some(bad) = refs.iter().find(|r| !valid_ref(r)) {
            return Err(bad_ref(bad));
        }
        let mut refused = Vec::new();
        // The files last and in small groups, and after them the list that names them, as in `fetch`.
        let (files, packs): (Vec<&String>, Vec<&String>) = refs.iter().partition(|r| r.starts_with(FILES_PREFIX));
        let (index, blocks): (Vec<&String>, Vec<&String>) = files.into_iter().partition(|r| r.ends_with("/index"));
        let groups = packs
            .chunks(PUSH_CHUNK)
            .map(|c| (c, NETWORK_TIMEOUT_SECS))
            .chain(blocks.chunks(FILES_CHUNK).map(|c| (c, FILES_TIMEOUT_SECS)))
            .chain(index.chunks(1).map(|c| (c, FILES_TIMEOUT_SECS)));
        for (chunk, timeout) in groups {
            let specs: Vec<String> = chunk.iter().map(|r| format!("{r}:{r}")).collect();
            let mut args: Vec<&str> = STALLED.to_vec();
            args.extend([
                "push",
                "--porcelain",
                "--no-verify",
                "--no-recurse-submodules",
                remote,
            ]);
            args.extend(specs.iter().map(String::as_str));
            let out = self.run(&self.job(&args, Vec::new(), timeout, MAX_SMALL_STDOUT))?;
            let said = parse_push(&out.stdout)?;
            if out.end != End::Code(0) && said.is_empty() {
                return Err(StoreError::Backend(failure_text(&out)));
            }
            refused.extend(said);
        }
        refused.sort();
        refused.dedup();
        Ok(refused)
    }
}

impl GitRepo {
    /// A ref of the private namespace, read without the check that guards the public ones.
    fn ref_tip_raw(&self, name: &str) -> Result<CommitId, StoreError> {
        let spec = format!("{name}^{{commit}}");
        let out = self.run_ok(&["rev-parse", "--verify", &spec], Vec::new())?;
        let oid = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if valid_oid(&oid) {
            Ok(oid)
        } else {
            Err(bad_oid(&oid))
        }
    }

    /// The contents of `ids`; the ask is halved while the answer is too big to read.
    fn read_chunk(&self, ids: &[String]) -> Result<Vec<Vec<u8>>, StoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stdin = Vec::with_capacity(ids.len() * 41);
        for id in ids {
            stdin.extend_from_slice(id.as_bytes());
            stdin.push(b'\n');
        }
        let job = self.job(
            &["cat-file", "--batch"],
            stdin,
            LOCAL_TIMEOUT_SECS,
            MAX_BLOB_STDOUT,
        );
        let out = self.spawn(&job)?;
        if out.end == End::TooMuch {
            if let Some((a, b)) = (ids.len() > 1).then(|| ids.split_at(ids.len() / 2)) {
                let mut first = self.read_chunk(a)?;
                first.extend(self.read_chunk(b)?);
                return Ok(first);
            }
            return Err(StoreError::Backend(String::from(
                "one blob is bigger than this build reads",
            )));
        }
        if out.end != End::Code(0) {
            return Err(StoreError::Backend(failure_text(&out)));
        }
        parse_batch(&out.stdout, ids)
    }
}

#[cfg(test)]
#[path = "gitrepo_test.rs"]
mod gitrepo_test;
