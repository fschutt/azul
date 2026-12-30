//! The native Linux lane: a job whose command is `@linux [--until-line TEXT] [--timeout N] PROGRAM WORDS...` runs PROGRAM on this
//! node, in a box of its own, when the person at the node put PROGRAM on the node's own list for the repository of the job:
//! `azci native allow linux PROGRAM --repo OWNER/NAME`.
//!
//! The list is the file `native-allow` of the store. The person at the node adds a line to it with that command, and that is the one way:
//! workflows, repositories, jobs, split files and messages of the mesh only name a program. The file is read again on every use and checked as
//! [`private::open_checked`] does. A line holds the repository, the program, the path it was resolved to in a fixed list of folders, and the size,
//! the time of change and the inode of the file at that moment; a program that has changed since is refused. Behind them stands what the program has
//! beside the files of the job ([`Beside`]), for example `kvm host=static.crates.io memory=8192`.
//!
//! A step is one program and its words: the words go to the program as its argv, started by azci itself. The program sees the files of the job and,
//! to read, the programs of this machine; the home of the person, the store of azci and the network are not there (`own_box_listed.rs`). It ends with
//! all that it started at the limit, when the line is shown that the step waits for, and when the job is cancelled. Every start has a line in the job
//! log and in the file `native-audit` of the store.

use std::{
    collections::BTreeSet,
    fs,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azul_crypto::hash::HashRole;

use crate::{
    clock::now_ms,
    end::Full,
    job::{Job, Printed, Status, Store},
    native::Allowed,
    own_box,
    own_end::{BoxEnd, Limit},
    own_limits, private, secrets,
};

/// The word that makes a command a native step.
pub const MARK: &str = "@linux";
/// The kind of the lines of the list that belong to this lane.
const KIND: &str = "linux";
/// The list, in the folder of the store.
const LIST: &str = "native-allow";
/// What was started natively, one line each start and one line each end, in the folder of the store.
const AUDIT: &str = "native-audit";
/// The older half of the audit, kept when the file is full.
const AUDIT_OLD: &str = "native-audit.1";

/// The sentence that says when a system program runs natively. It is the one sentence of the first line of main.rs, of the description
/// of the crate, of the help and of this file.
pub static SENTENCE: &str = "a system program runs natively only when the person at the node put it on that node's own list, or approved the native line of the repository of its job";

/// The folders a program of the list is looked for in, in this order. The program is found in these folders only.
pub static FOLDERS: [&str; 3] = ["/usr/local/bin", "/usr/bin", "/bin"];

/// Programs that start other programs: the list refuses them by their own name and by the name of the file a link leads to.
/// A name that ends in `*` stands for every name that begins so.
static REFUSED: [&str; 31] = [
    "sh", "bash", "dash", "ash", "zsh", "fish", "ksh", "csh", "tcsh", "env", "xargs", "busybox", "python*", "perl*", "ruby*", "node*", "lua*", "php*",
    "awk", "gawk", "mawk", "nawk", "sed", "find", "sudo", "su", "doas", "ssh", "nsenter", "chroot", "unshare",
];
/// More refused names, kept apart from the table above. The package programs of Node start the scripts of packages.
static REFUSED_MORE: [&str; 4] = ["setpriv", "npm", "npx", "corepack"];

/// The one program of the table above that a list may hold, and only as the `node` of a pinned archive in the store: see
/// [`resolve_own_node`].
pub const OWN_NODE: &str = "node";

/// The audit file is moved to the old name at this size.
pub const MOST_AUDIT: u64 = 1 << 20;
/// A pattern of `--until-line` is at most this long.
pub const MOST_PATTERN: usize = 256;
/// A line of the output is matched in pieces of this size.
pub const MOST_LINE: usize = 64 << 10;
/// A step of this size or more is refused.
const MOST_COMMAND: usize = 64 << 10;
/// A step of more words is refused.
const MOST_WORDS: usize = 1024;
/// A list file of this size or more is refused.
const MOST_LIST: u64 = 1 << 20;
/// How long a step may run: the limit of the steps of a job, unless the step sets --timeout.
pub const DEFAULT_LIMIT_S: u64 = crate::job_run::DEFAULT_LIMIT_S;
/// How often a running step is looked at.
const POLL: Duration = Duration::from_millis(20);
/// How long the end of the output is waited for after the group was ended.
const DRAIN: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------------------------
// what the system says about a file

#[derive(Clone, Copy, Debug)]
struct Facts {
    owner: u32,
    mode: u32,
    size: u64,
    inode: u64,
    mtime_ns: i64,
    file: bool,
}

#[cfg(unix)]
fn facts(meta: &fs::Metadata) -> Facts {
    use std::os::unix::fs::MetadataExt;
    Facts {
        owner: meta.uid(),
        mode: meta.mode() & 0o7777,
        size: meta.len(),
        inode: meta.ino(),
        mtime_ns: meta.mtime().saturating_mul(1_000_000_000).saturating_add(meta.mtime_nsec()),
        file: meta.is_file(),
    }
}

#[cfg(not(unix))]
fn facts(meta: &fs::Metadata) -> Facts {
    Facts { owner: 0, mode: 0, size: meta.len(), inode: 0, mtime_ns: 0, file: meta.is_file() }
}

/// The effective user id of this process.
#[cfg(unix)]
pub fn current_uid() -> u32 {
    // SAFETY: geteuid reads the user id of this process and always succeeds.
    unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
pub fn current_uid() -> u32 {
    0
}

// ---------------------------------------------------------------------------------------------
// the list

/// One line of the list: one program for the jobs of one repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `owner/name` in small letters.
    pub repo: String,
    pub name: String,
    /// The file the name was resolved to, after the links.
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: i64,
    pub inode: u64,
    pub beside: Vec<Beside>,
}

/// What the person at this node hands to a program beside the files of the job. The program has nothing else ([`own_box::listed`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Beside {
    /// `kvm`: the device `/dev/kvm`.
    Kvm,
    /// `host=static.crates.io`, or `host=*.crates.io` for all names under it: connections to this host, through the door of azci.
    Host(String),
    /// `memory=8192`: a limit of the box that is higher than the usual one ([`own_limits::Limits`]).
    Size(String),
}

impl Beside {
    /// # Errors
    ///
    /// The word names nothing that can be handed over.
    pub fn parse(word: &str) -> Result<Beside, String> {
        match word.split_once('=') {
            None if word == "kvm" => Ok(Beside::Kvm),
            Some(("host", host)) => {
                let host = host.to_ascii_lowercase();
                let is_name = crate::azci_json::is_host(host.strip_prefix("*.").unwrap_or(&host));
                if is_name { Ok(Beside::Host(host)) } else { Err(format!("{word}: this is not the name of a public host, like static.crates.io")) }
            }
            Some(_) if !word.contains([' ', ',']) => own_limits::Limits::small().with(word).map(|_| Beside::Size(word.to_string())),
            Some(_) | None => Err(format!("{word}: a program can have kvm, host=NAME, and a limit such as memory=8192")),
        }
    }

    pub fn text(&self) -> String {
        match self {
            Beside::Kvm => "kvm".to_string(),
            Beside::Host(host) => format!("host={host}"),
            Beside::Size(size) => size.clone(),
        }
    }
}

impl Entry {
    /// `linux OWNER/NAME PROGRAM PATH SIZE MTIME INODE`, and behind it what the program has beside the files of the job: `kvm memory=8192`.
    pub fn to_line(&self) -> String {
        let beside: String = self.beside.iter().map(|one| format!(" {}", one.text())).collect();
        format!("{KIND} {} {} {} {} {} {}{beside}", self.repo, self.name, self.path.display(), self.size, self.mtime_ns, self.inode)
    }

    pub fn parse(line: &str) -> Option<Entry> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [kind, repo, name, path, size, mtime, inode, beside @ ..] = words.as_slice() else { return None };
        if *kind != KIND || valid_name(name).is_err() || !path.starts_with('/') {
            return None;
        }
        Some(Entry { repo: repo_name(repo)?, name: name.to_string(), path: PathBuf::from(path), size: size.parse().ok()?, mtime_ns: mtime.parse().ok()?, inode: inode.parse().ok()?, beside: beside.iter().map(|word| Beside::parse(word)).collect::<Result<_, _>>().ok()? })
    }
}

/// What this machine's user allowed: the Mac lane (the first line `macos`) and the programs of this lane.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    pub macos: Option<Allowed>,
    pub linux: Vec<Entry>,
    /// The repositories whose `@macos` steps run as the person when this Mac has no user for jobs (`azci native allow macos --run-as-me`).
    pub run_as_me: BTreeSet<String>,
}

static RUN_AS_ME: &str = "macos-run-as-me ";

/// `owner/name` in small letters, when it is a name of a repository.
pub fn repo_name(text: &str) -> Option<String> {
    // it becomes the name of a folder in the box of a job
    let is_part = |part: &str| !part.is_empty() && part != "." && part != ".." && part.len() <= 100 && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    let (owner, name) = text.split_once('/')?;
    (is_part(owner) && is_part(name)).then(|| text.to_ascii_lowercase())
}

impl List {
    pub fn parse(text: &str) -> List {
        let mut linux: Vec<Entry> = Vec::new();
        for entry in text.lines().filter_map(Entry::parse) {
            put(&mut linux, entry);
        }
        List { macos: Allowed::parse(text), linux, run_as_me: text.lines().filter_map(|line| repo_name(line.strip_prefix(RUN_AS_ME)?)).collect() }
    }

    pub fn to_text(&self) -> String {
        let mut text = self.macos.map(Allowed::to_text).unwrap_or_default();
        for entry in &self.linux {
            text.push_str(&entry.to_line());
            text.push('\n');
        }
        for repo in &self.run_as_me {
            text.push_str(&format!("{RUN_AS_ME}{repo}\n"));
        }
        text
    }

    /// The line for the program `name` and the jobs of `repo`. The same program for another repository is another line.
    pub fn find(&self, name: &str, repo: &str) -> Option<&Entry> {
        self.linux.iter().find(|entry| entry.name == name && entry.repo.eq_ignore_ascii_case(repo))
    }

    /// Puts the program on the list, in place of the line that it had for the same repository.
    pub fn allow(&mut self, entry: Entry) {
        put(&mut self.linux, entry);
    }

    /// Takes the program off the list: for one repository, or for each one.
    pub fn forbid(&mut self, name: &str, of: Of<'_>) {
        self.linux.retain(|known| known.name != name || !of.holds(&known.repo));
    }
}

fn put(linux: &mut Vec<Entry>, entry: Entry) {
    linux.retain(|known| known.name != entry.name || known.repo != entry.repo);
    linux.push(entry);
}

/// Whose lines of the list are meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of<'a> {
    /// Those of the repository `owner/name`.
    Repo(&'a str),
    EachRepo,
}

impl Of<'_> {
    fn holds(self, repo: &str) -> bool {
        match self {
            Of::Repo(named) => named.eq_ignore_ascii_case(repo),
            Of::EachRepo => true,
        }
    }
}

pub fn list_path(root: &Path) -> PathBuf {
    root.join(LIST)
}

/// The files of the lane that the start check of azci looks at.
pub fn files_of(root: &Path) -> Vec<PathBuf> {
    vec![list_path(root), root.join(AUDIT), root.join(AUDIT_OLD)]
}

/// The list as the file holds it. A file that is missing is an empty list. A file that is refused (a link, another owner, a mode that
/// others can read or write, a size over the cap) counts as an empty list too, and the second value says why.
pub fn read(root: &Path) -> (List, Option<String>) {
    let path = list_path(root);
    let opened = match private::open_checked(&path) {
        Ok(Some(file)) => file,
        Ok(None) => return (List::default(), None),
        Err(why) => return (List::default(), Some(why)),
    };
    let mut text = String::new();
    match opened.take(MOST_LIST).read_to_string(&mut text) {
        Ok(size) if (size as u64) < MOST_LIST => (List::parse(&text), None),
        Ok(_) => (List::default(), Some(format!("{}: the file is over {} bytes", path.display(), MOST_LIST))),
        Err(e) => (List::default(), Some(format!("{}: {e}", path.display()))),
    }
}

/// Writes the list: a new file with mode 0600 next to the old one, then a rename that replaces the old one (a link or a file of
/// another mode in its place is replaced too).
pub fn write(root: &Path, list: &List) -> Result<(), String> {
    private::make_folder(root).map_err(|e| format!("{}: {e}", root.display()))?;
    crate::fsio::write_whole(&list_path(root), list.to_text())
}

// ---------------------------------------------------------------------------------------------
// putting a program on the list

/// The line a person types on the node to allow a program, where the repository is not known: `azci native allow linux tar --repo OWNER/NAME`.
pub fn allow_line(name: &str) -> String {
    allow_line_for(name, "OWNER/NAME")
}

/// The line a person types on the node to allow a program for the jobs of `repo`.
pub fn allow_line_for(name: &str, repo: &str) -> String {
    format!("azci native allow {KIND} {name} --repo {repo}")
}

/// The same with the memory that the program needs, when that is more than its box has without a word of the person.
pub fn allow_line_memory(name: &str, megabytes: u64) -> String {
    let line = allow_line(name);
    if megabytes <= own_limits::Limits::small().memory { line } else { format!("{line} --with memory={megabytes}") }
}

/// What a program has beside the files of its job, as a sentence.
pub fn handed(beside: &[Beside]) -> String {
    if beside.is_empty() {
        return "It has the files of the job, the programs of this machine to read, and no network.".to_string();
    }
    let words: Vec<String> = beside.iter().map(Beside::text).collect();
    format!("It has the files of the job, the programs of this machine to read, and {}.", words.join(", "))
}

/// The line that puts `entry` on the list again, with all that the program had.
fn allow_line_again(entry: &Entry) -> String {
    let beside: String = entry.beside.iter().map(|one| format!(" --with {}", one.text())).collect();
    allow_line_for(&entry.name, &entry.repo) + &beside
}

/// Whether the list refuses a name.
pub fn refused(name: &str) -> bool {
    REFUSED.iter().chain(REFUSED_MORE.iter()).any(|rule| match rule.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == *rule,
    })
}

fn refusal(name: &str, as_what: &str) -> String {
    if name == as_what {
        format!("{name} starts other programs, and a program of that kind may not be on the list: a job could run anything through it")
    } else {
        format!("{name} leads to {as_what}, which starts other programs, and a program of that kind may not be on the list: a job could run anything through it")
    }
}

/// A bare name of a program: letters, digits and `. _ + -`.
pub fn valid_name(name: &str) -> Result<(), String> {
    if name.contains('/') {
        return Err(format!("{name}: name the program by its bare name, for example qemu-system-x86_64"));
    }
    let fine = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['-', '.'])
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'));
    if fine {
        Ok(())
    } else {
        Err(format!("{name:?} is not the name of a program: it has 1 to 64 letters, digits and . _ + -, and does not begin with - or ."))
    }
}

/// Every folder above `real` belongs to the user or root, and its write bit for all accounts is clear.
fn folders_above(real: &Path, me: u32) -> Result<(), String> {
    for folder in real.ancestors().skip(1) {
        let meta = fs::metadata(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let f = facts(&meta);
        if f.mode & 0o002 != 0 {
            return Err(format!("{}: every account can write in this folder, so any account could put another program in place of the one that was allowed", folder.display()));
        }
        if f.owner != 0 && f.owner != me {
            return Err(format!("{}: this folder belongs to user id {}, who is neither root nor the user of azci", folder.display(), f.owner));
        }
    }
    Ok(())
}

/// Finds `name` in the folders, in order, and judges the file: the entry that `native allow` writes for the jobs of `repo`.
pub fn resolve(name: &str, repo: &str, folders: &[PathBuf], me: u32) -> Result<Entry, String> {
    valid_name(name)?;
    if refused(name) {
        return Err(refusal(name, name));
    }
    for folder in folders {
        let candidate = folder.join(name);
        if fs::symlink_metadata(&candidate).is_err() {
            continue;
        }
        let real = candidate.canonicalize().map_err(|e| format!("{}: {e}", candidate.display()))?;
        let real_name = real.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if refused(real_name) {
            return Err(refusal(name, real_name));
        }
        return judge_file(name, repo, real, me);
    }
    let places: Vec<String> = folders.iter().map(|f| f.display().to_string()).collect();
    Err(format!("{name}: no such program in {}", places.join(", ")))
}

/// The entry for the program `name` at the resolved path `real`, when the file and every folder above it are fit for a native step.
fn judge_file(name: &str, repo: &str, real: PathBuf, me: u32) -> Result<Entry, String> {
    let repo = repo_name(repo).ok_or("a repository is named OWNER/NAME")?;
    let text = real.to_str().ok_or_else(|| format!("{}: the path is not text", real.display()))?;
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{text}: the path has a space or a control character, and the list keeps one path in one word"));
    }
    let f = facts(&fs::metadata(&real).map_err(|e| format!("{text}: {e}"))?);
    if !f.file {
        return Err(format!("{text}: this is not a regular file"));
    }
    if f.mode & 0o6000 != 0 {
        return Err(format!("{text}: the file has the setuid or the setgid bit, so it runs with the rights of its owner or group"));
    }
    if f.mode & 0o111 == 0 {
        return Err(format!("{text}: the file cannot be run"));
    }
    if f.mode & 0o002 != 0 {
        return Err(format!("{text}: every account can write in the file"));
    }
    if f.owner != 0 && f.owner != me {
        return Err(format!("{text}: the file belongs to user id {}, who is neither root nor the user of azci", f.owner));
    }
    folders_above(&real, me)?;
    Ok(Entry { repo, name: name.to_string(), path: real, size: f.size, mtime_ns: f.mtime_ns, inode: f.inode, beside: Vec::new() })
}

/// The entry for the `node` of the folder of `pin` in the store at `root`: the one program that a list holds although the name is on
/// the refused list. The path is the one that [`crate::nodejs::verified_program`] returns (the pinned archive, with the tree that was
/// unpacked), and that one path alone counts: a `node` of the path of the node, of another folder or of a link stays refused.
pub fn resolve_own_node(root: &Path, repo: &str, pin: &crate::nodejs::Pin, me: u32) -> Result<Entry, String> {
    let program = crate::nodejs::verified_program(root, pin)?;
    let real = program.canonicalize().map_err(|e| format!("{}: {e}", program.display()))?;
    judge_file(OWN_NODE, repo, real, me)
}

// ---------------------------------------------------------------------------------------------
// the step

/// The step of a job: the words of `@linux ...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// `--until-line TEXT`: the step passes when a line of its output holds TEXT, and the group is then ended.
    pub until_line: Option<String>,
    /// `--timeout N`: seconds.
    pub timeout_s: Option<u64>,
    pub program: String,
    pub args: Vec<String>,
}

/// Whether a command is a native step of this lane.
pub fn is_step(command: &str) -> bool {
    command.trim_start().strip_prefix(MARK).is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

fn shell_feature(c: char) -> String {
    format!("{c:?} starts a feature of a shell (an expansion, a pipe, a list, a redirection or an escape): a native step is one program and its words, so quote the word or leave it out")
}

/// The words of a step. A word may be in single quotes (taken as written) or in double quotes (taken as written, except that `$`, a
/// backtick and a backslash are refused); the words stay as written.
pub fn words(text: &str) -> Result<Vec<String>, String> {
    #[derive(PartialEq)]
    enum Quote {
        Open,
        Single,
        Double,
    }
    if text.len() >= MOST_COMMAND {
        return Err(format!("the step has {} bytes, and a step of {MOST_COMMAND} bytes or more is refused", text.len()));
    }
    let (mut out, mut word, mut started, mut quote) = (Vec::new(), String::new(), false, Quote::Open);
    for c in text.chars() {
        if c.is_control() && c != '\t' {
            return Err(format!("{c:?}: a native step is one line of printable characters"));
        }
        match quote {
            Quote::Single if c == '\'' => quote = Quote::Open,
            Quote::Single => word.push(c),
            Quote::Double if c == '"' => quote = Quote::Open,
            Quote::Double if matches!(c, '$' | '`' | '\\') => return Err(shell_feature(c)),
            Quote::Double => word.push(c),
            Quote::Open => match c {
                '\'' => (quote, started) = (Quote::Single, true),
                '"' => (quote, started) = (Quote::Double, true),
                '$' | '`' | '|' | ';' | '&' | '<' | '>' | '(' | ')' | '\\' => return Err(shell_feature(c)),
                c if c.is_whitespace() => {
                    if started {
                        out.push(std::mem::take(&mut word));
                        started = false;
                    }
                }
                c => {
                    word.push(c);
                    started = true;
                }
            },
        }
    }
    if quote != Quote::Open {
        return Err("a quote is not closed".to_string());
    }
    if started {
        out.push(word);
    }
    if out.len() > MOST_WORDS {
        return Err(format!("the step has {} words, and more than {MOST_WORDS} are refused", out.len()));
    }
    Ok(out)
}

impl Step {
    pub fn parse(command: &str) -> Result<Step, String> {
        let rest = command.trim().strip_prefix(MARK).ok_or_else(|| format!("a native step begins with {MARK}"))?;
        let mut words = words(rest)?.into_iter().peekable();
        let (mut until_line, mut timeout_s) = (None, None);
        while let Some(word) = words.peek().cloned() {
            match word.as_str() {
                "--until-line" => {
                    words.next();
                    let text = words.next().filter(|t| !t.is_empty() && t.len() <= MOST_PATTERN);
                    until_line = Some(text.ok_or_else(|| format!("--until-line takes the text of a line, 1 to {MOST_PATTERN} bytes"))?);
                }
                "--timeout" => {
                    words.next();
                    let seconds = words.next().and_then(|n| n.parse::<u64>().ok()).filter(|n| (1..=DEFAULT_LIMIT_S).contains(n));
                    timeout_s = Some(seconds.ok_or_else(|| format!("--timeout takes the seconds, 1 to {DEFAULT_LIMIT_S}"))?);
                }
                flag if flag.starts_with('-') => return Err(format!("{flag}: a native step takes --until-line TEXT and --timeout N before the program")),
                _ => break,
            }
        }
        let program = words.next().ok_or_else(|| format!("a native step names a program: {MARK} PROGRAM WORDS"))?;
        valid_name(&program)?;
        Ok(Step { until_line, timeout_s, program, args: words.collect() })
    }

    /// Whether the program starts a guest system that is to run on `/dev/kvm`.
    fn wants_kvm(&self) -> bool {
        let words: Vec<String> = std::iter::once(&self.program).chain(&self.args).cloned().collect();
        crate::kvm::wants_device(&crate::own_lane::command_of(&words))
    }

    /// A short digest of the program and its words, for the audit line (the audit line holds the digest in place of the words).
    pub fn digest(&self) -> String {
        let mut parts: Vec<&[u8]> = vec![self.program.as_bytes(), b"\0"];
        for arg in &self.args {
            parts.push(arg.as_bytes());
            parts.push(b"\0");
        }
        let id = crate::cache::id_of(HashRole::Id, &parts);
        match id.split_once('-') {
            Some((alg, hex)) => format!("{alg}-{}", &hex[..hex.len().min(16)]),
            None => id,
        }
    }
}

/// The folder with the toolchains of a rustup proxy: the allowed program is `<home>/.cargo/bin/rustup`, the toolchains are in
/// `<home>/.rustup`. The value comes from the path on the list of the node, so a job has no say in it.
pub(crate) fn rustup_home(program: &Path) -> Option<PathBuf> {
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|n| n == name);
    let bin = program.parent().filter(|_| named(program, "rustup"))?;
    let cargo = bin.parent().filter(|_| named(bin, "bin"))?;
    let home = cargo.parent().filter(|_| named(cargo, ".cargo"))?;
    let toolchains = home.join(".rustup");
    toolchains.is_dir().then_some(toolchains)
}

/// The first position in a text that matches, found in linear time: the pattern is a literal piece of text.
struct Finder {
    pattern: Vec<u8>,
    fail: Vec<usize>,
}

impl Finder {
    fn new(pattern: &str) -> Finder {
        let pattern = pattern.as_bytes().to_vec();
        let mut fail = vec![0; pattern.len()];
        let mut k = 0;
        for i in 1..pattern.len() {
            while k > 0 && pattern[i] != pattern[k] {
                k = fail[k - 1];
            }
            if pattern[i] == pattern[k] {
                k += 1;
            }
            fail[i] = k;
        }
        Finder { pattern, fail }
    }

    fn found_in(&self, text: &[u8]) -> bool {
        let mut k = 0;
        for &byte in text {
            while k > 0 && self.pattern[k] != byte {
                k = self.fail[k - 1];
            }
            if self.pattern[k] == byte {
                k += 1;
            }
            if k == self.pattern.len() {
                return true;
            }
        }
        false
    }
}

// ---------------------------------------------------------------------------------------------
// where a step may run

/// This node: the store with the list, the folders that programs come from, the user.
#[derive(Clone, Debug)]
pub struct Place {
    pub root: PathBuf,
    pub folders: Vec<PathBuf>,
    pub me: u32,
    pub walls: Walls,
    /// The processor that the programs have to be built for.
    pub machine: crate::processor::Machine,
}

/// What stands around the program of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walls {
    /// A box of its own ([`own_box::listed`]). There is no other way on a node.
    Box,
    /// The program of a test is not azci, and no box can be made with it: the step runs beside the test, in its folders.
    #[cfg(all(test, unix))]
    OfATest,
}

/// The walls while a step runs.
enum Around {
    Box(Box<own_box::listed::Standing>),
    #[cfg(all(test, unix))]
    OfATest,
}

impl Around {
    fn run(&self, step: own_box::Step, limit: Duration, stop: &dyn Fn() -> bool) -> BoxEnd {
        match self {
            Around::Box(standing) => standing.run(step, limit, stop),
            #[cfg(all(test, unix))]
            Around::OfATest => tests::beside_the_test(step, limit, stop),
        }
    }
}

/// What the job around a step gives it.
pub struct Run<'a> {
    /// The code of the job, for the audit.
    pub code: String,
    /// The folder of the job.
    pub job: &'a Path,
    /// The files of the job, below it: the step runs there.
    pub work: &'a Path,
    /// The log of the job.
    pub log: &'a Path,
    /// Values that are masked in the output.
    pub hidden: &'a [String],
    /// Who asked: `local` (a command at this node), `ssh` (the node was asked over ssh) or `unrecorded`.
    pub requester: &'a str,
}

/// How a step ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub status: Status,
    pub exit: Option<i32>,
    pub signal: Option<i32>,
    /// What of this machine was used up, when that ended the step.
    pub full: Option<Full>,
    /// One sentence that says why the step ended as it did, for the log.
    pub why: String,
    /// Where in the log of the job the program wrote.
    pub printed: Printed,
}

impl Place {
    pub fn of(store: &Store) -> Place {
        Place { root: store.root.clone(), folders: FOLDERS.iter().map(PathBuf::from).collect(), me: current_uid(), walls: Walls::Box, machine: crate::processor::Machine::here() }
    }

    /// The entry of the list for the step of a job of `repo`, or the sentence that says what to do. `repo` is the one that this node noted for the
    /// job ([`crate::native_policy::repo_of_job`]); a job without one gets no program of the list.
    pub fn allowed(&self, step: &Step, repo: Option<&str>) -> Result<Entry, String> {
        self.allowed_with(step, repo, &crate::nodejs::pins_here(crate::runtime::MANIFEST).unwrap_or_default())
    }

    /// [`Place::allowed`] with the pins of Node given: the answer of `pins_here` for this machine.
    pub(crate) fn allowed_with(&self, step: &Step, repo: Option<&str>, pins: &[crate::nodejs::Pin]) -> Result<Entry, String> {
        if self.me == 0 {
            return Err("a native step does not start as root: run azci as a user of its own on this node".to_string());
        }
        let Some(repo) = repo else {
            return Err(format!("{}: the list of native programs of this node is for the repositories that it names, and the repository of this job is not known here. The step runs in a job that this node starts from its own checkout, whose remote origin is on GitHub", step.program));
        };
        let (list, why) = read(&self.root);
        let Some(entry) = list.find(&step.program, repo) else {
            let counted = why.map(|why| format!(" ({why})")).unwrap_or_default();
            return Err(format!("{} is not on the list of native programs of this node for {repo}{counted}. On the node, run: {}", step.program, allow_line_for(&step.program, repo)));
        };
        let real = entry.path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if refused(&entry.name) || refused(real) {
            // the one exception: the `node` of a pinned archive in this store, with the tree that was unpacked, read in full at every start
            let is_of = |pin: &&crate::nodejs::Pin| pin.program(&self.root).canonicalize().is_ok_and(|path| path == entry.path);
            let own = pins.iter().find(|pin| entry.name == OWN_NODE && is_of(pin));
            return match own {
                Some(pin) => crate::nodejs::verified_program(&self.root, pin).and_then(|_| self.fits(entry)).map(|()| entry.clone()),
                None => Err(refusal(&entry.name, real)),
            };
        }
        self.fits(entry)?;
        Ok(entry.clone())
    }

    /// Refuses a program for another processor, whatever handler the node has for it.
    fn fits(&self, entry: &Entry) -> Result<(), String> {
        self.machine.check(&entry.path).map_err(|why| why.with_member(&Store { root: self.root.clone() }))
    }

    fn audit(&self, line: &str, said: &mut Vec<String>) -> Result<(), String> {
        let path = self.root.join(AUDIT);
        if fs::metadata(&path).is_ok_and(|m| m.len() >= MOST_AUDIT) {
            self.rotate_audit(said)?;
        }
        private::check_file(&path)?;
        let mut file = private::append(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        // one write puts the whole line into the file: starts that audit together leave one line each
        file.write_all(format!("{line}\n").as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The audit file moves to the old name. A start that came first has moved it already, which counts as done.
    fn rotate_audit(&self, said: &mut Vec<String>) -> Result<(), String> {
        let path = self.root.join(AUDIT);
        match fs::rename(&path, self.root.join(AUDIT_OLD)) {
            Ok(()) => said.push("native-audit rotated".to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
        Ok(())
    }

    /// Runs the step. `cancel` is asked while it runs. An error says why the step stays unstarted.
    pub fn run(&self, step: &Step, entry: &Entry, run: &Run, cancel: &dyn Fn() -> bool) -> Result<Done, String> {
        let limit = Duration::from_secs(step.timeout_s.unwrap_or(DEFAULT_LIMIT_S));
        let file = fs::File::open(&entry.path).map_err(|e| format!("{}: {e}", entry.path.display()))?;
        let now = facts(&file.metadata().map_err(|e| format!("{}: {e}", entry.path.display()))?);
        if now.size != entry.size || now.mtime_ns != entry.mtime_ns || now.inode != entry.inode || !now.file {
            return Err(format!("{} changed since it was allowed: {}", entry.name, allow_line_again(entry)));
        }
        self.fits(entry)?;
        let mut said = Vec::new();
        let begin = format!(
            "ts_ms={} job={} event=exec repo={} program={} path={} size={} argv={} requester={}",
            now_ms(),
            run.code,
            entry.repo,
            entry.name,
            entry.path.display(),
            entry.size,
            step.digest(),
            run.requester
        );
        // every start has its line first
        self.audit(&begin, &mut said).map_err(|why| format!("the step did not start: its audit line cannot be written ({why})"))?;
        let mut log = fs::OpenOptions::new().append(true).open(run.log).map_err(|e| format!("{}: {e}", run.log.display()))?;
        for note in &said {
            let _ = writeln!(log, "azci: {note}");
        }
        let _ = writeln!(log, "azci: native step: {} is {} ({} bytes), asked by {}", entry.name, entry.path.display(), entry.size, run.requester);
        if step.wants_kvm() && !entry.beside.contains(&Beside::Kvm) {
            let _ = writeln!(log, "azci: the step starts a guest system, and {} has no /dev/kvm. On the node, run: {} --with kvm", entry.name, allow_line_again(entry));
        }
        let (around, mut start) = self.around(step, entry, run, cancel, &mut |line| {
            // drop: a line of the log less, and the step goes on
            let _ = writeln!(log, "azci: {line}");
        })?;
        let began = Instant::now();
        let finder = step.until_line.as_deref().map(|text| Arc::new(Finder::new(text)));
        let (matched, cut) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        // nobody copies what the program prints before this
        let begins = log.metadata().map_or(0, |log| log.len());
        let copied = || -> Result<(io::PipeWriter, thread::JoinHandle<()>), String> {
            let (here, there) = io::pipe().map_err(|e| format!("{}: a pipe for its output: {e}", entry.name))?;
            let copy = fs::OpenOptions::new().append(true).open(run.log).map_err(|e| format!("{}: {e}", run.log.display()))?;
            Ok((there, pump(here, copy, run.hidden.to_vec(), finder.clone(), matched.clone(), cut.clone())))
        };
        let ((out, copies_out), (errors, copies_errors)) = (copied()?, copied()?);
        start.prints(out, errors);
        let pumps = [copies_out, copies_errors];
        // the ends of the pipes on the side of the program close with the step, which goes into this call
        let ended = around.run(start, limit, &|| cancel() || matched.load(Ordering::Relaxed));
        // whatever the program left running ends here
        drop(around);
        let drained = Instant::now();
        while pumps.iter().any(|p| !p.is_finished()) && drained.elapsed() < DRAIN {
            thread::sleep(POLL);
        }
        if let BoxEnd::NotStarted(why) = &ended {
            return Err(format!("{}: {why}", entry.name));
        }
        // a log whose length is not known is searched to its end
        let printed = Printed::Between(begins, log.metadata().map_or(u64::MAX, |log| log.len()));
        let ms = began.elapsed().as_millis() as u64;
        let seen = matched.load(Ordering::Relaxed);
        if cut.load(Ordering::Relaxed) {
            let _ = writeln!(log, "azci: a line of the output was over {MOST_LINE} bytes and was matched in pieces");
        }
        let done = Done { printed, ..judge(step, &ended, seen, limit, ms) };
        let _ = writeln!(log, "azci: native step ended: {}", done.why);
        let end = format!("ts_ms={} job={} event=done program={} exit={} ms={ms}", now_ms(), run.code, entry.name, done.exit.map_or("none".to_string(), |c| c.to_string()));
        let mut late = Vec::new();
        if let Err(why) = self.audit(&end, &mut late) {
            let _ = writeln!(log, "azci: the end line of the audit cannot be written ({why})");
        }
        for note in late {
            let _ = writeln!(log, "azci: {note}");
        }
        Ok(done)
    }

    /// Puts the walls up for a program of the list, with the step that starts it.
    fn around(&self, step: &Step, entry: &Entry, run: &Run, cancel: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<(Around, own_box::Step), String> {
        match self.walls {
            Walls::Box => {
                let program = own_box::listed::Program { store: &self.root, job: run.job, work: run.work, repo: &entry.repo, name: &entry.name, path: &entry.path, beside: &entry.beside, stop: cancel };
                let standing = own_box::listed::Standing::up(&program, say).map_err(|why| format!("{} did not start: {why}", entry.name))?;
                let start = standing.step(&entry.name, &step.args);
                Ok((Around::Box(Box::new(standing)), start))
            }
            #[cfg(all(test, unix))]
            Walls::OfATest => Ok((Around::OfATest, own_box::Step::of(Ok(tests::command_of(self, step, entry, run))))),
        }
    }
}

/// What the end of the step means for the job.
fn judge(step: &Step, ended: &BoxEnd, seen: bool, limit: Duration, ms: u64) -> Done {
    let done = |status, exit, signal, why: String| Done { status, exit, signal, full: None, why, printed: Printed::NotKnown };
    let wants = step.until_line.as_deref();
    let showed = || format!("the line {:?} showed after {ms} ms", wants.unwrap_or(""));
    // what the program says of itself when it ended
    let by_itself = |code: Option<i32>, signal: Option<i32>| match (wants, seen, code) {
        (Some(_), true, _) => done(Status::Passed, Some(0), None, format!("the line showed, then the program ended after {ms} ms")),
        (Some(text), false, _) => done(Status::Failed, Some(code.filter(|c| *c != 0).unwrap_or(1)), signal, format!("the program ended ({}) before a line with {text:?} showed", how(code, signal))),
        (None, _, Some(0)) => done(Status::Passed, Some(0), None, format!("exit 0 after {ms} ms")),
        (None, _, _) => done(Status::Failed, code, signal, format!("the program ended: {}", how(code, signal))),
    };
    let used_up = |full: Full| Done { full: Some(full), ..done(Status::Failed, None, None, full.text()) };
    match ended {
        BoxEnd::Passed => by_itself(Some(0), None),
        BoxEnd::Code(code) => by_itself(Some(i32::from(code.get())), None),
        BoxEnd::Signal(signal) => by_itself(None, Some(*signal)),
        // what is left of a step after the kernel ended a process of it says nothing, also when the line showed
        BoxEnd::Limit(Limit::Memory { megabytes }) => used_up(Full::Memory(*megabytes)),
        BoxEnd::Limit(Limit::MachineFull { .. }) => used_up(Full::Disk),
        BoxEnd::Cancelled | BoxEnd::Limit(Limit::StepTime { .. }) if seen => done(Status::Passed, Some(0), None, format!("{}, and the program was ended", showed())),
        BoxEnd::Limit(Limit::StepTime { .. }) => done(Status::Failed, Some(crate::system::LIMIT_EXIT), None, format!("the step limit of {} s ended it", limit.as_secs())),
        BoxEnd::Limit(limit @ (Limit::JobTime { .. } | Limit::Log { .. } | Limit::Disk { .. } | Limit::Files { .. } | Limit::SharedObjects { .. } | Limit::NotCounted(_))) => {
            done(Status::Failed, Some(crate::system::LIMIT_EXIT), None, limit.to_string())
        }
        BoxEnd::Cancelled | BoxEnd::TakenBack(_) => done(Status::Cancelled, None, None, "a request to cancel ended it".to_string()),
        BoxEnd::NotStarted(why) => done(Status::Failed, Some(127), None, why.to_string()),
        BoxEnd::NoAnswer(why) => done(Status::Failed, None, None, why.to_string()),
    }
}

fn how(code: Option<i32>, signal: Option<i32>) -> String {
    match (code, signal) {
        (Some(code), _) => format!("exit {code}"),
        (None, Some(signal)) => format!("signal {signal}"),
        (None, None) => "the exit code is unknown".to_string(),
    }
}

/// Copies a pipe into the log, line by line, with the secrets masked, and looks for the line the step waits for. A line is read in
/// pieces of at most `MOST_LINE` bytes.
fn pump(from: io::PipeReader, mut log: fs::File, hidden: Vec<String>, finder: Option<Arc<Finder>>, matched: Arc<AtomicBool>, cut: Arc<AtomicBool>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = io::BufReader::new(from);
        let mut line = Vec::new();
        loop {
            line.clear();
            match (&mut reader).take(MOST_LINE as u64).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if line.len() == MOST_LINE && !line.ends_with(b"\n") {
                cut.store(true, Ordering::Relaxed);
            }
            if finder.as_ref().is_some_and(|finder| finder.found_in(&line)) {
                matched.store(true, Ordering::Relaxed);
            }
            let _ = log.write_all(&secrets::mask(&line, &hidden));
        }
    })
}

// ---------------------------------------------------------------------------------------------
// the job

/// The part of the supervisor of a job whose command is a native step. Returns how the job ended.
pub fn supervise(store: &Store, job: &Job, hidden: &[String]) -> Done {
    supervise_in(&Place::of(store), store, job, hidden)
}

fn supervise_in(place: &Place, store: &Store, job: &Job, hidden: &[String]) -> Done {
    let started = (|| -> Result<Done, String> {
        let spec = job.read_spec()?;
        let step = Step::parse(&spec.command)?;
        let repo = crate::native_policy::repo_of_job(&job.dir);
        crate::native_policy::check_here(&store.root, repo.as_deref())?;
        let entry = place.allowed(&step, repo.as_deref())?;
        let requester = fs::read_to_string(job.dir.join("origin")).map(|t| t.trim().to_string()).unwrap_or_else(|_| "unrecorded".to_string());
        if !spec.tools.is_empty() || !spec.packages.is_empty() {
            if let Ok(mut log) = fs::OpenOptions::new().append(true).open(job.log_path()) {
                let _ = writeln!(log, "azci: the tools and packages of the job are for steps in Wasmer; a native step runs the program of the list");
            }
        }
        let run = Run { code: job.code.text(), job: &job.dir, work: &job.work(), log: &job.log_path(), hidden, requester: &requester };
        place.run(&step, &entry, &run, &|| job.cancel_requested())
    })();
    match started {
        Ok(done) => done,
        Err(why) => {
            if let Ok(mut log) = fs::OpenOptions::new().append(true).open(job.log_path()) {
                let _ = writeln!(log, "AzCI: {why}");
            }
            Done { status: Status::Failed, exit: Some(127), signal: None, full: None, printed: Printed::NotStarted(why.clone()), why }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// what a node says about its list, and what the plan and the check say about a step

/// The words of a note of the check that a program of a `@linux` step is on a node's list: `reason_of` reads them (lower case).
pub static NOTE_MARK: &str = "runs natively only on a node that listed it";

/// The names that the list of the store at `root` holds for the jobs of `repo`; a list that is refused counts as empty.
pub fn names_for(root: &Path, repo: &str) -> BTreeSet<String> {
    names(root, Of::Repo(repo))
}

fn names(root: &Path, of: Of<'_>) -> BTreeSet<String> {
    read(root).0.linux.into_iter().filter(|entry| of.holds(&entry.repo)).map(|entry| entry.name).collect()
}

/// The names on the list of the store of this user, for whatever repository. Another machine that asks learns no name of a repository; whether the step
/// runs is decided here once the job is here ([`Place::allowed`]).
pub fn names_here() -> BTreeSet<String> {
    Store::default_root().map(|root| names(&root, Of::EachRepo)).unwrap_or_default()
}

/// The line `azci __facts` adds: the names only, in order, a comma between them.
pub fn facts_line(names: &BTreeSet<String>) -> String {
    format!("native_linux={}\n", names.iter().map(String::as_str).collect::<Vec<_>>().join(","))
}

/// The names in the value of the line `native_linux=` of a node; a word that is malformed or refused is left out.
pub fn names_of_facts(value: &str) -> BTreeSet<String> {
    value.split(',').map(str::trim).filter(|name| valid_name(name).is_ok() && !refused(name)).map(String::from).collect()
}

/// The names in the answer of `azci __facts`: its line `native_linux=...`.
pub fn names_in_facts(text: &str) -> BTreeSet<String> {
    text.lines().find_map(|line| line.strip_prefix("native_linux=")).map(names_of_facts).unwrap_or_default()
}

/// The program that the words after `@linux` name: the first word after the flags of the step.
pub fn program_in(words: &[String]) -> Option<String> {
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--until-line" | "--timeout" => {
                words.next();
            }
            _ => return valid_name(word).ok().map(|()| word.clone()),
        }
    }
    None
}

/// The program a step command names, for a command that is a native step.
pub fn program_of(command: &str) -> Option<String> {
    if !is_step(command) {
        return None;
    }
    Step::parse(command).ok().map(|step| step.program)
}

/// The note of the check for a program of a `@linux` step.
pub fn check_note(program: &str) -> String {
    format!("linux program {program}: {NOTE_MARK}: {}", allow_line(program))
}

/// The note of the check for a program of a `@linux` step that starts a guest with KVM: the node needs the program on its list and
/// `/dev/kvm`.
pub fn check_note_kvm(program: &str) -> String {
    format!("linux program {program}: {NOTE_MARK}, and the step {} (only a node with kvm = true takes it): {} --with kvm", crate::kvm::MARK, allow_line(program))
}

/// What the plan says about a node whose list lacks the program of the job.
pub fn plan_note(program: &str) -> String {
    format!("a step runs {MARK} {program}: only a node that listed {program} takes the job ({})", allow_line(program))
}

/// What a split says about a step whose program every node left off its list.
pub fn split_note(program: &str) -> String {
    format!("no node listed {program}: on a node, run {}", allow_line(program))
}

/// The text of `azci native list`.
pub fn list_text(list: &List, why: Option<&str>) -> String {
    let mut lines = vec![format!("Rule of this node: {SENTENCE}.")];
    if let Some(why) = why {
        lines.push(format!("the list of this node counts as empty: {why}"));
    }
    lines.push(format!("@macos steps: {}", if list.macos.is_some() { "on" } else { "off (azci native allow macos, on a Mac)" }));
    if list.macos.is_some() && cfg!(target_os = "macos") {
        lines.extend(crate::native::lines_of_lane(list));
    }
    lines.push(format!("@linux programs on the list: {} ({})", list.linux.len(), allow_line("PROGRAM")));
    for entry in &list.linux {
        let beside: String = entry.beside.iter().map(|one| format!(", with {}", one.text())).collect();
        lines.push(format!("{} for {} is {} ({} bytes){beside}", entry.name, entry.repo, entry.path.display(), entry.size));
    }
    lines.push("jobs of a repository with --native: after its line \"native\" is approved (azci config approve, in a checkout of it)".to_string());
    lines.join("\n")
}

#[cfg(test)]
#[path = "native_linux_test.rs"]
mod tests;
