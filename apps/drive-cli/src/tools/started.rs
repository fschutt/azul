//! What a job of the system may start.
//!
//! ```text
//! azdrive hook install nightly --run-as root -- backup command --set shop -- /bin/sh /home/ada/dump.sh
//! ```
//!
//! ada writes `dump.sh`, and tonight root runs what she wrote. So the rule for every job of the system is:
//!
//! * The program has its full path, and only root (or the user that the job runs as) can change it and each folder above it.
//! * The same holds for every argument with a `/`, whether a file is there, can be started, or is only read. A name that is not
//!   there is refused: ada could make it later.
//! * Root starts no text (`sh -c`, `perl -e`) and no program that starts another one (`env`, `sudo`). Nobody can tell from the
//!   words what these run.
//! * The files that say where a backup goes and who can open it (`--config`, `--link`, `--recipient`) are root's, or the user's. With
//!   a key of ada in a job of root, ada reads every backup.
//!
//! `hook install` looks before it writes the job, and `backup run` looks again before each start. So a job file that somebody
//! wrote by hand, and one of an older azdrive, are judged too.

use std::{fmt, path::Path};

use super::{
    args,
    exit::{self, Failure},
    only_root::{self, NotRoots},
    pasted,
    platform::{Account, Platform},
    spec,
};

/// Programs that read a script, or run a text that stands on their command line.
static INTERPRETERS: &[&str] = &[
    "sh", "bash", "dash", "ash", "zsh", "ksh", "mksh", "fish", "csh", "tcsh", "python", "pypy", "perl", "ruby", "node", "nodejs", "deno",
    "bun", "php", "lua", "luajit", "tclsh", "expect", "awk", "gawk", "mawk", "nawk", "osascript", "pwsh",
];

/// Programs whose arguments are another program.
static STARTERS: &[&str] = &[
    "env", "xargs", "sudo", "su", "doas", "runuser", "setpriv", "chroot", "unshare", "nsenter", "nice", "ionice", "chrt", "nohup",
    "timeout", "setsid", "stdbuf", "busybox", "toybox",
];

/// For whom a run starts programs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartsFor {
    /// The person who typed the command, or a job of this person.
    #[default]
    Person,
    /// A job of the system that runs as this account.
    Job(Account),
}

impl StartsFor {
    /// For whom the job file at `path`, a path of this computer, runs: each job of root is one of the system, and each job in the
    /// config folder of the system, `system_config`.
    #[must_use]
    pub fn of_job(platform: &Platform, path: &Path, system_config: &Path) -> StartsFor {
        match platform.account {
            Account::Root => StartsFor::Job(Account::Root),
            Account::User(number) if path.starts_with(system_config) => StartsFor::Job(Account::User(number)),
            Account::User(_) | Account::WithoutNumber => StartsFor::Person,
        }
    }
}

/// Why a job of the system does not start a command.
#[derive(Debug)]
pub enum NotStarted {
    /// Somebody else can change what is at a path of the command, or nothing is there.
    Place { word: String, why: NotRoots },
    /// The program has no full path.
    NoFullPath(String),
    /// The path in this argument starts nowhere in particular.
    Relative(String),
    /// Root would run a text, or a program that starts another one.
    Interpreter(String),
    /// Only a shell can tell what this text starts.
    ShellText,
}

/// The way out that is the same for every text.
const SCRIPT: &str = "Put the command into a script that belongs to root, for example in /usr/local/sbin, and give the full path of the script";

impl fmt::Display for NotStarted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotStarted::Place { word, why } => write!(
                f,
                "\"{word}\" is refused: {why}. Put it in a folder that only root can change, or give the job to its owner with --run-as USER"
            ),
            NotStarted::NoFullPath(program) => write!(f, "the program \"{program}\" needs its full path, for example /usr/bin/{program}"),
            NotStarted::Relative(word) => write!(f, "\"{word}\" is refused: a path in a job starts with /"),
            NotStarted::Interpreter(program) => {
                write!(f, "root does not run a text or another program through \"{program}\". {SCRIPT}, or run the job as its user with --run-as USER")
            }
            NotStarted::ShellText => write!(f, "a job of the system runs a program with its arguments, and this is a text for a shell. {SCRIPT}"),
        }
    }
}

impl From<NotStarted> for Failure {
    fn from(why: NotStarted) -> Failure {
        Failure::new(exit::DENIED, "not-roots", why.to_string())
    }
}

/// Whether the job may start the program of `words` with its arguments.
///
/// # Errors
///
/// [`NotStarted`] names the word.
pub fn check_command(platform: &Platform, starts_for: StartsFor, words: &[String]) -> Result<(), NotStarted> {
    let account = match starts_for {
        StartsFor::Person => return Ok(()),
        StartsFor::Job(account) => account,
    };
    let Some((program, args)) = words.split_first() else {
        return Ok(());
    };
    if !Path::new(program).is_absolute() {
        return Err(NotStarted::NoFullPath(program.clone()));
    }
    let place = only_root::there(platform, Path::new(program), account.own()).map_err(|why| NotStarted::Place { word: program.clone(), why })?;
    if account == Account::Root {
        // `/usr/local/bin/run` may be a link to `/bin/sh`. On a small Linux every tool is a link to busybox, so that name does not count here.
        let reads_a_text = is_one_of(INTERPRETERS, Path::new(program)) || is_one_of(INTERPRETERS, &place);
        let reads_a_script = args.first().is_some_and(|first| first.starts_with('/'));
        if is_one_of(STARTERS, Path::new(program)) || (reads_a_text && !reads_a_script) {
            return Err(NotStarted::Interpreter(program.clone()));
        }
    }
    check_args(platform, starts_for, args)
}

/// Whether the job may give `args` to a program: each argument with a `/` is a place that nobody else can change.
///
/// # Errors
///
/// [`NotStarted`] names the argument.
pub fn check_args(platform: &Platform, starts_for: StartsFor, args: &[String]) -> Result<(), NotStarted> {
    let account = match starts_for {
        StartsFor::Person => return Ok(()),
        StartsFor::Job(account) => account,
    };
    for arg in args {
        match path_in(arg) {
            PathIn::NoPath => {}
            PathIn::Relative => return Err(NotStarted::Relative(arg.clone())),
            PathIn::FromTheTop(path) => {
                only_root::there(platform, Path::new(path), account.own()).map_err(|why| NotStarted::Place { word: arg.clone(), why })?;
            }
        }
    }
    Ok(())
}

/// The flags whose files say where a backup goes and who can open it.
static WHERE_IT_GOES: &[&str] = &["config", "link", "recipient"];

/// Whether nobody else can change the files that say where the backups of a job go. `words_of_job` are the arguments of its file.
///
/// # Errors
///
/// A failure (77, `not-roots`) that names the file, and (64) for arguments that are no backup.
pub fn check_files(platform: &Platform, starts_for: StartsFor, words_of_job: &[String]) -> Result<(), Failure> {
    let account = match starts_for {
        StartsFor::Person => return Ok(()),
        StartsFor::Job(account) => account,
    };
    let what = words_of_job.get(1).map_or("", String::as_str);
    let Some(command) = spec::find(&format!("backup {what}")) else {
        return Ok(());
    };
    let parsed = args::parse(command, words_of_job.get(2..).unwrap_or(&[]))?;
    for flag in WHERE_IT_GOES {
        let Some(file) = parsed.value(flag) else {
            continue;
        };
        if !file.starts_with('/') {
            return Err(NotStarted::Relative(file.to_string()).into());
        }
        only_root::there(platform, Path::new(file), account.own()).map_err(|why| NotStarted::Place { word: file.to_string(), why })?;
    }
    Ok(())
}

/// Whether the job may run `text`, the command of `--pre` or `--post`. It goes through a shell, so it has to be plain words: a
/// program and its arguments. Another text is refused for root, and for a user when a path is in it.
///
/// # Errors
///
/// [`NotStarted`] names the word.
pub fn check_text(platform: &Platform, starts_for: StartsFor, text: &str) -> Result<(), NotStarted> {
    let account = match starts_for {
        StartsFor::Person => return Ok(()),
        StartsFor::Job(account) => account,
    };
    let words: Vec<String> = text.split(' ').filter(|word| !word.is_empty()).map(str::to_string).collect();
    if words.iter().all(|word| pasted::is_plain(word)) {
        return check_command(platform, starts_for, &words);
    }
    match account {
        Account::User(_) if !text.contains('/') => Ok(()),
        Account::Root | Account::User(_) | Account::WithoutNumber => Err(NotStarted::ShellText),
    }
}

/// The path in an argument.
#[derive(Debug, PartialEq, Eq)]
enum PathIn<'a> {
    NoPath,
    /// `/srv/a`, `--file=/srv/a`, `-C/srv/a`.
    FromTheTop(&'a str),
    /// `./a`, `a/b`, `host:/srv/a`: it is no file of this computer that can be judged.
    Relative,
}

fn path_in(arg: &str) -> PathIn<'_> {
    let Some((before, path)) = arg.find('/').map(|at| arg.split_at(at)) else {
        return PathIn::NoPath;
    };
    let short_flag = before.len() == 2 && before.starts_with('-');
    if before.is_empty() || before.ends_with('=') || short_flag {
        PathIn::FromTheTop(path)
    } else {
        PathIn::Relative
    }
}

/// Whether the program at `path` is in `names`. `python3.12` is python.
fn is_one_of(names: &[&str], path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
    names.contains(&name)
}

#[cfg(all(test, unix))]
#[path = "started_test.rs"]
mod started_test;
