//! The committed copy of a file (ARCH29 C3a; SCHEMA-MONEY2-26): a gate never reads a register or a
//! table that another lane has half-edited in the shared tree. `authority_gate_tests` read the
//! working tree's register and was red on a clean checkout; a recount that reads a neighbour's
//! uncommitted hunk fits its count to a tree nobody commits (OC-11).
//!
//! [`lookup`] answers with the file as the last commit holds it (`git show HEAD:<path>`, read with
//! the plumbing `git cat-file blob`, which applies no filter and opens no pager). Three documented
//! cases read the file on disk instead, and say so in [`Source`]:
//!
//! - the tree is not a git work tree, or there is no `git` program (a source archive, a container
//!   that mounts the files without their `.git`): the committed copy does not exist there, and the
//!   file on disk is the only copy. "Not a work tree" is what git SAYS (`LC_ALL=C`, exit 128 and
//!   `fatal: not a git repository (or any ...`, or the answer `false`), never what a failure looks
//!   like from here: a repository the user does not own ("detected dubious ownership", the colima
//!   and Docker runs of the Linux tests mount one), a `.git` file that names nothing, a directory
//!   that cannot be entered, a git that was killed are [`Lookup::Failed`];
//! - the repository has no commit yet;
//! - the file is not in the last commit (a table that is new in this commit): the file on disk is
//!   the new one.
//!
//! Anything else that goes wrong (git does not answer in time, prints too much, the committed file
//! is not UTF-8) is [`Lookup::Failed`], never an absent file: a failed read is not an absent value.
//!
//! [`changed`] is the other half: which of a list of files differ from the last commit (modified,
//! staged, deleted, renamed or untracked), for the writers of baselines, which record committed
//! code only.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// A git call is polled this often ...
const GIT_POLL: Duration = Duration::from_millis(20);
/// ... this many times (30 s), then killed.
const GIT_POLLS: u32 = 1_500;
/// What a git call may print that is kept; more is a failure. A baseline, a register or the status
/// of a checkout is far below it.
const GIT_OUTPUT_LIMIT: usize = 16 * 1024 * 1024;

/// Where the text of a file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The last commit's copy.
    Head,
    /// The file on disk: no committed copy exists (see the module's three cases).
    WorkTree,
}

/// A file's text and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    pub text: String,
    pub source: Source,
}

/// What [`lookup`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    Found(Committed),
    /// Neither the last commit nor the disk has the file.
    Missing,
    /// The file could not be read: why.
    Failed(String),
}

impl Lookup {
    /// The file, or why a gate that needs it cannot go on: a file that is missing and one that
    /// failed to read are both errors here, each with its own words.
    pub fn required(self, rel: &str) -> Result<Committed, String> {
        match self {
            Lookup::Found(c) => Ok(c),
            Lookup::Missing => Err(format!("{rel}: not in the last commit and not on disk")),
            Lookup::Failed(why) => Err(why),
        }
    }
}

/// What a git program said.
struct Said {
    success: bool,
    /// The exit status, when the program exited (not when a signal ended it).
    exit: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

/// Why a git call gave no answer.
enum Gone {
    /// There is no `git` program to run.
    NoGit,
    /// It ran and did not answer: why.
    Failed(String),
}

impl Gone {
    fn text(self) -> String {
        match self {
            Gone::NoGit => "there is no `git` program".to_string(),
            Gone::Failed(why) => why,
        }
    }
}

/// The bytes of a pipe, at most [`GIT_OUTPUT_LIMIT`]; the rest is read and dropped so the program
/// never blocks on a full pipe.
fn drain<R: Read>(pipe: Option<R>) -> Result<Vec<u8>, String> {
    let Some(pipe) = pipe else {
        return Err("no pipe to read".to_string());
    };
    let mut limited = pipe.take(GIT_OUTPUT_LIMIT as u64 + 1);
    let mut kept = Vec::new();
    limited
        .read_to_end(&mut kept)
        .map_err(|e| format!("reading its output: {e}"))?;
    if kept.len() > GIT_OUTPUT_LIMIT {
        let mut rest = limited.into_inner();
        std::io::copy(&mut rest, &mut std::io::sink())
            .map_err(|e| format!("reading its output: {e}"))?;
        return Err(format!("it printed more than {GIT_OUTPUT_LIMIT} bytes"));
    }
    Ok(kept)
}

/// Kills a child and reaps it; what went wrong doing so, for the error that follows.
fn stop(child: &mut Child) -> String {
    let mut said = String::new();
    if let Err(e) = child.kill() {
        said.push_str(&format!(" (kill: {e})"));
    }
    if let Err(e) = child.wait() {
        said.push_str(&format!(" (wait: {e})"));
    }
    said
}

fn reader(
    handle: std::thread::JoinHandle<Result<Vec<u8>, String>>,
    named: &str,
) -> Result<Vec<u8>, Gone> {
    match handle.join() {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(why)) => Err(Gone::Failed(format!("{named}: {why}"))),
        Err(_) => Err(Gone::Failed(format!("{named}: its reader thread panicked"))),
    }
}

/// What git says for a directory that no repository holds, read with `LC_ALL=C` (exit 128): for a
/// tree with no `.git` above it ("... (or any of the parent directories): .git") and for one that
/// ends at a mount point ("... (or any parent up to mount point /x)"). A `.git` file that names
/// nothing ("fatal: not a git repository: /x"), a dubious owner ("fatal: detected dubious
/// ownership") and a directory that cannot be entered ("fatal: cannot change to") say other things.
const NO_REPOSITORY: &str = "fatal: not a git repository (or any";

// The environment a test adds to the git calls of its own thread: how it makes git see a
// repository the test user does not own (`GIT_TEST_ASSUME_DIFFERENT_OWNER`) without touching the
// environment of the other tests that run beside it. (A plain comment: rustc warns about a doc
// comment on a macro invocation.)
#[cfg(test)]
thread_local! {
    static TEST_ENV: std::cell::RefCell<Vec<(&'static str, &'static str)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// `git -C <root> <args>`, bounded: [`GIT_POLLS`] polls of [`GIT_POLL`] and [`GIT_OUTPUT_LIMIT`]
/// bytes of output, in the language of `LC_ALL=C` (the words of [`NO_REPOSITORY`] are English). The
/// repository is the one at `root`: a `GIT_DIR`, `GIT_WORK_TREE` or `GIT_INDEX_FILE` of the caller
/// (a hook, a rebase) is not inherited.
fn git(root: &Path, args: &[&str]) -> Result<Said, Gone> {
    let named = format!("git -C {} {}", root.display(), args.join(" "));
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(test)]
    TEST_ENV.with(|vars| {
        for (name, value) in vars.borrow().iter() {
            command.env(name, value);
        }
    });
    let spawned = command.spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Gone::NoGit),
        Err(e) => return Err(Gone::Failed(format!("{named}: {e}"))),
    };
    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();
    let out = std::thread::spawn(move || drain(out_pipe));
    let err = std::thread::spawn(move || drain(err_pipe));
    let mut finished = None;
    for _ in 0..GIT_POLLS {
        match child.try_wait() {
            Ok(Some(status)) => {
                finished = Some(status);
                break;
            }
            Ok(None) => std::thread::sleep(GIT_POLL),
            Err(e) => {
                let more = stop(&mut child);
                return Err(Gone::Failed(format!("{named}: {e}{more}")));
            }
        }
    }
    let Some(status) = finished else {
        let more = stop(&mut child);
        return Err(Gone::Failed(format!(
            "{named}: no answer in {} polls of {GIT_POLL:?}, killed{more}",
            GIT_POLLS
        )));
    };
    let stdout = reader(out, &named)?;
    let stderr = reader(err, &named)?;
    Ok(Said {
        success: status.success(),
        exit: status.code(),
        stdout,
        stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
    })
}

/// A short line of ASCII output (`true`, a prefix, an object name), trimmed.
fn line_of(said: &Said) -> String {
    String::from_utf8_lossy(&said.stdout).trim().to_string()
}

/// What `git rev-parse --is-inside-work-tree` said, as a decision: `true` (inside), `false` (git
/// answers that it is not: the `.git` directory itself, a bare repository), or exit 128 with the
/// words of [`NO_REPOSITORY`] (no repository holds the directory). Anything else is a failure of
/// the question, not an answer to it: a repository the user does not own, a `.git` file that names
/// nothing, a directory that cannot be entered, a git that a signal ended, an answer that is none.
fn work_tree_of(said: &Said) -> Result<bool, String> {
    if said.success {
        return match line_of(said).as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            other => Err(format!(
                "git rev-parse --is-inside-work-tree answered {other:?}, which is neither true nor false"
            )),
        };
    }
    if said.exit == Some(128) && said.stderr.starts_with(NO_REPOSITORY) {
        return Ok(false);
    }
    Err(format!(
        "git rev-parse --is-inside-work-tree: exit {:?}: {}",
        said.exit, said.stderr
    ))
}

/// Whether `root` is inside a git work tree. No git program, or a git that says no repository
/// holds it ([`work_tree_of`]): no. Any other failure of the question, or a git that does not
/// answer: an error (it cannot be told).
fn in_work_tree(root: &Path) -> Result<bool, String> {
    match git(root, &["rev-parse", "--is-inside-work-tree"]) {
        Ok(said) => work_tree_of(&said),
        // policy: no git program is the documented fallback to the file on disk (module docs)
        Err(Gone::NoGit) => Ok(false),
        Err(Gone::Failed(why)) => Err(why),
    }
}

/// Whether `spec` names an object (`HEAD`, `HEAD:./path`): `git rev-parse --verify --quiet`
/// exits 0 for one, 1 for none, and anything else is a failure.
fn exists(root: &Path, spec: &str) -> Result<bool, String> {
    let said = git(root, &["rev-parse", "--verify", "--quiet", spec]).map_err(Gone::text)?;
    match said.exit {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        other => Err(format!(
            "git rev-parse --verify {spec}: exit {other:?}: {}",
            said.stderr
        )),
    }
}

/// The file on disk, for the cases where no committed copy exists.
fn from_disk(root: &Path, rel: &str) -> Lookup {
    let path = root.join(rel);
    match std::fs::read_to_string(&path) {
        Ok(text) => Lookup::Found(Committed {
            text,
            source: Source::WorkTree,
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Lookup::Missing,
        Err(e) => Lookup::Failed(format!("{}: {e}", path.display())),
    }
}

/// The text of `rel` (a path from `root`, `/`-separated) as the last commit of the repository at
/// `root` holds it; the file on disk in the three cases of the module's documentation.
pub fn lookup_in(root: &Path, rel: &str) -> Lookup {
    match in_work_tree(root) {
        Ok(true) => {}
        Ok(false) => return from_disk(root, rel),
        Err(why) => return Lookup::Failed(why),
    }
    match exists(root, "HEAD") {
        Ok(true) => {}
        Ok(false) => return from_disk(root, rel),
        Err(why) => return Lookup::Failed(why),
    }
    let spec = format!("HEAD:./{rel}");
    match exists(root, &spec) {
        Ok(true) => {}
        Ok(false) => return from_disk(root, rel),
        Err(why) => return Lookup::Failed(why),
    }
    let said = match git(root, &["cat-file", "blob", &spec]) {
        Ok(said) => said,
        Err(gone) => return Lookup::Failed(gone.text()),
    };
    if !said.success {
        return Lookup::Failed(format!("git cat-file blob {spec}: {}", said.stderr));
    }
    match String::from_utf8(said.stdout) {
        Ok(text) => Lookup::Found(Committed {
            text,
            source: Source::Head,
        }),
        Err(_) => Lookup::Failed(format!("{rel}: the committed file is not UTF-8")),
    }
}

/// [`lookup_in`] in the repository's root ([`super::super::repo`]).
pub fn lookup(rel: &str) -> Lookup {
    lookup_in(&super::super::repo(), rel)
}

/// The committed text of `rel` from the repository's root, or why it cannot be had: what a gate
/// that reads a register or a table calls.
pub fn read(rel: &str) -> Result<Committed, String> {
    lookup(rel).required(rel)
}

/// Which of `rels` (paths from `root`) differ from the last commit of the repository at `root`:
/// modified, staged, deleted, renamed (both names) or untracked (a new directory counts for every
/// file under it). `Err` when that cannot be told: no work tree, no git, git did not answer.
pub fn changed(root: &Path, rels: &[String]) -> Result<Vec<String>, String> {
    if !in_work_tree(root)? {
        return Err(format!(
            "{} is no git work tree, so nothing can be compared with a last commit",
            root.display()
        ));
    }
    let prefix = {
        let said = git(root, &["rev-parse", "--show-prefix"]).map_err(Gone::text)?;
        if !said.success {
            return Err(format!("git rev-parse --show-prefix: {}", said.stderr));
        }
        line_of(&said)
    };
    let said = git(
        root,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
        ],
    )
    .map_err(Gone::text)?;
    if !said.success {
        return Err(format!("git status: {}", said.stderr));
    }
    let listing = String::from_utf8(said.stdout)
        .map_err(|_| "git status: a path that is not UTF-8".to_string())?;
    // paths from the repository's top, as git prints them
    let mut files = BTreeSet::new();
    let mut dirs = Vec::new();
    let mut entries = listing.split('\0').filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        let (Some(state), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            return Err(format!(
                "git status: an entry that is no `XY path`: {entry:?}"
            ));
        };
        if state.contains(['R', 'C']) {
            // a rename or a copy lists its source as the next entry
            if let Some(from) = entries.next() {
                files.insert(from.to_string());
            }
        }
        match path.strip_suffix('/') {
            Some(dir) => dirs.push(format!("{dir}/")),
            None => {
                files.insert(path.to_string());
            }
        }
    }
    let mut out = Vec::new();
    for rel in rels {
        let full = format!("{prefix}{rel}");
        if files.contains(&full) || dirs.iter().any(|d| full.starts_with(d.as_str())) {
            out.push(rel.clone());
        }
    }
    Ok(out)
}

/// A scratch git repository for the tests of the kit: a directory of this run, removed at the end.
#[cfg(test)]
pub(crate) mod scratch {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    pub struct Repo {
        pub root: PathBuf,
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            // a directory of this run under the temp dir: nothing else holds it
            if let Err(e) = std::fs::remove_dir_all(&self.root) {
                eprintln!("{}: {e}", self.root.display());
            }
        }
    }

    impl Repo {
        /// An empty directory of its own, no repository in it.
        pub fn plain(label: &str) -> Repo {
            let n = NEXT.fetch_add(1, Ordering::SeqCst);
            let root = std::env::temp_dir()
                .join(format!("azlin-gatekit-{label}-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&root).expect("a scratch directory");
            Repo { root }
        }

        /// A repository with no commit.
        pub fn new(label: &str) -> Repo {
            let repo = Repo::plain(label);
            repo.git(&["init", "-q"]);
            repo
        }

        pub fn write(&self, rel: &str, text: &str) {
            let path = self.root.join(rel);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).expect("a directory");
            }
            std::fs::write(&path, text).expect("a file");
        }

        /// `git <args>` here with a fixed identity and no signing, or the panic of its failure.
        pub fn git(&self, args: &[&str]) -> String {
            run(&self.root, args)
        }

        pub fn commit_all(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", message]);
        }
    }

    pub fn run(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::scratch::Repo;
    use super::*;

    fn found(l: Lookup) -> Committed {
        match l {
            Lookup::Found(c) => c,
            other => panic!("expected a file, got {other:?}"),
        }
    }

    #[test]
    fn the_committed_copy_wins_over_an_edit_nobody_committed() {
        let repo = Repo::new("head");
        repo.write("table.tsv", "committed\n");
        repo.commit_all("a table");
        repo.write("table.tsv", "somebody's half edit\n");
        let got = found(lookup_in(&repo.root, "table.tsv"));
        assert_eq!(got.text, "committed\n");
        assert_eq!(got.source, Source::Head);
    }

    #[test]
    fn a_file_that_is_new_in_this_commit_is_read_from_disk_and_says_so() {
        let repo = Repo::new("new");
        repo.write("old.txt", "x\n");
        repo.commit_all("first");
        repo.write("gates/new.baseline.tsv", "fresh\n");
        let got = found(lookup_in(&repo.root, "gates/new.baseline.tsv"));
        assert_eq!(got.text, "fresh\n");
        assert_eq!(got.source, Source::WorkTree);
    }

    #[test]
    fn a_file_in_a_subdirectory_is_found_by_its_path_from_the_root() {
        let repo = Repo::new("sub");
        repo.write("iso/gates/a.baseline.tsv", "deep\n");
        repo.commit_all("deep");
        repo.write("iso/gates/a.baseline.tsv", "edited\n");
        let got = found(lookup_in(&repo.root, "iso/gates/a.baseline.tsv"));
        assert_eq!((got.text.as_str(), got.source), ("deep\n", Source::Head));
        // the root of the lookup is a subdirectory: its own paths still resolve
        let got = found(lookup_in(&repo.root.join("iso"), "gates/a.baseline.tsv"));
        assert_eq!((got.text.as_str(), got.source), ("deep\n", Source::Head));
    }

    #[test]
    fn a_tree_that_is_no_repository_reads_the_file_on_disk() {
        let dir = Repo::plain("plain");
        dir.write("table.tsv", "only copy\n");
        let got = found(lookup_in(&dir.root, "table.tsv"));
        assert_eq!(got.text, "only copy\n");
        assert_eq!(got.source, Source::WorkTree);
    }

    #[test]
    fn a_repository_without_a_commit_reads_the_file_on_disk() {
        let repo = Repo::new("unborn");
        repo.write("table.tsv", "no commit yet\n");
        let got = found(lookup_in(&repo.root, "table.tsv"));
        assert_eq!(got.source, Source::WorkTree);
    }

    #[test]
    fn a_file_that_is_nowhere_is_missing_and_required_says_so() {
        let repo = Repo::new("missing");
        repo.write("a.txt", "x\n");
        repo.commit_all("first");
        assert_eq!(lookup_in(&repo.root, "gone.tsv"), Lookup::Missing);
        let err = lookup_in(&repo.root, "gone.tsv")
            .required("gone.tsv")
            .unwrap_err();
        assert!(
            err.contains("not in the last commit and not on disk"),
            "{err}"
        );
    }

    #[test]
    fn a_committed_file_that_is_not_utf8_fails_it_is_not_absent() {
        let repo = Repo::new("bytes");
        std::fs::write(repo.root.join("blob.bin"), [0xff, 0xfe, 0x00]).unwrap();
        repo.commit_all("a blob");
        match lookup_in(&repo.root, "blob.bin") {
            Lookup::Failed(why) => assert!(why.contains("not UTF-8"), "{why}"),
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn changed_lists_modified_untracked_deleted_and_renamed_files_and_not_clean_ones() {
        let repo = Repo::new("changed");
        for f in ["clean.rs", "edited.rs", "deleted.rs", "moved.rs"] {
            repo.write(f, "x\n");
        }
        repo.commit_all("four files");
        repo.write("edited.rs", "y\n");
        repo.write("untracked.rs", "z\n");
        repo.write("newdir/inside.rs", "z\n");
        std::fs::remove_file(repo.root.join("deleted.rs")).unwrap();
        repo.git(&["mv", "moved.rs", "renamed.rs"]);
        let rels: Vec<String> = [
            "clean.rs",
            "edited.rs",
            "deleted.rs",
            "moved.rs",
            "renamed.rs",
            "untracked.rs",
            "newdir/inside.rs",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let got = changed(&repo.root, &rels).unwrap();
        let want: Vec<String> = [
            "edited.rs",
            "deleted.rs",
            "moved.rs",
            "renamed.rs",
            "untracked.rs",
            "newdir/inside.rs",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn changed_of_a_clean_tree_is_empty_and_paths_count_from_the_root_given() {
        let repo = Repo::new("clean");
        repo.write("iso/a.rs", "x\n");
        repo.write("other.rs", "x\n");
        repo.commit_all("two");
        let rels = vec!["a.rs".to_string()];
        assert_eq!(
            changed(&repo.root.join("iso"), &rels).unwrap(),
            Vec::<String>::new()
        );
        repo.write("iso/a.rs", "edited\n");
        repo.write("other.rs", "edited\n");
        // `a.rs` of the subdirectory is dirty, `other.rs` of the top is not asked about
        assert_eq!(changed(&repo.root.join("iso"), &rels).unwrap(), rels);
    }

    #[test]
    fn changed_cannot_be_told_outside_a_work_tree() {
        let dir = Repo::plain("nowork");
        let err = changed(&dir.root, &["a.rs".to_string()]).unwrap_err();
        assert!(err.contains("no git work tree"), "{err}");
    }

    /// A git answer for the table of [`work_tree_of`].
    fn said(exit: Option<i32>, stdout: &str, stderr: &str) -> Said {
        Said {
            success: exit == Some(0),
            exit,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.to_string(),
        }
    }

    /// X-DELTA-STRUCT-KIT-11: the question "is this a work tree" has two answers (git said yes, git
    /// said no repository holds it) and everything else is a failure of the question. The words
    /// are git's own, as `LC_ALL=C` prints them (read from git 2.39).
    #[test]
    fn x_delta_struct_kit_11_work_tree_of_falls_back_only_on_what_git_says_for_no_repository() {
        // yes, and the two ways git says no
        assert_eq!(work_tree_of(&said(Some(0), "true\n", "")), Ok(true));
        assert_eq!(
            work_tree_of(&said(Some(0), "false\n", "")),
            Ok(false),
            "inside the .git directory or a bare repository"
        );
        let none = "fatal: not a git repository (or any of the parent directories): .git";
        assert_eq!(work_tree_of(&said(Some(128), "", none)), Ok(false));
        let at_mount = "fatal: not a git repository (or any parent up to mount point /mnt)\nStopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).";
        assert_eq!(work_tree_of(&said(Some(128), "", at_mount)), Ok(false));
        // a failure of the question is no "not a work tree": each is an error with git's own words
        for (exit, stderr, shows) in [
            (
                Some(128),
                "fatal: detected dubious ownership in repository at '/work'\nTo add an exception for this directory, call:\n\n\tgit config --global --add safe.directory /work",
                "dubious ownership",
            ),
            (
                Some(128),
                "fatal: not a git repository: /nonexistent/azlin-gatekit",
                "not a git repository: /nonexistent",
            ),
            (
                Some(128),
                "fatal: cannot change to '/gone': No such file or directory",
                "cannot change to",
            ),
            (Some(129), "usage: git rev-parse", "usage"),
            (None, "", "exit None"),
            (Some(1), "", "exit Some(1)"),
        ] {
            let err = work_tree_of(&said(exit, "", stderr)).unwrap_err();
            assert!(err.contains(shows), "{exit:?} {stderr:?}: {err}");
        }
        // an exit 0 with an answer that is none is no "false"
        let err = work_tree_of(&said(Some(0), "maybe\n", "")).unwrap_err();
        assert!(err.contains("neither true nor false"), "{err}");
    }

    /// What git says of a `.git` file whose directory is not there: the words of git before 2.5x
    /// name the directory ("not a git repository: /nonexistent/azlin-gatekit..."), the words of
    /// the newer ones name the file ("gitfile does not point to a valid repository: ...").
    fn names_the_missing_repository(text: &str) -> bool {
        text.contains("not a git repository: /nonexistent/azlin-gatekit")
            || text.contains("gitfile does not point to a valid repository")
    }

    /// X-DELTA-STRUCT-KIT-11 through the production function. Before, a git that failed to answer
    /// the question was "not a work tree" and `lookup_in` read the file on disk: here a `.git`
    /// file that names nothing (the checkout of a worktree whose main repository was removed)
    /// made a gate read the working tree's copy of a table.
    #[test]
    fn x_delta_struct_kit_11_a_git_file_that_names_nothing_is_a_failure_and_the_disk_is_not_read() {
        let dir = Repo::plain("gitfile");
        dir.write(
            ".git",
            "gitdir: /nonexistent/azlin-gatekit-no-such-repository\n",
        );
        dir.write("table.tsv", "the copy on disk\n");
        match lookup_in(&dir.root, "table.tsv") {
            Lookup::Failed(why) => assert!(names_the_missing_repository(&why), "{why}"),
            other => panic!("expected a failure, got {other:?}"),
        }
        let err = changed(&dir.root, &["table.tsv".to_string()]).unwrap_err();
        assert!(
            names_the_missing_repository(&err) && !err.contains("is no git work tree"),
            "{err}"
        );
        // the plain directory beside it, with no `.git` at all, is still the documented fallback
        let plain = Repo::plain("nogit-beside");
        plain.write("table.tsv", "only copy\n");
        assert_eq!(
            found(lookup_in(&plain.root, "table.tsv")).source,
            Source::WorkTree
        );
    }

    /// Sets `vars` in the environment of this thread's git calls and removes them when it drops.
    struct GitEnv;

    impl GitEnv {
        fn set(vars: &[(&'static str, &'static str)]) -> GitEnv {
            TEST_ENV.with(|e| e.borrow_mut().extend_from_slice(vars));
            GitEnv
        }
    }

    impl Drop for GitEnv {
        fn drop(&mut self) {
            TEST_ENV.with(|e| e.borrow_mut().clear());
        }
    }

    /// X-DELTA-STRUCT-KIT-11: a repository the test user does not own (a checkout mounted into a
    /// container with another uid) is refused by git; the old code read that as "no work tree"
    /// and handed back the working tree's half-edited copy as if no commit held the file.
    #[test]
    fn x_delta_struct_kit_11_a_repository_the_user_does_not_own_fails_and_the_edit_is_not_read() {
        let repo = Repo::new("owner");
        repo.write("table.tsv", "committed\n");
        repo.commit_all("a table");
        repo.write("table.tsv", "somebody's half edit\n");
        // with the owner it is as ever: the committed copy
        assert_eq!(
            found(lookup_in(&repo.root, "table.tsv")).text,
            "committed\n"
        );
        // No configuration of the machine is read: a runner's image lists every directory as safe
        // (`safe.directory = *`), which would make the repository trusted whoever owns it.
        let _other_owner = GitEnv::set(&[
            ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ]);
        match lookup_in(&repo.root, "table.tsv") {
            Lookup::Failed(why) => assert!(why.contains("dubious ownership"), "{why}"),
            other => panic!("expected a failure, got {other:?}"),
        }
        let err = changed(&repo.root, &["table.tsv".to_string()]).unwrap_err();
        assert!(err.contains("dubious ownership"), "{err}");
    }
}
