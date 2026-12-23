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
    ffi::{OsStr, OsString},
    fmt, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use crate::git_config::{Fault, Settings};

/// For `git status` and `git diff`: a submodule is judged by the commit it is at, and no git looks into its files.
pub static NOT_IN_SUBMODULES: &str = "--ignore-submodules=dirty";
/// The first words of a fetch: nothing is fetched in submodules, and nothing is tidied up behind it.
pub static FETCH: [&str; 4] = ["fetch", "--quiet", "--no-recurse-submodules", "--no-auto-gc"];

/// The most that is read of a settings file, and of the small files that name a folder or a commit.
const LARGEST_SETTINGS: u64 = 4 << 20;
const LARGEST_NAME: u64 = 16 << 10;
/// What another git left behind that was ended while it wrote a ref of azci.
const STALE: Duration = Duration::from_secs(60);
/// The parts of a split index that are taken along.
const MOST_INDEX_PARTS: usize = 64;

/// Why there is no answer of git.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The folder is in no repository.
    NoRepository(PathBuf),
    /// Something of the repository cannot be read, or it is not what git writes there.
    Broken { at: PathBuf, why: String },
    /// The settings of the repository are no settings.
    Settings { at: PathBuf, fault: Fault },
    /// A repository that this file cannot open: a worktree of one that keeps its refs in a table.
    RefTable(PathBuf),
    /// There is no git on this machine.
    NoGit,
    /// The git of this machine is older than what follows needs.
    OldGit(String),
    NotStarted(String),
    /// git ended with a failure: the first word after `git`, its exit code and what it said.
    Ended { word: String, code: Option<i32>, said: String },
    /// Another program holds the lock of what has to be written.
    Busy(PathBuf),
}

impl fmt::Display for Trouble {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::NoRepository(at) => write!(to, "{} is in no git repository", at.display()),
            Trouble::Broken { at, why } => write!(to, "{}: {why}", at.display()),
            Trouble::Settings { at, fault } => write!(to, "{}: {fault}", at.display()),
            Trouble::RefTable(at) => write!(to, "{}: azci does not read a worktree of a repository whose refs are in a table (extensions.refStorage)", at.display()),
            Trouble::NoGit => write!(to, "this machine has no git"),
            Trouble::OldGit(version) => write!(to, "git {version} reads the settings of the person where it must not: git 2.32 or newer is needed"),
            Trouble::NotStarted(why) => write!(to, "git: {why}"),
            Trouble::Ended { word, code: _, said } if said.is_empty() => write!(to, "git {word} failed"),
            Trouble::Ended { word, code: _, said } => write!(to, "git {word}: {said}"),
            Trouble::Busy(at) => write!(to, "{} is there: another program writes this just now", at.display()),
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

/// The same git, held to files not larger than `most` bytes: a hostile repository does not fill the disk. Windows has no such limit.
pub fn held(command: Command, most: u64) -> Command {
    if cfg!(not(unix)) {
        return command;
    }
    let mut held = Command::new("sh");
    // the unit of the limit is 512 bytes
    held.arg("-c").arg(format!("ulimit -f {} && exec \"$@\"", most / 512)).arg("sh").arg(command.get_program()).args(command.get_args()).stdin(Stdio::null());
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => held.env(name, value),
            None => held.env_remove(name),
        };
    }
    held
}

/// Runs a git of this file: what it printed.
pub fn out(command: &mut Command) -> Result<Vec<u8>, Trouble> {
    let done = command.output().map_err(|e| not_started(&e))?;
    if done.status.success() {
        return Ok(done.stdout);
    }
    Err(Trouble::Ended { word: word_of(command), code: done.status.code(), said: String::from_utf8_lossy(&done.stderr).trim().to_string() })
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

/// A program that git asks for a login. These and no others are started, by their name: whatever else the settings of the person name is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Helper {
    /// The ones named before do not count.
    Reset,
    /// One that comes with git or is installed beside it: `git-credential-NAME`.
    Named(&'static str),
    /// One that keeps logins in a file or in memory, with its plain arguments.
    Keeps(&'static str, String),
    /// `gh auth git-credential`
    Gh,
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
            return line.strip_suffix(" auth git-credential").filter(|program| name_in(program.trim()) == "gh").map(|_| Helper::Gh);
        }
        let named = |text: &str| {
            let name = name_in(text);
            let name = name.strip_prefix("git-credential-").unwrap_or(&name);
            ["osxkeychain", "manager", "manager-core", "libsecret", "wincred"].into_iter().find(|known| *known == name)
        };
        if let Some(name) = named(value) {
            return Some(Helper::Named(name));
        }
        let (program, arguments) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
        let is_plain = arguments.chars().all(|sign| sign.is_ascii_alphanumeric() || " _-./=~".contains(sign));
        let keeper = ["store", "cache"].into_iter().find(|known| *known == name_in(program).trim_start_matches("git-credential-"));
        keeper.filter(|_| is_plain).map(|name| Helper::Keeps(name, arguments.trim().to_string()))
    }

    fn written(&self) -> String {
        match self {
            Helper::Reset => String::new(),
            Helper::Named(name) => (*name).to_string(),
            Helper::Keeps(name, arguments) => format!("{name} {arguments}").trim_end().to_string(),
            Helper::Gh => "!gh auth git-credential".to_string(),
        }
    }
}

/// What is taken from the settings of the person for a server: names and values that start nothing.
static OF_A_SERVER: [(&str, &[&str]); 2] = [
    ("credential", &["username", "usehttppath", "provider", "credentialstore", "githubauthmodes", "gitlabauthmodes", "msauthflow", "azreposcredentialtype"]),
    ("http", &["proxy", "proxyauthmethod", "proxysslcainfo", "sslcainfo", "sslcapath", "sslbackend", "sslverify", "sslversion", "sslcert", "sslkey", "version", "extraheader", "emptyauth", "schannelcheckrevoke", "schannelusesslcainfo", "postbuffer"]),
];

/// The settings of the person and of the machine, printed by git: it reads the files that they are in and obeys none of them.
fn of_the_person() -> Result<Settings, Trouble> {
    let shadow = Shadow::new()?;
    shadow.filled(&Settings::default(), None, "ref: refs/heads/main\n")?;
    let mut command = started(Reach::Settings);
    names(&mut command, &shadow.0, None);
    let text = out(command.arg("-C").arg(&shadow.0).args(["config", "--list", "-z"]))?;
    Ok(Settings::listed(&String::from_utf8_lossy(&text)))
}

/// The rules of settings that say one address for another: `[url "git@github.com:"] insteadOf = gh:`.
fn rules(settings: &Settings) -> Vec<(&str, &str)> {
    let of = |base| settings.all("url", Some(base), "insteadof").into_iter().filter_map(move |one| one.value.as_deref().map(|start| (start, base)));
    settings.parts("url").into_iter().flat_map(of).collect()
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

impl Shadow {
    fn new() -> Result<Shadow, Trouble> {
        let place = std::path::absolute(std::env::temp_dir()).map_err(|e| Trouble::NotStarted(format!("the folder for temporary files: {e}")))?;
        for _ in 0..100 {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |at| at.as_nanos());
            let folder = place.join(format!("azci-git-{}-{nanos}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
            let mut maker = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
            // one that is there is not taken: it can be the work of somebody else
            match maker.create(&folder) {
                Ok(()) => return Ok(Shadow(folder)),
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
    match fs::metadata(file) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(broken(file)(e)),
        // a pipe would keep the reader waiting
        Ok(meta) if !meta.is_file() => Err(Trouble::Broken { at: file.to_path_buf(), why: "not a file".to_string() }),
        Ok(meta) if meta.len() > most => Err(Trouble::Broken { at: file.to_path_buf(), why: format!("larger than {most} bytes") }),
        Ok(_) => fs::read(file).map(|bytes| Some(String::from_utf8_lossy(&bytes).into_owned())).map_err(broken(file)),
    }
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
    if !fs::symlink_metadata(folder.join("HEAD")).is_ok_and(|meta| meta.is_file() || meta.is_symlink()) {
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
    /// What git gets in their place.
    own: Settings,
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
        let Found { top, folder, common } = found(from)?;
        let read = |file: PathBuf| -> Result<Vec<_>, Trouble> {
            let text = small(&file, LARGEST_SETTINGS)?.unwrap_or_default();
            Settings::read(&text).map(|settings| settings.0).map_err(|fault| Trouble::Settings { at: file, fault })
        };
        let mut settings = Settings(read(common.join("config"))?);
        if settings.is_on("extensions", None, "worktreeconfig") == Some(true) {
            settings.0.extend(read(folder.join("config.worktree"))?);
        }
        // on Windows the setup of git writes how a line ends into the settings of the machine
        let asks = whose == Whose::Person || cfg!(windows) || settings.0.iter().any(|one| one.section == "remote" && one.name == "url" && one.value.as_deref().is_some_and(is_short));
        let person = if asks { of_the_person()? } else { Settings::default() };
        let shadow = Shadow::new()?;
        let is_table = settings.last("extensions", None, "refstorage").is_some_and(|how| how.eq_ignore_ascii_case("reftable"));
        if is_table && folder != common {
            return Err(Trouble::RefTable(folder));
        }
        let own = settings_for_git(&settings, &person, if top.is_some() { Files::There } else { Files::None }, whose);
        shadow.filled(&own, Some(&common.join("objects")), &head_of(&folder)?)?;
        for name in ["refs", "packed-refs", "shallow", "info/exclude", "info/attributes"] {
            shadow.shows(name, &common.join(name))?;
        }
        if is_table {
            shadow.shows("reftable", &common.join("reftable"))?;
        }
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
        Ok(Repository { asked, top, folder, common, settings, own, shadow })
    }

    fn git(&self, reach: Reach) -> Command {
        let mut command = started(reach);
        names(&mut command, &self.shadow.0, self.top.as_deref());
        command.env("GIT_INDEX_FILE", self.folder.join("index")).arg("-C").arg(&self.asked);
        command
    }

    /// git in this repository, which starts no program and opens no connection. This value outlives the git: with it goes the folder that git works on.
    pub fn command(&self) -> Command {
        self.git(Reach::Nothing)
    }

    /// What git prints for these words.
    pub fn out(&self, words: &[&str]) -> Result<Vec<u8>, Trouble> {
        out(self.command().args(words))
    }

    /// [`Repository::out`] as text without the blanks around it.
    pub fn line(&self, words: &[&str]) -> Result<String, Trouble> {
        line(self.command().args(words))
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
        (self.common.file_name() == Some(OsStr::new(".git"))).then(|| self.common.parent().map(Path::to_path_buf)).flatten().filter(|at| at.is_dir())
    }
}

/// The repository that `folder` is in and what git prints there for these words.
pub fn out_in(folder: &Path, words: &[&str]) -> Result<Vec<u8>, Trouble> {
    Repository::at(folder)?.out(words)
}

/// [`out_in`] as text without the blanks around it.
pub fn line_in(folder: &Path, words: &[&str]) -> Result<String, Trouble> {
    Repository::at(folder)?.line(words)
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
    for name in ["filemode", "ignorecase", "symlinks", "precomposeunicode", "autocrlf", "eol", "sparsecheckout", "sparsecheckoutcone"] {
        let theirs = || (whose == Whose::Person || cfg!(windows)).then(|| word(person, "core", name)).flatten();
        if let Some(value) = word(real, "core", name).or_else(theirs) {
            own.put("core", None, name, &value);
        }
    }
    // The part of a remote that says where it is. No program of it (`uploadpack`, `vcs`) and no proxy.
    let (own_rules, more) = (rules(real), rules(person));
    for remote in real.parts("remote") {
        for name in ["url", "pushurl"] {
            for url in real.all("remote", Some(remote), name).into_iter().filter_map(|one| one.value.as_deref()) {
                let short = || is_short(url).then(|| by_rules(url, &more)).flatten();
                own.put("remote", Some(remote), name, &by_rules(url, &own_rules).or_else(short).unwrap_or_else(|| url.to_string()));
            }
        }
        real.all("remote", Some(remote), "fetch").into_iter().filter_map(|one| one.value.as_deref()).for_each(|rule| own.put("remote", Some(remote), "fetch", rule));
    }
    for branch in real.parts("branch") {
        for name in ["remote", "merge"] {
            real.all("branch", Some(branch), name).into_iter().filter_map(|one| one.value.as_deref()).for_each(|value| own.put("branch", Some(branch), name, value));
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
static NO_PROGRAMS: [(&str, &str, &str); 12] = [
    ("core", "hookspath", "/dev/null"),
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
    /// `credential.helper` with this value.
    Helper(String),
    /// `core.sshCommand`
    SshCommand,
}

impl fmt::Display for LeftOut {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LeftOut::Helper(name) => write!(to, "azci does not start the program {name:?} that your git settings name for logins (credential.helper)"),
            LeftOut::SshCommand => write!(to, "azci does not obey core.sshCommand of git settings: name the key in ~/.ssh/config, or set GIT_SSH_COMMAND"),
        }
    }
}

/// A repository with the way to one of its remotes.
#[derive(Debug)]
pub struct Reached<'a> {
    pub repository: &'a Repository,
    pub source: Source,
    pub left_out: Vec<LeftOut>,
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
            return Ok(Reached { repository: self, source: Source::here(&from)?, left_out: Vec::new() });
        }
        let version = version()?;
        if !version.obeys() {
            return Err(Trouble::OldGit(version.text));
        }
        let person = of_the_person()?;
        let (mut own, mut left_out) = (self.own.clone(), Vec::new());
        for one in &person.0 {
            let (section, part, value) = (one.section.as_str(), one.part.as_deref(), one.value.as_deref());
            match (section, one.name.as_str()) {
                ("credential", "helper") => match Helper::of(value.unwrap_or("")) {
                    Some(helper) => own.put(section, part, "helper", &helper.written()),
                    None => left_out.push(LeftOut::Helper(value.unwrap_or("").to_string())),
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
        left_out.sort();
        left_out.dedup();
        self.shadow.write("config", own.written())?;
        Ok(Reached { repository: self, source: Source::Person(address.to_string()), left_out })
    }
}

impl Reached<'_> {
    /// git in the repository, which may take the way to this remote and no other one.
    pub fn command(&self) -> Command {
        self.repository.git(self.source.reach())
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
            return Err(Trouble::RefTable(self.common.clone()));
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
        if !is_id(id) {
            return Err(Trouble::Broken { at: tree.to_path_buf(), why: format!("{id:?} is no commit") });
        }
        fs::create_dir(tree).map_err(broken(tree))?;
        let tree = real(tree)?;
        let list = self.common.join("worktrees");
        fs::create_dir_all(&list).map_err(broken(&list))?;
        let own = list.join(format!("azci-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&own).map_err(broken(&own))?;
        let write = |file: PathBuf, text: String| fs::write(&file, text).map_err(broken(&file));
        // the two ways last: a git that tidies up takes an entry away whose files are gone
        write(own.join("commondir"), "../..\n".to_string())
            .and_then(|()| write(own.join("HEAD"), format!("{id}\n")))
            .and_then(|()| write(tree.join(".git"), format!("gitdir: {}\n", own.display())))
            .and_then(|()| write(own.join("gitdir"), format!("{}\n", tree.join(".git").display())))
            .and_then(|()| Repository::at(&tree)?.out(&["read-tree", "--reset", "-u", id]))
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
