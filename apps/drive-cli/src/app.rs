//! The one program `azdrive`. It has two sides that run as two units under two users, and a monitor
//! that runs as a third:
//!
//! ```text
//! azdrive deliver run|once|check|status|journal|backlog|hold|release|print-unit [flags]
//! azdrive sync    run|once|check|status|print-unit [flags]
//! azdrive monitor sample|dump|check|print-unit|print-timer [flags]
//! azdrive cloud <verb> [flags]        (feature `cloud`: the account and the encrypted files of an Azlin drive)
//! azdrive version
//! azdrive put|get|ls|rm|login|logout|whoami|keygen|completions|man|help [flags]
//! ```
//!
//! `deliver` is `azlin-deliver`'s library (the side that sees the plain mail), `sync` is this
//! crate's (the side that holds the storage credentials and sees only sealed files). `monitor` is
//! the third thing: a look at the server once a minute, kept in a small ring file (see
//! [`crate::monitor`]); it holds no secret and reads none. There is no other entry: the program is
//! one file, and what each unit may do is decided by its user and its sandbox (`print-unit`), not by
//! which file it runs. The commands for people and scripts (files, streams, backups, the login and
//! the keys) are [`crate::tools`].

use azlin_deliver::cli as deliver;

#[cfg(feature = "cloud")]
use crate::cloud;
use crate::{cli as sync, monitor, tools};

/// The program's name and version, the first line of `azdrive version`.
pub static VERSION: &str = concat!("azdrive ", env!("CARGO_PKG_VERSION"));

const USAGE: &str = "usage: azdrive <command> [flags] (azdrive --help lists them) | azdrive deliver <command> [flags] | azdrive sync <command> [flags] | azdrive monitor <command> [flags] | azdrive version";

/// Where the arguments lead.
#[derive(Debug, PartialEq, Eq)]
pub enum Route<'a> {
    /// The arguments after `deliver`.
    Deliver(&'a [String]),
    /// The arguments after `sync`.
    Sync(&'a [String]),
    /// The whole command line: the commands for people and scripts ([`crate::tools`]), and the overview of a bare
    /// `azdrive`.
    Tools(&'a [String]),
    /// The arguments after `monitor`.
    Monitor(&'a [String]),
    /// The arguments after `cloud`: the verbs of the Azlin cloud client, which read their own flags and
    /// keep their own exit codes (0 ok, 1 failed, 2 usage).
    #[cfg(feature = "cloud")]
    Cloud(&'a [String]),
    Version,
}

/// Reads the first argument (the arguments after the program name). The arguments of a bare `azdrive`
/// lead to the tools side, which prints the overview of every command.
///
/// # Errors
///
/// A sentence for stderr (exit 64).
pub fn route(args: &[String]) -> Result<Route<'_>, String> {
    match args.first().map(String::as_str) {
        Some("deliver") => Ok(Route::Deliver(args.get(1..).unwrap_or(&[]))),
        Some("sync") => Ok(Route::Sync(args.get(1..).unwrap_or(&[]))),
        Some("monitor") => Ok(Route::Monitor(args.get(1..).unwrap_or(&[]))),
        #[cfg(feature = "cloud")]
        Some("cloud") => Ok(Route::Cloud(args.get(1..).unwrap_or(&[]))),
        // `azdrive operator ...` is `azdrive cloud operator ...`.
        #[cfg(feature = "cloud")]
        Some("operator") => Ok(Route::Cloud(args)),
        #[cfg(not(feature = "cloud"))]
        Some("cloud" | "operator") => Err(format!(
            "cloud: this azdrive was built without the feature `cloud`, which has the verbs of the Azlin cloud client. {USAGE}"
        )),
        Some("version") if args.len() == 1 => Ok(Route::Version),
        Some(word) if tools::is_tools_word(word) => Ok(Route::Tools(args)),
        Some(other) => Err(format!("unknown command {other}. {USAGE}")),
        None => Ok(Route::Tools(args)),
    }
}

/// The text of `azdrive version`: the program line, then what each side reads and writes.
#[must_use]
pub fn version_text() -> String {
    format!(
        "{VERSION}\n{}{}{}",
        deliver::version_lines(),
        sync::version_lines(),
        tools::version_lines()
    )
}

/// Runs the program with these arguments (without the program name) and returns its exit code.
#[must_use]
pub fn run(args: &[String]) -> i32 {
    match route(args) {
        Err(sentence) => {
            eprintln!("azdrive: {sentence}");
            64
        }
        Ok(Route::Version) => {
            print!("{}", version_text());
            0
        }
        Ok(Route::Tools(rest)) => run_tools(rest),
        #[cfg(feature = "cloud")]
        Ok(Route::Cloud(rest)) => cloud::run(rest),
        Ok(Route::Deliver(rest)) => match deliver::parse(rest) {
            Err(sentence) => {
                eprintln!("azdrive deliver: {sentence}");
                64
            }
            Ok(deliver::Command::Run(flags)) => {
                deliver::run_forever(&flags, deliver::Parts::system())
            }
            Ok(command) => {
                let output = deliver::execute(&command, deliver::Parts::system());
                print!("{}", output.stdout);
                eprint!("{}", output.stderr);
                output.code
            }
        },
        Ok(Route::Sync(rest)) => match sync::parse(rest) {
            Err(sentence) => {
                eprintln!("azdrive sync: {sentence}");
                64
            }
            Ok(sync::Command::Run(flags)) => sync::run_forever(&flags, sync::Parts::system()),
            Ok(command) => {
                let output = sync::execute(&command, sync::Parts::system());
                print!("{}", output.stdout);
                eprint!("{}", output.stderr);
                output.code
            }
        },
        Ok(Route::Monitor(rest)) => match monitor::parse(rest) {
            Err(sentence) => {
                eprintln!("azdrive monitor: {sentence}");
                64
            }
            Ok(command) => {
                let output = monitor::execute(&command, &mut monitor::Parts::system());
                print!("{}", output.stdout);
                eprint!("{}", output.stderr);
                output.code
            }
        },
    }
}

/// The standard streams of a run of the tools: NOT locked, each read and write takes the lock for itself. A lock held for the whole run would
/// make every thread of the run that writes to the standard error stream (the notice `[tls]` of a weaker key exchange that a worker of a
/// transfer writes, the note of a file system without file locks) wait for the main thread for ever, with no line anywhere.
pub(crate) fn standard_streams() -> (std::io::Stdin, std::io::Stdout, std::io::Stderr) {
    (std::io::stdin(), std::io::stdout(), std::io::stderr())
}

fn run_tools(args: &[String]) -> i32 {
    use std::io::Write;

    let mut parts = tools::Parts::system();
    let (mut input, mut stdout, mut stderr) = standard_streams();
    let code = {
        let mut io = tools::Io {
            stdin: &mut input,
            stdout: &mut stdout,
            stderr: &mut stderr,
        };
        tools::run(args, &mut parts, &mut io)
    };
    let _ = stdout.flush();
    code
}
