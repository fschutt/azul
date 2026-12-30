//! The commands of `azdrive` for people and scripts: files and streams (`put`, `get`, `ls`, `rm`),
//! the login and the keys (`login`, `logout`, `whoami`, `keygen`), and the help, the completions
//! and the manual page. The mail server's two sides (`deliver`, `sync`) are in [`crate::app`].
//!
//! | module | what it holds |
//! |---|---|
//! | [`spec`] | the table of the commands: the one place that says what exists |
//! | `spec_cloud` (feature `cloud`) | the rows of `azdrive cloud <command>`, in the same table; `crate::cloud` runs them |
//! | [`help`], [`completions`], [`man`] | the help, the shell completions and the manual page, written from the table |
//! | [`args`], [`config`] | the arguments of a command, and the settings: flags, environment, config file |
//! | [`exit`] | the exit codes and the failure a command ends with |
//! | [`perm`] | files that hold a secret: their mode, and files that are written whole or not at all |
//! | [`session`] | the login of a run: the link file, the credentials, the drive |
//! | [`keys`] | the key files and `keygen` |
//! | [`files`] | `put`, `get`, `ls`, `rm` |
//! | [`backup`] | `backup db`, `backup command`, `backup list`, `backup prune`, `backup verify`, `backup run` |
//! | [`dir_backup`], [`dir_scan`], [`dir_pack`], [`dir_list`] | `backup dir`: the walk of the folder, the packs with the content of its files, the sealed list |
//! | [`dir_restore`] | `restore dir` |
//! | [`proof`], [`sql_dump`], [`mongo_archive`] | `backup verify --restore-test`: a scratch copy that is counted and removed; what a dump says about the databases in it |
//! | [`detect`], [`net`] | `backup detect`: what database tools, services and containers this computer has |
//! | [`engines`] | the database engines: the dump tool of each and how it is started |
//! | [`restore`], [`restore_plan`] | `restore db`: the restore tool of each engine, and the rule that nothing is overwritten |
//! | [`snippets`] | the snippets for containers that `hook print` prints |
//! | [`proc`], [`ping`], [`status`] | starting programs, the monitoring ping, the status files of a run |
//! | [`hook`], [`schedule`], [`units`], [`platform`] | `hook install`, `hook status`, `hook uninstall`, `hook print`: the schedule, the text of the units and cron lines, and this computer |
//! | [`only_root`], [`started`] | whether root alone can change a place, and what a job of the system may start |
//! | `around` | the commands of `--pre` and `--post`, and when old backups may go |
//! | [`pasted`] | the names of files in the commands that are printed for a person |
//! | [`login`] | `login`, `logout`, `whoami` |
//!
//! The program hands in everything it reads from outside: the clock, the random source, the
//! opener of the drive, the environment, and the three streams. A test hands in stand-ins and runs
//! the same code. No global state.
//!
//! Output rules: standard output holds the answer (a listing, the JSON object) and the data of
//! `get -`; standard error holds the summary line and the failure sentence. With `--json` a
//! failure is a JSON object too: on standard output, except for `get -`, whose standard output is
//! the data.

use std::io::{Read, Write};

use azlin_drop::{Entropy, OsEntropy};
use serde_json::Value;

use crate::{
    time::{Clock, SystemClock},
    upload::{Opener, S3Opener},
};

pub mod args;
mod around;
pub mod backup;
pub mod backup_report;
pub mod completions;
pub mod config;
pub mod detect;
pub mod dir_backup;
pub mod dir_list;
pub mod dir_pack;
pub mod dir_restore;
pub mod dir_scan;
pub mod engines;
pub mod exit;
pub mod files;
pub mod help;
pub mod hook;
pub mod keys;
pub mod login;
pub mod man;
pub mod mongo_archive;
pub mod net;
pub mod only_root;
pub mod pasted;
pub mod perm;
pub mod platform;
pub mod proc;
pub mod proof;
pub mod reference;
pub mod restore;
pub mod restore_plan;
pub mod schedule;
pub mod server;
pub mod session;
pub mod sets;
pub mod snippets;
pub mod spec;
pub mod sql_dump;
pub mod sqlite;
pub mod started;
#[cfg(feature = "cloud")]
pub mod spec_cloud;
pub mod status;
pub mod storage_check;
pub mod storage_servers;
pub mod timefmt;
pub mod units;

use args::Parsed;
use config::{Settings, Vars};
use exit::Failure;
use spec::CommandSpec;

/// What a run is given from outside.
pub struct Parts {
    pub clock: Box<dyn Clock>,
    pub opener: Box<dyn Opener>,
    pub entropy: Box<dyn Entropy>,
    /// Starts the dump tools and the hooks.
    pub runner: Box<dyn proc::Runner>,
    /// Calls the monitoring URL.
    pub pinger: Box<dyn backup_report::Pinger>,
    /// Asks whether a port of this computer answers.
    pub net: Box<dyn net::Net>,
    /// This computer: its system, this program, the root of its files.
    pub platform: platform::Platform,
    /// For whom this run starts programs. `backup run` sets it for a job of the system.
    pub starts_for: started::StartsFor,
    /// The variables of the environment this program reads.
    pub vars: Vars,
    /// The name of this computer, for the record inside a sealed object.
    pub host: String,
}

impl Parts {
    /// The real clock, the real bucket client, the system's random source and environment.
    #[must_use]
    pub fn system() -> Parts {
        let vars: Vars = std::env::vars()
            .filter(|(name, _)| config::wanted_var(name))
            .collect();
        let host = vars
            .get("HOSTNAME")
            .cloned()
            .filter(|h| !h.is_empty())
            .or_else(|| {
                ["/etc/hostname", "/proc/sys/kernel/hostname"]
                    .iter()
                    .find_map(|path| std::fs::read_to_string(path).ok())
                    .map(|text| text.trim().to_string())
                    .filter(|h| !h.is_empty())
            })
            .unwrap_or_else(|| "unknown".to_string());
        let runner = proc::SystemRunner {
            path: vars.get("PATH").cloned(),
            path_of_children: None,
        };
        Parts {
            clock: Box::new(SystemClock),
            opener: Box::new(S3Opener::default()),
            entropy: Box::new(OsEntropy),
            runner: Box::new(runner),
            pinger: Box::new(backup_report::UreqPinger::new()),
            net: Box::new(net::SystemNet),
            platform: platform::Platform::system(),
            starts_for: started::StartsFor::Person,
            vars,
            host,
        }
    }
}

/// The three streams of a run.
pub struct Io<'a> {
    pub stdin: &'a mut dyn Read,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
}

/// What a command sees: its arguments, the settings, what the program handed in, the streams.
pub struct Ctx<'a, 'io> {
    pub parsed: &'a Parsed,
    pub settings: &'a Settings,
    pub parts: &'a mut Parts,
    pub io: &'a mut Io<'io>,
}

/// A text for the terminal: a control character in a name or in the words of a tool becomes `?`, so it
/// cannot move the cursor or change what is shown. Line breaks stay.
#[must_use]
pub fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { '?' } else { c }).collect()
}

/// A path for a message: on one line, whatever is in it.
#[must_use]
pub fn shown_path(path: &std::path::Path) -> String {
    plain(&path.display().to_string()).replace(['\n', '\t'], "?")
}

impl Ctx<'_, '_> {
    /// A line on standard error, unless `--quiet`. A broken stream is not an error here: the
    /// answer of the command is its exit status.
    pub fn note(&mut self, line: &str) {
        if !self.settings.quiet && !self.settings.json {
            let _ = writeln!(self.io.stderr, "{}", plain(line));
        }
    }

    /// Text on standard output, as it is.
    ///
    /// # Errors
    ///
    /// A failure (74) when standard output cannot be written. A closed pipe is not one: the reader
    /// has what it wanted.
    pub fn print(&mut self, text: &str) -> Result<(), Failure> {
        match self.io.stdout.write_all(text.as_bytes()) {
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(Failure::io("standard output", &e)),
            _ => Ok(()),
        }
    }

    /// One JSON object on a line of standard output.
    ///
    /// # Errors
    ///
    /// As [`Ctx::print`].
    pub fn print_json(&mut self, value: &Value) -> Result<(), Failure> {
        self.print(&format!("{value}\n"))
    }
}

/// What a command does.
pub type Handler = fn(&mut Ctx<'_, '_>) -> Result<(), Failure>;

/// The command rows and what runs for each. A row of [`spec::COMMANDS`] without an entry here is
/// a test failure, and so is an entry without a row.
pub static HANDLERS: &[(&str, Handler)] = &[
    ("put", files::put),
    ("get", files::get),
    ("ls", files::ls),
    ("rm", files::rm),
    ("backup db", backup::db),
    ("backup dir", dir_backup::dir),
    ("backup command", backup::command),
    ("backup status", sets::status),
    ("backup list", backup::list),
    ("backup prune", backup::prune),
    ("backup verify", backup::verify),
    ("backup detect", detect::run),
    ("restore db", restore::db),
    ("restore dir", dir_restore::dir),
    ("backup run", backup::run_job),
    ("hook install", hook::install),
    ("hook status", hook::status),
    ("hook uninstall", hook::uninstall),
    ("hook print", hook::print),
    ("storage check", storage_servers::check),
    ("login", login::login),
    ("logout", login::logout),
    ("whoami", login::whoami),
    ("keygen", keys::keygen),
    ("completions", completions_command),
    ("man", man_command),
    ("help", help_command),
];

fn completions_command(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let [shell] = cx.parsed.positionals.as_slice() else {
        return Err(Failure::usage("completions: name one shell: bash, zsh or fish"));
    };
    let script = completions::script(shell).ok_or_else(|| {
        Failure::usage(format!("completions: \"{shell}\" is not a shell this knows. Use bash, zsh or fish"))
    })?;
    cx.print(&script)
}

fn man_command(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    if !cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("man: takes no arguments"));
    }
    cx.print(&man::page())
}

fn help_command(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let words = cx.parsed.positionals.join(" ");
    let text = match words.as_str() {
        "" => help::top(),
        "exit-codes" => help::exit_codes(),
        "environment" => help::environment(),
        "markdown" => reference::markdown(),
        "cloud" if !spec::cloud_commands().is_empty() => help::cloud(),
        name => match spec::find_any(name) {
            Some(command) => help::command(command),
            None => {
                return Err(Failure::usage(format!(
                    "help: there is no command \"{name}\". Try: azdrive help"
                )));
            }
        },
    };
    cx.print(&text)
}

/// The row for the first words of `args`: two words (`backup db`) before one (`put`). The row and
/// the number of words it took.
#[must_use]
pub fn find_command(args: &[String]) -> Option<(&'static CommandSpec, usize)> {
    if let (Some(first), Some(second)) = (args.first(), args.get(1)) {
        if let Some(found) = spec::find(&format!("{first} {second}")) {
            return Some((found, 2));
        }
    }
    args.first().and_then(|first| spec::find(first)).map(|found| (found, 1))
}

/// Whether `word` is the first word of a command of this side.
#[must_use]
pub fn is_tools_word(word: &str) -> bool {
    matches!(word, "--help" | "-h") || spec::first_words().contains(&word)
}

fn wants_help(rest: &[String]) -> bool {
    rest.iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--help" || arg == "-h")
}

/// Whether standard output carries the data of the command, not its answer.
fn stdout_is_data(spec: &CommandSpec, parsed: &Parsed) -> bool {
    spec.name == "get" && parsed.positionals.get(1).is_some_and(|to| to == "-")
}

fn fail(io: &mut Io<'_>, failure: &Failure, json: bool, data_on_stdout: bool) -> i32 {
    if failure.code == exit::REPORTED {
        return failure.exit;
    }
    if json {
        let line = format!("{}\n", failure.to_json());
        let _ = if data_on_stdout {
            io.stderr.write_all(line.as_bytes())
        } else {
            io.stdout.write_all(line.as_bytes())
        };
    } else {
        let _ = writeln!(io.stderr, "azdrive: {}", plain(&failure.message));
    }
    failure.exit
}

/// Runs the arguments (without the program name) and returns the exit code.
#[must_use]
pub fn run(args: &[String], parts: &mut Parts, io: &mut Io<'_>) -> i32 {
    let Some(first) = args.first() else {
        let _ = write!(io.stderr, "{}", help::top());
        return exit::USAGE;
    };
    if matches!(first.as_str(), "--help" | "-h") {
        let _ = write!(io.stdout, "{}", help::top());
        return exit::OK;
    }
    let Some((command, used)) = find_command(args) else {
        let _ = writeln!(io.stderr, "azdrive: unknown command {first}. Try: azdrive --help");
        return exit::USAGE;
    };
    let rest = args.get(used..).unwrap_or(&[]);
    if wants_help(rest) {
        let _ = write!(io.stdout, "{}", help::command(command));
        return exit::OK;
    }
    let json_flag = rest.iter().take_while(|a| a.as_str() != "--").any(|a| a == "--json");
    let parsed = match args::parse(command, rest) {
        Ok(parsed) => parsed,
        Err(failure) => return fail(io, &failure, json_flag, false),
    };
    let data_on_stdout = stdout_is_data(command, &parsed);
    let settings = match config::resolve(&parsed, &parts.vars) {
        Ok(settings) => settings,
        Err(failure) => return fail(io, &failure, parsed.has("json"), data_on_stdout),
    };
    let Some((_, handler)) = HANDLERS.iter().find(|(name, _)| *name == command.name) else {
        let failure = Failure::new(
            exit::FAILED,
            "not-built",
            format!("{}: this command is in the table and not built in this version", command.name),
        );
        return fail(io, &failure, settings.json, data_on_stdout);
    };
    let mut cx = Ctx {
        parsed: &parsed,
        settings: &settings,
        parts,
        io,
    };
    match handler(&mut cx) {
        Ok(()) => exit::OK,
        Err(failure) => fail(io, &failure, settings.json, data_on_stdout),
    }
}

/// The lines `azdrive version` adds for this side: what it reads and writes.
#[must_use]
pub fn version_lines() -> String {
    format!(
        "TOOLS=1\nSTREAM=AZBK{}\nSEAL_SUITE={}\nCOMMANDS={}\n",
        azlin_drop::stream::FMT_VER,
        azlin_drop::SUITE_HYBRID_1024,
        spec::COMMANDS
            .iter()
            .map(|c| c.name)
            .collect::<Vec<_>>()
            .join(",")
            .replace(' ', "-"),
    )
}
