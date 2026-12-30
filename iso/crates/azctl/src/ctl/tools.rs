//! The programs azctl still starts but does not ship: git, for what a secrets store exchanges
//! with its remote (clone, pull, push) and for the release work in a checkout of the source;
//! OpenSSH, which copies a disk image to a server's rescue system and runs the provisioning
//! script there; and the local stack's optional parts: wrangler (or Node.js's npm, which
//! installs the one of our lock file) for the Workers, sqld, the relay program and QEMU. Everything else azctl does in-process.
//!
//! A program is looked for on the run's PATH, then in its usual places: AzCtl started from the
//! Finder or the Start menu gets a short PATH that misses Homebrew and Git for Windows. One that
//! is not there is a `not_configured` error that names it, what needed it and how to get it,
//! never a bare "No such file or directory". sqld, the relay and QEMU are found through the
//! local settings (crate::localcfg); what their missing reads like is said here, with the
//! others'.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::out;

/// A program azctl starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Git,
    Ssh,
    Scp,
    /// Cloudflare's wrangler, which runs the local stack's Workers.
    Wrangler,
    /// Node.js's npm, which installs the wrangler of our lock file when the pinned one is not there.
    Npm,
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
            Program::Npm => "npm",
            Program::Sqld => "sqld",
            Program::IrohRelay => "iroh-relay",
            Program::Qemu => "qemu",
        }
    }

    /// Its file name on this system (`git.exe` on Windows; Node.js's are `.cmd` scripts there).
    pub fn file_name(self) -> String {
        match self {
            Program::Wrangler | Program::Npm if cfg!(windows) => format!("{}.cmd", self.name()),
            _ if cfg!(windows) => format!("{}.exe", self.name()),
            _ => self.name().to_string(),
        }
    }

    /// The program a started file is (`/opt/homebrew/bin/qemu-system-aarch64`, `npm.cmd`), when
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
            "npm" => Program::Npm,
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
                Program::Wrangler | Program::Npm => {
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
            (Program::Wrangler | Program::Npm, _) => {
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
            Program::Wrangler | Program::Npm => format!("{} (Node.js)", self.name()),
            Program::IrohRelay => "the relay program (iroh-relay)".to_string(),
            Program::Qemu => "QEMU".to_string(),
            Program::Git | Program::Sqld => self.name().to_string(),
        }
    }

    /// Its missing, said on its own (a part of the local stack that did not start).
    fn missing_words(self) -> String {
        match self {
            Program::Qemu => QEMU_MISSING.to_string(),
            Program::Wrangler | Program::Npm => NODE_MISSING.to_string(),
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

/// Where `p` is looked for: the run's PATH first, then its usual places.
pub fn search_dirs(p: Program) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = crate::ctx::var_os("PATH")
        .map(|path: OsString| std::env::split_paths(&path).collect())
        .unwrap_or_default();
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

/// `p` as a child of this run, for `purpose`; the named error when it is not installed.
pub fn command(p: Program, purpose: &str) -> anyhow::Result<Command> {
    let path = find(p).ok_or_else(|| missing(p, purpose))?;
    Ok(crate::ctx::command(path))
}

/// Why `p` did not start: gone since it was found reads as missing, anything else (no
/// permission) names the program and the system's reason.
fn not_started(p: Program, purpose: &str, e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        missing(p, purpose)
    } else {
        anyhow::anyhow!(
            "{} did not start ({e}); azctl needed it to {purpose}",
            p.title()
        )
    }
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

/// Why a program was ended before it ended itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillWhy {
    /// It ran past [`Limits::overall`].
    Overall,
    /// It wrote nothing for [`Limits::quiet`].
    Quiet,
    /// The run was cancelled ([`crate::ctx::cancelled`]).
    Cancelled,
}

/// What a program run ([`run`]) came to.
#[derive(Debug)]
pub enum Ran {
    /// It ended by itself: its status and what it wrote (the first [`OUTPUT_MAX`] bytes of each).
    Done(Output),
    /// It was ended, for `why`; what it had written until then.
    Killed(KillWhy, Output),
}

/// The most bytes of each of a program's two outputs that [`run`] keeps (the rest is read and
/// dropped, so the program never blocks on a full pipe).
pub const OUTPUT_MAX: usize = 4 * 1024 * 1024;

/// How often [`run`] looks at the program, the cancel flag and the clock.
const POLL: Duration = Duration::from_millis(100);

/// How long a program that was asked to end (SIGTERM) has before it is killed: git removes its
/// lock files when it ends, and not when it is killed.
const TERM_GRACE: Duration = Duration::from_secs(3);

/// How long [`run`] waits for the readers of a program's pipes after it ended: a descendant that
/// kept a pipe open must not keep the run.
const DRAIN: Duration = Duration::from_secs(2);

/// What a program is handed besides its arguments.
#[derive(Debug, Default, Clone, Copy)]
pub struct Feed<'a> {
    /// Written to its stdin, which is closed after it (none: stdin is closed at once).
    pub stdin: Option<&'a [u8]>,
    /// Its output goes to the run's stderr as it arrives (a script's progress for the person or
    /// the GUI's log), besides being kept.
    pub echo: bool,
}

/// Runs `c` (made by [`command`]) to its end, or until a limit of `l` or the run's cancel flag
/// ends it, and collects its output. Its stdin is closed, its output piped: nothing the program
/// writes reaches the process's own terminal.
///
/// # Errors
/// The program did not start (not installed: `not_configured`, naming it and `purpose`).
pub fn run(c: &mut Command, p: Program, purpose: &str, l: Limits) -> anyhow::Result<Ran> {
    run_fed(c, p, purpose, l, Feed::default())
}

/// [`run`] with a [`Feed`].
///
/// # Errors
/// As [`run`].
pub fn run_fed(
    c: &mut Command,
    p: Program,
    purpose: &str,
    l: Limits,
    feed: Feed<'_>,
) -> anyhow::Result<Ran> {
    use std::process::Stdio;

    c.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if feed.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    let mut child = c.spawn().map_err(|e| not_started(p, purpose, e))?;
    let started = Instant::now();
    let last = Arc::new(AtomicU64::new(0));
    let out = Pipe::start("out", child.stdout.take(), &last, started, feed.echo);
    let err = Pipe::start("err", child.stderr.take(), &last, started, feed.echo);
    if let (Some(mut stdin), Some(bytes)) = (child.stdin.take(), feed.stdin) {
        let bytes = bytes.to_vec();
        // a program that ends before it read all of it closes the pipe: its status says so
        let _ = crate::ctx::spawn_thread(
            std::thread::Builder::new().name("azctl feed".into()),
            move || {
                use std::io::Write;
                let _ = stdin.write_all(&bytes);
            },
        );
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(Ran::Done(Output {
                    status,
                    stdout: out.take(),
                    stderr: err.take(),
                }));
            }
            Ok(None) => {}
            Err(e) => {
                end(&mut child);
                return Err(anyhow::anyhow!(
                    "{} could not be waited for ({e}); azctl needed it to {purpose}",
                    p.title()
                ));
            }
        }
        let silent = Duration::from_millis(
            u64::try_from(started.elapsed().as_millis())
                .unwrap_or(u64::MAX)
                .saturating_sub(last.load(Ordering::Relaxed)),
        );
        let why = if crate::ctx::cancelled() {
            Some(KillWhy::Cancelled)
        } else if started.elapsed() >= l.overall {
            Some(KillWhy::Overall)
        } else if l.quiet.is_some_and(|q| silent >= q) {
            Some(KillWhy::Quiet)
        } else {
            None
        };
        if let Some(why) = why {
            let status = end(&mut child);
            return Ok(Ran::Killed(
                why,
                Output {
                    status,
                    stdout: out.take(),
                    stderr: err.take(),
                },
            ));
        }
        std::thread::sleep(POLL);
    }
}

/// Ends `child`: asked to (SIGTERM) and given [`TERM_GRACE`], then killed; its status.
fn end(child: &mut std::process::Child) -> std::process::ExitStatus {
    #[cfg(unix)]
    {
        super::procs::signal(child.id(), super::procs::Sig::Term);
        let until = Instant::now() + TERM_GRACE;
        while Instant::now() < until {
            if let Ok(Some(status)) = child.try_wait() {
                return status;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = child.kill();
    // a killed child is reaped at once; the status of one the system lost is "failed"
    child.wait().unwrap_or_else(|_| failed_status())
}

/// A status that says "did not succeed", for a program whose end could not be read.
#[cfg(unix)]
fn failed_status() -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    std::process::ExitStatus::from_raw(1 << 8)
}

#[cfg(windows)]
fn failed_status() -> std::process::ExitStatus {
    use std::os::windows::process::ExitStatusExt;
    std::process::ExitStatus::from_raw(1)
}

#[cfg(not(any(unix, windows)))]
fn failed_status() -> std::process::ExitStatus {
    // no system azctl runs on has none of the two; the default status is the only one to make
    std::process::ExitStatus::default()
}

/// One of a program's two output pipes, read on a thread of the run: the first [`OUTPUT_MAX`]
/// bytes kept, the time of the last byte noted for [`Limits::quiet`].
struct Pipe {
    kept: Arc<Mutex<Vec<u8>>>,
    done: Option<std::thread::JoinHandle<()>>,
}

impl Pipe {
    fn start(
        name: &str,
        from: Option<impl std::io::Read + Send + 'static>,
        last: &Arc<AtomicU64>,
        started: Instant,
        echo: bool,
    ) -> Pipe {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let done = from.and_then(|mut from| {
            let (kept, last) = (kept.clone(), last.clone());
            crate::ctx::spawn_thread(
                std::thread::Builder::new().name(format!("azctl {name}")),
                move || {
                    let mut buf = [0u8; 8192];
                    loop {
                        let n = match from.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        last.store(
                            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                            Ordering::Relaxed,
                        );
                        if echo {
                            crate::ctx::err_str(&String::from_utf8_lossy(&buf[..n]));
                        }
                        if let Ok(mut k) = kept.lock() {
                            let room = OUTPUT_MAX.saturating_sub(k.len());
                            k.extend_from_slice(&buf[..n.min(room)]);
                        }
                    }
                },
            )
            .ok()
        });
        Pipe { kept, done }
    }

    /// What was read: the reader is given [`DRAIN`] to finish, then what it has is taken.
    fn take(&self) -> Vec<u8> {
        let until = Instant::now() + DRAIN;
        if let Some(h) = &self.done {
            while !h.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.kept.lock().map(|k| k.clone()).unwrap_or_default()
    }
}

/// A program that was ended because the run was stopped ([`KillWhy::Cancelled`]): the error of the
/// stop, typed - its source is [`crate::ctx::Cancelled`], so [`crate::ctx::was_cancelled`] knows it
/// and the run ends as a stopped one (X-DELTA-STRUCT-KIT-4) - and a marker of its own: what the
/// program was doing is cut in the middle, which a stop at a checkpoint never does
/// (X-DELTA-STRUCT-KIT-5: `dd` over a disk, a copy of the image).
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

impl Ran {
    /// The output of a program that ended by itself; a program that was ended is an error that
    /// says why and what it had written; one the run's stop ended is the stop ([`Ended`]).
    ///
    /// # Errors
    /// `Killed`: `what` ("git clone") did not end within its limits.
    pub fn finished(self, p: Program, what: &str, l: Limits) -> anyhow::Result<Output> {
        match self {
            Ran::Done(o) => Ok(o),
            Ran::Killed(KillWhy::Cancelled, o) => Err(anyhow::Error::new(Ended {
                words: format!(
                    "{} {what} was stopped: the run was cancelled and was ended{}",
                    p.name(),
                    said(&o)
                ),
            })),
            Ran::Killed(why, o) => {
                let how = match why {
                    KillWhy::Overall => format!("did not end within {}", span(l.overall)),
                    KillWhy::Quiet => {
                        format!("wrote nothing for {}", span(l.quiet.unwrap_or(l.overall)))
                    }
                    KillWhy::Cancelled => "was stopped: the run was cancelled".to_string(),
                };
                // the end of its stderr, as every other error of this file quotes it: not the 4 MiB
                // a chatty program may have written (X-DELTA-OPS-CMD-24)
                Err(anyhow::anyhow!(
                    "{} {what} {how} and was ended{}",
                    p.name(),
                    said(&o)
                ))
            }
        }
    }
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

/// What a program wrote on stderr, to follow an error's own text (`: Permission denied`); nothing
/// when it wrote none. Only the end of a long text: the cause is last.
pub fn said(o: &Output) -> String {
    let err = String::from_utf8_lossy(&o.stderr);
    let err = err.trim();
    if err.is_empty() {
        return String::new();
    }
    let tail: String = err
        .chars()
        .rev()
        .take(SAID_MAX)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!(": {tail}")
}

/// The most characters of a program's stderr that [`said`] quotes.
const SAID_MAX: usize = 1000;

/// The text of a failed run of `p`: its stderr, else its exit status.
pub fn failure(p: Program, what: &str, o: &Output) -> anyhow::Error {
    if String::from_utf8_lossy(&o.stderr).trim().is_empty() {
        anyhow::anyhow!("{} {what}: {}", p.name(), o.status)
    } else {
        // the end of it (`said`), never the whole of a 4 MiB stderr
        anyhow::anyhow!("{} {what}{}", p.name(), said(o))
    }
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
