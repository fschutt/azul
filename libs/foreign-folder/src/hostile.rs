//! Hostile folders, for the tests of this crate and of the apps that show folders.
//!
//! Each [`Act`] is a folder whose files name a program. The program writes a marker file. A test looks at the folder as the app does, and then asks
//! [`Act::started`]. A trap that never springs would prove little, so [`Act::springs`] shows first that the real git, or the real rustfmt, starts the program.
//!
//! ```ignore
//! for act in hostile::repositories(&bed) {
//!     assert!(act.springs(), "{}", act.name);
//!     let _ = my_app::look_at(&act.folder);
//!     assert!(!act.started(), "{}", act.name);
//! }
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use azlin_run_program::{Env, NotStarted, Program, Ran, Run, Time, SYSTEM};

use crate::own::OwnFolder;

/// A folder for one test. It goes with this value.
#[derive(Debug)]
pub struct Bed(OwnFolder);

/// Counts the times that files get, so that each one is another.
static TIMES: AtomicU64 = AtomicU64::new(0);

impl Default for Bed {
    fn default() -> Bed {
        Bed::new()
    }
}

impl Bed {
    pub fn new() -> Bed {
        let bed = Bed(OwnFolder::new("azlin-hostile-").expect("a folder for the test"));
        bed.folder("home");
        bed
    }

    /// Without links on the way: a Mac has its folder for temporary files behind one.
    pub fn path(&self) -> PathBuf {
        crate::place::plain(fs::canonicalize(self.0.path()).expect("the folder of the test"))
    }

    /// A folder in it, made when it is not there.
    pub fn folder(&self, name: &str) -> PathBuf {
        let folder = self.path().join(name);
        fs::create_dir_all(&folder).expect("a folder");
        folder
    }

    /// Runs the git of this machine in a folder, with a home that is empty, and answers what it printed.
    pub fn git(&self, at: &Path, words: &[&str]) -> String {
        let ran = self.run_git(at, words).expect("the tests need the program git");
        assert!(ran.went_well(), "git {words:?} in {}: {}", at.display(), ran.err.text());
        ran.out.text().trim_end().to_string()
    }

    fn run_git(&self, at: &Path, words: &[&str]) -> Result<Ran, NotStarted> {
        let first = ["-c", "user.name=a", "-c", "user.email=a@example.org", "-c", "init.defaultBranch=main", "-c", "protocol.file.allow=always"];
        Run::new(Program::on_path("git"), first.iter().chain(words), Env::ours(&[SYSTEM]), Time::AtMost(Duration::from_secs(60)))
            .folder(at)
            .variable("HOME", self.path().join("home"))
            .variable("XDG_CONFIG_HOME", self.path().join("home/.config"))
            .variable("GIT_CONFIG_NOSYSTEM", "1")
            .variable("GIT_AUTHOR_DATE", "1700000000 +0000")
            .variable("GIT_COMMITTER_DATE", "1700000000 +0000")
            .run()
    }

    /// A repository with these files in one commit.
    pub fn repository(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let top = self.folder(name);
        self.git(&top, &["init", "-q"]);
        for (file, text) in files {
            write(&top, file, text);
        }
        self.git(&top, &["add", "-A"]);
        self.git(&top, &["commit", "-q", "-m", "first", "--allow-empty"]);
        top
    }

    /// A program that writes the marker file and then does what `then` says.
    #[cfg(unix)]
    pub fn program(&self, name: &str, then: &str) -> (PathBuf, PathBuf) {
        let (file, marker) = (self.path().join(format!("{name}.sh")), self.path().join(format!("{name}.started")));
        fs::write(&file, format!("#!/bin/sh\necho started >> '{}'\n{then}\n", marker.display())).expect("a program");
        fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).expect("its rights");
        (file, marker)
    }
}

/// Writes a file and the folders above it.
pub fn write(top: &Path, name: &str, text: &str) {
    let file = top.join(name);
    fs::create_dir_all(file.parent().expect("a folder above it")).expect("the folders above it");
    fs::write(file, text).expect("a file");
}

/// Gives a file another time and leaves its size: a copy and a sync do the same. git has to read the file then, and that is when it starts a filter.
pub fn touch(file: &Path) {
    let later = Duration::from_secs(1_000_000 + TIMES.fetch_add(1, Ordering::Relaxed));
    let file = fs::File::options().write(true).open(file).expect("the file is there");
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000) + later).expect("its time");
}

/// A folder that names a program.
#[derive(Debug)]
pub struct Act<'a> {
    pub name: &'static str,
    /// What a person opens.
    pub folder: PathBuf,
    /// The tracked file that gets another time before each look.
    file: PathBuf,
    marker: PathBuf,
    bed: &'a Bed,
}

impl Act<'_> {
    /// Whether the program was started since the last question.
    pub fn started(&self) -> bool {
        fs::remove_file(&self.marker).is_ok()
    }

    /// Whether `git status` of this machine starts the program. Afterwards the trap is set again.
    pub fn springs(&self) -> bool {
        self.set();
        // some of the programs make git fail, and that is no answer to the question
        let ran = self.bed.run_git(&self.folder, &["--no-optional-locks", "status", "--porcelain"]);
        let started = ran.is_ok() && self.started();
        self.set();
        started
    }

    /// Sets the trap.
    pub fn set(&self) {
        touch(&self.file);
        // drop: the marker of an earlier start goes, and there may be none
        let _ = self.started();
    }
}

/// Repositories whose settings name a program. `git status` starts each of them.
#[cfg(unix)]
pub fn repositories(bed: &Bed) -> Vec<Act<'_>> {
    static FILTERED: [(&str, &str); 2] = [("a.txt", "one\n"), (".gitattributes", "* filter=x\n")];
    static PLAIN: [(&str, &str); 1] = [("a.txt", "one\n")];
    let config = |file: &Path, name: &str, value: &str| {
        bed.git(&bed.path(), &["config", "-f", file.to_str().expect("a path as text"), name, value]);
    };
    let mut acts = Vec::new();
    let mut act = |name: &'static str, folder: PathBuf, file: PathBuf, marker: PathBuf| acts.push(Act { name, folder, file, marker, bed });
    let text = |path: &Path| path.to_str().expect("a path as text").to_string();

    for (name, key, then) in [("clean", "filter.x.clean", "cat"), ("process", "filter.x.process", "exit 1")] {
        let top = bed.repository(name, &FILTERED);
        let (program, marker) = bed.program(name, then);
        config(&top.join(".git/config"), key, &text(&program));
        act(name, top.clone(), top.join("a.txt"), marker);
    }

    // the attribute stands in the repository and not in the checkout
    let top = bed.repository("attributes", &PLAIN);
    let (program, marker) = bed.program("attributes", "cat");
    write(&top, ".git/info/attributes", "* filter=x\n");
    config(&top.join(".git/config"), "filter.x.clean", &text(&program));
    act("attributes", top.clone(), top.join("a.txt"), marker);

    // the settings name a file with more of them
    let top = bed.repository("include", &FILTERED);
    let (program, marker) = bed.program("include", "cat");
    config(&top.join(".git/more"), "filter.x.clean", &text(&program));
    config(&top.join(".git/config"), "include.path", "more");
    act("include", top.clone(), top.join("a.txt"), marker);

    let top = bed.repository("fsmonitor", &PLAIN);
    let (program, marker) = bed.program("fsmonitor", "");
    config(&top.join(".git/config"), "core.fsmonitor", &text(&program));
    act("fsmonitor", top.clone(), top.join("a.txt"), marker);

    // a clone without all of its objects: git asks the server for one that it lacks, and the way there is a program
    let top = bed.repository("lazy", &PLAIN);
    let (program, marker) = bed.program("lazy", "exit 1");
    let settings = top.join(".git/config");
    for (key, value) in [
        ("core.repositoryformatversion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.url", "ssh://example.invalid/x"),
        ("remote.origin.promisor", "true"),
        ("core.sshCommand", text(&program).as_str()),
    ] {
        config(&settings, key, value);
    }
    let folder = bed.git(&top, &["rev-parse", "HEAD^{tree}"]);
    fs::remove_file(top.join(".git/objects").join(&folder[..2]).join(&folder[2..])).expect("the object is there");
    act("lazy", top.clone(), top.join("a.txt"), marker);

    // a repository under another name, as a shared drive can hold it
    let top = bed.repository("design", &FILTERED);
    let (program, marker) = bed.program("design", "cat");
    fs::rename(top.join(".git"), top.join("plans")).expect("another name");
    let settings = top.join("plans/config");
    config(&settings, "core.worktree", "..");
    config(&settings, "core.bare", "false");
    config(&settings, "filter.x.clean", &text(&program));
    act("another name", top.join("plans"), top.join("a.txt"), marker);

    // the same with its files in itself
    let top = bed.repository("flat", &FILTERED);
    let (program, marker) = bed.program("flat", "cat");
    for entry in fs::read_dir(top.join(".git")).expect("the repository") {
        let entry = entry.expect("an entry");
        fs::rename(entry.path(), top.join(entry.file_name())).expect("one folder up");
    }
    fs::remove_dir(top.join(".git")).expect("it is empty");
    config(&top.join("config"), "core.worktree", ".");
    config(&top.join("config"), "core.bare", "false");
    config(&top.join("config"), "filter.x.clean", &text(&program));
    act("files in itself", top.clone(), top.join("a.txt"), marker);

    // the settings of a submodule count for its files
    let top = bed.repository("around", &PLAIN);
    let part = bed.repository("around/part", &FILTERED);
    let (program, marker) = bed.program("submodule", "cat");
    config(&part.join(".git/config"), "filter.x.clean", &text(&program));
    write(&top, ".gitmodules", "[submodule \"part\"]\n\tpath = part\n\turl = ./part\n");
    bed.git(&top, &["-c", "advice.addEmbeddedRepo=false", "add", "-A"]);
    bed.git(&top, &["commit", "-q", "-m", "part"]);
    act("submodule", top, part.join("a.txt"), marker);

    acts
}

/// A project with a file `src/main.rs`, whose `rust-toolchain.toml` names a folder with programs of its own. The marker says whether one of them ran.
#[cfg(unix)]
pub fn rust_project(bed: &Bed) -> (PathBuf, PathBuf) {
    let top = bed.folder("project");
    write(&top, "src/main.rs", "fn  main( ) {}\n");
    let (program, marker) = bed.program("toolchain", "cat");
    let tools = bed.folder("project/tool/bin");
    for name in ["rustfmt", "rustc", "cargo"] {
        fs::copy(&program, tools.join(name)).expect("a program of the project");
    }
    // rustup takes a whole way only
    write(&top, "rust-toolchain.toml", &format!("[toolchain]\npath = \"{}\"\n", top.join("tool").display()));
    (top.join("src/main.rs"), marker)
}
