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
use std::process::{Command, Output};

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

/// Runs `c` (made by [`command`]) to its end and collects its output.
pub fn output(c: &mut Command, p: Program, purpose: &str) -> anyhow::Result<Output> {
    c.output().map_err(|e| not_started(p, purpose, e))
}

/// Runs `c` with the run's stdio to its end: whether it succeeded.
pub fn status(
    c: &mut Command,
    p: Program,
    purpose: &str,
) -> anyhow::Result<std::process::ExitStatus> {
    c.status().map_err(|e| not_started(p, purpose, e))
}

/// Starts `c` and leaves it running (its stdin piped by the caller).
pub fn spawn(c: &mut Command, p: Program, purpose: &str) -> anyhow::Result<std::process::Child> {
    c.spawn().map_err(|e| not_started(p, purpose, e))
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

/// The text of a failed run of `p`: its stderr, else its exit status.
pub fn failure(p: Program, what: &str, o: &Output) -> anyhow::Error {
    let err = String::from_utf8_lossy(&o.stderr);
    let err = err.trim();
    if err.is_empty() {
        anyhow::anyhow!("{} {what}: {}", p.name(), o.status)
    } else {
        anyhow::anyhow!("{} {what}: {err}", p.name())
    }
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
