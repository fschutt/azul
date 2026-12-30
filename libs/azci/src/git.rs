//! Every git that azci starts. The gate `scripts/ci/git_gate.py` refuses one that is started in any other file.
//!
//! A repository can name programs that git starts: a watcher of files, hooks, filters of `.gitattributes`, a program for differences, signatures,
//! logins or ssh, a file with more of them. `azci run` works in repositories of others, on the machine of a person. So git never sees the settings of a
//! repository, of the person or of the machine. [`Repository::at`] finds the repository itself and reads its settings as data ([`Settings`]). It makes a
//! folder of its own that git takes for the repository: with settings that azci wrote, and with the way to the objects, the refs and the index of the real one.
//! What git writes there (new objects) goes with the folder.
//!
//! No git here opens a connection, with these exceptions: [`Source`] names what is fetched from. With [`Source::Public`] and [`Source::Here`] there is no
//! login; with [`Source::Person`] there are the logins of the person, by one of the helpers in [`Helper`].
//!
//! A submodule is a repository with settings of its own, and `git status`, `git diff`, `git add` and `git fetch` start a git in it, whatever the settings
//! here say. The first two get [`NOT_IN_SUBMODULES`], a fetch gets [`FETCH`], and `git add` of a checkout is not used.

use std::{
    collections::BTreeSet,
    ffi::{OsStr, OsString},
    fmt, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use azlin_run_program::{Cap, End, Env, Input, Output, Program, Run, Time, Zeroizing};

use crate::{
    git_config::{Fault, Setting, Settings},
    owner::{self, Account},
};

/// For `git status` and `git diff`: a submodule is judged by the commit it is at, and no git looks into its files.
pub static NOT_IN_SUBMODULES: &str = "--ignore-submodules=dirty";
/// The first words of a fetch: nothing is fetched in submodules, and nothing is tidied up behind it.
pub static FETCH: [&str; 4] = ["fetch", "--quiet", "--no-recurse-submodules", "--no-auto-gc"];

/// The most that is read of a settings file, and of the small files that name a folder or a commit.
const LARGEST_SETTINGS: u64 = 4 << 20;
const LARGEST_NAME: u64 = 16 << 10;
/// The most addresses of the remotes of one repository. A rule of the settings can make a long one of each: `insteadOf`.
const MOST_ADDRESSES: usize = 10_000;
/// What another git left behind that was ended while it wrote a ref of azci.
const STALE: Duration = Duration::from_secs(60);
/// The parts of a split index that are taken along.
const MOST_INDEX_PARTS: usize = 64;
/// The most bytes of an index that is copied. A link to it costs nothing.
const LARGEST_INDEX: u64 = 1 << 30;
/// The most bytes of the list of what was checked out before.
const LARGEST_LOG: u64 = 256 << 20;

/// Why there is no answer of git.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The folder is in no repository.
    NoRepository(PathBuf),
    /// Something of the repository cannot be read, or it is not what git writes there.
    Broken { at: PathBuf, why: String },
    /// The settings of the repository are no settings.
    Settings { at: PathBuf, fault: Fault },
    /// The repository keeps its refs in a table, and this is not done there.
    RefTable { at: PathBuf, what: OfATable },
    /// It belongs to this other user of the machine. git does not open it either.
    OfAnother { at: PathBuf, owner: Account },
    /// The system does not say whom it belongs to, so it is taken for one of somebody else.
    OwnerNotRead { at: PathBuf, why: String },
    /// The `.git` of the folder `made` leads to a repository that does not know this folder: whoever sent the folder can have written that.
    LeadsAway { made: PathBuf, to: PathBuf },
    /// The settings say that it is kept in a way that this file does not know.
    Newer { at: PathBuf, what: String },
    /// There is no git on this machine.
    NoGit,
    /// The git of this machine is older than what follows needs.
    OldGit(String),
    NotStarted(String),
    /// git ended with a failure: the first word after `git`, its exit code and what it said.
    Ended { word: String, code: Option<i32>, said: String },
    /// The same in a clone that was made without all of its files: it can be that git lacks one.
    EndedInPartialClone { word: String, said: String },
    /// Another program holds the lock of what has to be written.
    Busy(PathBuf),
    /// The files of this commit would fill the disk. A small commit can name one large file many times.
    NoRoom { id: String, bytes: u64, free: u64 },
}

/// A file of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InCommit {
    pub path: String,
    /// The object with its bytes.
    pub id: String,
    /// `None`: git has the name and not the file.
    pub bytes: Option<u64>,
}

/// What is not done in a repository that keeps its refs in a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfATable {
    /// Reading a worktree of it.
    Worktree,
    /// Writing a ref.
    Write,
}

impl fmt::Display for Trouble {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::NoRepository(at) => write!(to, "{} is in no git repository", at.display()),
            Trouble::Broken { at, why } => write!(to, "{}: {why}", at.display()),
            Trouble::Settings { at, fault } => write!(to, "{}: {fault}", at.display()),
            Trouble::RefTable { at, what: OfATable::Worktree } => write!(to, "{}: azci does not read a worktree of a repository whose refs are in a table (extensions.refStorage)", at.display()),
            Trouble::RefTable { at, what: OfATable::Write } => write!(to, "{}: azci writes no ref into a repository whose refs are in a table (extensions.refStorage)", at.display()),
            Trouble::OfAnother { at, owner } => {
                write!(to, "{} belongs to another user of this machine ({owner}). If you trust it: git config --global --add safe.directory '{}'", at.display(), at.display())
            }
            Trouble::OwnerNotRead { at, why } => {
                write!(to, "whom {} belongs to cannot be read ({why}). If you trust it: git config --global --add safe.directory '{}'", at.display(), at.display())
            }
            Trouble::LeadsAway { made, to: other } => {
                write!(
                    to,
                    "the .git of {} leads to {}, which does not name this folder. For a worktree that was moved: git worktree repair. If you trust it: git config --global --add safe.directory '{}'",
                    made.display(),
                    other.display(),
                    made.display()
                )
            }
            Trouble::Newer { at, what } => write!(to, "{}: azci does not know this kind of repository ({what})", at.display()),
            Trouble::NoGit => write!(to, "this machine has no git"),
            Trouble::OldGit(version) => write!(to, "git {version} reads the settings of the person where it must not: git 2.32 or newer is needed"),
            Trouble::NotStarted(why) => write!(to, "git: {why}"),
            Trouble::Ended { word, code: _, said } if said.is_empty() => write!(to, "git {word} failed"),
            Trouble::Ended { word, code: _, said } => write!(to, "git {word}: {said}"),
            Trouble::EndedInPartialClone { word, said } => {
                write!(to, "git {word}: {said} (this clone was made without all of its files, and azci fetches none on the way: `git fetch --refetch --no-filter` gets them)")
            }
            Trouble::Busy(at) => write!(to, "{} is there: another program writes this just now", at.display()),
            Trouble::NoRoom { id, bytes, free } => {
                write!(to, "the files of the commit {} are {}, and the disk has {} free: azci uses at most half of that", crate::textfmt::id8(id), crate::textfmt::size(*bytes), crate::textfmt::size(*free))
            }
        }
    }
}

impl From<Trouble> for String {
    fn from(trouble: Trouble) -> String {
        trouble.to_string()
    }
}

fn not_started(e: &io::Error) -> Trouble {
    if e.kind() == io::ErrorKind::NotFound { Trouble::NoGit } else { Trouble::NotStarted(e.to_string()) }
}

fn broken(at: &Path) -> impl Fn(io::Error) -> Trouble + '_ {
    move |e| Trouble::Broken { at: at.to_path_buf(), why: e.to_string() }
}

// ---------------------------------------------------------------------------------------------------------------
// the one start

/// What a git may reach outside of the folders it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    Nothing,
    /// A repository of this machine that this file opened.
    Files,
    /// The servers of the world, without a login.
    Public,
    /// The servers that the person can reach, with the logins of the person.
    Person,
    /// Nothing but the settings of the person, which are printed.
    Settings,
}

impl Reach {
    /// The ways that git may take. The variable is stronger than any setting.
    fn ways(self) -> &'static str {
        match self {
            Reach::Nothing | Reach::Settings => "none",
            Reach::Files => "file",
            Reach::Public => "https",
            Reach::Person => "https:http:ssh:git",
        }
    }

    /// Whether a variable that begins with `GIT_` stays. The person can have named a program for ssh or for a login in the environment of azci; no
    /// repository can.
    fn keeps(self, name: &str) -> bool {
        match self {
            Reach::Nothing | Reach::Files => false,
            Reach::Public => ["GIT_SSL_CAINFO", "GIT_SSL_CAPATH"].contains(&name),
            Reach::Person => {
                ["GIT_SSL_CAINFO", "GIT_SSL_CAPATH", "GIT_SSL_CERT", "GIT_SSL_KEY", "GIT_SSL_NO_VERIFY", "GIT_SSH", "GIT_SSH_COMMAND", "GIT_SSH_VARIANT", "GIT_ASKPASS"].contains(&name)
            }
            Reach::Settings => name.starts_with("GIT_CONFIG"),
        }
    }
}

/// Every start of git goes through here: no settings of the machine or of the person, no variable that names another repository, a file for its output, a
/// program or a setting, no question on the terminal, nothing fetched that is missing, and only the ways of `reach`.
fn started(reach: Reach) -> Command {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("GIT_") && !reach.keeps(&upper) {
            command.env_remove(&name);
        }
    }
    // a part of PATH that is no whole way means the folder that azci was started in: a repository can have a file there that is called git
    if let Some(path) = std::env::var_os("PATH").filter(|path| std::env::split_paths(path).any(|part| !part.is_absolute())) {
        if let Ok(path) = std::env::join_paths(std::env::split_paths(&path).filter(|part| part.is_absolute())) {
            // an empty one means the same folder again
            command.env("PATH", if path.is_empty() && cfg!(unix) { OsString::from("/usr/bin:/bin") } else { path });
        }
    }
    let none = if cfg!(windows) { "NUL" } else { "/dev/null" };
    match reach {
        Reach::Settings => {}
        Reach::Person => {
            command.env("GIT_CONFIG_GLOBAL", none).env("GIT_CONFIG_NOSYSTEM", "1");
        }
        Reach::Nothing | Reach::Files | Reach::Public => {
            // an old git does not know the first one, and finds no settings and no logins in this home either
            command.env("GIT_CONFIG_GLOBAL", none).env("GIT_CONFIG_NOSYSTEM", "1").env("HOME", none).env("XDG_CONFIG_HOME", none).env_remove("SSH_ASKPASS");
        }
    }
    command
        .env("GIT_ALLOW_PROTOCOL", reach.ways())
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    command
}

/// Names the repository to a git, so that it looks for none.
fn names(command: &mut Command, folder: &Path, files: Option<&Path>) {
    command.env("GIT_DIR", folder);
    if let Some(files) = files {
        command.env("GIT_WORK_TREE", files);
    }
}

/// Runs a program that cannot write a larger file. Its arguments are the limit, the program and the words of the program.
static WITH_SMALL_FILES: &str = "ulimit -f \"$1\" && shift && exec \"$@\"";

/// The same git, held to files not larger than `most` bytes: a hostile repository does not fill the disk. Windows has no such limit.
pub fn held(command: Command, most: u64) -> Command {
    if cfg!(not(unix)) {
        return command;
    }
    let mut held = Command::new("sh");
    // the unit of the limit is 512 bytes
    held.arg("-c").arg(WITH_SMALL_FILES).arg("sh").arg((most / 512).to_string()).arg(command.get_program()).args(command.get_args()).stdin(Stdio::null());
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => held.env(name, value),
            None => held.env_remove(name),
        };
    }
    held
}

/// Runs a git of this file: what it printed. It ends after [`LONGEST`] and at [`MOST_PRINTED`]: a file of a repository can be a pipe that nobody writes
/// to, and 144 KB of folders in folders can name a million files.
pub fn out(command: &mut Command) -> Result<Vec<u8>, Trouble> {
    read_within(command, Input::Closed, LONGEST)
}

/// How long a git may work. It is there for one that would never end: in this time git reads and packs some 100 GB.
const LONGEST: Duration = Duration::from_secs(30 * 60);
/// The most that such a git prints: a list with a line for each file of a very large checkout is a tenth of it.
const MOST_PRINTED: usize = 256 << 20;

/// Runs a git of this file that reads `input`: what it printed.
///
/// git answers while it still reads. Whoever writes all of the input first and reads after that waits without end once both pipes are full, for example
/// at `check-attr` with some thousand names of files. Here both go on at the same time.
pub fn fed(command: &Command, input: &[u8]) -> Result<Vec<u8>, Trouble> {
    read_within(command, Input::Bytes(Zeroizing::new(input.to_vec())), LONGEST)
}

fn read_within(command: &Command, input: Input, longest: Duration) -> Result<Vec<u8>, Trouble> {
    let env = Env::WholeOfThePerson { because: "`started` has taken out what git must not get, and that is taken out below" };
    let mut run = Run::new(Program::named(&command.get_program().to_string_lossy()), command.get_args(), env, Time::AtMost(longest));
    for (name, value) in command.get_envs() {
        run = match value {
            Some(value) => run.variable(name, value),
            None => run.without(name),
        };
    }
    if let Some(folder) = command.get_current_dir() {
        run = run.folder(folder);
    }
    // half a list would be taken for all of it
    let whole = Output::Kept(Cap::first(MOST_PRINTED).ends_over());
    let ran = run.input(input).out(whole).run().map_err(|why| not_started(&why.into()))?;
    let ended = |code, said| Trouble::Ended { word: word_of(command), code, said };
    match ran.end {
        End::Code(0) => match ran.out.whole() {
            Ok(_) => Ok(ran.out.bytes),
            Err(rest) => Err(ended(Some(0), format!("not all of its answer was read ({rest:?})"))),
        },
        End::Code(code) => Err(ended(Some(code), ran.err.text().trim().to_string())),
        end @ (End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_)) => Err(ended(None, format!("it {end}"))),
    }
}

/// [`out`] as text without the blanks around it.
pub fn line(command: &mut Command) -> Result<String, Trouble> {
    out(command).map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
}

/// What git is asked to do: the first word that is no option and no value of one.
pub fn word_of(command: &Command) -> String {
    let mut words = command.get_args();
    while let Some(word) = words.next() {
        match word.to_str() {
            Some("-C" | "-c") => drop(words.next()),
            Some(word) if word.starts_with('-') => {}
            _ => return word.to_string_lossy().into_owned(),
        }
    }
    String::new()
}

// ---------------------------------------------------------------------------------------------------------------
// the version

/// The version of the git of this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    text: String,
    /// `None`: it is not written as every git writes it.
    number: Option<(u32, u32)>,
}

impl Version {
    fn of(said: &str) -> Version {
        let text = said.trim().strip_prefix("git version ").unwrap_or(said.trim()).to_string();
        let mut parts = text.split(|sign: char| !sign.is_ascii_digit()).map(str::parse::<u32>);
        let number = match (parts.next(), parts.next()) {
            (Some(Ok(major)), Some(Ok(minor))) => Some((major, minor)),
            _ => None,
        };
        Version { text, number }
    }

    /// Whether it leaves the settings of the person out when it is told to.
    fn obeys(&self) -> bool {
        self.number.is_some_and(|number| number >= (2, 32))
    }
}

pub fn version() -> Result<Version, Trouble> {
    line(started(Reach::Nothing).arg("--version")).map(|said| Version::of(&said))
}

// ---------------------------------------------------------------------------------------------------------------
// the settings of the person, as data

/// Where the settings of the person say that a program is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    /// Where git looks for it.
    Named,
    /// This file. A service of the system does not look where a terminal does, so the whole way counts.
    File(String),
}

impl Place {
    /// `text` is a word of a shell. `None`: a way that means another file in another folder, or one with signs that this file does not write for a shell.
    fn of(text: &str) -> Option<Place> {
        let text = text.trim();
        let quoted = ['"', '\''].into_iter().find_map(|sign| text.strip_prefix(sign)?.strip_suffix(sign));
        let path = quoted.map_or_else(|| text.replace("\\ ", " "), str::to_string);
        if !path.contains(['/', '\\']) {
            return Some(Place::Named);
        }
        let is_plain = path.chars().all(|sign| sign.is_alphanumeric() || " ._-+/:()".contains(sign) || (cfg!(windows) && sign == '\\'));
        (is_plain && Path::new(&path).is_absolute()).then_some(Place::File(path))
    }
}

/// A program that git asks for a login. These and no others are started, by their name: whatever else the settings of the person name is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Helper {
    /// The ones named before do not count.
    Reset,
    /// One that comes with git or is installed beside it: `git-credential-NAME`.
    Known(&'static str, Place),
    /// One that keeps logins in a file or in memory, with its plain arguments.
    Keeps(&'static str, String),
    /// `gh auth git-credential`
    Gh(Place),
}

impl Helper {
    fn of(value: &str) -> Option<Helper> {
        let value = value.trim();
        if value.is_empty() {
            return Some(Helper::Reset);
        }
        let name_in = |path: &str| {
            let name = path.trim_matches(['"', '\'']).rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
            name.strip_suffix(".exe").unwrap_or(&name).to_string()
        };
        if let Some(line) = value.strip_prefix('!') {
            return line.strip_suffix(" auth git-credential").filter(|program| name_in(program.trim()) == "gh").and_then(Place::of).map(Helper::Gh);
        }
        let named = |text: &str| {
            let name = name_in(text);
            let name = name.strip_prefix("git-credential-").unwrap_or(&name);
            ["osxkeychain", "manager", "manager-core", "libsecret", "wincred"].into_iter().find(|known| *known == name)
        };
        if let Some(name) = named(value) {
            return Place::of(value).map(|place| Helper::Known(name, place));
        }
        let (program, arguments) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
        let is_plain = arguments.chars().all(|sign| sign.is_ascii_alphanumeric() || " _-./=~".contains(sign));
        let keeper = ["store", "cache"].into_iter().find(|known| *known == name_in(program).trim_start_matches("git-credential-"));
        keeper.filter(|_| is_plain).map(|name| Helper::Keeps(name, arguments.trim().to_string()))
    }

    fn written(&self) -> String {
        match self {
            Helper::Reset => String::new(),
            Helper::Known(name, Place::Named) => (*name).to_string(),
            Helper::Known(_, Place::File(file)) => format!("!'{file}'"),
            Helper::Keeps(name, arguments) => format!("{name} {arguments}").trim_end().to_string(),
            Helper::Gh(Place::Named) => "!gh auth git-credential".to_string(),
            Helper::Gh(Place::File(file)) => format!("!'{file}' auth git-credential"),
        }
    }

    /// Whether the program lies in one of these folders: the settings of a person do not name a program in a repository of somebody else.
    fn is_in(&self, folders: &[&Path]) -> bool {
        match self {
            Helper::Known(_, Place::File(file)) | Helper::Gh(Place::File(file)) => {
                let file = fs::canonicalize(file).map_or_else(|_| PathBuf::from(file), plain);
                folders.iter().any(|folder| file.starts_with(folder))
            }
            Helper::Reset | Helper::Known(_, Place::Named) | Helper::Gh(Place::Named) | Helper::Keeps(..) => false,
        }
    }
}

/// What is taken from the settings of the person for a server: names and values that start nothing.
static OF_A_SERVER: [(&str, &[&str]); 2] = [
    ("credential", &["username", "usehttppath", "provider", "credentialstore", "githubauthmodes", "gitlabauthmodes", "msauthflow", "azreposcredentialtype"]),
    ("http", &["proxy", "proxyauthmethod", "proxysslcainfo", "sslcainfo", "sslcapath", "sslbackend", "sslverify", "sslversion", "sslcert", "sslkey", "version", "extraheader", "emptyauth", "schannelcheckrevoke", "schannelusesslcainfo", "postbuffer"]),
];

/// The settings of the person and of the machine for the repository `folder`, printed by git: it reads the files that they are in and obeys none of
/// them. A file that counts for some repositories only (`includeIf`) is chosen by the way to the repository, its branch or the addresses of its
/// remotes. So git gets the real folder, and in place of the settings in it (`GIT_COMMON_DIR`) ones that have these addresses and nothing else.
fn of_the_person(folder: &Path, real: &Settings) -> Result<Settings, Trouble> {
    let (_shadow, mut command) = question_of_the_person(folder, real)?;
    Ok(Settings::listed(&String::from_utf8_lossy(&out(&mut command)?)))
}

/// The git that prints them, and the folder that it needs.
fn question_of_the_person(folder: &Path, real: &Settings) -> Result<(Shadow, Command), Trouble> {
    let shadow = Shadow::new()?;
    let mut known = Settings::default();
    // git asks for the addresses of all remotes together, and prints the name of the remote before each
    let urls = real.0.iter().filter(|one| one.section == "remote" && one.part.is_some() && one.name == "url").filter_map(|one| one.value.as_deref());
    urls.for_each(|url| known.put("remote", Some("any"), "url", url));
    shadow.filled(&known, None, "ref: refs/heads/main\n")?;
    let refs = shadow.0.join("refs");
    fs::create_dir(&refs).map_err(broken(&refs))?;
    let mut command = started(Reach::Settings);
    command.env("GIT_DIR", folder).env("GIT_COMMON_DIR", &shadow.0).arg("--no-pager").arg("-C").arg(&shadow.0).args(["config", "--list", "-z"]);
    Ok((shadow, command))
}

/// The rules of settings that say one address for another: `[url "git@github.com:"] insteadOf = gh:`.
fn rules(settings: &Settings) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    for (base, all) in settings.by_part("url") {
        found.extend(all.into_iter().filter(|one| one.name == "insteadof").filter_map(|one| one.value.as_deref()).map(|start| (start, base)));
    }
    found
}

/// An address by these rules: the one with the longest start counts, as for git.
fn by_rules(address: &str, rules: &[(&str, &str)]) -> Option<String> {
    let (start, base) = rules.iter().filter(|(start, _)| address.starts_with(start)).max_by_key(|(start, _)| start.len())?;
    Some(format!("{base}{}", &address[start.len()..]))
}

/// An address like `gh:owner/name`, which means something by a rule of the person only, or by the settings of ssh.
fn is_short(address: &str) -> bool {
    !address.contains("://") && address.split_once(':').is_some_and(|(host, _)| !host.contains(['/', '@', '.']))
}

// ---------------------------------------------------------------------------------------------------------------
// the folder that git takes for the repository

/// A folder of azci in the folder for temporary files, for one use. It goes with this value.
#[derive(Debug)]
struct Shadow(PathBuf);

/// Counts the folders of this process.
static NUMBER: AtomicU64 = AtomicU64::new(0);
/// How the name of such a folder begins.
static SHADOW: &str = "azci-git-";
/// How often a name is looked for that nobody has.
const TRIES: usize = 100;
/// A folder of this age was left by an azci that was ended.
const LEFT: Duration = Duration::from_secs(2 * 24 * 60 * 60);

/// The end of a name that is most likely free: the same process number comes again after a while, in a container soon.
fn unused() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |at| at.as_nanos());
    format!("{}-{nanos}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed))
}

/// Takes the folders away that an azci left which was ended.
fn sweep(place: &Path) {
    for entry in fs::read_dir(place).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(SHADOW)) {
        let is_old = entry.metadata().is_ok_and(|meta| meta.is_dir() && meta.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LEFT)));
        if is_old {
            // drop: it can be the folder of another user, and nothing waits for the room
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Shadow {
    fn new() -> Result<Shadow, Trouble> {
        let place = std::path::absolute(std::env::temp_dir()).map_err(|e| Trouble::NotStarted(format!("the folder for temporary files: {e}")))?;
        for _ in 0..TRIES {
            let folder = place.join(format!("{SHADOW}{}", unused()));
            let mut maker = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
            // one that is there is not taken: it can be the work of somebody else
            match maker.create(&folder) {
                Ok(()) => {
                    // the first one of this process
                    if NUMBER.load(Ordering::Relaxed) == 1 {
                        sweep(&place);
                    }
                    return Ok(Shadow(folder));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(broken(&folder)(e)),
            }
        }
        Err(Trouble::Busy(place))
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) -> Result<(), Trouble> {
        let file = self.0.join(name);
        fs::write(&file, text).map_err(broken(&file))
    }

    /// Writes what every repository has. `objects`: the folder with the objects of the real one.
    fn filled(&self, settings: &Settings, objects: Option<&Path>, head: &str) -> Result<(), Trouble> {
        for name in ["objects", "objects/info", "info"] {
            let folder = self.0.join(name);
            fs::create_dir(&folder).map_err(broken(&folder))?;
        }
        if let Some(objects) = objects {
            let text = objects.to_str().filter(|text| !text.contains(['\n', '\r']) && !text.starts_with(['#', '"']));
            let text = text.ok_or_else(|| Trouble::Broken { at: objects.to_path_buf(), why: "git cannot be told a folder of this name".to_string() })?;
            self.write("objects/info/alternates", format!("{text}\n"))?;
        }
        self.write("HEAD", head)?;
        self.write("config", settings.written())
    }

    /// Lets `name` here be what `real` is there, also when it comes later. Where a link is not possible it is a copy of now.
    fn shows(&self, name: &str, real: &Path) -> Result<(), Trouble> {
        let own = self.0.join(name);
        #[cfg(unix)]
        return std::os::unix::fs::symlink(real, &own).map_err(broken(&own));
        #[cfg(not(unix))]
        copied(real, &own)
    }
}

/// Gives git the index `from` at `to`: git writes the times of files into it when it only looks, and the index of the person stays as it is. A new one
/// takes the name and not the place of the old one, so a second name for the same file will do; on another disk it is a copy. The copy has the time of the
/// original: a file that is not older than its index is read again.
fn lent(from: &Path, to: &Path) -> Result<(), Trouble> {
    if fs::symlink_metadata(from).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return Ok(());
    }
    let from = real(from)?;
    if fs::hard_link(&from, to).is_ok() {
        // looked at under the new name, which is the one that git reads
        let is_file = fs::symlink_metadata(to).map_err(broken(to))?.is_file();
        return if is_file { Ok(()) } else { Err(Trouble::Broken { at: from, why: "not a file".to_string() }) };
    }
    copy_index(&from, to)
}

/// Copies an index with its time.
pub fn copy_index(from: &Path, to: &Path) -> Result<(), Trouble> {
    let mut old = opened(from)?.ok_or_else(|| Trouble::Broken { at: from.to_path_buf(), why: "it is gone".to_string() })?;
    let meta = old.metadata().map_err(broken(from))?;
    if meta.len() > LARGEST_INDEX {
        return Err(Trouble::Broken { at: from.to_path_buf(), why: format!("larger than {LARGEST_INDEX} bytes") });
    }
    let written = meta.modified().map_err(broken(from))?;
    // the copy is written also when nobody may write the original
    let mut new = fs::File::create(to).map_err(broken(to))?;
    io::copy(&mut old, &mut new).and_then(|_| new.set_modified(written)).map_err(broken(to))
}

impl Drop for Shadow {
    fn drop(&mut self) {
        // drop: links in it are taken away and not followed, and what stays is a few lines in the folder for temporary files
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(not(unix))]
fn copied(from: &Path, to: &Path) -> Result<(), Trouble> {
    match fs::symlink_metadata(from) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(broken(from)(e)),
        Ok(meta) if meta.is_dir() => {
            fs::create_dir(to).map_err(broken(to))?;
            for entry in fs::read_dir(from).map_err(broken(from))? {
                let entry = entry.map_err(broken(from))?;
                copied(&entry.path(), &to.join(entry.file_name()))?;
            }
            Ok(())
        }
        Ok(meta) if meta.is_file() => fs::copy(from, to).map(|_| ()).map_err(broken(to)),
        Ok(_) => Err(Trouble::Broken { at: from.to_path_buf(), why: "neither a file nor a folder".to_string() }),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the repository

/// The text of a small file; `None`: there is none.
fn small(file: &Path, most: u64) -> Result<Option<String>, Trouble> {
    let Some(open) = opened(file)? else { return Ok(None) };
    let mut bytes = Vec::new();
    open.take(most.saturating_add(1)).read_to_end(&mut bytes).map_err(broken(file))?;
    if bytes.len() as u64 > most {
        return Err(Trouble::Broken { at: file.to_path_buf(), why: format!("larger than {most} bytes") });
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// A file of a repository, open; `None`: there is none. What is looked at is the open file: another program can change what stands at the name.
fn opened(file: &Path) -> Result<Option<fs::File>, Trouble> {
    let open = match crate::fsio::open_to_read(file) {
        Ok(open) => open,
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(None),
        Err(e) => return Err(broken(file)(e)),
    };
    // a pipe would keep the reader waiting
    if open.metadata().map_err(broken(file))?.is_file() { Ok(Some(open)) } else { Err(Trouble::Broken { at: file.to_path_buf(), why: "not a file".to_string() }) }
}

/// The first line of a file that can be long; `None`: there is none.
fn first_line(file: &Path) -> Result<Option<String>, Trouble> {
    let Some(open) = opened(file)? else { return Ok(None) };
    let mut start = Vec::new();
    open.take(LARGEST_NAME).read_to_end(&mut start).map_err(broken(file))?;
    Ok(String::from_utf8_lossy(&start).lines().next().map(|line| format!("{line}\n")))
}

/// A path as git takes it: Windows writes `\\?\` before one that it has looked up.
fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")).filter(|text| !text.starts_with("UNC")) {
        Some(text) => PathBuf::from(text),
        None => path,
    }
}

fn real(path: &Path) -> Result<PathBuf, Trouble> {
    fs::canonicalize(path).map(plain).map_err(broken(path))
}

/// The repository that a folder is in.
struct Found {
    /// Where the files are; `None`: it has none, or the folder is inside of the repository itself.
    top: Option<PathBuf>,
    /// The folder of this checkout: its commit and its index.
    folder: PathBuf,
    /// The folder of the repository: its objects, refs and settings. It is the same one, except for a worktree.
    common: PathBuf,
}

/// The folder with the objects and refs of the repository `folder`, if it is one.
fn common_of(folder: &Path) -> Result<Option<PathBuf>, Trouble> {
    let head = folder.join("HEAD");
    // an old git made a link of it, to a ref of this repository
    let is_one = fs::read_link(&head).map_or_else(|_| fs::symlink_metadata(&head).is_ok_and(|meta| meta.is_file()), |to| to.starts_with("refs"));
    if !is_one {
        return Ok(None);
    }
    let common = match small(&folder.join("commondir"), LARGEST_NAME)? {
        Some(text) => real(&folder.join(text.trim_end_matches(['\n', '\r'])))?,
        None => folder.to_path_buf(),
    };
    Ok((common.join("objects").is_dir() && common.join("refs").is_dir()).then_some(common))
}

/// The disk that a folder is on: a repository on another one is not looked for, as git does it.
#[cfg(unix)]
fn disk_of(folder: &Path) -> Option<u64> {
    fs::metadata(folder).ok().map(|meta| std::os::unix::fs::MetadataExt::dev(&meta))
}

#[cfg(not(unix))]
fn disk_of(_folder: &Path) -> Option<u64> {
    None
}

/// Looks for the repository as git does: from the folder upwards the first `.git`, or a folder that is a repository itself. What the settings say about
/// the place of the files (`core.worktree`) does not count: the files are beside the `.git`.
fn found(from: &Path) -> Result<Found, Trouble> {
    let start = fs::canonicalize(from).map(plain).map_err(|_| Trouble::NoRepository(from.to_path_buf()))?;
    let disk = disk_of(&start);
    for at in start.ancestors().take_while(|at| disk_of(at) == disk) {
        let own = at.join(".git");
        let folder = match fs::metadata(&own) {
            Ok(meta) if meta.is_dir() => Some(real(&own)?),
            Ok(meta) if meta.is_file() => {
                let bad = || Trouble::Broken { at: own.clone(), why: "it names no repository".to_string() };
                let text = small(&own, LARGEST_NAME)?.ok_or_else(bad)?;
                let to = text.strip_prefix("gitdir:").map(|to| to.trim_start_matches(' ').trim_end_matches(['\n', '\r'])).filter(|to| !to.is_empty()).ok_or_else(bad)?;
                let folder = real(&at.join(to))?;
                // git takes no other one either
                let common = common_of(&folder)?.ok_or_else(bad)?;
                return Ok(Found { top: Some(at.to_path_buf()), folder, common });
            }
            Ok(_) => None,
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => None,
            Err(e) => return Err(broken(&own)(e)),
        };
        if let Some(folder) = folder {
            if let Some(common) = common_of(&folder)? {
                return Ok(Found { top: Some(at.to_path_buf()), folder, common });
            }
        }
        if let Some(common) = common_of(at)? {
            return Ok(Found { top: None, folder: at.to_path_buf(), common });
        }
    }
    Err(Trouble::NoRepository(from.to_path_buf()))
}

/// Refuses a repository of another user of the machine, as git does: who made it says what it holds. One of the system counts (root; on Windows the
/// administrators too), and so does one that the settings of the person name (`safe.directory`).
fn owned(found: &Found) -> Result<(), Trouble> {
    owned_by(found, &ours(found)?, &owner::of, &|named| Ok(is_safe(&of_the_person(&found.folder, &Settings::default())?, named)))
}

/// The accounts of who asks. Under `sudo` that is the user who typed it, too.
#[cfg(not(windows))]
fn ours(_found: &Found) -> Result<Vec<Account>, Trouble> {
    // a folder made just now belongs to who asks
    let new = Shadow::new()?;
    let me = owner::of(&new.0).map_err(broken(&new.0))?;
    let caller = std::env::var("SUDO_UID").ok().and_then(|text| text.parse::<u32>().ok()).filter(|_| me.is_of_the_system()).map(Account::user);
    Ok(std::iter::once(me).chain(caller).collect())
}

#[cfg(windows)]
fn ours(found: &Found) -> Result<Vec<Account>, Trouble> {
    let not_read = |why: io::Error| Trouble::OwnerNotRead { at: found.top.as_ref().unwrap_or(&found.folder).clone(), why: format!("azci does not know who runs it: {why}") };
    owner::me().map(|me| vec![me]).map_err(not_read)
}

/// The judgment of [`owned`]. An owner that cannot be read is nobody we know: it is refused like another user.
fn owned_by(found: &Found, ours: &[Account], owner: &dyn Fn(&Path) -> io::Result<Account>, is_named_safe: &dyn Fn(&Path) -> Result<bool, Trouble>) -> Result<(), Trouble> {
    let named = found.top.as_ref().unwrap_or(&found.folder);
    let link = found.top.as_ref().map(|top| top.join(".git"));
    for at in [found.top.as_ref(), link.as_ref(), Some(&found.folder), Some(&found.common)].into_iter().flatten() {
        let trouble = match owner(at) {
            Ok(owner) if owner.is_of_the_system() || ours.contains(&owner) => continue,
            Ok(owner) => Trouble::OfAnother { at: named.clone(), owner },
            Err(why) => Trouble::OwnerNotRead { at: named.clone(), why: format!("{}: {why}", at.display()) },
        };
        return if is_named_safe(named)? { Ok(()) } else { Err(trouble) };
    }
    Ok(())
}

/// Refuses a checkout whose `.git` leads to a repository that does not know it. An unpacked archive can hold such a `.git`, a link in it or a `commondir`:
/// a run there would read the private repository of the person that lies beside it.
fn stays(found: &Found, settings: &Settings, is_named_safe: &dyn Fn(&Path) -> Result<bool, Trouble>) -> Result<(), Trouble> {
    let made = found.top.as_ref().unwrap_or(&found.folder);
    let to = if is_known(found, settings)? { way_out(found)? } else { Some(if found.folder.starts_with(made) { found.common.clone() } else { found.folder.clone() }) };
    match to {
        Some(to) if !is_named_safe(made)? => Err(Trouble::LeadsAway { made: made.clone(), to }),
        Some(_) | None => Ok(()),
    }
}

/// Whether the repository belongs to the folder: it lies in it, or it names it. git writes the way back for a worktree (`gitdir`) and for a submodule
/// (`core.worktree`).
fn is_known(found: &Found, settings: &Settings) -> Result<bool, Trouble> {
    let Some(top) = &found.top else { return Ok(found.folder.starts_with(&found.common)) };
    if found.folder.starts_with(top) && found.common.starts_with(top) {
        return Ok(true);
    }
    let is_top = |at: &Path| fs::canonicalize(at).is_ok_and(|at| plain(at) == *top);
    if found.folder == found.common {
        return Ok(settings.last("core", None, "worktree").is_some_and(|to| is_top(&found.folder.join(to))));
    }
    if found.folder.parent() != Some(found.common.join("worktrees").as_path()) {
        return Ok(false);
    }
    let named = small(&found.folder.join("gitdir"), LARGEST_NAME)?.map(|text| found.folder.join(text.trim_end_matches(['\n', '\r'])));
    Ok(named.is_some_and(|own| own.file_name() == Some(".git".as_ref()) && own.parent().is_some_and(is_top)))
}

/// Where a link in the repository leads out of it. The links are looked for where git reads its objects, its refs and its settings.
fn way_out(found: &Found) -> Result<Option<PathBuf>, Trouble> {
    // how many folders are looked through: a ref is a file in folders in folders, and an object lies in a folder of `objects`
    const ALL: usize = usize::MAX;
    let parts = [("config", 0), ("packed-refs", 0), ("shallow", 0), ("reftable", 0), ("objects", 1), ("refs", ALL)];
    let mut todo: Vec<(PathBuf, usize)> = parts.iter().map(|(name, deep)| (found.common.join(name), *deep)).collect();
    todo.extend(["config.worktree", "index"].map(|name| (found.folder.join(name), 0)));
    let mut seen = BTreeSet::new();
    while let Some((at, deep)) = todo.pop() {
        let to = match fs::canonicalize(&at) {
            Ok(to) => plain(to),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => continue,
            Err(e) => return Err(broken(&at)(e)),
        };
        if !to.starts_with(&found.common) && !to.starts_with(&found.folder) {
            return Ok(Some(to));
        }
        // a link can lead back to a folder above it
        if deep == 0 || !to.is_dir() || !seen.insert((to.clone(), deep > 1)) {
            continue;
        }
        for entry in fs::read_dir(&to).map_err(broken(&to))? {
            let entry = entry.map_err(broken(&to))?;
            let kind = entry.file_type().map_err(broken(&to))?;
            if kind.is_symlink() || (deep > 1 && kind.is_dir()) {
                todo.push((entry.path(), deep - 1));
            }
        }
    }
    Ok(None)
}

/// Whether the settings of the person say that a repository is safe: by its folder, by one above it (`/srv/*`) or all of them (`*`). An empty one takes
/// back what stands before it.
fn is_safe(person: &Settings, at: &Path) -> bool {
    let is_named = |name: &str| {
        let (name, is_above) = name.strip_suffix("/*").map_or((name, false), |name| (name, true));
        let folder = name.strip_prefix("~/").and_then(|rest| std::env::home_dir().map(|home| home.join(rest))).unwrap_or_else(|| PathBuf::from(name));
        let folder = fs::canonicalize(&folder).map_or(folder, plain);
        folder.is_absolute() && if is_above { at != folder && at.starts_with(&folder) } else { at == folder }
    };
    person.all("safe", None, "directory").into_iter().fold(false, |is_safe, one| match one.value.as_deref().unwrap_or("") {
        "" => false,
        "*" => true,
        name => is_safe || is_named(name),
    })
}

/// What a checkout is at, as its `HEAD` says it. An old git made a link of it.
fn head_of(folder: &Path) -> Result<String, Trouble> {
    let file = folder.join("HEAD");
    if let Ok(to) = fs::read_link(&file) {
        let to = to.to_string_lossy();
        if to.starts_with("refs/") {
            return Ok(format!("ref: {to}\n"));
        }
    }
    small(&file, LARGEST_NAME)?.ok_or_else(|| Trouble::NoRepository(folder.to_path_buf()))
}

/// Which of the settings that belong to the person count for a look at files: which files nobody adds, and how a line ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    /// The repository alone.
    Repository,
    /// The person too.
    Person,
}

/// A repository, open for git: as long as this value is there.
#[derive(Debug)]
pub struct Repository {
    /// The folder that git works in.
    asked: PathBuf,
    /// Where the files are; `None`: the folder is a repository without files, or inside of the repository itself.
    pub top: Option<PathBuf>,
    /// The folder of this checkout: its commit and its index.
    pub folder: PathBuf,
    /// The folder of the repository, which its worktrees share.
    pub common: PathBuf,
    /// What the repository says. It is data: git gets other settings.
    pub settings: Settings,
    shadow: Shadow,
}

impl Repository {
    /// The repository that the folder is in.
    pub fn at(folder: &Path) -> Result<Repository, Trouble> {
        Repository::opened(folder, Whose::Repository)
    }

    /// [`Repository::at`] for a list of the files as the person sees them: without those that the settings of the person leave out everywhere.
    pub fn as_the_person_sees_it(folder: &Path) -> Result<Repository, Trouble> {
        Repository::opened(folder, Whose::Person)
    }

    fn opened(from: &Path, whose: Whose) -> Result<Repository, Trouble> {
        let place = found(from)?;
        owned(&place)?;
        let settings = settings_in(&place.common, &place.folder)?;
        stays(&place, &settings, &|named| Ok(is_safe(&of_the_person(&place.folder, &Settings::default())?, named)))?;
        let Found { top, folder, common } = place;
        if let Some(what) = unknown_format(&settings) {
            return Err(Trouble::Newer { at: common, what });
        }
        // the files are in its worktrees, and what lies beside it is none of them
        let top = top.filter(|_| folder != common || settings.is_on("core", None, "bare") != Some(true));
        // on Windows the setup of git writes how a line ends into the settings of the machine
        let asks = whose == Whose::Person || cfg!(windows) || settings.0.iter().any(|one| one.section == "remote" && one.name == "url" && one.value.as_deref().is_some_and(is_short));
        let person = if asks { of_the_person(&folder, &settings)? } else { Settings::default() };
        let shadow = Shadow::new()?;
        let is_table = settings.last("extensions", None, "refstorage").is_some_and(|how| how.eq_ignore_ascii_case("reftable"));
        if is_table && folder != common {
            return Err(Trouble::RefTable { at: folder, what: OfATable::Worktree });
        }
        let own = settings_for_git(&settings, &person, if top.is_some() { Files::There } else { Files::None }, whose);
        shadow.filled(&own, Some(&common.join("objects")), &head_of(&folder)?)?;
        for name in ["refs", "packed-refs", "shallow", "info/exclude", "info/attributes"] {
            shadow.shows(name, &common.join(name))?;
        }
        if is_table {
            shadow.shows("reftable", &common.join("reftable"))?;
        }
        lent(&folder.join("index"), &shadow.0.join("index"))?;
        shadow.shows("info/sparse-checkout", &folder.join("info/sparse-checkout"))?;
        // an index in parts names the others, which git looks for in the repository
        for entry in fs::read_dir(&folder).map_err(broken(&folder))? {
            let name = entry.map_err(broken(&folder))?.file_name();
            if let Some(name) = name.to_str().filter(|name| name.starts_with("sharedindex.")) {
                if fs::read_dir(&shadow.0).map_err(broken(&shadow.0))?.count() < MOST_INDEX_PARTS {
                    shadow.shows(name, &folder.join(name))?;
                }
            }
        }
        // the folder itself: git finds the way from the top to it
        let asked = fs::canonicalize(from).map(plain).map_err(broken(from))?;
        Ok(Repository { asked, top, folder, common, settings, shadow })
    }

    fn git(&self, reach: Reach) -> Command {
        let mut command = started(reach);
        names(&mut command, &self.shadow.0, self.top.as_deref());
        command.env("GIT_INDEX_FILE", self.shadow.0.join("index")).arg("-C").arg(&self.asked);
        command
    }

    /// git in this repository, which starts no program and opens no connection. This value outlives the git: with it goes the folder that git works on.
    pub fn command(&self) -> Command {
        self.git(Reach::Nothing)
    }

    /// What git prints for these words.
    pub fn out(&self, words: &[&str]) -> Result<Vec<u8>, Trouble> {
        out(self.command().args(words)).map_err(|trouble| self.told(trouble))
    }

    /// [`Repository::out`] as text without the blanks around it.
    pub fn line(&self, words: &[&str]) -> Result<String, Trouble> {
        line(self.command().args(words)).map_err(|trouble| self.told(trouble))
    }

    /// The files of a commit below these folders, or all of them when `within` names none, with their sizes. No file is read for it. A submodule is none.
    pub fn files_of(&self, commit: &str, within: &[&str]) -> Result<Vec<InCommit>, Trouble> {
        let said = self.out(&[&["ls-tree", "-r", "-l", "-z", "--full-tree", commit, "--"][..], within].concat())?;
        let odd = |line: &[u8]| Trouble::Broken { at: self.folder.clone(), why: format!("git names a file of {commit} in a form that azci does not know: \"{}\"", line.escape_ascii()) };
        let mut files = Vec::new();
        for line in said.split(|byte| *byte == 0).filter(|line| !line.is_empty()) {
            let tab = line.iter().position(|byte| *byte == b'\t').ok_or_else(|| odd(line))?;
            let head = std::str::from_utf8(&line[..tab]).map_err(|_| odd(line))?;
            match head.split_ascii_whitespace().collect::<Vec<_>>()[..] {
                [_, "blob", id, bytes] => files.push(InCommit { path: String::from_utf8_lossy(&line[tab + 1..]).into_owned(), id: id.to_string(), bytes: bytes.parse().ok() }),
                [_, "commit", _, _] => {}
                _ => return Err(odd(line)),
            }
        }
        Ok(files)
    }

    /// Whether it was cloned without all of its files.
    pub fn is_partial(&self) -> bool {
        self.settings.last("extensions", None, "partialclone").is_some() || self.has_remote("promisor", |one| one.is_on() == Some(true))
    }

    /// Whether it was cloned without its whole history (`--depth`).
    pub fn is_shallow(&self) -> bool {
        fs::metadata(self.common.join("shallow")).is_ok_and(|meta| meta.len() > 0)
    }

    /// Whether it was cloned without the folders of its commits (`--filter=tree:0`).
    pub fn lacks_folders(&self) -> bool {
        self.has_remote("partialclonefilter", |one| one.value.as_deref().is_some_and(|filter| filter.starts_with("tree:")))
    }

    /// Whether the setting `name` of some remote is such a one. Of several for one remote the last one counts.
    fn has_remote(&self, name: &str, is_such: impl Fn(&Setting) -> bool) -> bool {
        self.settings.by_part("remote").iter().any(|(_, all)| all.iter().rev().find(|one| one.name == name).is_some_and(|one| is_such(one)))
    }

    /// A failure of git here: in a clone that lacks files it says so.
    fn told(&self, trouble: Trouble) -> Trouble {
        match trouble {
            Trouble::Ended { word, code: _, said } if self.is_partial() => Trouble::EndedInPartialClone { word, said },
            other => other,
        }
    }

    /// The commit that a person means by a name: also by one of what was fetched last or checked out before (`FETCH_HEAD`, `HEAD@{1}`, `stash@{0}`).
    pub fn commit_of(&self, name: &str) -> Result<String, Trouble> {
        let logs = self.shadow.0.join("logs");
        if fs::symlink_metadata(&logs).is_err() {
            fs::create_dir(&logs).map_err(broken(&logs))?;
            self.shadow.shows("logs/refs", &self.common.join("logs/refs"))?;
            // where the one of HEAD is a link, git takes the one of the branch in its place
            let (log, own) = (self.folder.join("logs/HEAD"), logs.join("HEAD"));
            match fs::metadata(&log) {
                Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {}
                Err(e) => return Err(broken(&log)(e)),
                Ok(meta) if !meta.is_file() => return Err(Trouble::Broken { at: log, why: "not a file".to_string() }),
                Ok(meta) if meta.len() > LARGEST_LOG => return Err(Trouble::Broken { at: log, why: format!("larger than {LARGEST_LOG} bytes") }),
                Ok(_) => fs::copy(&log, &own).map(|_| ()).map_err(broken(&own))?,
            }
            // a fetch writes the first of them: so it is a copy, of the line that counts
            for name in ["FETCH_HEAD", "ORIG_HEAD"] {
                if let Some(line) = first_line(&self.folder.join(name))? {
                    self.shadow.write(name, line)?;
                }
            }
        }
        self.line(&["rev-parse", "--verify", "--end-of-options", &format!("{name}^{{commit}}")])
    }

    /// The names of its remotes.
    pub fn remotes(&self) -> Vec<&str> {
        self.settings.parts("remote")
    }

    /// The address of a remote. git is asked for it, because an address can be a short one of the person.
    pub fn address(&self, remote: &str) -> Result<String, Trouble> {
        self.line(&["remote", "get-url", "--", remote])
    }

    /// The files of the repository itself, for a worktree of it; `None` for a repository without files and for a submodule.
    pub fn main_checkout(&self) -> Option<PathBuf> {
        if self.folder == self.common {
            return self.top.clone();
        }
        // settings that were read a moment ago: when they cannot be read now, nothing says that there are files
        if settings_in(&self.common, &self.common).map_or(true, |settings| settings.is_on("core", None, "bare") == Some(true)) {
            return None;
        }
        (self.common.file_name() == Some(OsStr::new(".git"))).then(|| self.common.parent().map(Path::to_path_buf)).flatten().filter(|at| at.is_dir())
    }
}

/// The repository that `folder` is in and what git prints there for these words.
pub fn out_in(folder: &Path, words: &[&str]) -> Result<Vec<u8>, Trouble> {
    Repository::at(folder)?.out(words)
}

/// The name of a file out of a list of git, or of a folder. One that is not UTF-8 is an error that shows its bytes. With a stand-in for what cannot be read, two
/// files could have one name, and nobody would look at the second.
pub fn file_name(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| format!("the name of the file \"{}\" is not UTF-8.\nNext: rename the file", bytes.escape_ascii()))
}

/// The names in a list that git made with `-z`: a zero byte stands behind each.
pub fn file_names(list: &[u8]) -> Result<Vec<&str>, String> {
    list.split(|byte| *byte == 0).filter(|name| !name.is_empty()).map(file_name).collect()
}

/// [`out_in`] as text without the blanks around it.
pub fn line_in(folder: &Path, words: &[&str]) -> Result<String, Trouble> {
    Repository::at(folder)?.line(words)
}

/// What the files of a repository say for the checkout `folder` of it.
fn settings_in(common: &Path, folder: &Path) -> Result<Settings, Trouble> {
    let read = |file: PathBuf| -> Result<Vec<_>, Trouble> {
        let text = small(&file, LARGEST_SETTINGS)?.unwrap_or_default();
        Settings::read(&text).map(|settings| settings.0).map_err(|fault| Trouble::Settings { at: file, fault })
    };
    let mut settings = Settings(read(common.join("config"))?);
    if settings.is_on("extensions", None, "worktreeconfig") == Some(true) {
        settings.0.extend(read(folder.join("config.worktree"))?);
    }
    if settings.0.iter().filter(|one| one.section == "remote" && ["url", "pushurl"].contains(&one.name.as_str())).count() > MOST_ADDRESSES {
        return Err(Trouble::Broken { at: common.join("config"), why: format!("the remotes have more than {MOST_ADDRESSES} addresses") });
    }
    Ok(settings)
}

/// What the settings say about the way that the repository is kept, when it is not one that is read here. git refuses the same ones.
fn unknown_format(settings: &Settings) -> Option<String> {
    let version = settings.last("core", None, "repositoryformatversion").unwrap_or("0").trim();
    match version {
        "0" => None,
        "1" => {
            let known = ["noop", "preciousobjects", "partialclone", "worktreeconfig", "objectformat", "compatobjectformat", "refstorage", "relativeworktrees"];
            settings.0.iter().find(|one| one.section == "extensions" && !known.contains(&one.name.as_str())).map(|one| format!("extensions.{}", one.name))
        }
        other => Some(format!("core.repositoryFormatVersion = {other}")),
    }
}

/// Whether the repository has files beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Files {
    There,
    None,
}

/// The settings that git gets for a repository: what no repository can change, and the few values of the real one that say how its files and objects are kept.
fn settings_for_git(real: &Settings, person: &Settings, files: Files, whose: Whose) -> Settings {
    let mut own = Settings::default();
    let word = |settings: &Settings, section: &str, name: &str| {
        let is_word = |value: &&str| !value.is_empty() && value.len() <= 20 && value.bytes().all(|b| b.is_ascii_alphanumeric());
        settings.all(section, None, name).last().map(|one| one.value.clone().unwrap_or_else(|| "true".to_string())).filter(|value| is_word(&value.as_str()))
    };
    let kept: Vec<(&str, String)> = ["objectformat", "refstorage"].into_iter().filter_map(|name| Some((name, word(real, "extensions", name)?))).collect();
    own.put("core", None, "repositoryformatversion", if kept.is_empty() { "0" } else { "1" });
    kept.iter().for_each(|(name, value)| own.put("extensions", None, name, value));
    own.put("core", None, "bare", if files == Files::There { "false" } else { "true" });
    for name in ["filemode", "ignorecase", "symlinks", "precomposeunicode", "autocrlf", "eol", "sparsecheckout", "sparsecheckoutcone", "sharedrepository"] {
        let theirs = || (whose == Whose::Person || cfg!(windows)).then(|| word(person, "core", name)).flatten();
        if let Some(value) = word(real, "core", name).or_else(theirs) {
            own.put("core", None, name, &value);
        }
    }
    // The part of a remote that says where it is. No program of it (`uploadpack`, `vcs`) and no proxy.
    let (own_rules, more) = (rules(real), rules(person));
    for (remote, all) in real.by_part("remote") {
        for name in ["url", "pushurl"] {
            for url in all.iter().filter(|one| one.name == name).filter_map(|one| one.value.as_deref()) {
                let short = || is_short(url).then(|| by_rules(url, &more)).flatten();
                own.put("remote", Some(remote), name, &by_rules(url, &own_rules).or_else(short).unwrap_or_else(|| url.to_string()));
            }
        }
        all.iter().filter(|one| one.name == "fetch").filter_map(|one| one.value.as_deref()).for_each(|rule| own.put("remote", Some(remote), "fetch", rule));
    }
    for (branch, all) in real.by_part("branch") {
        for name in ["remote", "merge"] {
            all.iter().filter(|one| one.name == name).filter_map(|one| one.value.as_deref()).for_each(|value| own.put("branch", Some(branch), name, value));
        }
    }
    if whose == Whose::Person {
        // the home of this git is another one, so the way is written out
        let home = std::env::home_dir();
        let file = match person.last("core", None, "excludesfile") {
            Some(file) => file.strip_prefix("~/").map_or_else(|| Some(PathBuf::from(file)), |rest| home.map(|home| home.join(rest))),
            // where git looks when nothing is said
            None => std::env::var_os("XDG_CONFIG_HOME").filter(|at| !at.is_empty()).map(PathBuf::from).or_else(|| home.map(|home| home.join(".config"))).map(|at| at.join("git/ignore")),
        };
        if let Some(file) = file.filter(|file| file.is_file()) {
            own.put("core", None, "excludesfile", &file.to_string_lossy());
        }
    }
    for (section, name, value) in NO_PROGRAMS {
        own.put(section, None, name, value);
    }
    own
}

/// What every repository of azci is told. Nothing tidies up: what only another worktree uses would look unused from here. For the refs of a repository
/// whose objects are read too, git would start another git in that one, with the settings there: `true` answers in its place.
static NO_PROGRAMS: [(&str, &str, &str); 13] = [
    ("core", "hookspath", "/dev/null"),
    // that file says without the commits which one comes before which: whoever writes it could put a commit into the main branch
    ("core", "commitgraph", "false"),
    ("core", "fsmonitor", "false"),
    ("core", "alternaterefscommand", "true"),
    ("core", "logallrefupdates", "false"),
    ("log", "showsignature", "false"),
    ("gc", "auto", "0"),
    ("maintenance", "auto", "false"),
    ("submodule", "recurse", "false"),
    ("fetch", "recursesubmodules", "false"),
    ("push", "recursesubmodules", "no"),
    ("diff", "ignoresubmodules", "dirty"),
    ("protocol", "allow", "never"),
];

// ---------------------------------------------------------------------------------------------------------------
// repositories that azci makes

/// How the objects of a new repository are named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Sha1,
    Sha256,
}

impl Format {
    /// The one that a name of a commit is in.
    pub fn of(commit: &str) -> Format {
        if commit.len() == 64 { Format::Sha256 } else { Format::Sha1 }
    }
}

/// What a new repository is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// For the files of the folder: it is the `.git` in it.
    ForFiles,
    /// The folder itself is the repository.
    Bare,
}

/// Makes a repository of azci's own in `folder`, which has none.
pub fn init(folder: &Path, made: Made, format: Format) -> Result<(), Trouble> {
    let mut command = started(Reach::Nothing);
    command.env("GIT_DEFAULT_REF_FORMAT", "files").env("GIT_DEFAULT_HASH", if format == Format::Sha256 { "sha256" } else { "sha1" });
    command.arg("-C").arg(folder).args(["init", "-q", "--template="]);
    if made == Made::Bare {
        command.arg("--bare");
    }
    out(&mut command).map(|_| ())
}

/// git in a repository that azci has made itself, before anybody else could write to it. `folder` is the repository, `files` where its files are.
pub fn own(folder: &Path, files: Option<&Path>) -> Command {
    in_own(Reach::Nothing, folder, files)
}

fn in_own(reach: Reach, folder: &Path, files: Option<&Path>) -> Command {
    let mut command = started(reach);
    // git begins in another folder, where a way that is no whole one leads elsewhere
    let whole = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let (folder, files) = (&whole(folder), files.map(whole));
    let files = files.as_deref();
    names(&mut command, folder, files);
    for (section, name, value) in NO_PROGRAMS {
        command.arg("-c").arg(format!("{section}.{name}={value}"));
    }
    command.arg("-C").arg(files.unwrap_or(folder));
    command
}

// ---------------------------------------------------------------------------------------------------------------
// what is fetched from and pushed to

/// Where commits come from or go to.
#[derive(Debug)]
pub enum Source {
    /// A server of the world, asked without a login over https.
    Public(String),
    /// A server, with the logins of the person.
    Person(String),
    /// A repository on this machine. The git that sends from it gets the settings of this file too.
    Here(Box<Repository>),
}

impl Source {
    /// The repository that the folder is in, to fetch from.
    pub fn here(folder: &Path) -> Result<Source, Trouble> {
        Repository::at(folder).map(|repository| Source::Here(Box::new(repository)))
    }

    /// What an address without a login means: a folder of this machine, or a server.
    pub fn public(address: &str) -> Result<Source, Trouble> {
        folder_in(address).map_or_else(|| Ok(Source::Public(address.to_string())), |folder| Source::here(&folder))
    }

    /// How git is told of it.
    pub fn address(&self) -> String {
        match self {
            Source::Public(address) | Source::Person(address) => address.clone(),
            Source::Here(repository) => address_of(&repository.shadow.0),
        }
    }

    fn reach(&self) -> Reach {
        match self {
            Source::Public(_) => Reach::Public,
            Source::Person(_) => Reach::Person,
            Source::Here(_) => Reach::Files,
        }
    }
}

/// The address of a folder of this machine.
fn address_of(folder: &Path) -> String {
    let text = folder.to_string_lossy().replace('\\', "/");
    let mut address = String::from(if text.starts_with('/') { "file://" } else { "file:///" });
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"/._-~:".contains(&byte) {
            address.push(char::from(byte));
        } else {
            address.push_str(&format!("%{byte:02X}"));
        }
    }
    address
}

/// The folder that an address of git names on this machine, as git tells the two apart; `None`: it names a server.
fn folder_in(address: &str) -> Option<PathBuf> {
    if let Some(path) = address.strip_prefix("file://") {
        let bytes = path.as_bytes();
        let (mut out, mut at) = (Vec::new(), 0);
        while let Some(byte) = bytes.get(at) {
            let hex = bytes.get(at + 1..at + 3).filter(|_| *byte == b'%').and_then(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok());
            out.push(hex.unwrap_or(*byte));
            at += if hex.is_some() { 3 } else { 1 };
        }
        let path = String::from_utf8_lossy(&out).into_owned();
        // `file:///C:/folder`
        let drive = path.strip_prefix('/').filter(|rest| cfg!(windows) && rest.as_bytes().get(1) == Some(&b':')).map(str::to_string);
        return Some(PathBuf::from(drive.unwrap_or(path)));
    }
    let is_drive = cfg!(windows) && address.as_bytes().get(1) == Some(&b':');
    let is_server = !is_drive && address.split_once(':').is_some_and(|(host, _)| !host.contains('/'));
    (!is_server).then(|| PathBuf::from(address))
}

/// What of the settings that name a program was left out, for the message of a git that got no login.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeftOut {
    /// `credential.helper` with a value that begins with this word.
    Helper(String),
    /// `core.sshCommand`
    SshCommand,
    /// This setting for logins stands in the repository itself.
    InRepository(String),
}

impl fmt::Display for LeftOut {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LeftOut::Helper(name) => write!(to, "azci does not start the program {name:?} that your git settings name for logins (credential.helper)"),
            LeftOut::InRepository(name) => write!(to, "azci does not obey {name} in the settings of a repository: it counts in your own ones"),
            LeftOut::SshCommand => write!(to, "azci does not obey core.sshCommand of git settings: name the key in ~/.ssh/config, or set GIT_SSH_COMMAND"),
        }
    }
}

impl LeftOut {
    /// A program that is not started, by its first word: the rest of the line can hold a login.
    fn helper(line: &str) -> LeftOut {
        LeftOut::Helper(line.split_whitespace().next().unwrap_or("").split('=').next().unwrap_or("").to_string())
    }

    /// A setting for logins of the repository, by its name. The address in it can hold one too.
    fn in_repository(one: &Setting) -> LeftOut {
        let plain = |part: &str| match part.split_once("://") {
            Some((way, rest)) => {
                let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
                format!("{way}://{}{path}", host.rsplit('@').next().unwrap_or(host))
            }
            None => part.rsplit('@').next().unwrap_or(part).to_string(),
        };
        LeftOut::InRepository(one.part.as_deref().map(plain).map_or_else(|| format!("{}.{}", one.section, one.name), |part| format!("{}.{part}.{}", one.section, one.name)))
    }
}

/// A repository with the way to one of its remotes.
#[derive(Debug)]
pub struct Reached<'a> {
    pub repository: &'a Repository,
    pub source: Source,
    pub left_out: Vec<LeftOut>,
    /// What the settings of the person say about logins and addresses.
    of_the_person: Settings,
}

impl Repository {
    /// The way to a remote, by its name or its address, with the logins of the person.
    pub fn reach(&self, remote: &str) -> Result<Reached<'_>, Trouble> {
        let address = if self.remotes().contains(&remote) { self.address(remote)? } else { remote.to_string() };
        self.reach_address(&address)
    }

    /// [`Repository::reach`] for an address.
    pub fn reach_address(&self, address: &str) -> Result<Reached<'_>, Trouble> {
        if let Some(folder) = folder_in(address) {
            // a way that is no whole one begins at the top of the files
            let from = self.top.as_deref().unwrap_or(&self.folder).join(folder);
            return Ok(Reached { repository: self, source: Source::here(&from)?, left_out: Vec::new(), of_the_person: Settings::default() });
        }
        let version = version()?;
        if !version.obeys() {
            return Err(Trouble::OldGit(version.text));
        }
        let person = of_the_person(&self.folder, &self.settings)?;
        let (mut own, mut left_out) = (Settings::default(), Vec::new());
        for one in &person.0 {
            let (section, part, value) = (one.section.as_str(), one.part.as_deref(), one.value.as_deref());
            match (section, one.name.as_str()) {
                ("credential", "helper") => match Helper::of(value.unwrap_or("")) {
                    Some(helper) if !helper.is_in(&[&self.folder, &self.common, self.top.as_deref().unwrap_or(&self.common)]) => own.put(section, part, "helper", &helper.written()),
                    Some(_) | None => left_out.push(LeftOut::helper(value.unwrap_or(""))),
                },
                ("url", "insteadof" | "pushinsteadof") => own.put(section, part, &one.name, value.unwrap_or("")),
                (_, name) if OF_A_SERVER.iter().any(|(of, names)| *of == section && names.contains(&name)) => own.put(section, part, name, value.unwrap_or("true")),
                _ => {}
            }
        }
        let has_ssh = |settings: &Settings| settings.last("core", None, "sshcommand").is_some();
        if has_ssh(&person) || has_ssh(&self.settings) {
            left_out.push(LeftOut::SshCommand);
        }
        let logins = self.settings.0.iter().filter(|one| OF_A_SERVER.iter().any(|(of, names)| one.section == *of && (one.name == "helper" || names.contains(&one.name.as_str()))));
        // each once from the start: a repository can say one long name many times
        left_out.extend(logins.map(LeftOut::in_repository).collect::<BTreeSet<_>>());
        left_out.sort();
        left_out.dedup();
        Ok(Reached { repository: self, source: Source::Person(address.to_string()), left_out, of_the_person: own })
    }
}

impl Reached<'_> {
    /// git in the repository, which may take the way to this remote and no other one.
    pub fn command(&self) -> Command {
        let mut command = self.repository.git(self.source.reach());
        // by variables and not in a file: a token can stand there, and a file stays when azci is ended
        command.env("GIT_CONFIG_COUNT", self.of_the_person.0.len().to_string());
        for (number, one) in self.of_the_person.0.iter().enumerate() {
            let name = one.part.as_ref().map_or_else(|| format!("{}.{}", one.section, one.name), |part| format!("{}.{part}.{}", one.section, one.name));
            command.env(format!("GIT_CONFIG_KEY_{number}"), name).env(format!("GIT_CONFIG_VALUE_{number}"), one.value.as_deref().unwrap_or("true"));
        }
        command
    }

    pub fn address(&self) -> String {
        self.source.address()
    }

    /// [`Reached::command`] for a fetch whose commits stay in the repository: they go to its objects and not to the folder that goes with this value.
    /// `FETCH_HEAD` of [`Reached::repository`] names what came.
    pub fn keeping(&self) -> Command {
        let mut command = self.command();
        command.env("GIT_OBJECT_DIRECTORY", self.repository.common.join("objects"));
        command
    }

    /// What was left out, for the message about a git that failed; empty when nothing was.
    pub fn note(&self) -> String {
        self.left_out.iter().map(|one| format!(" ({one})")).collect()
    }
}

/// git in a repository that azci has made ([`own`]), which may fetch from `source`.
pub fn own_from(folder: &Path, files: Option<&Path>, source: &Source) -> Command {
    in_own(source.reach(), folder, files)
}

/// git in no repository, to ask `source` a question.
pub struct Nowhere(Shadow);

impl Nowhere {
    pub fn new() -> Result<Nowhere, Trouble> {
        let shadow = Shadow::new()?;
        shadow.filled(&settings_for_git(&Settings::default(), &Settings::default(), Files::None, Whose::Repository), None, "ref: refs/heads/main\n")?;
        let refs = shadow.0.join("refs");
        fs::create_dir(&refs).map_err(broken(&refs))?;
        Ok(Nowhere(shadow))
    }

    /// This value outlives the git.
    pub fn command(&self, source: &Source) -> Command {
        in_own(source.reach(), &self.0.0, None)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what is written into the real repository, by hand

/// A lock as git takes it: the new text beside the file, under its name with `.lock`. It goes with this value unless it was put in place.
struct Lock {
    file: PathBuf,
    beside: PathBuf,
    is_placed: bool,
}

impl Lock {
    fn of(file: &Path) -> Result<Lock, Trouble> {
        let mut name = OsString::from(file.as_os_str());
        name.push(".lock");
        let beside = PathBuf::from(name);
        fs::OpenOptions::new().write(true).create_new(true).open(&beside).map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { Trouble::Busy(beside.clone()) } else { broken(&beside)(e) })?;
        Ok(Lock { file: file.to_path_buf(), beside, is_placed: false })
    }

    fn put(mut self, text: &[u8]) -> Result<(), Trouble> {
        let mut to = fs::OpenOptions::new().write(true).open(&self.beside).map_err(broken(&self.beside))?;
        // who may read the file stays as it was
        if let Ok(before) = fs::metadata(&self.file) {
            to.set_permissions(before.permissions()).map_err(broken(&self.beside))?;
        }
        to.write_all(text).and_then(|()| to.sync_all()).map_err(broken(&self.beside))?;
        drop(to);
        fs::rename(&self.beside, &self.file).map_err(broken(&self.file))?;
        self.is_placed = true;
        Ok(())
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        if !self.is_placed {
            // drop: this is the way out after an error, which the caller hears of
            let _ = fs::remove_file(&self.beside);
        }
    }
}

/// Whether a text is the whole name of an object.
fn is_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Repository {
    /// The file of a ref of azci, in folders that are folders.
    fn file_of(&self, name: &str) -> Result<PathBuf, Trouble> {
        let bad = |why: &str| Trouble::Broken { at: self.common.join(name), why: why.to_string() };
        if self.common.join("reftable").exists() {
            return Err(Trouble::RefTable { at: self.common.clone(), what: OfATable::Write });
        }
        let parts: Vec<&str> = name.split('/').collect();
        let [folders @ .., last] = parts.as_slice() else { return Err(bad("no name of a ref")) };
        if !name.starts_with("refs/azci/") || parts.iter().any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock") || part.contains(['\\', ':', '\0'])) {
            return Err(bad("no name of a ref of azci"));
        }
        let mut at = self.common.clone();
        for folder in folders {
            at.push(folder);
            if fs::symlink_metadata(&at).is_ok_and(|meta| !meta.is_dir()) {
                return Err(Trouble::Broken { at, why: "not a folder".to_string() });
            }
        }
        Ok(at.join(last))
    }

    /// Sets a ref below `refs/azci/`, which keeps the commits that azci fetched.
    pub fn set_ref(&self, name: &str, id: &str) -> Result<(), Trouble> {
        let file = self.file_of(name)?;
        if !is_id(id) {
            return Err(Trouble::Broken { at: file, why: format!("{id:?} names no object") });
        }
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).map_err(broken(folder))?;
        }
        // nobody but azci writes here: a lock that stands for long was left by one that was ended
        let left = file.with_file_name(format!("{}.lock", file.file_name().unwrap_or_default().to_string_lossy()));
        if fs::metadata(&left).and_then(|meta| meta.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > STALE)) {
            fs::remove_file(&left).map_err(broken(&left))?;
        }
        Lock::of(&file)?.put(format!("{id}\n").as_bytes())
    }

    /// Takes a ref below `refs/azci/` away. One that is not there is gone already.
    pub fn drop_ref(&self, name: &str) -> Result<(), Trouble> {
        let file = self.file_of(name)?;
        // the file of all refs first: what stands there counts again when the other one is gone
        let packed = self.common.join("packed-refs");
        let holds = |line: &[u8]| line.splitn(2, |b| *b == b' ').nth(1).is_some_and(|rest| rest.strip_suffix(b"\n").unwrap_or(rest) == name.as_bytes());
        let read = |file: &Path| match fs::read(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            other => other.map_err(broken(file)),
        };
        if read(&packed)?.split_inclusive(|b| *b == b'\n').any(holds) {
            let packed = real(&packed)?;
            let lock = Lock::of(&packed)?;
            let (mut left, mut skips) = (Vec::new(), false);
            for line in read(&packed)?.split_inclusive(|b| *b == b'\n') {
                // the line behind the one of a tag says what the tag is on
                skips = holds(line) || (skips && line.starts_with(b"^"));
                if !skips {
                    left.extend_from_slice(line);
                }
            }
            lock.put(&left)?;
        }
        match fs::remove_file(&file) {
            Err(e) if !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Err(broken(&file)(e)),
            _ => Ok(()),
        }
    }

    /// Makes `tree` a worktree of this repository, with the files of the commit `id`. No hook starts and no filter: the files are as the commit has them.
    pub fn add_worktree(&self, tree: &Path, id: &str) -> Result<(), Trouble> {
        // a system that does not say what is free writes as far as it goes
        let free = tree.parent().and_then(crate::system::disk_kb).map_or(u64::MAX, |(_, free)| free.saturating_mul(1024));
        self.add_worktree_on(tree, id, free)
    }

    /// [`Repository::add_worktree`] on a disk with this many free bytes.
    fn add_worktree_on(&self, tree: &Path, id: &str, free: u64) -> Result<(), Trouble> {
        if !is_id(id) {
            return Err(Trouble::Broken { at: tree.to_path_buf(), why: format!("{id:?} is no commit") });
        }
        let bytes = self.files_of(id, &[])?.iter().filter_map(|file| file.bytes).fold(0, u64::saturating_add);
        if bytes > free / 2 {
            return Err(Trouble::NoRoom { id: id.to_string(), bytes, free });
        }
        let list = self.common.join("worktrees");
        fs::create_dir_all(&list).map_err(broken(&list))?;
        fs::create_dir(tree).map_err(broken(tree))?;
        let tree = real(tree)?;
        let made = || {
            for _ in 0..TRIES {
                let own = list.join(format!("azci-{}", unused()));
                match fs::create_dir(&own) {
                    Ok(()) => return Ok(own),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(broken(&own)(e)),
                }
            }
            Err(Trouble::Busy(list.clone()))
        };
        let own = made().inspect_err(|_| {
            // drop: the caller hears of the error, and the folder was made here and is empty
            let _ = fs::remove_dir(&tree);
        })?;
        let write = |file: PathBuf, text: String| fs::write(&file, text).map_err(broken(&file));
        // the two ways last: a git that tidies up takes an entry away whose files are gone
        write(own.join("commondir"), "../..\n".to_string())
            .and_then(|()| write(own.join("HEAD"), format!("{id}\n")))
            .and_then(|()| write(tree.join(".git"), format!("gitdir: {}\n", own.display())))
            .and_then(|()| write(own.join("gitdir"), format!("{}\n", tree.join(".git").display())))
            .and_then(|()| {
                let made = Repository::at(&tree)?;
                // its index is written where every git looks for it
                out(made.command().env("GIT_INDEX_FILE", own.join("index")).args(["read-tree", "--reset", "-u", id])).map_err(|trouble| made.told(trouble))
            })
            .map(|_| ())
            .inspect_err(|_| {
                for folder in [&own, &tree] {
                    // drop: the caller hears of the first error, and the two folders were made here
                    let _ = fs::remove_dir_all(folder);
                }
            })
    }

    /// Takes the worktree that [`Repository::add_worktree`] made at `tree` from the list of this repository. Its files are the caller's to remove. What
    /// stands in them does not count: a job ran there.
    pub fn forget_worktree(&self, tree: &Path) -> Result<(), Trouble> {
        let list = self.common.join("worktrees");
        // the files may be gone already, and the folder that they were in is there
        let tree = match (tree.parent(), tree.file_name()) {
            (Some(folder), Some(name)) => real(folder)?.join(name),
            _ => tree.to_path_buf(),
        };
        let names = tree.join(".git").display().to_string();
        for entry in fs::read_dir(&list).map_err(broken(&list))? {
            let entry = entry.map_err(broken(&list))?;
            let own = entry.path();
            let is_ours = entry.file_name().to_string_lossy().starts_with("azci-") && small(&own.join("gitdir"), LARGEST_NAME)?.is_some_and(|text| text.trim_end() == names);
            if is_ours {
                return fs::remove_dir_all(&own).map_err(broken(&own));
            }
        }
        Err(Trouble::Broken { at: tree, why: "no worktree that azci made".to_string() })
    }
}

#[cfg(test)]
#[path = "git_test.rs"]
pub mod tests;
