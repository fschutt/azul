//! The files of an action that a workflow names (`uses: owner/repository/folder@v4`).
//!
//! An action is foreign code, so it is taken at one commit. A name that can move (a tag, a branch) is asked for once in a run, the commit
//! is shown and noted, and every job of the run takes that commit. A tag that names another commit than the last time is held until a person
//! approves the new one (`action_tags.rs`). git fetches the commit without its history: a git object is named by its
//! digest, so the files are the ones that the commit names. They are kept as one tar file under the SHA-384 of its bytes, and the digest
//! is checked at every use. Nothing of an action runs here: its files are read, and unpacked into the folder of a job.
//!
//! The login of the person is not used, so an action of a private repository is refused by GitHub.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

use azul_crypto::hash::{HashAlg, Hasher};

use crate::{
    action_tags, file_worker::Worker, fsio, git,
    safe_tar,
    system::{self, Ended},
};

/// The most bytes of the files of one action, and the most files.
const MOST_BYTES: u64 = 512 << 20;
const MOST_ENTRIES: usize = 60_000;
/// A larger `action.yml` is refused before it is read.
pub const LARGEST_META: u64 = 1 << 20;
/// The most bytes of all the actions that are kept: the ones used longest ago go first.
const MOST_KEPT: u64 = 4 << 30;
/// The most time of one git command.
const LIMIT: Duration = Duration::from_secs(300);
const LONGEST_NAME: usize = 100;
const LONGEST_REF: usize = 200;
/// A run notes no more actions than this.
const MOST_NOTED: usize = 2_000;

/// An action as a workflow names it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Named {
    /// `owner/name`
    pub repository: String,
    /// The folder of the action in the repository; empty for the top one.
    pub path: String,
    /// A tag, a branch or a commit.
    pub reference: String,
}

fn name_fits(part: &str) -> bool {
    !part.is_empty() && part.len() <= LONGEST_NAME && !part.starts_with(['.', '-']) && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

pub fn is_commit(reference: &str) -> bool {
    reference.len() == 40 && reference.bytes().all(|b| b.is_ascii_hexdigit())
}

fn hex(digest: &[u8]) -> String {
    azul_crypto::vectors::encode_hex(digest)
}

impl Named {
    /// Reads `owner/name/folder` and what stands behind its `@`.
    pub fn parse(action: &str, version: &str) -> Result<Named, String> {
        let mut parts = action.splitn(3, '/');
        let (owner, name, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let refused = |why: &str| Err(format!("the action {:?} is not taken: {why}", crate::textfmt::cut(action, 120)));
        if !name_fits(owner) || !name_fits(name) {
            return refused("an action of GitHub is named owner/repository@version");
        }
        if !path.is_empty() && !path.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && !part.chars().any(char::is_control)) {
            return refused("its folder is not a folder below the repository");
        }
        if version.is_empty() {
            return refused("it names no version (@v4, or the commit)");
        }
        let fits = version.len() <= LONGEST_REF && !version.starts_with('-') && crate::ci_watch::ref_name_is_fine(version);
        if !fits {
            return refused("its version is no name of a tag, a branch or a commit");
        }
        if (7..40).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_hexdigit()) && version.bytes().any(|b| b.is_ascii_digit()) && version.bytes().any(|b| b.is_ascii_alphabetic()) {
            return refused("its version looks like a shortened commit: name all 40 letters");
        }
        Ok(Named { repository: format!("{owner}/{name}"), path: path.to_string(), reference: version.to_string() })
    }

    /// Whether the version is one commit and not a name that can move.
    pub fn is_pinned(&self) -> bool {
        is_commit(&self.reference)
    }

    /// `owner/name/folder`
    pub fn action(&self) -> String {
        if self.path.is_empty() {
            self.repository.clone()
        } else {
            format!("{}/{}", self.repository, self.path)
        }
    }

    pub fn text(&self) -> String {
        format!("{}@{}", self.action(), self.reference)
    }
}

/// What a name of an action stands for now, with its commit.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Points {
    /// A tag stays where it is, unless its owner, or whoever took his account, moves it.
    Tag(String),
    /// A branch moves with every commit.
    Branch(String),
}

impl Points {
    pub fn commit(&self) -> &str {
        match self {
            Points::Tag(commit) | Points::Branch(commit) => commit,
        }
    }
}

/// Where the files of actions come from.
pub trait Source {
    /// What a tag or a branch names now.
    fn commit_of(&self, repository: &str, reference: &str) -> Result<Points, String>;
    /// Writes the files of the commit as a tar file.
    fn files(&self, repository: &str, commit: &str, to: &Path) -> Result<(), String>;
}

/// The public repositories of GitHub, asked with git and without a login.
pub struct GitHub {
    /// `https://github.com`
    pub server: String,
}

impl GitHub {
    pub fn public() -> GitHub {
        GitHub { server: "https://github.com".to_string() }
    }

    fn address(&self, repository: &str) -> String {
        format!("{}/{repository}", self.server)
    }
}

/// Runs a git of `git.rs`, held to files not larger than the files of an action may be: a hostile repository does not fill the disk. What it printed on
/// its standard output, which goes into a file of `folder`.
fn run(folder: &Path, command: Command) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("git: {e}");
    let (out, errors) = (folder.join("git.out"), folder.join("git.err"));
    let mut command = git::held(command, MOST_BYTES);
    command.stdout(fs::File::create(&out).map_err(failed)?).stderr(fs::File::create(&errors).map_err(failed)?);
    let ended = system::run_limited_how(&mut command, LIMIT, Duration::from_secs(5)).map_err(failed)?;
    let read = |file: &Path| fsio::read_capped(file, 4 << 20).map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string()).unwrap_or_default();
    match ended {
        Ended::Code(0) => Ok(read(&out)),
        Ended::Limit => Err(format!("git did not end in {} s", LIMIT.as_secs())),
        Ended::Signal(number) => Err(format!("git was ended by {} (a repository of more than {} MiB is not taken)", system::signal_text(number), MOST_BYTES >> 20)),
        _ => Err(read(&errors).lines().last().unwrap_or("git failed and printed nothing").to_string()),
    }
}

/// The commit in the answer of `git ls-remote`: a tag goes before a branch of the same name, and a signed tag means the commit it names.
fn commit_in(answer: &str, reference: &str) -> Option<Points> {
    let of = |name: &String| {
        let commit = answer.lines().filter_map(|line| line.split_once('\t')).find(|(_, there)| there == name).map(|(commit, _)| commit.to_string())?;
        Some(if name.starts_with("refs/heads/") { Points::Branch(commit) } else { Points::Tag(commit) })
    };
    let names = if reference.starts_with("refs/") {
        vec![format!("{reference}^{{}}"), reference.to_string()]
    } else {
        vec![format!("refs/tags/{reference}^{{}}"), format!("refs/tags/{reference}"), format!("refs/heads/{reference}")]
    };
    names.iter().find_map(of).filter(|points| is_commit(points.commit()))
}

/// A folder of this use alone, taken away at its end.
struct Bench(PathBuf);

impl Bench {
    fn new() -> Result<Bench, String> {
        let folder = std::env::temp_dir().join(format!("azci-action-{}-{}", std::process::id(), crate::clock::now_ns()));
        fs::create_dir(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
        Ok(Bench(folder))
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Source for GitHub {
    fn commit_of(&self, repository: &str, reference: &str) -> Result<Points, String> {
        let bench = Bench::new()?;
        let patterns = if reference.starts_with("refs/") {
            vec![reference.to_string(), format!("{reference}^{{}}")]
        } else {
            vec![format!("refs/tags/{reference}"), format!("refs/tags/{reference}^{{}}"), format!("refs/heads/{reference}")]
        };
        let (source, nowhere) = (git::Source::public(&self.address(repository))?, git::Nowhere::new()?);
        let mut ask = nowhere.command(&source);
        ask.args(["ls-remote", "--", &source.address()]).args(&patterns);
        let answer = run(&bench.0, ask)?;
        commit_in(&answer, reference).ok_or_else(|| format!("it has no tag and no branch {reference}"))
    }

    fn files(&self, repository: &str, commit: &str, to: &Path) -> Result<(), String> {
        let bench = Bench::new()?;
        let folder = bench.0.join("store.git");
        fs::create_dir(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
        git::init(&folder, git::Made::Bare, git::Format::of(commit))?;
        let source = git::Source::public(&self.address(repository))?;
        let mut fetch = git::own_from(&folder, None, &source);
        fetch.args(["-c", "fetch.fsckObjects=true", "-c", "fetch.fsck.zeroPaddedFilemode=ignore"]).args(git::FETCH).args(["--no-tags", "--depth=1", "--", &source.address(), commit]);
        run(&bench.0, fetch)?;
        let own = |words: &[&str]| {
            let mut command = git::own(&folder, None);
            command.args(words);
            run(&bench.0, command)
        };
        let there = own(&["rev-parse", "FETCH_HEAD^{commit}"])?;
        if there != commit {
            return Err(format!("the server gave the commit {there}"));
        }
        // git begins in the folder of the repository, where a way that is no whole one leads elsewhere
        let to = std::path::absolute(to).map_err(|e| fsio::io_error(to, &e))?;
        let file = to.to_str().ok_or("the folder of the store is not UTF-8")?;
        own(&["-c", "tar.umask=0022", "archive", "--format=tar", "-o", file, commit]).map(|_| ())
    }
}

/// The actions this machine keeps, and the note of what a run took.
pub struct Shelf<'a> {
    /// `<store>/actions`
    pub root: PathBuf,
    pub source: &'a dyn Source,
    /// The file of the run that names the commit of every action it uses.
    pub record: Option<PathBuf>,
    /// How long a tag is taken for the commit that it named last. `None`: it is asked for.
    pub names_hold: Option<Duration>,
}

/// An action at one commit, kept on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub named: Named,
    pub commit: String,
    /// The SHA-384 of the tar file.
    pub digest: String,
    file: PathBuf,
}

impl Shelf<'_> {
    fn file_of(&self, digest: &str) -> PathBuf {
        self.root.join("files").join(format!("sha384-{digest}.tar"))
    }

    fn note_of(&self, repository: &str, commit: &str) -> PathBuf {
        self.root.join("commits").join(format!("{}-{commit}", repository.to_ascii_lowercase().replace('/', "__")))
    }

    /// The commit that a name means in this run. The first job that asks decides it for the others.
    pub fn commit_of(&self, named: &Named) -> Result<String, String> {
        if named.is_pinned() {
            return Ok(named.reference.to_ascii_lowercase());
        }
        let ask = || self.ask(named);
        let Some(record) = &self.record else { return ask() };
        fsio::locked(record, || {
            let text = if record.exists() { fsio::read_text_capped(record, 4 << 20)? } else { String::new() };
            let key = format!("{}@{}", named.repository, named.reference);
            if let Some(commit) = text.lines().filter_map(|line| line.split_once(' ')).find(|(name, _)| *name == key).map(|(_, commit)| commit.to_string()) {
                return Ok(commit);
            }
            let commit = ask()?;
            if text.lines().count() < MOST_NOTED {
                fsio::write_whole(record, format!("{text}{key} {commit}\n"))?;
            }
            Ok(commit)
        })
    }

    /// Asks for the commit of a name, and notes the answer for the checks of the next hours.
    fn ask(&self, named: &Named) -> Result<String, String> {
        let note = self.root.join("names").join(format!("{}@{}", named.repository.replace('/', "__"), named.reference.replace('/', "__")));
        if let Some(hold) = self.names_hold {
            let age = fs::metadata(&note).and_then(|meta| meta.modified()).ok().and_then(|at| at.elapsed().ok());
            let known = age.filter(|age| *age < hold).and_then(|_| fsio::read_text_capped(&note, 1024).ok()).map(|text| text.trim().to_string());
            if let Some(commit) = known.filter(|commit| is_commit(commit)) {
                return Ok(commit);
            }
        }
        let commit = self.source.commit_of(&named.repository, &named.reference).and_then(|now| action_tags::take(&self.root, named, &now)).map_err(|why| format!("{}: {why}", named.text()))?;
        if crate::private::make_folder(&self.root.join("names")).is_ok() {
            let _ = fsio::write_whole(&note, &commit);
        }
        Ok(commit)
    }

    /// The action at its commit: from this machine when it is there whole, else fetched.
    pub fn fetch(&self, named: &Named) -> Result<Kept, String> {
        let commit = self.commit_of(named)?;
        let note = self.note_of(&named.repository, &commit);
        if let Ok(digest) = fsio::read_text_capped(&note, 1024) {
            let file = self.file_of(digest.trim());
            if digest_of(&file).is_ok_and(|there| there == digest.trim()) {
                touch(&file);
                return Ok(Kept { named: named.clone(), commit, digest: digest.trim().to_string(), file });
            }
        }
        for folder in [&self.root.join("files"), &self.root.join("commits")] {
            crate::private::make_folder(folder).map_err(|e| fsio::io_error(folder, &e))?;
        }
        let part = self.root.join("files").join(format!(".{}-{}.part", std::process::id(), crate::clock::now_ns()));
        let made = self.source.files(&named.repository, &commit, &part).and_then(|()| digest_of(&part)).and_then(|digest| {
            let file = self.file_of(&digest);
            fs::rename(&part, &file).map_err(|e| fsio::io_error(&file, &e))?;
            fsio::write_whole(&note, &digest)?;
            Ok(Kept { named: named.clone(), commit: commit.clone(), digest, file })
        });
        let _ = fs::remove_file(&part);
        self.trim(MOST_KEPT);
        made.map_err(|why| format!("{} at {commit}: {why}", named.text()))
    }

    /// Takes the files that were used longest ago away until not more than `most` bytes are kept. How many went.
    pub fn trim(&self, most: u64) -> usize {
        let mut files: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(self.root.join("files"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
                Some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len(), entry.path()))
            })
            .collect();
        files.sort();
        let mut total: u64 = files.iter().map(|(_, bytes, _)| bytes).sum();
        let mut gone = 0;
        for (_, bytes, path) in files {
            if total <= most {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(bytes);
                gone += 1;
            }
        }
        gone
    }
}

fn touch(file: &Path) {
    if let Ok(file) = fs::OpenOptions::new().append(true).open(file) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn digest_of(file: &Path) -> Result<String, String> {
    let failed = |e: std::io::Error| fsio::io_error(file, &e);
    let mut from = fs::File::open(file).map_err(failed)?;
    let mut hasher = Hasher::new(HashAlg::Sha384);
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        match from.read(&mut buffer).map_err(failed)? {
            0 => break,
            got => hasher.update(&buffer[..got]),
        }
    }
    Ok(hex(&hasher.finalize().bytes))
}

impl Kept {
    /// The first twelve letters of the commit, for a line.
    pub fn short(&self) -> &str {
        crate::textfmt::id12(&self.commit)
    }

    /// One file of the action as text: `None` when the action does not have it. The path is below the folder of the action.
    pub fn text_of(&self, name: &str, most: u64) -> Result<Option<String>, String> {
        self.file_at(&if self.named.path.is_empty() { name.to_string() } else { format!("{}/{name}", self.named.path) }, most)
    }

    /// One file of the repository of the action as text, by its path from the top.
    pub fn file_at(&self, wanted: &str, most: u64) -> Result<Option<String>, String> {
        let name = wanted.rsplit('/').next().unwrap_or(wanted);
        let failed = |e: std::io::Error| format!("{}: its files are damaged: {e}", self.named.text());
        let file = fs::File::open(&self.file).map_err(failed)?;
        let mut archive = tar::Archive::new(std::io::BufReader::new(file));
        for entry in archive.entries().map_err(failed)? {
            let entry = entry.map_err(failed)?;
            if entry.header().entry_type() != tar::EntryType::Regular || *entry.path_bytes() != *wanted.as_bytes() {
                continue;
            }
            if entry.size() > most {
                return Err(format!("{}: its {name} is larger than {} KiB", self.named.text(), most >> 10));
            }
            let mut text = String::new();
            entry.take(most).read_to_string(&mut text).map_err(|_| format!("{}: its {name} is not text (UTF-8)", self.named.text()))?;
            return Ok(Some(text));
        }
        Ok(None)
    }

    /// The `action.yml` (or `action.yaml`) of the action.
    pub fn meta_text(&self) -> Result<String, String> {
        for name in ["action.yml", "action.yaml"] {
            if let Some(text) = self.text_of(name, LARGEST_META)? {
                return Ok(text);
            }
        }
        if self.text_of("Dockerfile", LARGEST_META)?.is_some() {
            return Err(format!("{}: it is a Dockerfile: a Docker action", self.named.text()));
        }
        Err(format!("{}: there is no action.yml at {}", self.named.text(), self.short()))
    }

    /// Unpacks the whole repository of the action into the empty folder `to`, after the digest was checked again.
    pub fn unpack(&self, worker: Worker, to: &Path) -> Result<(), String> {
        let wrong = |why: String| format!("{}: {why}", self.named.text());
        if digest_of(&self.file)? != self.digest {
            return Err(wrong("the kept files changed since they were fetched".to_string()));
        }
        let file = fs::File::open(&self.file).map_err(|e| wrong(e.to_string()))?;
        worker.unpack(file, to, 0o077, safe_tar::Limits { entries: MOST_ENTRIES, bytes: MOST_BYTES }, safe_tar::Rule::Files).map(|_| ()).map_err(wrong)
    }
}

/// The file in which the jobs of one run note the commit of each action: beside the file that `azci run` names for the code of the job.
/// `None` for a job that is started alone.
pub fn record_of_run(code_file: Option<&Path>) -> Option<PathBuf> {
    code_file.and_then(Path::parent).map(|folder| folder.join("actions.txt"))
}

#[cfg(test)]
#[path = "action_fetch_test.rs"]
mod tests;
