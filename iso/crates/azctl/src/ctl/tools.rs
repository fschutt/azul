//! The programs azctl still starts but does not ship: git, for what a secrets store exchanges
//! with its remote (clone, pull, push) and for the release work in a checkout of the source;
//! OpenSSH, which copies a disk image to a server's rescue system and runs the provisioning
//! script there; and the local stack's optional parts: wrangler (or Node.js's npx fetching it)
//! for the Workers, sqld, the relay program and QEMU. Everything else azctl does in-process.
//!
//! A program is looked for on the run's PATH, then in its usual places: AzCtl started from the
//! Finder or the Start menu gets a short PATH that misses Homebrew and Git for Windows. One that
//! is not there is a `not_configured` error that names it, what needed it and how to get it,
//! never a bare "No such file or directory". sqld, the relay and QEMU are found through the
//! local settings (crate::localcfg); what their missing reads like is said here, with the
//! others'.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_run_program::{End, NotStarted, Ran, Run, Time, Why, DESKTOP, GIT, NETWORK, SSH, SYSTEM};

use super::out;

/// A program azctl starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Git,
    Ssh,
    Scp,
    /// Cloudflare's wrangler, which runs the local stack's Workers.
    Wrangler,
    /// Node.js's npx, which fetches the pinned wrangler when none is installed.
    Npx,
    /// The external sqld, closest to Turso (the stack's built-in database is the default).
    Sqld,
    /// The local relay program.
    IrohRelay,
    /// QEMU (`qemu-system-x86_64`, `qemu-system-aarch64`), for the servers as VMs.
    Qemu,
}

/// QEMU missing, in plain words with how to get it: the servers then run as processes.
pub const QEMU_MISSING: &str = "QEMU is not installed, so the servers cannot run as VMs here. Get it with Homebrew (brew install qemu) or your system's packages, or run the servers as processes.";

/// Node.js missing, in plain words: the local stack's Workers run with it.
pub const NODE_MISSING: &str = "Node.js is not installed, and the Workers run with it: get it from nodejs.org or with Homebrew (brew install node)";

impl Program {
    /// Its name, as a person would type it.
    pub fn name(self) -> &'static str {
        match self {
            Program::Git => "git",
            Program::Ssh => "ssh",
            Program::Scp => "scp",
            Program::Wrangler => "wrangler",
            Program::Npx => "npx",
            Program::Sqld => "sqld",
            Program::IrohRelay => "iroh-relay",
            Program::Qemu => "qemu",
        }
    }

    /// Its file name on this system (`git.exe` on Windows; Node.js's are `.cmd` scripts there).
    pub fn file_name(self) -> String {
        match self {
            Program::Wrangler | Program::Npx if cfg!(windows) => format!("{}.cmd", self.name()),
            _ if cfg!(windows) => format!("{}.exe", self.name()),
            _ => self.name().to_string(),
        }
    }

    /// The program a started file is (`/opt/homebrew/bin/qemu-system-aarch64`, `npx.cmd`), when
    /// azctl knows it.
    pub fn of_file(name: &str) -> Option<Program> {
        let stem = name
            .strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".cmd"))
            .unwrap_or(name);
        Some(match stem {
            "git" => Program::Git,
            "ssh" => Program::Ssh,
            "scp" => Program::Scp,
            "wrangler" => Program::Wrangler,
            "npx" => Program::Npx,
            "sqld" => Program::Sqld,
            "iroh-relay" => Program::IrohRelay,
            s if s.starts_with("qemu-system") => Program::Qemu,
            _ => return None,
        })
    }

    /// Where it is installed when the PATH does not say: the system's own folders, Homebrew's,
    /// and on Windows the folders of OpenSSH and Git for Windows.
    pub fn usual_dirs(self) -> Vec<PathBuf> {
        if cfg!(windows) {
            let root = crate::ctx::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let programs =
                crate::ctx::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
            return match self {
                Program::Ssh | Program::Scp => {
                    vec![Path::new(&root).join("System32").join("OpenSSH")]
                }
                Program::Git => vec![Path::new(&programs).join("Git").join("cmd")],
                Program::Wrangler | Program::Npx => {
                    let mut d = vec![Path::new(&programs).join("nodejs")];
                    d.extend(
                        crate::ctx::var("APPDATA")
                            .ok()
                            .map(|a| Path::new(&a).join("npm")),
                    );
                    d
                }
                Program::Qemu => vec![Path::new(&programs).join("qemu")],
                Program::Sqld | Program::IrohRelay => Vec::new(),
            };
        }
        ["/usr/bin", "/bin"]
            .into_iter()
            .chain(crate::localcfg::HOMEBREW_BINS)
            .map(PathBuf::from)
            .collect()
    }

    /// How a person gets it on this system.
    fn install(self) -> &'static str {
        match (self, std::env::consts::OS) {
            (Program::Git, "macos") => {
                "install the Command Line Tools (`xcode-select --install`) or git from git-scm.com or Homebrew"
            }
            (Program::Git, "windows") => "install Git for Windows from git-scm.com",
            (Program::Git, _) => "install git with the system's package manager (apt install git, dnf install git)",
            (Program::Wrangler | Program::Npx, _) => {
                "get Node.js from nodejs.org or with Homebrew (brew install node)"
            }
            (Program::Sqld, _) => {
                "install sqld (on x86-64 Linux `azctl build fetch --only sqld`), or keep the stack's built-in database (Local testing)"
            }
            (Program::IrohRelay, _) => "local/relay.sh install, or choose it under Local testing",
            (Program::Qemu, _) => "install it with Homebrew (brew install qemu) or your system's qemu package",
            (_, "windows") => "add the optional Windows feature \"OpenSSH Client\" (Settings > System > Optional features)",
            (_, "macos") => "macOS ships OpenSSH in /usr/bin: restore it, or install openssh from Homebrew",
            _ => "install the OpenSSH client with the system's package manager (apt install openssh-client)",
        }
    }

    /// What it is, for a message: `git`, or `ssh (OpenSSH)`.
    fn title(self) -> String {
        match self {
            Program::Ssh | Program::Scp => format!("{} (OpenSSH)", self.name()),
            Program::Wrangler | Program::Npx => format!("{} (Node.js)", self.name()),
            Program::IrohRelay => "the relay program (iroh-relay)".to_string(),
            Program::Qemu => "QEMU".to_string(),
            Program::Git | Program::Sqld => self.name().to_string(),
        }
    }

    /// Its missing, said on its own (a part of the local stack that did not start).
    fn missing_words(self) -> String {
        match self {
            Program::Qemu => QEMU_MISSING.to_string(),
            Program::Wrangler | Program::Npx => NODE_MISSING.to_string(),
            Program::Sqld => {
                "sqld is not installed: install it, or keep the stack's built-in database (Local testing)".to_string()
            }
            p => format!("{} is not installed: {}", p.title(), p.install()),
        }
    }
}

/// The macOS `/usr/bin/git` is a stub of the Command Line Tools: without them it opens their
/// installer's dialog and fails, so it counts only when one of these is there.
const MACOS_GIT_BEHIND_STUB: [&str; 3] = [
    "/Library/Developer/CommandLineTools/usr/bin/git",
    "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
    "/var/db/xcode_select_link/usr/bin/git",
];

/// The first `name` in `dirs` that `exists` says is there; on macOS (`macos`) the git stub only
/// with the Command Line Tools behind it.
pub(crate) fn find_in(
    name: &str,
    dirs: &[PathBuf],
    exists: &dyn Fn(&Path) -> bool,
    macos: bool,
) -> Option<PathBuf> {
    let stub_works = || MACOS_GIT_BEHIND_STUB.iter().any(|p| exists(Path::new(p)));
    dirs.iter().map(|d| d.join(name)).find(|p| {
        let stub = macos && name == "git" && p.as_path() == Path::new("/usr/bin/git");
        exists(p.as_path()) && !(stub && !stub_works())
    })
}

/// Where `p` is looked for: the run's PATH first, then its usual places. A relative folder of the
/// PATH is left out: it would be one of the folder azctl was started in, a checkout for example.
pub fn search_dirs(p: Program) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = crate::ctx::var_os("PATH")
        .map(|path: OsString| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    dirs.retain(|d| d.is_absolute());
    for d in p.usual_dirs() {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

/// Where `p` is: the run's PATH first, then its usual places.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 B tool discovery: a program that cannot be looked at is 'not installed', and `tools::missing` says what to install"
)]
pub fn find(p: Program) -> Option<PathBuf> {
    find_in(
        &p.file_name(),
        &search_dirs(p),
        &|f: &Path| f.is_file(),
        cfg!(target_os = "macos"),
    )
}

/// The error of a missing `p`, which `purpose` needed ("send the secrets store to its remote").
pub fn missing(p: Program, purpose: &str) -> anyhow::Error {
    out::err(
        out::NOT_CONFIGURED,
        format!(
            "{} is not installed on this computer, and azctl needs it to {purpose}: {}",
            p.title(),
            p.install()
        ),
    )
}

/// How long a started program may run, and how long it may stay silent (RF30 4b, class B): no
/// program of azctl runs without an end. A hung `git push` held a GUI job and the secrets file,
/// and an `ssh` to a rescue system that stopped answering waited for ever (REVIEW28 X-AR4-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The whole run.
    pub overall: Duration,
    /// No output on stdout or stderr for this long ends it; none: silence is allowed (a program
    /// that is quiet by design, as `git -q`, or one whose own options end a dead link).
    pub quiet: Option<Duration>,
}

impl Limits {
    /// A run of at most `overall`, silence allowed.
    pub const fn overall(overall: Duration) -> Limits {
        Limits {
            overall,
            quiet: None,
        }
    }

    /// The same, ended too when it writes nothing for `quiet`.
    #[must_use]
    pub const fn silent_for(self, quiet: Duration) -> Limits {
        Limits {
            quiet: Some(quiet),
            ..self
        }
    }
}

/// A program that was found on this computer, and what azctl needs it for.
#[derive(Debug)]
pub struct Tool {
    program: Program,
    file: PathBuf,
    purpose: String,
}

impl Tool {
    /// `p`, for `purpose` ("send the secrets store to its remote").
    ///
    /// # Errors
    /// It is not installed (`not_configured`, naming it and `purpose`).
    pub fn find(p: Program, purpose: &str) -> anyhow::Result<Tool> {
        let file = find(p).ok_or_else(|| missing(p, purpose))?;
        Ok(Tool {
            program: p,
            file,
            purpose: purpose.to_string(),
        })
    }

    /// The program with `words`, ready for [`Tool::wait`]. Where a person sits at a terminal it
    /// can ask them there: ssh for the password of a rescue system, git for the one of a remote.
    pub fn with(&self, words: impl IntoIterator<Item = impl AsRef<OsStr>>, l: Limits) -> Run {
        let file = azlin_run_program::Program::file(&self.file);
        let lists = variables(self.program);
        let mut run = crate::ctx::program(file, words, lists, Time::AtMost(l.overall));
        if let Some(quiet) = l.quiet {
            run = run.quiet(quiet);
        }
        if crate::ctx::terminal() {
            run.may_ask_at_the_terminal()
        } else {
            run
        }
    }

    /// Runs `run` (made by [`Tool::with`]) to its end; `what` it does stands in the error ("of the
    /// disk image"). One that failed with its own exit code is no error here ([`failure`]).
    ///
    /// # Errors
    /// It did not start, or it was ended before its own end: by a limit, or by the stop of the
    /// azctl run ([`Ended`]).
    pub fn wait(&self, run: Run, what: &str) -> anyhow::Result<Ran> {
        let ran =
            crate::ctx::wait(run).map_err(|e| not_started(self.program, &self.purpose, &e))?;
        ended_by_itself(self.program, what, ran)
    }
}

/// The names of the run's variables that `p` gets.
fn variables(p: Program) -> &'static [&'static [&'static str]] {
    match p {
        // the last one is for AzDrive's helper that knows the sign-in of a remote
        Program::Git => &[SYSTEM, DESKTOP, NETWORK, SSH, GIT, &["AZLIN_CONFIG"]],
        Program::Ssh | Program::Scp => &[SYSTEM, DESKTOP, NETWORK, SSH],
        Program::Wrangler | Program::Npx => &[SYSTEM, NETWORK],
        Program::Sqld | Program::IrohRelay | Program::Qemu => &[SYSTEM],
    }
}

/// Why `p` did not start: gone since it was found reads as missing, anything else (no
/// permission) names the program and the reason.
fn not_started(p: Program, purpose: &str, e: &NotStarted) -> anyhow::Error {
    match e.why {
        Why::NoSuchProgram | Why::NeedsDeveloperTools => missing(p, purpose),
        _ => anyhow::anyhow!("{e}; azctl needed {} to {purpose}", p.title()),
    }
}

/// `run`, whose output goes to the azctl run's stderr too as it arrives: the progress of a script
/// for the person, or for the GUI's log.
#[must_use]
pub fn shown(run: Run) -> Run {
    let of = crate::ctx::current_run();
    run.heard(move |_, piece| {
        let _entered = crate::ctx::enter(of.clone());
        crate::ctx::err_str(&String::from_utf8_lossy(piece));
    })
}

/// A program that was ended because the run was stopped: the error of the stop, typed - its source
/// is [`crate::ctx::Cancelled`], so [`crate::ctx::was_cancelled`] knows it and the run ends as a
/// stopped one (X-DELTA-STRUCT-KIT-4) - and a marker of its own: what the program was doing is cut
/// in the middle, which a stop at a checkpoint never does (X-DELTA-STRUCT-KIT-5: `dd` over a disk,
/// a copy of the image).
#[derive(Debug)]
pub struct Ended {
    words: String,
}

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for Ended {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&crate::ctx::Cancelled)
    }
}

/// Whether `e` is the end of a program that the stop of the run cut in the middle ([`Ended`]).
#[must_use]
pub fn was_ended(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Ended>())
}

/// `ran`, when the program ended by itself; one that was ended is an error that says why and the
/// end of what it had written (X-DELTA-OPS-CMD-24: not the 4 MiB of a chatty program).
///
/// # Errors
/// `what` ("clone") did not come to its own end.
pub(crate) fn ended_by_itself(p: Program, what: &str, ran: Ran) -> anyhow::Result<Ran> {
    let how = match ran.end {
        End::Code(_) | End::Signal(_) | End::NotKnown(_) => return Ok(ran),
        End::Stopped => {
            return Err(anyhow::Error::new(Ended {
                words: format!(
                    "{} {what} was stopped: the run was cancelled and was ended{}",
                    p.name(),
                    said(&ran)
                ),
            }))
        }
        End::OverTime(limit) => format!("did not end within {}", span(limit)),
        End::Quiet(limit) => format!("wrote nothing for {}", span(limit)),
        End::TooMuch => "wrote more than azctl reads".to_string(),
    };
    Err(anyhow::anyhow!(
        "{} {what} {how} and was ended{}",
        p.name(),
        said(&ran)
    ))
}

/// `d` in words: `90 s`, `30 min`.
fn span(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 120 && s.is_multiple_of(60) {
        format!("{} min", s / 60)
    } else {
        format!("{s} s")
    }
}

/// Why `program`, started as the part `what` of the local stack, did not start: one that is not
/// there with what it is for and how to get it, else the system's words with its name.
pub fn spawn_error(what: &str, program: &OsStr, e: &std::io::Error) -> anyhow::Error {
    let shown = program.to_string_lossy();
    if e.kind() != std::io::ErrorKind::NotFound {
        return anyhow::anyhow!("{what} did not start ({shown}): {e}");
    }
    let name = Path::new(program)
        .file_name()
        .map_or_else(|| shown.to_string(), |n| n.to_string_lossy().into_owned());
    let how = Program::of_file(&name).map_or_else(
        || format!("{name} is not found on this computer"),
        Program::missing_words,
    );
    out::err(out::NOT_CONFIGURED, format!("{what} did not start: {how}"))
}

/// What a program wrote on stderr, to follow an error's own text (`: Permission denied`); empty
/// when it wrote none. Only the end of a long text: the cause is last.
pub fn said(ran: &Ran) -> String {
    let err = ran.err.text();
    let err = err.trim();
    if err.is_empty() {
        return String::new();
    }
    let start = err
        .char_indices()
        .rev()
        .nth(SAID_MAX - 1)
        .map_or(0, |(at, _)| at);
    format!(": {}", &err[start..])
}

/// The most characters of a program's stderr that [`said`] quotes.
const SAID_MAX: usize = 1000;

/// The text of a failed run of `p`: the end of its stderr, else how it ended.
pub fn failure(p: Program, what: &str, ran: &Ran) -> anyhow::Error {
    match said(ran) {
        none if none.is_empty() => anyhow::anyhow!("{} {what} {}", p.name(), ran.end),
        why => anyhow::anyhow!("{} {what}{why}", p.name()),
    }
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
